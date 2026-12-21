//! Pobieranie narzędzi z przypiętą sumą sha256 (docs/NATYWNIE.md, c3 i L03).
//!
//! Każdy plik ma w manifeście adres, sumę i rozmiar. Pobieramy przez HTTPS z weryfikacją certyfikatu, pokazujemy pasek
//! (procent, MB, prędkość), wznawiamy przerwane pobranie (nagłówek Range) i sprawdzamy sumę PRZED rozpakowaniem.
//! Rozpakowujemy do `<wersja>.new` i dopiero po sukcesie zmieniamy nazwę, więc przerwana instalacja nie zostawia
//! połowy narzędzia. Plik z inną sumą zatrzymuje instalację: niczego nie uruchamiamy bez zgodnej sumy. Po rozpakowaniu
//! manifest może usunąć zbędne pliki (`usun`) i zmienić nazwy (`zmien_nazwe`), zanim wersja trafi na swoje miejsce.

use std::fs::{self, File, OpenOptions};
use std::io::{self, IsTerminal, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use tar::EntryType;
use zip::HasZipMetadata;

use crate::blad::{Blad, Rodzaj};
use crate::przenosne::{self, czytaj_tekst, Kodowanie};
use crate::system;

/// Rozmiar kawałka czytanego z sieci i z pliku.
pub const PORCJA: usize = 1 << 16;
/// Nazwa programu w nagłówku User-Agent.
pub const AGENT: &str = "jarvo-instalator/1";
/// Najdłuższa treść wpisu-dowiązania w zipie (to ścieżka celu, nie dane).
pub const DOWIAZANIE_MAX: u64 = 4096;

/// Wywołanie zwrotne postępu: `(mam, razem, nazwa)`.
pub type Postep<'a, E> = &'a mut dyn FnMut(i64, i64, &str) -> Result<(), E>;

/// Wyjście paska postępu: strumień Pythona (`write`, `flush`, `isatty`) albo błąd standardowy w Ruście.
pub trait Wyjscie<E> {
    /// Czy wyjście jest terminalem (`isatty()`).
    fn isatty(&mut self) -> Result<bool, E>;
    /// Zapisuje tekst (`write(tekst)`).
    fn pisz(&mut self, tekst: &str) -> Result<(), E>;
    /// Opróżnia bufor (`flush()`).
    fn oproznij(&mut self) -> Result<(), E>;
}

/// Błąd standardowy jako wyjście paska postępu.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stderr;

impl<E: From<Blad>> Wyjscie<E> for Stderr {
    fn isatty(&mut self) -> Result<bool, E> {
        Ok(io::stderr().is_terminal())
    }

    fn pisz(&mut self, tekst: &str) -> Result<(), E> {
        let mut wyjscie = io::stderr().lock();
        wyjscie
            .write_all(tekst.as_bytes())
            .map_err(|e| E::from(Blad::bez_sciezki(e)))
    }

    fn oproznij(&mut self) -> Result<(), E> {
        io::stderr().flush().map_err(|e| E::from(Blad::bez_sciezki(e)))
    }
}

/// Opcje pobierania (poza adresem, celem, sumą i rozmiarem).
#[derive(Debug)]
pub struct OpcjePobierania<'a> {
    /// Nazwa w pasku i komunikatach (`None` albo pusta: nazwa pliku celu).
    pub nazwa: Option<&'a str>,
    /// Dodatkowe nagłówki HTTP (nadpisują `User-Agent`).
    pub naglowki: &'a [(String, String)],
    /// Liczba prób pobrania.
    pub proby: i64,
    /// Czy pokazywać pasek postępu.
    pub pasek: bool,
}

/// Opcje instalacji narzędzia albo modelu.
pub struct OpcjeInstalacji<'a, E> {
    /// Czy pokazywać pasek postępu.
    pub pasek: bool,
    /// Wyjście paska postępu.
    pub wyjscie: &'a mut dyn Wyjscie<E>,
    /// Czy usunąć archiwum zaraz po rozpakowaniu.
    pub usun_archiwum: bool,
    /// Wywołanie zwrotne postępu.
    pub postep: Option<Postep<'a, E>>,
}

impl<E> std::fmt::Debug for OpcjeInstalacji<'_, E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpcjeInstalacji")
            .field("pasek", &self.pasek)
            .field("usun_archiwum", &self.usun_archiwum)
            .field("ma_postep", &self.postep.is_some())
            .finish_non_exhaustive()
    }
}

/// Wpis narzędzia z manifestu używany przez `zainstaluj`.
#[derive(Debug, Clone, Default)]
pub struct WpisPliku {
    pub url: String,
    pub sha256: String,
    pub rozmiar: Option<i64>,
    pub format: Option<String>,
    pub usun_poziom: i64,
    pub nazwa_pliku: Option<String>,
    pub usun: Vec<String>,
    pub zmien_nazwe: Vec<(String, String)>,
}

/// Jeden plik modelu z manifestu.
#[derive(Debug, Clone, Default)]
pub struct PlikModelu {
    pub cel: String,
    pub url: String,
    pub sha256: String,
    pub rozmiar: Option<i64>,
}

/// Model z manifestu używany przez `zainstaluj_model`.
#[derive(Debug, Clone, Default)]
pub struct Model {
    pub katalog: String,
    pub pliki: Vec<PlikModelu>,
}

fn blad_pobierania(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Pobieranie, tekst)
}

fn blad_tar(e: io::Error) -> Blad {
    Blad::komunikat(Rodzaj::Tar, e.to_string())
}

fn blad_zip(e: zip::result::ZipError) -> Blad {
    Blad::komunikat(Rodzaj::BadZip, e.to_string())
}

fn hex(bajty: &[u8]) -> String {
    const ZNAKI: &[u8; 16] = b"0123456789abcdef";
    let mut wynik = String::with_capacity(bajty.len() * 2);
    for &b in bajty {
        wynik.push(char::from(ZNAKI[(b >> 4) as usize]));
        wynik.push(char::from(ZNAKI[(b & 0x0f) as usize]));
    }
    wynik
}

fn pierwsze(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn skroc(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Suma SHA-256 pliku (małymi literami).
pub fn sha256_pliku(p: &Path) -> Result<String, Blad> {
    let mut plik = File::open(p).map_err(|e| Blad::systemu(e, p))?;
    let mut h = Sha256::new();
    let mut bufor = vec![0u8; 1 << 20];
    loop {
        let n = plik.read(&mut bufor).map_err(Blad::bez_sciezki)?;
        if n == 0 {
            break;
        }
        h.update(&bufor[..n]);
    }
    Ok(hex(h.finalize().as_slice()))
}

struct Pasek<'a, E> {
    nazwa: String,
    razem: Option<i64>,
    mam: i64,
    wyjscie: &'a mut dyn Wyjscie<E>,
    tty: bool,
    t0: Instant,
    ostatni: Option<Instant>,
    ostatni_proc: i64,
    start: i64,
}

impl<'a, E: From<Blad>> Pasek<'a, E> {
    fn nowy(
        nazwa: String,
        razem: Option<i64>,
        start: i64,
        wyjscie: &'a mut dyn Wyjscie<E>,
    ) -> Result<Self, E> {
        let tty = wyjscie.isatty()?;
        Ok(Pasek {
            nazwa,
            razem: razem.filter(|&r| r != 0),
            mam: start,
            wyjscie,
            tty,
            t0: Instant::now(),
            ostatni: None,
            ostatni_proc: -10,
            start,
        })
    }

    fn dodaj(&mut self, n: i64) -> Result<(), E> {
        self.mam += n;
        let teraz = Instant::now();
        if self.tty {
            if let Some(ostatni) = self.ostatni {
                if teraz.duration_since(ostatni).as_secs_f64() < 0.2 {
                    return Ok(());
                }
            }
        }
        let proc = self
            .razem
            .map(|r| ((self.mam as f64) * 100.0 / (r as f64)) as i64);
        if !self.tty && proc.is_none_or(|p| p < self.ostatni_proc + 10) {
            return Ok(());
        }
        self.ostatni = Some(teraz);
        if let Some(p) = proc {
            self.ostatni_proc = p;
        }
        self.pisz(false)
    }

    fn pisz(&mut self, koniec: bool) -> Result<(), E> {
        let mb = self.mam as f64 / 1e6;
        let szybkosc =
            (self.mam - self.start) as f64 / 1e6 / self.t0.elapsed().as_secs_f64().max(1e-6);
        let tekst = if let Some(razem) = self.razem {
            format!(
                "  {}: {:3}%  {:7.1}/{:.1} MB  {:5.1} MB/s",
                self.nazwa,
                self.mam.saturating_mul(100) / razem,
                mb,
                razem as f64 / 1e6,
                szybkosc
            )
        } else {
            format!("  {}: {:7.1} MB  {:5.1} MB/s", self.nazwa, mb, szybkosc)
        };
        let mut wynik = String::new();
        if self.tty {
            wynik.push('\r');
            wynik.push_str(&tekst);
            if koniec {
                wynik.push('\n');
            }
        } else {
            wynik.push_str(&tekst);
            wynik.push('\n');
        }
        self.wyjscie.pisz(&wynik)?;
        self.wyjscie.oproznij()
    }

    fn koniec(&mut self) -> Result<(), E> {
        if self.tty || self.ostatni_proc < 100 {
            self.pisz(true)?;
        }
        Ok(())
    }
}

struct Kontekst<'a, E> {
    rozmiar: Option<i64>,
    nazwa: String,
    pasek: bool,
    wyjscie: &'a mut dyn Wyjscie<E>,
    postep: Option<Postep<'a, E>>,
}

enum WynikProby {
    Udalo,
    Http(u16),
    Transport(String),
}

fn reborrow_postep<'b, 'a, E>(
    p: &'b mut Option<&'a mut dyn FnMut(i64, i64, &str) -> Result<(), E>>,
) -> Option<&'b mut dyn FnMut(i64, i64, &str) -> Result<(), E>> {
    match p {
        Some(f) => Some(&mut **f),
        None => None,
    }
}

fn parse_int_py(s: &str) -> Result<i64, Blad> {
    let t = system::py_strip(s);
    t.parse::<i64>().map_err(|_| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "invalid literal for int() with base 10: {}",
                system::repr_napisu(s)
            ),
        )
    })
}

fn blad_transportu(blad: Blad) -> String {
    skroc(&blad.to_string(), 200)
}

fn strumien<E: From<Blad>>(
    odp: ureq::Response,
    mut mam: i64,
    czesc: &Path,
    kontekst: &mut Kontekst<'_, E>,
) -> Result<WynikProby, E> {
    if mam != 0 && odp.status() != 206 {
        mam = 0;
    }
    let dlugosc = match odp.header("Content-Length") {
        Some(h) if !h.is_empty() => match parse_int_py(h) {
            Ok(v) => v,
            Err(b) => return Ok(WynikProby::Transport(blad_transportu(b))),
        },
        _ => 0,
    };
    let razem = kontekst.rozmiar.or_else(|| {
        let r = dlugosc + mam;
        (r != 0).then_some(r)
    });
    let nazwa = kontekst.nazwa.clone();
    let mut pasek_obj = if kontekst.pasek {
        Some(Pasek::nowy(
            nazwa.clone(),
            razem,
            mam,
            &mut *kontekst.wyjscie,
        )?)
    } else {
        None
    };
    let mut bylo = mam;
    let mut ostatni_cb: Option<Instant> = None;
    if let Some(cb) = kontekst.postep.as_deref_mut() {
        cb(bylo, razem.unwrap_or(0), &nazwa)?;
    }
    let mut opcje = OpenOptions::new();
    opcje.write(true).create(true);
    if mam != 0 {
        opcje.append(true);
    } else {
        opcje.truncate(true);
    }
    let mut plik = match opcje.open(czesc) {
        Ok(p) => p,
        Err(e) => {
            return Ok(WynikProby::Transport(blad_transportu(Blad::systemu(
                e, czesc,
            ))));
        }
    };
    let mut reader = odp.into_reader();
    let mut bufor = vec![0u8; PORCJA];
    loop {
        let n = match reader.read(&mut bufor) {
            Ok(n) => n,
            Err(e) => return Ok(WynikProby::Transport(skroc(&e.to_string(), 200))),
        };
        if n == 0 {
            break;
        }
        if let Err(e) = plik.write_all(&bufor[..n]) {
            return Ok(WynikProby::Transport(blad_transportu(Blad::systemu(
                e, czesc,
            ))));
        }
        bylo += n as i64;
        if let Some(p) = pasek_obj.as_mut() {
            p.dodaj(n as i64)?;
        }
        if let Some(cb) = kontekst.postep.as_deref_mut() {
            let teraz = Instant::now();
            let wyslij = match ostatni_cb {
                None => true,
                Some(o) => teraz.duration_since(o).as_secs_f64() >= 0.25,
            };
            if wyslij {
                ostatni_cb = Some(teraz);
                cb(bylo, razem.unwrap_or(0), &nazwa)?;
            }
        }
    }
    drop(plik);
    if let Some(p) = pasek_obj.as_mut() {
        p.koniec()?;
    }
    if let Some(cb) = kontekst.postep.as_deref_mut() {
        cb(bylo, razem.unwrap_or(bylo), &nazwa)?;
    }
    Ok(WynikProby::Udalo)
}

