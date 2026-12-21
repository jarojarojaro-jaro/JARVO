//! Odcisk wersji plików, do której przypinamy zgodę A2 (publikacja, wdrożenie, wysyłka, wydatek).
//!
//! Zgoda człowieka dotyczy dokładnie tej wersji: wykonawca podaje odcisk, prosząc o zgodę, a przed akcją sprawdza,
//! że pliki się nie zmieniły. Poprawka po zgodzie zmienia odcisk, więc wymaga nowej zgody (za ECC
//! operator-approval-loop).
//!
//! Odcisk = pierwsze 12 znaków SHA-256 z listy (ścieżka względna, zawartość) wszystkich plików, posortowanej.
//! Pliki systemowe (.DS_Store, __pycache__, Thumbs.db) nie wchodzą do odcisku.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::blad::{Blad, Rodzaj};
use crate::fundament::sciezka::{nazwa_path, tekst_sciezki};
use crate::fundament::{skrot, sprawdz_przerwanie};
use crate::system;

/// Pliki systemowe pomijane w odcisku, gdy występują jako element ścieżki względnej katalogu.
pub const POMIN: [&str; 3] = [".DS_Store", "__pycache__", "Thumbs.db"];
/// Długość odcisku w znakach szesnastkowych.
pub const DLUGOSC: usize = 12;
/// Opis skryptu z oryginalnego modułu, używany przez `--help`.
pub const DOKUMENTACJA: &str = "\
Odcisk wersji plików, do której przypinamy zgodę A2 (publikacja, wdrożenie, wysyłka, wydatek).

Zgoda człowieka dotyczy dokładnie tej wersji: wykonawca podaje odcisk, prosząc o zgodę, a przed akcją sprawdza,
że pliki się nie zmieniły. Poprawka po zgodzie zmienia odcisk, więc wymaga nowej zgody (za ECC operator-approval-loop).

  python3 scripts/odcisk.py out/do-publikacji out/kalendarz.csv
  python3 scripts/odcisk.py out/site/dist --sprawdz 3f9c0a1b2d4e     # 0 = ta sama wersja, 1 = zmiana

Odcisk = pierwsze 12 znaków SHA-256 z listy (ścieżka względna, zawartość) wszystkich plików, posortowanej.
Pliki systemowe (.DS_Store, __pycache__) nie wchodzą do odcisku.";

/// Wynik `main`: normalne wypisanie z kodem albo żądanie zakończenia argparse (pomoc lub błąd argumentów).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikMain {
    /// Wypisz `tekst` na stdout i zwróć `kod` (0 albo 1).
    Kod { tekst: String, kod: i32 },
    /// `--help`: wypisz `tekst` na stdout i zakończ przez `SystemExit(0)`.
    Pomoc(String),
    /// Błąd argparse: wypisz `tekst` na stderr i zakończ przez `SystemExit(2)`.
    BladArgumentow(String),
}

fn w_pomin(nazwa: &str) -> bool {
    POMIN.contains(&nazwa)
}

/// Składowe ścieżki po normalizacji wielkości liter, w kolejności porównania `Path` w Pythonie 3.13.
fn klucz_sciezki(p: &Path) -> Vec<String> {
    let n = system::pathlib(p.as_os_str());
    #[cfg(unix)]
    {
        let b = system::bajty(n.as_os_str());
        if b == b"." {
            return Vec::new();
        }
        let (korzen, reszta) = if b.first() == Some(&b'/') {
            if b.get(1) != Some(&b'/') || b.get(2) == Some(&b'/') {
                (&b"/"[..], &b[1..])
            } else {
                (&b"//"[..], &b[2..])
            }
        } else {
            (&b""[..], b)
        };
        let mut wynik = Vec::new();
        if !korzen.is_empty() {
            wynik.push(String::from_utf8_lossy(korzen).into_owned());
        }
        wynik.extend(
            reszta
                .split(|&c| c == b'/')
                .filter(|c| !c.is_empty())
                .map(|c| String::from_utf8_lossy(c).into_owned()),
        );
        return wynik;
    }
    #[cfg(windows)]
    {
        use std::path::Component;

        let mut wynik = Vec::new();
        let mut komponenty = n.components().peekable();
        while let Some(czesc) = komponenty.next() {
            let tekst = match czesc {
                Component::Prefix(_) => {
                    let mut tekst = system::normcase(czesc.as_os_str()).to_string_lossy().into_owned();
                    if matches!(komponenty.peek(), Some(Component::RootDir)) {
                        komponenty.next();
                        let korzen = system::normcase(Component::RootDir.as_os_str()).to_string_lossy().into_owned();
                        tekst.push_str(&korzen);
                    }
                    tekst
                }
                Component::RootDir => system::normcase(czesc.as_os_str()).to_string_lossy().into_owned(),
                Component::Normal(_) => system::normcase(czesc.as_os_str()).to_string_lossy().into_owned(),
                Component::CurDir => continue,
                Component::ParentDir => "..".to_owned(),
            };
            wynik.push(tekst);
        }
        return wynik;
    }
}

