//! Odcisk wersji plików, do której przypinamy zgodę A2 (publikacja, wdrożenie, wysyłka, wydatek).
//!
//! Zgoda człowieka dotyczy dokładnie tej wersji: wykonawca podaje odcisk, prosząc o zgodę, a przed akcją sprawdza,
//! że pliki się nie zmieniły. Poprawka po zgodzie zmienia odcisk, więc wymaga nowej zgody (za ECC
//! operator-approval-loop).
//!
//! Odcisk = pierwsze 12 znaków SHA-256 z listy (ścieżka względna, zawartość) wszystkich plików, posortowanej.
//! Pliki systemowe (.DS_Store, __pycache__, Thumbs.db) nie wchodzą do odcisku. Pliki za dowiązaniem do katalogu wchodzą.

use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::WINDOWS;
use jarvo_fundament::system;
use jarvo_fundament::{skrot, sprawdz_przerwanie};

/// Pliki systemowe pomijane w odcisku, gdy występują jako element ścieżki względnej katalogu.
pub(crate) const POMIN: [&str; 3] = [".DS_Store", "__pycache__", "Thumbs.db"];
/// Długość odcisku w znakach szesnastkowych.
pub const DLUGOSC: usize = 12;
/// Opis skryptu z oryginalnego modułu, używany przez `--help`.
pub const DOKUMENTACJA: &str = "\
Odcisk wersji plików, do której przypinamy zgodę A2 (publikacja, wdrożenie, wysyłka, wydatek).

Zgoda człowieka dotyczy dokładnie tej wersji: wykonawca podaje odcisk, prosząc o zgodę, a przed akcją sprawdza,
że pliki się nie zmieniły. Poprawka po zgodzie zmienia odcisk, więc wymaga nowej zgody (za ECC operator-approval-loop).

  jarvo skrypt odcisk out/do-publikacji out/kalendarz.csv
  jarvo skrypt odcisk out/site/dist --sprawdz 3f9c0a1b2d4e     # 0 = ta sama wersja, 1 = zmiana

Odcisk = pierwsze 12 znaków SHA-256 z listy (ścieżka względna, zawartość) wszystkich plików, posortowanej.
Pliki systemowe (.DS_Store, __pycache__) nie wchodzą do odcisku.";

/// Wynik `main`: normalne wypisanie z kodem albo żądanie zakończenia argparse (pomoc lub błąd argumentów).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WynikMain {
    /// Wypisz `tekst` na stdout i zwróć `kod` (0 albo 1).
    Kod { tekst: String, kod: i32 },
    /// `--help`: wypisz `tekst` na stdout i zakończ przez `SystemExit(0)`.
    Pomoc(String),
    /// Błąd argparse: wypisz `tekst` na stderr i zakończ przez `SystemExit(2)`.
    BladArgumentow(String),
}

/// Błąd odcisku: błąd rdzenia albo ścieżka względna z niepoprawnym UTF-8 (`UnicodeEncodeError` w Pythonie).
#[derive(Debug)]
pub enum BladOdcisku {
    /// Błąd systemu albo `SystemExit` jak w `Blad`.
    Rdzen(Blad),
    /// `rel.encode("utf-8")` niemożliwe: ścieżka względna, początek i koniec ciągu znaków zastępczych.
    Kodowanie {
        tekst: OsString,
        start: usize,
        koniec: usize,
    },
}

impl From<Blad> for BladOdcisku {
    fn from(blad: Blad) -> Self {
        BladOdcisku::Rdzen(blad)
    }
}

fn w_pomin(nazwa: &OsStr) -> bool {
    POMIN.iter().any(|pomin| nazwa == OsStr::new(*pomin))
}

/// `Path(p).name` z pathlib bez zamiany bajtów spoza UTF-8 na znaki zastępcze.
fn nazwa_os(p: &Path) -> OsString {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if WINDOWS { b'\\' } else { b'/' };
    if b.is_empty() || b == b"." || b.last() == Some(&sep) {
        return OsString::new();
    }
    let start = b.iter().rposition(|&z| z == sep).map_or(0, |i| i + 1);
    let czesc = &b[start..];
    if WINDOWS && czesc.len() == 2 && czesc[0].is_ascii_alphabetic() && czesc[1] == b':' {
        return OsString::new();
    }
    system::z_bajtow(czesc.to_vec())
}

