//! Odinstalowanie Jarva natywnie: `jarvo uninstall [--all] [--yes] [--json]` (docs/NATYWNIE.md: N11, c4
//! „jarvo uninstall”, D08, T08, etap E13), a do tego narzędzia wspólne z aktualizacją: lista procesów z pełną
//! ścieżką programu i wierszem polecenia (Windows: Win32, Linux: /proc, macOS: ps), procesy, które korzystają
//! z katalogu, usuwanie drzew mimo plików tylko do odczytu, dowiązań i zablokowanych plików, skan śladów.
//!
//! Logika bez Pythona. Moduły sąsiadów z umowy (instalator, zmiany_hosta, autostart) woła wiązanie przez interfejs
//! zwrotny `Sasiedzi`; otoczenie instalatora i zaplecze odinstalowania to interfejsy `Otoczenie` i `Zaplecze`.
//! Każde czekanie (proces, strumień, limit czasu, ponowienie) ma parametr `przerwanie` i kończy się
//! `BladOd::Przerwanie`, które wiązanie zamienia na `KeyboardInterrupt`.

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::blad::{Blad, Rodzaj};
use crate::fundament::json::tekst_pythona;
use crate::fundament::proces;
use crate::otoczenie::{Bez, Otoczenie as OtoczenieRdzenia, Proces as OtoczenieProcesu};
use crate::sciezki::{self, Uklad};
pub use crate::sciezki::{LINUX, MACOS, WINDOWS};
use crate::system;

pub const KLUCZ_APLIKACJI: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
pub const KLUCZ_RUNONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
pub const NAZWA_APLIKACJI: &str = "Jarvo";
pub const MAGAZYN_KLUCZA: &str = "jarvo-github";
pub const CZAS_SPRZATANIA: i64 = 60;
pub const CZAS_KONCA: f64 = 10.0;
pub const ZNACZNIKI_INSTALACJI: [(&str, &str); 4] = [
    ("program", "current.json"),
    ("stan", "narzedzia.json"),
    ("stan", "zmiany-hosta.jsonl"),
    ("stan", "nadzorca.json"),
];
pub const TAK: [&str; 4] = ["t", "tak", "y", "yes"];
pub const FLAGA_LINKU: u32 = 0x400;
pub const APOSTROFY: [char; 5] = ['\'', '‘', '’', '‚', '‛'];
pub const CUDZYSLOW: &str = "|";

/// Błąd wywołania Pythona albo sąsiada spoza rdzenia (typ i treść jak wyjątek Pythona).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wywolanie {
    pub typ: String,
    pub tekst: String,
    pub import_error: bool,
    pub blad_instalacji: bool,
    pub blad_autostartu: bool,
    pub oserror: bool,
}

/// Błąd funkcji odinstalowania: błąd rdzenia, przerwanie sygnałem, wyjątek sąsiada albo odmowa z komunikatem
/// `BladOdinstalowania`.
#[derive(Debug)]
pub enum BladOd {
    Blad(Blad),
    Przerwanie,
    Wywolanie(Wywolanie),
    Odmowa(String),
}

impl From<Blad> for BladOd {
    fn from(blad: Blad) -> Self {
        BladOd::Blad(blad)
    }
}

impl fmt::Display for BladOd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.tekst())
    }
}

fn typ_bledu(blad: &Blad) -> String {
    match blad {
        Blad::System { .. } => "OSError".to_owned(),
        Blad::Utf8 { .. } => "UnicodeDecodeError".to_owned(),
        Blad::Json { .. } => "JSONDecodeError".to_owned(),
        Blad::Komunikat { rodzaj, .. } => match rodzaj {
            Rodzaj::System => "OSError",
            Rodzaj::BrakPliku => "FileNotFoundError",
            Rodzaj::PlikIstnieje => "FileExistsError",
            Rodzaj::Zajety => "BlockingIOError",
            Rodzaj::Nieosiagalne => "AssertionError",
            Rodzaj::BrakDomu => "RuntimeError",
            Rodzaj::ZlaWartosc => "ValueError",
            Rodzaj::BrakKlucza => "KeyError",
            Rodzaj::ZlyTyp => "TypeError",
            Rodzaj::BrakAtrybutu => "AttributeError",
            Rodzaj::Uklad => "BladUkladu",
            Rodzaj::BrakNarzedzia => "BrakNarzedzia",
            Rodzaj::Venv => "BladVenvu",
            Rodzaj::Pobieranie => "BladPobierania",
            Rodzaj::BadZip => "BadZipFile",
            Rodzaj::Tar => "ReadError",
            Rodzaj::Tesseract => "BladTesseracta",
            Rodzaj::Hermes => "BladHermesa",
        }
        .to_owned(),
    }
}

impl BladOd {
    /// Nazwa typu wyjątku, jak `type(e).__name__` w Pythonie.
    pub fn typ(&self) -> String {
        match self {
            BladOd::Blad(blad) => typ_bledu(blad),
            BladOd::Przerwanie => "KeyboardInterrupt".to_owned(),
            BladOd::Wywolanie(w) => w.typ.clone(),
            BladOd::Odmowa(_) => "BladOdinstalowania".to_owned(),
        }
    }

    /// Treść wyjątku, jak `str(e)` w Pythonie.
    pub fn tekst(&self) -> String {
        match self {
            BladOd::Blad(blad) => blad.to_string(),
            BladOd::Przerwanie => String::new(),
            BladOd::Wywolanie(w) => w.tekst.clone(),
            BladOd::Odmowa(tekst) => tekst.clone(),
        }
    }

    fn opis_bledu(&self) -> String {
        format!("{}: {}", self.typ(), self.tekst())
    }
}

fn blad_atrybutu(tekst: &str) -> BladOd {
    BladOd::Wywolanie(Wywolanie {
        typ: "AttributeError".to_owned(),
        tekst: tekst.to_owned(),
        import_error: false,
        blad_instalacji: false,
        blad_autostartu: false,
        oserror: false,
    })
}

/// Proces użytkownika: PID, PID rodzica, pełna ścieżka programu (albo sama nazwa, gdy system jej nie podał),
/// wiersz polecenia (może być pusty) i czas startu (do odróżnienia PID-u użytego ponownie; None = nie wiadomo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proces {
    pub pid: i32,
    pub rodzic: i32,
    pub program: String,
    pub polecenie: String,
    pub start: Option<i64>,
}

impl Proces {
    pub fn opis(&self) -> String {
        let nazwa = if self.program.is_empty() {
            "?"
        } else {
            self.program.rsplit(['\\', '/']).next().unwrap_or("?")
        };
        format!("{nazwa} (PID {})", self.pid)
    }
}

/// Otoczenie instalatora (`jarvo.instalator.Otoczenie`): zmienne procesu i dostęp do obiektu Pythona dla sąsiadów.
/// Typ wywołania sprawdzającego sygnał Pythona (Ctrl+C daje `KeyboardInterrupt`).
pub type Przerwanie<'a> = dyn FnMut() -> io::Result<()> + 'a;

pub trait Otoczenie {
    fn env(&self) -> Result<Map<String, Value>, BladOd>;
    fn jako_any(&self) -> &dyn Any;
}

/// Zaplecze odinstalowania (`jarvo.odinstalowanie.Zaplecze`): procesy, pytania, polecenia systemu, magazyn kluczy.
pub trait Zaplecze {
    fn procesy(&mut self) -> Result<Vec<Proces>, BladOd>;
    fn zakoncz(&mut self, lista: &[Proces]) -> Result<Vec<Proces>, BladOd>;
    fn odlacz(&mut self, argv: &[String], cwd: Option<&Path>) -> Result<i32, BladOd>;
    fn pytaj(&mut self, tekst: &str) -> Result<String, BladOd>;
    fn terminal(&mut self) -> Result<bool, BladOd>;
    fn wykonaj(&mut self, argv: &[String]) -> Result<(i32, String), BladOd>;
    fn aplikacje(&mut self, nazwa: &str) -> Result<Option<Map<String, Value>>, BladOd>;
    fn usun_aplikacje(&mut self, nazwa: &str) -> Result<(), BladOd>;
    fn klucz_jest(&mut self) -> Result<bool, BladOd>;
    fn usun_klucz(&mut self) -> Result<bool, BladOd>;
    fn sesja(&mut self, pid: i32) -> Result<Option<i32>, BladOd>;
    fn pid(&mut self) -> Result<i32, BladOd>;
    fn jako_any(&self) -> &dyn Any;
}

/// Interfejs zwrotny sąsiadów z umowy, których w tej gałęzi nie ma jeszcze w Ruście: `jarvo/instalator.py`,
/// `jarvo/zmiany_hosta.py` i `jarvo/autostart.py`. Wiązanie woła prawdziwe moduły Pythona.
pub trait Sasiedzi {
    fn korzen_domyslny(&self, u: &Uklad, env: &Map<String, Value>) -> Result<bool, BladOd>;
    fn bezwzgledny(&self, u: &Uklad) -> Result<Uklad, BladOd>;
    fn z_katalogiem_biezacym(&self, katalog: &Path, f: &mut dyn FnMut() -> Result<i32, BladOd>) -> Result<i32, BladOd>;
    fn oznacz_zatrzymanie(&self, u: &Uklad, ot: &mut dyn Otoczenie, powod: &str) -> Result<(), BladOd>;
    fn stan_serwisu(&self, u: &Uklad, ot: &mut dyn Otoczenie) -> Result<(Option<Value>, String), BladOd>;
    fn zatrzymaj_serwis(&self, u: &Uklad, ot: &mut dyn Otoczenie, powod: &str) -> Result<bool, BladOd>;
    fn stan_autostartu(
        &self,
        u: &Uklad,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
    ) -> Result<Map<String, Value>, BladOd>;
    fn autostart_wylacz(
        &self,
        u: &Uklad,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
    ) -> Result<Map<String, Value>, BladOd>;
    fn wpisy_zmian_hosta(&self, u: &Uklad) -> Result<Vec<Value>, BladOd>;
    fn zapomnij_plik(&self, u: &Uklad, szczegoly: &Map<String, Value>) -> Result<usize, BladOd>;
    fn cofnij_zmiany(
        &self,
        u: &Uklad,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        log: &mut dyn FnMut(&str) -> Result<(), BladOd>,
    ) -> Result<Vec<Value>, BladOd>;
    fn korzen_polecenia(&self, tekst: &str) -> Result<Option<String>, BladOd>;
    fn znacznik(&self) -> Result<String, BladOd>;
    fn czytaj_path_uzytkownika(&self, ot: &mut dyn Otoczenie) -> Result<Option<String>, BladOd>;
    fn klucz_path(&self, wpis: &str) -> Result<String, BladOd>;
    fn python_w_korzeniu(&self, u: &Uklad) -> Result<Option<PathBuf>, BladOd>;
    fn dom(&self) -> Result<PathBuf, BladOd>;
}

/// Otoczenie jako mapa wartości z JSON albo słownika Pythona (`env.get(nazwa)`).
#[derive(Debug)]
pub struct EnvWartosci<'a>(pub &'a Map<String, Value>);

impl OtoczenieRdzenia for EnvWartosci<'_> {
    fn surowa(&self, nazwa: &str) -> Option<OsString> {
        self.0.get(nazwa).and_then(|v| match v {
            Value::Null => None,
            Value::String(s) => Some(os_z_tekstu(s)),
            Value::Bool(b) => Some(OsString::from(if *b { "True" } else { "False" })),
            Value::Number(n) => Some(OsString::from(n.to_string())),
            _ => None,
        })
    }
}

fn prawda_value(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

const ZNACZNIK_SURROGATU: char = '\u{fffe}';

/// Zakodowanie napisu z kodekami Pythona (także samotne surrogaty) do poprawnego UTF-8:
/// U+FFFE to znak ucieczki, U+FFFE -> U+FFFE + 'f', samotny surrogat D800..DFFF -> U+FFFE + E000..E7FF.
fn napis_z_kodow(kody: &[u32]) -> String {
    let mut wynik = String::new();
    for &kod in kody {
        if kod == 0xfffe {
            wynik.push(ZNACZNIK_SURROGATU);
            wynik.push('f');
        } else if (0xd800..=0xdfff).contains(&kod) {
            wynik.push(ZNACZNIK_SURROGATU);
            if let Some(z) = char::from_u32(0xe000 + (kod - 0xd800)) {
                wynik.push(z);
            }
        } else if let Some(z) = char::from_u32(kod) {
            wynik.push(z);
        }
    }
    wynik
}

/// Odwrotność `napis_z_kodow`.
fn kody_z_napisu(s: &str) -> Vec<u32> {
    let mut wynik = Vec::with_capacity(s.len());
    let mut znaki = s.chars();
    while let Some(z) = znaki.next() {
        if z == ZNACZNIK_SURROGATU {
            match znaki.next() {
                Some('f') => wynik.push(0xfffe),
                Some(d) if ('\u{e000}'..='\u{e7ff}').contains(&d) => {
                    wynik.push(0xd800 + (d as u32 - 0xe000));
                }
                Some(inny) => {
                    wynik.push(0xfffe);
                    wynik.push(inny as u32);
                }
                None => wynik.push(0xfffe),
            }
        } else {
            wynik.push(z as u32);
        }
    }
    wynik
}

fn dodaj_utf8(kod: u32, out: &mut Vec<u8>) {
    if kod <= 0x7f {
        out.push(kod as u8);
    } else if kod <= 0x7ff {
        out.push(0xc0 | (kod >> 6) as u8);
        out.push(0x80 | (kod & 0x3f) as u8);
    } else if kod <= 0xffff {
        out.push(0xe0 | (kod >> 12) as u8);
        out.push(0x80 | ((kod >> 6) & 0x3f) as u8);
        out.push(0x80 | (kod & 0x3f) as u8);
    } else if kod <= 0x10ffff {
        out.push(0xf0 | (kod >> 18) as u8);
        out.push(0x80 | ((kod >> 12) & 0x3f) as u8);
        out.push(0x80 | ((kod >> 6) & 0x3f) as u8);
        out.push(0x80 | (kod & 0x3f) as u8);
    }
}

fn kody_z_wtf8(bajty: &[u8]) -> Vec<u32> {
    let mut wynik = Vec::new();
    let mut i = 0;
    while i < bajty.len() {
        let b = bajty[i];
        if b < 0x80 {
            wynik.push(b as u32);
            i += 1;
            continue;
        }
        let (dlugosc, min, start) = match b {
            0xc2..=0xdf => (2, 0x80, (b & 0x1f) as u32),
            0xe0..=0xef => (3, 0x800, (b & 0x0f) as u32),
            0xf0..=0xf4 => (4, 0x10000, (b & 0x07) as u32),
            _ => {
                wynik.push(0xfffd);
                i += 1;
                continue;
            }
        };
        if i + dlugosc > bajty.len() {
            wynik.push(0xfffd);
            i += 1;
            continue;
        }
        let mut kod = start;
        let mut ok = true;
        for j in 1..dlugosc {
            let c = bajty[i + j];
            if c & 0xc0 != 0x80 {
                ok = false;
                break;
            }
            kod = (kod << 6) | (c & 0x3f) as u32;
        }
        if ok && kod >= min && kod <= 0x10ffff {
            wynik.push(kod);
            i += dlugosc;
        } else {
            wynik.push(0xfffd);
            i += 1;
        }
    }
    wynik
}

/// Napis z WTF-8 (surrogaty dozwolone, jak `str.encode("utf-8", "surrogatepass")`) do postaci rdzenia.
pub fn napis_z_wtf8(bajty: &[u8]) -> String {
    napis_z_kodow(&kody_z_wtf8(bajty))
}

/// Napis rdzenia z samotnymi surrogatami do WTF-8 (do Pythona `decode("utf-8", "surrogatepass")`).
pub fn wtf8_z_napisu(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for kod in kody_z_napisu(s) {
        dodaj_utf8(kod, &mut out);
    }
    out
}

fn kody_z_surrogateescape(bajty: &[u8]) -> Vec<u32> {
    let mut wynik = Vec::new();
    let mut i = 0;
    while i < bajty.len() {
        let b = bajty[i];
        if b < 0x80 {
            wynik.push(b as u32);
            i += 1;
            continue;
        }
        let (dlugosc, min, start) = match b {
            0xc2..=0xdf => (2, 0x80, (b & 0x1f) as u32),
            0xe0..=0xef => (3, 0x800, (b & 0x0f) as u32),
            0xf0..=0xf4 => (4, 0x10000, (b & 0x07) as u32),
            _ => {
                wynik.push(0xdc00 + b as u32);
                i += 1;
                continue;
            }
        };
        if i + dlugosc > bajty.len() {
            wynik.push(0xdc00 + b as u32);
            i += 1;
            continue;
        }
        let mut kod = start;
        let mut ok = true;
        for j in 1..dlugosc {
            let c = bajty[i + j];
            if c & 0xc0 != 0x80 {
                ok = false;
                break;
            }
            kod = (kod << 6) | (c & 0x3f) as u32;
        }
        if ok && kod >= min && kod <= 0x10ffff && !(0xd800..=0xdfff).contains(&kod) {
            wynik.push(kod);
            i += dlugosc;
        } else {
            wynik.push(0xdc00 + b as u32);
            i += 1;
        }
    }
    wynik
}

/// `bajty.decode("utf-8", "surrogateescape")` w postaci rdzenia.
fn napis_z_surrogateescape(bajty: &[u8]) -> String {
    napis_z_kodow(&kody_z_surrogateescape(bajty))
}

/// `str(Path)` z `pathlib` (na POSIX z surrogateescape, na Windows z par surrogatów).
pub fn tekst_sciezki(p: &Path) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        napis_z_surrogateescape(p.as_os_str().as_bytes())
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        napis_z_utf16(&p.as_os_str().encode_wide().collect::<Vec<_>>())
    }
    #[cfg(not(any(unix, windows)))]
    {
        p.to_string_lossy().into_owned()
    }
}

pub fn tekst_z_os(os: &OsStr) -> String {
    tekst_sciezki(Path::new(os))
}

/// `Path(napis)` dla napisu w postaci rdzenia.
fn sciezka_z_tekstu(s: &str) -> PathBuf {
    let kody = kody_z_napisu(s);
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let mut bajty = Vec::new();
        for kod in kody {
            if (0xdc80..=0xdcff).contains(&kod) {
                bajty.push((kod - 0xdc00) as u8);
            } else if (0xd800..=0xdfff).contains(&kod) {
                dodaj_utf8(0xfffd, &mut bajty);
            } else {
                dodaj_utf8(kod, &mut bajty);
            }
        }
        PathBuf::from(OsString::from_vec(bajty))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let mut jednostki = Vec::new();
        for kod in kody {
            if kod <= 0xffff {
                jednostki.push(kod as u16);
            } else if kod <= 0x10ffff {
                let k = kod - 0x10000;
                jednostki.push((0xd800 + (k >> 10)) as u16);
                jednostki.push((0xdc00 + (k & 0x3ff)) as u16);
            } else {
                jednostki.push(0xfffd);
            }
        }
        PathBuf::from(OsString::from_wide(&jednostki))
    }
    #[cfg(not(any(unix, windows)))]
    {
        PathBuf::from(s)
    }
}

/// `os.fsencode(napis)` do `OsString` (argumenty procesu).
pub fn os_z_tekstu(s: &str) -> OsString {
    sciezka_z_tekstu(s).into_os_string()
}

#[cfg(windows)]
fn napis_z_utf16(jednostki: &[u16]) -> String {
    let mut kody = Vec::with_capacity(jednostki.len());
    let mut i = 0;
    while i < jednostki.len() {
        let u = jednostki[i];
        if (0xd800..=0xdbff).contains(&u) && i + 1 < jednostki.len() {
            let n = jednostki[i + 1];
            if (0xdc00..=0xdfff).contains(&n) {
                kody.push(0x10000 + (((u - 0xd800) as u32) << 10) + (n - 0xdc00) as u32);
                i += 2;
                continue;
            }
        }
        kody.push(u as u32);
        i += 1;
    }
    napis_z_kodow(&kody)
}

fn skroc_znaki(s: &str, n: usize) -> String {
    let kody: Vec<u32> = kody_z_napisu(s).into_iter().take(n).collect();
    napis_z_kodow(&kody)
}