/// Pobiera `url` do `cel` i sprawdza sumę. Plik już obecny z dobrą sumą = bez pobierania. Zwraca `cel`.
pub fn pobierz<E: From<Blad>>(
    url: &str,
    cel: &Path,
    sha256: &str,
    rozmiar: Option<i64>,
    opcje: &OpcjePobierania<'_>,
    wyjscie: &mut dyn Wyjscie<E>,
    postep: Option<Postep<'_, E>>,
) -> Result<PathBuf, E> {
    let cel = system::pathlib(cel.as_os_str());
    let sha256 = system::py_strip(&sha256.to_lowercase()).to_owned();
    let rozmiar = rozmiar.filter(|&r| r != 0);
    let etykieta = opcje
        .nazwa
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| system::nazwa(&cel).to_string_lossy().into_owned());
    if sha256.chars().count() != 64 {
        return Err(E::from(blad_pobierania(format!(
            "{etykieta}: w manifeście brak pełnej sumy sha256"
        ))));
    }
    if !(url.starts_with("https://")
        || url.starts_with("http://127.0.0.1:")
        || url.starts_with("http://localhost:"))
    {
        return Err(E::from(blad_pobierania(format!(
            "{etykieta}: tylko adresy https (dostałem {}…)",
            pierwsze(url, 40)
        ))));
    }
    if cel.is_file() && sha256_pliku(&cel).map_err(E::from)? == sha256 {
        if let Some(cb) = postep {
            let rozm = match rozmiar {
                Some(r) => r,
                None => cel
                    .metadata()
                    .map_err(|e| E::from(Blad::systemu(e, &cel)))?
                    .len() as i64,
            };
            cb(rozm, rozm, &etykieta)?;
        }
        return Ok(cel);
    }
    if let Some(rodzic) = cel.parent() {
        if !rodzic.as_os_str().is_empty() {
            fs::create_dir_all(rodzic).map_err(|e| E::from(Blad::systemu(e, rodzic)))?;
        }
    }
    let mut nazwa_czesci = system::nazwa(&cel).to_os_string();
    nazwa_czesci.push(".czesc");
    let czesc = cel.with_file_name(nazwa_czesci);
    let mut ostatni_blad = String::new();
    let mut sukces = false;
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(60))
        .redirects(10)
        .build();
    let mut kontekst = Kontekst {
        rozmiar,
        nazwa: etykieta.clone(),
        pasek: opcje.pasek,
        wyjscie,
        postep,
    };
    for proba in 0..opcje.proby {
        let mut mam = if czesc.exists() {
            fs::metadata(&czesc)
                .map_err(|e| E::from(Blad::systemu(e, &czesc)))?
                .len() as i64
        } else {
            0
        };
        if let Some(r) = rozmiar {
            if mam > r {
                fs::remove_file(&czesc).map_err(|e| E::from(Blad::systemu(e, &czesc)))?;
                mam = 0;
            }
        }
        let mut zadanie = agent.get(url).set("User-Agent", AGENT);
        for (klucz, wartosc) in opcje.naglowki {
            zadanie = zadanie.set(klucz, wartosc);
        }
        if mam != 0 {
            zadanie = zadanie.set("Range", &format!("bytes={mam}-"));
        }
        let wynik_proby = match zadanie.call() {
            Ok(odp) => match strumien(odp, mam, &czesc, &mut kontekst) {
                Ok(w) => w,
                Err(e) => return Err(e),
            },
            Err(ureq::Error::Status(kod, _)) => WynikProby::Http(kod),
            Err(inne) => WynikProby::Transport(skroc(&inne.to_string(), 200)),
        };
        match wynik_proby {
            WynikProby::Udalo => {
                sukces = true;
                break;
            }
            WynikProby::Http(kod) => {
                if kod == 416 && czesc.exists() {
                    sukces = true;
                    break;
                }
                ostatni_blad = format!("HTTP {kod}");
                if matches!(kod, 401 | 403 | 404) {
                    return Err(E::from(blad_pobierania(format!(
                        "{etykieta}: {ostatni_blad} dla {url}"
                    ))));
                }
            }
            WynikProby::Transport(tekst) => {
                ostatni_blad = tekst;
            }
        }
        if proba + 1 < opcje.proby {
            let sekundy = if proba >= 5 { 30 } else { 1_i64 << proba };
            std::thread::sleep(Duration::from_secs(sekundy as u64));
        }
    }
    if !sukces {
        return Err(E::from(blad_pobierania(format!(
            "{etykieta}: nie udało się pobrać ({ostatni_blad})"
        ))));
    }
    let suma = sha256_pliku(&czesc).map_err(E::from)?;
    if suma != sha256 {
        match fs::remove_file(&czesc) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(E::from(Blad::systemu(e, &czesc))),
        }
        return Err(E::from(blad_pobierania(format!(
            "{etykieta}: suma sha256 się nie zgadza (jest {}…, ma być {}…). Plik usunięty, niczego nie uruchomiłem.",
            pierwsze(&suma, 12),
            pierwsze(&sha256, 12)
        ))));
    }
    zamien_os(&czesc, &cel).map_err(|e| E::from(Blad::systemu2(e, &czesc, &cel)))?;
    Ok(cel)
}

/// Czy ścieżka leży w katalogu, bez względu na wielkość liter na Windows (`_wewnatrz`).
pub fn wewnatrz(katalog: &Path, sciezka: &Path) -> Result<bool, Blad> {
    let k = system::normcase(
        &system::abspath(katalog.as_os_str())
            .map_err(Blad::bez_sciezki)?
            .into_os_string(),
    );
    let s = system::normcase(
        &system::abspath(sciezka.as_os_str())
            .map_err(Blad::bez_sciezki)?
            .into_os_string(),
    );
    let kb = system::bajty(&k);
    let sb = system::bajty(&s);
    if sb == kb {
        return Ok(true);
    }
    let sep = if cfg!(windows) { b'\\' } else { b'/' };
    let mut koniec = kb.len();
    while koniec > 0 && kb[koniec - 1] == sep {
        koniec -= 1;
    }
    let mut prefiks = kb[..koniec].to_vec();
    prefiks.push(sep);
    Ok(sb.starts_with(&prefiks))
}

/// Ścieżka z manifestu albo z dowiązania: względna, bez „..” i bez litery dysku (`_wzgledna`).
pub fn wzgledna(rel: &str) -> bool {
    let r = rel.replace('\\', "/");
    !r.is_empty() && !r.starts_with('/') && !r.contains(':') && !r.split('/').any(|c| c == "..")
}

/// Bezpieczna ścieżka w katalogu: rozwiązuje `katalog / nazwa` i pilnuje, żeby nie wyszła poza `katalog`.
pub fn w_srodku(katalog: &Path, nazwa: &str) -> Result<PathBuf, Blad> {
    let katalog = system::pathlib(katalog.as_os_str());
    let polaczona = system::join(katalog.as_os_str(), std::ffi::OsStr::new(nazwa));
    let cel = system::realpath(polaczona.as_os_str()).map_err(|e| Blad::systemu(e, &polaczona))?;
    if cel != katalog && !cel.parents().any(|p| p == katalog) {
        return Err(blad_pobierania(format!(
            "archiwum próbuje pisać poza katalog: {nazwa}"
        )));
    }
    Ok(cel)
}

fn utworz_katalogi(p: &Path) -> Result<(), Blad> {
    if p.as_os_str().is_empty() {
        return Ok(());
    }
    fs::create_dir_all(p).map_err(|e| Blad::systemu(e, p))
}

fn popraw_prawa(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o600));
    }
    #[cfg(windows)]
    {
        if let Ok(meta) = fs::metadata(p) {
            let mut prawa = meta.permissions();
            prawa.set_readonly(false);
            let _ = fs::set_permissions(p, prawa);
        }
    }
}

fn usun_plik_os(p: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        system::windows::usun_plik(p)
    }
    #[cfg(unix)]
    {
        fs::remove_file(p)
    }
}

fn zamien_os(z: &Path, na: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        system::windows::zamien(z, na)
    }
    #[cfg(unix)]
    {
        fs::rename(z, na)
    }
}

fn usun_z_ponowieniem(sciezka: &Path, katalog: bool) -> Result<(), Blad> {
    let pierwsza = if katalog {
        fs::remove_dir(sciezka)
    } else {
        usun_plik_os(sciezka)
    };
    if pierwsza.is_ok() {
        return Ok(());
    }
    popraw_prawa(sciezka);
    let druga = if katalog {
        fs::remove_dir(sciezka)
    } else {
        usun_plik_os(sciezka)
    };
    druga.map_err(|e| Blad::systemu(e, sciezka))
}

fn usun_drzewo_wew(p: &Path) -> Result<(), Blad> {
    let wpisy = match fs::read_dir(p) {
        Ok(w) => w,
        Err(_) => {
            popraw_prawa(p);
            fs::read_dir(p).map_err(|e| Blad::systemu(e, p))?
        }
    };
    let mut lista = Vec::new();
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, p))?;
        lista.push(wpis.path());
    }
    for sciezka in lista {
        let meta = match fs::symlink_metadata(&sciezka) {
            Ok(m) => m,
            Err(_) => {
                popraw_prawa(&sciezka);
                fs::symlink_metadata(&sciezka).map_err(|e| Blad::systemu(e, &sciezka))?
            }
        };
        if meta.file_type().is_symlink() || przenosne::jest_dowiazaniem(&sciezka) {
            if let Err(e) = przenosne::usun_dowiazanie(&sciezka) {
                popraw_prawa(&sciezka);
                przenosne::usun_dowiazanie(&sciezka).map_err(|_| e)?;
            }
        } else if meta.is_dir() {
            usun_drzewo_wew(&sciezka)?;
            usun_z_ponowieniem(&sciezka, true)?;
        } else {
            usun_z_ponowieniem(&sciezka, false)?;
        }
    }
    Ok(())
}

/// `shutil.rmtree` z ponowieniem po zdjęciu atrybutu tylko do odczytu.
pub fn usun_drzewo(p: &Path) -> Result<(), Blad> {
    let p = system::pathlib(p.as_os_str());
    let meta = fs::symlink_metadata(&p).map_err(|e| Blad::systemu(e, &p))?;
    if meta.file_type().is_symlink() {
        return Err(Blad::bez_sciezki(io::Error::other(
            "Cannot call rmtree on a symbolic link",
        )));
    }
    if !meta.is_dir() {
        // rmtree na pliku: Python woła scandir, czyli NotADirectoryError z nazwą pliku
        return fs::read_dir(&p)
            .map(|_| ())
            .map_err(|e| Blad::systemu(e, &p));
    }
    usun_drzewo_wew(&p)?;
    usun_z_ponowieniem(&p, true)
}

fn ustaw_czasy_pliku(plik: &File, meta: &fs::Metadata) -> io::Result<()> {
    let dostep = meta.accessed()?;
    let modyfikacja = meta.modified()?;
    plik.set_times(
        fs::FileTimes::new()
            .set_accessed(dostep)
            .set_modified(modyfikacja),
    )
}