/// Łączy dwa elementy ścieżki ukośnikiem, także gdy pierwszy jest pusty.
fn ze_sciezka(a: &OsStr, b: &OsStr) -> OsString {
    let mut bajty = system::bajty(a).to_vec();
    bajty.push(b'/');
    bajty.extend_from_slice(system::bajty(b));
    system::z_bajtow(bajty)
}

/// Składowa ścieżki względnej: bez wiodącego ukośnika dla pustego prefiksu.
fn dolacz_skladowa(a: &OsStr, b: &OsStr) -> OsString {
    if system::bajty(a).is_empty() {
        return b.to_os_string();
    }
    ze_sciezka(a, b)
}

/// Python na POSIX odwzorowuje każdy niepoprawny bajt osobno (surrogateescape).
#[cfg(unix)]
fn kody(s: &OsStr) -> impl Iterator<Item = u32> + '_ {
    system::bajty(s).utf8_chunks().flat_map(|czesc| {
        let poprawne = czesc.valid().chars().map(u32::from);
        poprawne.chain(czesc.invalid().iter().map(|&b| 0xdc00 + u32::from(b)))
    })
}

#[cfg(windows)]
fn kody(s: &OsStr) -> impl Iterator<Item = u32> + '_ {
    use std::os::windows::ffi::OsStrExt;

    char::decode_utf16(s.encode_wide()).map(|c| match c {
        Ok(c) => u32::from(c),
        Err(e) => u32::from(e.unpaired_surrogate()),
    })
}

fn porownaj_tekst(a: impl AsRef<OsStr>, b: impl AsRef<OsStr>) -> Ordering {
    let (a, b) = (a.as_ref(), b.as_ref());
    match (a.to_str(), b.to_str()) {
        (Some(a), Some(b)) => a.cmp(b),
        _ => kody(a).cmp(kody(b)),
    }
}

/// Pathlib odróżnia katalog główny `/` od `//`. Ścieżki są już znormalizowane.
#[cfg(unix)]
fn skladowe_sciezki(p: &Path) -> impl Iterator<Item = &OsStr> {
    use std::os::unix::ffi::OsStrExt;

    let bajty = p.as_os_str().as_bytes();
    let n = if bajty.starts_with(b"//") {
        2
    } else {
        usize::from(bajty.starts_with(b"/"))
    };
    let korzen = (n != 0).then_some(&bajty[..n]);
    let reszta = bajty[n..].split(|&b| b == b'/').filter(|s| !s.is_empty() && *s != b".");
    korzen.into_iter().chain(reszta).map(OsStr::from_bytes)
}

#[cfg(windows)]
struct SkladoweOkna<'a> {
    komponenty: std::iter::Peekable<std::path::Components<'a>>,
}

#[cfg(windows)]
impl<'a> SkladoweOkna<'a> {
    fn nowy(p: &'a Path) -> Self {
        Self {
            komponenty: p.components().peekable(),
        }
    }
}

#[cfg(windows)]
impl Iterator for SkladoweOkna<'_> {
    type Item = OsString;

    fn next(&mut self) -> Option<OsString> {
        use std::path::Component;

        loop {
            let czesc = self.komponenty.next()?;
            let tekst = match czesc {
                Component::Prefix(_) => {
                    let mut tekst = system::normcase(czesc.as_os_str());
                    if matches!(self.komponenty.peek(), Some(Component::RootDir)) {
                        self.komponenty.next();
                        tekst.push(system::normcase(Component::RootDir.as_os_str()));
                    }
                    tekst
                }
                Component::RootDir => system::normcase(czesc.as_os_str()),
                Component::Normal(_) => system::normcase(czesc.as_os_str()),
                Component::CurDir => continue,
                Component::ParentDir => OsString::from(".."),
            };
            return Some(tekst);
        }
    }
}