// Znaki, dla których `str.casefold()` w Pythonie różni się od małych liter (pełne składanie Unicode).
// Pozostałe znaki mają jednoznakowe małe litery, więc wystarcza `char::to_lowercase()`.
const CASEFOLD_WYJATKI: &[(u32, &str)] = &[
    (0x00B5, "μ"),
    (0x00DF, "ss"),
    (0x0130, "i\u{307}"),
    (0x0149, "ʼn"),
    (0x017F, "s"),
    (0x01F0, "ǰ"),
    (0x0345, "ι"),
    (0x0390, "ΐ"),
    (0x03B0, "ΰ"),
    (0x03C2, "σ"),
    (0x03D0, "β"),
    (0x03D1, "θ"),
    (0x03D5, "φ"),
    (0x03D6, "π"),
    (0x03F0, "κ"),
    (0x03F1, "ρ"),
    (0x03F5, "ε"),
    (0x0587, "եւ"),
    (0x13A0, "Ꭰ"),
    (0x13A1, "Ꭱ"),
    (0x13A2, "Ꭲ"),
    (0x13A3, "Ꭳ"),
    (0x13A4, "Ꭴ"),
    (0x13A5, "Ꭵ"),
    (0x13A6, "Ꭶ"),
    (0x13A7, "Ꭷ"),
    (0x13A8, "Ꭸ"),
    (0x13A9, "Ꭹ"),
    (0x13AA, "Ꭺ"),
    (0x13AB, "Ꭻ"),
    (0x13AC, "Ꭼ"),
    (0x13AD, "Ꭽ"),
    (0x13AE, "Ꭾ"),
    (0x13AF, "Ꭿ"),
    (0x13B0, "Ꮀ"),
    (0x13B1, "Ꮁ"),
    (0x13B2, "Ꮂ"),
    (0x13B3, "Ꮃ"),
    (0x13B4, "Ꮄ"),
    (0x13B5, "Ꮅ"),
    (0x13B6, "Ꮆ"),
    (0x13B7, "Ꮇ"),
    (0x13B8, "Ꮈ"),
    (0x13B9, "Ꮉ"),
    (0x13BA, "Ꮊ"),
    (0x13BB, "Ꮋ"),
    (0x13BC, "Ꮌ"),
    (0x13BD, "Ꮍ"),
    (0x13BE, "Ꮎ"),
    (0x13BF, "Ꮏ"),
    (0x13C0, "Ꮐ"),
    (0x13C1, "Ꮑ"),
    (0x13C2, "Ꮒ"),
    (0x13C3, "Ꮓ"),
    (0x13C4, "Ꮔ"),
    (0x13C5, "Ꮕ"),
    (0x13C6, "Ꮖ"),
    (0x13C7, "Ꮗ"),
    (0x13C8, "Ꮘ"),
    (0x13C9, "Ꮙ"),
    (0x13CA, "Ꮚ"),
    (0x13CB, "Ꮛ"),
    (0x13CC, "Ꮜ"),
    (0x13CD, "Ꮝ"),
    (0x13CE, "Ꮞ"),
    (0x13CF, "Ꮟ"),
    (0x13D0, "Ꮠ"),
    (0x13D1, "Ꮡ"),
    (0x13D2, "Ꮢ"),
    (0x13D3, "Ꮣ"),
    (0x13D4, "Ꮤ"),
    (0x13D5, "Ꮥ"),
    (0x13D6, "Ꮦ"),
    (0x13D7, "Ꮧ"),
    (0x13D8, "Ꮨ"),
    (0x13D9, "Ꮩ"),
    (0x13DA, "Ꮪ"),
    (0x13DB, "Ꮫ"),
    (0x13DC, "Ꮬ"),
    (0x13DD, "Ꮭ"),
    (0x13DE, "Ꮮ"),
    (0x13DF, "Ꮯ"),
    (0x13E0, "Ꮰ"),
    (0x13E1, "Ꮱ"),
    (0x13E2, "Ꮲ"),
    (0x13E3, "Ꮳ"),
    (0x13E4, "Ꮴ"),
    (0x13E5, "Ꮵ"),
    (0x13E6, "Ꮶ"),
    (0x13E7, "Ꮷ"),
    (0x13E8, "Ꮸ"),
    (0x13E9, "Ꮹ"),
    (0x13EA, "Ꮺ"),
    (0x13EB, "Ꮻ"),
    (0x13EC, "Ꮼ"),
    (0x13ED, "Ꮽ"),
    (0x13EE, "Ꮾ"),
    (0x13EF, "Ꮿ"),
    (0x13F0, "Ᏸ"),
    (0x13F1, "Ᏹ"),
    (0x13F2, "Ᏺ"),
    (0x13F3, "Ᏻ"),
    (0x13F4, "Ᏼ"),
    (0x13F5, "Ᏽ"),
    (0x13F8, "Ᏸ"),
    (0x13F9, "Ᏹ"),
    (0x13FA, "Ᏺ"),
    (0x13FB, "Ᏻ"),
    (0x13FC, "Ᏼ"),
    (0x13FD, "Ᏽ"),
    (0x1C80, "в"),
    (0x1C81, "д"),
    (0x1C82, "о"),
    (0x1C83, "с"),
    (0x1C84, "т"),
    (0x1C85, "т"),
    (0x1C86, "ъ"),
    (0x1C87, "ѣ"),
    (0x1C88, "ꙋ"),
    (0x1E96, "ẖ"),
    (0x1E97, "ẗ"),
    (0x1E98, "ẘ"),
    (0x1E99, "ẙ"),
    (0x1E9A, "aʾ"),
    (0x1E9B, "ṡ"),
    (0x1E9E, "ss"),
    (0x1F50, "ὐ"),
    (0x1F52, "ὒ"),
    (0x1F54, "ὔ"),
    (0x1F56, "ὖ"),
    (0x1F80, "ἀι"),
    (0x1F81, "ἁι"),
    (0x1F82, "ἂι"),
    (0x1F83, "ἃι"),
    (0x1F84, "ἄι"),
    (0x1F85, "ἅι"),
    (0x1F86, "ἆι"),
    (0x1F87, "ἇι"),
    (0x1F88, "ἀι"),
    (0x1F89, "ἁι"),
    (0x1F8A, "ἂι"),
    (0x1F8B, "ἃι"),
    (0x1F8C, "ἄι"),
    (0x1F8D, "ἅι"),
    (0x1F8E, "ἆι"),
    (0x1F8F, "ἇι"),
    (0x1F90, "ἠι"),
    (0x1F91, "ἡι"),
    (0x1F92, "ἢι"),
    (0x1F93, "ἣι"),
    (0x1F94, "ἤι"),
    (0x1F95, "ἥι"),
    (0x1F96, "ἦι"),
    (0x1F97, "ἧι"),
    (0x1F98, "ἠι"),
    (0x1F99, "ἡι"),
    (0x1F9A, "ἢι"),
    (0x1F9B, "ἣι"),
    (0x1F9C, "ἤι"),
    (0x1F9D, "ἥι"),
    (0x1F9E, "ἦι"),
    (0x1F9F, "ἧι"),
    (0x1FA0, "ὠι"),
    (0x1FA1, "ὡι"),
    (0x1FA2, "ὢι"),
    (0x1FA3, "ὣι"),
    (0x1FA4, "ὤι"),
    (0x1FA5, "ὥι"),
    (0x1FA6, "ὦι"),
    (0x1FA7, "ὧι"),
    (0x1FA8, "ὠι"),
    (0x1FA9, "ὡι"),
    (0x1FAA, "ὢι"),
    (0x1FAB, "ὣι"),
    (0x1FAC, "ὤι"),
    (0x1FAD, "ὥι"),
    (0x1FAE, "ὦι"),
    (0x1FAF, "ὧι"),
    (0x1FB2, "ὰι"),
    (0x1FB3, "αι"),
    (0x1FB4, "άι"),
    (0x1FB6, "ᾶ"),
    (0x1FB7, "ᾶι"),
    (0x1FBC, "αι"),
    (0x1FBE, "ι"),
    (0x1FC2, "ὴι"),
    (0x1FC3, "ηι"),
    (0x1FC4, "ήι"),
    (0x1FC6, "ῆ"),
    (0x1FC7, "ῆι"),
    (0x1FCC, "ηι"),
    (0x1FD2, "ῒ"),
    (0x1FD3, "ΐ"),
    (0x1FD6, "ῖ"),
    (0x1FD7, "ῗ"),
    (0x1FE2, "ῢ"),
    (0x1FE3, "ΰ"),
    (0x1FE4, "ῤ"),
    (0x1FE6, "ῦ"),
    (0x1FE7, "ῧ"),
    (0x1FF2, "ὼι"),
    (0x1FF3, "ωι"),
    (0x1FF4, "ώι"),
    (0x1FF6, "ῶ"),
    (0x1FF7, "ῶι"),
    (0x1FFC, "ωι"),
    (0xAB70, "Ꭰ"),
    (0xAB71, "Ꭱ"),
    (0xAB72, "Ꭲ"),
    (0xAB73, "Ꭳ"),
    (0xAB74, "Ꭴ"),
    (0xAB75, "Ꭵ"),
    (0xAB76, "Ꭶ"),
    (0xAB77, "Ꭷ"),
    (0xAB78, "Ꭸ"),
    (0xAB79, "Ꭹ"),
    (0xAB7A, "Ꭺ"),
    (0xAB7B, "Ꭻ"),
    (0xAB7C, "Ꭼ"),
    (0xAB7D, "Ꭽ"),
    (0xAB7E, "Ꭾ"),
    (0xAB7F, "Ꭿ"),
    (0xAB80, "Ꮀ"),
    (0xAB81, "Ꮁ"),
    (0xAB82, "Ꮂ"),
    (0xAB83, "Ꮃ"),
    (0xAB84, "Ꮄ"),
    (0xAB85, "Ꮅ"),
    (0xAB86, "Ꮆ"),
    (0xAB87, "Ꮇ"),
    (0xAB88, "Ꮈ"),
    (0xAB89, "Ꮉ"),
    (0xAB8A, "Ꮊ"),
    (0xAB8B, "Ꮋ"),
    (0xAB8C, "Ꮌ"),
    (0xAB8D, "Ꮍ"),
    (0xAB8E, "Ꮎ"),
    (0xAB8F, "Ꮏ"),
    (0xAB90, "Ꮐ"),
    (0xAB91, "Ꮑ"),
    (0xAB92, "Ꮒ"),
    (0xAB93, "Ꮓ"),
    (0xAB94, "Ꮔ"),
    (0xAB95, "Ꮕ"),
    (0xAB96, "Ꮖ"),
    (0xAB97, "Ꮗ"),
    (0xAB98, "Ꮘ"),
    (0xAB99, "Ꮙ"),
    (0xAB9A, "Ꮚ"),
    (0xAB9B, "Ꮛ"),
    (0xAB9C, "Ꮜ"),
    (0xAB9D, "Ꮝ"),
    (0xAB9E, "Ꮞ"),
    (0xAB9F, "Ꮟ"),
    (0xABA0, "Ꮠ"),
    (0xABA1, "Ꮡ"),
    (0xABA2, "Ꮢ"),
    (0xABA3, "Ꮣ"),
    (0xABA4, "Ꮤ"),
    (0xABA5, "Ꮥ"),
    (0xABA6, "Ꮦ"),
    (0xABA7, "Ꮧ"),
    (0xABA8, "Ꮨ"),
    (0xABA9, "Ꮩ"),
    (0xABAA, "Ꮪ"),
    (0xABAB, "Ꮫ"),
    (0xABAC, "Ꮬ"),
    (0xABAD, "Ꮭ"),
    (0xABAE, "Ꮮ"),
    (0xABAF, "Ꮯ"),
    (0xABB0, "Ꮰ"),
    (0xABB1, "Ꮱ"),
    (0xABB2, "Ꮲ"),
    (0xABB3, "Ꮳ"),
    (0xABB4, "Ꮴ"),
    (0xABB5, "Ꮵ"),
    (0xABB6, "Ꮶ"),
    (0xABB7, "Ꮷ"),
    (0xABB8, "Ꮸ"),
    (0xABB9, "Ꮹ"),
    (0xABBA, "Ꮺ"),
    (0xABBB, "Ꮻ"),
    (0xABBC, "Ꮼ"),
    (0xABBD, "Ꮽ"),
    (0xABBE, "Ꮾ"),
    (0xABBF, "Ꮿ"),
    (0xFB00, "ff"),
    (0xFB01, "fi"),
    (0xFB02, "fl"),
    (0xFB03, "ffi"),
    (0xFB04, "ffl"),
    (0xFB05, "st"),
    (0xFB06, "st"),
    (0xFB13, "մն"),
    (0xFB14, "մե"),
    (0xFB15, "մի"),
    (0xFB16, "վն"),
    (0xFB17, "մխ"),
];

/// `str.casefold()` z Pythona: pełne składanie małych liter (także rozszerzenia na wiele znaków).
fn casefold(s: &str) -> String {
    let mut kody = Vec::with_capacity(s.len());
    for kod in kody_z_napisu(s) {
        if let Ok(i) = CASEFOLD_WYJATKI.binary_search_by_key(&kod, |(k, _)| *k) {
            for z in CASEFOLD_WYJATKI[i].1.chars() {
                kody.push(z as u32);
            }
        } else if let Some(z) = char::from_u32(kod) {
            for l in z.to_lowercase() {
                kody.push(l as u32);
            }
        } else {
            kody.push(kod);
        }
    }
    napis_z_kodow(&kody)
}