fn kopiuj_plik(zrodlo: &Path, cel: &Path) -> Result<(), Blad> {
    let mut zrodlo_plik = File::open(zrodlo).map_err(|e| Blad::systemu(e, zrodlo))?;
    let meta = zrodlo_plik.metadata().map_err(|e| Blad::systemu(e, zrodlo))?;
    let mut cel_plik = File::create(cel).map_err(|e| Blad::systemu(e, cel))?;
    io::copy(&mut zrodlo_plik, &mut cel_plik).map_err(|e| Blad::systemu(e, cel))?;
    ustaw_czasy_pliku(&cel_plik, &meta).map_err(|e| Blad::systemu(e, cel))?;
    cel_plik
        .set_permissions(meta.permissions())
        .map_err(|e| Blad::systemu(e, cel))
}

fn kopiuj_drzewo(zrodlo: &Path, cel: &Path) -> Result<(), Blad> {
    utworz_katalogi(cel)?;
    let wpisy = fs::read_dir(zrodlo).map_err(|e| Blad::systemu(e, zrodlo))?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, zrodlo))?;
        let nazwa = wpis.file_name();
        let z = zrodlo.join(&nazwa);
        let c = cel.join(&nazwa);
        let meta = fs::metadata(&z).map_err(|e| Blad::systemu(e, &z))?;
        if meta.is_dir() {
            kopiuj_drzewo(&z, &c)?;
        } else {
            kopiuj_plik(&z, &c)?;
        }
    }
    let meta = fs::metadata(zrodlo).map_err(|e| Blad::systemu(e, zrodlo))?;
    let _ = fs::set_permissions(cel, meta.permissions());
    Ok(())
}

fn kopiuj_cele(dowiazania: &[(PathBuf, PathBuf)], katalogi: bool) -> Result<(), Blad> {
    let mut zostale: Vec<(PathBuf, PathBuf)> = dowiazania.to_vec();
    while !zostale.is_empty() {
        let ile = zostale.len();
        let mut reszta = Vec::new();
        for (cel, docelowy) in zostale {
            if docelowy.is_file() {
                if let Some(rodzic) = cel.parent() {
                    utworz_katalogi(rodzic)?;
                }
                kopiuj_plik(&docelowy, &cel)?;
            } else if docelowy.is_dir() && katalogi {
                if wewnatrz(&docelowy, &cel)? {
                    return Err(blad_pobierania(format!(
                        "archiwum: dowiązanie {} wskazuje katalog, w którym leży (pętla)",
                        system::nazwa(&cel).to_string_lossy()
                    )));
                }
                kopiuj_drzewo(&docelowy, &cel)?;
            } else {
                reszta.push((cel, docelowy));
            }
        }
        if reszta.len() == ile {
            return Ok(());
        }
        zostale = reszta;
    }
    Ok(())
}

fn przytnij(n: &str, usun_poziom: i64) -> Option<String> {
    let podmienione = n.replace('\\', "/");
    let czesci: Vec<&str> = podmienione
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .collect();
    let start = if usun_poziom >= 0 {
        usize::try_from(usun_poziom)
            .unwrap_or(usize::MAX)
            .min(czesci.len())
    } else {
        let a = usize::try_from(usun_poziom.unsigned_abs()).unwrap_or(usize::MAX);
        czesci.len().saturating_sub(a)
    };
    let wybrane = &czesci[start..];
    if wybrane.is_empty() {
        None
    } else {
        Some(wybrane.join("/"))
    }
}

fn rozpakuj_zip(archiwum: &Path, katalog: &Path, usun_poziom: i64) -> Result<(), Blad> {
    let plik = File::open(archiwum).map_err(|e| Blad::systemu(e, archiwum))?;
    let mut archiwum_zip = zip::ZipArchive::new(plik).map_err(blad_zip)?;
    let mut dowiazania: Vec<(PathBuf, String, String)> = Vec::new();
    for i in 0..archiwum_zip.len() {
        let mut info = archiwum_zip.by_index(i).map_err(blad_zip)?;
        let nazwa_oryginalna = info.name().to_owned();
        let Some(rel) = przytnij(&nazwa_oryginalna, usun_poziom) else {
            continue;
        };
        let cel = w_srodku(katalog, &rel)?;
        let tryb = info.get_metadata().external_attributes >> 16;
        if (tryb & 0o170000) == 0o120000 {
            let rozmiar = info.size();
            if rozmiar > DOWIAZANIE_MAX {
                return Err(blad_pobierania(format!(
                    "archiwum: dowiązanie {rel} ma {rozmiar} B zamiast ścieżki celu"
                )));
            }
            let mut dane = Vec::new();
            info.read_to_end(&mut dane)
                .map_err(|e| Blad::komunikat(Rodzaj::BadZip, e.to_string()))?;
            let tekst = String::from_utf8_lossy(&dane).into_owned();
            dowiazania.push((cel, rel, tekst));
            continue;
        }
        if info.is_dir() || (tryb & 0o170000) == 0o040000 {
            utworz_katalogi(&cel)?;
            continue;
        }
        if let Some(rodzic) = cel.parent() {
            utworz_katalogi(rodzic)?;
        }
        let mut wyjscie = File::create(&cel).map_err(|e| Blad::systemu(e, &cel))?;
        let mut bufor = vec![0u8; PORCJA];
        loop {
            let n = info
                .read(&mut bufor)
                .map_err(|e| Blad::komunikat(Rodzaj::BadZip, e.to_string()))?;
            if n == 0 {
                break;
            }
            wyjscie
                .write_all(&bufor[..n])
                .map_err(|e| Blad::systemu(e, &cel))?;
        }
        drop(wyjscie);
        #[cfg(unix)]
        if (tryb & 0o777) != 0 {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&cel, fs::Permissions::from_mode(tryb & 0o755))
                .map_err(|e| Blad::systemu(e, &cel))?;
        }
        #[cfg(not(unix))]
        let _ = tryb;
    }
    let mut kopie: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (cel, rel, tekst_org) in &dowiazania {
        let tekst = tekst_org.replace('\\', "/");
        let rodzic = cel.parent().unwrap_or_else(|| Path::new(""));
        let polaczone = system::join(rodzic.as_os_str(), std::ffi::OsStr::new(&tekst));
        let docelowy = system::normpath(polaczone.as_os_str());
        if system::py_strip(&tekst).is_empty() || tekst.contains('\0') {
            return Err(blad_pobierania(format!(
                "archiwum: dowiązanie {rel} bez celu"
            )));
        }
        if tekst.starts_with('/') || tekst.contains(':') || !wewnatrz(katalog, &docelowy)? {
            return Err(blad_pobierania(format!(
                "archiwum: dowiązanie {rel} → {tekst} wskazuje poza katalog"
            )));
        }
        if cfg!(windows) {
            kopie.push((cel.clone(), docelowy));
            continue;
        }
        #[cfg(unix)]
        {
            utworz_katalogi(rodzic)?;
            if fs::symlink_metadata(cel).is_ok() {
                return Err(blad_pobierania(format!(
                    "archiwum: dowiązanie {rel} zastępuje inny wpis"
                )));
            }
            std::os::unix::fs::symlink(&tekst, cel).map_err(|e| Blad::systemu(e, cel))?;
        }
        #[cfg(windows)]
        {
            let _ = (&cel, &docelowy);
        }
    }
    if !cfg!(windows) {
        for (cel, rel, tekst) in &dowiazania {
            let prawdziwy = system::realpath(cel.as_os_str()).map_err(Blad::bez_sciezki)?;
            if !wewnatrz(katalog, &prawdziwy)? {
                return Err(blad_pobierania(format!(
                    "archiwum: dowiązanie {rel} → {tekst} wskazuje poza katalog"
                )));
            }
        }
    }
    kopiuj_cele(&kopie, true)
}

fn posix_dirname(s: &str) -> &str {
    match s.rfind('/') {
        Some(i) => &s[..i],
        None => "",
    }
}

fn posix_join(a: &str, b: &str) -> String {
    if b.starts_with('/') || a.is_empty() {
        b.to_owned()
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

fn posix_normpath(p: &str) -> String {
    if p.is_empty() {
        return ".".to_owned();
    }
    let absolutna = p.starts_with('/');
    let podwojny = p.starts_with("//") && !p.starts_with("///");
    let mut czesci: Vec<&str> = Vec::new();
    for c in p.split('/') {
        if c.is_empty() || c == "." {
            continue;
        }
        if c == ".." {
            if let Some(ostatni) = czesci.last() {
                if *ostatni != ".." {
                    czesci.pop();
                    continue;
                }
            }
            if !absolutna {
                czesci.push(c);
            }
        } else {
            czesci.push(c);
        }
    }
    let korzen = if podwojny {
        "//"
    } else if absolutna {
        "/"
    } else {
        ""
    };
    let wynik = format!("{korzen}{}", czesci.join("/"));
    if wynik.is_empty() { ".".to_owned() } else { wynik }
}

fn w_dest(dest: &Path, sciezka: &Path) -> bool {
    let d = system::normcase(dest.as_os_str());
    let s = system::normcase(sciezka.as_os_str());
    let d = Path::new(&d);
    let s = Path::new(&s);
    s == d || s.starts_with(d)
}

fn otworz_tar(plik: File) -> io::Result<Box<dyn Read>> {
    let mut plik = plik;
    let mut magic = [0u8; 6];
    let n = plik.read(&mut magic)?;
    plik.seek(SeekFrom::Start(0))?;
    if n >= 2 && magic[..2] == [0x1f, 0x8b] {
        Ok(Box::new(flate2::read::MultiGzDecoder::new(plik)))
    } else if n >= 3 && &magic[..3] == b"BZh" {
        Ok(Box::new(bzip2::read::MultiBzDecoder::new(plik)))
    } else if n >= 6 && magic == [0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00] {
        Ok(Box::new(liblzma::read::XzDecoder::new_multi_decoder(plik)))
    } else {
        Ok(Box::new(plik))
    }
}

struct CzlonTar {
    nazwa: String,
    linkname: String,
    typ: EntryType,
    mode: Option<u32>,
}

fn filtruj_tar(
    nazwa: String,
    linkname_org: String,
    typ: EntryType,
    mode_org: u32,
    dest: &Path,
) -> Result<CzlonTar, Blad> {
    let name = if nazwa.starts_with('/') || (cfg!(windows) && nazwa.starts_with('\\')) {
        let wyciete = if cfg!(windows) {
            nazwa.trim_start_matches(|c| c == '/' || c == '\\')
        } else {
            nazwa.trim_start_matches('/')
        };
        wyciete.to_owned()
    } else {
        nazwa
    };
    if system::isabs(std::ffi::OsStr::new(&name)) {
        return Err(blad_pobierania(format!(
            "archiwum: member {} has an absolute path",
            system::repr_napisu(&name)
        )));
    }
    let polaczona = system::join(dest.as_os_str(), std::ffi::OsStr::new(&name));
    let target_sciezka = system::realpath(polaczona.as_os_str()).map_err(Blad::bez_sciezki)?;
    if !w_dest(dest, &target_sciezka) {
        return Err(blad_pobierania(format!(
            "archiwum: {} would be extracted to {}, which is outside the destination",
            system::repr_napisu(&name),
            system::repr_napisu(&target_sciezka.to_string_lossy())
        )));
    }
    let jest_reg = matches!(
        typ,
        EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse
    );
    let jest_lnk = typ == EntryType::Link;
    let jest_sym = typ == EntryType::Symlink;
    let jest_dir = typ == EntryType::Directory;
    let mut mode = mode_org & 0o755;
    let mode_wynik = if jest_reg || jest_lnk {
        if mode & 0o100 == 0 {
            mode &= !0o111;
        }
        mode |= 0o600;
        Some(mode)
    } else if jest_dir || jest_sym {
        None
    } else {
        return Err(blad_pobierania(format!(
            "archiwum: {} is a special file",
            system::repr_napisu(&name)
        )));
    };
    let mut linkname = linkname_org;
    if jest_lnk || jest_sym {
        if system::isabs(std::ffi::OsStr::new(&linkname)) {
            return Err(blad_pobierania(format!(
                "archiwum: {} is a link to an absolute path",
                system::repr_napisu(&name)
            )));
        }
        if target_sciezka == dest {
            return Err(blad_pobierania(format!(
                "archiwum: {} would be extracted to {}, which is outside the destination",
                system::repr_napisu(&name),
                system::repr_napisu(&target_sciezka.to_string_lossy())
            )));
        }
        let znormalizowany = system::normpath(std::ffi::OsStr::new(&linkname));
        linkname = znormalizowany.to_string_lossy().into_owned();
        let link_target = if jest_sym {
            let dir = Path::new(&name)
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default();
            let baza = if dir.as_os_str().is_empty() {
                dest.to_path_buf()
            } else {
                system::join(dest.as_os_str(), dir.as_os_str())
            };
            system::join(baza.as_os_str(), std::ffi::OsStr::new(&linkname))
        } else {
            system::join(dest.as_os_str(), std::ffi::OsStr::new(&linkname))
        };
        let link_target = system::realpath(link_target.as_os_str()).map_err(Blad::bez_sciezki)?;
        if !w_dest(dest, &link_target) {
            return Err(blad_pobierania(format!(
                "archiwum: {} would link to {}, which is outside the destination",
                system::repr_napisu(&name),
                system::repr_napisu(&link_target.to_string_lossy())
            )));
        }
    }
    Ok(CzlonTar {
        nazwa: name,
        linkname,
        typ,
        mode: mode_wynik,
    })
}

fn ustaw_tryb(p: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(mode))
    }
    #[cfg(windows)]
    {
        let mut prawa = fs::metadata(p)?.permissions();
        prawa.set_readonly(mode & 0o200 == 0);
        fs::set_permissions(p, prawa)
    }
}