fn porownaj_sciezki(a: &Path, b: &Path) -> Ordering {
    #[cfg(unix)]
    let (mut sa, mut sb) = (skladowe_sciezki(a), skladowe_sciezki(b));
    #[cfg(windows)]
    let (mut sa, mut sb) = (SkladoweOkna::nowy(a), SkladoweOkna::nowy(b));
    loop {
        match (sa.next(), sb.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ca), Some(cb)) => {
                let ord = porownaj_tekst(ca, cb);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn zakoduj_rel(rel: &OsStr) -> Result<&[u8], (usize, usize)> {
    if let Some(tekst) = rel.to_str() {
        return Ok(tekst.as_bytes());
    }
    let surogat = |kod: &u32| (0xd800..=0xdfff).contains(kod);
    let mut znaki = kody(rel);
    let start = znaki.position(|kod| surogat(&kod)).expect("niepoprawny UTF-8");
    Err((start, start + 1 + znaki.take_while(surogat).count()))
}

/// `rodzice`: prawdziwe ścieżki katalogów, w których już jesteśmy. Dowiązanie do jednego z nich nie miałoby końca.
fn zbierz_katalog(
    prefiks: &OsStr,
    biezacy: &Path,
    wzgledna: &OsStr,
    rodzice: &mut Vec<PathBuf>,
    wynik: &mut Vec<(OsString, PathBuf)>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    let prawdziwy = fs::canonicalize(biezacy).map_err(|e| Blad::systemu(e, biezacy))?;
    if rodzice.contains(&prawdziwy) {
        return Err(Blad::komunikat(
            Rodzaj::SystemExit,
            format!("dowiązanie prowadzi w kółko: {}", tekst_sciezki(biezacy)),
        ));
    }
    rodzice.push(prawdziwy);
    // Nieczytelny katalog to błąd: odcisk bez jego plików potwierdziłby zgodę na coś, czego nikt nie sprawdził.
    for wpis in fs::read_dir(biezacy).map_err(|e| Blad::systemu(e, biezacy))? {
        sprawdz_przerwanie(&mut *przerwanie)?;
        let wpis = wpis.map_err(|e| Blad::systemu(e, biezacy))?;
        let nazwa = wpis.file_name();
        if w_pomin(&nazwa) {
            continue;
        }
        let dziecko = system::pathlib(wpis.path().as_os_str());
        let wzgledna_dziecka = dolacz_skladowa(wzgledna, &nazwa);
        let meta = match fs::metadata(&dziecko) {
            Ok(meta) => meta,
            // dowiązanie donikąd nie ma czego wdrożyć
            Err(e) if e.kind() == io::ErrorKind::NotFound && dziecko.is_symlink() => continue,
            Err(e) => return Err(Blad::systemu(e, &dziecko)),
        };
        if meta.is_file() {
            wynik.push((ze_sciezka(prefiks, &wzgledna_dziecka), dziecko));
        } else if meta.is_dir() {
            zbierz_katalog(prefiks, &dziecko, &wzgledna_dziecka, rodzice, wynik, &mut *przerwanie)?;
        }
    }
    rodzice.pop();
    Ok(())
}

/// Lista `(ścieżka względna, plik)` posortowana jak `sorted(out)` w Pythonie. Brak ścieżki to
/// `SystemExit("nie ma: ...")` (`Rodzaj::SystemExit`), a nieczytelny katalog to błąd systemu.
pub(crate) fn pliki_z_przerwaniem(
    sciezki: &[PathBuf],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<(OsString, PathBuf)>, Blad> {
    let mut wynik: Vec<(OsString, PathBuf)> = Vec::new();
    for s in sciezki {
        sprawdz_przerwanie(&mut *przerwanie)?;
        let s = system::pathlib(s.as_os_str());
        match fs::metadata(&s) {
            Ok(meta) if meta.is_file() => {
                wynik.push((nazwa_os(&s), s));
            }
            Ok(meta) if meta.is_dir() => {
                let prefiks = nazwa_os(&s);
                zbierz_katalog(
                    &prefiks,
                    &s,
                    OsStr::new(""),
                    &mut Vec::new(),
                    &mut wynik,
                    &mut *przerwanie,
                )?;
            }
            _ => {
                return Err(Blad::komunikat(
                    Rodzaj::SystemExit,
                    format!("nie ma: {}", tekst_sciezki(&s)),
                ));
            }
        }
    }
    wynik.sort_by(|(ra, pa), (rb, pb)| porownaj_tekst(ra, rb).then_with(|| porownaj_sciezki(pa, pb)));
    Ok(wynik)
}

/// Odcisk `(pierwsze 12 znaków hex, liczba plików)`: SHA-256 z `(ścieżka względna, NUL, SHA-256 treści)` kolejnych
/// plików. Pliki czytamy porcjami i sprawdzamy przerwanie sygnałem.
pub fn odcisk_z_przerwaniem(
    sciezki: &[PathBuf],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(String, usize), BladOdcisku> {
    let lista = pliki_z_przerwaniem(sciezki, &mut *przerwanie)?;
    let mut h = Sha256::new();
    for (rel, p) in &lista {
        sprawdz_przerwanie(&mut *przerwanie)?;
        let bajty = match zakoduj_rel(rel) {
            Ok(bajty) => bajty,
            Err((start, koniec)) => {
                return Err(BladOdcisku::Kodowanie {
                    tekst: rel.clone(),
                    start,
                    koniec,
                });
            }
        };
        h.update(bajty);
        h.update([0]);
        let mut przerwij = || sprawdz_przerwanie(&mut *przerwanie);
        let suma = skrot::sha256_pliku::<Blad>(p, &mut przerwij)?;
        h.update(suma);
    }
    let mut wynik = skrot::hex(&h.finalize());
    wynik.truncate(DLUGOSC);
    Ok((wynik, lista.len()))
}

fn linia_usage(prog: &str) -> String {
    format!("usage: {prog} [-h] [--sprawdz ODCISK] sciezki [sciezki ...]")
}

fn tekst_pomocy(prog: &str) -> String {
    format!(
        "{}\n\n{DOKUMENTACJA}\n\npositional arguments:\n  sciezki           pliki albo katalogi objęte zgodą\n\n\
         options:\n  -h, --help        show this help message and exit\n  \
--sprawdz ODCISK  odcisk z zgody: kod 0 = ta sama wersja, 1 = pliki się\n                    zmieniły",
        linia_usage(prog)
    )
}

fn blad_argumentow(prog: &str, komunikat: impl AsRef<str>) -> WynikMain {
    WynikMain::BladArgumentow(format!("{}\n{prog}: error: {}", linia_usage(prog), komunikat.as_ref()))
}

fn dopasuj_dluga(nazwa: &str) -> Vec<&'static str> {
    let mut dopasowania = Vec::new();
    for opcja in ["help", "sprawdz"] {
        if opcja.starts_with(nazwa) {
            dopasowania.push(opcja);
        }
    }
    dopasowania
}

/// Czy kolejny argument wygląda na wartość opcji, a nie na inną opcję (jak argparse: liczba ujemna jest wartością).
fn wyglada_na_wartosc(argument: &str) -> bool {
    if argument == "-" || !argument.starts_with('-') {
        return true;
    }
    let reszta = &argument[1..];
    if !reszta.is_empty() && reszta.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if let Some((calk, ulam)) = reszta.split_once('.') {
        return !ulam.is_empty()
            && ulam.bytes().all(|b| b.is_ascii_digit())
            && calk.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

/// Logika `main` skryptu: parsowanie argumentów jak argparse, odcisk i komunikaty. Wynik opisuje wypisanie i kod
/// albo `SystemExit` (pomoc, błąd argumentów, brakująca ścieżka).
pub(crate) fn main_z_przerwaniem(
    argv0: &str,
    argv: &[String],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, BladOdcisku> {
    let prog = system::basename(OsStr::new(argv0)).to_string_lossy().into_owned();
    let mut sciezki: Vec<PathBuf> = Vec::new();
    let mut sprawdz: Option<String> = None;
    let mut extras: Vec<String> = Vec::new();
    let mut koniec_opcji = false;
    let mut i = 0;
    while i < argv.len() {
        let argument = &argv[i];
        if koniec_opcji {
            sciezki.push(PathBuf::from(argument));
            i += 1;
            continue;
        }
        if argument == "--" {
            koniec_opcji = true;
            i += 1;
            continue;
        }
        if argument == "-h" || argument == "--help" || (argument.starts_with("-h") && !argument.starts_with("--")) {
            return Ok(WynikMain::Pomoc(tekst_pomocy(&prog)));
        }
        if let Some(reszta) = argument.strip_prefix("--") {
            let (nazwa, wartosc) = match reszta.split_once('=') {
                Some((nazwa, wartosc)) => (nazwa, Some(wartosc)),
                None => (reszta, None),
            };
            let dopasowania = dopasuj_dluga(nazwa);
            if dopasowania.len() > 1 {
                let opcje: Vec<String> = dopasowania.iter().map(|opcja| format!("--{opcja}")).collect();
                return Ok(blad_argumentow(
                    &prog,
                    format!("ambiguous option: {argument} could match {}", opcje.join(", ")),
                ));
            }
            match dopasowania.first().copied() {
                Some("help") => {
                    if let Some(wartosc) = wartosc {
                        return Ok(blad_argumentow(
                            &prog,
                            format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(wartosc)
                            ),
                        ));
                    }
                    return Ok(WynikMain::Pomoc(tekst_pomocy(&prog)));
                }
                Some("sprawdz") => {
                    if let Some(wartosc) = wartosc {
                        sprawdz = Some(wartosc.to_owned());
                    } else if i + 1 < argv.len() && wyglada_na_wartosc(&argv[i + 1]) {
                        sprawdz = Some(argv[i + 1].clone());
                        i += 1;
                    } else {
                        return Ok(blad_argumentow(&prog, "argument --sprawdz: expected one argument"));
                    }
                }
                _ => extras.push(argument.clone()),
            }
            i += 1;
            continue;
        }
        if argument.starts_with('-') && argument != "-" {
            extras.push(argument.clone());
            i += 1;
            continue;
        }
        sciezki.push(PathBuf::from(argument));
        i += 1;
    }
    if sciezki.is_empty() {
        return Ok(blad_argumentow(&prog, "the following arguments are required: sciezki"));
    }
    if !extras.is_empty() {
        return Ok(blad_argumentow(
            &prog,
            format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }
    let (wynik, n) = odcisk_z_przerwaniem(&sciezki, &mut *przerwanie)?;
    if let Some(wzor) = sprawdz.filter(|wzor| !wzor.is_empty()) {
        let porownanie: String = system::py_strip(&wzor).to_lowercase().chars().take(DLUGOSC).collect();
        if wynik == porownanie {
            return Ok(WynikMain::Kod {
                tekst: format!("✓ odcisk {wynik} zgodny ze zgodą ({n} plików)"),
                kod: 0,
            });
        }
        return Ok(WynikMain::Kod {
            tekst: format!("✗ odcisk {wynik} ≠ {wzor} ze zgody: pliki zmieniły się po zgodzie, potrzebna nowa zgoda"),
            kod: 1,
        });
    }
    Ok(WynikMain::Kod {
        tekst: format!("odcisk: {wynik} ({n} plików)"),
        kod: 0,
    })
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn zapisz(katalog: &Path, rel: &str, tresc: &[u8]) -> PathBuf {
        let p = katalog.join(rel);
        if let Some(rodzic) = p.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        fs::write(&p, tresc).unwrap();
        p
    }

    fn pliki(sciezki: &[PathBuf]) -> Result<Vec<(OsString, PathBuf)>, Blad> {
        pliki_z_przerwaniem(sciezki, &mut || Ok(()))
    }

    fn odcisk(sciezki: &[PathBuf]) -> Result<(String, usize), BladOdcisku> {
        odcisk_z_przerwaniem(sciezki, &mut || Ok(()))
    }

    fn main(argv0: &str, argv: &[&str]) -> Result<WynikMain, BladOdcisku> {
        let argumenty: Vec<String> = argv.iter().map(|a| (*a).to_owned()).collect();
        main_z_przerwaniem(argv0, &argumenty, &mut || Ok(()))
    }

    #[cfg(unix)]
    #[test]
    fn nieczytelny_katalog_nie_daje_odcisku() {
        use std::os::unix::fs::PermissionsExt;
        let t = Katalog::nowy();
        let paczka = t.sciezka().join("paczka");
        zapisz(&paczka, "index.html", b"a");
        zapisz(&paczka, "zamkniety/koszyk.js", b"b");
        let zamkniety = paczka.join("zamkniety");
        assert_eq!(odcisk(std::slice::from_ref(&paczka)).unwrap().1, 2);
        // 000: nie widać nazw, 444: widać nazwy, ale nie da się otworzyć plików
        for prawa in [0o000, 0o444] {
            fs::set_permissions(&zamkniety, fs::Permissions::from_mode(prawa)).unwrap();
            let root = fs::metadata(zamkniety.join("koszyk.js")).is_ok();
            let wynik = odcisk(std::slice::from_ref(&paczka));
            fs::set_permissions(&zamkniety, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(
                root || matches!(wynik, Err(BladOdcisku::Rdzen(Blad::System { .. }))),
                "{prawa:o}: {wynik:?}"
            );
        }
    }

    #[test]
    fn pliki_pomija_systemowe_i_sklada_wzgledne_sciezki() {
        let t = Katalog::nowy();
        let paczka = t.sciezka().join("paczka");
        let post = zapisz(&paczka, "post-1.txt", b"a");
        let png = zapisz(&paczka, "grafiki/post-1.png", b"\x89PNG");
        zapisz(&paczka, ".DS_Store", b"x");
        zapisz(&paczka, "__pycache__/mod.pyc", b"p");
        zapisz(&paczka, "sub/Thumbs.db", b"t");
        let ok = zapisz(&paczka, "sub/ok.txt", b"o");
        let kal = zapisz(t.sciezka(), "kalendarz.csv", b"k");
        let wynik = pliki(&[paczka, kal.clone()]).unwrap();
        let rel: Vec<&str> = wynik.iter().map(|(r, _)| r.to_str().unwrap()).collect();
        assert_eq!(
            rel,
            [
                "kalendarz.csv",
                "paczka/grafiki/post-1.png",
                "paczka/post-1.txt",
                "paczka/sub/ok.txt"
            ]
        );
        assert_eq!(wynik[0].1, kal);
        assert_eq!(wynik[1].1, png);
        assert_eq!(wynik[2].1, post);
        assert_eq!(wynik[3].1, ok);
        // katalog nazwany jak POMIN przekazany wprost nie pomija swoich plików (względne części go nie zawierają)
        let pycache = t.sciezka().join("__pycache__");
        let wpis = zapisz(&pycache, "x.txt", b"x");
        assert_eq!(
            pliki(&[pycache]).unwrap(),
            [(OsString::from("__pycache__/x.txt"), wpis)]
        );
    }

    #[test]
    fn pliki_rozstrzyga_remisy_po_skladnikach_sciezki() {
        let t = Katalog::nowy();
        let a = zapisz(&t.sciezka().join("a"), "wynik.txt", b"a");
        let ab = zapisz(&t.sciezka().join("a-b"), "wynik.txt", b"b");
        let wynik = pliki(&[a.clone(), ab.clone()]).unwrap();
        assert_eq!(
            wynik,
            [
                (OsString::from("wynik.txt"), a.clone()),
                (OsString::from("wynik.txt"), ab.clone())
            ]
        );
        assert_eq!(pliki(&[ab, a]).unwrap(), wynik);
    }

    #[test]
    fn odcisk_liczy_formule_i_powtorzenia() {
        let t = Katalog::nowy();
        let a = zapisz(t.sciezka(), "a.txt", b"alfa");
        let b = zapisz(t.sciezka(), "b.txt", b"beta");
        assert_eq!(odcisk(&[a.clone(), b]).unwrap(), ("99b7a259c812".to_owned(), 2));
        assert_eq!(odcisk(&[]).unwrap(), ("e3b0c44298fc".to_owned(), 0));
        let (dwukrotnie, n) = odcisk(&[a.clone(), a.clone()]).unwrap();
        assert_eq!(n, 2);
        assert_ne!(dwukrotnie, "99b7a259c812");
        // plik systemowy podany wprost wchodzi do odcisku (POMIN dotyczy tylko ścieżek w katalogu)
        let ds = zapisz(t.sciezka(), ".DS_Store", b"x");
        assert_eq!(pliki(&[ds]).unwrap()[0].0, OsString::from(".DS_Store"));
    }

    #[test]
    fn brak_sciezki_daje_systemexit() {
        let t = Katalog::nowy();
        let brak = t.sciezka().join("nie-ma");
        let blad = pliki(std::slice::from_ref(&brak)).unwrap_err();
        match blad {
            Blad::Komunikat {
                rodzaj: Rodzaj::SystemExit,
                tekst,
            } => assert_eq!(tekst, format!("nie ma: {}", tekst_sciezki(&brak))),
            inne => panic!("oczekiwany SystemExit, jest {inne:?}"),
        }
    }

    #[test]
    fn przerwanie_w_pliki_i_odcisku() {
        let t = Katalog::nowy();
        let plik = zapisz(t.sciezka(), "duzy.bin", &vec![7u8; 128 * 1024]);
        let mut wywolania = 0;
        let blad = pliki_z_przerwaniem(&[t.sciezka().to_path_buf()], &mut || {
            wywolania += 1;
            if wywolania >= 2 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "stop"))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        let mut wywolania = 0;
        let blad = odcisk_z_przerwaniem(&[plik], &mut || {
            wywolania += 1;
            if wywolania >= 3 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "stop"))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        match blad {
            BladOdcisku::Rdzen(Blad::System { zrodlo, .. }) => {
                assert_eq!(zrodlo.kind(), io::ErrorKind::Interrupted)
            }
            inne => panic!("oczekiwany błąd systemu, jest {inne:?}"),
        }
        assert!(wywolania >= 3);
    }

    #[cfg(unix)]
    #[test]
    fn dowiazania_do_plikow_i_katalogow_wchodza_do_odcisku() {
        use std::os::unix::fs::symlink;

        let t = Katalog::nowy();
        let real = t.sciezka().join("real");
        zapisz(&real, "f.txt", b"x");
        let root = t.sciezka().join("root");
        fs::create_dir(&root).unwrap();
        symlink(real.join("f.txt"), root.join("linkfile")).unwrap();
        symlink(&real, root.join("linkdir")).unwrap();
        let wynik = pliki(std::slice::from_ref(&root)).unwrap();
        let rel: Vec<&str> = wynik.iter().map(|(r, _)| r.to_str().unwrap()).collect();
        assert_eq!(rel, ["root/linkdir/f.txt", "root/linkfile"]);
        // zmiana po zgodzie w katalogu za dowiązaniem to zmiana
        let zgoda = odcisk(std::slice::from_ref(&root)).unwrap().0;
        assert_eq!(odcisk(std::slice::from_ref(&root)).unwrap().0, zgoda);
        zapisz(&real, "nowy.js", b"y");
        assert_ne!(odcisk(std::slice::from_ref(&root)).unwrap().0, zgoda);
        // katalog-korzeń będący dowiązaniem jest czytany, jak Path.rglob na dowiązaniu
        let z_linku = pliki(&[root.join("linkdir")]).unwrap();
        let rel: Vec<&str> = z_linku.iter().map(|(r, _)| r.to_str().unwrap()).collect();
        assert_eq!(rel, ["linkdir/f.txt", "linkdir/nowy.js"]);
        // dowiązanie w kółko nie daje odcisku
        symlink(&root, real.join("petla")).unwrap();
        let blad = odcisk(std::slice::from_ref(&root)).unwrap_err();
        assert!(
            matches!(&blad, BladOdcisku::Rdzen(b) if b.to_string().contains("petla")),
            "{blad:?}"
        );
    }

    #[test]
    fn main_liczy_odcisk_i_porownuje_z_zgoda() {
        let t = Katalog::nowy();
        let plik = zapisz(t.sciezka(), "post.txt", b"tresc");
        let sciezka = plik.to_string_lossy().into_owned();
        let (odc, _) = odcisk(&[plik]).unwrap();
        assert_eq!(
            main("scripts/odcisk.py", &[&sciezka]).unwrap(),
            WynikMain::Kod {
                tekst: format!("odcisk: {odc} (1 plików)"),
                kod: 0,
            }
        );
        let z_gwiazdka = format!("  {}  ", odc.to_uppercase());
        assert_eq!(
            main("scripts/odcisk.py", &[&sciezka, "--sprawdz", &z_gwiazdka]).unwrap(),
            WynikMain::Kod {
                tekst: format!("✓ odcisk {odc} zgodny ze zgodą (1 plików)"),
                kod: 0,
            }
        );
        assert_eq!(
            main("scripts/odcisk.py", &[&sciezka, "--sprawdz", "000000000000"]).unwrap(),
            WynikMain::Kod {
                tekst: format!(
                    "✗ odcisk {odc} ≠ 000000000000 ze zgody: pliki zmieniły się po zgodzie, potrzebna nowa zgoda"
                ),
                kod: 1,
            }
        );
        // puste --sprawdz jest fałszywe jak w Pythonie, więc main wypisuje zwykły odcisk
        assert_eq!(
            main("scripts/odcisk.py", &[&sciezka, "--sprawdz="]).unwrap(),
            WynikMain::Kod {
                tekst: format!("odcisk: {odc} (1 plików)"),
                kod: 0,
            }
        );
    }

    #[test]
    fn main_blad_argumentow_i_pomoc() {
        assert_eq!(
            main("jarvo skrypt odcisk", &[]).unwrap(),
            WynikMain::BladArgumentow(
                "usage: jarvo skrypt odcisk [-h] [--sprawdz ODCISK] sciezki [sciezki ...]\n\
                 jarvo skrypt odcisk: error: the following arguments are required: sciezki"
                    .to_owned()
            )
        );
        assert_eq!(
            main("jarvo skrypt odcisk", &["--sprawdz"]).unwrap(),
            WynikMain::BladArgumentow(
                "usage: jarvo skrypt odcisk [-h] [--sprawdz ODCISK] sciezki [sciezki ...]\n\
                 jarvo skrypt odcisk: error: argument --sprawdz: expected one argument"
                    .to_owned()
            )
        );
        let pomoc = match main("jarvo skrypt odcisk", &["--help"]).unwrap() {
            WynikMain::Pomoc(tekst) => tekst,
            inne => panic!("oczekiwana pomoc, jest {inne:?}"),
        };
        assert!(pomoc.starts_with("usage: jarvo skrypt odcisk [-h] [--sprawdz ODCISK] sciezki [sciezki ...]\n\n"));
        assert!(pomoc.contains("Odcisk wersji plików"));
        assert!(pomoc.ends_with("zmieniły"));
        assert_eq!(
            main("jarvo skrypt odcisk", &["--=x"]).unwrap(),
            WynikMain::BladArgumentow(
                "usage: jarvo skrypt odcisk [-h] [--sprawdz ODCISK] sciezki [sciezki ...]\n\
                 jarvo skrypt odcisk: error: ambiguous option: --=x could match --help, --sprawdz"
                    .to_owned()
            )
        );
        let blad = main("jarvo skrypt odcisk", &["--", "-x"]).unwrap_err();
        assert!(matches!(
            blad,
            BladOdcisku::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::SystemExit,
                tekst
            }) if tekst == "nie ma: -x"
        ));
        // skrócona nazwa opcji jak w argparse
        let blad = main("jarvo skrypt odcisk", &["--spr", "abc", "brak"]).unwrap_err();
        assert!(matches!(
            blad,
            BladOdcisku::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::SystemExit,
                ..
            })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn niepoprawny_utf8_zachowuje_bajty_i_blad_kodowania() {
        use std::os::unix::ffi::OsStringExt;

        let t = Katalog::nowy();
        let paczka = t.sciezka().join("paczka");
        fs::create_dir(&paczka).unwrap();
        let nazwa = OsString::from_vec(b"wynik-\xff".to_vec());
        let plik = paczka.join(&nazwa);
        if let Err(e) = fs::write(&plik, b"tresc") {
            // APFS odrzuca takie nazwy przed zapisem. Sprawdź obie granice kodowania bez systemu plików.
            assert_eq!(e.raw_os_error(), Some(libc::EILSEQ));
            let mut rel = dolacz_skladowa(OsStr::new("paczka"), &nazwa);
            assert_eq!(zakoduj_rel(&rel), Err((13, 14)));
            rel.push(OsString::from_vec(vec![0xfe]));
            assert_eq!(zakoduj_rel(&rel), Err((13, 15)));
            return;
        }
        let lista = pliki(std::slice::from_ref(&paczka)).unwrap();
        assert_eq!(lista.len(), 1);
        let rel = lista[0].0.clone().into_vec();
        assert_eq!(rel, b"paczka/wynik-\xff");
        match odcisk(std::slice::from_ref(&paczka)).unwrap_err() {
            BladOdcisku::Kodowanie { tekst, start, koniec } => {
                assert_eq!(tekst.into_vec(), rel);
                assert_eq!((start, koniec), (13, 14));
            }
            inne => panic!("oczekiwany błąd kodowania, jest {inne:?}"),
        }
        let nazwa2 = OsString::from_vec(b"wynik-\xff\xfe".to_vec());
        fs::rename(&plik, paczka.join(&nazwa2)).unwrap();
        match odcisk(std::slice::from_ref(&paczka)).unwrap_err() {
            BladOdcisku::Kodowanie { start, koniec, .. } => assert_eq!((start, koniec), (13, 15)),
            inne => panic!("oczekiwany błąd kodowania, jest {inne:?}"),
        }
    }
}