fn sprawdz_przerwanie(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladOd> {
    match przerwanie() {
        Ok(()) => Ok(()),
        Err(_) => Err(BladOd::Przerwanie),
    }
}

fn sleep_przerwanie(sekundy: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladOd> {
    if sekundy <= 0.0 {
        return Ok(());
    }
    let koniec = Instant::now() + Duration::from_secs_f64(sekundy);
    loop {
        sprawdz_przerwanie(przerwanie)?;
        let zostalo = koniec.saturating_duration_since(Instant::now());
        if zostalo.is_zero() {
            break;
        }
        thread::sleep(zostalo.min(Duration::from_millis(20)));
    }
    sprawdz_przerwanie(przerwanie)
}

#[cfg(unix)]
fn teraz_iso() -> String {
    let sekundy = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    // SAFETY: `localtime_r` wypełnia lokalną strukturę `tm` dla podanego czasu.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźnik na lokalną strukturę `tm`.
    let wsk = unsafe { libc::localtime_r(&sekundy, &mut tm) };
    if wsk.is_null() {
        return String::new();
    }
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

#[cfg(windows)]
fn teraz_iso() -> String {
    #[repr(C)]
    struct SystemTime {
        rok: u16,
        miesiac: u16,
        dzien_tygodnia: u16,
        dzien: u16,
        godzina: u16,
        minuta: u16,
        sekunda: u16,
        milisekunda: u16,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTime);
    }
    // SAFETY: zera to poprawna wartość struktury przed wypełnieniem przez GetLocalTime.
    let mut st: SystemTime = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźnik na lokalną strukturę.
    unsafe { GetLocalTime(&mut st) };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        st.rok, st.miesiac, st.dzien, st.godzina, st.minuta, st.sekunda
    )
}

// ---------------------------------------------------------------- procesy

#[cfg(windows)]
mod win {
    use std::ffi::{OsStr, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    pub type Handle = *mut c_void;

    #[repr(C)]
    pub struct FileTime {
        pub low: u32,
        pub high: u32,
    }

    #[repr(C)]
    pub struct ProcessEntry32W {
        pub dw_size: u32,
        pub cnt_usage: u32,
        pub th32_process_id: u32,
        pub th32_default_heap_id: usize,
        pub th32_module_id: u32,
        pub cnt_threads: u32,
        pub th32_parent_process_id: u32,
        pub pc_pri_class_base: i32,
        pub dw_flags: u32,
        pub sz_exe_file: [u16; 260],
    }

    #[repr(C)]
    pub struct UnicodeString {
        pub length: u16,
        pub maximum_length: u16,
        pub buffer: *mut u16,
    }

    pub fn szeroki(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> Handle;
        pub fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
        pub fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
        pub fn OpenProcess(access: u32, inherit: i32, process_id: u32) -> Handle;
        pub fn QueryFullProcessImageNameW(process: Handle, flags: u32, exe_name: *mut u16, size: *mut u32) -> i32;
        pub fn GetProcessTimes(
            process: Handle,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        pub fn GetExitCodeProcess(process: Handle, code: *mut u32) -> i32;
        pub fn TerminateProcess(process: Handle, exit_code: u32) -> i32;
        pub fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        pub fn CloseHandle(handle: Handle) -> i32;
        pub fn ProcessIdToSessionId(process_id: u32, session_id: *mut u32) -> i32;
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        pub fn NtQueryInformationProcess(
            process: Handle,
            klasa: u32,
            informacja: *mut c_void,
            dlugosc: u32,
            zwrot: *mut u32,
        ) -> i32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        pub fn CredReadW(target: *const u16, typ: u32, flags: u32, cred: *mut *mut c_void) -> i32;
        pub fn CredDeleteW(target: *const u16, typ: u32, flags: u32) -> i32;
        pub fn CredFree(buffer: *mut c_void);
        pub fn RegOpenKeyExW(key: Handle, subkey: *const u16, options: u32, sam: u32, result: *mut Handle) -> i32;
        pub fn RegEnumValueW(
            key: Handle,
            index: u32,
            name: *mut u16,
            name_len: *mut u32,
            reserved: *mut u32,
            typ: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> i32;
        pub fn RegCloseKey(key: Handle) -> i32;
        pub fn RegDeleteKeyW(key: Handle, subkey: *const u16) -> i32;
    }

    pub const HKEY_CURRENT_USER: Handle = 0x8000_0001usize as Handle;
    pub const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    pub const KEY_READ: u32 = 0x20019;
    pub const ERROR_SUCCESS: i32 = 0;
    pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    pub const PROCESS_TERMINATE: u32 = 0x0001;
    pub const SYNCHRONIZE: u32 = 0x0010_0000;
    pub const STILL_ACTIVE: u32 = 259;

    pub fn wiersz_polecenia(handle: Handle) -> String {
        let mut dlugosc: u32 = 0;
        // SAFETY: pierwsze wywołanie pyta tylko o rozmiar bufora.
        unsafe {
            NtQueryInformationProcess(handle, 60, ptr::null_mut(), 0, &mut dlugosc);
        }
        if dlugosc == 0 || dlugosc > (1 << 20) {
            return String::new();
        }
        let mut bufor = vec![0u8; dlugosc as usize];
        // SAFETY: bufor ma długość podaną funkcji.
        let kod = unsafe {
            NtQueryInformationProcess(handle, 60, bufor.as_mut_ptr().cast::<c_void>(), dlugosc, &mut dlugosc)
        };
        if kod != 0 {
            return String::new();
        }
        // SAFETY: bufor zawiera strukturę UNICODE_STRING; sprawdzamy wskaźnik i długość przed odczytem.
        let napis = unsafe { &*(bufor.as_ptr().cast::<UnicodeString>()) };
        if napis.buffer.is_null() || napis.length == 0 {
            return String::new();
        }
        // SAFETY: Buffer wskazuje na `length` bajtów UTF-16 w buforze.
        let dane = unsafe { std::slice::from_raw_parts(napis.buffer, (napis.length / 2) as usize) };
        super::napis_z_utf16(dane)
    }

    pub fn zamknij(handle: Handle) {
        if !handle.is_null() {
            // SAFETY: uchwyt otwarty w tym module, zamykany raz.
            unsafe {
                CloseHandle(handle);
            }
        }
    }
}

#[cfg(windows)]
fn sesja_procesu_windows(pid: i32) -> Option<i32> {
    let mut sesja: u32 = 0;
    // SAFETY: wskaźnik na lokalną zmienną.
    let ok = unsafe { win::ProcessIdToSessionId(pid as u32, &mut sesja) };
    (ok != 0).then_some(sesja as i32)
}

/// Sesja logowania procesu na Windows (ta sama sesja = ten sam pulpit użytkownika, także podniesione programy);
/// poza Windows None.
pub fn sesja_procesu(pid: i32) -> Option<i32> {
    if !WINDOWS {
        return None;
    }
    #[cfg(windows)]
    {
        sesja_procesu_windows(pid)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        None
    }
}

#[cfg(windows)]
fn procesy_windows() -> Vec<Proces> {
    // SAFETY: zera to poprawna wartość struktur przed wypełnieniem.
    let mut wpis: win::ProcessEntry32W = unsafe { std::mem::zeroed() };
    wpis.dw_size = std::mem::size_of::<win::ProcessEntry32W>() as u32;
    // SAFETY: wywołanie Win32 z poprawnymi parametrami.
    let migawka = unsafe { win::CreateToolhelp32Snapshot(0x2, 0) };
    if migawka.is_null() || migawka == win::INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let mut wpisy: Vec<(i32, i32, String)> = Vec::new();
    // SAFETY: migawka jest poprawnym uchwytem.
    let mut jest = unsafe { win::Process32FirstW(migawka, &mut wpis) };
    while jest != 0 {
        let nazwa = {
            let koniec = wpis
                .sz_exe_file
                .iter()
                .position(|&z| z == 0)
                .unwrap_or(wpis.sz_exe_file.len());
            napis_z_utf16(&wpis.sz_exe_file[..koniec])
        };
        wpisy.push((wpis.th32_process_id as i32, wpis.th32_parent_process_id as i32, nazwa));
        // SAFETY: ten sam uchwyt migawki.
        jest = unsafe { win::Process32NextW(migawka, &mut wpis) };
    }
    // SAFETY: uchwyt z CreateToolhelp32Snapshot zamykany raz.
    unsafe {
        win::CloseHandle(migawka);
    }
    let mut wynik = Vec::new();
    for (pid, rodzic, nazwa) in wpisy {
        let mut program = String::new();
        let mut polecenie = String::new();
        let mut start = None;
        let uchwyt = if pid != 0 {
            // SAFETY: wywołanie Win32 z poprawnymi parametrami.
            unsafe { win::OpenProcess(win::PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32) }
        } else {
            std::ptr::null_mut()
        };
        if !uchwyt.is_null() {
            let mut bufor = vec![0u16; 32768];
            let mut n = bufor.len() as u32;
            // SAFETY: bufor ma podaną długość.
            let ok = unsafe { win::QueryFullProcessImageNameW(uchwyt, 0, bufor.as_mut_ptr(), &mut n) };
            if ok != 0 {
                program = napis_z_utf16(&bufor[..n as usize]);
            }
            polecenie = win::wiersz_polecenia(uchwyt);
            let mut czasy = [win::FileTime { low: 0, high: 0 }; 4];
            // SAFETY: wskaźniki na lokalne struktury.
            let ok =
                unsafe { win::GetProcessTimes(uchwyt, &mut czasy[0], &mut czasy[1], &mut czasy[2], &mut czasy[3]) };
            if ok != 0 {
                start = Some(((czasy[0].high as u64) << 32 | czasy[0].low as u64) as i64);
            }
            win::zamknij(uchwyt);
        }
        wynik.push(Proces {
            pid,
            rodzic,
            program: if program.is_empty() { nazwa } else { program },
            polecenie,
            start,
        });
    }
    wynik
}

#[cfg(not(windows))]
fn procesy_windows() -> Vec<Proces> {
    Vec::new()
}

fn procesy_linux() -> Vec<Proces> {
    #[cfg(unix)]
    // SAFETY: getuid nie przyjmuje argumentów i nie może zaszkodzić.
    let uid = unsafe { libc::getuid() };
    let mut wynik = Vec::new();
    let Ok(wejsci) = fs::read_dir("/proc") else {
        return wynik;
    };
    for wejscie in wejsci.flatten() {
        let nazwa_os = wejscie.file_name();
        let nazwa = tekst_z_os(&nazwa_os);
        if !nazwa.chars().all(|z| z.is_ascii_digit()) {
            continue;
        }
        let katalog = PathBuf::from("/proc").join(Path::new(&nazwa_os));
        let Ok(meta) = fs::metadata(&katalog) else {
            continue;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.uid() != uid {
                continue;
            }
        }
        let Ok(stat_dane) = fs::read(katalog.join("stat")) else {
            continue;
        };
        let stat_tekst = String::from_utf8_lossy(&stat_dane);
        let Ok(cmd) = fs::read(katalog.join("cmdline")) else {
            continue;
        };
        let program = fs::read_link(katalog.join("exe"))
            .map(|p| tekst_sciezki(&p))
            .unwrap_or_default();
        let polecenie = cmd
            .split(|&b| b == 0)
            .filter(|c| !c.is_empty())
            .map(napis_z_surrogateescape)
            .collect::<Vec<_>>()
            .join(" ");
        let reszta = stat_tekst
            .rsplit_once(')')
            .map(|(_, r)| r)
            .unwrap_or(stat_tekst.as_ref());
        let mut pola = reszta.split_whitespace();
        let rodzic = pola
            .nth(1)
            .filter(|p| p.chars().all(|z| z.is_ascii_digit()))
            .and_then(|p| p.parse::<i32>().ok())
            .unwrap_or(0);
        let start = pola
            .nth(17)
            .filter(|p| p.chars().all(|z| z.is_ascii_digit()))
            .and_then(|p| p.parse::<i64>().ok());
        let pierwszy = polecenie.split(' ').next().unwrap_or("");
        let program = if program.is_empty() {
            pierwszy.to_owned()
        } else {
            program
        };
        if let Ok(pid) = nazwa.parse::<i32>() {
            wynik.push(Proces {
                pid,
                rodzic,
                program,
                polecenie,
                start,
            });
        }
    }
    wynik
}

fn podziel_na_czesci(linia: &str, maks: usize) -> Vec<String> {
    let mut czesci = Vec::new();
    let mut reszta = linia;
    while czesci.len() + 1 < maks {
        let bez = reszta.trim_start_matches(system::py_isspace);
        if bez.is_empty() {
            return czesci;
        }
        let koniec = bez.find(system::py_isspace).unwrap_or(bez.len());
        czesci.push(bez[..koniec].to_owned());
        reszta = &bez[koniec..];
    }
    let bez = reszta.trim_start_matches(system::py_isspace);
    if !bez.is_empty() {
        czesci.push(bez.to_owned());
    }
    czesci
}

fn procesy_ps(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Vec<Proces>, BladOd> {
    let ps = if Path::new("/bin/ps").exists() {
        OsString::from("/bin/ps")
    } else {
        system::ktory(OsStr::new("ps"), None).unwrap_or(OsString::from("ps"))
    };
    let argv = vec![
        ps,
        OsString::from("-axww"),
        OsString::from("-o"),
        OsString::from("pid=,ppid=,uid=,command="),
    ];
    let mut cmd = zbuduj_polecenie(&argv, None, None, &[("LC_ALL", "C")])?;
    let mut przerwanie_b = || sprawdz_przerwanie(przerwanie);
    let wynik = match proces::wynik::<BladOd>(
        &mut cmd,
        Duration::from_secs(60),
        false,
        None,
        &mut przerwanie_b,
        &mut proces::spij,
    ) {
        Ok(Ok(Some(w))) => w,
        Ok(Ok(None)) => return Ok(Vec::new()),
        Ok(Err(_)) => return Ok(Vec::new()),
        Err(BladOd::Przerwanie) => return Err(BladOd::Przerwanie),
        Err(e) => return Err(e),
    };
    let uid = {
        #[cfg(unix)]
        {
            // SAFETY: getuid nie przyjmuje argumentów.
            Some(unsafe { libc::getuid() })
        }
        #[cfg(not(unix))]
        {
            None
        }
    };
    let tekst = String::from_utf8_lossy(&wynik.stdout);
    let mut wynik = Vec::new();
    for linia in tekst.lines() {
        let czesci = podziel_na_czesci(linia, 4);
        if czesci.len() < 4 {
            continue;
        }
        if !czesci[0].chars().all(|z| z.is_ascii_digit())
            || !czesci[1].chars().all(|z| z.is_ascii_digit())
            || !czesci[2].chars().all(|z| z.is_ascii_digit())
        {
            continue;
        }
        let Ok(pid) = czesci[0].parse::<i32>() else {
            continue;
        };
        let Ok(rodzic) = czesci[1].parse::<i32>() else {
            continue;
        };
        let Ok(uzytkownik) = czesci[2].parse::<u32>() else {
            continue;
        };
        if uid.is_some_and(|u| uzytkownik != u) {
            continue;
        }
        let polecenie = czesci[3].clone();
        let program = polecenie.split(' ').next().unwrap_or("").to_owned();
        wynik.push(Proces {
            pid,
            rodzic,
            program,
            polecenie,
            start: None,
        });
    }
    Ok(wynik)
}

/// Procesy użytkownika z pełną ścieżką programu i wierszem polecenia (tylko odczyt).
pub fn procesy_z(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Vec<Proces>, BladOd> {
    if WINDOWS {
        return Ok(procesy_windows());
    }
    if LINUX && Path::new("/proc").is_dir() {
        return Ok(procesy_linux());
    }
    procesy_ps(przerwanie)
}

#[cfg(windows)]
fn zyje_windows(pid: i32) -> bool {
    // SAFETY: wywołanie Win32 z poprawnymi parametrami.
    let uchwyt = unsafe { win::OpenProcess(win::PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32) };
    if uchwyt.is_null() {
        return false;
    }
    let mut kod: u32 = 0;
    // SAFETY: wskaźnik na lokalną zmienną.
    let ok = unsafe { win::GetExitCodeProcess(uchwyt, &mut kod) };
    win::zamknij(uchwyt);
    ok != 0 && kod == win::STILL_ACTIVE
}

#[cfg(not(windows))]
fn zyje_windows(_pid: i32) -> bool {
    false
}

/// Czy proces działa. POSIX: zakończone dziecko tego procesu zbieramy (inaczej wisi jako zombie, a kill(pid, 0)
/// dalej się udaje), a na Linuksie zombie cudzego rodzica (stan Z w /proc) też liczy się jako zakończony.
pub fn zyje_z(pid: i32, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<bool, BladOd> {
    if WINDOWS {
        return Ok(zyje_windows(pid));
    }
    #[cfg(unix)]
    {
        let mut status: libc::c_int = 0;
        // SAFETY: waitpid z WNOHANG nie blokuje.
        let wynik = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if wynik == pid {
            return Ok(false);
        }
        // SAFETY: kill z sygnałem 0 tylko sprawdza istnienie procesu.
        let wynik = unsafe { libc::kill(pid, 0) };
        if wynik != 0 {
            let blad = io::Error::last_os_error();
            return match blad.raw_os_error() {
                Some(libc::ESRCH) => Ok(false),
                Some(libc::EPERM) => Ok(true),
                _ => Err(BladOd::Blad(Blad::bez_sciezki(blad))),
            };
        }
        if LINUX {
            let p = Path::new("/proc").join(pid.to_string()).join("stat");
            let Ok(dane) = fs::read(&p) else {
                return Ok(true);
            };
            let tekst = String::from_utf8_lossy(&dane);
            let reszta = tekst.rsplit_once(')').map(|(_, r)| r).unwrap_or(tekst.as_ref());
            let Some(stan) = reszta.split_whitespace().next() else {
                return Ok(true);
            };
            return Ok(stan != "Z" && stan != "X");
        }
        if MACOS {
            let argv = vec![
                OsString::from("/bin/ps"),
                OsString::from("-o"),
                OsString::from("stat="),
                OsString::from("-p"),
                OsString::from(pid.to_string()),
            ];
            let mut cmd = zbuduj_polecenie(&argv, None, None, &[("LC_ALL", "C")])?;
            let mut przerwanie_b = || sprawdz_przerwanie(przerwanie);
            return match proces::wynik::<BladOd>(
                &mut cmd,
                Duration::from_secs(10),
                false,
                None,
                &mut przerwanie_b,
                &mut proces::spij,
            ) {
                Ok(Ok(Some(w))) => {
                    let stan = system::py_strip(&String::from_utf8_lossy(&w.stdout)).to_owned();
                    Ok(!stan.is_empty() && !stan.starts_with('Z'))
                }
                Ok(Ok(None)) => Ok(true),
                Ok(Err(_)) => Ok(true),
                Err(BladOd::Przerwanie) => Err(BladOd::Przerwanie),
                Err(e) => Err(e),
            };
        }
        let _ = przerwanie;
        Ok(true)
    }
    #[cfg(not(unix))]
    {
        let _ = przerwanie;
        Ok(true)
    }
}

#[cfg(windows)]
fn zakoncz_windows(pid: i32, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<bool, BladOd> {
    // SAFETY: wywołanie Win32 z poprawnymi parametrami.
    let uchwyt = unsafe { win::OpenProcess(win::PROCESS_TERMINATE | win::SYNCHRONIZE, 0, pid as u32) };
    if uchwyt.is_null() {
        return Ok(false);
    }
    // SAFETY: uchwyt z prawem PROCESS_TERMINATE.
    if unsafe { win::TerminateProcess(uchwyt, 1) } == 0 {
        win::zamknij(uchwyt);
        return Ok(false);
    }
    let koniec = Instant::now() + Duration::from_secs(5);
    while Instant::now() < koniec {
        // SAFETY: uchwyt z prawem SYNCHRONIZE.
        let wynik = unsafe { win::WaitForSingleObject(uchwyt, 50) };
        if wynik == 0 {
            break;
        }
        if sprawdz_przerwanie(przerwanie).is_err() {
            win::zamknij(uchwyt);
            return Err(BladOd::Przerwanie);
        }
    }
    win::zamknij(uchwyt);
    Ok(true)
}

#[cfg(not(windows))]
fn zakoncz_windows(_pid: i32, _przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<bool, BladOd> {
    Ok(false)
}

/// Kończy procesy. Windows: TerminateProcess (bez drzewa, potomków dostajemy na liście osobno). POSIX: SIGTERM,
/// po `czas` sekundach SIGKILL. Zwraca te, które dalej żyją.
pub fn zakoncz_z(
    lista: &[Proces],
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Proces>, BladOd> {
    if WINDOWS {
        for p in lista {
            zakoncz_windows(p.pid, przerwanie)?;
        }
        return Ok(lista.iter().filter(|p| zyje_windows(p.pid)).cloned().collect());
    }
    #[cfg(unix)]
    {
        for p in lista {
            // SAFETY: kill wysyła SIGTERM do procesu o podanym PID.
            unsafe {
                libc::kill(p.pid, libc::SIGTERM);
            }
        }
        let koniec = Instant::now() + Duration::from_secs_f64(czas.max(0.0));
        let mut zostale = Vec::new();
        for p in lista {
            if zyje_z(p.pid, przerwanie)? {
                zostale.push(p.clone());
            }
        }
        while !zostale.is_empty() && Instant::now() < koniec {
            sleep_przerwanie(0.2, przerwanie)?;
            let mut nowe = Vec::new();
            for p in &zostale {
                if zyje_z(p.pid, przerwanie)? {
                    nowe.push(p.clone());
                }
            }
            zostale = nowe;
        }
        for p in &zostale {
            // SAFETY: kill wysyła SIGKILL do procesu o podanym PID.
            unsafe {
                libc::kill(p.pid, libc::SIGKILL);
            }
        }
        if !zostale.is_empty() {
            sleep_przerwanie(0.2, przerwanie)?;
        }
        let mut wynik = Vec::new();
        for p in &zostale {
            if zyje_z(p.pid, przerwanie)? {
                wynik.push(p.clone());
            }
        }
        Ok(wynik)
    }
    #[cfg(not(unix))]
    {
        let _ = (lista, czas, przerwanie);
        Ok(Vec::new())
    }
}

/// PID-y przodków procesu (rodzic, dziadek…) z jednej migawki; pętla PID-ów użytych ponownie się kończy.
pub fn przodkowie(pid: i32, lista: &[Proces]) -> HashSet<i32> {
    let rodzice: HashMap<i32, i32> = lista.iter().map(|p| (p.pid, p.rodzic)).collect();
    let mut wynik = HashSet::new();
    let mut biezacy = rodzice.get(&pid).copied();
    while let Some(rodzic) = biezacy {
        if rodzic == 0 || wynik.contains(&rodzic) || rodzic == pid {
            break;
        }
        wynik.insert(rodzic);
        biezacy = rodzice.get(&rodzic).copied();
    }
    wynik
}

// ---------------------------------------------------------------- dopasowanie ścieżek

pub fn postaci(p: &Path) -> Vec<String> {
    let mut wynik: HashSet<String> = HashSet::new();
    let abspath = system::abspath(p.as_os_str())
        .map(|x| tekst_sciezki(&x))
        .unwrap_or_else(|_| tekst_sciezki(p));
    let realpath = system::realpath(p.as_os_str())
        .map(|x| tekst_sciezki(&x))
        .unwrap_or_else(|_| tekst_sciezki(p));
    let mut kandydaci = vec![abspath.clone(), realpath];
    if WINDOWS && let Some(krotka) = sciezki::krotka_sciezka(&sciezka_z_tekstu(&abspath)) {
        kandydaci.push(tekst_sciezki(&krotka));
    }
    for mut x in kandydaci {
        if WINDOWS && let Some(bez) = x.strip_prefix("\\\\?\\") {
            x = bez.to_owned();
        }
        let bez = x.trim_end_matches(['\\', '/']);
        if !bez.is_empty() {
            x = bez.to_owned();
        }
        if WINDOWS || MACOS {
            x = casefold(&x);
        }
        wynik.insert(x.clone());
        if WINDOWS {
            wynik.insert(x.replace('\\', "/"));
        }
    }
    let mut lista: Vec<String> = wynik.into_iter().collect();
    lista.sort_by_key(|s| std::cmp::Reverse(s.len()));
    lista
}

/// Czy w tekście (program albo wiersz polecenia) jest ścieżka `katalog` albo coś w nim: za nazwą katalogu musi
/// być separator, cudzysłów, spacja albo koniec (`D:\Jarvo` to nie `D:\JarvoTest`).
pub fn zawiera_sciezke(tekst: &str, katalog: &Path) -> bool {
    if tekst.is_empty() {
        return false;
    }
    let t = if WINDOWS || MACOS {
        casefold(tekst)
    } else {
        tekst.to_owned()
    };
    for k in postaci(katalog) {
        let mut start = 0usize;
        while let Some(rel) = t[start..].find(&k) {
            let i = start + rel;
            let j = i + k.len();
            if j == t.len() {
                return true;
            }
            if let Some(z) = t[j..].chars().next()
                && matches!(z, '\\' | '/' | '"' | '\'' | ' ' | '\t')
            {
                return true;
            }
            let nastepny = t[i..].chars().next().map_or(1, char::len_utf8);
            start = i + nastepny;
        }
    }
    false
}

fn czy_bezwzgledna(s: &str) -> bool {
    if WINDOWS {
        let bajty = s.as_bytes();
        if bajty.len() >= 3
            && bajty[0].is_ascii_alphabetic()
            && bajty[1] == b':'
            && (bajty[2] == b'\\' || bajty[2] == b'/')
        {
            return true;
        }
        if s.starts_with("\\\\") || s.starts_with("//") {
            return true;
        }
        s.starts_with('\\') || s.starts_with('/')
    } else {
        s.starts_with('/')
    }
}

/// Czy plik `sciezka` (np. program procesu) leży w `katalog` (także po rozwinięciu krótkiej nazwy 8.3
/// i dowiązań).
pub fn w_katalogu(sciezka: &str, katalog: &Path) -> bool {
    if sciezka.is_empty() {
        return false;
    }
    let s0 = if WINDOWS {
        sciezka.strip_prefix("\\\\?\\").unwrap_or(sciezka)
    } else {
        sciezka
    };
    let mut kandydaci: HashSet<String> = HashSet::new();
    kandydaci.insert(s0.to_owned());
    if czy_bezwzgledna(s0) {
        let os = os_z_tekstu(s0);
        if let Ok(real) = system::realpath(&os) {
            kandydaci.insert(tekst_sciezki(&real));
        }
    }
    let postacie: Vec<String> = postaci(katalog)
        .into_iter()
        .map(|k| if WINDOWS { k.replace('/', "\\") } else { k })
        .collect();
    for mut s in kandydaci {
        if WINDOWS || MACOS {
            s = casefold(&s);
        }
        if WINDOWS {
            s = s.replace('/', "\\");
        }
        for k in &postacie {
            let separator = if WINDOWS { "\\" } else { "/" };
            if s == k.as_str() || s.starts_with(&format!("{k}{separator}")) {
                return true;
            }
        }
    }
    false
}

/// Procesy, które mają w katalogu program albo podają go w wierszu polecenia (python <app>/jarvo/start.py).
pub fn uzywaja(katalog: &Path, lista: &[Proces], pomin: &HashSet<i32>) -> Vec<Proces> {
    lista
        .iter()
        .filter(|p| {
            !pomin.contains(&p.pid) && (w_katalogu(&p.program, katalog) || zawiera_sciezke(&p.polecenie, katalog))
        })
        .cloned()
        .collect()
}

/// (do zamknięcia, tylko wspominające): procesy z programem w korzeniu i ich potomkowie (rodzic starszy od
/// dziecka, gdy oba czasy startu znamy) / procesy, które mają korzeń tylko w wierszu polecenia.
pub fn procesy_jarva(korzen: &Path, lista: &[Proces], pomin: &HashSet<i32>) -> (Vec<Proces>, Vec<Proces>) {
    let po_pid: HashMap<i32, &Proces> = lista.iter().map(|p| (p.pid, p)).collect();
    let mut jarva: HashSet<i32> = lista
        .iter()
        .filter(|p| !pomin.contains(&p.pid) && w_katalogu(&p.program, korzen))
        .map(|p| p.pid)
        .collect();
    let mut zmiana = true;
    while zmiana {
        zmiana = false;
        for p in lista {
            if jarva.contains(&p.pid) || pomin.contains(&p.pid) || !jarva.contains(&p.rodzic) {
                continue;
            }
            if let Some(r) = po_pid.get(&p.rodzic)
                && let (Some(start_r), Some(start_p)) = (r.start, p.start)
                && start_p < start_r
            {
                continue;
            }
            jarva.insert(p.pid);
            zmiana = true;
        }
    }
    let do_zamkniecia = lista.iter().filter(|p| jarva.contains(&p.pid)).cloned().collect();
    let wspominajace = lista
        .iter()
        .filter(|p| !jarva.contains(&p.pid) && !pomin.contains(&p.pid) && zawiera_sciezke(&p.polecenie, korzen))
        .cloned()
        .collect();
    (do_zamkniecia, wspominajace)
}

// ---------------------------------------------------------------- usuwanie plików

/// Windows: ścieżka z przedrostkiem `\\?\` (bez limitu MAX_PATH, np. node_modules w checkoucie Hermesa).
pub fn dluga(p: &Path) -> String {
    let s = system::abspath(p.as_os_str())
        .map(|x| tekst_sciezki(&x))
        .unwrap_or_else(|_| tekst_sciezki(p));
    if !WINDOWS || s.starts_with("\\\\?\\") {
        return s;
    }
    if let Some(bez) = s.strip_prefix("\\\\") {
        format!("\\\\?\\UNC\\{bez}")
    } else {
        format!("\\\\?\\{s}")
    }
}

pub fn krotka(s: &str) -> String {
    if let Some(bez) = s.strip_prefix("\\\\?\\UNC\\") {
        return format!("\\\\{bez}");
    }
    if let Some(bez) = s.strip_prefix("\\\\?\\") {
        return bez.to_owned();
    }
    s.to_owned()
}

pub fn klucz(p: &Path) -> String {
    let dluga_sciezka = dluga(p);
    let skrocona = krotka(&dluga_sciezka);
    let os = os_z_tekstu(&skrocona);
    tekst_z_os(&system::normcase(&os))
}

fn opis_oserror(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(kod) => system::opis_bledu(kod),
        None => "OSError".to_owned(),
    }
}

#[cfg(windows)]
fn meta_jest_linkiem(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_type().is_symlink() || (meta.file_attributes() & FLAGA_LINKU) != 0
}

#[cfg(not(windows))]
fn meta_jest_linkiem(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

#[derive(Clone, Copy)]
enum OperacjaUsun {
    Unlink,
    Rmdir,
    ChmodKatalog,
}

fn chmod_do_usuniecia(sciezka: &Path, katalog: bool) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tryb = if katalog { 0o700 } else { 0o600 };
        fs::set_permissions(sciezka, fs::Permissions::from_mode(tryb))
    }
    #[cfg(windows)]
    {
        let _ = katalog;
        let meta = fs::metadata(sciezka)?;
        let mut prawa = meta.permissions();
        prawa.set_readonly(false);
        fs::set_permissions(sciezka, prawa)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (sciezka, katalog);
        Ok(())
    }
}

fn usun_wpis(
    operacja: OperacjaUsun,
    sciezka: &Path,
    bledy: &mut Vec<String>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, BladOd> {
    for proba in 0..3 {
        let wynik = match operacja {
            OperacjaUsun::Unlink => fs::remove_file(sciezka),
            OperacjaUsun::Rmdir => fs::remove_dir(sciezka),
            OperacjaUsun::ChmodKatalog => chmod_do_usuniecia(sciezka, true),
        };
        match wynik {
            Ok(()) => return Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
            Err(e) => {
                if proba == 0 {
                    let _ = chmod_do_usuniecia(sciezka, sciezka.is_dir());
                    continue;
                }
                if proba == 2 || !WINDOWS {
                    let opis = opis_oserror(&e);
                    bledy.push(format!("{}: {opis}", krotka(&tekst_sciezki(sciezka))));
                    return Ok(false);
                }
                sleep_przerwanie(0.2, przerwanie)?;
            }
        }
    }
    Ok(false)
}

fn czytaj_katalog(sciezka: &Path) -> io::Result<Vec<PathBuf>> {
    let mut wynik = Vec::new();
    for wpis in fs::read_dir(sciezka)? {
        wynik.push(wpis?.path());
    }
    Ok(wynik)
}

fn usun_drzewo_wew(
    sciezka: &Path,
    bledy: &mut Vec<String>,
    zostaw: &HashSet<String>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, BladOd> {
    if zostaw.contains(&klucz(sciezka)) {
        return Ok(false);
    }
    let meta = match fs::symlink_metadata(sciezka) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(e) => {
            let opis = opis_oserror(&e);
            bledy.push(format!("{}: {opis}", krotka(&tekst_sciezki(sciezka))));
            return Ok(false);
        }
    };
    let link = meta_jest_linkiem(&meta);
    if link {
        let operacja = if WINDOWS && sciezka.is_dir() {
            OperacjaUsun::Rmdir
        } else {
            OperacjaUsun::Unlink
        };
        return usun_wpis(operacja, sciezka, bledy, przerwanie);
    }
    if !meta.is_dir() {
        return usun_wpis(OperacjaUsun::Unlink, sciezka, bledy, przerwanie);
    }
    let wpisy = match czytaj_katalog(sciezka) {
        Ok(w) => w,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(e) => {
            if !usun_wpis(OperacjaUsun::ChmodKatalog, sciezka, bledy, przerwanie)? {
                let opis = opis_oserror(&e);
                bledy.push(format!("{}: {opis}", krotka(&tekst_sciezki(sciezka))));
                return Ok(false);
            }
            match czytaj_katalog(sciezka) {
                Ok(w) => w,
                Err(e2) => {
                    let opis = opis_oserror(&e2);
                    bledy.push(format!("{}: {opis}", krotka(&tekst_sciezki(sciezka))));
                    return Ok(false);
                }
            }
        }
    };
    let mut wszystko = true;
    for wpis in wpisy {
        wszystko = usun_drzewo_wew(&wpis, bledy, zostaw, przerwanie)? && wszystko;
    }
    if wszystko {
        usun_wpis(OperacjaUsun::Rmdir, sciezka, bledy, przerwanie)
    } else {
        Ok(false)
    }
}

/// Usuwa plik albo drzewo katalogów bez wchodzenia w dowiązania i junction (usuwa sam wpis). Pliki tylko do
/// odczytu odblokowuje (paczki gita, archiwa tar na Windows). Ścieżki z `pomin` (z całą zawartością) zostają,
/// a ich katalogi nadrzędne też. Czego nie da się usunąć (np. .exe działającego programu na Windows), dopisuje
/// do `bledy` i idzie dalej. True, gdy nic nie zostało (poza `pomin`).
pub fn usun_drzewo_z(
    p: &Path,
    bledy: &mut Vec<String>,
    pomin: &[PathBuf],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, BladOd> {
    let zostaw: HashSet<String> = pomin.iter().map(|x| klucz(x)).collect();
    let dluga_sciezka = sciezka_z_tekstu(&dluga(p));
    usun_drzewo_wew(&dluga_sciezka, bledy, &zostaw, przerwanie)
}

/// Bajty plików w drzewie (bez wchodzenia w dowiązania), do `limit` wpisów: do raportu „zwolnione miejsce”.
pub fn rozmiar_z(p: &Path, limit: i64) -> i64 {
    let mut suma: i64 = 0;
    let mut n: i64 = 0;
    let mut stos: Vec<PathBuf> = vec![PathBuf::from(dluga(p))];
    while !stos.is_empty() && n < limit {
        let Some(katalog) = stos.pop() else {
            break;
        };
        let Ok(wpisy) = fs::read_dir(&katalog) else {
            continue;
        };
        for wpis in wpisy {
            n += 1;
            let Ok(wpis) = wpis else {
                continue;
            };
            let sciezka = wpis.path();
            let Ok(meta) = fs::symlink_metadata(&sciezka) else {
                continue;
            };
            if meta_jest_linkiem(&meta) {
                continue;
            }
            if meta.is_dir() {
                stos.push(sciezka);
            } else {
                suma += meta.len() as i64;
            }
        }
    }
    suma
}

// ---------------------------------------------------------------- zaplecze systemowe

/// Pytanie do właściciela: wiązanie podaje strumienie Pythona (stderr i stdin).
pub trait Pytanie {
    fn wypisz(&mut self, tekst: &str) -> Result<(), BladOd>;
    fn czytaj(&mut self) -> Result<String, BladOd>;
}

/// Pytanie i odpowiedź bez końca wiersza (`linia.rstrip("\r\n")`).
pub fn pytaj_z<P: Pytanie>(tekst: &str, p: &mut P) -> Result<String, BladOd> {
    p.wypisz(tekst)?;
    let linia = p.czytaj()?;
    Ok(linia.trim_end_matches(['\r', '\n']).to_owned())
}

/// `str(odp or "").strip().casefold() in TAK`.
pub fn czy_tak(odp: Option<&str>) -> bool {
    let tekst = odp.unwrap_or("");
    let skrot = casefold(system::py_strip(tekst));
    TAK.contains(&skrot.as_str())
}

#[cfg(windows)]
pub fn cred_windows(usun: bool) -> bool {
    let cel = win::szeroki(MAGAZYN_KLUCZA);
    if usun {
        // SAFETY: napis zakończony zerem.
        return unsafe { win::CredDeleteW(cel.as_ptr(), 1, 0) } != 0;
    }
    let mut wsk: *mut std::ffi::c_void = std::ptr::null_mut();
    // SAFETY: napis zakończony zerem, wskaźnik na lokalną zmienną.
    let ok = unsafe { win::CredReadW(cel.as_ptr(), 1, 0, &mut wsk) };
    if ok == 0 {
        return false;
    }
    // SAFETY: wskaźnik zwrócony przez CredReadW zwalniamy raz.
    unsafe {
        win::CredFree(wsk);
    }
    true
}

#[cfg(not(windows))]
pub fn cred_windows(_usun: bool) -> bool {
    false
}

pub fn magazyn_posix(usun: bool, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<bool, BladOd> {
    let argv: Vec<OsString> = if MACOS {
        vec![
            OsString::from("/usr/bin/security"),
            OsString::from(if usun {
                "delete-generic-password"
            } else {
                "find-generic-password"
            }),
            OsString::from("-s"),
            OsString::from(MAGAZYN_KLUCZA),
        ]
    } else {
        let Some(narzedzie) = system::ktory(
            OsStr::new("secret-tool"),
            Some(OsStr::new("/usr/bin:/bin:/usr/local/bin")),
        ) else {
            return Ok(false);
        };
        vec![
            narzedzie,
            OsString::from(if usun { "clear" } else { "lookup" }),
            OsString::from("service"),
            OsString::from(MAGAZYN_KLUCZA),
        ]
    };
    if !Path::new(&argv[0]).is_file() {
        return Ok(false);
    }
    let mut cmd = zbuduj_polecenie(&argv, None, None, &[])?;
    cmd.stdin(Stdio::null());
    let mut przerwanie_b = || sprawdz_przerwanie(przerwanie);
    match proces::wynik::<BladOd>(
        &mut cmd,
        Duration::from_secs(20),
        false,
        None,
        &mut przerwanie_b,
        &mut proces::spij,
    ) {
        Ok(Ok(Some(w))) => {
            Ok(proces::kod(w.status) == 0 && (usun || MACOS || w.stdout.iter().any(|b| !b.is_ascii_whitespace())))
        }
        Ok(Ok(None)) => Ok(false),
        Ok(Err(_)) => Ok(false),
        Err(BladOd::Przerwanie) => Err(BladOd::Przerwanie),
        Err(e) => Err(e),
    }
}

/// Czy w magazynie systemu jest klucz `jarvo-github` (tylko odczyt; plik zapasowy `<dane>/jarvo/konfig/github-token`
/// znika razem z danymi).
pub fn klucz_github_jest_z(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<bool, BladOd> {
    if WINDOWS {
        return Ok(cred_windows(false));
    }
    magazyn_posix(false, przerwanie)
}

/// Usuwa klucz `jarvo-github` z magazynu systemu; True, gdy po tym go tam nie ma.
pub fn usun_klucz_github_z(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<bool, BladOd> {
    if WINDOWS {
        let _ = cred_windows(true);
    } else {
        match magazyn_posix(true, przerwanie) {
            Ok(_) => {}
            Err(BladOd::Przerwanie) => return Err(BladOd::Przerwanie),
            Err(_) => {}
        }
    }
    Ok(!klucz_github_jest_z(przerwanie)?)
}

/// Jak usunąć klucz ręcznie (bez wartości klucza).
pub fn rada_klucza() -> String {
    if WINDOWS {
        format!("cmdkey /delete:{MAGAZYN_KLUCZA} (albo Menedżer poświadczeń > Poświadczenia systemu Windows)")
    } else if MACOS {
        format!("security delete-generic-password -s {MAGAZYN_KLUCZA}")
    } else {
        format!("secret-tool clear service {MAGAZYN_KLUCZA}")
    }
}

fn limit_z(czas: Option<f64>) -> Duration {
    match czas {
        None => Duration::MAX,
        Some(s) if s.is_nan() || s <= 0.0 => Duration::ZERO,
        Some(s) if s.is_infinite() => Duration::MAX,
        Some(s) => Duration::try_from_secs_f64(s).unwrap_or(Duration::MAX),
    }
}

fn zbuduj_polecenie(
    argv: &[OsString],
    env: Option<&Map<String, Value>>,
    cwd: Option<&Path>,
    dodatkowe_env: &[(&str, &str)],
) -> Result<Command, BladOd> {
    let Some(pierwszy) = argv.first() else {
        return Err(BladOd::Blad(Blad::komunikat(Rodzaj::ZlaWartosc, "argv: pusta lista")));
    };
    let mut cmd = Command::new(pierwszy);
    cmd.args(&argv[1..]);
    if let Some(mapa) = env {
        cmd.env_clear();
        for (k, v) in mapa {
            match v {
                Value::Null => {}
                Value::String(s) => {
                    cmd.env(os_z_tekstu(k), os_z_tekstu(s));
                }
                _ => {
                    return Err(BladOd::Blad(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        "environment can only contain strings",
                    )));
                }
            }
        }
    }
    for (k, v) in dodatkowe_env {
        cmd.env(k, v);
    }
    if let Some(katalog) = cwd
        && !katalog.as_os_str().is_empty()
    {
        cmd.current_dir(katalog);
    }
    Ok(cmd)
}
/// Proces niezależny od tego (zamknięcie okna i koniec tego procesu go nie kończą), bez okna i bez wyjścia.
pub fn uruchom_odlaczony_z(argv: &[OsString], cwd: Option<&Path>) -> Result<i32, BladOd> {
    let Some(pierwszy) = argv.first() else {
        return Err(BladOd::Blad(Blad::komunikat(Rodzaj::ZlaWartosc, "argv: pusta lista")));
    };
    let mut cmd = Command::new(pierwszy);
    cmd.args(&argv[1..]);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(katalog) = cwd {
        cmd.current_dir(katalog);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid w pre_exec wywołuje tylko async-signal-safe funkcję po fork przed exec.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
        let dziecko = cmd
            .spawn()
            .map_err(|e| BladOd::Blad(Blad::systemu(e, Path::new(&argv[0]))))?;
        Ok(dziecko.id() as i32)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB);
        let pierwszy = match cmd.spawn() {
            Ok(d) => Ok(d),
            Err(_) => {
                cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
                cmd.spawn()
            }
        };
        let dziecko = pierwszy.map_err(|e| BladOd::Blad(Blad::systemu(e, Path::new(&argv[0]))))?;
        Ok(dziecko.id() as i32)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = cmd;
        Err(BladOd::Blad(Blad::komunikat(Rodzaj::System, "brak obsługi procesów")))
    }
}

fn kazda_linia(dane: &[u8], f: &mut dyn FnMut(&str) -> Result<(), BladOd>) -> Result<(), BladOd> {
    if dane.is_empty() {
        return Ok(());
    }
    let mut start = 0usize;
    while let Some(pos) = dane[start..].iter().position(|&b| b == b'\n') {
        let koniec = start + pos;
        let tekst = String::from_utf8_lossy(&dane[start..koniec]);
        f(tekst_trim(&tekst))?;
        start = koniec + 1;
    }
    if start < dane.len() {
        let tekst = String::from_utf8_lossy(&dane[start..]);
        f(tekst_trim(&tekst))?;
    }
    Ok(())
}

fn tekst_trim(tekst: &str) -> &str {
    tekst.trim_end_matches(['\r', '\n'])
}

/// Program z wyjściem przekazywanym wiersz po wierszu do `log` (UTF-8); kod wyjścia, 124 po `czas` sekundach
/// (proces zabity). Bez okna konsoli na Windows.
pub fn strumien_z(
    argv: &[OsString],
    env: &Map<String, Value>,
    cwd: Option<&Path>,
    log: &mut dyn FnMut(&str) -> Result<(), BladOd>,
    czas: Option<f64>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, BladOd> {
    let mut cmd = zbuduj_polecenie(argv, Some(env), cwd, &[])?;
    cmd.stdin(Stdio::null());
    let mut przerwanie_b = || sprawdz_przerwanie(przerwanie);
    let wynik = proces::wynik_razem::<BladOd>(&mut cmd, limit_z(czas), false, &mut przerwanie_b)?;
    match wynik {
        Ok(Some(w)) => {
            kazda_linia(&w.stdout, &mut *log)?;
            Ok(proces::kod(w.status))
        }
        Ok(None) => Ok(124),
        Err(e) => Err(BladOd::Blad(Blad::systemu(e, Path::new(&argv[0])))),
    }
}

/// Program z przechwyconym wyjściem (stdout; stderr osobno, pomijany): (kod, tekst); 124 po limicie czasu.
pub fn przechwyc_z(
    argv: &[OsString],
    env: &Map<String, Value>,
    cwd: Option<&Path>,
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(i32, String), BladOd> {
    let mut cmd = zbuduj_polecenie(argv, Some(env), cwd, &[])?;
    cmd.stdin(Stdio::null());
    let mut przerwanie_b = || sprawdz_przerwanie(przerwanie);
    let wynik = proces::wynik::<BladOd>(
        &mut cmd,
        limit_z(Some(czas)),
        false,
        None,
        &mut przerwanie_b,
        &mut proces::spij,
    )?;
    match wynik {
        Ok(Some(w)) => Ok((proces::kod(w.status), String::from_utf8_lossy(&w.stdout).into_owned())),
        Ok(None) => Ok((124, String::new())),
        Err(e) => {
            let blad = Blad::systemu(e, Path::new(&argv[0]));
            Ok((126, blad.to_string()))
        }
    }
}

#[cfg(windows)]
fn python_bytes_repr(dane: &[u8]) -> String {
    let cudzyslow = if dane.contains(&b'\'') && !dane.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut wynik = String::from("b");
    wynik.push(cudzyslow);
    for &b in dane {
        match b {
            b'\\' => wynik.push_str("\\\\"),
            b'\t' => wynik.push_str("\\t"),
            b'\n' => wynik.push_str("\\n"),
            b'\r' => wynik.push_str("\\r"),
            b if b == cudzyslow as u8 => {
                wynik.push('\\');
                wynik.push(cudzyslow);
            }
            0x20..=0x7e => wynik.push(b as char),
            _ => wynik.push_str(&format!("\\x{b:02x}")),
        }
    }
    wynik.push(cudzyslow);
    wynik
}

#[cfg(windows)]
fn python_list_repr(lista: &[String]) -> String {
    let elementy: Vec<String> = lista.iter().map(|s| system::repr_napisu(s)).collect();
    format!("[{}]", elementy.join(", "))
}

#[cfg(windows)]
fn wpis_aplikacji_windows(nazwa: &str) -> Option<Map<String, Value>> {
    let podklucz = format!("{}\\{}", KLUCZ_APLIKACJI, nazwa);
    let podklucz_w = win::szeroki(&podklucz);
    let mut klucz: win::Handle = std::ptr::null_mut();
    // SAFETY: napis zakończony zerem, wskaźnik na lokalną zmienną.
    let kod = unsafe {
        win::RegOpenKeyExW(
            win::HKEY_CURRENT_USER,
            podklucz_w.as_ptr(),
            0,
            win::KEY_READ,
            &mut klucz,
        )
    };
    if kod != win::ERROR_SUCCESS {
        return None;
    }
    let mut wynik = Map::new();
    let mut indeks: u32 = 0;
    loop {
        let mut nazwa_buf = vec![0u16; 16384];
        let mut dlugosc_nazwy: u32 = nazwa_buf.len() as u32;
        let mut dane_buf = vec![0u8; 65536];
        let mut dlugosc_danych: u32 = dane_buf.len() as u32;
        let mut typ: u32 = 0;
        // SAFETY: bufory mają podane długości.
        let kod = unsafe {
            win::RegEnumValueW(
                klucz,
                indeks,
                nazwa_buf.as_mut_ptr(),
                &mut dlugosc_nazwy,
                std::ptr::null_mut(),
                &mut typ,
                dane_buf.as_mut_ptr(),
                &mut dlugosc_danych,
            )
        };
        if kod != win::ERROR_SUCCESS {
            break;
        }
        let nazwa_w = napis_z_utf16(&nazwa_buf[..dlugosc_nazwy as usize]);
        let dane = &dane_buf[..dlugosc_danych as usize];
        let wartosc = match typ {
            1 | 2 => {
                let mut slowa: Vec<u16> = dane.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                if slowa.last() == Some(&0) {
                    slowa.pop();
                }
                napis_z_utf16(&slowa)
            }
            3 => python_bytes_repr(dane),
            4 if dane.len() >= 4 => u32::from_le_bytes([dane[0], dane[1], dane[2], dane[3]]).to_string(),
            5 if dane.len() >= 4 => u32::from_be_bytes([dane[0], dane[1], dane[2], dane[3]]).to_string(),
            7 => {
                let slowa: Vec<u16> = dane.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                let mut czesci: Vec<String> = Vec::new();
                let mut start = 0usize;
                for (i, &z) in slowa.iter().enumerate() {
                    if z == 0 {
                        if i > start {
                            czesci.push(napis_z_utf16(&slowa[start..i]));
                        }
                        start = i + 1;
                    }
                }
                if start < slowa.len() {
                    czesci.push(napis_z_utf16(&slowa[start..]));
                }
                python_list_repr(&czesci)
            }
            11 if dane.len() >= 8 => {
                u64::from_le_bytes([dane[0], dane[1], dane[2], dane[3], dane[4], dane[5], dane[6], dane[7]]).to_string()
            }
            _ => python_bytes_repr(dane),
        };
        wynik.insert(nazwa_w, Value::String(wartosc));
        indeks += 1;
    }
    // SAFETY: klucz otwarty przez RegOpenKeyExW zamykany raz.
    unsafe {
        win::RegCloseKey(klucz);
    }
    Some(wynik)
}

#[cfg(not(windows))]
fn wpis_aplikacji_windows(_nazwa: &str) -> Option<Map<String, Value>> {
    None
}

pub fn wpis_aplikacji(nazwa: &str) -> Option<Map<String, Value>> {
    if !WINDOWS {
        return None;
    }
    wpis_aplikacji_windows(nazwa)
}

pub fn usun_wpis_aplikacji(nazwa: &str) -> Result<(), BladOd> {
    if !WINDOWS {
        return Ok(());
    }
    #[cfg(windows)]
    {
        let podklucz = format!("{}\\{}", KLUCZ_APLIKACJI, nazwa);
        let podklucz_w = win::szeroki(&podklucz);
        // SAFETY: napis zakończony zerem.
        let kod = unsafe { win::RegDeleteKeyW(win::HKEY_CURRENT_USER, podklucz_w.as_ptr()) };
        if kod != win::ERROR_SUCCESS {
            return Err(BladOd::Blad(Blad::systemu(
                io::Error::from_raw_os_error(kod),
                Path::new(&podklucz),
            )));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = nazwa;
        Ok(())
    }
}

// ---------------------------------------------------------------- układ i korzeń

/// Układ, z którym działa instalacja. Procesy floty mają JARVO_ROOT w otoczeniu (jarvo/srodowisko.py), a na
/// Linuksie JARVO_ROOT przenosi logi i cache z katalogów XDG do korzenia (sciezki.uklad). Polecenie jarvo i autostart
/// podają korzeń tylko wtedy, gdy nie jest domyślny, więc dla domyślnego liczymy układ bez JARVO_ROOT, jak one.
pub fn uklad_instalacji_z(u: &Uklad, env: &Map<String, Value>, s: &dyn Sasiedzi) -> Result<Uklad, BladOd> {
    if env.get("JARVO_ROOT").is_some_and(prawda_value) && s.korzen_domyslny(u, env)? {
        let mut bez = env.clone();
        bez.remove("JARVO_ROOT");
        match sciezki::uklad(&EnvWartosci(&bez)) {
            Ok(u2) => return Ok(u2),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Uklad, ..
            }) => {}
            Err(e) => return Err(BladOd::Blad(e)),
        }
    }
    Ok(u.clone())
}

/// Otoczenie polecenia jarvo uruchamianego z tego procesu (instalator nowej wersji, doctor, pomocnik aktualizacji
/// pod nadzorcą i `jarvo update` z panelu): bez JARVO_TOKEN (klucz zostaje w tym procesie, jak w bootstrapie), bez
/// JARVO_REF (zmienna z okna, w którym instalowano, nie zmienia refu instalacji: ten jest w `.jarvo-ref` kodu i przy
/// `jarvo update --ref`) i bez JARVO_ROOT dla domyślnego korzenia (korzeń inny niż domyślny dostaje `--korzen` w argv).
pub fn env_podprocesu_z(u: &Uklad, env: &Map<String, Value>, s: &dyn Sasiedzi) -> Result<Map<String, Value>, BladOd> {
    let mut wynik = Map::new();
    for (k, v) in env {
        let gora = k.to_uppercase();
        if gora != "JARVO_TOKEN" && gora != "JARVO_REF" {
            wynik.insert(k.clone(), v.clone());
        }
    }
    if s.korzen_domyslny(u, env)? {
        wynik.remove("JARVO_ROOT");
    }
    Ok(wynik)
}

/// Opis wykrytej instalacji WSL lub Docker albo None.
fn stara_instalacja_z(
    u: &Uklad,
    env: Option<&Map<String, Value>>,
    dom: &Path,
    s: &dyn Sasiedzi,
) -> Result<Option<String>, BladOd> {
    if WINDOWS {
        let baza = match env {
            Some(m) => match m.get("LOCALAPPDATA").filter(|v| prawda_value(v)) {
                Some(v) => {
                    let p = sciezka_z_tekstu(&tekst_pythona(v));
                    system::pathlib(p.as_os_str())
                }
                None => dom.join("AppData").join("Local"),
            },
            None => match std::env::var_os("LOCALAPPDATA").filter(|w| !w.is_empty()) {
                Some(w) => system::pathlib(&w),
                None => dom.join("AppData").join("Local"),
            },
        };
        let wsl = baza.join("Jarvo").join("wsl");
        if wsl.is_dir() {
            return Ok(Some(format!("stara instalacja Jarvo z WSL ({})", tekst_sciezki(&wsl))));
        }
        let cmd = u.root.join("bin").join("jarvo.cmd");
        if cmd.is_file() {
            let dane = fs::read(&cmd).map_err(|e| BladOd::Blad(Blad::systemu(e, &cmd)))?;
            let tekst = String::from_utf8_lossy(&dane);
            let znacznik = s.znacznik()?;
            if !tekst.contains(znacznik.as_str()) {
                return Ok(Some(format!(
                    "polecenie starej instalacji Jarvo z WSL ({})",
                    tekst_sciezki(&cmd)
                )));
            }
        }
        return Ok(None);
    }
    let stara = dom.join("jarvo-local");
    Ok(stara
        .is_dir()
        .then(|| format!("stara instalacja Jarvo z Dockerem ({})", tekst_sciezki(&stara))))
}

/// Opis wykrytej instalacji WSL lub Docker albo None.
pub fn stara_instalacja(
    u: &Uklad,
    env: Option<&Map<String, Value>>,
    s: &dyn Sasiedzi,
) -> Result<Option<String>, BladOd> {
    let dom = s.dom()?;
    stara_instalacja_z(u, env, &dom, s)
}

/// Inna instalacja Jarva na tym koncie, która korzysta z tego samego magazynu kluczy: stara z WSL albo Dockerem
/// i instalacja w domyślnym korzeniu, gdy `u` nim nie jest. Opis albo None. Tylko odczyt.
pub fn inna_instalacja_z(u: &Uklad, env: &Map<String, Value>, s: &dyn Sasiedzi) -> Result<Option<String>, BladOd> {
    if let Some(stara) = stara_instalacja(u, Some(env), s)? {
        return Ok(Some(stara));
    }
    if !s.korzen_domyslny(u, env)? {
        let mut bez = env.clone();
        bez.remove("JARVO_ROOT");
        match sciezki::uklad(&EnvWartosci(&bez)) {
            Ok(domyslny) => {
                if zainstalowane(&domyslny) {
                    return Ok(Some(format!("instalacja Jarva w {}", tekst_sciezki(&domyslny.root))));
                }
            }
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Uklad, ..
            }) => {}
            Err(Blad::System { .. }) => {}
            Err(e) => return Err(BladOd::Blad(e)),
        }
    }
    Ok(None)
}

fn zly_korzen_z(u: &Uklad, dom: &Path) -> Result<Option<String>, BladOd> {
    let abspath = system::abspath(u.root.as_os_str()).map_err(|e| BladOd::Blad(Blad::bez_sciezki(e)))?;
    let root = system::pathlib(abspath.as_os_str());
    let rodzic = root.parent().map(Path::to_path_buf).unwrap_or_else(|| root.clone());
    if rodzic == root {
        return Ok(Some(format!("{} to katalog główny dysku", tekst_sciezki(&root))));
    }
    let dom_klucz = klucz(dom);
    let k = klucz(&root);
    let sep = if WINDOWS { "\\" } else { "/" };
    let bez = k.trim_end_matches(['\\', '/']);
    if k == dom_klucz || dom_klucz.starts_with(&format!("{bez}{sep}")) {
        return Ok(Some(format!(
            "{} to katalog domowy albo katalog nad nim",
            tekst_sciezki(&root)
        )));
    }
    Ok(None)
}

/// Powód odmowy usuwania: katalog główny dysku, katalog domowy albo katalog nad nim.
pub fn zly_korzen(u: &Uklad) -> Result<Option<String>, BladOd> {
    let dom = system::dom().map_err(BladOd::Blad)?;
    zly_korzen_z(u, &dom)
}

/// Czy w korzeniu jest instalacja Jarva (current.json albo pliki stanu instalatora i nadzorcy).
pub fn zainstalowane(u: &Uklad) -> bool {
    ZNACZNIKI_INSTALACJI.iter().any(|(czesc, plik)| {
        let katalog = match *czesc {
            "program" => &u.program,
            "stan" => &u.stan,
            _ => &u.root,
        };
        katalog.join(plik).is_file()
    })
}

// ---------------------------------------------------------------- skan śladów

/// ~/.local/bin/jarvo, jeśli to nasze polecenie dla TEGO korzenia.
fn plik_polecenia_posix_z(u: &Uklad, dom: &Path, s: &dyn Sasiedzi) -> Result<Option<PathBuf>, BladOd> {
    let cel = system::pathlib(dom.join(".local").join("bin").join("jarvo").as_os_str());
    let meta = match fs::symlink_metadata(&cel) {
        Ok(m) => m,
        Err(_) => return Ok(None),
    };
    if meta_jest_linkiem(&meta) || !cel.is_file() {
        return Ok(None);
    }
    let dane = match fs::read(&cel) {
        Ok(d) => d,
        Err(_) => return Ok(None),
    };
    let tekst = String::from_utf8_lossy(&dane);
    let znacznik = s.znacznik()?;
    if !tekst.contains(znacznik.as_str()) {
        return Ok(None);
    }
    let korzen = match s.korzen_polecenia(tekst.as_ref())? {
        Some(k) => k,
        None => {
            let bez = Bez {
                otoczenie: &OtoczenieProcesu,
                nazwa: "JARVO_ROOT",
            };
            match sciezki::uklad(&bez) {
                Ok(u2) => tekst_sciezki(&u2.root),
                Err(Blad::Komunikat {
                    rodzaj: Rodzaj::Uklad, ..
                }) => return Ok(None),
                Err(e) => return Err(BladOd::Blad(e)),
            }
        }
    };
    Ok((klucz(&sciezka_z_tekstu(&korzen)) == klucz(&u.root)).then_some(cel))
}

/// ~/.local/bin/jarvo, jeśli to nasze polecenie dla TEGO korzenia.
pub fn plik_polecenia_posix(u: &Uklad, s: &dyn Sasiedzi) -> Result<Option<PathBuf>, BladOd> {
    let dom = s.dom()?;
    plik_polecenia_posix_z(u, &dom, s)
}

fn slad(slady: &mut Vec<Value>, rodzaj: &str, opis: String, rada: &str) {
    let mut m = Map::new();
    m.insert("rodzaj".to_owned(), Value::String(rodzaj.to_owned()));
    m.insert("opis".to_owned(), Value::String(opis));
    m.insert("rada".to_owned(), Value::String(rada.to_owned()));
    slady.push(Value::Object(m));
}

fn zostaje(celowo: &mut Vec<Value>, rodzaj: &str, opis: String, powod: &str) {
    let mut m = Map::new();
    m.insert("rodzaj".to_owned(), Value::String(rodzaj.to_owned()));
    m.insert("opis".to_owned(), Value::String(opis));
    m.insert("powod".to_owned(), Value::String(powod.to_owned()));
    celowo.push(Value::Object(m));
}

/// autostart.stan(u) z poleceniami systemu z zaplecza (także gdy `<stan>` już nie ma: instalator.stan_autostartu
/// wtedy systemu nie pyta) albo {"sprawdzony": False, "powod"}.
pub fn stan_autostartu_z(
    u: &Uklad,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    s: &dyn Sasiedzi,
) -> Result<Map<String, Value>, BladOd> {
    match s.stan_autostartu(u, ot, z) {
        Ok(mapa) => Ok(mapa),
        Err(BladOd::Przerwanie) => Err(BladOd::Przerwanie),
        Err(e) => {
            let skrot = skroc_znaki(&e.tekst(), 120);
            let mut wynik = Map::new();
            wynik.insert("sprawdzony".to_owned(), Value::Bool(false));
            wynik.insert("powod".to_owned(), Value::String(format!("{}: {skrot}", e.typ())));
            Ok(wynik)
        }
    }
}

struct ParametrySkana<'a> {
    dane_zostaja: bool,
    na_pozniej: &'a [PathBuf],
    pliki_rc: &'a [String],
    bledy_dziennika: &'a [String],
    pomin: &'a HashSet<i32>,
    klucz_github: Option<bool>,
    klucz_zostaje: Option<String>,
}

fn skan_sladow_z(
    u: &Uklad,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    s: &dyn Sasiedzi,
    parametry: ParametrySkana<'_>,
) -> Result<Map<String, Value>, BladOd> {
    let mut slady: Vec<Value> = Vec::new();
    let mut celowo: Vec<Value> = Vec::new();
    let pozniej: HashSet<String> = parametry.na_pozniej.iter().map(|p| klucz(p)).collect();
    let sep = if WINDOWS { "\\" } else { "/" };
    let usun = format!(
        "Usuń ręcznie{} albo uruchom jarvo uninstall jeszcze raz po ponownej instalacji.",
        if WINDOWS {
            " (Eksplorator albo Remove-Item -Recurse)"
        } else {
            " (rm -rf)"
        }
    );
    let bin = u.root.join("bin");
    let katalogi = [
        ("program", &u.program),
        ("stan", &u.stan),
        ("polecenie", &bin),
        ("build", &u.build),
        ("logi", &u.logi),
        ("cache", &u.cache),
    ];
    for (nazwa, k) in katalogi {
        if fs::symlink_metadata(k).is_err() {
            continue;
        }
        let k_klucz = klucz(k);
        if pozniej.contains(&k_klucz)
            || parametry
                .na_pozniej
                .iter()
                .any(|p| klucz(p).starts_with(&format!("{k_klucz}{sep}")))
        {
            zostaje(
                &mut celowo,
                "katalog",
                tekst_sciezki(k),
                "usunie go proces sprzątający zaraz po zakończeniu tego polecenia (Python tego polecenia i jarvo.cmd są w użyciu do jego końca)",
            );
        } else {
            slad(&mut slady, "katalog", format!("{nazwa}: {}", tekst_sciezki(k)), &usun);
        }
    }
    if u.dane.exists() {
        if parametry.dane_zostaja {
            zostaje(
                &mut celowo,
                "dane",
                tekst_sciezki(&u.dane),
                "bez --all dane zostają (profile, rozmowy, skarbiec, klucze, modele); usunie je jarvo uninstall --all albo ręcznie",
            );
        } else {
            slad(
                &mut slady,
                "katalog",
                format!("dane: {}", tekst_sciezki(&u.dane)),
                &usun,
            );
        }
    }
    if u.root.is_dir() {
        let mut obce = Vec::new();
        if let Ok(wpisy) = fs::read_dir(&u.root) {
            for wpis in wpisy {
                match wpis {
                    Ok(w) => {
                        let nazwa = tekst_z_os(&w.file_name());
                        if !["program", "dane", "stan", "logi", "cache", "build", "bin"].contains(&nazwa.as_str()) {
                            obce.push(nazwa);
                        }
                    }
                    Err(_) => {
                        obce.clear();
                        break;
                    }
                }
            }
        }
        if !obce.is_empty() {
            obce.sort();
            let lista = obce.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
            zostaje(
                &mut celowo,
                "obce pliki",
                format!("w {}: {lista}", tekst_sciezki(&u.root)),
                "nie należą do Jarva, więc ich nie ruszam",
            );
        }
    }
    let dom = s.dom()?;
    if !WINDOWS {
        if let Some(cel) = plik_polecenia_posix_z(u, &dom, s)? {
            slad(
                &mut slady,
                "polecenie",
                tekst_sciezki(&cel),
                &format!("Usuń plik: rm {}", tekst_sciezki(&cel)),
            );
        }
        for p in parametry.pliki_rc {
            let dane = match fs::read(p) {
                Ok(d) => d,
                Err(_) => continue,
            };
            if String::from_utf8_lossy(&dane).contains("# >>> jarvo >>>") {
                slad(
                    &mut slady,
                    "blok-rc",
                    format!("blok jarvo w {p}"),
                    &format!("Usuń z {p} wiersze od „# >>> jarvo >>>” do „# <<< jarvo <<<”."),
                );
            }
        }
    } else {
        let wpis = tekst_sciezki(&u.root.join("bin"));
        let obecna = s.czytaj_path_uzytkownika(ot)?;
        let czesci: Vec<&str> = obecna.as_deref().unwrap_or("").split(';').collect();
        let mut znaleziono = false;
        for c in &czesci {
            if !system::py_strip(c).is_empty() && s.klucz_path(c)? == s.klucz_path(&wpis)? {
                znaleziono = true;
                break;
            }
        }
        if znaleziono {
            let env = ot.env()?;
            if stara_instalacja_z(u, Some(&env), &dom, s)?.is_some() {
                zostaje(
                    &mut celowo,
                    "PATH",
                    format!("PATH użytkownika: {wpis}"),
                    "tego samego wpisu używa stara instalacja z WSL",
                );
            } else {
                slad(
                    &mut slady,
                    "PATH",
                    format!("PATH użytkownika: {wpis}"),
                    "Usuń wpis: Ustawienia > System > Informacje > Zaawansowane ustawienia systemu > Zmienne środowiskowe > Path.",
                );
            }
        }
        if let Some(aplikacja) = z.aplikacje(NAZWA_APLIKACJI)? {
            let miejsce = aplikacja
                .get("InstallLocation")
                .filter(|v| prawda_value(v))
                .or_else(|| aplikacja.get("UninstallString").filter(|v| prawda_value(v)));
            let tekst = miejsce.map(tekst_pythona).unwrap_or_default();
            if zawiera_sciezke(&tekst, &u.root) {
                slad(
                    &mut slady,
                    "aplikacje",
                    format!("wpis „Aplikacje” HKCU\\{KLUCZ_APLIKACJI}\\{NAZWA_APLIKACJI}"),
                    "Usuń go w Ustawienia > Aplikacje albo regedit.",
                );
            } else {
                zostaje(
                    &mut celowo,
                    "aplikacje",
                    format!("wpis „Aplikacje” {NAZWA_APLIKACJI}"),
                    "nie wskazuje tej instalacji (stara instalacja?), więc go nie ruszam",
                );
            }
        }
    }
    let jest_klucz = match parametry.klucz_github {
        Some(b) => b,
        None => z.klucz_jest()?,
    };
    if jest_klucz {
        let opis = format!("klucz GitHuba {MAGAZYN_KLUCZA} w magazynie systemu");
        let mut powod = parametry.klucz_zostaje;
        if powod.is_none() {
            let env = ot.env()?;
            let inna = inna_instalacja_z(u, &env, s)?;
            powod = if let Some(inna) = inna {
                Some(format!("korzysta z niego też {inna}"))
            } else if parametry.dane_zostaja {
                Some("bez --all dane i klucz zostają".to_owned())
            } else {
                None
            };
        }
        if let Some(powod) = powod {
            zostaje(
                &mut celowo,
                "klucz",
                opis,
                &format!("{powod}; ręcznie: {}", rada_klucza()),
            );
        } else {
            slad(&mut slady, "klucz", opis, &format!("Usuń go: {}.", rada_klucza()));
        }
    }
    let auto = stan_autostartu_z(u, ot, z, s)?;
    let mechanizm = auto.get("mechanizm").is_some_and(prawda_value);
    let nasz = auto.get("nasz").is_some_and(prawda_value);
    if mechanizm && nasz {
        let pierwszy = auto.get("opis");
        let wybrane = if pierwszy.is_some_and(prawda_value) {
            pierwszy
        } else {
            auto.get("nazwa")
        };
        let opis = wybrane.map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
        slad(
            &mut slady,
            "autostart",
            opis,
            "Wyłącz: jarvo autostart off przed odinstalowaniem albo ręcznie (taskschd.msc, launchctl bootout, systemctl --user disable).",
        );
    }
    let lista = z.procesy()?;
    for p in uzywaja(&u.root, &lista, parametry.pomin) {
        let polecenie = if !p.polecenie.is_empty() {
            &p.polecenie
        } else {
            &p.program
        };
        let skrot = skroc_znaki(polecenie, 200);
        slad(
            &mut slady,
            "proces",
            format!("{}: {skrot}", p.opis()),
            "Zamknij ten program (korzysta z katalogu Jarva).",
        );
    }
    for opis in parametry.bledy_dziennika {
        slad(
            &mut slady,
            "dziennik",
            opis.clone(),
            "Cofnij tę zmianę ręcznie (opis wyżej).",
        );
    }
    let env = ot.env()?;
    if let Some(stara) = stara_instalacja_z(u, Some(&env), &dom, s)? {
        zostaje(
            &mut celowo,
            "stara instalacja",
            stara,
            "stara instalacja z Dockerem lub WSL nie jest usuwana automatycznie",
        );
    }
    let mut wynik = Map::new();
    wynik.insert("slady".to_owned(), Value::Array(slady));
    wynik.insert("celowo".to_owned(), Value::Array(celowo));
    Ok(wynik)
}

/// Ślady Jarva na komputerze: {"slady": [{rodzaj, opis, rada}], "celowo": [{rodzaj, opis, powod}]}. Tylko
/// odczyt (ten sam skaner może wołać `jarvo doctor`). `klucz_github` i `klucz_zostaje`: stan klucza GitHuba po
/// kroku odinstalowania (None = zapytaj magazyn i ustal powód sam).
#[allow(clippy::too_many_arguments)]
pub fn skan_sladow(
    u: &Uklad,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    s: &dyn Sasiedzi,
    dane_zostaja: bool,
    na_pozniej: &[PathBuf],
    pliki_rc: &[String],
    bledy_dziennika: &[String],
    pomin: &HashSet<i32>,
    klucz_github: Option<bool>,
    klucz_zostaje: Option<String>,
) -> Result<Map<String, Value>, BladOd> {
    skan_sladow_z(
        u,
        ot,
        z,
        s,
        ParametrySkana {
            dane_zostaja,
            na_pozniej,
            pliki_rc,
            bledy_dziennika,
            pomin,
            klucz_github,
            klucz_zostaje,
        },
    )
}

// ---------------------------------------------------------------- proces sprzątający (Windows)

/// Napis PowerShella w apostrofach: każdy znak, który PowerShell bierze za apostrof, podwojony (np. korzeń
/// w profilu O’Brien). Bez cudzysłowów: powershell.exe 5.1 psuje je w argumencie -Command.
pub fn ps_napis(tekst: &str) -> String {
    let mut t = tekst.to_owned();
    for z in APOSTROFY {
        let podwojony = format!("{z}{z}");
        t = t.replace(z, &podwojony);
    }
    format!("'{t}'")
}

/// Wartość wpisu HKCU RunOnce, która przy następnym logowaniu usuwa `sciezka` (cmd.exe rmdir /s /q nie wchodzi
/// w junction). Ze `znacznik` (`<program>\current.json`) tylko wtedy, gdy go nie ma: ponowna instalacja w tym samym
/// korzeniu przed wylogowaniem zostaje nietknięta. Z `korzen` na końcu pusty korzeń (rmdir bez /s).
pub fn polecenie_runonce(sciezka: &str, znacznik: Option<&str>, korzen: Option<&str>) -> String {
    let mut usun = format!("rmdir /s /q \"{sciezka}\"");
    if let Some(korzen) = korzen {
        usun.push_str(&format!(" & rmdir \"{korzen}\" 2>nul"));
    }
    if let Some(znacznik) = znacznik {
        format!("cmd.exe /c if not exist \"{znacznik}\" ({usun})")
    } else {
        format!("cmd.exe /c {usun}")
    }
}

fn sha256_krotki(tekst: &str) -> String {
    let digest = Sha256::digest(tekst.as_bytes());
    format!("{:02x}{:02x}{:02x}{:02x}", digest[0], digest[1], digest[2], digest[3])
}

/// Skrypt procesu sprzątającego (PowerShell 5.1, bez cudzysłowów): czeka na koniec procesów `pidy` (to polecenie
/// i ewentualnie cmd.exe z jarvo.cmd), daje cmd.exe 2 s na dokończenie pliku wsadowego, usuwa ścieżki (ponawia przez
/// `czas` sekund), potem pusty korzeń (gdy `usun_korzen`). Czego nie usunie (plik trzyma inny program), to przenosi
/// do %TEMP% (zmiana nazwy przechodzi także dla uruchomionego .exe, gdy %TEMP% jest na tym samym dysku), zdejmuje
/// pusty korzeń i zapisuje usunięcie w HKCU RunOnce (rmdir przy następnym logowaniu). Ścieżka, której nie dało się
/// przenieść (inny dysk, katalog bieżący innego programu), dostaje wpis z warunkiem `znacznik` (domyślnie
/// `<korzen>\program\current.json`, polecenie_runonce): przy ponownej instalacji nic nie znika. Bez `runonce` tylko
/// zostawia: tak robią testy, żeby nie pisać do rejestru właściciela.
pub fn skrypt_sprzatania(
    pidy: &[i64],
    sciezki_do_usuniecia: &[String],
    korzen: &str,
    usun_korzen: bool,
    czas: i64,
    runonce: bool,
    znacznik: Option<&str>,
) -> String {
    let skrot = sha256_krotki(&klucz(&sciezka_z_tekstu(korzen)));
    let lista = if sciezki_do_usuniecia.is_empty() {
        "''".to_owned()
    } else {
        sciezki_do_usuniecia
            .iter()
            .map(|p| ps_napis(p))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let znacznik = match znacznik {
        Some(z) if !z.is_empty() => sciezka_z_tekstu(z),
        _ => sciezka_z_tekstu(korzen).join("program").join("current.json"),
    };
    let znacznik_str = tekst_sciezki(&znacznik);
    let warunkowe: Vec<String> = sciezki_do_usuniecia
        .iter()
        .map(|p| {
            let polecenie = polecenie_runonce(p, Some(&znacznik_str), if usun_korzen { Some(korzen) } else { None });
            let podmienione = polecenie.replace('"', CUDZYSLOW);
            format!("{} = {}", ps_napis(p), ps_napis(&podmienione))
        })
        .collect();
    let pidy_tekst = if pidy.is_empty() {
        "0".to_owned()
    } else {
        pidy.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")
    };
    let mut w: Vec<String> = vec![
        "$ErrorActionPreference = 'SilentlyContinue'".to_owned(),
        "$ProgressPreference = 'SilentlyContinue'".to_owned(),
        format!("foreach ($p in @({pidy_tekst})) {{ Wait-Process -Id $p -Timeout 600 }}"),
        "Start-Sleep -Seconds 2".to_owned(),
        format!("$sciezki = @({lista}) | Where-Object {{ $_ }}"),
        format!("$korzen = {}", ps_napis(korzen)),
        format!("for ($i = 0; $i -lt {czas}; $i++) {{"),
        "  foreach ($s in $sciezki) {".to_owned(),
        "    if (Test-Path -LiteralPath $s) { Remove-Item -LiteralPath $s -Recurse -Force }".to_owned(),
        "  }".to_owned(),
        "  if (-not ($sciezki | Where-Object { Test-Path -LiteralPath $_ })) { break }".to_owned(),
        "  Start-Sleep -Seconds 1".to_owned(),
        "}".to_owned(),
    ];
    let pusty_korzen = "if ((Test-Path -LiteralPath $korzen) -and -not (Get-ChildItem -LiteralPath $korzen -Force)) { Remove-Item -LiteralPath $korzen -Force }".to_owned();
    if usun_korzen {
        w.push(pusty_korzen.clone());
    }
    if !runonce {
        return w.join("\n");
    }
    w.extend([
        "$q = [char]34".to_owned(),
        format!("$klucz = 'HKCU:\\' + {}", ps_napis(KLUCZ_RUNONCE)),
        "$tmp = [IO.Path]::GetTempPath()".to_owned(),
        format!("$warunkowe = @{{ {} }}", warunkowe.join("; ")),
        "$n = 0".to_owned(),
        "foreach ($s in $sciezki) {".to_owned(),
        "  if (Test-Path -LiteralPath $s) {".to_owned(),
        "    $n++".to_owned(),
        format!("    $cel = Join-Path $tmp ('jarvo-usun-{skrot}-' + $n)"),
        "    try {".to_owned(),
        "      Move-Item -LiteralPath $s -Destination $cel -Force -ErrorAction Stop".to_owned(),
        "      $wartosc = 'cmd.exe /c rmdir /s /q ' + $q + $cel + $q".to_owned(),
        "    } catch {".to_owned(),
        format!("      $wartosc = $warunkowe[$s].Replace({}, $q)", ps_napis(CUDZYSLOW)),
        "    }".to_owned(),
        "    if (-not (Test-Path -LiteralPath $klucz)) { New-Item -Path $klucz -Force | Out-Null }".to_owned(),
        format!("    $nazwa = 'Jarvo-sprzatanie-{skrot}-' + $n"),
        "    New-ItemProperty -LiteralPath $klucz -Name $nazwa -Value $wartosc -PropertyType String -Force |"
            .to_owned(),
        "      Out-Null".to_owned(),
        "  }".to_owned(),
        "}".to_owned(),
    ]);
    if usun_korzen {
        w.push(pusty_korzen);
    }
    w.join("\n")
}

pub fn argv_sprzatania(skrypt: &str) -> Vec<String> {
    let baza = std::env::var_os("SystemRoot")
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| OsString::from("C:\\Windows"));
    let ps = system::pathlib(
        PathBuf::from(baza)
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe")
            .as_os_str(),
    );
    vec![
        tekst_sciezki(&ps),
        "-NoLogo".to_owned(),
        "-NoProfile".to_owned(),
        "-NonInteractive".to_owned(),
        "-WindowStyle".to_owned(),
        "Hidden".to_owned(),
        "-Command".to_owned(),
        skrypt.to_owned(),
    ]
}

/// Katalog Pythona tego procesu, gdy leży w korzeniu (Windows: jego .exe i .dll są zablokowane do końca).
pub fn python_w_korzeniu_z(u: &Uklad, base_prefix: &str, executable: &str) -> Result<Option<PathBuf>, BladOd> {
    let exe_tekst = sciezka_z_tekstu(executable);
    let baza_tekst = if base_prefix.is_empty() {
        exe_tekst.parent().map(Path::to_path_buf).unwrap_or_default()
    } else {
        sciezka_z_tekstu(base_prefix)
    };
    let baza_abspath = system::abspath(baza_tekst.as_os_str()).map_err(|e| BladOd::Blad(Blad::bez_sciezki(e)))?;
    let baza = system::pathlib(baza_abspath.as_os_str());
    let exe_abspath = system::abspath(exe_tekst.as_os_str()).map_err(|e| BladOd::Blad(Blad::bez_sciezki(e)))?;
    let exe = system::pathlib(exe_abspath.as_os_str());
    let rodzic = exe.parent().map(Path::to_path_buf).unwrap_or_else(|| exe.clone());
    for k in [rodzic, baza] {
        if w_katalogu(&tekst_sciezki(&k), &u.root) && klucz(&k) != klucz(&u.root) {
            return Ok(Some(k));
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------- odinstalowanie

/// Stan przebiegu odinstalowania (raport, listy, zebrane błędy).
#[derive(Debug)]
pub struct Stan {
    pub u: Uklad,
    pub wszystko: bool,
    pub tak: bool,
    pub usun_dane: bool,
    pub na_pozniej: Vec<PathBuf>,
    pub pliki_rc: Vec<String>,
    pub bledy: Vec<String>,
    pub bledy_dziennika: Vec<String>,
    pub raport: Map<String, Value>,
    pub lista: Vec<Proces>,
    pub pomin: HashSet<i32>,
    pub klucz_github: Option<bool>,
    pub klucz_zostaje: Option<String>,
}

impl Stan {
    pub fn nowy(u: Uklad, wszystko: bool, tak: bool) -> Self {
        let mut raport = Map::new();
        raport.insert("root".to_owned(), Value::String(tekst_sciezki(&u.root)));
        raport.insert("czas".to_owned(), Value::String(teraz_iso()));
        raport.insert("wszystko".to_owned(), Value::Bool(wszystko));
        raport.insert("dane_usuniete".to_owned(), Value::Bool(false));
        raport.insert("zatrzymane".to_owned(), Value::Array(Vec::new()));
        raport.insert("cofniete".to_owned(), Value::Array(Vec::new()));
        raport.insert("usuniete".to_owned(), Value::Array(Vec::new()));
        raport.insert("bledy".to_owned(), Value::Array(Vec::new()));
        raport.insert("slady".to_owned(), Value::Array(Vec::new()));
        raport.insert("celowo".to_owned(), Value::Array(Vec::new()));
        raport.insert("sprzatanie".to_owned(), Value::Null);
        raport.insert("wynik".to_owned(), Value::Null);
        Stan {
            u,
            wszystko,
            tak,
            usun_dane: false,
            na_pozniej: Vec::new(),
            pliki_rc: Vec::new(),
            bledy: Vec::new(),
            bledy_dziennika: Vec::new(),
            raport,
            lista: Vec::new(),
            pomin: HashSet::new(),
            klucz_github: None,
            klucz_zostaje: None,
        }
    }
}

/// Przebieg odinstalowania z dostępem do otoczenia, zaplecza, sąsiadów, logu i przerwania.
pub struct Przebieg<'a> {
    pub stan: &'a mut Stan,
    ot: &'a mut dyn Otoczenie,
    z: &'a mut dyn Zaplecze,
    s: &'a dyn Sasiedzi,
    log: &'a mut dyn FnMut(&str) -> Result<(), BladOd>,
    przerwanie: &'a mut dyn FnMut() -> io::Result<()>,
}

impl fmt::Debug for Przebieg<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Przebieg")
            .field("stan", &self.stan)
            .finish_non_exhaustive()
    }
}

impl<'a> Przebieg<'a> {
    pub fn nowy(
        stan: &'a mut Stan,
        ot: &'a mut dyn Otoczenie,
        z: &'a mut dyn Zaplecze,
        s: &'a dyn Sasiedzi,
        log: &'a mut dyn FnMut(&str) -> Result<(), BladOd>,
        przerwanie: &'a mut dyn FnMut() -> io::Result<()>,
    ) -> Self {
        Przebieg {
            stan,
            ot,
            z,
            s,
            log,
            przerwanie,
        }
    }

    pub fn podlog(&mut self, tekst: &str) -> Result<(), BladOd> {
        (self.log)(&format!("    {tekst}"))
    }

    fn raport_usuniete_push(&mut self, tekst: String) {
        if let Some(Value::Array(lista)) = self.stan.raport.get_mut("usuniete") {
            lista.push(Value::String(tekst));
        }
    }

    fn wykonaj_krok(
        &mut self,
        nazwa: &str,
        krok: impl FnOnce(&mut Self) -> Result<bool, BladOd>,
    ) -> Result<bool, BladOd> {
        (self.log)(&format!("[{nazwa}]"))?;
        match krok(self) {
            Ok(dalej) => Ok(dalej),
            Err(BladOd::Przerwanie) => Err(BladOd::Przerwanie),
            Err(BladOd::Odmowa(t)) => Err(BladOd::Odmowa(t)),
            Err(e) => {
                let tekst = e.opis_bledu();
                self.stan.bledy.push(format!("{nazwa}: {tekst}"));
                self.podlog(&format!("BŁĄD: {tekst}"))?;
                Ok(true)
            }
        }
    }

    pub fn uruchom(&mut self) -> Result<i32, BladOd> {
        let u = self.stan.u.clone();
        if let Some(powod) = zly_korzen_z(&u, &self.s.dom()?)? {
            let tekst = format!("BŁĄD: {powod}: tu niczego nie usuwam (JARVO_ROOT wskazuje zły katalog?).");
            return self.koniec("odmowa", &tekst, 1);
        }
        if !zainstalowane(&u) {
            let tekst = format!(
                "Jarvo nie jest zainstalowane w {} (brak {} i plików w {}). Sprawdzam tylko ślady.",
                tekst_sciezki(&u.root),
                tekst_sciezki(&u.program.join("current.json")),
                tekst_sciezki(&u.stan)
            );
            (self.log)(&tekst)?;
            return self.skan_i_koniec("brak instalacji");
        }
        if !self.zgoda()? {
            return self.koniec("anulowane", "Anulowano: niczego nie zmieniłem.", 0);
        }
        let tekst = format!(
            "Jarvo: odinstalowanie z {}{}",
            tekst_sciezki(&u.root),
            if self.stan.usun_dane {
                " razem z danymi"
            } else {
                " (dane zostają)"
            }
        );
        (self.log)(&tekst)?;
        let dalej = self.wykonaj_krok("Zatrzymanie serwisu", |p| {
            p.zatrzymaj()?;
            Ok(true)
        })? && self.wykonaj_krok("Procesy Jarva", |p| {
            p.procesy()?;
            Ok(true)
        })? && self.wykonaj_krok("Autostart", |p| {
            p.autostart()?;
            Ok(true)
        })? && self.wykonaj_krok("Dziennik zmian hosta", |p| p.dziennik())?
            && self.wykonaj_krok("Wpis w „Aplikacje”", |p| {
                p.aplikacje()?;
                Ok(true)
            })?
            && self.wykonaj_krok("Klucz GitHuba", |p| {
                p.klucz()?;
                Ok(true)
            })?
            && self.wykonaj_krok("Pliki", |p| {
                p.pliki()?;
                Ok(true)
            })?;
        if !dalej {
            return self.koniec(
                "przerwane",
                "Przerwano: pliki Jarva zostają, możesz uruchomić jarvo uninstall jeszcze raz.",
                1,
            );
        }
        self.skan_i_koniec("odinstalowane")
    }

    pub fn zgoda(&mut self) -> Result<bool, BladOd> {
        if self.stan.tak {
            self.stan.usun_dane = self.stan.wszystko;
            return Ok(true);
        }
        if !self.z.terminal()? {
            return Err(BladOd::Odmowa(
                "bez terminala nie mogę zapytać o zgodę: dodaj --yes (z --all usuwa też dane)".to_owned(),
            ));
        }
        let co = "program, narzędzia, logi, cache, autostart i polecenie jarvo";
        let pytanie = format!(
            "Odinstalować Jarvo z {}? Usunę {co}. [t/N] ",
            tekst_sciezki(&self.stan.u.root)
        );
        let odp = self.z.pytaj(&pytanie)?;
        if !czy_tak(Some(&odp)) {
            return Ok(false);
        }
        if self.stan.wszystko {
            let pytanie = format!(
                "Usuń też dane z {} (profile, rozmowy, skarbiec, klucze, modele)? Tego nie da się cofnąć. [t/N] ",
                tekst_sciezki(&self.stan.u.dane)
            );
            let odp = self.z.pytaj(&pytanie)?;
            self.stan.usun_dane = czy_tak(Some(&odp));
            if !self.stan.usun_dane {
                (self.log)("Dane zostają.")?;
            }
        }
        Ok(true)
    }

    pub fn zatrzymaj(&mut self) -> Result<(), BladOd> {
        let u = self.stan.u.clone();
        if !u.stan.is_dir() {
            self.podlog("brak katalogu stanu: serwis nie działał")?;
            return Ok(());
        }
        let s = self.s;
        let ot = &mut *self.ot;
        match s.oznacz_zatrzymanie(&u, ot, "jarvo uninstall") {
            Ok(()) => {}
            Err(BladOd::Wywolanie(w)) if w.blad_instalacji => {
                self.podlog(&format!("uwaga: {}", w.tekst))?;
            }
            Err(e) => return Err(e),
        }
        let s = self.s;
        let ot = &mut *self.ot;
        let (stan, powod) = s.stan_serwisu(&u, ot)?;
        if stan.is_none() {
            self.podlog(&format!("serwis nie działa ({powod})"))?;
            return Ok(());
        }
        self.podlog("zatrzymuję serwis (brama kończy trwające tury)…")?;
        let s = self.s;
        let ot = &mut *self.ot;
        match s.zatrzymaj_serwis(&u, ot, "jarvo uninstall") {
            Ok(_) => self.podlog("serwis zatrzymany")?,
            Err(BladOd::Wywolanie(w)) if w.blad_instalacji => {
                self.podlog(&format!("uwaga: {}; procesy zamknę w następnym kroku", w.tekst))?;
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }

    pub fn procesy(&mut self) -> Result<(), BladOd> {
        let lista = self.z.procesy()?;
        self.stan.lista = lista;
        let pid = self.z.pid()?;
        let mut pomin = przodkowie(pid, &self.stan.lista);
        pomin.insert(pid);
        self.stan.pomin = pomin;
        let (do_zamkniecia, wspominajace) = procesy_jarva(&self.stan.u.root, &self.stan.lista, &self.stan.pomin);
        if do_zamkniecia.is_empty() {
            self.podlog("żaden proces Jarva nie działa")?;
        } else {
            let opisy: Vec<String> = do_zamkniecia.iter().take(12).map(Proces::opis).collect();
            let mut tekst = format!("zamykam: {}", opisy.join(", "));
            if do_zamkniecia.len() > 12 {
                tekst.push_str(" …");
            }
            self.podlog(&tekst)?;
            let zostale = self.z.zakoncz(&do_zamkniecia)?;
            let zatrzymane: Vec<Value> = do_zamkniecia
                .iter()
                .filter(|p| !zostale.contains(p))
                .map(|p| Value::String(p.opis()))
                .collect();
            self.stan
                .raport
                .insert("zatrzymane".to_owned(), Value::Array(zatrzymane));
            for p in &zostale {
                self.stan.bledy.push(format!("proces {} nie dał się zamknąć", p.opis()));
            }
        }
        for p in &wspominajace {
            let polecenie = if !p.polecenie.is_empty() {
                &p.polecenie
            } else {
                &p.program
            };
            let skrot = skroc_znaki(polecenie, 120);
            self.podlog(&format!(
                "nie zamykam {}: to nie program Jarva, a korzysta z jego katalogu ({skrot})",
                p.opis()
            ))?;
        }
        Ok(())
    }

    pub fn autostart(&mut self) -> Result<(), BladOd> {
        let u = self.stan.u.clone();
        let s = self.s;
        let ot = &mut *self.ot;
        let z = &mut *self.z;
        match s.autostart_wylacz(&u, ot, z) {
            Ok(wynik) => {
                let nazwa = wynik
                    .get("nazwa")
                    .filter(|v| prawda_value(v))
                    .map(tekst_pythona)
                    .unwrap_or_default();
                let usuniety = wynik.get("usuniety").is_some_and(prawda_value);
                let opis = if usuniety { "usunięty" } else { "nie był włączony" };
                self.podlog(&format!("autostart {nazwa}: {opis}"))?;
            }
            Err(BladOd::Wywolanie(w)) if w.import_error => {
                self.podlog(&format!(
                    "brak modułu autostartu ({}): zostaje dziennik zmian hosta",
                    w.tekst
                ))?;
            }
            Err(BladOd::Wywolanie(w)) if w.blad_autostartu => {
                let skrot = skroc_znaki(&w.tekst, 300);
                self.podlog(&format!("uwaga: {skrot}"))?;
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }

    pub fn dziennik(&mut self) -> Result<bool, BladOd> {
        let u = self.stan.u.clone();
        let wpisy = self.s.wpisy_zmian_hosta(&u)?;
        let mut pliki_rc = Vec::new();
        for w in &wpisy {
            let obj = w
                .as_object()
                .ok_or_else(|| blad_atrybutu("wpis dziennika zmian hosta nie jest słownikiem"))?;
            let rodzaj = obj
                .get("rodzaj")
                .and_then(Value::as_str)
                .ok_or_else(|| blad_atrybutu("wpis dziennika bez rodzaju"))?;
            let szczegoly = obj
                .get("szczegoly")
                .and_then(Value::as_object)
                .ok_or_else(|| blad_atrybutu("wpis dziennika bez szczegółów"))?;
            let sciezka = szczegoly.get("sciezka");
            if rodzaj == "blok-rc"
                && let Some(v) = sciezka.filter(|v| prawda_value(v))
            {
                pliki_rc.push(tekst_pythona(v));
            }
            if rodzaj == "plik"
                && let Some(v) = sciezka.filter(|v| prawda_value(v))
            {
                let p = tekst_pythona(v);
                if w_katalogu(&p, &u.root) {
                    self.s.zapomnij_plik(&u, szczegoly)?;
                }
            }
        }
        self.stan.pliki_rc = pliki_rc;
        if wpisy.is_empty() {
            self.podlog("dziennik pusty: Jarvo niczego nie zmieniał poza swoim katalogiem")?;
            return Ok(true);
        }
        let s = self.s;
        let ot = &mut *self.ot;
        let z = &mut *self.z;
        let log = &mut *self.log;
        let raport = s.cofnij_zmiany(&u, ot, z, log)?;
        self.stan
            .raport
            .insert("cofniete".to_owned(), Value::Array(raport.clone()));
        let mut bledy = Vec::new();
        for r in &raport {
            let obj = r
                .as_object()
                .ok_or_else(|| blad_atrybutu("wpis raportu cofania nie jest słownikiem"))?;
            if obj.get("wynik").and_then(Value::as_str) == Some("blad") {
                let opis = obj
                    .get("opis")
                    .ok_or_else(|| blad_atrybutu("wpis raportu cofania bez opisu"))?;
                bledy.push(tekst_pythona(opis));
            }
        }
        self.stan.bledy_dziennika = bledy.clone();
        if bledy.is_empty() {
            return Ok(true);
        }
        self.podlog(&format!("nie cofnąłem {} zmian (opis wyżej)", bledy.len()))?;
        if self.stan.tak {
            return Ok(true);
        }
        let odp = self.z.pytaj(
            "Usunąć mimo to pliki Jarva? Tych zmian nie da się wtedy cofnąć poleceniem jarvo, tylko ręcznie. [t/N] ",
        )?;
        Ok(czy_tak(Some(&odp)))
    }

    pub fn aplikacje(&mut self) -> Result<(), BladOd> {
        match self.z.aplikacje(NAZWA_APLIKACJI)? {
            None => self.podlog("brak wpisu")?,
            Some(wpis) => {
                let miejsce = wpis
                    .get("InstallLocation")
                    .filter(|v| prawda_value(v))
                    .or_else(|| wpis.get("UninstallString").filter(|v| prawda_value(v)));
                let tekst = miejsce.map(tekst_pythona).unwrap_or_default();
                if zawiera_sciezke(&tekst, &self.stan.u.root) {
                    self.z.usun_aplikacje(NAZWA_APLIKACJI)?;
                    self.podlog(&format!("usunięty wpis {NAZWA_APLIKACJI}"))?;
                } else {
                    self.podlog(&format!("wpis {NAZWA_APLIKACJI} nie wskazuje tej instalacji: zostaje"))?;
                }
            }
        }
        Ok(())
    }

    pub fn klucz(&mut self) -> Result<(), BladOd> {
        let jest = self.z.klucz_jest()?;
        self.stan.klucz_github = Some(jest);
        if !jest {
            self.podlog(&format!("brak klucza {MAGAZYN_KLUCZA} w magazynie systemu"))?;
            return Ok(());
        }
        let env = self.ot.env()?;
        let inna = inna_instalacja_z(&self.stan.u, &env, self.s)?;
        if !self.stan.usun_dane {
            self.stan.klucz_zostaje = Some("bez --all dane i klucz zostają".to_owned());
        } else if let Some(inna) = inna {
            self.stan.klucz_zostaje = Some(format!("korzysta z niego też {inna}"));
        }
        if let Some(powod) = self.stan.klucz_zostaje.clone() {
            self.podlog(&format!("klucz {MAGAZYN_KLUCZA} w magazynie systemu zostaje: {powod}"))?;
            return Ok(());
        }
        if self.z.usun_klucz()? {
            self.stan.klucz_github = Some(false);
            self.raport_usuniete_push(format!("magazyn systemu: {MAGAZYN_KLUCZA}"));
            self.podlog(&format!("usunięty klucz {MAGAZYN_KLUCZA} z magazynu systemu"))?;
        } else {
            self.podlog(&format!(
                "BŁĄD: klucz {MAGAZYN_KLUCZA} nie dał się usunąć z magazynu systemu (opis w skanie śladów)"
            ))?;
        }
        Ok(())
    }

    pub fn pliki(&mut self) -> Result<(), BladOd> {
        let u = self.stan.u.clone();
        if WINDOWS && let Some(python) = self.s.python_w_korzeniu(&u)? {
            self.stan.na_pozniej.push(python);
        }
        if WINDOWS {
            let ma_cmd = self.stan.lista.iter().any(|p| {
                self.stan.pomin.contains(&p.pid) && klucz(&sciezka_z_tekstu(&p.program)).ends_with("\\cmd.exe")
            });
            if ma_cmd {
                self.stan.na_pozniej.push(u.root.join("bin"));
            }
        }
        let mut cele: Vec<PathBuf> = vec![
            u.program.clone(),
            u.stan.clone(),
            u.root.join("bin"),
            u.build.clone(),
            u.logi.clone(),
            u.cache.clone(),
        ];
        if self.stan.usun_dane {
            cele.push(u.dane.clone());
        }
        if let Ok(wpisy) = fs::read_dir(&u.root) {
            let mut dodatkowe = Vec::new();
            let mut ok = true;
            for wpis in wpisy {
                match wpis {
                    Ok(w) => {
                        let nazwa = tekst_z_os(&w.file_name());
                        if nazwa.starts_with(".doctor-") {
                            dodatkowe.push(w.path());
                        }
                    }
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                cele.extend(dodatkowe);
            }
        }
        for cel in cele {
            if fs::symlink_metadata(&cel).is_err() {
                continue;
            }
            let klucz_cel = klucz(&cel);
            let pozniej: Vec<PathBuf> = self
                .stan
                .na_pozniej
                .iter()
                .filter(|p| klucz(p) == klucz_cel || w_katalogu(&tekst_sciezki(p), &cel))
                .cloned()
                .collect();
            if !pozniej.is_empty() && klucz(&pozniej[0]) == klucz_cel {
                self.podlog(&format!(
                    "{}: usunie go proces sprzątający po zakończeniu tego polecenia",
                    tekst_sciezki(&cel)
                ))?;
                continue;
            }
            let mut bledy = Vec::new();
            let usuniete = usun_drzewo_z(&cel, &mut bledy, &pozniej, &mut *self.przerwanie)?;
            if usuniete {
                self.raport_usuniete_push(tekst_sciezki(&cel));
                self.podlog(&format!("usunięty {}", tekst_sciezki(&cel)))?;
            } else if !pozniej.is_empty() && bledy.is_empty() {
                self.raport_usuniete_push(tekst_sciezki(&cel));
                let lista = pozniej.iter().map(|p| tekst_sciezki(p)).collect::<Vec<_>>().join(", ");
                self.podlog(&format!(
                    "usunięty {} (poza {lista}: usunie go proces sprzątający)",
                    tekst_sciezki(&cel)
                ))?;
            } else {
                self.stan.bledy.extend(bledy.iter().take(20).cloned());
                let pierwsze = bledy.iter().take(3).cloned().collect::<Vec<_>>().join("; ");
                self.podlog(&format!(
                    "nie usunąłem wszystkiego z {}: {pierwsze}",
                    tekst_sciezki(&cel)
                ))?;
            }
        }
        let dane_zostaly = u.dane.exists();
        let dane_usuniete = self.stan.usun_dane && !dane_zostaly;
        if let Some(Value::Bool(v)) = self.stan.raport.get_mut("dane_usuniete") {
            *v = dane_usuniete;
        }
        if LINUX && let Some(k) = u.logi.parent() {
            let nazwa = k.file_name().map(|n| n == OsStr::new("jarvo")).unwrap_or(false);
            if nazwa && k.is_dir() && !klucz(k).starts_with(&klucz(&u.root)) {
                let _ = fs::remove_dir(k);
            }
        }
        if u.root.is_dir() && self.stan.na_pozniej.is_empty() {
            let _ = fs::remove_dir(&u.root);
        }
        Ok(())
    }

    pub fn sprzatanie(&mut self) -> Result<(), BladOd> {
        if self.stan.na_pozniej.is_empty() {
            return Ok(());
        }
        let u = self.stan.u.clone();
        let pid_self = self.z.pid()?;
        let mut pidy: Vec<i64> = vec![pid_self as i64];
        for p in &self.stan.lista {
            if self.stan.pomin.contains(&p.pid)
                && p.pid != pid_self
                && klucz(&sciezka_z_tekstu(&p.program)).ends_with("\\cmd.exe")
                && zawiera_sciezke(&p.polecenie, &u.root)
            {
                pidy.push(p.pid as i64);
            }
        }
        let mut mapa: HashMap<String, PathBuf> = HashMap::new();
        for p in &self.stan.na_pozniej {
            mapa.insert(klucz(p), p.clone());
        }
        if u.program.exists() {
            mapa.insert(klucz(&u.program), u.program.clone());
        }
        let mut do_usuniecia: Vec<PathBuf> = mapa.into_values().collect();
        do_usuniecia.sort_by_key(|a| tekst_sciezki(a));
        let sciezki: Vec<String> = do_usuniecia.iter().map(|p| tekst_sciezki(p)).collect();
        let znacznik = u.program.join("current.json");
        let korzen_str = tekst_sciezki(&u.root);
        let znacznik_str = tekst_sciezki(&znacznik);
        let skrypt = skrypt_sprzatania(
            &pidy,
            &sciezki,
            &korzen_str,
            !u.dane.exists(),
            CZAS_SPRZATANIA,
            true,
            Some(znacznik_str.as_str()),
        );
        let argv = argv_sprzatania(&skrypt);
        let system32 = PathBuf::from(
            std::env::var_os("SystemRoot")
                .filter(|w| !w.is_empty())
                .unwrap_or_else(|| OsString::from("C:\\Windows")),
        )
        .join("System32");
        let wynik = self.z.odlacz(&argv, Some(system32.as_path()));
        match wynik {
            Ok(pid) => {
                let mut m = Map::new();
                m.insert("pid".to_owned(), Value::from(pid));
                m.insert(
                    "czeka_na".to_owned(),
                    Value::Array(pidy.iter().map(|p| Value::from(*p)).collect()),
                );
                m.insert(
                    "sciezki".to_owned(),
                    Value::Array(sciezki.iter().cloned().map(Value::String).collect()),
                );
                self.stan.raport.insert("sprzatanie".to_owned(), Value::Object(m));
                self.podlog(&format!(
                    "proces sprzątający (PID {pid}) usunie po zakończeniu tego polecenia: {}",
                    sciezki.join(", ")
                ))?;
            }
            Err(e @ BladOd::Blad(Blad::System { .. }))
            | Err(e @ BladOd::Wywolanie(Wywolanie { oserror: true, .. })) => {
                let opis = format!("proces sprzątający nie wystartował ({})", e.tekst());
                let rada = format!("Usuń ręcznie po zakończeniu tego polecenia: {}", sciezki.join(", "));
                let mut m = Map::new();
                m.insert("rodzaj".to_owned(), Value::String("błąd".to_owned()));
                m.insert("opis".to_owned(), Value::String(opis));
                m.insert("rada".to_owned(), Value::String(rada));
                if let Some(Value::Array(lista)) = self.stan.raport.get_mut("slady") {
                    lista.push(Value::Object(m));
                }
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }

    pub fn skan_i_koniec(&mut self, wynik: &str) -> Result<i32, BladOd> {
        let u = self.stan.u.clone();
        let dane_zostaja = u.dane.exists() && !self.stan.usun_dane;
        let pomin = if self.stan.pomin.is_empty() {
            let mut s = HashSet::new();
            s.insert(self.z.pid()?);
            s
        } else {
            self.stan.pomin.clone()
        };
        let parametry = ParametrySkana {
            dane_zostaja,
            na_pozniej: &self.stan.na_pozniej,
            pliki_rc: &self.stan.pliki_rc,
            bledy_dziennika: &self.stan.bledy_dziennika,
            pomin: &pomin,
            klucz_github: self.stan.klucz_github,
            klucz_zostaje: self.stan.klucz_zostaje.clone(),
        };
        let s = self.s;
        let ot = &mut *self.ot;
        let z = &mut *self.z;
        let skan = skan_sladow_z(&u, ot, z, s, parametry)?;
        for (k, v) in skan {
            self.stan.raport.insert(k, v);
        }
        if wynik == "odinstalowane" {
            self.sprzatanie()?;
        }
        let bledy = self.stan.bledy.clone();
        let mut slady = self
            .stan
            .raport
            .get("slady")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for b in bledy {
            let jest = slady.iter().any(|s| {
                s.get("opis")
                    .and_then(Value::as_str)
                    .map(|opis| opis.contains(&b))
                    .unwrap_or(false)
            });
            if !jest {
                let mut m = Map::new();
                m.insert("rodzaj".to_owned(), Value::String("błąd".to_owned()));
                m.insert("opis".to_owned(), Value::String(b));
                m.insert(
                    "rada".to_owned(),
                    Value::String("Zobacz opis i usuń ręcznie.".to_owned()),
                );
                slady.push(Value::Object(m));
            }
        }
        self.stan.raport.insert("slady".to_owned(), Value::Array(slady.clone()));
        let celowo = self
            .stan
            .raport
            .get("celowo")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut w: Vec<String> = Vec::new();
        if wynik == "odinstalowane" {
            w.push(format!("Jarvo odinstalowane z {}.", tekst_sciezki(&u.root)));
        }
        if !celowo.is_empty() {
            w.push("Zostaje celowo:".to_owned());
            for c in &celowo {
                let opis = c.get("opis").map(tekst_pythona).unwrap_or_default();
                let powod = c.get("powod").map(tekst_pythona).unwrap_or_default();
                w.push(format!("  - {opis}: {powod}"));
            }
        }
        if !slady.is_empty() {
            w.push("Ślady do usunięcia ręcznie:".to_owned());
            for s in &slady {
                let opis = s.get("opis").map(tekst_pythona).unwrap_or_default();
                let rada = s.get("rada").map(tekst_pythona).unwrap_or_default();
                w.push(format!("  - {opis}. {rada}"));
            }
        } else {
            w.push(format!(
                "Śladów Jarva na komputerze nie ma{}",
                if celowo.is_empty() {
                    "."
                } else {
                    " (poza tym, co zostaje celowo)."
                }
            ));
        }
        let kod = if slady.is_empty() { 0 } else { 1 };
        self.koniec(wynik, &w.join("\n"), kod)
    }

    pub fn koniec(&mut self, wynik: &str, tekst: &str, kod: i32) -> Result<i32, BladOd> {
        self.stan
            .raport
            .insert("wynik".to_owned(), Value::String(wynik.to_owned()));
        self.stan.raport.insert("kod".to_owned(), Value::from(kod));
        let bledy: Vec<Value> = self.stan.bledy.iter().cloned().map(Value::String).collect();
        self.stan.raport.insert("bledy".to_owned(), Value::Array(bledy));
        for linia in tekst.lines() {
            (self.log)(linia)?;
        }
        Ok(kod)
    }
}

/// Opcje odinstalowania.
#[derive(Debug, Clone, Copy, Default)]
pub struct Opcje {
    pub wszystko: bool,
    pub tak: bool,
}

/// `jarvo uninstall`: (kod wyjścia, raport). 0 = odinstalowane bez śladów (albo anulowane), 1 = ślady, błąd albo
/// odmowa. Raport: root, wynik, zatrzymane, cofniete (dziennik), usuniete, slady, celowo, sprzatanie, bledy.
pub fn odinstaluj_z(
    u: &Uklad,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    s: &dyn Sasiedzi,
    log: &mut dyn FnMut(&str) -> Result<(), BladOd>,
    opcje: Opcje,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(i32, Map<String, Value>), BladOd> {
    let env = ot.env()?;
    let u = uklad_instalacji_z(u, &env, s)?;
    let u = s.bezwzgledny(&u)?;
    let dom = s.dom()?;
    let mut stan = Stan::nowy(u, opcje.wszystko, opcje.tak);
    let kod = {
        let mut przebieg = Przebieg::nowy(&mut stan, ot, z, s, log, przerwanie);
        s.z_katalogiem_biezacym(&dom, &mut || match przebieg.uruchom() {
            Ok(kod) => Ok(kod),
            Err(BladOd::Odmowa(tekst)) => przebieg.koniec("odmowa", &format!("BŁĄD: {tekst}"), 1),
            Err(e) => Err(e),
        })?
    };
    Ok((kod, stan.raport))
}

/// `jarvo uninstall [--all] [--yes] [--json]`: wiązanie wybiera log (`_na_stderr` przy JSON) i wypisuje raport.
pub fn polecenie_z(
    u: &Uklad,
    ot: &mut dyn Otoczenie,
    z: &mut dyn Zaplecze,
    s: &dyn Sasiedzi,
    log: &mut dyn FnMut(&str) -> Result<(), BladOd>,
    opcje: Opcje,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(i32, Map<String, Value>), BladOd> {
    odinstaluj_z(u, ot, z, s, log, opcje, przerwanie)
}

#[cfg(test)]
mod testy {
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::process::Command;

    use serde_json::json;

    use super::*;
    use crate::otoczenie::slownik;
    use crate::testowe::Katalog;

    struct FakeOtoczenie {
        env: Map<String, Value>,
    }

    impl Otoczenie for FakeOtoczenie {
        fn env(&self) -> Result<Map<String, Value>, BladOd> {
            Ok(self.env.clone())
        }

        fn jako_any(&self) -> &dyn Any {
            self
        }
    }

    struct FakeZaplecze {
        procesy: Vec<Proces>,
        zakonczone: Option<Vec<Proces>>,
        odpowiedzi: VecDeque<String>,
        terminal: bool,
        aplikacje: Option<Map<String, Value>>,
        klucz: bool,
        usun_klucz: bool,
        pid: i32,
    }

    impl Default for FakeZaplecze {
        fn default() -> Self {
            FakeZaplecze {
                procesy: Vec::new(),
                zakonczone: None,
                odpowiedzi: VecDeque::new(),
                terminal: true,
                aplikacje: None,
                klucz: false,
                usun_klucz: true,
                pid: 100,
            }
        }
    }

    impl Zaplecze for FakeZaplecze {
        fn procesy(&mut self) -> Result<Vec<Proces>, BladOd> {
            Ok(self.procesy.clone())
        }

        fn zakoncz(&mut self, _lista: &[Proces]) -> Result<Vec<Proces>, BladOd> {
            Ok(self.zakonczone.clone().unwrap_or_default())
        }

        fn odlacz(&mut self, _argv: &[String], _cwd: Option<&Path>) -> Result<i32, BladOd> {
            Ok(4321)
        }

        fn pytaj(&mut self, _tekst: &str) -> Result<String, BladOd> {
            Ok(self.odpowiedzi.pop_front().unwrap_or_else(|| "n".to_owned()))
        }

        fn terminal(&mut self) -> Result<bool, BladOd> {
            Ok(self.terminal)
        }

        fn wykonaj(&mut self, _argv: &[String]) -> Result<(i32, String), BladOd> {
            Ok((0, String::new()))
        }

        fn aplikacje(&mut self, _nazwa: &str) -> Result<Option<Map<String, Value>>, BladOd> {
            Ok(self.aplikacje.clone())
        }

        fn usun_aplikacje(&mut self, _nazwa: &str) -> Result<(), BladOd> {
            Ok(())
        }

        fn klucz_jest(&mut self) -> Result<bool, BladOd> {
            Ok(self.klucz)
        }

        fn usun_klucz(&mut self) -> Result<bool, BladOd> {
            Ok(self.usun_klucz)
        }

        fn sesja(&mut self, _pid: i32) -> Result<Option<i32>, BladOd> {
            Ok(Some(1))
        }

        fn pid(&mut self) -> Result<i32, BladOd> {
            Ok(self.pid)
        }

        fn jako_any(&self) -> &dyn Any {
            self
        }
    }

    struct FakeSasiedzi {
        korzen_domyslny: bool,
        znacznik: String,
        korzen_polecenia: Option<String>,
        wpisy: Vec<Value>,
        cofnij: Vec<Value>,
        autostart: Map<String, Value>,
        stan_autostartu: Result<Map<String, Value>, (String, String, bool)>,
        stan_serwisu: (Option<Value>, String),
        path_uzytkownika: Option<String>,
        python: Option<PathBuf>,
        dom: PathBuf,
    }

    impl Default for FakeSasiedzi {
        fn default() -> Self {
            FakeSasiedzi {
                korzen_domyslny: true,
                znacznik: "Jarvo natywnie (jarvo instaluj)".to_owned(),
                korzen_polecenia: None,
                wpisy: Vec::new(),
                cofnij: Vec::new(),
                autostart: Map::new(),
                stan_autostartu: Ok(Map::new()),
                stan_serwisu: (None, String::new()),
                path_uzytkownika: None,
                python: None,
                dom: std::env::temp_dir(),
            }
        }
    }

    impl Sasiedzi for FakeSasiedzi {
        fn korzen_domyslny(&self, _u: &Uklad, _env: &Map<String, Value>) -> Result<bool, BladOd> {
            Ok(self.korzen_domyslny)
        }

        fn bezwzgledny(&self, u: &Uklad) -> Result<Uklad, BladOd> {
            Ok(u.clone())
        }

        fn z_katalogiem_biezacym(
            &self,
            _katalog: &Path,
            f: &mut dyn FnMut() -> Result<i32, BladOd>,
        ) -> Result<i32, BladOd> {
            f()
        }

        fn oznacz_zatrzymanie(&self, _u: &Uklad, _ot: &mut dyn Otoczenie, _powod: &str) -> Result<(), BladOd> {
            Ok(())
        }

        fn stan_serwisu(&self, _u: &Uklad, _ot: &mut dyn Otoczenie) -> Result<(Option<Value>, String), BladOd> {
            Ok(self.stan_serwisu.clone())
        }

        fn zatrzymaj_serwis(&self, _u: &Uklad, _ot: &mut dyn Otoczenie, _powod: &str) -> Result<bool, BladOd> {
            Ok(true)
        }

        fn stan_autostartu(
            &self,
            _u: &Uklad,
            _ot: &mut dyn Otoczenie,
            _z: &mut dyn Zaplecze,
        ) -> Result<Map<String, Value>, BladOd> {
            match &self.stan_autostartu {
                Ok(m) => Ok(m.clone()),
                Err((typ, tekst, import_error)) => Err(BladOd::Wywolanie(Wywolanie {
                    typ: typ.clone(),
                    tekst: tekst.clone(),
                    import_error: *import_error,
                    blad_instalacji: false,
                    blad_autostartu: false,
                    oserror: false,
                })),
            }
        }

        fn autostart_wylacz(
            &self,
            _u: &Uklad,
            _ot: &mut dyn Otoczenie,
            _z: &mut dyn Zaplecze,
        ) -> Result<Map<String, Value>, BladOd> {
            Ok(self.autostart.clone())
        }

        fn wpisy_zmian_hosta(&self, _u: &Uklad) -> Result<Vec<Value>, BladOd> {
            Ok(self.wpisy.clone())
        }

        fn zapomnij_plik(&self, _u: &Uklad, _szczegoly: &Map<String, Value>) -> Result<usize, BladOd> {
            Ok(0)
        }

        fn cofnij_zmiany(
            &self,
            _u: &Uklad,
            _ot: &mut dyn Otoczenie,
            _z: &mut dyn Zaplecze,
            _log: &mut dyn FnMut(&str) -> Result<(), BladOd>,
        ) -> Result<Vec<Value>, BladOd> {
            Ok(self.cofnij.clone())
        }

        fn korzen_polecenia(&self, _tekst: &str) -> Result<Option<String>, BladOd> {
            Ok(self.korzen_polecenia.clone())
        }

        fn znacznik(&self) -> Result<String, BladOd> {
            Ok(self.znacznik.clone())
        }

        fn czytaj_path_uzytkownika(&self, _ot: &mut dyn Otoczenie) -> Result<Option<String>, BladOd> {
            Ok(self.path_uzytkownika.clone())
        }

        fn klucz_path(&self, wpis: &str) -> Result<String, BladOd> {
            Ok(wpis
                .trim()
                .trim_matches('"')
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_lowercase())
        }

        fn python_w_korzeniu(&self, _u: &Uklad) -> Result<Option<PathBuf>, BladOd> {
            Ok(self.python.clone())
        }

        fn dom(&self) -> Result<PathBuf, BladOd> {
            Ok(self.dom.clone())
        }
    }

    fn uklad_tmp(k: &Katalog) -> Uklad {
        sciezki::uklad(&slownik([("JARVO_ROOT", k.sciezka().join("j").as_os_str())])).unwrap()
    }

    fn noop() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    #[test]
    fn proces_opis_i_przodkowie() {
        let p = Proces {
            pid: 1,
            rodzic: 0,
            program: r"C:\Program Files\python.exe".to_owned(),
            polecenie: String::new(),
            start: None,
        };
        assert_eq!(p.opis(), "python.exe (PID 1)");
        let pusty = Proces {
            pid: 2,
            rodzic: 0,
            program: String::new(),
            polecenie: String::new(),
            start: None,
        };
        assert_eq!(pusty.opis(), "? (PID 2)");
        let lista = vec![
            Proces {
                pid: 1,
                rodzic: 0,
                program: "a".into(),
                polecenie: String::new(),
                start: None,
            },
            Proces {
                pid: 2,
                rodzic: 1,
                program: "b".into(),
                polecenie: String::new(),
                start: None,
            },
            Proces {
                pid: 3,
                rodzic: 2,
                program: "c".into(),
                polecenie: String::new(),
                start: None,
            },
        ];
        assert_eq!(przodkowie(3, &lista), HashSet::from([1, 2]));
        let cykl = vec![
            Proces {
                pid: 1,
                rodzic: 2,
                program: "a".into(),
                polecenie: String::new(),
                start: None,
            },
            Proces {
                pid: 2,
                rodzic: 1,
                program: "b".into(),
                polecenie: String::new(),
                start: None,
            },
        ];
        assert_eq!(przodkowie(1, &cykl), HashSet::from([2]));
    }

    #[test]
    fn zawiera_sciezke_i_w_katalogu_granice() {
        let k = Katalog::nowy();
        let baza = k.sciezka().join("Jarvo");
        assert!(zawiera_sciezke(
            &format!("\"{}\" uninstall", baza.join("bin").join("jarvo.cmd").to_string_lossy()),
            &baza
        ));
        assert!(zawiera_sciezke(&format!("python {}", baza.to_string_lossy()), &baza));
        let obcy = k.sciezka().join("JarvoTest").join("x.py");
        assert!(!zawiera_sciezke(&format!("python {}", obcy.to_string_lossy()), &baza));
        assert!(w_katalogu(
            baza.join("program").join("python.exe").to_string_lossy().as_ref(),
            &baza
        ));
        assert!(!w_katalogu(obcy.to_string_lossy().as_ref(), &baza));
    }

    #[test]
    fn procesy_jarva_dzieci_i_wspominajace() {
        let k = Katalog::nowy();
        let root = k.sciezka().join("j");
        let pyw = root.join("program").join("narzedzia").join("python3");
        let lista = vec![
            Proces {
                pid: 200,
                rodzic: 1,
                program: pyw.to_string_lossy().into_owned(),
                polecenie: format!("{} start.py serwis", pyw.to_string_lossy()),
                start: Some(1000),
            },
            Proces {
                pid: 201,
                rodzic: 200,
                program: "/bin/cmd".to_owned(),
                polecenie: "cmd /c dir".to_owned(),
                start: Some(2000),
            },
            Proces {
                pid: 202,
                rodzic: 200,
                program: "/bin/inny".to_owned(),
                polecenie: "stary PID rodzica".to_owned(),
                start: Some(10),
            },
            Proces {
                pid: 300,
                rodzic: 1,
                program: "/usr/bin/code".to_owned(),
                polecenie: format!("code {}", root.to_string_lossy()),
                start: None,
            },
            Proces {
                pid: 400,
                rodzic: 1,
                program: "/usr/bin/inny".to_owned(),
                polecenie: "bez związku".to_owned(),
                start: None,
            },
        ];
        let pomin = HashSet::from([100]);
        let (do_zamkniecia, wspominajace) = procesy_jarva(&root, &lista, &pomin);
        assert_eq!(do_zamkniecia.iter().map(|p| p.pid).collect::<Vec<_>>(), vec![200, 201]);
        assert_eq!(wspominajace.iter().map(|p| p.pid).collect::<Vec<_>>(), vec![300]);
    }

    #[test]
    fn uzywaja_filtruje_pomin_i_sciezki() {
        let k = Katalog::nowy();
        let root = k.sciezka().join("j");
        let lista = vec![
            Proces {
                pid: 1,
                rodzic: 0,
                program: root.join("program").join("python").to_string_lossy().into_owned(),
                polecenie: String::new(),
                start: None,
            },
            Proces {
                pid: 2,
                rodzic: 0,
                program: "/usr/bin/python".to_owned(),
                polecenie: format!("python {} start.py", root.to_string_lossy()),
                start: None,
            },
            Proces {
                pid: 3,
                rodzic: 0,
                program: root.join("program").join("python").to_string_lossy().into_owned(),
                polecenie: String::new(),
                start: None,
            },
            Proces {
                pid: 4,
                rodzic: 0,
                program: "/usr/bin/inny".to_owned(),
                polecenie: "inny".to_owned(),
                start: None,
            },
        ];
        let pomin = HashSet::from([3]);
        let wynik = uzywaja(&root, &lista, &pomin);
        assert_eq!(wynik.iter().map(|p| p.pid).collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn usun_drzewo_tylko_do_odczytu_i_pomin() {
        let k = Katalog::nowy();
        let drzewo = k.sciezka().join("drzewo");
        fs::create_dir_all(drzewo.join("a").join("b")).unwrap();
        fs::write(drzewo.join("a").join("b").join("ro.txt"), "x").unwrap();
        let mut prawa = fs::metadata(drzewo.join("a").join("b").join("ro.txt"))
            .unwrap()
            .permissions();
        prawa.set_readonly(true);
        fs::set_permissions(drzewo.join("a").join("b").join("ro.txt"), prawa).unwrap();
        fs::create_dir_all(drzewo.join("zostaje").join("c")).unwrap();
        fs::write(drzewo.join("zostaje").join("c").join("plik"), "x").unwrap();
        let mut bledy = Vec::new();
        let pomin = vec![drzewo.join("zostaje")];
        let wynik = usun_drzewo_z(&drzewo, &mut bledy, &pomin, &mut noop()).unwrap();
        assert!(!wynik && bledy.is_empty());
        assert!(!drzewo.join("a").exists());
        assert!(drzewo.join("zostaje").join("c").join("plik").is_file());
        let wynik = usun_drzewo_z(&drzewo, &mut bledy, &[], &mut noop()).unwrap();
        assert!(wynik && bledy.is_empty());
        assert!(!drzewo.exists());
        assert!(usun_drzewo_z(&k.sciezka().join("nie-ma"), &mut bledy, &[], &mut noop()).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn usun_drzewo_nie_wchodzi_w_dowiazanie() {
        use std::os::unix::fs::symlink;
        let k = Katalog::nowy();
        let cel = k.sciezka().join("cel");
        fs::create_dir_all(&cel).unwrap();
        fs::write(cel.join("cudzy.txt"), "zostaje").unwrap();
        let drzewo = k.sciezka().join("drzewo");
        fs::create_dir_all(&drzewo).unwrap();
        symlink(&cel, drzewo.join("link")).unwrap();
        let mut bledy = Vec::new();
        assert!(usun_drzewo_z(&drzewo, &mut bledy, &[], &mut noop()).unwrap());
        assert!(cel.join("cudzy.txt").is_file());
    }

    #[test]
    fn rozmiar_liczy_pliki_bez_dowiazan_i_limitu() {
        let k = Katalog::nowy();
        let drzewo = k.sciezka().join("drzewo");
        fs::create_dir_all(drzewo.join("pod")).unwrap();
        fs::write(drzewo.join("a"), b"abc").unwrap();
        fs::write(drzewo.join("pod").join("b"), b"12345").unwrap();
        assert_eq!(rozmiar_z(&drzewo, 0), 0);
        assert_eq!(rozmiar_z(&drzewo, 500_000), 8);
    }

    #[test]
    fn ps_napis_polecenie_runonce_i_skrypt() {
        assert_eq!(ps_napis("O'Brien"), "'O''Brien'");
        for z in ['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
            let tekst = format!("O{z}Brien");
            assert_eq!(ps_napis(&tekst), format!("'O{z}{z}Brien'"));
        }
        let p = polecenie_runonce(
            r"D:\Jarvo\program",
            Some(r"D:\Jarvo\program\current.json"),
            Some(r"D:\Jarvo"),
        );
        assert_eq!(
            p,
            r#"cmd.exe /c if not exist "D:\Jarvo\program\current.json" (rmdir /s /q "D:\Jarvo\program" & rmdir "D:\Jarvo" 2>nul)"#
        );
        assert_eq!(
            polecenie_runonce(r"C:\T\jarvo-usun-1", None, None),
            r#"cmd.exe /c rmdir /s /q "C:\T\jarvo-usun-1""#
        );
        let skrypt = skrypt_sprzatania(
            &[1, 2],
            &["C:/Jarvo O'Brien/program".to_owned()],
            "C:/Jarvo O'Brien",
            true,
            60,
            true,
            None,
        );
        assert!(!skrypt.contains('"'));
        assert!(skrypt.contains("O''Brien"));
        assert!(skrypt.contains("RunOnce"));
        assert!(skrypt.contains("[char]34"));
        assert!(skrypt.contains("GetTempPath"));
        assert!(skrypt.contains("Move-Item"));
        let skrypt = skrypt_sprzatania(
            &[1],
            &[r"D:\Jarvo\program".to_owned()],
            r"D:\Jarvo",
            true,
            60,
            true,
            Some(r"D:\Jarvo\program\current.json"),
        );
        assert!(skrypt.contains(r"'D:\Jarvo\program' = 'cmd.exe /c if not exist |D:\Jarvo\program\current.json|"));
        assert!(!skrypt.contains('"'));
        assert!(skrypt.contains("$warunkowe[$s].Replace('|', $q)"));
        let argv = argv_sprzatania("skrypt");
        assert_eq!(argv.len(), 8);
        assert_eq!(argv.last().map(String::as_str), Some("skrypt"));
        assert!(argv[0].to_lowercase().ends_with("powershell.exe"));
        assert!(rada_klucza().contains(MAGAZYN_KLUCZA));
    }

    #[test]
    fn uklad_instalacji_env_podprocesu_i_zly_korzen() {
        let k = Katalog::nowy();
        let root = k.sciezka().join("j");
        let env = json!({
            "JARVO_ROOT": root.to_string_lossy(),
            "XDG_DATA_HOME": k.sciezka().join("xdg-data").to_string_lossy(),
            "XDG_STATE_HOME": k.sciezka().join("xdg-state").to_string_lossy(),
            "XDG_CACHE_HOME": k.sciezka().join("xdg-cache").to_string_lossy(),
            "JARVO_TOKEN": "tajne",
            "jarvo_token": "drugie",
            "JARVO_REF": "v1",
            "PATH": "/bin",
        });
        let env: Map<String, Value> = env.as_object().unwrap().clone();
        let u = sciezki::uklad(&EnvWartosci(&env)).unwrap();
        let s = FakeSasiedzi::default();
        let bez = {
            let mut m = env.clone();
            m.remove("JARVO_ROOT");
            sciezki::uklad(&EnvWartosci(&m)).unwrap()
        };
        assert_eq!(uklad_instalacji_z(&u, &env, &s).unwrap(), bez);
        let s_inny = FakeSasiedzi {
            korzen_domyslny: false,
            ..FakeSasiedzi::default()
        };
        assert_eq!(uklad_instalacji_z(&u, &env, &s_inny).unwrap(), u);
        let e = env_podprocesu_z(&u, &env, &s).unwrap();
        assert!(!e.contains_key("JARVO_TOKEN"));
        assert!(!e.contains_key("jarvo_token"));
        assert!(!e.contains_key("JARVO_REF"));
        assert!(!e.contains_key("JARVO_ROOT"));
        assert_eq!(e.get("PATH"), Some(&json!("/bin")));
        let e = env_podprocesu_z(&u, &env, &s_inny).unwrap();
        assert!(e.contains_key("JARVO_ROOT"));
        let dom = k.sciezka().join("dom");
        fs::create_dir_all(&dom).unwrap();
        assert_eq_option(zly_korzen_z(&u, &dom).unwrap(), None);
        let korzen = Uklad {
            root: PathBuf::from("/"),
            ..u.clone()
        };
        assert!(
            zly_korzen_z(&korzen, &dom)
                .unwrap()
                .unwrap()
                .contains("katalog główny dysku")
        );
        assert!(zly_korzen_z(&u, &u.root.join("podkatalog")).unwrap().is_some());
        assert!(!zainstalowane(&u));
        fs::create_dir_all(&u.program).unwrap();
        fs::write(u.program.join("current.json"), "{}").unwrap();
        assert!(zainstalowane(&u));
        fs::remove_file(u.program.join("current.json")).unwrap();
        fs::create_dir_all(&u.stan).unwrap();
        fs::write(u.stan.join("narzedzia.json"), "{}").unwrap();
        assert!(zainstalowane(&u));
    }

    fn assert_eq_option<T: PartialEq + fmt::Debug>(a: T, b: T) {
        assert_eq!(a, b);
    }

    #[test]
    fn skan_sladow_i_stan_autostartu() {
        let k = Katalog::nowy();
        let u = uklad_tmp(&k);
        for d in [&u.program, &u.stan, &u.root, &u.logi, &u.cache, &u.build, &u.dane] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(u.program.join("current.json"), "{}").unwrap();
        fs::write(u.dane.join("config.yaml"), "x").unwrap();
        fs::write(u.root.join("obce.txt"), "x").unwrap();
        let mut ot = FakeOtoczenie { env: Map::new() };
        let mut z = FakeZaplecze {
            procesy: vec![Proces {
                pid: 77,
                rodzic: 1,
                program: u.root.join("program").join("python").to_string_lossy().into_owned(),
                polecenie: "python".to_owned(),
                start: None,
            }],
            ..FakeZaplecze::default()
        };
        let mut auto = Map::new();
        auto.insert("mechanizm".to_owned(), json!("harmonogram"));
        auto.insert("nasz".to_owned(), json!(true));
        auto.insert("nazwa".to_owned(), json!("Jarvo-test"));
        auto.insert("opis".to_owned(), json!("włączony"));
        let s = FakeSasiedzi {
            stan_autostartu: Ok(auto),
            dom: k.sciezka().join("dom"),
            ..FakeSasiedzi::default()
        };
        let pomin = HashSet::from([100]);
        let wynik = skan_sladow(&u, &mut ot, &mut z, &s, true, &[], &[], &[], &pomin, Some(false), None).unwrap();
        let slady = wynik["slady"].as_array().unwrap();
        let rodzaje: Vec<&str> = slady.iter().filter_map(|s| s["rodzaj"].as_str()).collect();
        assert!(rodzaje.contains(&"katalog"));
        assert!(rodzaje.contains(&"proces"));
        assert!(rodzaje.contains(&"autostart"));
        let celowo = wynik["celowo"].as_array().unwrap();
        let rodzaje_c: Vec<&str> = celowo.iter().filter_map(|c| c["rodzaj"].as_str()).collect();
        assert!(rodzaje_c.contains(&"dane"));
        assert!(rodzaje_c.contains(&"obce pliki"));
        let auto = stan_autostartu_z(&u, &mut ot, &mut z, &s).unwrap();
        assert_eq!(auto["mechanizm"], json!("harmonogram"));
        let s_blad = FakeSasiedzi {
            stan_autostartu: Err(("ImportError".to_owned(), "brak".to_owned(), true)),
            dom: k.sciezka().join("dom"),
            ..FakeSasiedzi::default()
        };
        let auto = stan_autostartu_z(&u, &mut ot, &mut z, &s_blad).unwrap();
        assert_eq!(auto["sprawdzony"], json!(false));
        assert!(auto["powod"].as_str().unwrap().starts_with("ImportError: "));
    }

    #[test]
    fn odinstaluj_bez_danych_i_z_danymi() {
        for wszystko in [false, true] {
            let k = Katalog::nowy();
            let u = uklad_tmp(&k);
            for d in [&u.program, &u.stan, &u.root, &u.logi, &u.cache, &u.build, &u.dane] {
                fs::create_dir_all(d).unwrap();
            }
            fs::write(u.program.join("current.json"), "{}").unwrap();
            fs::write(u.stan.join("narzedzia.json"), "{}").unwrap();
            fs::write(u.dane.join("config.yaml"), "x").unwrap();
            let mut ot = FakeOtoczenie { env: Map::new() };
            let mut z = FakeZaplecze::default();
            let s = FakeSasiedzi {
                dom: k.sciezka().join("dom"),
                ..FakeSasiedzi::default()
            };
            let mut log = |_t: &str| Ok(());
            let (kod, raport) = odinstaluj_z(
                &u,
                &mut ot,
                &mut z,
                &s,
                &mut log,
                Opcje { wszystko, tak: true },
                &mut noop(),
            )
            .unwrap();
            assert_eq!(kod, 0, "{raport:?}");
            assert_eq!(raport["wynik"], json!("odinstalowane"));
            for k in [&u.program, &u.stan, &u.logi, &u.cache, &u.build] {
                assert!(!k.exists(), "{}", k.to_string_lossy());
            }
            assert!(!u.root.join("bin").exists());
            if wszystko {
                assert_eq!(raport["dane_usuniete"], json!(true));
                assert!(!u.dane.exists());
                assert!(!u.root.exists());
                assert!(raport["celowo"].as_array().unwrap().is_empty());
            } else {
                assert_eq!(raport["dane_usuniete"], json!(false));
                assert!(u.dane.join("config.yaml").is_file());
                assert!(u.root.is_dir());
                let celowo = raport["celowo"].as_array().unwrap();
                assert!(celowo.iter().any(|c| c["rodzaj"] == "dane"));
            }
        }
    }

    #[test]
    fn odinstalowanie_odmowa_bez_terminala() {
        let k = Katalog::nowy();
        let u = uklad_tmp(&k);
        fs::create_dir_all(&u.program).unwrap();
        fs::write(u.program.join("current.json"), "{}").unwrap();
        let mut ot = FakeOtoczenie { env: Map::new() };
        let mut z = FakeZaplecze {
            terminal: false,
            ..FakeZaplecze::default()
        };
        let s = FakeSasiedzi {
            dom: k.sciezka().join("dom"),
            ..FakeSasiedzi::default()
        };
        let mut logi = Vec::new();
        let mut log = |t: &str| {
            logi.push(t.to_owned());
            Ok(())
        };
        let (kod, raport) = odinstaluj_z(&u, &mut ot, &mut z, &s, &mut log, Opcje::default(), &mut noop()).unwrap();
        assert_eq!(kod, 1);
        assert_eq!(raport["wynik"], json!("odmowa"));
        assert!(logi.iter().any(|l| l.contains("--yes")));
        assert!(u.program.join("current.json").is_file());
    }

    #[test]
    fn pytaj_tak_i_polecenie_z() {
        struct PytanieTest {
            wypisane: String,
            odpowiedz: String,
        }
        impl Pytanie for PytanieTest {
            fn wypisz(&mut self, tekst: &str) -> Result<(), BladOd> {
                self.wypisane.push_str(tekst);
                Ok(())
            }
            fn czytaj(&mut self) -> Result<String, BladOd> {
                Ok(self.odpowiedz.clone())
            }
        }
        let mut p = PytanieTest {
            wypisane: String::new(),
            odpowiedz: "tak\r\n".to_owned(),
        };
        assert_eq!(pytaj_z("Pytanie? ", &mut p).unwrap(), "tak");
        assert_eq!(p.wypisane, "Pytanie? ");
        assert!(czy_tak(Some(" TAK ")));
        assert!(czy_tak(Some("y")));
        assert!(!czy_tak(Some("nie")));
        assert!(!czy_tak(None));
        let k = Katalog::nowy();
        let u = uklad_tmp(&k);
        let mut ot = FakeOtoczenie { env: Map::new() };
        let mut z = FakeZaplecze::default();
        let s = FakeSasiedzi {
            dom: k.sciezka().join("dom"),
            ..FakeSasiedzi::default()
        };
        let mut log = |_t: &str| Ok(());
        let (kod, raport) = polecenie_z(&u, &mut ot, &mut z, &s, &mut log, Opcje::default(), &mut noop()).unwrap();
        assert_eq!(kod, 0);
        assert_eq!(raport["wynik"], json!("brak instalacji"));
    }

    #[test]
    fn plik_polecenia_i_python_w_korzeniu() {
        let k = Katalog::nowy();
        let u = uklad_tmp(&k);
        let dom = k.sciezka().join("dom");
        let bin = dom.join(".local").join("bin");
        fs::create_dir_all(&bin).unwrap();
        let cel = bin.join("jarvo");
        fs::write(
            &cel,
            format!(
                "#!/bin/sh\n# Jarvo natywnie (jarvo instaluj)\n--korzen {}\n",
                u.root.to_string_lossy()
            ),
        )
        .unwrap();
        let s = FakeSasiedzi {
            korzen_polecenia: Some(u.root.to_string_lossy().into_owned()),
            dom: dom.clone(),
            ..FakeSasiedzi::default()
        };
        assert_eq!(plik_polecenia_posix_z(&u, &dom, &s).unwrap(), Some(cel.clone()));
        let s_inny = FakeSasiedzi {
            korzen_polecenia: Some(k.sciezka().join("inny").to_string_lossy().into_owned()),
            dom: dom.clone(),
            ..FakeSasiedzi::default()
        };
        assert_eq!(plik_polecenia_posix_z(&u, &dom, &s_inny).unwrap(), None);
        fs::write(&cel, "nie nasze").unwrap();
        assert_eq!(plik_polecenia_posix_z(&u, &dom, &s).unwrap(), None);

        let py = u.root.join("program").join("py").join("python.exe");
        let wynik = python_w_korzeniu_z(
            &u,
            py.parent().unwrap().to_string_lossy().as_ref(),
            py.to_string_lossy().as_ref(),
        )
        .unwrap();
        assert_eq!(wynik, Some(py.parent().unwrap().to_path_buf()));
        let obcy = k.sciezka().join("obcy").join("python.exe");
        assert_eq!(
            python_w_korzeniu_z(
                &u,
                obcy.parent().unwrap().to_string_lossy().as_ref(),
                obcy.to_string_lossy().as_ref()
            )
            .unwrap(),
            None
        );
        assert_eq!(
            python_w_korzeniu_z(&u, u.root.to_string_lossy().as_ref(), u.root.to_string_lossy().as_ref()).unwrap(),
            None
        );
    }

    #[test]
    fn inna_i_stara_instalacja() {
        let k = Katalog::nowy();
        let root = k.sciezka().join("j");
        let xdg = k.sciezka().join("xdg");
        let env = json!({
            "XDG_DATA_HOME": xdg.to_string_lossy(),
            "XDG_STATE_HOME": k.sciezka().join("xdg-state").to_string_lossy(),
            "XDG_CACHE_HOME": k.sciezka().join("xdg-cache").to_string_lossy(),
        });
        let env: Map<String, Value> = env.as_object().unwrap().clone();
        let mut env_root = Map::new();
        env_root.insert(
            "JARVO_ROOT".to_owned(),
            Value::String(root.to_string_lossy().into_owned()),
        );
        let u = sciezki::uklad(&EnvWartosci(&env_root)).unwrap();
        let dom = k.sciezka().join("dom");
        fs::create_dir_all(&dom).unwrap();
        let s = FakeSasiedzi {
            korzen_domyslny: false,
            dom: dom.clone(),
            ..FakeSasiedzi::default()
        };
        assert_eq!(inna_instalacja_z(&u, &env, &s).unwrap(), None);
        let domyslny = sciezki::uklad(&EnvWartosci(&env)).unwrap();
        fs::create_dir_all(&domyslny.program).unwrap();
        fs::write(domyslny.program.join("current.json"), "{}").unwrap();
        let wynik = inna_instalacja_z(&u, &env, &s).unwrap();
        assert!(wynik.unwrap().starts_with("instalacja Jarva w "));
        let s_domyslny = FakeSasiedzi {
            korzen_domyslny: true,
            dom: dom.clone(),
            ..FakeSasiedzi::default()
        };
        assert_eq!(inna_instalacja_z(&u, &env, &s_domyslny).unwrap(), None);
        assert_eq!(stara_instalacja_z(&u, None, &dom, &s).unwrap(), None);
        fs::create_dir_all(dom.join("jarvo-local")).unwrap();
        let stara = stara_instalacja_z(&u, None, &dom, &s).unwrap().unwrap();
        assert!(stara.contains("Dockerem"));
    }

    #[cfg(not(windows))]
    #[test]
    fn sesja_aplikacje_i_magazyn_poza_windows() {
        assert_eq!(sesja_procesu(1), None);
        assert_eq!(wpis_aplikacji("Jarvo"), None);
        assert!(usun_wpis_aplikacji("Jarvo").is_ok());
        assert!(!klucz_github_jest_z(&mut noop()).unwrap());
        #[cfg(target_os = "linux")]
        if system::ktory(
            OsStr::new("secret-tool"),
            Some(OsStr::new("/usr/bin:/bin:/usr/local/bin")),
        )
        .is_none()
        {
            assert!(usun_klucz_github_z(&mut noop()).unwrap());
        }
    }

    #[cfg(unix)]
    #[test]
    fn procesy_zyje_zakoncz_strumien_przechwyc_i_odlaczony() {
        let moj_pid = std::process::id() as i32;
        let lista = procesy_z(&mut noop()).unwrap();
        let ja = lista.iter().find(|p| p.pid == moj_pid);
        assert!(ja.is_some(), "brak bieżącego procesu na liście");
        assert!(zyje_z(moj_pid, &mut noop()).unwrap());

        let mut dziecko = Command::new("/bin/sh").arg("-c").arg("sleep 30").spawn().unwrap();
        let pid = dziecko.id() as i32;
        assert!(zyje_z(pid, &mut noop()).unwrap());
        let proces = Proces {
            pid,
            rodzic: 0,
            program: "/bin/sh".to_owned(),
            polecenie: "sleep 30".to_owned(),
            start: None,
        };
        let zostale = zakoncz_z(&[proces], 2.0, &mut noop()).unwrap();
        assert!(zostale.is_empty());
        assert!(!zyje_z(pid, &mut noop()).unwrap());
        let _ = dziecko.wait();

        let mut env = Map::new();
        let (kod, tekst) = przechwyc_z(
            &[
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from("printf out; exit 5"),
            ],
            &env,
            None,
            5.0,
            &mut noop(),
        )
        .unwrap();
        assert_eq!((kod, tekst.as_str()), (5, "out"));
        let (kod, tekst) = przechwyc_z(
            &[
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from("sleep 5"),
            ],
            &env,
            None,
            0.2,
            &mut noop(),
        )
        .unwrap();
        assert_eq!((kod, tekst.as_str()), (124, ""));
        let (kod, tekst) = przechwyc_z(
            &[OsString::from("/nie-ma-takiego-programu")],
            &env,
            None,
            5.0,
            &mut noop(),
        )
        .unwrap();
        assert_eq!(kod, 126);
        assert!(!tekst.is_empty());
        env.insert("LC_ALL".to_owned(), json!("C"));
        let mut linie = Vec::new();
        let mut log = |t: &str| {
            linie.push(t.to_owned());
            Ok(())
        };
        let kod = strumien_z(
            &[
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from("printf 'a\\nb\\n'; printf 'err\\n' >&2; exit 3"),
            ],
            &env,
            None,
            &mut log,
            Some(5.0),
            &mut noop(),
        )
        .unwrap();
        assert_eq!(kod, 3);
        assert!(linie.iter().any(|l| l == "a"));
        assert!(linie.iter().any(|l| l == "b"));
        assert!(linie.iter().any(|l| l == "err"));
        let pid = uruchom_odlaczony_z(
            &[
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from("exit 0"),
            ],
            None,
        )
        .unwrap();
        assert!(pid > 0);
    }

    #[test]
    fn casefold_pelny_i_tak() {
        assert_eq!(casefold("ẞßﬁςİ"), "ssssfiσi\u{307}");
        assert_eq!(casefold("zażółć"), "zażółć");
        assert!(czy_tak(Some(" TAK ")));
        assert!(czy_tak(Some("Yes")));
        assert!(!czy_tak(Some("nie")));
        assert!(!czy_tak(None));
    }

    #[cfg(unix)]
    #[test]
    fn strumien_z_kolejnosc_tresc_i_limit() {
        let mut env = Map::new();
        env.insert("LC_ALL".to_owned(), json!("C"));
        let mut linie = Vec::new();
        let mut log = |t: &str| {
            linie.push(t.to_owned());
            Ok(())
        };
        let kod = strumien_z(
            &[
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from("printf '  spacja  \\n'; printf 'blad\\n' >&2; printf 'ostatni'"),
            ],
            &env,
            None,
            &mut log,
            Some(5.0),
            &mut noop(),
        )
        .unwrap();
        assert_eq!(kod, 0);
        assert_eq!(linie, ["  spacja  ", "blad", "ostatni"]);
        let mut nic = |_: &str| Ok(());
        let kod = strumien_z(
            &[
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from("sleep 5"),
            ],
            &env,
            None,
            &mut nic,
            Some(0.2),
            &mut noop(),
        )
        .unwrap();
        assert_eq!(kod, 124);
    }

    #[cfg(unix)]
    #[test]
    fn przechwyc_z_osobne_strumienie_i_przerwanie() {
        let env = Map::new();
        let (kod, tekst) = przechwyc_z(
            &[
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from("printf out; printf err >&2; exit 4"),
            ],
            &env,
            None,
            5.0,
            &mut noop(),
        )
        .unwrap();
        assert_eq!((kod, tekst.as_str()), (4, "out"));
        let mut przerwanie = || Err(io::Error::from(io::ErrorKind::Interrupted));
        let wynik = przechwyc_z(
            &[
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from("sleep 5"),
            ],
            &env,
            None,
            5.0,
            &mut przerwanie,
        );
        assert!(matches!(wynik, Err(BladOd::Przerwanie)));
    }

    #[cfg(unix)]
    #[test]
    fn sciezki_surrogateescape_i_wtf8() {
        use std::os::unix::ffi::OsStrExt;
        let bajty = b"/tmp/jarvo-\xff";
        let tekst = tekst_sciezki(Path::new(OsStr::from_bytes(bajty)));
        assert!(tekst.contains('\u{fffe}'));
        assert_eq!(sciezka_z_tekstu(&tekst).as_os_str().as_bytes(), bajty);
        let wewn = napis_z_wtf8(b"a\xed\xb0\x80b");
        assert!(wewn.contains('\u{fffe}'));
        assert_eq!(wtf8_z_napisu(&wewn), b"a\xed\xb0\x80b");
        let k = Katalog::nowy();
        let root = k.sciezka().join(Path::new(OsStr::from_bytes(b"jarvo-\xff")));
        let program = root.join("program").join("python");
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(&program, "").unwrap();
        let tekst_root = tekst_sciezki(&root);
        let tekst_program = tekst_sciezki(&program);
        assert!(w_katalogu(&tekst_program, &root));
        assert!(zawiera_sciezke(&format!("python {tekst_program}"), &root));
        assert_eq!(klucz(&root), tekst_root);
    }
}