fn ustaw_czasy_sciezki(p: &Path, mtime: u64) -> io::Result<()> {
    let Some(czas) = UNIX_EPOCH.checked_add(Duration::from_secs(mtime)) else {
        return Ok(());
    };
    #[cfg(unix)]
    let plik = if p.is_dir() {
        File::open(p)?
    } else {
        OpenOptions::new().write(true).open(p)?
    };
    #[cfg(windows)]
    let plik = {
        if p.is_dir() {
            return Ok(());
        }
        OpenOptions::new().write(true).open(p)?
    };
    plik.set_times(
        fs::FileTimes::new()
            .set_accessed(czas)
            .set_modified(czas),
    )
}

fn rozpakuj_tar(archiwum: &Path, katalog: &Path, usun_poziom: i64) -> Result<(), Blad> {
    let plik = File::open(archiwum).map_err(|e| Blad::systemu(e, archiwum))?;
    let reader = otworz_tar(plik).map_err(blad_tar)?;
    let mut arch = tar::Archive::new(reader);
    let mut kopie: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut katalogi: Vec<(PathBuf, u64)> = Vec::new();
    let wpisy = arch.entries().map_err(blad_tar)?;
    for wpis in wpisy {
        let mut wpis = wpis.map_err(blad_tar)?;
        let nazwa_org = String::from_utf8_lossy(&wpis.path_bytes()).into_owned();
        let Some(rel) = przytnij(&nazwa_org, usun_poziom) else {
            continue;
        };
        let typ = wpis.header().entry_type();
        let mut linkname = wpis
            .link_name_bytes()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        if typ == EntryType::Link {
            let Some(cel_linku) = przytnij(&linkname, usun_poziom) else {
                continue;
            };
            linkname = cel_linku;
        } else if typ == EntryType::Symlink && cfg!(windows) {
            let docelowy = posix_normpath(&posix_join(
                posix_dirname(&rel),
                &linkname.replace('\\', "/"),
            ));
            if wzgledna(&docelowy) && wzgledna(&rel) {
                kopie.push((
                    w_srodku(katalog, &rel)?,
                    system::join(katalog.as_os_str(), std::ffi::OsStr::new(&docelowy)),
                ));
            }
            continue;
        }
        let mode = wpis.header().mode().map_err(blad_tar)?;
        let mtime = wpis.header().mtime().map_err(blad_tar)?;
        let czlon = filtruj_tar(rel, linkname, typ, mode, katalog)?;
        let cel = system::join(katalog.as_os_str(), std::ffi::OsStr::new(&czlon.nazwa));
        if let Some(rodzic) = cel.parent() {
            if !rodzic.as_os_str().is_empty() && !rodzic.exists() {
                utworz_katalogi(rodzic)?;
            }
        }
        if matches!(
            czlon.typ,
            EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse
        ) {
            let mut wyjscie = File::create(&cel).map_err(|e| Blad::systemu(e, &cel))?;
            let rozmiar = wpis.size();
            let mut ograniczone = (&mut wpis).take(rozmiar);
            let skopiowane = io::copy(&mut ograniczone, &mut wyjscie).map_err(blad_tar)?;
            if skopiowane != rozmiar {
                return Err(blad_tar(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected end of data",
                )));
            }
            drop(wyjscie);
            if let Some(mode) = czlon.mode {
                let _ = ustaw_tryb(&cel, mode);
            }
            let _ = ustaw_czasy_sciezki(&cel, mtime);
        } else if czlon.typ == EntryType::Directory {
            match fs::create_dir(&cel) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && cel.is_dir() => {}
                Err(e) => return Err(Blad::systemu(e, &cel)),
            }
            katalogi.push((cel, mtime));
        } else if czlon.typ == EntryType::Link {
            let zrodlo = system::join(katalog.as_os_str(), std::ffi::OsStr::new(&czlon.linkname));
            if !zrodlo.exists() {
                return Err(Blad::komunikat(
                    Rodzaj::BrakKlucza,
                    format!("linkname '{}' not found", czlon.linkname),
                ));
            }
            if fs::symlink_metadata(&cel).is_ok() {
                usun_plik_os(&cel).map_err(|e| Blad::systemu(e, &cel))?;
            }
            if fs::hard_link(&zrodlo, &cel).is_err() {
                let meta = fs::metadata(&zrodlo).map_err(|e| Blad::systemu(e, &zrodlo))?;
                if meta.is_dir() {
                    kopiuj_drzewo(&zrodlo, &cel)?;
                } else {
                    kopiuj_plik(&zrodlo, &cel)?;
                }
            }
            if let Some(mode) = czlon.mode {
                let _ = ustaw_tryb(&cel, mode);
            }
            let _ = ustaw_czasy_sciezki(&cel, mtime);
        } else if czlon.typ == EntryType::Symlink {
            #[cfg(unix)]
            {
                if fs::symlink_metadata(&cel).is_ok() {
                    usun_plik_os(&cel).map_err(|e| Blad::systemu(e, &cel))?;
                }
                std::os::unix::fs::symlink(&czlon.linkname, &cel)
                    .map_err(|e| Blad::systemu(e, &cel))?;
            }
            #[cfg(windows)]
            {
                let _ = (&cel, &czlon.linkname);
            }
        }
    }
    katalogi.sort_by(|a, b| b.0.cmp(&a.0));
    for (sciezka, mtime) in katalogi {
        if let Ok(meta) = fs::symlink_metadata(&sciezka) {
            if meta.is_dir() {
                let _ = ustaw_czasy_sciezki(&sciezka, mtime);
            }
        }
    }
    kopiuj_cele(&kopie, false)
}

/// Bezpieczne rozpakowanie (bez ścieżek poza `katalog`, bez urządzeń i dowiązań na zewnątrz). `usun_poziom`
/// zdejmuje tyle początkowych katalogów z każdej ścieżki (np. 1 dla archiwów z katalogiem `nazwa-wersja/`).
/// `nazwa` = nazwa pliku w katalogu dla formatu `plik` (domyślnie nazwa pobranego pliku).
pub fn rozpakuj(
    archiwum: &Path,
    katalog: &Path,
    format: &str,
    usun_poziom: i64,
    nazwa: Option<&str>,
) -> Result<(), Blad> {
    let archiwum = system::pathlib(archiwum.as_os_str());
    let katalog = system::realpath(katalog.as_os_str()).map_err(|e| Blad::systemu(e, katalog))?;
    utworz_katalogi(&katalog)?;
    match format {
        "zip" => rozpakuj_zip(&archiwum, &katalog, usun_poziom),
        "tar.gz" | "tgz" | "tar.xz" | "tar.bz2" | "tar" => {
            rozpakuj_tar(&archiwum, &katalog, usun_poziom)
        }
        "plik" => {
            let nazwa_pliku = match nazwa.filter(|n| !n.is_empty()) {
                Some(n) => n.to_owned(),
                None => system::nazwa(&archiwum).to_string_lossy().into_owned(),
            };
            let cel = w_srodku(&katalog, &nazwa_pliku)?;
            kopiuj_plik(&archiwum, &cel)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&cel, fs::Permissions::from_mode(0o755))
                    .map_err(|e| Blad::systemu(e, &cel))?;
            }
            Ok(())
        }
        inne => Err(blad_pobierania(format!(
            "nieznany format archiwum: {inne}"
        ))),
    }
}

/// Ścieżka z manifestu w katalogu narzędzia, bez rozwiązywania samego wpisu (`_w_katalogu`).
pub fn w_katalogu(katalog: &Path, rel: &str, pole: &str) -> Result<PathBuf, Blad> {
    if !wzgledna(rel) {
        return Err(blad_pobierania(format!(
            "{pole}: {} ma być ścieżką względną w katalogu narzędzia",
            system::repr_napisu(rel)
        )));
    }
    let p = katalog.join(rel);
    let rodzic = p.parent().map(Path::to_path_buf).unwrap_or_default();
    let rodzic_resolved =
        system::realpath(rodzic.as_os_str()).map_err(|e| Blad::systemu(e, &rodzic))?;
    if !wewnatrz(katalog, &rodzic_resolved)? {
        return Err(blad_pobierania(format!(
            "{pole}: {rel} wychodzi poza katalog narzędzia"
        )));
    }
    Ok(p)
}

/// Kroki z manifestu po rozpakowaniu: najpierw `usun` (zbędne programy, np. sqlite3 z błędem WAL-reset
/// w platform-tools), potem `zmien_nazwe` (np. exiftool(-k).exe → exiftool.exe). Brak pliku = błąd manifestu.
pub fn po_rozpakowaniu(
    katalog: &Path,
    usun: &[String],
    zmien_nazwe: &[(String, String)],
) -> Result<(), Blad> {
    let katalog = system::realpath(katalog.as_os_str()).map_err(|e| Blad::systemu(e, katalog))?;
    for rel in usun {
        let p = w_katalogu(&katalog, rel, "usun")?;
        let meta = fs::symlink_metadata(&p).ok();
        let jest_link = meta
            .as_ref()
            .is_some_and(|m| m.file_type().is_symlink());
        let jest_katalog = meta.as_ref().is_some_and(fs::Metadata::is_dir);
        if jest_link || p.is_file() {
            usun_plik_os(&p).map_err(|e| Blad::systemu(e, &p))?;
        } else if jest_katalog {
            usun_drzewo(&p)?;
        } else {
            return Err(blad_pobierania(format!(
                "usun: nie ma {rel} w archiwum"
            )));
        }
    }
    for (stara, nowa) in zmien_nazwe {
        let z = w_katalogu(&katalog, stara, "zmien_nazwe")?;
        let na = w_katalogu(&katalog, nowa, "zmien_nazwe")?;
        if fs::symlink_metadata(&z).is_err() && !z.exists() {
            return Err(blad_pobierania(format!(
                "zmien_nazwe: nie ma {stara} w archiwum"
            )));
        }
        if fs::symlink_metadata(&na).is_ok() || na.exists() {
            return Err(blad_pobierania(format!(
                "zmien_nazwe: {nowa} już jest w archiwum"
            )));
        }
        if let Some(rodzic) = na.parent() {
            if !rodzic.as_os_str().is_empty() {
                utworz_katalogi(rodzic)?;
            }
        }
        zamien_os(&z, &na).map_err(|e| Blad::systemu2(e, &z, &na))?;
    }
    Ok(())
}

fn unquote(s: &str) -> String {
    let bajty = s.as_bytes();
    let mut wynik = Vec::with_capacity(bajty.len());
    let mut i = 0;
    let hex_cyfra = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    while i < bajty.len() {
        if bajty[i] == b'%' && i + 2 < bajty.len() {
            if let (Some(a), Some(b)) = (hex_cyfra(bajty[i + 1]), hex_cyfra(bajty[i + 2])) {
                wynik.push((a << 4) | b);
                i += 3;
                continue;
            }
        }
        wynik.push(bajty[i]);
        i += 1;
    }
    String::from_utf8_lossy(&wynik).into_owned()
}