fn zbierz_katalog(
    prefiks: &str,
    biezacy: &Path,
    wzgledna: &str,
    wynik: &mut Vec<(String, PathBuf)>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    let wpisy = match fs::read_dir(biezacy) {
        Ok(wpisy) => wpisy,
        Err(_) => return Ok(()),
    };
    for wpis in wpisy {
        sprawdz_przerwanie(&mut *przerwanie)?;
        let Ok(wpis) = wpis else {
            continue;
        };
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if w_pomin(&nazwa) {
            continue;
        }
        let dziecko = system::pathlib(wpis.path().as_os_str());
        let wzgledna_dziecka = if wzgledna.is_empty() {
            nazwa
        } else {
            format!("{wzgledna}/{nazwa}")
        };
        if let Ok(meta) = fs::metadata(&dziecko)
            && meta.is_file()
        {
            wynik.push((format!("{prefiks}/{wzgledna_dziecka}"), dziecko.clone()));
        }
        if let Ok(meta) = fs::symlink_metadata(&dziecko)
            && meta.file_type().is_dir()
        {
            zbierz_katalog(prefiks, &dziecko, &wzgledna_dziecka, wynik, &mut *przerwanie)?;
        }
    }
    Ok(())
}

/// Lista `(ścieżka względna, plik)` posortowana jak `sorted(out)` w Pythonie. Brak ścieżki to
/// `SystemExit("nie ma: ...")` (`Rodzaj::SystemExit`), a błędy odczytu katalogów są pomijane jak w `Path.rglob`.
pub fn pliki_z_przerwaniem(
    sciezki: &[PathBuf],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<(String, PathBuf)>, Blad> {
    let mut wynik: Vec<(String, PathBuf)> = Vec::new();
    for s in sciezki {
        sprawdz_przerwanie(&mut *przerwanie)?;
        let s = system::pathlib(s.as_os_str());
        match fs::metadata(&s) {
            Ok(meta) if meta.is_file() => {
                wynik.push((nazwa_path(&s), s));
            }
            Ok(meta) if meta.is_dir() => {
                let prefiks = nazwa_path(&s);
                zbierz_katalog(&prefiks, &s, "", &mut wynik, &mut *przerwanie)?;
            }
            _ => {
                return Err(Blad::komunikat(
                    Rodzaj::SystemExit,
                    format!("nie ma: {}", tekst_sciezki(&s)),
                ));
            }
        }
    }
    wynik.sort_by_cached_key(|(rel, p)| (rel.clone(), klucz_sciezki(p)));
    Ok(wynik)
}

/// Odcisk `(pierwsze 12 znaków hex, liczba plików)`: SHA-256 z `(ścieżka względna, NUL, SHA-256 treści)` kolejnych
/// plików. Pliki czytamy porcjami i sprawdzamy przerwanie sygnałem.
pub fn odcisk_z_przerwaniem(
    sciezki: &[PathBuf],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(String, usize), Blad> {
    let lista = pliki_z_przerwaniem(sciezki, &mut *przerwanie)?;
    let mut h = Sha256::new();
    for (rel, p) in &lista {
        sprawdz_przerwanie(&mut *przerwanie)?;
        h.update(rel.as_bytes());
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
pub fn main_z_przerwaniem(
    argv0: &str,
    argv: &[String],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, Blad> {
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
    use crate::testowe::Katalog;

    fn zapisz(katalog: &Path, rel: &str, tresc: &[u8]) -> PathBuf {
        let p = katalog.join(rel);
        if let Some(rodzic) = p.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        fs::write(&p, tresc).unwrap();
        p
    }

    fn pliki(sciezki: &[PathBuf]) -> Result<Vec<(String, PathBuf)>, Blad> {
        pliki_z_przerwaniem(sciezki, &mut || Ok(()))
    }

    fn odcisk(sciezki: &[PathBuf]) -> Result<(String, usize), Blad> {
        odcisk_z_przerwaniem(sciezki, &mut || Ok(()))
    }

    fn main(argv0: &str, argv: &[&str]) -> Result<WynikMain, Blad> {
        let argumenty: Vec<String> = argv.iter().map(|a| (*a).to_owned()).collect();
        main_z_przerwaniem(argv0, &argumenty, &mut || Ok(()))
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
        let rel: Vec<&str> = wynik.iter().map(|(r, _)| r.as_str()).collect();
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
        assert_eq!(pliki(&[pycache]).unwrap(), [("__pycache__/x.txt".to_owned(), wpis)]);
    }

    #[test]
    fn pliki_rozstrzyga_remisy_po_skladnikach_sciezki() {
        let t = Katalog::nowy();
        let a = zapisz(&t.sciezka().join("a"), "wynik.txt", b"a");
        let ab = zapisz(&t.sciezka().join("a-b"), "wynik.txt", b"b");
        let wynik = pliki(&[a.clone(), ab.clone()]).unwrap();
        assert_eq!(
            wynik,
            [("wynik.txt".to_owned(), a.clone()), ("wynik.txt".to_owned(), ab.clone())]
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
        assert_eq!(pliki(&[ds]).unwrap()[0].0, ".DS_Store");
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
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(wywolania >= 3);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_do_pliku_wchodzi_a_do_katalogu_nie_jest_otwierany() {
        use std::os::unix::fs::symlink;

        let t = Katalog::nowy();
        let real = t.sciezka().join("real");
        zapisz(&real, "f.txt", b"x");
        let root = t.sciezka().join("root");
        fs::create_dir(&root).unwrap();
        symlink(real.join("f.txt"), root.join("linkfile")).unwrap();
        symlink(&real, root.join("linkdir")).unwrap();
        let wynik = pliki(std::slice::from_ref(&root)).unwrap();
        let rel: Vec<&str> = wynik.iter().map(|(r, _)| r.as_str()).collect();
        assert_eq!(rel, ["root/linkfile"]);
        // katalog-korzeń będący dowiązaniem jest czytany, jak Path.rglob na dowiązaniu
        let z_linku = pliki(&[root.join("linkdir")]).unwrap();
        let rel: Vec<&str> = z_linku.iter().map(|(r, _)| r.as_str()).collect();
        assert_eq!(rel, ["linkdir/f.txt"]);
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
            main("odcisk.py", &[]).unwrap(),
            WynikMain::BladArgumentow(
                "usage: odcisk.py [-h] [--sprawdz ODCISK] sciezki [sciezki ...]\n\
                 odcisk.py: error: the following arguments are required: sciezki"
                    .to_owned()
            )
        );
        assert_eq!(
            main("odcisk.py", &["--sprawdz"]).unwrap(),
            WynikMain::BladArgumentow(
                "usage: odcisk.py [-h] [--sprawdz ODCISK] sciezki [sciezki ...]\n\
                 odcisk.py: error: argument --sprawdz: expected one argument"
                    .to_owned()
            )
        );
        let pomoc = match main("odcisk.py", &["--help"]).unwrap() {
            WynikMain::Pomoc(tekst) => tekst,
            inne => panic!("oczekiwana pomoc, jest {inne:?}"),
        };
        assert!(pomoc.starts_with("usage: odcisk.py [-h] [--sprawdz ODCISK] sciezki [sciezki ...]\n\n"));
        assert!(pomoc.contains("Odcisk wersji plików"));
        assert!(pomoc.ends_with("zmieniły"));
        assert_eq!(
            main("odcisk.py", &["--=x"]).unwrap(),
            WynikMain::BladArgumentow(
                "usage: odcisk.py [-h] [--sprawdz ODCISK] sciezki [sciezki ...]\n\
                 odcisk.py: error: ambiguous option: --=x could match --help, --sprawdz"
                    .to_owned()
            )
        );
        let blad = main("odcisk.py", &["--", "-x"]).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::SystemExit,
                tekst
            } if tekst == "nie ma: -x"
        ));
        // skrócona nazwa opcji jak w argparse
        let blad = main("odcisk.py", &["--spr", "abc", "brak"]).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::SystemExit,
                ..
            }
        ));
    }
}