/// Nazwa pliku z końcówki adresu, zdekodowana (cpython-3.13.17%2B… → cpython-3.13.17+…), bez zapytania.
pub fn nazwa_z_adresu(url: &str) -> String {
    let bez_zapytania = url.split_once('?').map_or(url, |(przed, _)| przed);
    let koncowka = bez_zapytania.rsplit('/').next().unwrap_or("");
    let odkodowana = unquote(koncowka);
    let podmieniona = odkodowana.replace('\\', "/");
    podmieniona.rsplit('/').next().unwrap_or("").to_owned()
}

/// Krótka nazwa katalogu wersji: bez dopisku budowy po „+” (3.13.17+20261021 → 3.13.17).
pub fn katalog_wersji(wersja: &str) -> String {
    wersja
        .split_once('+')
        .map_or(wersja, |(przed, _)| przed)
        .to_owned()
}

/// `os.replace` z ponowieniem: na Windows antywirus (Defender) przez kilka sekund trzyma świeżo rozpakowane pliki,
/// a zmiana nazwy katalogu daje wtedy WinError 5.
pub fn zamien_ponawiaj<E: From<Blad>>(
    z: &Path,
    na: &Path,
    prob: i64,
    windows: bool,
    podmien: &mut dyn FnMut(&Path, &Path) -> Result<(), E>,
    odmowa: &mut dyn FnMut(&E) -> bool,
    czekaj: &mut dyn FnMut(f64) -> Result<(), E>,
) -> Result<(), E> {
    const PRZERWY: [f64; 4] = [0.25, 0.5, 1.0, 2.0];
    for i in 0..prob {
        match podmien(z, na) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if !odmowa(&e) || !windows || i + 1 == prob {
                    return Err(e);
                }
                let sekundy = if i >= 4 {
                    4.0
                } else {
                    PRZERWY[usize::try_from(i).unwrap_or(3)]
                };
                czekaj(sekundy)?;
            }
        }
    }
    Ok(())
}

/// `os.replace` z ponowieniem na Windows (domyślne wywołanie systemu).
pub fn zamien(z: &Path, na: &Path, prob: i64) -> Result<(), Blad> {
    let windows = cfg!(windows);
    let mut podmien = |z: &Path, na: &Path| -> Result<(), Blad> {
        zamien_os(z, na).map_err(|e| Blad::systemu2(e, z, na))
    };
    let mut odmowa =
        |b: &Blad| -> bool { b.zrodlo_systemu().is_some_and(system::odmowa_dostepu) };
    let mut czekaj = |s: f64| -> Result<(), Blad> {
        std::thread::sleep(Duration::from_secs_f64(s));
        Ok(())
    };
    zamien_ponawiaj(z, na, prob, windows, &mut podmien, &mut odmowa, &mut czekaj)
}

fn czas_unix() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

/// Narzędzie z jednego wpisu manifestu (url, sha256, rozmiar, format, usun_poziom, nazwa_pliku, usun,
/// zmien_nazwe) do `katalog_narzedzi/nazwa/<wersja bez dopisku budowy>`. Format `plik` ląduje pod `nazwa_pliku`
/// (domyślnie końcówka adresu), a nie pod nazwą z pamięci podręcznej. Gotowa instalacja z tą samą sumą = bez zmian.
pub fn zainstaluj<E: From<Blad>>(
    nazwa: &str,
    wersja: &str,
    plik: &WpisPliku,
    katalog_narzedzi: &Path,
    pobrane: &Path,
    opcje: &mut OpcjeInstalacji<'_, E>,
) -> Result<PathBuf, E> {
    let katalog_narzedzi = system::pathlib(katalog_narzedzi.as_os_str());
    let pobrane = system::pathlib(pobrane.as_os_str());
    let docelowy = katalog_narzedzi
        .join(nazwa)
        .join(katalog_wersji(wersja));
    let znacznik = docelowy.join(".jarvo-suma");
    let pasek = opcje.pasek;
    let usun_archiwum = opcje.usun_archiwum;
    let wyjscie = &mut *opcje.wyjscie;
    let postep = &mut opcje.postep;
    if znacznik.is_file() {
        let tekst = czytaj_tekst(&znacznik, Kodowanie::Utf8, 10).map_err(E::from)?;
        if system::py_strip(&tekst) == plik.sha256 {
            if let Some(cb) = reborrow_postep(&mut *postep) {
                let rozm = plik.rozmiar.unwrap_or(0);
                cb(rozm, rozm, &format!("{nazwa} {wersja}"))?;
            }
            return Ok(docelowy);
        }
    }
    let nazwa_pliku = match plik.nazwa_pliku.as_deref().filter(|n| !n.is_empty()) {
        Some(n) => n.to_owned(),
        None => nazwa_z_adresu(&plik.url),
    };
    let etykieta = format!("{nazwa} {wersja}");
    let nazwa_archiwum = format!("{}-{}", pierwsze(&plik.sha256, 16), nazwa_pliku);
    let archiwum = pobierz(
        &plik.url,
        &pobrane.join(nazwa_archiwum),
        &plik.sha256,
        plik.rozmiar,
        &OpcjePobierania {
            nazwa: Some(&etykieta),
            naglowki: &[],
            proby: 7,
            pasek,
        },
        &mut *wyjscie,
        reborrow_postep(&mut *postep),
    )?;
    let mut nazwa_nowego = system::nazwa(&docelowy).to_os_string();
    nazwa_nowego.push(".new");
    let nowy = docelowy.with_file_name(nazwa_nowego);
    if nowy.exists() {
        usun_drzewo(&nowy).map_err(E::from)?;
    }
    let format = plik
        .format
        .as_deref()
        .filter(|f| !f.is_empty())
        .unwrap_or("zip");
    let wynik = (|| -> Result<(), Blad> {
        rozpakuj(&archiwum, &nowy, format, plik.usun_poziom, Some(&nazwa_pliku))?;
        po_rozpakowaniu(&nowy, &plik.usun, &plik.zmien_nazwe)
    })();
    if let Err(e) = wynik {
        match usun_drzewo(&nowy) {
            Ok(()) => {}
            Err(c) if matches!(c, Blad::System { .. }) => {}
            Err(c) => return Err(E::from(c)),
        }
        return Err(E::from(e));
    }
    let znacznik_nowy = nowy.join(".jarvo-suma");
    let tresc = if cfg!(windows) {
        format!("{}\r\n", plik.sha256)
    } else {
        format!("{}\n", plik.sha256)
    };
    fs::write(&znacznik_nowy, tresc).map_err(|e| E::from(Blad::systemu(e, &znacznik_nowy)))?;
    if docelowy.exists() {
        let mut nazwa_starego = system::nazwa(&docelowy).to_os_string();
        nazwa_starego.push(format!(".stary-{}", czas_unix()));
        let stary = docelowy.with_file_name(nazwa_starego);
        zamien(&docelowy, &stary, 12).map_err(E::from)?;
        if let Err(c) = usun_drzewo(&stary) {
            if !matches!(c, Blad::System { .. }) {
                return Err(E::from(c));
            }
        }
    }
    zamien(&nowy, &docelowy, 12).map_err(E::from)?;
    if usun_archiwum {
        let _ = usun_plik_os(&archiwum);
    }
    Ok(docelowy)
}

/// Wszystkie pliki modelu z manifestu do `katalog_modeli/<katalog>/<cel>`, każdy ze sprawdzoną sumą. Plik już
/// obecny z dobrą sumą zostaje (bez sieci). Zwraca katalog modelu.
pub fn zainstaluj_model<E: From<Blad>>(
    nazwa: &str,
    model: &Model,
    katalog_modeli: &Path,
    opcje: &mut OpcjeInstalacji<'_, E>,
) -> Result<PathBuf, E> {
    let katalog_modeli = system::pathlib(katalog_modeli.as_os_str());
    let katalog = katalog_modeli.join(&model.katalog);
    utworz_katalogi(&katalog).map_err(E::from)?;
    let baza = system::realpath(katalog.as_os_str()).map_err(|e| E::from(Blad::systemu(e, &katalog)))?;
    let razem_wszystkie = model
        .pliki
        .iter()
        .fold(0_i64, |a, p| a.saturating_add(p.rozmiar.unwrap_or(0)));
    let pasek = opcje.pasek;
    let wyjscie = &mut *opcje.wyjscie;
    let postep = &mut opcje.postep;
    let mut przed = 0_i64;
    for p in &model.pliki {
        let cel = w_srodku(&baza, &p.cel).map_err(E::from)?;
        let rozm = p.rozmiar.unwrap_or(0);
        let nazwa_pliku = format!("{nazwa}: {}", p.cel);
        let b = przed;
        let ma_postep = postep.is_some();
        let mut cb = |mam: i64, r: i64, nm: &str| -> Result<(), E> {
            match reborrow_postep(&mut *postep) {
                Some(f) => f(
                    b + mam,
                    if razem_wszystkie != 0 {
                        razem_wszystkie
                    } else {
                        b + r
                    },
                    nm,
                ),
                None => Ok(()),
            }
        };
        let postep_arg: Option<&mut dyn FnMut(i64, i64, &str) -> Result<(), E>> = if ma_postep {
            Some(&mut cb)
        } else {
            None
        };
        pobierz(
            &p.url,
            &cel,
            &p.sha256,
            p.rozmiar,
            &OpcjePobierania {
                nazwa: Some(&nazwa_pliku),
                naglowki: &[],
                proby: 7,
                pasek,
            },
            &mut *wyjscie,
            postep_arg,
        )?;
        przed = przed.saturating_add(if rozm != 0 {
            rozm
        } else if cel.is_file() {
            fs::metadata(&cel)
                .map(|m| m.len() as i64)
                .unwrap_or(0)
        } else {
            0
        });
    }
    Ok(katalog)
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;

    use super::*;
    use crate::testowe::Katalog;

    fn pamiec() -> Pamiec {
        Pamiec {
            tekst: String::new(),
            tty: false,
        }
    }

    struct Pamiec {
        tekst: String,
        tty: bool,
    }

    impl Wyjscie<Blad> for Pamiec {
        fn isatty(&mut self) -> Result<bool, Blad> {
            Ok(self.tty)
        }

        fn pisz(&mut self, tekst: &str) -> Result<(), Blad> {
            self.tekst.push_str(tekst);
            Ok(())
        }

        fn oproznij(&mut self) -> Result<(), Blad> {
            Ok(())
        }
    }

    struct Serwer {
        adres: String,
        pliki: Arc<Mutex<HashMap<String, Vec<u8>>>>,
        zapytania: Arc<AtomicUsize>,
        stop: Arc<AtomicBool>,
        watek: Option<JoinHandle<()>>,
    }

    impl Serwer {
        fn nowy(pliki: &[(&str, &[u8])]) -> Self {
            let lista: HashMap<String, Vec<u8>> = pliki
                .iter()
                .map(|(n, d)| ((*n).to_owned(), d.to_vec()))
                .collect();
            let pliki = Arc::new(Mutex::new(lista));
            let zapytania = Arc::new(AtomicUsize::new(0));
            let stop = Arc::new(AtomicBool::new(false));
            let gniazdo = TcpListener::bind("127.0.0.1:0").unwrap();
            gniazdo.set_nonblocking(true).unwrap();
            let adres = format!("127.0.0.1:{}", gniazdo.local_addr().unwrap().port());
            let p2 = Arc::clone(&pliki);
            let z2 = Arc::clone(&zapytania);
            let s2 = Arc::clone(&stop);
            let watek = std::thread::spawn(move || {
                while !s2.load(Ordering::Relaxed) {
                    match gniazdo.accept() {
                        Ok((mut strumien, _)) => {
                            let mut zadanie = Vec::new();
                            let mut bufor = [0u8; 1024];
                            loop {
                                let n = strumien.read(&mut bufor).unwrap_or(0);
                                if n == 0 {
                                    break;
                                }
                                zadanie.extend_from_slice(&bufor[..n]);
                                if zadanie.windows(4).any(|w| w == b"\r\n\r\n") {
                                    break;
                                }
                            }
                            let tekst = String::from_utf8_lossy(&zadanie);
                            let sciezka = tekst
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .unwrap_or("/")
                                .to_owned();
                            z2.fetch_add(1, Ordering::Relaxed);
                            let cialo = p2.lock().unwrap().get(&sciezka).cloned();
                            let (status, dane): (&str, &[u8]) = match &cialo {
                                Some(d) => ("200 OK", d.as_slice()),
                                None => ("404 Not Found", b""),
                            };
                            let naglowek = format!(
                                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                dane.len()
                            );
                            let _ = strumien.write_all(naglowek.as_bytes());
                            let _ = strumien.write_all(dane);
                            let _ = strumien.flush();
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Serwer {
                adres,
                pliki,
                zapytania,
                stop,
                watek: Some(watek),
            }
        }

        fn url(&self, sciezka: &str) -> String {
            format!("http://{}{sciezka}", self.adres)
        }

        fn usun(&self, sciezka: &str) {
            self.pliki.lock().unwrap().remove(sciezka);
        }

        fn zapytania(&self) -> usize {
            self.zapytania.load(Ordering::Relaxed)
        }
    }

    impl Drop for Serwer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(w) = self.watek.take() {
                let _ = w.join();
            }
        }
    }

    fn hex_sha(b: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(b);
        hex(h.finalize().as_slice())
    }

    fn zip_plik(sciezka: &Path, wpisy: &[(&str, &[u8])]) {
        let plik = File::create(sciezka).unwrap();
        let mut zip = zip::ZipWriter::new(plik);
        let opcje = zip::write::SimpleFileOptions::default();
        for (nazwa, dane) in wpisy {
            zip.start_file(*nazwa, opcje).unwrap();
            zip.write_all(dane).unwrap();
        }
        zip.finish().unwrap();
    }

    fn tar_bajty(dodaj: impl FnOnce(&mut tar::Builder<Vec<u8>>)) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        dodaj(&mut builder);
        builder.into_inner().unwrap()
    }

    fn tar_plik(sciezka: &Path, dane: &[u8], bz2: bool) {
        if bz2 {
            let plik = File::create(sciezka).unwrap();
            let mut enc = bzip2::write::BzEncoder::new(plik, bzip2::Compression::default());
            enc.write_all(dane).unwrap();
            enc.finish().unwrap();
        } else {
            let plik = File::create(sciezka).unwrap();
            let mut enc = flate2::write::GzEncoder::new(plik, flate2::Compression::default());
            enc.write_all(dane).unwrap();
            enc.finish().unwrap();
        }
    }

    fn dodaj_tar_plik(b: &mut tar::Builder<Vec<u8>>, nazwa: &str, dane: &[u8], mode: u32) {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(EntryType::Regular);
        h.set_size(dane.len() as u64);
        h.set_mode(mode);
        b.append_data(&mut h, nazwa, dane).unwrap();
    }

    fn dodaj_tar_link(
        b: &mut tar::Builder<Vec<u8>>,
        nazwa: &str,
        cel: &str,
        typ: EntryType,
        mode: u32,
    ) {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(typ);
        h.set_size(0);
        h.set_mode(mode);
        b.append_link(&mut h, nazwa, cel).unwrap();
    }

    #[test]
    fn stale_i_suma_pliku() {
        assert_eq!(PORCJA, 65536);
        assert_eq!(AGENT, "jarvo-instalator/1");
        assert_eq!(DOWIAZANIE_MAX, 4096);
        let t = Katalog::nowy();
        let p = t.sciezka().join("abc");
        fs::write(&p, b"abc").unwrap();
        assert_eq!(
            sha256_pliku(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let brak = sha256_pliku(&t.sciezka().join("nie-ma")).unwrap_err();
        assert_eq!(
            brak.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::NotFound)
        );
    }

    #[test]
    fn nazwa_z_adresu_i_katalog_wersji() {
        let adres = "https://x/a/cpython-3.13.17%2B20261021-x.tar.gz?y=1";
        assert_eq!(
            nazwa_z_adresu(adres),
            "cpython-3.13.17+20261021-x.tar.gz"
        );
        assert_eq!(nazwa_z_adresu("https://x/a/agent%2Bb"), "agent+b");
        assert_eq!(nazwa_z_adresu("https://x/a\\b?q=1"), "b");
        assert_eq!(katalog_wersji("3.13.17+20261021"), "3.13.17");
        assert_eq!(katalog_wersji("1+2+3"), "1");
        assert_eq!(katalog_wersji("bez-plusa"), "bez-plusa");
        assert_eq!(katalog_wersji("+x"), "");
    }

    #[test]
    fn wewnatrz_i_wzgledna() {
        let t = Katalog::nowy();
        let k = t.sciezka().join("k");
        fs::create_dir_all(&k).unwrap();
        assert!(wewnatrz(&k, &k.join("a/b")).unwrap());
        assert!(wewnatrz(&k, &k).unwrap());
        assert!(!wewnatrz(&k, &t.sciezka().join("kc")).unwrap());
        assert!(!wewnatrz(&k, &t.sciezka().join("inny")).unwrap());
        assert!(wzgledna("a/b"));
        assert!(wzgledna("a\\b"));
        assert!(!wzgledna(""));
        assert!(!wzgledna("/a"));
        assert!(!wzgledna("C:/x"));
        assert!(!wzgledna("a/../b"));
        assert!(wzgledna("a/..b"));
        assert!(wzgledna("a/.../b"));
    }

    #[test]
    fn pobierz_suma_wznowienie_i_odrzucenie() {
        let tresc: Vec<u8> = (0..300_000).map(|i| ((i * 37) % 251) as u8).collect();
        let suma = hex_sha(&tresc);
        let serwer = Serwer::nowy(&[("/plik.bin", &tresc)]);
        let t = Katalog::nowy();
        let cel = t.sciezka().join("pobrane").join("plik.bin");
        let mut wyj = pamiec();
        let opcje = OpcjePobierania {
            nazwa: Some("próba"),
            naglowki: &[],
            proby: 7,
            pasek: true,
        };
        let mut postepy: Vec<(i64, i64, String)> = Vec::new();
        let mut cb = |mam: i64, razem: i64, nazwa: &str| -> Result<(), Blad> {
            postepy.push((mam, razem, nazwa.to_owned()));
            Ok(())
        };
        let wynik = pobierz(
            &serwer.url("/plik.bin"),
            &cel,
            &suma,
            Some(tresc.len() as i64),
            &opcje,
            &mut wyj,
            Some(&mut cb),
        )
        .unwrap();
        assert_eq!(wynik, cel);
        assert_eq!(fs::read(&cel).unwrap(), tresc);
        assert!(wyj.tekst.contains("100%"));
        assert_eq!(
            postepy.last().unwrap(),
            &(tresc.len() as i64, tresc.len() as i64, "próba".to_owned())
        );
        let przed = serwer.zapytania();
        let mut wyj2 = pamiec();
        let opcje2 = OpcjePobierania {
            nazwa: Some("próba"),
            naglowki: &[],
            proby: 7,
            pasek: false,
        };
        pobierz(
            &serwer.url("/plik.bin"),
            &cel,
            &suma,
            Some(tresc.len() as i64),
            &opcje2,
            &mut wyj2,
            None,
        )
        .unwrap();
        assert_eq!(serwer.zapytania(), przed);

        let cel2 = t.sciezka().join("p2").join("plik.bin");
        fs::create_dir_all(cel2.parent().unwrap()).unwrap();
        fs::write(cel2.parent().unwrap().join("plik.bin.czesc"), &tresc[..100_000]).unwrap();
        pobierz(
            &serwer.url("/plik.bin"),
            &cel2,
            &suma,
            Some(tresc.len() as i64),
            &opcje2,
            &mut pamiec(),
            None,
        )
        .unwrap();
        assert_eq!(fs::read(&cel2).unwrap(), tresc);

        let blad = pobierz(
            &serwer.url("/plik.bin"),
            &t.sciezka().join("p3").join("x.bin"),
            &"0".repeat(64),
            None,
            &opcje2,
            &mut pamiec(),
            None,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("suma sha256 się nie zgadza"));
        assert!(!t.sciezka().join("p3").join("x.bin").exists());
        assert!(!t.sciezka().join("p3").join("x.bin.czesc").exists());

        let blad = pobierz(
            "http://example.com/a.zip",
            &t.sciezka().join("a.zip"),
            &"0".repeat(64),
            None,
            &opcje2,
            &mut pamiec(),
            None,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("tylko adresy https"));

        let blad = pobierz(
            &serwer.url("/nie-ma.bin"),
            &t.sciezka().join("n.bin"),
            &"1".repeat(64),
            None,
            &opcje2,
            &mut pamiec(),
            None,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("HTTP 404"));

        let blad = pobierz(
            &serwer.url("/plik.bin"),
            &t.sciezka().join("x.bin"),
            "abc",
            None,
            &opcje2,
            &mut pamiec(),
            None,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("brak pełnej sumy sha256"));
    }

    #[test]
    fn pasek_tty_i_bez_razem() {
        let t = Katalog::nowy();
        let tresc = b"1234567890";
        let serwer = Serwer::nowy(&[("/a.bin", tresc)]);
        let mut wyj = Pamiec {
            tekst: String::new(),
            tty: true,
        };
        let opcje = OpcjePobierania {
            nazwa: Some("tty"),
            naglowki: &[],
            proby: 1,
            pasek: true,
        };
        pobierz(
            &serwer.url("/a.bin"),
            &t.sciezka().join("a.bin"),
            &hex_sha(tresc),
            None,
            &opcje,
            &mut wyj,
            None,
        )
        .unwrap();
        assert!(wyj.tekst.starts_with('\r'));
        assert!(wyj.tekst.ends_with('\n'));
        let mut wyj2 = pamiec();
        let mut pasek = Pasek::nowy("brak-razem".to_owned(), None, 0, &mut wyj2).unwrap();
        pasek.dodaj(5).unwrap();
        pasek.koniec().unwrap();
        assert!(wyj2.tekst.contains("brak-razem"));
        assert!(!wyj2.tekst.contains('%'));
    }

    #[test]
    fn rozpakuj_zip_tar_i_odrzuca_wyjscie_poza_katalog() {
        let t = Katalog::nowy();
        let z = t.sciezka().join("a.zip");
        zip_plik(
            &z,
            &[("narzedzie-1.0/bin/prog.txt", b"ok"), ("narzedzie-1.0/README", b"r")],
        );
        rozpakuj(&z, &t.sciezka().join("z"), "zip", 1, None).unwrap();
        assert_eq!(
            fs::read_to_string(t.sciezka().join("z").join("bin").join("prog.txt")).unwrap(),
            "ok"
        );
        let tar = t.sciezka().join("a.tar.gz");
        let dane = tar_bajty(|b| dodaj_tar_plik(b, "python/bin/x.txt", b"tar-ok", 0o755));
        tar_plik(&tar, &dane, false);
        rozpakuj(&tar, &t.sciezka().join("t"), "tar.gz", 1, None).unwrap();
        assert_eq!(
            fs::read(t.sciezka().join("t").join("bin").join("x.txt")).unwrap(),
            b"tar-ok"
        );
        let zly = t.sciezka().join("zly.zip");
        zip_plik(&zly, &[("../../poza.txt", b"x")]);
        let blad = rozpakuj(&zly, &t.sciezka().join("zz"), "zip", 0, None).unwrap_err();
        assert!(blad.to_string().contains("poza katalog"));
        assert!(!t.sciezka().join("poza.txt").exists());
        let plik = t.sciezka().join("jq-windows-amd64.exe");
        fs::write(&plik, b"MZ").unwrap();
        rozpakuj(
            &plik,
            &t.sciezka().join("plik"),
            "plik",
            0,
            Some("jq.exe"),
        )
        .unwrap();
        assert_eq!(
            fs::read(t.sciezka().join("plik").join("jq.exe")).unwrap(),
            b"MZ"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(t.sciezka().join("plik").join("jq.exe"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o755
            );
        }
        let blad = rozpakuj(&plik, &t.sciezka().join("zlyf"), "rar", 0, None).unwrap_err();
        assert_eq!(blad.to_string(), "nieznany format archiwum: rar");
    }

    #[test]
    fn zip_dowiazania_i_uprawnienia() {
        let t = Katalog::nowy();
        let z = t.sciezka().join("qpdf.zip");
        {
            let plik = File::create(&z).unwrap();
            let mut zip = zip::ZipWriter::new(plik);
            let opt = zip::write::SimpleFileOptions::default();
            let link = zip::write::SimpleFileOptions::default();
            zip.start_file(
                "qpdf-12/lib/libqpdf.so.30.4.2",
                opt.unix_permissions(0o777),
            )
            .unwrap();
            zip.write_all(b"biblioteka").unwrap();
            zip.add_symlink("qpdf-12/lib/libqpdf.so.30", "libqpdf.so.30.4.2", link)
                .unwrap();
            zip.start_file("qpdf-12/bin/pandoc", opt.unix_permissions(0o755))
                .unwrap();
            zip.write_all(b"pandoc").unwrap();
            zip.add_symlink("qpdf-12/bin/pandoc-server", "pandoc-lua", link)
                .unwrap();
            zip.add_symlink("qpdf-12/bin/pandoc-lua", "pandoc", link)
                .unwrap();
            zip.add_symlink("qpdf-12/share/doc", "../lib", link)
                .unwrap();
            zip.start_file("qpdf-12/README", opt.unix_permissions(0o644))
                .unwrap();
            zip.write_all(b"r").unwrap();
            zip.finish().unwrap();
        }
        let kat = t.sciezka().join("q");
        rozpakuj(&z, &kat, "zip", 1, None).unwrap();
        let so = kat.join("lib").join("libqpdf.so.30");
        let lua = kat.join("bin").join("pandoc-lua");
        let server = kat.join("bin").join("pandoc-server");
        assert_eq!(fs::read(&so).unwrap(), b"biblioteka");
        assert_eq!(fs::read(&lua).unwrap(), b"pandoc");
        assert_eq!(fs::read(&server).unwrap(), b"pandoc");
        assert_eq!(
            fs::read(kat.join("share").join("doc").join("libqpdf.so.30.4.2")).unwrap(),
            b"biblioteka"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert!(fs::symlink_metadata(&so).unwrap().file_type().is_symlink());
            assert_eq!(fs::read_link(&so).unwrap(), PathBuf::from("libqpdf.so.30.4.2"));
            assert_eq!(fs::read_link(&server).unwrap(), PathBuf::from("pandoc-lua"));
            assert_eq!(
                fs::metadata(kat.join("lib").join("libqpdf.so.30.4.2"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o755
            );
            assert_eq!(
                fs::metadata(kat.join("README")).unwrap().permissions().mode() & 0o777,
                0o644
            );
        }
        for (zly, cel) in [
            ("poza", b"../../poza".as_slice()),
            ("abs", b"/etc/passwd"),
            ("dysk", b"C:/Windows/notepad.exe"),
            ("pusty", b""),
        ] {
            let z = t.sciezka().join(format!("{zly}.zip"));
            {
                let plik = File::create(&z).unwrap();
                let mut zip = zip::ZipWriter::new(plik);
                let opt = zip::write::SimpleFileOptions::default();
                zip.start_file("a/plik", opt).unwrap();
                zip.write_all(b"x").unwrap();
                zip.add_symlink(
                    format!("a/{zly}"),
                    String::from_utf8_lossy(cel).into_owned(),
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
                zip.finish().unwrap();
            }
            let blad = rozpakuj(&z, &t.sciezka().join(format!("r-{zly}")), "zip", 1, None).unwrap_err();
            let tekst = blad.to_string();
            assert!(
                tekst.contains("poza katalog") || tekst.contains("bez celu"),
                "{zly}: {tekst}"
            );
        }
        let petla = t.sciezka().join("petla.zip");
        {
            let plik = File::create(&petla).unwrap();
            let mut zip = zip::ZipWriter::new(plik);
            let opt = zip::write::SimpleFileOptions::default();
            zip.start_file("a/k/plik", opt).unwrap();
            zip.write_all(b"x").unwrap();
            zip.add_symlink("a/k/petla", ".", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.finish().unwrap();
        }
        let kat_petli = t.sciezka().join("r-petla");
        rozpakuj(&petla, &kat_petli, "zip", 1, None).unwrap();
        #[cfg(unix)]
        assert_eq!(
            fs::read_link(kat_petli.join("k").join("petla")).unwrap(),
            PathBuf::from(".")
        );
        let blad = kopiuj_cele(
            &[(
                kat_petli.join("k").join("petla2"),
                kat_petli.join("k"),
            )],
            true,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("pętla"));
    }

    #[test]
    fn tar_twarde_i_symboliczne_dowiazania() {
        let t = Katalog::nowy();
        let tar = t.sciezka().join("git.tar.bz2");
        let dane = tar_bajty(|b| {
            dodaj_tar_plik(
                b,
                "Git/ucrt64/libexec/git-core/git-remote-ftp.exe",
                b"git-remote",
                0o755,
            );
            dodaj_tar_link(
                b,
                "Git/ucrt64/libexec/git-core/git-remote-https.exe",
                "Git/ucrt64/libexec/git-core/git-remote-ftp.exe",
                EntryType::Link,
                0o755,
            );
            dodaj_tar_plik(b, "Git/usr/bin/vim.exe", b"vim", 0o755);
            dodaj_tar_link(b, "Git/usr/bin/vi.exe", "vim.exe", EntryType::Symlink, 0o777);
        });
        tar_plik(&tar, &dane, true);
        let kat = t.sciezka().join("g");
        rozpakuj(&tar, &kat, "tar.bz2", 1, None).unwrap();
        let https = kat
            .join("ucrt64")
            .join("libexec")
            .join("git-core")
            .join("git-remote-https.exe");
        let vi = kat.join("usr").join("bin").join("vi.exe");
        assert_eq!(fs::read(&https).unwrap(), b"git-remote");
        assert_eq!(fs::read(&vi).unwrap(), b"vim");
        #[cfg(unix)]
        {
            assert!(fs::symlink_metadata(&vi).unwrap().file_type().is_symlink());
            assert_eq!(fs::read_link(&vi).unwrap(), PathBuf::from("vim.exe"));
        }
        let proc = t.sciezka().join("proc.tar.bz2");
        let dane = tar_bajty(|b| {
            dodaj_tar_plik(b, "Git/etc/profile", b"p", 0o644);
            dodaj_tar_link(b, "Git/dev/fd", "/proc/self/fd", EntryType::Symlink, 0o777);
            dodaj_tar_link(b, "Git/etc/mtab", "/proc/mounts", EntryType::Symlink, 0o777);
        });
        tar_plik(&proc, &dane, true);
        #[cfg(unix)]
        {
            let blad = rozpakuj(&proc, &t.sciezka().join("p"), "tar.bz2", 1, None).unwrap_err();
            assert!(blad.to_string().contains("archiwum"), "{blad}");
        }
        #[cfg(windows)]
        {
            let katp = t.sciezka().join("p");
            rozpakuj(&proc, &katp, "tar.bz2", 1, None).unwrap();
            assert!(katp.join("etc").join("profile").is_file());
            assert!(!katp.join("dev").join("fd").exists());
        }
    }

    #[test]
    fn usun_i_zmien_nazwe_po_rozpakowaniu() {
        let t = Katalog::nowy();
        let k = t.sciezka().join("pt");
        fs::create_dir_all(k.join("lib64")).unwrap();
        fs::write(k.join("adb.exe"), b"adb").unwrap();
        fs::write(k.join("lib64").join("libc++.so"), b"x").unwrap();
        fs::write(k.join("exiftool(-k).exe"), b"exif").unwrap();
        po_rozpakowaniu(
            &k,
            &["adb.exe".to_owned(), "lib64".to_owned()],
            &[("exiftool(-k).exe".to_owned(), "exiftool.exe".to_owned())],
        )
        .unwrap();
        assert!(!k.join("adb.exe").exists());
        assert!(!k.join("lib64").exists());
        assert_eq!(fs::read(k.join("exiftool.exe")).unwrap(), b"exif");
        let blad = po_rozpakowaniu(&k, &["nie-ma.exe".to_owned()], &[]).unwrap_err();
        assert!(blad.to_string().contains("usun: nie ma nie-ma.exe"));
        let blad = po_rozpakowaniu(&k, &["../poza".to_owned()], &[]).unwrap_err();
        assert!(blad.to_string().contains("ścieżką względną"));
        fs::write(k.join("fastboot.exe"), b"f").unwrap();
        let blad = po_rozpakowaniu(
            &k,
            &[],
            &[("exiftool.exe".to_owned(), "fastboot.exe".to_owned())],
        )
        .unwrap_err();
        assert!(blad.to_string().contains("fastboot.exe już jest"));
        let blad = po_rozpakowaniu(
            &k,
            &[],
            &[("nie-ma".to_owned(), "x".to_owned())],
        )
        .unwrap_err();
        assert!(blad.to_string().contains("zmien_nazwe: nie ma nie-ma"));
        let blad = w_katalogu(&k, "C:/x", "pole").unwrap_err();
        assert!(blad.to_string().contains("ścieżką względną"));
        assert!(w_katalogu(&k, "a/b", "pole").is_ok());
    }

    #[test]
    fn zamien_ponawia_na_windows() {
        let t = Katalog::nowy();
        let nowy = t.sciezka().join("a.new");
        fs::create_dir(&nowy).unwrap();
        let docelowy = t.sciezka().join("a");
        zamien(&nowy, &docelowy, 12).unwrap();
        assert!(docelowy.is_dir());
        let mut proby = 0;
        let mut czasy = Vec::new();
        let mut podmien = |_: &Path, _: &Path| -> Result<(), Blad> {
            proby += 1;
            if proby < 3 {
                #[cfg(unix)]
                let e = io::Error::from_raw_os_error(libc::EACCES);
                #[cfg(windows)]
                let e = io::Error::from_raw_os_error(5);
                Err(Blad::systemu(e, Path::new("a")))
            } else {
                Ok(())
            }
        };
        let mut odmowa = |b: &Blad| b.zrodlo_systemu().is_some_and(system::odmowa_dostepu);
        let mut czekaj = |s: f64| -> Result<(), Blad> {
            czasy.push(s);
            Ok(())
        };
        zamien_ponawiaj(
            Path::new("z"),
            Path::new("na"),
            12,
            true,
            &mut podmien,
            &mut odmowa,
            &mut czekaj,
        )
        .unwrap();
        assert_eq!(proby, 3);
        assert_eq!(czasy, [0.25, 0.5]);
        let mut proby2 = 0;
        let mut podmien2 = |_: &Path, _: &Path| -> Result<(), Blad> {
            proby2 += 1;
            #[cfg(unix)]
            let e = io::Error::from_raw_os_error(libc::EACCES);
            #[cfg(windows)]
            let e = io::Error::from_raw_os_error(5);
            Err(Blad::systemu(e, Path::new("a")))
        };
        let mut czekaj2 = |_: f64| -> Result<(), Blad> { Ok(()) };
        assert!(
            zamien_ponawiaj(
                Path::new("z"),
                Path::new("na"),
                12,
                false,
                &mut podmien2,
                &mut odmowa,
                &mut czekaj2
            )
            .is_err()
        );
        assert_eq!(proby2, 1);
        let mut podmien3 = |_: &Path, _: &Path| -> Result<(), Blad> {
            Err(Blad::systemu(
                io::Error::from(io::ErrorKind::NotFound),
                Path::new("a"),
            ))
        };
        assert!(
            zamien_ponawiaj(
                Path::new("z"),
                Path::new("na"),
                12,
                true,
                &mut podmien3,
                &mut odmowa,
                &mut czekaj2
            )
            .is_err()
        );
        let mut nic = |_: &Path, _: &Path| -> Result<(), Blad> { Ok(()) };
        assert!(
            zamien_ponawiaj(
                Path::new("z"),
                Path::new("na"),
                0,
                true,
                &mut nic,
                &mut odmowa,
                &mut czekaj2
            )
            .is_ok()
        );
    }

    #[test]
    fn usun_drzewo_i_kopiuj_cele() {
        let t = Katalog::nowy();
        let k = t.sciezka().join("drzewo");
        fs::create_dir_all(k.join("a").join("b")).unwrap();
        fs::write(k.join("a").join("b").join("plik"), b"x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(
                k.join("a").join("b").join("plik"),
                fs::Permissions::from_mode(0o400),
            )
            .unwrap();
        }
        usun_drzewo(&k).unwrap();
        assert!(!k.exists());
        let plik = t.sciezka().join("plik");
        fs::write(&plik, b"y").unwrap();
        let blad = usun_drzewo(&plik).unwrap_err();
        #[cfg(unix)]
        assert_eq!(
            blad.zrodlo_systemu().map(|e| e.raw_os_error()),
            Some(20),
            "{blad}"
        );
        #[cfg(windows)]
        assert!(blad.zrodlo_systemu().is_some(), "{blad}");
        #[cfg(unix)]
        {
            let link = t.sciezka().join("link");
            std::os::unix::fs::symlink(&plik, &link).unwrap();
            assert!(usun_drzewo(&link).is_err());
            assert!(plik.exists());
        }
        let zrodlo = t.sciezka().join("zrodlo");
        fs::create_dir_all(&zrodlo).unwrap();
        fs::write(zrodlo.join("f"), b"dane").unwrap();
        let cel = t.sciezka().join("cel");
        kopiuj_cele(&[(cel.clone(), zrodlo.clone())], true).unwrap();
        assert_eq!(fs::read(cel.join("f")).unwrap(), b"dane");
        let cel2 = t.sciezka().join("cel2");
        let brak = t.sciezka().join("nie-ma");
        kopiuj_cele(&[(cel2, brak)], false).unwrap();
        assert!(!t.sciezka().join("cel2").exists());
    }

    #[test]
    fn zainstaluj_atomowo_i_bez_ponownego_pobrania() {
        let t = Katalog::nowy();
        let zrodlo = t.sciezka().join("uv.zip");
        zip_plik(&zrodlo, &[("uv.exe", b"udawany")]);
        let dane = fs::read(&zrodlo).unwrap();
        let serwer = Serwer::nowy(&[("/uv.zip", &dane)]);
        let wpis = WpisPliku {
            url: serwer.url("/uv.zip"),
            sha256: hex_sha(&dane),
            rozmiar: Some(dane.len() as i64),
            format: Some("zip".to_owned()),
            ..WpisPliku::default()
        };
        let mut wyj = pamiec();
        let mut opcje = OpcjeInstalacji {
            pasek: false,
            wyjscie: &mut wyj,
            usun_archiwum: false,
            postep: None,
        };
        let kat = zainstaluj(
            "uv",
            "0.12.13+x",
            &wpis,
            &t.sciezka().join("n"),
            &t.sciezka().join("pob"),
            &mut opcje,
        )
        .unwrap();
        assert_eq!(kat, t.sciezka().join("n").join("uv").join("0.12.13"));
        assert_eq!(fs::read(kat.join("uv.exe")).unwrap(), b"udawany");
        assert!(kat.join(".jarvo-suma").is_file());
        serwer.usun("/uv.zip");
        let mut wyj2 = pamiec();
        let mut opcje2 = OpcjeInstalacji {
            pasek: false,
            wyjscie: &mut wyj2,
            usun_archiwum: false,
            postep: None,
        };
        assert_eq!(
            zainstaluj(
                "uv",
                "0.12.13+x",
                &wpis,
                &t.sciezka().join("n"),
                &t.sciezka().join("pob"),
                &mut opcje2
            )
            .unwrap(),
            kat
        );
        assert!(fs::read_dir(t.sciezka().join("n").join("uv")).unwrap().all(|w| {
            !w.unwrap().file_name().to_string_lossy().ends_with(".new")
        }));
    }

    #[test]
    fn zainstaluj_format_plik_nazwa_i_blad_manifestu() {
        let t = Katalog::nowy();
        let tresc = b"MZ udawane jq";
        let serwer = Serwer::nowy(&[("/jq-windows-amd64.exe", tresc), ("/agent%2Bb", b"ab")]);
        let wpis = WpisPliku {
            url: serwer.url("/jq-windows-amd64.exe"),
            sha256: hex_sha(tresc),
            rozmiar: Some(tresc.len() as i64),
            format: Some("plik".to_owned()),
            nazwa_pliku: Some("jq.exe".to_owned()),
            ..WpisPliku::default()
        };
        let mut wyj = pamiec();
        let mut opcje = OpcjeInstalacji {
            pasek: false,
            wyjscie: &mut wyj,
            usun_archiwum: false,
            postep: None,
        };
        let kat = zainstaluj(
            "jq",
            "1.8.2",
            &wpis,
            &t.sciezka().join("n"),
            &t.sciezka().join("pob"),
            &mut opcje,
        )
        .unwrap();
        let mut nazwy: Vec<String> = fs::read_dir(&kat)
            .unwrap()
            .map(|w| w.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        nazwy.sort();
        assert_eq!(nazwy, [".jarvo-suma", "jq.exe"]);
        assert_eq!(fs::read(kat.join("jq.exe")).unwrap(), tresc);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(kat.join("jq.exe")).unwrap().permissions().mode() & 0o777,
                0o755
            );
        }
        let wpis2 = WpisPliku {
            url: serwer.url("/agent%2Bb"),
            sha256: hex_sha(b"ab"),
            rozmiar: Some(2),
            format: Some("plik".to_owned()),
            ..WpisPliku::default()
        };
        let kat2 = zainstaluj(
            "ab",
            "1",
            &wpis2,
            &t.sciezka().join("n"),
            &t.sciezka().join("pob"),
            &mut opcje,
        )
        .unwrap();
        assert_eq!(fs::read(kat2.join("agent+b")).unwrap(), b"ab");

        let z = t.sciezka().join("pt.zip");
        zip_plik(
            &z,
            &[
                ("platform-tools/adb.exe", b"a"),
                ("platform-tools/sqlite3.exe", b"s"),
                ("platform-tools/lib64/libc++.so", b"x"),
                ("platform-tools/exiftool(-k).exe", b"e"),
            ],
        );
        let dane = fs::read(&z).unwrap();
        let serwer2 = Serwer::nowy(&[("/pt.zip", &dane)]);
        let wpis3 = WpisPliku {
            url: serwer2.url("/pt.zip"),
            sha256: hex_sha(&dane),
            rozmiar: Some(dane.len() as i64),
            format: Some("zip".to_owned()),
            usun_poziom: 1,
            zmien_nazwe: vec![(
                "exiftool(-k).exe".to_owned(),
                "exiftool.exe".to_owned(),
            )],
            usun: vec![
                "sqlite3.exe".to_owned(),
                "lib64".to_owned(),
            ],
            ..WpisPliku::default()
        };
        let kat3 = zainstaluj(
            "platform-tools",
            "37.0.1",
            &wpis3,
            &t.sciezka().join("n"),
            &t.sciezka().join("pob"),
            &mut opcje,
        )
        .unwrap();
        let nazwy3: Vec<String> = fs::read_dir(&kat3)
            .unwrap()
            .map(|w| w.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(nazwy3.contains(&"adb.exe".to_owned()));
        assert!(nazwy3.contains(&"exiftool.exe".to_owned()));
        assert!(!nazwy3.contains(&"sqlite3.exe".to_owned()));
        assert!(!nazwy3.contains(&"lib64".to_owned()));

        let zle = WpisPliku {
            usun: vec!["nie-ma.exe".to_owned()],
            ..wpis3.clone()
        };
        let blad = zainstaluj(
            "pt-zle",
            "1",
            &zle,
            &t.sciezka().join("n"),
            &t.sciezka().join("pob"),
            &mut opcje,
        )
        .unwrap_err();
        assert!(blad.to_string().contains("usun: nie ma nie-ma.exe"));
        assert!(!t.sciezka().join("n").join("pt-zle").join("1").exists());
        let katalog_pt = t.sciezka().join("n").join("pt-zle");
        assert!(!katalog_pt.exists() || fs::read_dir(&katalog_pt).unwrap().next().is_none());
    }

    #[test]
    fn zainstaluj_znacznik_z_bootstrapu_bez_sieci() {
        let t = Katalog::nowy();
        let suma = "a".repeat(64);
        let kat = t.sciezka().join("n").join("python313").join("3.13.17");
        fs::create_dir_all(&kat).unwrap();
        fs::write(kat.join(".jarvo-suma"), format!("{suma}\n")).unwrap();
        let wpis = WpisPliku {
            url: "https://127.0.0.1.invalid/x".to_owned(),
            sha256: suma,
            ..WpisPliku::default()
        };
        let mut wyj = pamiec();
        let mut opcje = OpcjeInstalacji {
            pasek: false,
            wyjscie: &mut wyj,
            usun_archiwum: false,
            postep: None,
        };
        assert_eq!(
            zainstaluj(
                "python313",
                "3.13.17+20261021",
                &wpis,
                &t.sciezka().join("n"),
                &t.sciezka().join("pob"),
                &mut opcje
            )
            .unwrap(),
            kat
        );
    }

    #[test]
    fn zainstaluj_model_wszystkie_pliki_i_poza_katalog() {
        let t = Katalog::nowy();
        let tresc = b"wagi";
        let serwer = Serwer::nowy(&[("/w.onnx", tresc)]);
        let model = Model {
            katalog: "glos".to_owned(),
            pliki: vec![PlikModelu {
                cel: "meski/w.onnx".to_owned(),
                url: serwer.url("/w.onnx"),
                sha256: hex_sha(tresc),
                rozmiar: Some(tresc.len() as i64),
            }],
        };
        let mut wyj = pamiec();
        let mut opcje = OpcjeInstalacji {
            pasek: false,
            wyjscie: &mut wyj,
            usun_archiwum: false,
            postep: None,
        };
        let kat = zainstaluj_model("glos", &model, &t.sciezka().join("models"), &mut opcje)
            .unwrap();
        assert_eq!(kat, t.sciezka().join("models").join("glos"));
        assert_eq!(
            fs::read(kat.join("meski").join("w.onnx")).unwrap(),
            tresc
        );
        let zly = Model {
            katalog: "glos".to_owned(),
            pliki: vec![PlikModelu {
                cel: "../poza.onnx".to_owned(),
                url: serwer.url("/w.onnx"),
                sha256: hex_sha(tresc),
                rozmiar: Some(tresc.len() as i64),
            }],
        };
        let blad = zainstaluj_model("glos", &zly, &t.sciezka().join("models"), &mut opcje)
            .unwrap_err();
        assert!(blad.to_string().contains("poza katalog"));
        assert!(!t.sciezka().join("models").join("poza.onnx").exists());
    }

    #[test]
    fn zainstaluj_model_postep_zbiera_pliki() {
        let t = Katalog::nowy();
        let serwer = Serwer::nowy(&[("/a", b"abc"), ("/b", b"defg")]);
        let model = Model {
            katalog: "m".to_owned(),
            pliki: vec![
                PlikModelu {
                    cel: "a".to_owned(),
                    url: serwer.url("/a"),
                    sha256: hex_sha(b"abc"),
                    rozmiar: Some(3),
                },
                PlikModelu {
                    cel: "b".to_owned(),
                    url: serwer.url("/b"),
                    sha256: hex_sha(b"defg"),
                    rozmiar: Some(4),
                },
            ],
        };
        let mut wyj = pamiec();
        let mut postepy: Vec<(i64, i64, String)> = Vec::new();
        let mut cb = |mam: i64, razem: i64, nazwa: &str| -> Result<(), Blad> {
            postepy.push((mam, razem, nazwa.to_owned()));
            Ok(())
        };
        let mut opcje = OpcjeInstalacji {
            pasek: false,
            wyjscie: &mut wyj,
            usun_archiwum: false,
            postep: Some(&mut cb),
        };
        zainstaluj_model("m", &model, &t.sciezka().join("models"), &mut opcje).unwrap();
        assert!(postepy.iter().any(|(m, r, n)| *m == 7 && *r == 7 && n == "m: b"));
    }

    #[test]
    fn w_srodku_poza_i_wewnatrz_katalogu() {
        let t = Katalog::nowy();
        let k = t.sciezka().join("k");
        fs::create_dir_all(&k).unwrap();
        assert_eq!(w_srodku(&k, "a/b").unwrap(), k.join("a").join("b"));
        let blad = w_srodku(&k, "../x").unwrap_err();
        assert!(blad.to_string().contains("poza katalog"));
    }

    #[test]
    fn usun_plik_po_rozpakowaniu_linku() {
        let t = Katalog::nowy();
        let k = t.sciezka().join("k");
        fs::create_dir_all(&k).unwrap();
        let cel = t.sciezka().join("cel");
        fs::write(&cel, b"x").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&cel, k.join("link")).unwrap();
            po_rozpakowaniu(&k, &["link".to_owned()], &[]).unwrap();
            assert!(!k.join("link").exists());
            assert!(cel.exists());
        }
    }
}
