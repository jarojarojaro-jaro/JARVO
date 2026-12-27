//! Sesje omp jako rozmówcy panelu: wpisy z sesje.json, skrzynka, blokada, dzierżawa, stan, ogon tury.
//! Logika bez Pythona; wiązanie `jarvo-py/src/hq_omp_sesje.rs` tłumaczy ją na moduł `jarvo.jarvo_rdzen.hq_omp_sesje`.

use jarvo_fundament::wspolne::teraz_epoch;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona};
use jarvo_fundament::przenosne::{Zamek, nowe_linie, zajety, zamien};
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;

pub const PLIK_KONFIGURACJI: &str = "sesje.json";
pub(crate) const DZIERZAWA_S: f64 = 2.0;
pub(crate) const DZIERZAWA_WOLNA_S: f64 = 60.0;
pub const W_TLE_S: f64 = 60.0;
pub(crate) const START_S: f64 = 30.0;
pub const KOMENDA_MAKS_S: f64 = 900.0;
pub(crate) const PLIK_LICZNIKA: &str = "licznik.json";
pub(crate) const PLIK_ZATRZYMAJ: &str = "zatrzymaj";
pub(crate) const PLIK_PRZYGOTUJ: &str = "przygotuj";
pub(crate) const BUDZIK: &str = ".budzik";
pub(crate) const OPIS_KOMENDY_COMPACT: &str = "Skompresuj kontekst sesji; po spacji możesz dodać, na czym się skupić";
pub(crate) const ALIASY_COMPACT: [&str; 1] = ["compress"];
pub const MYSLENIE: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
pub(crate) const PLIK_MODELU: &str = "model.json";
pub(crate) const PLIK_SILNIKA: &str = "silnik.json";
pub(crate) const PLIK_OBCYCH: &str = "obce.jsonl";
pub const SILNIKI: [&str; 3] = ["omp", "grok", "agy"];
pub const ZMIENNA_SKRZYNKI: &str = "JARVO_SKRZYNKA_SILNIKA";

pub const KLUCZ_WZOR: &str = r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}";
pub const TURA_WZOR: &str = r"\d{8}-\d{6}-[0-9a-f]{6}";
pub(crate) const ZMIANY: [&[u8]; 4] = [
    br#"{"type":"compaction""#,
    br#"{"type":"thinking_level_change""#,
    br#"{"type":"service_tier_change""#,
    br#"{"type":"model_change""#,
];

/// Typ przerywania czekania (sygnał Pythona sprawdzany w wiązaniu).
pub(crate) type Przerwanie<'a> = &'a mut dyn FnMut() -> io::Result<()>;

/// Wpis sesji omp; pola jak dataclass `Wpis` w Pythonie.
#[derive(Debug, Clone)]
pub struct Wpis {
    pub klucz: String,
    pub nazwa: String,
    pub skrzynka: Option<PathBuf>,
    pub sesje: Option<PathBuf>,
    pub sesja: String,
    pub cwd: Option<PathBuf>,
    pub omp_arg: Vec<String>,
    pub czat: String,
    pub watek: String,
    pub opis: String,
    pub kolejnosc: i64,
    pub potwierdzenia: bool,
    pub zamykaj_bezczynna_min: f64,
    pub pobierz_linki: Vec<String>,
    pub przed_tura: Vec<String>,
    pub na_start: Vec<String>,
    pub komendy_wpisu: Value,
    pub wiedza: Value,
    pub tozsamosc: Value,
    pub silniki: Value,
    pub sekrety: Vec<(String, PathBuf)>,
    pub konfig: Option<PathBuf>,
    pub blad: String,
}

impl Wpis {
    /// Pusty wpis z domyślnymi wartościami dataclass.
    pub fn nowy(klucz: impl Into<String>, nazwa: impl Into<String>) -> Self {
        Wpis {
            klucz: klucz.into(),
            nazwa: nazwa.into(),
            skrzynka: None,
            sesje: None,
            sesja: String::new(),
            cwd: None,
            omp_arg: Vec::new(),
            czat: String::new(),
            watek: String::new(),
            opis: String::new(),
            kolejnosc: 99,
            potwierdzenia: false,
            zamykaj_bezczynna_min: 0.0,
            pobierz_linki: Vec::new(),
            przed_tura: Vec::new(),
            na_start: Vec::new(),
            komendy_wpisu: Value::Object(Map::new()),
            wiedza: Value::Object(Map::new()),
            tozsamosc: Value::Object(Map::new()),
            silniki: Value::Object(Map::new()),
            sekrety: Vec::new(),
            konfig: None,
            blad: String::new(),
        }
    }
}

/// Zależności wołane z logiki; wiązanie podstawia nadpisane funkcje modułu wtyczki, testy czyste wywołania.
pub trait Wywolania {
    fn bezpieczna(&self, surowa: &str, dom: Option<&Path>) -> Result<Option<PathBuf>, Blad>;
    fn wpis_z(&self, klucz: &str, surowy: &Value, dom: Option<&Path>) -> Result<Option<Wpis>, Blad>;
    fn wpisy(&self, dane: &Path, dom: Option<&Path>) -> Result<Vec<(String, Wpis)>, Blad>;
    fn program_omp(&self) -> Result<Option<String>, Blad>;
    fn plik_sesji(&self, w: &Wpis) -> Result<Option<PathBuf>, Blad>;
    fn czytaj_stan(&self, w: &Wpis) -> Result<Value, Blad>;
    fn zapisz_atomowo(&self, plik: &Path, dane: &Value) -> Result<(), Blad>;
    fn zyje(&self, pid: &Value) -> bool;
    fn log(&self, w: &Wpis, tekst: &str) -> Result<(), Blad>;
    fn czekajace(&self, w: &Wpis) -> Result<Vec<PathBuf>, Blad>;
    fn ostatni_ruch_s(&self, w: &Wpis) -> Result<f64, Blad>;
    fn terminal_w_tle(&self, pid: &Value, przerwanie: Przerwanie<'_>) -> Result<bool, Blad>;
    fn dzierzawa(
        &self,
        w: &Wpis,
        pamiec: f64,
        teraz_monotonic: f64,
        przerwanie: Przerwanie<'_>,
    ) -> Result<Option<bool>, Blad>;
    fn blokada_zajeta(&self, w: &Wpis) -> Result<bool, Blad>;
    fn proces_skrzynki(&self, w: &Wpis, s: Option<&Value>) -> Result<Option<Value>, Blad>;
    fn w_tle(&self, w: &Wpis) -> Result<Vec<Value>, Blad>;
    fn proces_tury(&self, w: &Wpis, pid: &Value, silnik: &str, przerwanie: Przerwanie<'_>) -> Result<bool, Blad>;
    fn stan(&self, w: &Wpis, teraz_monotonic: f64, przerwanie: Przerwanie<'_>) -> Result<Value, Blad>;
    fn sygnal(&self, w: &Wpis, pid: &Value, sig: i64, kto: &str, dlaczego: &str, grupa: bool) -> Result<bool, Blad>;
    fn podsumowanie_sesji(&self, w: &Wpis) -> Result<Value, Blad>;
    fn silnik_skrzynki(&self, w: &Wpis) -> Result<Value, Blad>;
    fn zapisz_silnik(&self, w: &Wpis, zmiany: &Value) -> Result<Value, Blad>;
    fn obudz(&self, w: &Wpis) -> Result<(), Blad>;
    fn opcje_skrzynki(&self, w: &Wpis) -> Result<Value, Blad>;
    fn model_skrzynki(&self, w: &Wpis) -> Result<String, Blad>;
    fn myslenie_z_argumentow(&self, arg: &[String]) -> String;
    fn nazwa_komendy(&self, nazwa: &str, w: Option<&Wpis>) -> Result<String, Blad>;
    fn wyslij(
        &self,
        w: &Wpis,
        tekst: &str,
        klucz: &str,
        media: &[String],
        dodatki: &Map<String, Value>,
    ) -> Result<Value, Blad>;
}

/// Domyślne zależności: bezpośrednie wywołania funkcji rdzenia (testy i wołania wewnętrzne bez nadpisań).
#[derive(Debug, Default)]
pub struct BrakZaleznosci;

impl Wywolania for BrakZaleznosci {
    fn bezpieczna(&self, surowa: &str, dom: Option<&Path>) -> Result<Option<PathBuf>, Blad> {
        bezpieczna(surowa, dom)
    }
    fn wpis_z(&self, klucz: &str, surowy: &Value, dom: Option<&Path>) -> Result<Option<Wpis>, Blad> {
        wpis_z(klucz, surowy, dom, self)
    }
    fn wpisy(&self, dane: &Path, dom: Option<&Path>) -> Result<Vec<(String, Wpis)>, Blad> {
        wpisy(dane, dom, self)
    }
    fn program_omp(&self) -> Result<Option<String>, Blad> {
        program_omp()
    }
    fn plik_sesji(&self, w: &Wpis) -> Result<Option<PathBuf>, Blad> {
        plik_sesji(w)
    }
    fn czytaj_stan(&self, w: &Wpis) -> Result<Value, Blad> {
        czytaj_stan(w)
    }
    fn zapisz_atomowo(&self, plik: &Path, dane: &Value) -> Result<(), Blad> {
        zapisz_atomowo(plik, dane)
    }
    fn zyje(&self, pid: &Value) -> bool {
        zyje(pid)
    }
    fn log(&self, w: &Wpis, tekst: &str) -> Result<(), Blad> {
        log(w, tekst)
    }
    fn czekajace(&self, w: &Wpis) -> Result<Vec<PathBuf>, Blad> {
        czekajace(w)
    }
    fn ostatni_ruch_s(&self, w: &Wpis) -> Result<f64, Blad> {
        ostatni_ruch_s(w, self)
    }
    fn terminal_w_tle(&self, pid: &Value, przerwanie: Przerwanie<'_>) -> Result<bool, Blad> {
        terminal_w_tle(pid, przerwanie)
    }
    fn dzierzawa(
        &self,
        w: &Wpis,
        pamiec: f64,
        teraz_monotonic: f64,
        przerwanie: Przerwanie<'_>,
    ) -> Result<Option<bool>, Blad> {
        dzierzawa(w, pamiec, teraz_monotonic, przerwanie, self)
    }
    fn blokada_zajeta(&self, w: &Wpis) -> Result<bool, Blad> {
        blokada_zajeta(w)
    }
    fn proces_skrzynki(&self, w: &Wpis, s: Option<&Value>) -> Result<Option<Value>, Blad> {
        proces_skrzynki(w, s, self)
    }
    fn w_tle(&self, w: &Wpis) -> Result<Vec<Value>, Blad> {
        w_tle(w, self)
    }
    fn proces_tury(&self, w: &Wpis, pid: &Value, silnik: &str, przerwanie: Przerwanie<'_>) -> Result<bool, Blad> {
        proces_tury(w, pid, silnik, przerwanie)
    }
    fn stan(&self, w: &Wpis, teraz_monotonic: f64, przerwanie: Przerwanie<'_>) -> Result<Value, Blad> {
        stan(w, teraz_monotonic, przerwanie, self)
    }
    fn sygnal(&self, w: &Wpis, pid: &Value, sig: i64, kto: &str, dlaczego: &str, grupa: bool) -> Result<bool, Blad> {
        sygnal(w, pid, sig, kto, dlaczego, grupa)
    }
    fn podsumowanie_sesji(&self, w: &Wpis) -> Result<Value, Blad> {
        podsumowanie_sesji(w, self)
    }
    fn silnik_skrzynki(&self, w: &Wpis) -> Result<Value, Blad> {
        silnik_skrzynki(w)
    }
    fn zapisz_silnik(&self, w: &Wpis, zmiany: &Value) -> Result<Value, Blad> {
        zapisz_silnik(w, zmiany, self)
    }
    fn obudz(&self, w: &Wpis) -> Result<(), Blad> {
        obudz(w)
    }
    fn opcje_skrzynki(&self, w: &Wpis) -> Result<Value, Blad> {
        opcje_skrzynki(w)
    }
    fn model_skrzynki(&self, w: &Wpis) -> Result<String, Blad> {
        model_skrzynki(w)
    }
    fn myslenie_z_argumentow(&self, arg: &[String]) -> String {
        myslenie_z_argumentow(arg)
    }
    fn nazwa_komendy(&self, nazwa: &str, w: Option<&Wpis>) -> Result<String, Blad> {
        nazwa_komendy(nazwa, w)
    }
    fn wyslij(
        &self,
        w: &Wpis,
        tekst: &str,
        klucz: &str,
        media: &[String],
        dodatki: &Map<String, Value>,
    ) -> Result<Value, Blad> {
        wyslij(w, tekst, klucz, media, dodatki, self)
    }
}

fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => String::new(),
    }
}

fn int_z_value(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else {
                let f = n.as_f64()?;
                f.is_finite().then_some(f as i64)
            }
        }
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn float_z_value(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn pelny_klucz(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_alphanumeric()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

fn pelna_sesja(s: &str) -> bool {
    let b = s.as_bytes();
    (6..=64).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b[1..].iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
}

fn pelna_tura(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 22
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'-'
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[15] == b'-'
        && b[16..].iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

fn pelna_nazwa_zmiennej(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && (b[0].is_ascii_uppercase() || b[0] == b'_')
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
}

fn pelna_nazwa_komendy(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=31).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

fn parsuj_zmienna_linie(linia: &str) -> Option<(String, String)> {
    let mut reszta = linia.trim_start_matches(system::py_isspace);
    if let Some(po) = reszta.strip_prefix("export") {
        let mut znaki = po.chars();
        if znaki.next().is_some_and(system::py_isspace) {
            reszta = po.trim_start_matches(system::py_isspace);
        }
    }
    let mut znaki = reszta.char_indices();
    let (_, pierwszy) = znaki.next()?;
    if !pierwszy.is_ascii_uppercase() && pierwszy != '_' {
        return None;
    }
    let mut koniec_nazwy = pierwszy.len_utf8();
    for (i, z) in znaki {
        if z.is_ascii_uppercase() || z.is_ascii_digit() || z == '_' {
            koniec_nazwy = i + z.len_utf8();
        } else {
            break;
        }
    }
    let nazwa = reszta[..koniec_nazwy].to_owned();
    let po_nazwie = reszta[koniec_nazwy..].trim_start_matches(system::py_isspace);
    let po_rownaniu = po_nazwie.strip_prefix('=')?;
    let wartosc = po_rownaniu.trim_start_matches(system::py_isspace);
    let wartosc = wartosc.trim_end_matches(system::py_isspace);
    Some((nazwa, wartosc.to_owned()))
}

fn splitlines_bytes(dane: &[u8]) -> Vec<&[u8]> {
    let mut wynik = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < dane.len() {
        let b = dane[i];
        let granica = matches!(b, b'\n' | b'\r' | 0x0b | 0x0c | 0x1c | 0x1d | 0x1e);
        if granica {
            wynik.push(&dane[start..i]);
            if b == b'\r' && i + 1 < dane.len() && dane[i + 1] == b'\n' {
                i += 1;
            }
            start = i + 1;
        }
        i += 1;
    }
    if start < dane.len() {
        wynik.push(&dane[start..]);
    }
    wynik
}

fn path_string(p: &Path) -> String {
    system::pathlib(p.as_os_str()).to_string_lossy().into_owned()
}

fn skrzynka_path(w: &Wpis) -> Result<PathBuf, Blad> {
    w.skrzynka.clone().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            "unsupported operand type(s) for /: 'NoneType' and 'str'",
        )
    })
}

fn katalog_skrzynki(w: &Wpis, nazwa: &str) -> Result<PathBuf, Blad> {
    match &w.skrzynka {
        Some(s) => Ok(s.join(nazwa)),
        None => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa.to_owned())),
    }
}

fn utworz_katalog(p: &Path) -> Result<(), Blad> {
    fs::create_dir_all(p).map_err(|e| Blad::systemu(e, p))
}

fn katalogi_wpisu(w: &Wpis) -> Result<(), Blad> {
    let nowe = katalog_skrzynki(w, "nowe")?;
    utworz_katalog(&nowe)?;
    utworz_katalog(&katalog_skrzynki(w, "zrobione")?)?;
    utworz_katalog(&katalog_skrzynki(w, "bledy")?)?;
    utworz_katalog(&katalog_skrzynki(w, "tura")?)?;
    let komendy = katalog_skrzynki(w, "komendy")?;
    utworz_katalog(&komendy.join("zrobione"))?;
    Ok(())
}

fn tekst_linii_platformy(tekst: &str) -> std::borrow::Cow<'_, str> {
    if cfg!(windows) && tekst.contains('\n') {
        std::borrow::Cow::Owned(tekst.replace('\n', "\r\n"))
    } else {
        std::borrow::Cow::Borrowed(tekst)
    }
}

fn unlink_brak(p: &Path) -> Result<(), Blad> {
    match fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Blad::systemu(e, p)),
    }
}

fn exists(p: &Path) -> bool {
    fs::metadata(p).is_ok()
}

fn is_file(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.is_file())
}

fn is_dir(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.is_dir())
}

fn pliki_json(katalog: &Path) -> Result<Vec<PathBuf>, Blad> {
    let mut wynik = Vec::new();
    let wpisy = fs::read_dir(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, katalog))?;
        let nazwa = wpis.file_name();
        if nazwa.to_string_lossy().ends_with(".json") {
            wynik.push(wpis.path());
        }
    }
    wynik.sort_by_key(|p| path_string(p));
    Ok(wynik)
}

fn wczytaj_tekst(p: &Path) -> Result<String, Blad> {
    let dane = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    let tekst = std::str::from_utf8(&dane).map_err(|e| Blad::utf8(&dane, e))?;
    Ok(nowe_linie(tekst).into_owned())
}

fn wczytaj_json(p: &Path) -> Result<Option<Value>, Blad> {
    match wczytaj_tekst(p) {
        Ok(tekst) => Ok(jarvo_fundament::json::loads(&tekst).ok()),
        Err(_) => Ok(None),
    }
}

fn czas_lokalny_format(format: &str) -> String {
    Local::now().format(format).to_string()
}

fn mtime_float(meta: &fs::Metadata) -> Option<f64> {
    meta.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs_f64())
}

fn mtime_ns(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

fn round_ties(x: f64) -> f64 {
    x.round_ties_even()
}

fn round_ties_dec(x: f64, miejsca: i32) -> f64 {
    let skala = 10f64.powi(miejsca);
    (x * skala).round_ties_even() / skala
}

static LICZNIK_LOSOWY: AtomicU64 = AtomicU64::new(0);

fn token_hex(bajty: usize) -> String {
    let mut buf = vec![0u8; bajty];
    #[cfg(unix)]
    let wypelnione = File::open("/dev/urandom").is_ok_and(|mut f| f.read_exact(&mut buf).is_ok());
    #[cfg(not(unix))]
    let wypelnione = false;
    if !wypelnione {
        use std::hash::{Hash, Hasher};
        let teraz = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let pid = u64::from(std::process::id());
        for (i, b) in buf.iter_mut().enumerate() {
            let nr = LICZNIK_LOSOWY.fetch_add(1, Ordering::Relaxed);
            let mut h = std::collections::hash_map::DefaultHasher::new();
            teraz.hash(&mut h);
            pid.hash(&mut h);
            (i as u64).hash(&mut h);
            nr.hash(&mut h);
            *b = (h.finish() & 0xff) as u8;
        }
    }
    use std::fmt::Write as _;
    let mut wynik = String::with_capacity(bajty * 2);
    for b in buf {
        let _ = write!(&mut wynik, "{b:02x}");
    }
    wynik
}

fn parsuj_iso(s: &str) -> Option<IsoCzas> {
    let tekst = s.replace('Z', "+00:00");
    if let Ok(dt) = DateTime::parse_from_rfc3339(&tekst) {
        return Some(IsoCzas::Swiadomy(dt));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M%:z",
        "%Y-%m-%d %H:%M%:z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(&tekst, fmt) {
            return Some(IsoCzas::Swiadomy(dt));
        }
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(&tekst, fmt) {
            return Some(IsoCzas::Naiwny(dt));
        }
    }
    if let Ok(data) = NaiveDate::parse_from_str(&tekst, "%Y-%m-%d") {
        return data.and_hms_opt(0, 0, 0).map(IsoCzas::Naiwny);
    }
    None
}

enum IsoCzas {
    Swiadomy(DateTime<chrono::FixedOffset>),
    Naiwny(NaiveDateTime),
}

fn iso_epoch(s: &str) -> Option<f64> {
    match parsuj_iso(s)? {
        IsoCzas::Swiadomy(dt) => Some(dt.timestamp() as f64 + f64::from(dt.timestamp_subsec_nanos()) / 1_000_000_000.0),
        IsoCzas::Naiwny(dt) => {
            let lokalny = Local.from_local_datetime(&dt).earliest()?;
            Some(lokalny.timestamp() as f64 + f64::from(lokalny.timestamp_subsec_nanos()) / 1_000_000_000.0)
        }
    }
}

fn iso_local_date(s: &str) -> Option<String> {
    match parsuj_iso(s)? {
        IsoCzas::Swiadomy(dt) => Some(dt.with_timezone(&Local).date_naive().format("%Y-%m-%d").to_string()),
        IsoCzas::Naiwny(dt) => Some(dt.date().format("%Y-%m-%d").to_string()),
    }
}

fn czas_z_napisu(s: &str) -> Option<f64> {
    let dt = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok()?;
    let lokalny = Local.from_local_datetime(&dt).earliest()?;
    Some(lokalny.timestamp() as f64)
}

fn heure_minute(epoch: f64) -> String {
    let secs = epoch.trunc() as i64;
    let nanos = (epoch.fract().abs() * 1_000_000_000.0) as u32;
    match Local.timestamp_opt(secs, nanos).single() {
        Some(dt) => dt.format("%H:%M").to_string(),
        None => String::new(),
    }
}

fn dekoduj_ascii_replace(b: &[u8]) -> String {
    b.iter()
        .map(|&x| if x < 0x80 { char::from(x) } else { '\u{fffd}' })
        .collect()
}

fn rfind_slice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(haystack.len());
    }
    if haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len())
        .rev()
        .find(|&i| &haystack[i..i + needle.len()] == needle)
}

pub(crate) fn napis_po(linia: &[u8], klucz: &[u8], przed: usize) -> String {
    let koniec = przed.min(linia.len());
    let Some(i) = rfind_slice(&linia[..koniec], klucz) else {
        return String::new();
    };
    let poczatek = i + klucz.len();
    let Some(j_off) = linia[poczatek..].iter().position(|&b| b == b'"') else {
        return String::new();
    };
    let j = poczatek + j_off;
    if j > poczatek {
        String::from_utf8_lossy(&linia[poczatek..j]).into_owned()
    } else {
        String::new()
    }
}

fn parsuj_glowe(linia: &[u8]) -> Option<(String, Option<String>)> {
    let mut i = 0usize;
    let prefiks = b"{\"type\":";
    if !linia.starts_with(prefiks) {
        return None;
    }
    i += prefiks.len();
    if linia.get(i) == Some(&b' ') {
        i += 1;
    }
    if linia.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    let koniec_typu = linia[i..].iter().position(|&b| b == b'"')?;
    if koniec_typu == 0 {
        return None;
    }
    i += koniec_typu + 1;
    if linia.get(i) != Some(&b',') {
        return None;
    }
    i += 1;
    if linia.get(i) == Some(&b' ') {
        i += 1;
    }
    let id_klucz = b"\"id\":";
    if !linia[i..].starts_with(id_klucz) {
        return None;
    }
    i += id_klucz.len();
    if linia.get(i) == Some(&b' ') {
        i += 1;
    }
    if linia.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    let koniec_id = linia[i..].iter().position(|&b| b == b'"')?;
    if koniec_id == 0 {
        return None;
    }
    let id = dekoduj_ascii_replace(&linia[i..i + koniec_id]);
    i += koniec_id + 1;
    if linia.get(i) != Some(&b',') {
        return None;
    }
    i += 1;
    if linia.get(i) == Some(&b' ') {
        i += 1;
    }
    let parent_klucz = b"\"parentId\":";
    if !linia[i..].starts_with(parent_klucz) {
        return None;
    }
    i += parent_klucz.len();
    if linia.get(i) == Some(&b' ') {
        i += 1;
    }
    if linia[i..].starts_with(b"null") {
        return Some((id, None));
    }
    if linia.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    let koniec_rodzica = linia[i..].iter().position(|&b| b == b'"')?;
    if koniec_rodzica == 0 {
        return None;
    }
    let rodzic = dekoduj_ascii_replace(&linia[i..i + koniec_rodzica]);
    Some((id, Some(rodzic)))
}

/// Ścieżka z `~` pod domem użytkownika, bez dowiązań na zewnątrz, istniejąca część należy do użytkownika.
/// Podany `dom` jest też znaczeniem `~`, inaczej oba bierze się z otoczenia procesu.
pub fn bezpieczna(surowa: &str, dom: Option<&Path>) -> Result<Option<PathBuf>, Blad> {
    let dom_zrodlo = match dom {
        Some(d) => d.to_path_buf(),
        None => system::dom()?,
    };
    let dom_res = system::realpath(dom_zrodlo.as_os_str()).map_err(Blad::bez_sciezki)?;
    let reszta_po_tyldzie = (surowa.strip_prefix('~'))
        .filter(|reszta| dom.is_some() && reszta.chars().next().is_none_or(std::path::is_separator));
    let rozwin = match reszta_po_tyldzie {
        Some(reszta) => {
            let mut calosc = dom_zrodlo.into_os_string();
            calosc.push(reszta);
            calosc
        }
        None => system::rozwin_dom_os(OsStr::new(surowa)),
    };
    let dom = system::pathlib(dom_res.as_os_str());
    let p = system::pathlib(&rozwin);
    if system::py_strip(surowa).is_empty() || !p.is_absolute() {
        return Ok(None);
    }
    let r = match system::realpath(p.as_os_str()) {
        Ok(r) => system::pathlib(r.as_os_str()),
        Err(_) => return Ok(None),
    };
    if r != dom && !r.starts_with(&dom) {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        if let Ok(meta) = fs::metadata(&r) {
            use std::os::unix::fs::MetadataExt;
            // SAFETY: geteuid nie przyjmuje wskaźników i nie zmienia stanu procesu.
            if meta.uid() != unsafe { libc::geteuid() } {
                return Ok(None);
            }
        }
    }
    Ok(Some(r))
}

/// `os.path.expanduser` dla argumentów zaczynających się od `~/`.
pub(crate) fn arg(a: &str) -> String {
    if a.starts_with("~/") {
        system::rozwin_dom_os(OsStr::new(a)).to_string_lossy().into_owned()
    } else {
        a.to_owned()
    }
}

fn parsuj_venv_hash(a: &str) -> Option<(String, String)> {
    if a.contains('\n') {
        return None;
    }
    let b = a.as_bytes();
    let mut najlepszy: Option<(String, String)> = None;
    let szukaj = b"venvs";
    let mut i = 0usize;
    while i + szukaj.len() <= b.len() {
        if &b[i..i + szukaj.len()] == szukaj
            && i > 0
            && matches!(b[i - 1], b'/' | b'\\')
            && i + szukaj.len() < b.len()
            && matches!(b[i + szukaj.len()], b'/' | b'\\')
        {
            let sep = i + szukaj.len();
            let po = sep + 1;
            if b[po..].starts_with(b"narzedzia-") {
                let hex_start = po + 10;
                let hex_koniec = hex_start + 12;
                if hex_koniec < b.len()
                    && b[hex_start..hex_koniec]
                        .iter()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
                    && matches!(b[hex_koniec], b'/' | b'\\')
                {
                    let venvs = a[..i + szukaj.len()].to_owned();
                    let reszta = a[hex_koniec..].to_owned();
                    najlepszy = Some((venvs, reszta));
                }
            }
        }
        i += 1;
    }
    najlepszy
}

/// Python venvu narzędzi wpisany ze skrótem wersji po aktualizacji: stała ścieżka albo najnowszy venv.
pub(crate) fn program_narzedzi(a: &str) -> Result<String, Blad> {
    let Some((venvs, reszta)) = parsuj_venv_hash(a) else {
        return Ok(a.to_owned());
    };
    if exists(Path::new(a)) {
        return Ok(a.to_owned());
    }
    let venvs_path = PathBuf::from(&venvs);
    let stala = format!(
        "{}{}",
        path_string(&system::pathlib(venvs_path.join("narzedzia").as_os_str())),
        reszta
    );
    if exists(Path::new(&stala)) {
        return Ok(stala);
    }
    let mut kandydaci: Vec<(PathBuf, SystemTime)> = Vec::new();
    if let Ok(wpisy) = fs::read_dir(&venvs_path) {
        for wpis in wpisy.flatten() {
            let nazwa = wpis.file_name();
            let nazwa = nazwa.to_string_lossy();
            if nazwa.starts_with("narzedzia-") {
                let p = wpis.path();
                let meta = fs::metadata(&p).map_err(|e| Blad::systemu(e, &p))?;
                let zmiana = meta.modified().unwrap_or(UNIX_EPOCH);
                kandydaci.push((p, zmiana));
            }
        }
    }
    kandydaci.sort_by_key(|a| std::cmp::Reverse(a.1));
    for (k, _) in kandydaci {
        let sciezka = format!("{}{}", path_string(&k), reszta);
        if exists(Path::new(&sciezka)) {
            return Ok(sciezka);
        }
    }
    Ok(a.to_owned())
}

/// `_sekrety_z(panel, dom)`.
pub(crate) fn sekrety_z(panel: &Value, dom: Option<&Path>, z: &dyn Wywolania) -> Result<Vec<(String, PathBuf)>, Blad> {
    let Some(mapa) = panel.as_object() else {
        return Ok(Vec::new());
    };
    let Some(Value::Object(sekrety)) = mapa.get("sekrety") else {
        return Ok(Vec::new());
    };
    let mut wynik = Vec::new();
    for (k, a) in sekrety {
        let Value::String(a_tekst) = a else {
            continue;
        };
        if !pelna_nazwa_zmiennej(k) {
            continue;
        }
        if let Some(p) = z.bezpieczna(a_tekst, dom)? {
            wynik.push((k.clone(), p));
        }
    }
    Ok(wynik)
}

/// Wpis omp albo None (wpis bez `panel.zaplecze = omp`).
pub fn wpis_z(klucz: &str, surowy: &Value, dom: Option<&Path>, z: &dyn Wywolania) -> Result<Option<Wpis>, Blad> {
    let Some(surowy_obj) = surowy.as_object() else {
        return Ok(None);
    };
    let Some(Value::Object(panel)) = surowy_obj.get("panel") else {
        return Ok(None);
    };
    if panel.get("zaplecze").and_then(Value::as_str) != Some("omp") {
        return Ok(None);
    }
    let nazwa = match surowy_obj.get("nazwa") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => klucz.to_owned(),
    };
    let mut w = Wpis::nowy(klucz, nazwa);
    w.opis = str_or_empty(panel.get("opis"));
    w.czat = str_or_empty(surowy_obj.get("czat"));
    w.watek = str_or_empty(surowy_obj.get("watek"));
    w.potwierdzenia = panel.get("potwierdzenia").is_some_and(prawdziwa);
    let domyslna_kolejnosc = Value::from(99);
    let kolejnosc_val = panel.get("kolejnosc").unwrap_or(&domyslna_kolejnosc);
    match int_z_value(kolejnosc_val) {
        Some(v) => w.kolejnosc = v,
        None => w.blad = "zły wpis".to_owned(),
    }
    if w.blad.is_empty() {
        let zamykaj_val = panel.get("zamykaj_bezczynna_min");
        let zamykaj = match zamykaj_val {
            Some(v) if prawdziwa(v) => float_z_value(v),
            _ => Some(0.0),
        };
        match zamykaj {
            Some(v) => w.zamykaj_bezczynna_min = v,
            None => w.blad = "zły wpis".to_owned(),
        }
    }
    let mut omp_arg = Vec::new();
    if let Some(v) = panel.get("omp_arg").filter(|v| prawdziwa(v)) {
        for element in iteruj(v)? {
            if matches!(element, Value::String(_) | Value::Number(_) | Value::Bool(_)) {
                omp_arg.push(arg(&tekst_pythona(&element)));
            }
        }
    }
    w.omp_arg = omp_arg;
    let mut pobierz = Vec::new();
    if let Some(v) = panel.get("pobierz_linki").filter(|v| prawdziwa(v)) {
        for element in iteruj(v)? {
            if let Value::String(s) = element {
                pobierz.push(program_narzedzi(&arg(&s))?);
            }
        }
    }
    w.pobierz_linki = pobierz;
    let mut przed = Vec::new();
    if let Some(v) = panel.get("przed_tura").filter(|v| prawdziwa(v)) {
        for element in iteruj(v)? {
            if let Value::String(s) = element {
                przed.push(arg(&s));
            }
        }
    }
    w.przed_tura = przed;
    let mut na_start = Vec::new();
    if let Some(v) = panel.get("na_start").filter(|v| prawdziwa(v)) {
        for element in iteruj(v)? {
            if let Value::String(s) = element {
                na_start.push(arg(&s));
            }
        }
    }
    w.na_start = na_start;
    let mut komendy = Map::new();
    if let Some(Value::Object(map)) = panel.get("komendy") {
        for (n, d) in map {
            let Some(d_obj) = d.as_object() else { continue };
            let Some(Value::Array(polecenie)) = d_obj.get("polecenie") else {
                continue;
            };
            if polecenie.is_empty() {
                continue;
            }
            let n_low = n.to_lowercase();
            if !pelna_nazwa_komendy(&n_low) {
                continue;
            }
            if n_low == "compact" || ALIASY_COMPACT.contains(&n_low.as_str()) {
                continue;
            }
            let opis = match d_obj.get("opis") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => n.clone(),
            };
            let opis: String = opis.chars().take(200).collect();
            let mut polecenia = Vec::new();
            for p in polecenie {
                if let Value::String(s) = p {
                    polecenia.push(Value::String(arg(s)));
                }
            }
            let mut dane = Map::new();
            dane.insert("opis".to_owned(), Value::String(opis));
            dane.insert("polecenie".to_owned(), Value::Array(polecenia));
            komendy.insert(n_low, Value::Object(dane));
        }
    }
    w.komendy_wpisu = Value::Object(komendy);
    w.wiedza = panel
        .get("wiedza")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    w.tozsamosc = panel
        .get("tozsamosc")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    w.silniki = panel
        .get("silniki")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    w.sekrety = sekrety_z(&Value::Object(panel.clone()), dom, z)?;
    w.sesja = str_or_empty(panel.get("sesja"));
    if w.blad.is_empty() && !pelny_klucz(klucz) {
        w.blad = "zły klucz".to_owned();
    } else if w.blad.is_empty() && !pelna_sesja(&w.sesja) {
        w.blad = "brak sesji".to_owned();
    }
    let skrzynka_tekst = str_or_empty(surowy_obj.get("skrzynka"));
    w.skrzynka = z.bezpieczna(&skrzynka_tekst, dom)?;
    let sesje_tekst = str_or_empty(panel.get("sesje"));
    w.sesje = z.bezpieczna(&sesje_tekst, dom)?;
    let cwd_tekst = match panel.get("cwd") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => "~".to_owned(),
    };
    let cwd_rozwin = system::rozwin_dom_os(OsStr::new(&cwd_tekst));
    w.cwd = Some(system::pathlib(&cwd_rozwin));
    if w.blad.is_empty() && (w.skrzynka.is_none() || w.sesje.is_none()) {
        w.blad = "niebezpieczna ścieżka".to_owned();
    }
    Ok(Some(w))
}

fn iteruj(v: &Value) -> Result<Vec<Value>, Blad> {
    match v {
        Value::Array(a) => Ok(a.clone()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Value::Object(o) => Ok(o.keys().map(|k| Value::String(k.clone())).collect()),
        Value::Null => Ok(Vec::new()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_py(inne)),
        )),
    }
}

pub(crate) fn typ_py(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_i64() || n.is_u64() => "int",
        Value::Number(_) => "float",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

/// Ponowne wczytanie `panel.sekrety` z pliku konfiguracji; true = zaktualizowano wpis.
pub fn odswiez_sekrety(w: &mut Wpis, dom: Option<&Path>, z: &dyn Wywolania) -> Result<bool, Blad> {
    let Some(konfig) = w.konfig.clone() else {
        return Ok(false);
    };
    let Some(Value::Object(surowe)) = wczytaj_json(&konfig)? else {
        return Ok(false);
    };
    let klucz = w.klucz.clone();
    let znaleziony = surowe.iter().find_map(|(k, v)| {
        if system::py_strip(k).to_lowercase() == klucz {
            Some(v.clone())
        } else {
            None
        }
    });
    let Some(Value::Object(wpis)) = znaleziony else {
        return Ok(false);
    };
    let Some(Value::Object(panel)) = wpis.get("panel") else {
        return Ok(false);
    };
    w.sekrety = sekrety_z(&Value::Object(panel.clone()), dom, z)?;
    Ok(true)
}

/// Zmienne z plikami sekretów, czas zmiany i rozmiar plików.
pub fn odcisk_sekretow(w: &Wpis) -> Vec<(String, String, i64, i64)> {
    let mut sekrety = w.sekrety.clone();
    sekrety.sort_by_key(|a| a.0.clone());
    let mut wynik = Vec::new();
    for (nazwa, plik) in sekrety {
        let tekst = path_string(&plik);
        match fs::metadata(&plik) {
            Ok(meta) => wynik.push((nazwa, tekst, mtime_ns(&meta), meta.len() as i64)),
            Err(_) => wynik.push((nazwa, tekst, 0, -1)),
        }
    }
    wynik
}

/// Zmienne z plików sekretów wpisu (tylko nazwana zmienna).
pub fn env_sekretow(w: &Wpis) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = Vec::new();
    for (nazwa, plik) in &w.sekrety {
        let Ok(tekst) = wczytaj_tekst(plik) else {
            continue;
        };
        for linia in linie(&tekst) {
            let Some((zmienna, mut wartosc)) = parsuj_zmienna_linie(linia) else {
                continue;
            };
            if &zmienna != nazwa {
                continue;
            }
            let b = wartosc.as_bytes();
            if b.len() >= 2 && b[0] == b[b.len() - 1] && (b[0] == b'"' || b[0] == b'\'') {
                wartosc = wartosc[1..wartosc.len() - 1].to_owned();
            }
            if let Some(istniejacy) = env.iter_mut().find(|(k, _)| k == nazwa) {
                istniejacy.1 = wartosc;
            } else {
                env.push((nazwa.clone(), wartosc));
            }
        }
    }
    env
}

/// Wpisy omp z `<dane>/jarvo/konfig/sesje.json`.
pub fn wpisy(dane: &Path, dom: Option<&Path>, z: &dyn Wywolania) -> Result<Vec<(String, Wpis)>, Blad> {
    let plik = system::pathlib(dane.join("jarvo").join("konfig").join(PLIK_KONFIGURACJI).as_os_str());
    let Some(Value::Object(surowe)) = wczytaj_json(&plik)? else {
        return Ok(Vec::new());
    };
    wpisy_z_pliku(&plik, surowe, dom, z)
}

/// Przy naprawie osi błąd odczytu konfiguracji nie oznacza usunięcia sesji.
pub fn wpisy_do_komend(dane: &Path) -> Result<Vec<(String, Wpis)>, Blad> {
    let plik = dane.join("jarvo/konfig").join(PLIK_KONFIGURACJI);
    let Some(surowe) = obiekt_komendy(&plik)? else {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "brak konfiguracji sesji"));
    };
    wpisy_z_pliku(&plik, surowe, None, &BrakZaleznosci)
}

fn wpisy_z_pliku(
    plik: &Path,
    surowe: Map<String, Value>,
    dom: Option<&Path>,
    z: &dyn Wywolania,
) -> Result<Vec<(String, Wpis)>, Blad> {
    let mut wynik: Vec<(String, Wpis)> = Vec::new();
    for (k, v) in surowe {
        let klucz = system::py_strip(&k).to_lowercase();
        if let Some(mut w) = z.wpis_z(&klucz, &v, dom)? {
            w.konfig = Some(plik.to_owned());
            if let Some((_, istniejacy)) = wynik.iter_mut().find(|(kk, _)| kk == &w.klucz) {
                *istniejacy = w;
            } else {
                wynik.push((w.klucz.clone(), w));
            }
        }
    }
    Ok(wynik)
}

/// Rozmówcy panelu z sesje.json.
pub fn rozmowcy(dane: &Path, dom: Option<&Path>, z: &dyn Wywolania) -> Result<Vec<Value>, Blad> {
    let mut lista = z.wpisy(dane, dom)?;
    lista.sort_by(|a, b| {
        a.1.kolejnosc
            .cmp(&b.1.kolejnosc)
            .then_with(|| a.1.klucz.cmp(&b.1.klucz))
    });
    let mut wynik = Vec::new();
    for (_, w) in lista {
        let mut d = Map::new();
        d.insert("klucz".to_owned(), Value::String(w.klucz));
        d.insert("nazwa".to_owned(), Value::String(w.nazwa));
        d.insert("opis".to_owned(), Value::String(w.opis));
        d.insert("kolejnosc".to_owned(), Value::from(w.kolejnosc));
        d.insert("zaplecze".to_owned(), Value::String("omp".to_owned()));
        d.insert("potwierdzenia".to_owned(), Value::Bool(w.potwierdzenia));
        d.insert("czat".to_owned(), Value::String(w.czat));
        d.insert("watek".to_owned(), Value::String(w.watek));
        d.insert("blad".to_owned(), Value::String(w.blad));
        wynik.push(Value::Object(d));
    }
    Ok(wynik)
}

/// omp z podanego otoczenia (testy bez zmiany zmiennych procesu).
pub(crate) fn program_omp_z(jarvo_omp: Option<&OsStr>, which: Option<&OsStr>, dom: &Path) -> Option<String> {
    if let Some(v) = jarvo_omp.filter(|v| !v.is_empty()) {
        return Some(v.to_string_lossy().into_owned());
    }
    if let Some(p) = which {
        return Some(p.to_string_lossy().into_owned());
    }
    let zapas = dom.join(".local").join("bin").join("omp");
    if is_file(&zapas) {
        Some(path_string(&zapas))
    } else {
        None
    }
}

/// omp z JARVO_OMP, z PATH albo z ~/.local/bin.
pub fn program_omp() -> Result<Option<String>, Blad> {
    let dom = system::dom()?;
    let env = std::env::var_os("JARVO_OMP");
    let which = system::ktory(OsStr::new("omp"), None);
    Ok(program_omp_z(env.as_deref(), which.as_deref(), &dom))
}

/// Próbny zamek (bez czekania): True, gdy blokadę trzyma terminal albo tura skrzynki.
pub fn blokada_zajeta(w: &Wpis) -> Result<bool, Blad> {
    if !cfg!(unix) {
        return Ok(false);
    }
    let p = skrzynka_path(w)?.join("sesja.lock");
    if !exists(&p) {
        return Ok(false);
    }
    let zamek = Zamek::new(&p, false);
    match zamek.zajmij(&mut || Ok(())) {
        Ok(_blokada) => Ok(false),
        Err(e) if zajety(&e) => Ok(true),
        Err(e) => Err(e),
    }
}

/// `_slad_sesji(w)`.
pub(crate) fn slad_sesji(w: &Wpis, z: &dyn Wywolania) -> Result<Option<(i64, u64)>, Blad> {
    let plik = z.plik_sesji(w)?;
    let Some(plik) = plik else {
        return Ok(None);
    };
    match fs::metadata(&plik) {
        Ok(meta) => Ok(Some((mtime_ns(&meta), meta.len()))),
        Err(_) => Ok(None),
    }
}

#[derive(Debug, Clone)]
struct WpisLease {
    czas: f64,
    wynik: Option<bool>,
    slad: Option<(i64, u64)>,
}

static DZIERZAWY: LazyLock<Mutex<HashMap<String, WpisLease>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// `omp session lease --json -- <sesja>` z pamięcią odpowiedzi.
pub fn dzierzawa(
    w: &Wpis,
    pamiec: f64,
    teraz_monotonic: f64,
    przerwanie: Przerwanie<'_>,
    z: &dyn Wywolania,
) -> Result<Option<bool>, Blad> {
    let slad = slad_sesji(w, z)?;
    let teraz = teraz_monotonic;
    {
        let mapa = DZIERZAWY.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(jest) = mapa.get(&w.sesja).filter(|_| pamiec != 0.0) {
            let wiek = teraz - jest.czas;
            if wiek < pamiec || (jest.wynik == Some(false) && jest.slad == slad && wiek < DZIERZAWA_WOLNA_S) {
                return Ok(jest.wynik);
            }
        }
    }
    let omp = z.program_omp()?;
    let wynik: Option<bool> = if let Some(omp) = omp {
        let argv: Vec<OsString> = vec![
            OsString::from(omp),
            OsString::from("session"),
            OsString::from("lease"),
            OsString::from("--json"),
            OsString::from("--"),
            OsString::from(&w.sesja),
        ];
        match uruchom_proces(&argv, false, Some(Duration::from_secs(15)), przerwanie) {
            Err(BladUruchomienia::Przerwanie(e)) => return Err(Blad::bez_sciezki(e)),
            Err(BladUruchomienia::Io(_)) => None,
            Ok(wynik_procesu) if wynik_procesu.timeout => None,
            Ok(wynik_procesu) if wynik_procesu.kod == 0 => {
                let stdout = String::from_utf8_lossy(&wynik_procesu.stdout);
                let tekst = if stdout.is_empty() { "{}" } else { stdout.as_ref() };
                match jarvo_fundament::json::loads(tekst) {
                    Ok(Value::Object(mapa)) => match mapa.get("held") {
                        Some(Value::Array(held)) => {
                            let mut jest = false;
                            for h in held {
                                if !prawdziwa(h) {
                                    continue;
                                }
                                let s = tekst_pythona(h);
                                if s.starts_with(&w.sesja) || w.sesja.starts_with(&s) {
                                    jest = true;
                                    break;
                                }
                            }
                            Some(jest)
                        }
                        Some(v) if !prawdziwa(v) => Some(false),
                        None => Some(false),
                        _ => None,
                    },
                    _ => None,
                }
            }
            Ok(_) => None,
        }
    } else {
        None
    };
    if pamiec != 0.0 {
        let mut mapa = DZIERZAWY.lock().unwrap_or_else(|e| e.into_inner());
        mapa.insert(
            w.sesja.clone(),
            WpisLease {
                czas: teraz,
                wynik,
                slad,
            },
        );
    }
    Ok(wynik)
}

/// Wczytanie `stan.json` wpisu; błąd albo wartość nie-słownik to `{}`.
pub fn czytaj_stan(w: &Wpis) -> Result<Value, Blad> {
    let p = skrzynka_path(w)?.join("stan.json");
    match wczytaj_json(&p)? {
        Some(v) if v.is_object() => Ok(v),
        _ => Ok(Value::Object(Map::new())),
    }
}

/// Zapis `stan.json` z scaleniem zmian.
pub fn zapisz_stan(w: &Wpis, zmiany: &Value, z: &dyn Wywolania) -> Result<Value, Blad> {
    let stan = z.czytaj_stan(w)?;
    let mut mapa = match stan {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if let Value::Object(zm) = zmiany {
        for (k, v) in zm {
            mapa.insert(k.clone(), v.clone());
        }
    }
    let wynik = Value::Object(mapa);
    let p = skrzynka_path(w)?.join("stan.json");
    z.zapisz_atomowo(&p, &wynik)?;
    Ok(wynik)
}

/// Zapis atomowy JSON (indent=1, ensure_ascii=False) przez plik tymczasowy o własnej nazwie: dwa zapisy naraz
/// w jednym procesie nie piszą do tego samego pliku.
pub fn zapisz_atomowo(plik: &Path, dane: &Value) -> Result<(), Blad> {
    if let Some(katalog) = plik.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    }
    let nazwa = plik.file_name().unwrap_or_default().to_string_lossy();
    let tmp = plik.with_file_name(format!(".{nazwa}.{}.tmp", token_hex(8)));
    let tekst = format!("{}\n", dumps(dane, false, false, Some(1)));
    let tekst = tekst_linii_platformy(&tekst);
    let mut opcje = OpenOptions::new();
    opcje.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opcje.mode(0o666);
    }
    let mut plik_tmp = opcje.open(&tmp).map_err(|e| Blad::systemu(e, &tmp))?;
    let wynik = plik_tmp.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki);
    drop(plik_tmp);
    let wynik = wynik.and_then(|()| zamien(&tmp, plik).map_err(|e| Blad::systemu2(e, &tmp, plik)));
    if wynik.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    wynik
}

/// Czy proces o tym PID-zie działa (Unix: kill 0; Windows: OpenProcess).
pub fn zyje(pid: &Value) -> bool {
    let Some(pid) = int_z_value(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    zyje_i64(pid)
}

fn zyje_i64(pid: i64) -> bool {
    #[cfg(unix)]
    {
        let Ok(p) = libc::pid_t::try_from(pid) else {
            return false;
        };
        // SAFETY: kill z sygnałem 0 tylko sprawdza istnienie procesu.
        unsafe { libc::kill(p, 0) == 0 }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        let Ok(pid) = u32::try_from(pid) else {
            return false;
        };
        // SAFETY: wywołanie API Windows z poprawnymi parametrami.
        let uchwyt: HANDLE = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if uchwyt.is_null() {
            return false;
        }
        let mut kod: u32 = 0;
        // SAFETY: uchwyt otwarty powyżej, wskaźnik na kod lokalny.
        let ok = unsafe { GetExitCodeProcess(uchwyt, &mut kod) } != 0;
        // SAFETY: uchwyt otwarty powyżej.
        unsafe { CloseHandle(uchwyt) };
        ok && kod == 259
    }
}

/// Linia w `<skrzynka>/sesja.log`.
pub fn log(w: &Wpis, tekst: &str) -> Result<(), Blad> {
    let p = skrzynka_path(w)?.join("sesja.log");
    let mut plik = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&p)
        .map_err(|e| Blad::systemu(e, &p))?;
    let linia = format!("{} {}\n", czas_lokalny_format("%Y-%m-%d %H:%M:%S"), tekst);
    let linia = tekst_linii_platformy(&linia);
    plik.write_all(linia.as_bytes()).map_err(|e| Blad::systemu(e, &p))
}

/// Nazwa sygnału do logu sesji, na każdym systemie ta sama: `nadawca_sygnalu` szuka jej po `SIG`.
fn nazwa_sygnalu(sig: i64) -> String {
    match sig {
        2 => "SIGINT".to_owned(),
        9 => "SIGKILL".to_owned(),
        15 => "SIGTERM".to_owned(),
        inny => format!("SIG{inny}"),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sygnal_z_nazwa(
    w: &Wpis,
    pid: &Value,
    sig: i64,
    nazwa: &str,
    kto: &str,
    dlaczego: &str,
    grupa: bool,
    wolajacy: &str,
    z: &dyn Wywolania,
) -> Result<bool, Blad> {
    let pid_tekst = tekst_pythona(pid);
    let linia = format!(
        "sygnał {nazwa} dla omp {pid_tekst} od {kto} (pid {}: {wolajacy}): {dlaczego}",
        std::process::id()
    );
    z.log(w, &linia)?;
    let Some(pid_int) = int_z_value(pid) else {
        return Ok(false);
    };
    #[cfg(unix)]
    {
        let Ok(pid_i) = libc_pid(pid_int) else {
            return Ok(false);
        };
        let pid_t: libc::pid_t = pid_i;
        if grupa {
            // SAFETY: getpgid sprawdza grupę procesu.
            let grupa_id = unsafe { libc::getpgid(pid_t) };
            if grupa_id == pid_t {
                // SAFETY: killpg z sygnałem.
                return Ok(unsafe { libc::killpg(pid_t, sig as libc::c_int) == 0 });
            }
            if grupa_id < 0 {
                return Ok(false);
            }
        }
        // SAFETY: kill z sygnałem.
        Ok(unsafe { libc::kill(pid_t, sig as libc::c_int) == 0 })
    }
    #[cfg(windows)]
    {
        let _ = grupa;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
        let Ok(pid_u32) = u32::try_from(pid_int) else {
            return Ok(false);
        };
        // SAFETY: wywołanie API Windows z poprawnymi parametrami.
        let uchwyt = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid_u32) };
        if uchwyt.is_null() {
            return Ok(false);
        }
        // SAFETY: uchwyt otwarty powyżej.
        let ok = unsafe { TerminateProcess(uchwyt, sig as u32) } != 0;
        // SAFETY: uchwyt otwarty powyżej.
        unsafe { CloseHandle(uchwyt) };
        Ok(ok)
    }
}

#[cfg(unix)]
fn libc_pid(pid: i64) -> Result<i32, ()> {
    i32::try_from(pid).map_err(|_| ())
}

/// Sygnał do procesu omp sesji wpisu.
pub fn sygnal(w: &Wpis, pid: &Value, sig: i64, kto: &str, dlaczego: &str, grupa: bool) -> Result<bool, Blad> {
    let nazwa = nazwa_sygnalu(sig);
    sygnal_z_nazwa(w, pid, sig, &nazwa, kto, dlaczego, grupa, "", &BrakZaleznosci)
}

/// Nazwa sygnału, którym skończył się proces (kod -N albo 128+N).
pub fn sygnal_konca(kod: Option<f64>) -> Option<String> {
    let kod = kod?;
    #[cfg(unix)]
    let sygnaly: &[(&str, f64)] = &[
        ("SIGTERM", libc::SIGTERM as f64),
        ("SIGKILL", libc::SIGKILL as f64),
        ("SIGINT", libc::SIGINT as f64),
        ("SIGHUP", libc::SIGHUP as f64),
        ("SIGQUIT", libc::SIGQUIT as f64),
    ];
    #[cfg(windows)]
    let sygnaly: &[(&str, f64)] = &[("SIGTERM", 15.0), ("SIGINT", 2.0)];
    for &(nazwa, s) in sygnaly {
        if kod == -s || kod == 128.0 + s {
            return Some(nazwa.to_owned());
        }
    }
    None
}

/// Kto według sesja.log wysłał sygnał procesowi omp pid od chwili od.
pub fn nadawca_sygnalu(w: &Wpis, pid: i64, od: f64) -> Result<Option<String>, Blad> {
    let p = skrzynka_path(w)?.join("sesja.log");
    let mut plik = match File::open(&p) {
        Ok(f) => f,
        Err(_) => return Ok(None),
    };
    let Ok(koniec) = plik.seek(SeekFrom::End(0)) else {
        return Ok(None);
    };
    let start = koniec.saturating_sub(256 * 1024);
    if plik.seek(SeekFrom::Start(start)).is_err() {
        return Ok(None);
    }
    let mut dane = Vec::new();
    if plik.read_to_end(&mut dane).is_err() {
        return Ok(None);
    }
    let tekst = String::from_utf8_lossy(&dane);
    let mut wynik = None;
    let szukany = format!("{pid} od ");
    for linia in tekst.split('\n') {
        let Some((data, reszta)) = linia.split_at_checked(19) else {
            continue;
        };
        let Some(czas) = czas_z_napisu(data) else {
            continue;
        };
        let Some(po_sygnal) = reszta.strip_prefix(" sygnał ") else {
            continue;
        };
        let Some((nazwa, reszta2)) = po_sygnal.split_once(" dla omp ") else {
            continue;
        };
        if !nazwa.starts_with("SIG") || nazwa.len() <= 3 || !nazwa[3..].chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            continue;
        }
        let Some(reszta3) = reszta2.strip_prefix(&szukany) else {
            continue;
        };
        if czas >= od.trunc() {
            wynik = Some(format!("{nazwa} od {reszta3}"));
        }
    }
    Ok(wynik)
}

/// Pliki `*.json` w `nowe/`.
pub fn czekajace(w: &Wpis) -> Result<Vec<PathBuf>, Blad> {
    if w.skrzynka.is_none() {
        return Ok(Vec::new());
    }
    let nowe = katalog_skrzynki(w, "nowe")?;
    if !is_dir(&nowe) {
        return Ok(Vec::new());
    }
    pliki_json(&nowe)
}

/// Plik sesji `*.jsonl` wpisu.
pub fn plik_sesji(w: &Wpis) -> Result<Option<PathBuf>, Blad> {
    let Some(sesje) = w.sesje.as_ref() else {
        return Ok(None);
    };
    if w.sesja.is_empty() {
        return Ok(None);
    }
    let Ok(wpisy) = fs::read_dir(sesje) else {
        return Ok(None);
    };
    let mut pliki: Vec<PathBuf> = Vec::new();
    for wpis in wpisy.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if nazwa.ends_with(".jsonl") && (nazwa.contains(&format!("_{}", w.sesja)) || nazwa.contains(&w.sesja)) {
            pliki.push(wpis.path());
        }
    }
    let mut z_podkresnikiem: Vec<PathBuf> = pliki
        .iter()
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().contains(&format!("_{}", w.sesja)))
                .unwrap_or(false)
        })
        .cloned()
        .collect();
    let mut wybrane = if !z_podkresnikiem.is_empty() {
        z_podkresnikiem.sort_by_key(|p| path_string(p));
        z_podkresnikiem
    } else {
        pliki.sort_by_key(|p| path_string(p));
        pliki
    };
    Ok(wybrane.pop())
}

/// Sekundy od ostatniego zapisu pliku sesji; bez pliku nieskończoność.
pub fn ostatni_ruch_s(w: &Wpis, z: &dyn Wywolania) -> Result<f64, Blad> {
    let plik = z.plik_sesji(w)?;
    let Some(plik) = plik else {
        return Ok(f64::INFINITY);
    };
    match fs::metadata(&plik) {
        Ok(meta) => match mtime_float(&meta) {
            Some(m) => Ok(teraz_epoch() - m),
            None => Ok(f64::INFINITY),
        },
        Err(_) => Ok(f64::INFINITY),
    }
}

/// `_rodzic(pid)`.
pub(crate) fn rodzic_procesu(pid: i64) -> i64 {
    let Ok(dane) = fs::read(format!("/proc/{pid}/stat")) else {
        return 0;
    };
    let tekst = String::from_utf8_lossy(&dane);
    let Some(i) = tekst.rfind(')') else {
        return 0;
    };
    let reszta = tekst.get(i + 2..).unwrap_or("");
    let Some(czesc) = reszta.split_whitespace().nth(1) else {
        return 0;
    };
    czesc.parse::<i64>().unwrap_or(0)
}

/// Terminal sesji siedzi w tmux bez podłączonego ekranu.
pub fn terminal_w_tle(pid: &Value, przerwanie: Przerwanie<'_>) -> Result<bool, Blad> {
    let dom = system::dom()?;
    let zapas = dom.join(".local").join("bin").join("tmux");
    let tmux = system::ktory(OsStr::new("tmux"), None).or_else(|| is_file(&zapas).then(|| zapas.into_os_string()));
    let Some(tmux) = tmux else {
        return Ok(false);
    };
    if !prawdziwa(pid) {
        return Ok(false);
    }
    let argv: Vec<OsString> = vec![
        tmux,
        OsString::from("list-panes"),
        OsString::from("-a"),
        OsString::from("-F"),
        OsString::from("#{pane_pid} #{session_attached}"),
    ];
    let wynik = match uruchom_proces(&argv, false, Some(Duration::from_secs(2)), przerwanie) {
        Ok(w) if !w.timeout => w,
        Ok(_) => return Ok(false),
        Err(BladUruchomienia::Io(_)) => return Ok(false),
        Err(BladUruchomienia::Przerwanie(e)) => return Err(Blad::bez_sciezki(e)),
    };
    let tekst = String::from_utf8_lossy(&wynik.stdout);
    let mut panele: HashMap<i64, i64> = HashMap::new();
    for linia in tekst.lines() {
        let a: Vec<&str> = system::py_split(linia).collect();
        if a.len() == 2
            && !a[0].is_empty()
            && !a[1].is_empty()
            && a[0].chars().all(|c| c.is_ascii_digit())
            && a[1].chars().all(|c| c.is_ascii_digit())
            && let (Ok(k), Ok(v)) = (a[0].parse::<i64>(), a[1].parse::<i64>())
        {
            panele.insert(k, v);
        }
    }
    let Some(mut p) = int_z_value(pid) else {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "invalid literal for int()"));
    };
    for _ in 0..8 {
        if let Some(v) = panele.get(&p) {
            return Ok(*v == 0);
        }
        p = rodzic_procesu(p);
        if p <= 1 {
            break;
        }
    }
    Ok(false)
}

/// `_wybor_skrzynki(w)`.
pub(crate) fn wybor_skrzynki(w: &Wpis) -> Result<Value, Blad> {
    let Some(skrzynka) = &w.skrzynka else {
        return Ok(Value::Object(Map::new()));
    };
    let p = skrzynka.join(PLIK_MODELU);
    match wczytaj_json(&p)? {
        Some(v) if v.is_object() => Ok(v),
        _ => Ok(Value::Object(Map::new())),
    }
}

/// `_zapisz_wybor(w, d)`.
pub(crate) fn zapisz_wybor(w: &Wpis, d: &Value, z: &dyn Wywolania) -> Result<(), Blad> {
    let Some(skrzynka) = &w.skrzynka else {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "wpis bez skrzynki"));
    };
    let plik = skrzynka.join(PLIK_MODELU);
    let mut mapa = Map::new();
    if let Value::Object(obj) = d {
        for (k, v) in obj {
            let puste = matches!(v, Value::Null) || matches!(v, Value::String(s) if s.is_empty());
            if !puste {
                mapa.insert(k.clone(), v.clone());
            }
        }
    }
    if mapa.is_empty() {
        unlink_brak(&plik)?;
    } else {
        z.zapisz_atomowo(&plik, &Value::Object(mapa))?;
    }
    Ok(())
}

/// Model wybrany w panelu (`<skrzynka>/model.json`).
pub fn model_skrzynki(w: &Wpis) -> Result<String, Blad> {
    let d = wybor_skrzynki(w)?;
    let Some(mapa) = d.as_object() else {
        return Ok(String::new());
    };
    Ok(match mapa.get("model") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    })
}

/// Model rozmowy z sesją: wybór z panelu, a bez niego model z licznika sesji. To samo widać pod rozmową i na osi floty.
pub fn model_rozmowy(w: &Wpis, licznik: impl FnOnce() -> Value) -> String {
    let wybor = model_skrzynki(w).unwrap_or_default();
    if !wybor.is_empty() {
        return wybor;
    }
    licznik()["model"].as_str().unwrap_or_default().to_owned()
}

/// Odczyt i zapis `model.json` idą razem: wybór modelu i poziomu myślenia naraz nie gubią się nawzajem. Pisze go
/// tylko panel, więc wystarcza blokada w procesie.
static ZMIANA_WYBORU: Mutex<()> = Mutex::new(());

/// Zapis modelu skrzynki i budzik przy aktywnym limicie.
pub fn ustaw_model_skrzynki(w: &Wpis, model: &str, z: &dyn Wywolania) -> Result<(), Blad> {
    {
        let _zmiana = ZMIANA_WYBORU.lock().unwrap_or_else(|e| e.into_inner());
        let mut d = wybor_skrzynki(w)?;
        if let Value::Object(ref mut mapa) = d {
            mapa.insert("model".to_owned(), Value::String(model.to_owned()));
        }
        zapisz_wybor(w, &d, z)?;
    }
    let stan = z.czytaj_stan(w)?;
    if stan.get("limit").is_some_and(|v| v.is_object()) && w.skrzynka.is_some() {
        katalogi_wpisu(w)?;
        z.obudz(w)?;
    }
    Ok(())
}

/// {myslenie, fast} z model.json.
pub fn opcje_skrzynki(w: &Wpis) -> Result<Value, Blad> {
    let d = wybor_skrzynki(w)?;
    let mapa = d.as_object();
    let m = match mapa.and_then(|m| m.get("myslenie")) {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let f = mapa.and_then(|m| m.get("fast"));
    let mut wynik = Map::new();
    wynik.insert(
        "myslenie".to_owned(),
        Value::String(if MYSLENIE.contains(&m.as_str()) {
            m
        } else {
            String::new()
        }),
    );
    wynik.insert(
        "fast".to_owned(),
        match f {
            Some(Value::Bool(b)) => Value::Bool(*b),
            _ => Value::Null,
        },
    );
    Ok(Value::Object(wynik))
}

/// Zapis wyboru myslenie/fast.
pub fn ustaw_opcje_skrzynki(w: &Wpis, zmiany: &Value, z: &dyn Wywolania) -> Result<Value, Blad> {
    let _zmiana = ZMIANA_WYBORU.lock().unwrap_or_else(|e| e.into_inner());
    let mut d = wybor_skrzynki(w)?;
    let Some(zm_map) = zmiany.as_object() else {
        return opcje_skrzynki(w);
    };
    let Value::Object(mapa) = &mut d else {
        return opcje_skrzynki(w);
    };
    if let Some(v) = zm_map.get("myslenie") {
        let m = match v {
            x if prawdziwa(x) => tekst_pythona(x),
            _ => String::new(),
        };
        if !m.is_empty() && !MYSLENIE.contains(&m.as_str()) {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("nieznany poziom myślenia: {m}"),
            ));
        }
        mapa.insert("myslenie".to_owned(), Value::String(m));
    }
    if let Some(v) = zm_map.get("fast") {
        let f = match v {
            Value::Bool(b) => Value::Bool(*b),
            _ => Value::Null,
        };
        mapa.insert("fast".to_owned(), f);
    }
    zapisz_wybor(w, &d, z)?;
    z.opcje_skrzynki(w)
}

/// Poziom myslenia z argumentów omp.
pub fn myslenie_z_argumentow(arg: &[String]) -> String {
    for (i, a) in arg.iter().enumerate() {
        if a == "--thinking" && i + 1 < arg.len() {
            return arg[i + 1].clone();
        }
        if let Some(reszta) = a.strip_prefix("--thinking=") {
            return reszta.to_owned();
        }
    }
    String::new()
}

/// Argumenty tury skrzynki z modelem z panelu.
pub fn argumenty_tury(w: &Wpis, z: &dyn Wywolania) -> Result<Vec<String>, Blad> {
    let model = z.model_skrzynki(w)?;
    if model.is_empty() {
        return Ok(w.omp_arg.clone());
    }
    let mut out = Vec::new();
    let mut pomin = false;
    for a in &w.omp_arg {
        if pomin {
            pomin = false;
        } else if a == "--model" {
            pomin = true;
        } else if !a.starts_with("--model=") {
            out.push(a.clone());
        }
    }
    out.push("--model".to_owned());
    out.push(model);
    Ok(out)
}

pub(crate) fn podsumowanie_puste() -> Value {
    let mut m = Map::new();
    m.insert("model".to_owned(), Value::String(String::new()));
    m.insert("dostawca".to_owned(), Value::String(String::new()));
    m.insert("odpowiedzi".to_owned(), Value::from(0));
    m.insert("wejscie".to_owned(), Value::from(0));
    m.insert("wyjscie".to_owned(), Value::from(0));
    m.insert("cache_odczyt".to_owned(), Value::from(0));
    m.insert("cache_zapis".to_owned(), Value::from(0));
    m.insert("koszt".to_owned(), Value::from(0.0));
    m.insert("kontekst".to_owned(), Value::from(0));
    m.insert("myslenie_sesji".to_owned(), Value::String(String::new()));
    m.insert("myslenie_czas".to_owned(), Value::from(0.0));
    m.insert("fast_sesji".to_owned(), Value::Null);
    m.insert("fast_czas".to_owned(), Value::from(0.0));
    m.insert("kompresja".to_owned(), Value::Null);
    Value::Object(m)
}

pub(crate) fn licznik_pusty() -> Value {
    let mut m = Map::new();
    m.insert("model".to_owned(), Value::String(String::new()));
    m.insert("kontekst".to_owned(), Value::from(0));
    m.insert("okno".to_owned(), Value::from(0));
    m.insert("procent".to_owned(), Value::from(0.0));
    m.insert("wejscie".to_owned(), Value::from(0));
    m.insert("wyjscie".to_owned(), Value::from(0));
    m.insert("cache_odczyt".to_owned(), Value::from(0));
    m.insert("cache_zapis".to_owned(), Value::from(0));
    m.insert("koszt".to_owned(), Value::from(0.0));
    m.insert("koszt_dzis".to_owned(), Value::from(0.0));
    m.insert("czas".to_owned(), Value::Null);
    m.insert("myslenie".to_owned(), Value::String(String::new()));
    m.insert("fast".to_owned(), Value::Null);
    m.insert("kompresja".to_owned(), Value::Null);
    Value::Object(m)
}

pub(crate) fn epoka(kiedy: &str) -> f64 {
    iso_epoch(kiedy).unwrap_or(0.0)
}

pub(crate) fn liczba_json(u: &Value, k: &str) -> i64 {
    let Some(v) = u.get(k) else {
        return 0;
    };
    match v {
        Value::Bool(_) | Value::Null | Value::String(_) | Value::Array(_) | Value::Object(_) => 0,
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).unwrap_or(i64::MAX)
            } else {
                n.as_f64().map(|f| f as i64).unwrap_or(0)
            }
        }
    }
}

#[derive(Debug, Clone)]
struct WynikSesji {
    model: String,
    dostawca: String,
    odpowiedzi: i64,
    wejscie: i64,
    wyjscie: i64,
    cache_odczyt: i64,
    cache_zapis: i64,
    koszt: f64,
    kontekst: i64,
    myslenie_sesji: String,
    myslenie_czas: f64,
    fast_sesji: Option<bool>,
    fast_czas: f64,
    kompresja: Option<Value>,
}

impl WynikSesji {
    fn puste() -> Self {
        WynikSesji {
            model: String::new(),
            dostawca: String::new(),
            odpowiedzi: 0,
            wejscie: 0,
            wyjscie: 0,
            cache_odczyt: 0,
            cache_zapis: 0,
            koszt: 0.0,
            kontekst: 0,
            myslenie_sesji: String::new(),
            myslenie_czas: 0.0,
            fast_sesji: None,
            fast_czas: 0.0,
            kompresja: None,
        }
    }

    fn do_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("model".to_owned(), Value::String(self.model.clone()));
        m.insert("dostawca".to_owned(), Value::String(self.dostawca.clone()));
        m.insert("odpowiedzi".to_owned(), Value::from(self.odpowiedzi));
        m.insert("wejscie".to_owned(), Value::from(self.wejscie));
        m.insert("wyjscie".to_owned(), Value::from(self.wyjscie));
        m.insert("cache_odczyt".to_owned(), Value::from(self.cache_odczyt));
        m.insert("cache_zapis".to_owned(), Value::from(self.cache_zapis));
        m.insert("koszt".to_owned(), Value::from(self.koszt));
        m.insert("kontekst".to_owned(), Value::from(self.kontekst));
        m.insert("myslenie_sesji".to_owned(), Value::String(self.myslenie_sesji.clone()));
        m.insert("myslenie_czas".to_owned(), Value::from(self.myslenie_czas));
        m.insert(
            "fast_sesji".to_owned(),
            self.fast_sesji.map(Value::Bool).unwrap_or(Value::Null),
        );
        m.insert("fast_czas".to_owned(), Value::from(self.fast_czas));
        m.insert("kompresja".to_owned(), self.kompresja.clone().unwrap_or(Value::Null));
        Value::Object(m)
    }
}

#[derive(Debug, Clone)]
struct StanSesji {
    ino: u64,
    od: u64,
    wynik: WynikSesji,
    dni: HashMap<String, f64>,
    /// Drzewo wpisów (sesja ma ich setki tysięcy): same skróty id.
    wezly: HashMap<IdWezla, Wezel>,
    kompresje: HashMap<IdWezla, Value>,
    lisc: Option<IdWezla>,
    lisc_policzony: Option<IdWezla>,
    wpis: Option<IdWezla>,
}

/// Skrót id wpisu.
type IdWezla = NonZeroU64;

#[derive(Debug, Clone, Copy, Default)]
struct Wezel {
    rodzic: Option<IdWezla>,
    /// Kontekst po odpowiedzi albo kompresji w tym wpisie; 0: wpis go nie podaje.
    kontekst: i64,
}

fn id_wezla(id: &str) -> IdWezla {
    let mut h = DefaultHasher::new();
    id.hash(&mut h);
    NonZeroU64::new(h.finish()).unwrap_or(NonZeroU64::MIN)
}

impl StanSesji {
    fn nowy(ino: u64) -> Self {
        StanSesji {
            ino,
            od: 0,
            wynik: WynikSesji::puste(),
            dni: HashMap::new(),
            wezly: HashMap::new(),
            kompresje: HashMap::new(),
            lisc: None,
            lisc_policzony: None,
            wpis: None,
        }
    }
}

static PODSUMOWANIA: LazyLock<Mutex<HashMap<String, StanSesji>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn wpis_drzewa(s: &mut StanSesji, linia: &[u8]) -> Option<IdWezla> {
    let (i, rodzic) = if let Some((id, par)) = parsuj_glowe(linia) {
        (id, par)
    } else if linia.starts_with(b"{") && !linia.starts_with(br#"{"type":"message""#) {
        let v: Value = jarvo_fundament::json::z_bajtow(linia).ok()?;
        let mapa = v.as_object()?;
        let id = mapa.get("id").and_then(Value::as_str)?;
        let rodzic = mapa.get("parentId").and_then(Value::as_str).map(str::to_owned);
        (id.to_owned(), rodzic)
    } else {
        return None;
    };
    let i = id_wezla(&i);
    s.wezly.entry(i).or_default().rodzic = rodzic.as_deref().map(id_wezla);
    s.lisc = Some(i);
    Some(i)
}

fn zmiana(s: &mut StanSesji, linia: &[u8]) {
    let Ok(Value::Object(e)) = jarvo_fundament::json::z_bajtow(linia) else {
        return;
    };
    let typ = e.get("type").and_then(Value::as_str);
    let czas = match e.get("timestamp") {
        Some(v) => epoka(&tekst_pythona(v)),
        None => epoka("None"),
    };
    match typ {
        Some("compaction") => {
            let po = liczba_json(&Value::Object(e.clone()), "tokensAfter");
            let przed = liczba_json(&Value::Object(e.clone()), "tokensBefore");
            if po != 0 {
                s.wynik.kontekst = po;
            }
            let mut k = Map::new();
            k.insert("przed".to_owned(), Value::from(przed));
            k.insert("po".to_owned(), Value::from(po));
            k.insert("czas".to_owned(), Value::from(czas));
            let kompresja = Value::Object(k);
            s.wynik.kompresja = Some(kompresja.clone());
            if let Some(wpis) = s.wpis {
                s.wezly.entry(wpis).or_default().kontekst = po;
                s.kompresje.insert(wpis, kompresja);
            }
        }
        Some("thinking_level_change") => {
            let poziom = str_or_empty(e.get("thinkingLevel"));
            if MYSLENIE.contains(&poziom.as_str()) {
                s.wynik.myslenie_sesji = poziom;
                s.wynik.myslenie_czas = czas;
            }
        }
        Some("service_tier_change") => {
            s.wynik.fast_sesji = Some(e.get("serviceTier").and_then(Value::as_str) == Some("priority"));
            s.wynik.fast_czas = czas;
        }
        Some("model_change") => {
            if let Some(model) = e.get("model").filter(|v| prawdziwa(v)) {
                s.wynik.model = tekst_pythona(model);
                s.wynik.dostawca = String::new();
            }
        }
        _ => {}
    }
}

fn na_galezi(s: &mut StanSesji) {
    let Some(lisc) = s.lisc else {
        return;
    };
    if s.lisc_policzony == Some(lisc) {
        return;
    }
    let mut kontekst = 0i64;
    let mut kompresja: Option<&Value> = None;
    let mut i = Some(lisc);
    let mut korzen = false;
    // rodzic nie zapętli przejścia na dłużej niż liczba wpisów
    for _ in 0..=s.wezly.len() {
        let Some(obecny) = i.filter(|_| kontekst == 0 || kompresja.is_none()) else {
            break;
        };
        let wezel = s.wezly.get(&obecny);
        if kontekst == 0 {
            kontekst = wezel.map_or(0, |w| w.kontekst);
        }
        kompresja = kompresja.or_else(|| s.kompresje.get(&obecny));
        i = wezel.and_then(|w| w.rodzic);
        korzen = wezel.is_some() && i.is_none();
    }
    if kontekst != 0 {
        s.wynik.kontekst = kontekst;
    }
    if kompresja.is_some() || korzen {
        s.wynik.kompresja = kompresja.cloned();
    }
    s.lisc_policzony = Some(lisc);
}

fn dolicz_usage(s: &mut StanSesji, u: &Value, model: &str, dostawca: &str, kiedy: &str) {
    let koszt = match u.get("cost").and_then(Value::as_object).and_then(|c| c.get("total")) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        _ => 0.0,
    };
    let kontekst = liczba_json(u, "input") + liczba_json(u, "cacheRead") + liczba_json(u, "cacheWrite");
    {
        let w = &mut s.wynik;
        w.odpowiedzi += 1;
        w.wejscie += liczba_json(u, "input");
        w.wyjscie += liczba_json(u, "output");
        w.cache_odczyt += liczba_json(u, "cacheRead");
        w.cache_zapis += liczba_json(u, "cacheWrite");
        w.koszt += koszt;
        if kontekst != 0 {
            w.kontekst = kontekst;
        }
        w.model = model.to_owned();
        w.dostawca = dostawca.to_owned();
    }
    if let Some(wpis) = s.wpis.filter(|_| kontekst != 0) {
        s.wezly.entry(wpis).or_default().kontekst = kontekst;
        s.kompresje.remove(&wpis);
    }
    if !kiedy.is_empty() && koszt != 0.0 {
        let Some(dzien) = iso_local_date(kiedy) else {
            return;
        };
        *s.dni.entry(dzien).or_insert(0.0) += koszt;
    }
}

fn dolicz(s: &mut StanSesji, linia: &[u8]) {
    let wpis = wpis_drzewa(s, linia);
    s.wpis = wpis;
    if ZMIANY.iter().any(|p| linia.starts_with(p)) {
        zmiana(s, linia);
        return;
    }
    if linia.starts_with(br#"{"type": "message""#) {
        let Ok(Value::Object(e)) = jarvo_fundament::json::z_bajtow(linia) else {
            return;
        };
        let Some(Value::Object(m)) = e.get("message") else {
            return;
        };
        let rola_asystent = m.get("role").and_then(Value::as_str) == Some("assistant");
        if let Some(Value::Object(u)) = m.get("usage").filter(|_| rola_asystent) {
            dolicz_usage(
                s,
                &Value::Object(u.clone()),
                &str_or_empty(m.get("model")),
                &str_or_empty(m.get("provider")),
                &str_or_empty(e.get("timestamp")),
            );
        }
        return;
    }
    if !linia.starts_with(br#"{"type":"message""#) {
        return;
    }
    let Some(i) = rfind_slice(linia, b"\"usage\":{") else {
        return;
    };
    let wzor = b"\"role\":\"assistant\"";
    let Some(r) = linia.windows(wzor.len()).position(|w| w == wzor) else {
        return;
    };
    if r > i {
        return;
    }
    let tekst = String::from_utf8_lossy(&linia[i + 8..]);
    let mut iter = serde_json::Deserializer::from_str(&tekst).into_iter::<Value>();
    let Some(Ok(u)) = iter.next() else {
        return;
    };
    if !u.is_object() {
        return;
    }
    let koniec_szukania = linia.len().min(200);
    let timestamp_wzor = b"\"timestamp\":\"";
    let t = linia[..koniec_szukania]
        .windows(timestamp_wzor.len())
        .position(|w| w == timestamp_wzor);
    let kiedy = match t {
        Some(t) if t > 0 => {
            let start = (t + 13).min(linia.len());
            let koniec = linia[start..]
                .iter()
                .position(|&b| b == b'"')
                .map(|i| start + i)
                .unwrap_or(linia.len());
            dekoduj_ascii_replace(&linia[start..koniec])
        }
        _ => String::new(),
    };
    let model = napis_po(linia, b"\"model\":\"", i);
    let provider = napis_po(linia, b"\"provider\":\"", i);
    dolicz_usage(s, &u, &model, &provider, &kiedy);
}

/// Model ostatniej odpowiedzi i zużycie sesji z pliku *.jsonl (przyrostowo).
pub fn podsumowanie_sesji(w: &Wpis, z: &dyn Wywolania) -> Result<Value, Blad> {
    podsumowanie_od(w, z, None)
}

fn podsumowanie_od(w: &Wpis, z: &dyn Wywolania, od: Option<f64>) -> Result<Value, Blad> {
    let plik = z.plik_sesji(w)?;
    let Some(plik) = plik else {
        let mut v = podsumowanie_puste();
        if let Value::Object(ref mut m) = v {
            m.insert("koszt_dzis".to_owned(), Value::from(0.0));
        }
        return Ok(v);
    };
    let klucz = path_string(&plik);
    let mut mapa = PODSUMOWANIA.lock().unwrap_or_else(|e| e.into_inner());
    let (_, ino, rozmiar) = match system::stat_pliku(&plik) {
        Ok(m) => m,
        Err(_) => {
            let mut v = podsumowanie_puste();
            if let Value::Object(ref mut m) = v {
                m.insert("koszt_dzis".to_owned(), Value::from(0.0));
            }
            return Ok(v);
        }
    };
    let mut s = match mapa.remove(&klucz) {
        Some(istniejacy) if istniejacy.ino == ino && rozmiar >= istniejacy.od => istniejacy,
        _ => StanSesji::nowy(ino),
    };
    if rozmiar > s.od {
        let wynik = (|| -> Result<(), Blad> {
            let mut plik_otwarty = File::open(&plik).map_err(|e| Blad::systemu(e, &plik))?;
            plik_otwarty
                .seek(SeekFrom::Start(s.od))
                .map_err(|e| Blad::systemu(e, &plik))?;
            let mut czytnik = BufReader::with_capacity(256 * 1024, plik_otwarty);
            let mut linia: Vec<u8> = Vec::new();
            loop {
                linia.clear();
                let n = czytnik
                    .read_until(b'\n', &mut linia)
                    .map_err(|e| Blad::systemu(e, &plik))?;
                // linia bez końca: omp jeszcze ją pisze
                let Some(cala) = linia.strip_suffix(b"\n") else {
                    break;
                };
                dolicz(&mut s, cala);
                s.od += n as u64;
            }
            Ok(())
        })();
        if wynik.is_err() {
            let mut v = podsumowanie_puste();
            if let Value::Object(ref mut m) = v {
                m.insert("koszt_dzis".to_owned(), Value::from(0.0));
            }
            return Ok(v);
        }
    }
    na_galezi(&mut s);
    let dzis = Local::now().format("%Y-%m-%d").to_string();
    let koszt_dzis = s.dni.get(&dzis).copied().unwrap_or(0.0);
    let mut wynik = s.wynik.do_value();
    // Po restarcie na gałęzi może już być kilka kompresji. Komendę spełniła pierwsza po jej złożeniu.
    if let Some(od) = od
        && wynik["kompresja"]["czas"].as_f64().is_some_and(|t| t > od)
    {
        let mut i = s.lisc;
        for _ in 0..s.wezly.len() {
            let Some(id) = i else { break };
            if let Some(k) = s.kompresje.get(&id) {
                if k["czas"].as_f64().is_none_or(|t| t <= od) {
                    break;
                }
                wynik["kompresja"] = k.clone();
            }
            i = s.wezly.get(&id).and_then(|w| w.rodzic);
        }
    }
    mapa.insert(klucz, s);
    if let Value::Object(ref mut m) = wynik {
        m.insert("koszt_dzis".to_owned(), Value::from(koszt_dzis));
    }
    Ok(wynik)
}

/// Wartość ZMIENNA_SKRZYNKI procesu (Linux: /proc/<pid>/environ); bez /proc pusty tekst.
pub(crate) fn znak_skrzynki(pid: Option<i64>) -> String {
    let Some(pid) = pid else {
        return String::new();
    };
    let Ok(dane) = fs::read(format!("/proc/{pid}/environ")) else {
        return String::new();
    };
    let prefiks = format!("{ZMIENNA_SKRZYNKI}=");
    for z in dane.split(|&b| b == 0) {
        if let Some(reszta) = z.strip_prefix(prefiks.as_bytes()) {
            return String::from_utf8_lossy(reszta).into_owned();
        }
    }
    String::new()
}

/// {silnik, sesja_obca, omp_wie_do} z silnik.json.
pub fn silnik_skrzynki(w: &Wpis) -> Result<Value, Blad> {
    let mut wynik = Map::new();
    wynik.insert("silnik".to_owned(), Value::String("omp".to_owned()));
    wynik.insert("sesja_obca".to_owned(), Value::String(String::new()));
    wynik.insert("omp_wie_do".to_owned(), Value::from(0));
    let Some(skrzynka) = &w.skrzynka else {
        return Ok(Value::Object(wynik));
    };
    let p = skrzynka.join(PLIK_SILNIKA);
    let Some(Value::Object(d)) = wczytaj_json(&p)? else {
        return Ok(Value::Object(wynik));
    };
    if let Some(s) = d.get("silnik").and_then(Value::as_str).filter(|s| SILNIKI.contains(s)) {
        wynik.insert("silnik".to_owned(), Value::String(s.to_owned()));
    }
    wynik.insert(
        "sesja_obca".to_owned(),
        Value::String(str_or_empty(d.get("sesja_obca"))),
    );
    if let Some(i) = d
        .get("omp_wie_do")
        .filter(|v| !matches!(**v, Value::Bool(_)))
        .and_then(Value::as_i64)
    {
        wynik.insert("omp_wie_do".to_owned(), Value::from(i.max(0)));
    }
    Ok(Value::Object(wynik))
}

/// Zapis silnik.json z scaleniem zmian.
pub fn zapisz_silnik(w: &Wpis, zmiany: &Value, z: &dyn Wywolania) -> Result<Value, Blad> {
    let stan = z.silnik_skrzynki(w)?;
    let mut mapa = match stan {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if let Value::Object(zm) = zmiany {
        for (k, v) in zm {
            mapa.insert(k.clone(), v.clone());
        }
    }
    let wynik = Value::Object(mapa);
    let p = skrzynka_path(w)?.join(PLIK_SILNIKA);
    z.zapisz_atomowo(&p, &wynik)?;
    Ok(wynik)
}

/// Silnik następnych tur skrzynki.
pub fn ustaw_silnik(w: &Wpis, nazwa: &str, z: &dyn Wywolania) -> Result<Value, Blad> {
    let n = system::py_strip(nazwa).to_lowercase();
    if !SILNIKI.contains(&n.as_str()) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "nieznany silnik: {} (znane: {})",
                if n.is_empty() { "?" } else { &n },
                SILNIKI.join(", ")
            ),
        ));
    }
    if !w.blad.is_empty() || w.skrzynka.is_none() {
        let tekst = if !w.blad.is_empty() {
            w.blad.clone()
        } else {
            "wpis bez skrzynki".to_owned()
        };
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, tekst));
    }
    let s = z.silnik_skrzynki(w)?;
    if s.get("silnik").and_then(Value::as_str) == Some(n.as_str()) {
        return Ok(s);
    }
    let mut zm = Map::new();
    zm.insert("silnik".to_owned(), Value::String(n));
    zm.insert("sesja_obca".to_owned(), Value::String(String::new()));
    z.zapisz_silnik(w, &Value::Object(zm))
}

/// Wpisy z obce.jsonl w kolejności zapisu.
pub fn obce_tury(w: &Wpis) -> Result<Vec<Value>, Blad> {
    let Some(skrzynka) = &w.skrzynka else {
        return Ok(Vec::new());
    };
    let p = skrzynka.join(PLIK_OBCYCH);
    let tekst = match wczytaj_tekst(&p) {
        Ok(t) => t,
        Err(Blad::System { .. }) => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut wynik = Vec::new();
    for linia in linie(&tekst) {
        if let Ok(Value::Object(d)) = jarvo_fundament::json::loads(linia) {
            wynik.push(Value::Object(d));
        }
    }
    Ok(wynik)
}

/// Konfiguracja silnika wpisu.
pub fn konfig_silnika(w: &Wpis, nazwa: &str) -> Value {
    match w.silniki.get(nazwa) {
        Some(v) if v.is_object() => v.clone(),
        _ => Value::Object(Map::new()),
    }
}

/// rpc ze stanu, gdy żyją i skrzynka, i jej proces omp.
pub fn proces_skrzynki(w: &Wpis, s: Option<&Value>, z: &dyn Wywolania) -> Result<Option<Value>, Blad> {
    let stan = match s {
        Some(v) => v.clone(),
        None => z.czytaj_stan(w)?,
    };
    let Some(r) = stan.get("rpc") else {
        return Ok(None);
    };
    let Some(mapa) = r.as_object() else {
        return Ok(None);
    };
    let null = Value::Null;
    let skrzynka_pid = mapa.get("skrzynka").unwrap_or(&null);
    let pid = mapa.get("pid").unwrap_or(&null);
    if z.zyje(skrzynka_pid) && z.zyje(pid) {
        Ok(Some(r.clone()))
    } else {
        Ok(None)
    }
}

pub(crate) fn bez_tury(nowe_len: usize, wynik: &Value) -> &'static str {
    if nowe_len == 0 {
        return "wolny";
    }
    let najstarsza = wynik.get("najstarsza_s").and_then(float_z_value).unwrap_or(0.0);
    if najstarsza < START_S { "pracuje" } else { "kolejka" }
}

/// Stan rozmówcy dla odznak.
pub fn stan(w: &Wpis, teraz_monotonic: f64, przerwanie: Przerwanie<'_>, z: &dyn Wywolania) -> Result<Value, Blad> {
    let mut wynik = Map::new();
    wynik.insert("klucz".to_owned(), Value::String(w.klucz.clone()));
    wynik.insert("stan".to_owned(), Value::String("offline".to_owned()));
    wynik.insert("czeka".to_owned(), Value::from(0));
    wynik.insert("najstarsza_s".to_owned(), Value::from(0));
    wynik.insert("tura".to_owned(), Value::Null);
    wynik.insert("terminal_od".to_owned(), Value::Null);
    wynik.insert("proces_od".to_owned(), Value::Null);
    wynik.insert(
        "powod".to_owned(),
        if w.blad.is_empty() {
            Value::Null
        } else {
            Value::String(w.blad.clone())
        },
    );
    if !w.blad.is_empty() {
        return Ok(Value::Object(wynik));
    }
    if !cfg!(unix) {
        wynik.insert(
            "powod".to_owned(),
            Value::String("blokada plików tylko na Linuksie i macOS".to_owned()),
        );
        return Ok(Value::Object(wynik));
    }
    if z.program_omp()?.is_none() {
        wynik.insert("powod".to_owned(), Value::String("brak programu omp".to_owned()));
        return Ok(Value::Object(wynik));
    }
    let nowe = z.czekajace(w)?;
    wynik.insert("czeka".to_owned(), Value::from(nowe.len() as i64));
    if let Some(mtime) = nowe
        .first()
        .and_then(|p| fs::metadata(p).ok())
        .and_then(|m| mtime_float(&m))
    {
        let wiek = round_ties(teraz_epoch() - mtime);
        wynik.insert("najstarsza_s".to_owned(), Value::from(wiek as i64));
    }
    let s = z.czytaj_stan(w)?;
    let null = Value::Null;
    let tura_val = s.get("tura");
    let tura = tura_val
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty())
        .map(|m| Value::Object(m.clone()));
    if let Some(tura_obj) = &tura {
        let pid = tura_obj.get("pid").unwrap_or(&null);
        if z.zyje(pid) {
            let mut t = Map::new();
            for k in ["id", "pid", "start", "klucze", "sama"] {
                t.insert(k.to_owned(), tura_obj.get(k).cloned().unwrap_or(Value::Null));
            }
            if let Some(silnik) = tura_obj.get("silnik").filter(|v| prawdziwa(v)) {
                t.insert("silnik".to_owned(), silnik.clone());
            }
            wynik.insert("stan".to_owned(), Value::String("pracuje".to_owned()));
            wynik.insert("tura".to_owned(), Value::Object(t));
            return Ok(Value::Object(wynik));
        }
    }
    let limit = s.get("limit").and_then(Value::as_object).filter(|m| !m.is_empty());
    if let Some(lim) = limit {
        let do_val = match lim.get("do") {
            Some(v) if prawdziwa(v) => float_z_value(v),
            _ => Some(0.0),
        };
        let do_f = match do_val {
            Some(v) => v,
            None => return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "could not convert value to float")),
        };
        if do_f > teraz_epoch() {
            let limit_do = match lim.get("do").and_then(float_z_value) {
                Some(v) => v,
                None => return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "could not convert value to float")),
            };
            wynik.insert("stan".to_owned(), Value::String("limit".to_owned()));
            wynik.insert("limit_do".to_owned(), Value::from(limit_do));
            wynik.insert(
                "powod".to_owned(),
                Value::String(format!("limit konta do {}", heure_minute(limit_do))),
            );
            return Ok(Value::Object(wynik));
        }
    }
    let rpc = z.proces_skrzynki(w, Some(&s))?;
    if let Some(r) = &rpc {
        wynik.insert("proces_od".to_owned(), r.get("od").cloned().unwrap_or(Value::Null));
    }
    let term = s
        .get("terminal")
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty())
        .map(|m| Value::Object(m.clone()));
    let term_zyje = term.as_ref().is_some_and(|t| z.zyje(t.get("pid").unwrap_or(&null)));
    let term_pid = match &term {
        Some(t) => t.get("pid").unwrap_or(&null),
        None => &null,
    };
    if rpc.is_none() {
        let blokada = z.blokada_zajeta(w)?;
        let dzier = if blokada {
            true
        } else {
            z.dzierzawa(w, DZIERZAWA_S, teraz_monotonic, przerwanie)? == Some(true)
        };
        if dzier {
            let sk = s.get("skrzynka").and_then(Value::as_object).filter(|m| !m.is_empty());
            if !term_zyje && sk.is_some_and(|m| z.zyje(m.get("pid").unwrap_or(&null))) {
                wynik.insert("stan".to_owned(), Value::String("pracuje".to_owned()));
                return Ok(Value::Object(wynik));
            }
            let w_tle = term_zyje && z.terminal_w_tle(term_pid, przerwanie)?;
            if w_tle && z.ostatni_ruch_s(w)? >= W_TLE_S {
                let stan_str = bez_tury(nowe.len(), &Value::Object(wynik.clone()));
                wynik.insert("stan".to_owned(), Value::String(stan_str.to_owned()));
                wynik.insert("powod".to_owned(), Value::String("terminal w tle".to_owned()));
                return Ok(Value::Object(wynik));
            }
            if w_tle {
                wynik.insert("powod".to_owned(), Value::String("terminal w tle, pracuje".to_owned()));
            }
            wynik.insert("stan".to_owned(), Value::String("terminal".to_owned()));
            if term_zyje {
                let od = term.as_ref().and_then(|t| t.get("od")).cloned().unwrap_or(Value::Null);
                wynik.insert("terminal_od".to_owned(), od);
            }
            return Ok(Value::Object(wynik));
        }
    }
    let stan_str = bez_tury(nowe.len(), &Value::Object(wynik.clone()));
    wynik.insert("stan".to_owned(), Value::String(stan_str.to_owned()));
    if stan_str == "pracuje" {
        wynik.insert("powod".to_owned(), Value::String("start".to_owned()));
    } else if stan_str == "wolny" {
        let tlo = z.w_tle(w)?;
        if !tlo.is_empty() {
            let opis = tlo
                .iter()
                .map(|t| t.get("opis").and_then(Value::as_str).unwrap_or("").to_owned())
                .collect::<Vec<_>>()
                .join(" · ");
            wynik.insert("stan".to_owned(), Value::String("w_tle".to_owned()));
            wynik.insert("powod".to_owned(), Value::String(opis));
        }
    }
    Ok(Value::Object(wynik))
}

/// Wpis skończonej pracy zostaje w rejestrze przez dobę: czujnik po starcie panelu oddaje z niego koniec do rozmowy.
const WPIS_PO_KONCU_S: u64 = 86_400;

/// Praca sesji w tle bez tury.
pub fn w_tle(w: &Wpis, z: &dyn Wywolania) -> Result<Vec<Value>, Blad> {
    let Some(skrzynka) = &w.skrzynka else {
        return Ok(Vec::new());
    };
    let k = skrzynka.join("w-tle");
    if !is_dir(&k) {
        return Ok(Vec::new());
    }
    let pliki = pliki_json(&k)?;
    let mut out = Vec::new();
    for p in pliki {
        let Ok(Some(d)) = wczytaj_json(&p) else {
            continue;
        };
        let Value::Object(mapa) = d else {
            unlink_brak(&p)?;
            continue;
        };
        let null = Value::Null;
        if z.zyje(mapa.get("pid").unwrap_or(&null)) {
            let opis = match mapa.get("opis") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => "praca w tle".to_owned(),
            };
            let opis: String = opis.chars().take(120).collect();
            let mut wpis = Map::new();
            wpis.insert("opis".to_owned(), Value::String(opis));
            wpis.insert("od".to_owned(), mapa.get("od").cloned().unwrap_or(Value::Null));
            out.push(Value::Object(wpis));
        } else if fs::metadata(&p)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() > WPIS_PO_KONCU_S))
        {
            unlink_brak(&p)?;
        }
    }
    Ok(out)
}

/// `_plik_klucza(klucz)`.
pub(crate) fn plik_klucza(klucz: &str) -> Result<String, Blad> {
    if !pelny_klucz(klucz) {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "zły klucz wiadomości"));
    }
    Ok(format!("panel-{klucz}.json"))
}

/// `_znajdz(w, nazwa)`.
pub(crate) fn znajdz(w: &Wpis, nazwa: &str) -> Result<Option<(String, PathBuf)>, Blad> {
    for gdzie in ["nowe", "zrobione", "bledy", "wycofane"] {
        let p = katalog_skrzynki(w, gdzie)?.join(nazwa);
        if exists(&p) {
            return Ok(Some((gdzie.to_owned(), p)));
        }
    }
    Ok(None)
}

/// Wiadomość z panelu do nowe/ (zapis atomowy).
pub fn wyslij(
    w: &Wpis,
    tekst: &str,
    klucz: &str,
    media: &[String],
    dodatki: &Map<String, Value>,
    z: &dyn Wywolania,
) -> Result<Value, Blad> {
    if !w.blad.is_empty() || w.skrzynka.is_none() {
        let tekst = if !w.blad.is_empty() {
            w.blad.clone()
        } else {
            "wpis bez skrzynki".to_owned()
        };
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, tekst));
    }
    let nazwa = plik_klucza(klucz)?;
    katalogi_wpisu(w)?;
    if let Some((_, p)) = znajdz(w, &nazwa)? {
        let mut m = Map::new();
        m.insert("plik".to_owned(), Value::String(path_string(&p)));
        m.insert("nowy".to_owned(), Value::Bool(false));
        return Ok(Value::Object(m));
    }
    let mut d = Map::new();
    d.insert("dopisek".to_owned(), Value::String(w.klucz.clone()));
    d.insert("nazwa".to_owned(), Value::String(w.nazwa.clone()));
    d.insert("tekst".to_owned(), Value::String(tekst.to_owned()));
    d.insert(
        "media".to_owned(),
        Value::Array(media.iter().cloned().map(Value::String).collect()),
    );
    d.insert(
        "czas".to_owned(),
        Value::String(czas_lokalny_format("%Y-%m-%d %H:%M:%S")),
    );
    d.insert("zrodlo".to_owned(), Value::String("panel".to_owned()));
    d.insert("klucz".to_owned(), Value::String(klucz.to_owned()));
    d.insert("chat_id".to_owned(), Value::String(w.czat.clone()));
    d.insert("watek".to_owned(), Value::String(w.watek.clone()));
    d.insert("odpowiedz_na".to_owned(), Value::String(String::new()));
    for (k, v) in dodatki {
        d.insert(k.clone(), v.clone());
    }
    let plik = katalog_skrzynki(w, "nowe")?.join(&nazwa);
    z.zapisz_atomowo(&plik, &Value::Object(d))?;
    let mut wynik = Map::new();
    wynik.insert("plik".to_owned(), Value::String(path_string(&plik)));
    wynik.insert("nowy".to_owned(), Value::Bool(true));
    Ok(Value::Object(wynik))
}

/// `_tura_trwa(w)`.
pub(crate) fn tura_trwa(w: &Wpis, z: &dyn Wywolania) -> Result<bool, Blad> {
    let s = z.czytaj_stan(w)?;
    let tura = match s.get("tura") {
        Some(Value::Object(m)) => Some(m),
        _ => None,
    };
    if let Some(t) = tura {
        let null = Value::Null;
        if t.get("silnik").is_some_and(prawdziwa) {
            return Ok(false);
        }
        return Ok(z.zyje(t.get("pid").unwrap_or(&null)) && z.proces_skrzynki(w, Some(&s))?.is_some());
    }
    Ok(false)
}

/// Stop przed startem przenosi wiadomość do wycofane/.
pub fn wycofaj(w: &Wpis, klucz: &str, z: &dyn Wywolania) -> Result<bool, Blad> {
    if w.skrzynka.is_none() {
        return Ok(false);
    }
    let nazwa = plik_klucza(klucz)?;
    let p = katalog_skrzynki(w, "nowe")?.join(&nazwa);
    if !is_file(&p) {
        return Ok(false);
    }
    #[cfg(not(unix))]
    {
        let _ = z;
        Ok(false)
    }
    #[cfg(unix)]
    {
        let Ok(mut plik) = File::open(&p) else {
            return Ok(false);
        };
        let Ok(zajete) = flok_nieb_czekaj(&plik) else {
            return Ok(false);
        };
        if !zajete {
            return Ok(false);
        }
        if !samefile(&plik, &p) {
            return Ok(false);
        }
        let mut tekst = String::new();
        if plik.read_to_string(&mut tekst).is_err() {
            return Ok(false);
        }
        let Ok(Value::Object(d)) = jarvo_fundament::json::loads(&tekst) else {
            return Ok(false);
        };
        if d.get("wlaczony").is_some_and(prawdziwa) {
            return Ok(false);
        }
        let t = z.czytaj_stan(w)?;
        let tura = t.get("tura").and_then(Value::as_object);
        let null = Value::Null;
        if let Some(t) = tura {
            let pid_zyje = z.zyje(t.get("pid").unwrap_or(&null));
            let klucz_jest = matches!(
                t.get("klucze"),
                Some(Value::Array(klucze)) if klucze.iter().any(|v| v.as_str() == Some(klucz))
            );
            if pid_zyje && klucz_jest {
                return Ok(false);
            }
        }
        let wycofane = katalog_skrzynki(w, "wycofane")?;
        if fs::create_dir(&wycofane).is_err() && !is_dir(&wycofane) {
            return Ok(false);
        }
        let cel = wycofane.join(&nazwa);
        match zamien(&p, &cel) {
            Ok(()) => Ok(true),
            Err(_) => Ok(false),
        }
    }
}

#[cfg(unix)]
fn flok_nieb_czekaj(plik: &File) -> io::Result<bool> {
    use std::os::unix::io::AsRawFd;
    // SAFETY: deskryptor otwartego pliku.
    let r = unsafe { libc::flock(plik.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if r == 0 {
        Ok(true)
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(unix)]
fn samefile(plik: &File, p: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(a) = plik.metadata() else {
        return false;
    };
    let Ok(b) = fs::metadata(p) else {
        return false;
    };
    a.dev() == b.dev() && a.ino() == b.ino()
}

/// Wiadomość jako steer w trakcie tury albo zwykła.
pub fn dopisz(w: &Wpis, tekst: &str, klucz: &str, media: &[String], z: &dyn Wywolania) -> Result<Value, Blad> {
    let mut dodatki = Map::new();
    dodatki.insert("steer".to_owned(), Value::Bool(true));
    let r = z.wyslij(w, tekst, klucz, media, &dodatki)?;
    let tryb = if tura_trwa(w, z)? { "steer" } else { "kolejka" };
    let mut wynik = match r {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    wynik.insert("tryb".to_owned(), Value::String(tryb.to_owned()));
    Ok(Value::Object(wynik))
}

/// Gdzie jest wiadomość panelu: kolejka, pracuje, wlaczony, gotowe, blad.
pub fn przebieg(
    w: &Wpis,
    klucz: &str,
    teraz_monotonic: f64,
    przerwanie: Przerwanie<'_>,
    z: &dyn Wywolania,
) -> Result<Value, Blad> {
    let nazwa = plik_klucza(klucz)?;
    let mut wynik = Map::new();
    wynik.insert("stan".to_owned(), Value::String("brak".to_owned()));
    wynik.insert("terminal".to_owned(), Value::Bool(false));
    wynik.insert("tura".to_owned(), Value::Null);
    wynik.insert("odpowiedz".to_owned(), Value::Null);
    wynik.insert("blad".to_owned(), Value::Null);
    if w.skrzynka.is_none() {
        return Ok(Value::Object(wynik));
    }
    let Some((gdzie, p)) = znajdz(w, &nazwa)? else {
        return Ok(Value::Object(wynik));
    };
    if gdzie == "wycofane" {
        wynik.insert("stan".to_owned(), Value::String("zatrzymane".to_owned()));
        return Ok(Value::Object(wynik));
    }
    let d = match wczytaj_json(&p)? {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    if d.get("wlaczony").is_some_and(prawdziwa) {
        wynik.insert("stan".to_owned(), Value::String("wlaczony".to_owned()));
        wynik.insert("tura".to_owned(), d.get("wlaczony").cloned().unwrap_or(Value::Null));
        wynik.insert(
            "odpowiedz".to_owned(),
            d.get("odpowiedz").cloned().unwrap_or(Value::Null),
        );
        return Ok(Value::Object(wynik));
    }
    if gdzie == "nowe" {
        let s = z.stan(w, teraz_monotonic, przerwanie)?;
        let stan_str = s.get("stan").and_then(Value::as_str).unwrap_or("");
        let tura_val = s.get("tura");
        let pusty = Map::new();
        let t = match tura_val {
            Some(Value::Object(m)) => m,
            _ => &pusty,
        };
        let klucze_ma = matches!(t.get("klucze"), Some(Value::Array(a)) if a.iter().any(|v| v.as_str() == Some(klucz)));
        if stan_str == "pracuje" && klucze_ma {
            wynik.insert("stan".to_owned(), Value::String("pracuje".to_owned()));
            wynik.insert("tura".to_owned(), t.get("id").cloned().unwrap_or(Value::Null));
        } else {
            wynik.insert("stan".to_owned(), Value::String("kolejka".to_owned()));
            wynik.insert("terminal".to_owned(), Value::Bool(stan_str == "terminal"));
            let start = stan_str == "pracuje" && !s.get("tura").is_some_and(prawdziwa);
            wynik.insert("start".to_owned(), Value::Bool(start));
        }
        return Ok(Value::Object(wynik));
    }
    if gdzie == "zrobione" {
        let stan_str = if d.get("zatrzymana").is_some_and(prawdziwa) {
            "zatrzymane"
        } else {
            "gotowe"
        };
        wynik.insert("stan".to_owned(), Value::String(stan_str.to_owned()));
        wynik.insert("tura".to_owned(), d.get("tura").cloned().unwrap_or(Value::Null));
        wynik.insert(
            "odpowiedz".to_owned(),
            d.get("odpowiedz").cloned().unwrap_or(Value::Null),
        );
        return Ok(Value::Object(wynik));
    }
    wynik.insert("stan".to_owned(), Value::String("blad".to_owned()));
    wynik.insert("tura".to_owned(), d.get("tura").cloned().unwrap_or(Value::Null));
    let blad = match d.get("blad") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let blad: String = if blad.chars().count() > 300 {
        blad.chars().skip(blad.chars().count() - 300).collect()
    } else {
        blad
    };
    wynik.insert("blad".to_owned(), Value::String(blad));
    Ok(Value::Object(wynik))
}

/// Nowe zdarzenia z tura/<tura>.jsonl od bajtu od (tylko pełne linie).
pub fn ogon(w: &Wpis, tura: &str, od: i64) -> Result<(Vec<Value>, i64), Blad> {
    if !pelna_tura(tura) || w.skrzynka.is_none() {
        return Ok((Vec::new(), od));
    }
    if od < 0 {
        return Ok((Vec::new(), od));
    }
    let p = katalog_skrzynki(w, "tura")?.join(format!("{tura}.jsonl"));
    let mut plik = match File::open(&p) {
        Ok(f) => f,
        Err(_) => return Ok((Vec::new(), od)),
    };
    if plik.seek(SeekFrom::Start(od as u64)).is_err() {
        return Ok((Vec::new(), od));
    }
    let mut dane = Vec::new();
    if plik.read_to_end(&mut dane).is_err() {
        return Ok((Vec::new(), od));
    }
    let koniec = dane.iter().rposition(|&b| b == b'\n').map(|i| i + 1).unwrap_or(0);
    let mut zdarzenia = Vec::new();
    for linia in splitlines_bytes(&dane[..koniec]) {
        let Ok(Value::Object(z)) = jarvo_fundament::json::z_bajtow(linia) else {
            continue;
        };
        let typ = z.get("typ").and_then(Value::as_str);
        if matches!(
            typ,
            Some("delta" | "narzedzie" | "koniec" | "mysl" | "mysl_d" | "wyjscie" | "narzedzie_koniec")
        ) {
            zdarzenia.push(Value::Object(z));
        }
    }
    Ok((zdarzenia, od + koniec as i64))
}

/// Rozmiar tura/<tura>.jsonl w bajtach (-1, gdy brak).
pub fn rozmiar_tury(w: &Wpis, tura: &str) -> i64 {
    if !pelna_tura(tura) || w.skrzynka.is_none() {
        return -1;
    }
    let Ok(p) = katalog_skrzynki(w, "tura").map(|k| k.join(format!("{tura}.jsonl"))) else {
        return -1;
    };
    match fs::metadata(&p) {
        Ok(m) => m.len() as i64,
        Err(_) => -1,
    }
}

/// Czy pid to omp z --session-dir tego wpisu (Linux /proc, inaczej ps).
pub fn proces_tury(w: &Wpis, pid: &Value, silnik: &str, przerwanie: Przerwanie<'_>) -> Result<bool, Blad> {
    let Some(pid_int) = int_z_value(pid) else {
        return Ok(false);
    };
    let argv: Vec<String> = match fs::read(format!("/proc/{pid_int}/cmdline")) {
        Ok(dane) => dane
            .split(|&b| b == 0)
            .filter(|a| !a.is_empty())
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect(),
        Err(_) => {
            let argv_ps: Vec<OsString> = vec![
                OsString::from("ps"),
                OsString::from("-o"),
                OsString::from("command="),
                OsString::from("-p"),
                OsString::from(pid_int.to_string()),
            ];
            match uruchom_proces(&argv_ps, false, Some(Duration::from_secs(5)), przerwanie) {
                Err(BladUruchomienia::Przerwanie(e)) => return Err(Blad::bez_sciezki(e)),
                Err(BladUruchomienia::Io(_)) => return Ok(false),
                Ok(wynik) if wynik.timeout => return Ok(false),
                Ok(wynik) => {
                    let tekst = String::from_utf8_lossy(&wynik.stdout);
                    tekst.split_whitespace().map(str::to_owned).collect()
                }
            }
        }
    };
    let tekst = argv.join(" ");
    let skrzynka_str = match &w.skrzynka {
        Some(p) => path_string(p),
        None => "None".to_owned(),
    };
    if !silnik.is_empty() && silnik != "omp" {
        let znak = znak_skrzynki(Some(pid_int));
        if znak == skrzynka_str {
            return Ok(true);
        }
        let prefiks = format!("{skrzynka_str}{}", if cfg!(windows) { '\\' } else { '/' });
        return Ok(tekst.contains(silnik) && argv.iter().any(|a| a.starts_with(&prefiks)));
    }
    let sesje_str = match &w.sesje {
        Some(p) => path_string(p),
        None => "None".to_owned(),
    };
    Ok(tekst.contains("omp") && argv.contains(&sesje_str) && argv.iter().any(|a| a == "--session-dir"))
}

/// Stop bieżącej tury: prośba zatrzymaj albo sygnał.
pub fn zatrzymaj(
    w: &Wpis,
    klucz: Option<&str>,
    id_tury: Option<&str>,
    przerwanie: Przerwanie<'_>,
    z: &dyn Wywolania,
) -> Result<bool, Blad> {
    let s = z.czytaj_stan(w)?;
    let tura_val = s.get("tura");
    let tura = match tura_val {
        Some(Value::Object(m)) if !m.is_empty() => m.clone(),
        Some(v) if prawdziwa(v) => return Ok(false),
        _ => Map::new(),
    };
    let Some(Value::Array(klucze)) = tura.get("klucze") else {
        return Ok(false);
    };
    let ident = system::py_strip(&str_or_empty(tura.get("id"))).to_owned();
    if ident.is_empty() {
        return Ok(false);
    }
    match id_tury {
        Some(id) => {
            if klucz.is_some() || id != ident.as_str() {
                return Ok(false);
            }
        }
        None => {
            let Some(k) = klucz else {
                return Ok(false);
            };
            if k.is_empty() || !klucze.iter().any(|v| v.as_str() == Some(k)) {
                return Ok(false);
            }
        }
    }
    let null = Value::Null;
    let pid = tura.get("pid").unwrap_or(&null);
    if !prawdziwa(pid) {
        return Ok(false);
    }
    if !z.zyje(pid) {
        return Ok(false);
    }
    let silnik = str_or_empty(tura.get("silnik"));
    if !z.proces_tury(w, pid, &silnik, przerwanie)? {
        return Ok(false);
    }
    let skrzynka = skrzynka_path(w)?;
    let cel = skrzynka.join(PLIK_ZATRZYMAJ);
    let nazwa = cel.file_name().unwrap_or_default().to_string_lossy();
    let tmp = cel.with_file_name(format!(".{nazwa}.{}.tmp", token_hex(8)));
    let mut d = Map::new();
    d.insert("id".to_owned(), Value::String(ident.clone()));
    d.insert(
        "pliki".to_owned(),
        tura.get("pliki").cloned().unwrap_or_else(|| Value::Array(Vec::new())),
    );
    d.insert(
        "klucze".to_owned(),
        tura.get("klucze").cloned().unwrap_or_else(|| Value::Array(Vec::new())),
    );
    let tekst = dumps(&Value::Object(d), true, false, None);
    let wynik = (|| -> Result<(), Blad> {
        let mut opcje = OpenOptions::new();
        opcje.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(0o666);
        }
        let mut plik = opcje.open(&tmp).map_err(|e| Blad::systemu(e, &tmp))?;
        plik.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
        plik.sync_all().map_err(Blad::bez_sciezki)?;
        drop(plik);
        zamien(&tmp, &cel).map_err(|e| Blad::systemu2(e, &tmp, &cel))
    })();
    let sprzatanie = match fs::remove_file(&tmp) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Blad::systemu(e, &tmp)),
    };
    match (wynik, sprzatanie) {
        (_, Err(e)) => return Err(e),
        (Err(e), _) => return Err(e),
        (Ok(()), Ok(())) => {}
    }
    if z.proces_skrzynki(w, Some(&s))?.is_some() {
        return Ok(true);
    }
    let id_tekst = match tura.get("id") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => "?".to_owned(),
    };
    z.sygnal(
        w,
        pid,
        15,
        "omp_sesje.zatrzymaj (Stop w panelu)",
        &format!("Stop tury {id_tekst} z panelu, a skrzynki nie ma, więc nikt nie zrobi abortu"),
        false,
    )
}

/// Nowa nazwa tury.
pub fn nowa_tura() -> String {
    format!("{}-{}", czas_lokalny_format("%Y%m%d-%H%M%S"), token_hex(3))
}

/// Plik budzika w nowe/ bez .json.
pub fn obudz(w: &Wpis) -> Result<(), Blad> {
    let p = katalog_skrzynki(w, "nowe")?.join(BUDZIK);
    let tekst = tekst_pythona(&Value::from(teraz_epoch()));
    fs::write(&p, tekst.as_bytes()).map_err(|e| Blad::systemu(e, &p))
}

/// Czy sesja odpowiadała w ostatnim `okres`: skrzynka odkłada każdą skończoną wiadomość do `zrobione/`. Licznik tego nie
/// powie, bo przepisuje go też proces, który wstał na zapas.
pub fn uzywana_od(w: &Wpis, okres: Duration) -> bool {
    let kiedy = katalog_skrzynki(w, "zrobione").and_then(|p| {
        fs::metadata(&p)
            .and_then(|m| m.modified())
            .map_err(|e| Blad::systemu(e, &p))
    });
    kiedy.is_ok_and(|t| t.elapsed().is_ok_and(|w| w < okres))
}

/// Prośba o proces omp na zapas: skrzynka uruchamia go, zanim przyjdzie wiadomość (`sesje_omp::przygotuj`).
pub fn przygotuj(w: &Wpis) -> Result<(), Blad> {
    let p = skrzynka_path(w)?.join(PLIK_PRZYGOTUJ);
    fs::write(&p, b"").map_err(|e| Blad::systemu(e, &p))?;
    obudz(w)
}

/// Komendy, które skrzynka wykonuje.
pub fn komendy_omp(w: &Wpis) -> Vec<Value> {
    if !w.blad.is_empty() {
        return Vec::new();
    }
    let mut wynik = Vec::new();
    let mut compact = Map::new();
    compact.insert("nazwa".to_owned(), Value::String("compact".to_owned()));
    compact.insert("opis".to_owned(), Value::String(OPIS_KOMENDY_COMPACT.to_owned()));
    compact.insert(
        "aliasy".to_owned(),
        Value::Array(ALIASY_COMPACT.iter().map(|a| Value::String((*a).to_owned())).collect()),
    );
    wynik.push(Value::Object(compact));
    if let Value::Object(komendy) = &w.komendy_wpisu {
        for (n, d) in komendy {
            let opis = d.get("opis").cloned().unwrap_or_else(|| Value::String(String::new()));
            let mut c = Map::new();
            c.insert("nazwa".to_owned(), Value::String(n.clone()));
            c.insert("opis".to_owned(), opis);
            c.insert("aliasy".to_owned(), Value::Array(Vec::new()));
            wynik.push(Value::Object(c));
        }
    }
    wynik
}

/// Nazwa komendy po normalizacji (strip, bez wiodących /, małe litery).
pub fn nazwa_komendy(nazwa: &str, w: Option<&Wpis>) -> Result<String, Blad> {
    let n = system::py_strip(nazwa).trim_start_matches('/').to_lowercase();
    if w.and_then(|w| w.komendy_wpisu.as_object())
        .is_some_and(|m| m.contains_key(&n))
    {
        return Ok(n);
    }
    if n == "compact" || ALIASY_COMPACT.contains(&n.as_str()) {
        return Ok("compact".to_owned());
    }
    Err(Blad::komunikat(Rodzaj::ZlaWartosc, "nieznana komenda"))
}

/// Komenda do komendy/<klucz>.json albo od razu własne polecenie wpisu.
pub fn komenda(
    w: &Wpis,
    nazwa: &str,
    argumenty: &Value,
    klucz: &str,
    przerwanie: Przerwanie<'_>,
    z: &dyn Wywolania,
) -> Result<Value, Blad> {
    if !w.blad.is_empty() || w.skrzynka.is_none() {
        let tekst = if !w.blad.is_empty() {
            w.blad.clone()
        } else {
            "wpis bez skrzynki".to_owned()
        };
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, tekst));
    }
    let n = z.nazwa_komendy(nazwa, Some(w))?;
    if !pelny_klucz(klucz) {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "zły klucz komendy"));
    }
    katalogi_wpisu(w)?;
    let komendy = katalog_skrzynki(w, "komendy")?;
    for p in [
        komendy.join(format!("{klucz}.json")),
        komendy.join("zrobione").join(format!("{klucz}.json")),
    ] {
        if exists(&p) {
            let mut m = Map::new();
            m.insert("plik".to_owned(), Value::String(path_string(&p)));
            m.insert("nowy".to_owned(), Value::Bool(false));
            return Ok(Value::Object(m));
        }
    }
    let wlasna = w
        .komendy_wpisu
        .as_object()
        .and_then(|mapa| mapa.get(&n))
        .and_then(Value::as_object)
        .cloned();
    if let Some(d) = wlasna {
        let polecenie_str: Vec<String> = d
            .get("polecenie")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default();
        let polecenie: Vec<OsString> = polecenie_str.iter().map(OsString::from).collect();
        let uruchomienie = uruchom_proces(&polecenie, true, Some(Duration::from_secs(60)), przerwanie);
        let (wynik, blad): (String, Option<String>) = match uruchomienie {
            Err(BladUruchomienia::Przerwanie(e)) => return Err(Blad::bez_sciezki(e)),
            Err(BladUruchomienia::Io(e)) => {
                let tekst = e.to_string();
                let b = if tekst.is_empty() {
                    "OSError".to_owned()
                } else {
                    tekst.chars().take(300).collect()
                };
                (String::new(), Some(b))
            }
            Ok(wynik) if wynik.timeout => (String::new(), Some(tekst_timeout_expired(&polecenie_str, 60))),
            Ok(wynik) => {
                let stdout = String::from_utf8_lossy(&wynik.stdout);
                let wynik_tekst: String = system::py_strip(&stdout).chars().take(4000).collect();
                let blad = if wynik.kod == 0 {
                    None
                } else {
                    let stderr = String::from_utf8_lossy(&wynik.stderr);
                    let err = system::py_strip(&stderr);
                    let ostatnie: String = if err.chars().count() > 300 {
                        err.chars().skip(err.chars().count() - 300).collect()
                    } else {
                        err.to_owned()
                    };
                    Some(if ostatnie.is_empty() {
                        format!("kod {}", wynik.kod)
                    } else {
                        ostatnie
                    })
                };
                (wynik_tekst, blad)
            }
        };
        let plik = komendy.join("zrobione").join(format!("{klucz}.json"));
        let mut dane = Map::new();
        dane.insert("nazwa".to_owned(), Value::String(n));
        dane.insert("klucz".to_owned(), Value::String(klucz.to_owned()));
        dane.insert(
            "stan".to_owned(),
            Value::String(if blad.is_some() { "blad" } else { "gotowe" }.to_owned()),
        );
        dane.insert("wynik".to_owned(), Value::String(wynik));
        dane.insert("blad".to_owned(), blad.map(Value::String).unwrap_or(Value::Null));
        dane.insert(
            "koniec".to_owned(),
            Value::String(czas_lokalny_format("%Y-%m-%d %H:%M:%S")),
        );
        z.zapisz_atomowo(&plik, &Value::Object(dane))?;
        let mut m = Map::new();
        m.insert("plik".to_owned(), Value::String(path_string(&plik)));
        m.insert("nowy".to_owned(), Value::Bool(true));
        return Ok(Value::Object(m));
    }
    let arg = match argumenty {
        Value::Array(a) => a.iter().map(tekst_pythona).collect::<Vec<_>>().join(" "),
        v if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let arg_trim: String = system::py_strip(&arg).chars().take(4000).collect();
    let plik = komendy.join(format!("{klucz}.json"));
    let mut dane = Map::new();
    dane.insert("nazwa".to_owned(), Value::String(n));
    dane.insert("argumenty".to_owned(), Value::String(arg_trim));
    dane.insert("klucz".to_owned(), Value::String(klucz.to_owned()));
    dane.insert("stan".to_owned(), Value::String("kolejka".to_owned()));
    dane.insert("czas".to_owned(), Value::String(Local::now().to_rfc3339()));
    z.zapisz_atomowo(&plik, &Value::Object(dane))?;
    z.obudz(w)?;
    let mut m = Map::new();
    m.insert("plik".to_owned(), Value::String(path_string(&plik)));
    m.insert("nowy".to_owned(), Value::Bool(true));
    Ok(Value::Object(m))
}

/// Komendy czekające w komendy/*.json.
pub fn komendy_czekajace(w: &Wpis) -> Result<Vec<PathBuf>, Blad> {
    if w.skrzynka.is_none() {
        return Ok(Vec::new());
    }
    let komendy = katalog_skrzynki(w, "komendy")?;
    if !is_dir(&komendy) {
        return Ok(Vec::new());
    }
    // Panel mógł nie działać w chwili kompresji. Przed wysłaniem RPC też rozlicz jej zapis.
    let mut czekaja = Vec::new();
    for p in pliki_json(&komendy)? {
        if let Some(klucz) = p.file_stem().and_then(OsStr::to_str).filter(|k| pelny_klucz(k)) {
            let Ok(st) = wynik_komendy(w, klucz) else {
                // Bez odczytu odpowiedzi nie wiadomo, czy wolno wysłać RPC.
                continue;
            };
            if matches!(st["stan"].as_str(), Some("gotowe" | "blad")) {
                unlink_brak(&p)?;
                continue;
            }
        }
        czekaja.push(p);
    }
    Ok(czekaja)
}

/// Wynik z aktywnej gałęzi, także po utracie obu plików komendy. Nie używaj bieżącego
/// kontekstu jako `po`: następny krok może już zużyć kolejne tokeny.
fn wynik_kompresji_miedzy(w: &Wpis, od: f64, do_czasu: f64) -> Result<Option<Value>, Blad> {
    let do_czasu = do_czasu.min(od + KOMENDA_MAKS_S);
    let mut sesja = podsumowanie_od(w, &BrakZaleznosci, Some(od))?;
    let mut k = sesja["kompresja"].take();
    if k["czas"].as_f64().is_none_or(|t| t <= od || t > do_czasu) {
        return Ok(None);
    }
    let zapis = wczytaj_json(&skrzynka_path(w)?.join(PLIK_LICZNIKA))?;
    if let Some(okno) = zapis.as_ref().and_then(|v| v["okno"].as_f64()).filter(|n| *n > 0.0)
        && let Some(po) = k["po"].as_f64().filter(|n| *n > 0.0)
    {
        k["procent"] = Value::from(round_ties_dec(100.0 * po / okno, 1));
    }
    Ok(Some(
        serde_json::json!({"stan": "gotowe", "wynik": "", "blad": null, "kompresja": k}),
    ))
}

/// Wynik komendy: {stan, wynik, blad} i opcjonalnie kompresja.
pub fn wynik_komendy(w: &Wpis, klucz: &str) -> Result<Value, Blad> {
    wynik_komendy_do(w, klucz, None)
}

/// Po utracie plików wolno odtworzyć wynik tylko w znanym przedziale zlecenia.
/// Odpowiedź RPC pod kluczem, również odmowa, zawsze ma pierwszeństwo.
pub fn wynik_komendy_z_osi(
    w: &Wpis,
    klucz: &str,
    nazwa: &str,
    od: f64,
    koniec: Option<f64>,
) -> Result<Value, Blad> {
    let st = wynik_komendy_do(w, klucz, koniec)?;
    if st["stan"] == "brak"
        && nazwa == "compact"
        && let Some(do_czasu) = koniec
        && let Some(k) = wynik_kompresji_miedzy(w, od, do_czasu)?
    {
        return Ok(k);
    }
    Ok(st)
}

/// Tylko brak pliku jest brakiem odpowiedzi. Niedostępny albo uszkodzony
/// plik nie daje podstaw do zmiany stanu komendy.
fn obiekt_komendy(p: &Path) -> Result<Option<Map<String, Value>>, Blad> {
    match fs::read(p) {
        Ok(b) => match jarvo_fundament::json::z_bajtow(&b) {
            Ok(Value::Object(m)) => Ok(Some(m)),
            _ => Err(Blad::komunikat(Rodzaj::ZlaWartosc, "nieczytelne dane komendy")),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Blad::systemu(e, p)),
    }
}

fn wynik_komendy_do(w: &Wpis, klucz: &str, koniec_osi: Option<f64>) -> Result<Value, Blad> {
    if !pelny_klucz(klucz) {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "zły klucz komendy"));
    }
    let mut wynik = Map::new();
    wynik.insert("stan".to_owned(), Value::String("brak".to_owned()));
    wynik.insert("wynik".to_owned(), Value::String(String::new()));
    wynik.insert("blad".to_owned(), Value::Null);
    if w.skrzynka.is_none() {
        return Ok(Value::Object(wynik));
    }
    let komendy = katalog_skrzynki(w, "komendy")?;
    // Skrzynka najpierw zapisuje wynik, potem usuwa zlecenie. Czytając w odwrotnej
    // kolejności nie pomylimy tej zmiany z utratą obu plików.
    let p = komendy.join(format!("{klucz}.json"));
    let gotowa = komendy.join("zrobione").join(format!("{klucz}.json"));
    let zlecenie = obiekt_komendy(&p);
    if let Some(d) = obiekt_komendy(&gotowa)? {
        return Ok(wynik_z_pliku(d));
    }
    if let Some(d) = zlecenie? {
        let pracuje = d.get("stan").and_then(Value::as_str) == Some("pracuje");
        let od = d.get("czas").and_then(Value::as_str).and_then(iso_epoch);
        // Limit od złożenia obejmuje kolejkę. Żywy proces nie dowodzi, że tura robi postępy.
        let poczatek = od.or_else(|| fs::metadata(&p).ok().and_then(|m| mtime_float(&m)));
        let teraz = teraz_epoch();
        let wiek = poczatek.map_or(0.0, |t| teraz - t);
        // Brak procesu RPC nie przerywa zlecenia: sesję może trzymać terminal albo skrzynka dopiero startuje.
        let zerwana = d.get("skrzynka_pid").is_some_and(|pid| !zyje(pid));
        let do_czasu = koniec_osi.or_else(|| d.get("koniec").and_then(Value::as_str).and_then(iso_epoch));
        let kompresja = if d.get("nazwa").and_then(Value::as_str) == Some("compact")
            && let Some(od) = od
            && (!zerwana || do_czasu.is_some())
        {
            wynik_kompresji_miedzy(w, od, do_czasu.unwrap_or(teraz))?
        } else {
            None
        };
        let koniec = if let Some(k) = kompresja {
            Some(k)
        } else if zerwana || wiek >= KOMENDA_MAKS_S || do_czasu.is_some() {
            Some(serde_json::json!({"stan": "blad", "wynik": "", "blad": "komenda_przerwana"}))
        } else {
            None
        };
        if let Some(koniec) = koniec {
            return rozlicz_zlecenie(&p, &gotowa, d, koniec);
        }
        wynik.insert(
            "stan".to_owned(),
            Value::from(if pracuje { "pracuje" } else { "kolejka" }),
        );
    }
    Ok(Value::Object(wynik))
}

fn wynik_z_pliku(mut d: Map<String, Value>) -> Value {
    let blad = d.get("blad").filter(|v| prawdziwa(v));
    let mut wynik = serde_json::json!({
        "stan": if blad.is_some() { "blad" } else { "gotowe" },
        "wynik": str_or_empty(d.get("wynik")),
        "blad": blad.map(tekst_pythona),
    });
    if let Some(Value::Object(mut k)) = d.remove("kompresja") {
        k.retain(|n, v| {
            matches!(n.as_str(), "przed" | "po" | "procent" | "czas") && matches!(v, Value::Number(_) | Value::Bool(_))
        });
        wynik["kompresja"] = Value::Object(k);
    }
    wynik
}

fn rozlicz_zlecenie(p: &Path, gotowa: &Path, mut dane: Map<String, Value>, koniec: Value) -> Result<Value, Blad> {
    // Skrzynka przejmuje zlecenie i publikuje wynik pod tym samym zamkiem.
    // Przeliczenie sesji przed zajęciem zamka mogło trwać dłużej niż RPC.
    let _blokada = Zamek::new(&p.with_file_name(".wyniki.lock"), true).zajmij(&mut || Ok(()))?;
    if let Some(d) = obiekt_komendy(gotowa)? {
        return Ok(wynik_z_pliku(d));
    }
    let Some(aktualne) = obiekt_komendy(p)? else {
        return Ok(serde_json::json!({"stan": "brak", "wynik": "", "blad": null}));
    };
    if aktualne != dane {
        return Ok(serde_json::json!({"stan": aktualne.get("stan"), "wynik": "", "blad": null}));
    }
    dane.extend(koniec.as_object().unwrap().clone());
    dane.insert("koniec".to_owned(), Value::String(Local::now().to_rfc3339()));
    zapisz_atomowo(gotowa, &Value::Object(dane))?;
    unlink_brak(p)?;
    Ok(koniec)
}

/// Zużycie sesji dla panelu.
pub fn licznik(w: &Wpis, z: &dyn Wywolania) -> Value {
    let puste = licznik_pusty;
    if !w.blad.is_empty() {
        return puste();
    }
    let Some(skrzynka) = w.skrzynka.as_ref() else {
        return puste();
    };
    let plik = skrzynka.join(PLIK_LICZNIKA);
    let (zapis, t_zapisu) = (|| -> Result<(Map<String, Value>, f64), ()> {
        let tekst = wczytaj_tekst(&plik).map_err(|_| ())?;
        let v: Value = jarvo_fundament::json::loads(&tekst).map_err(|_| ())?;
        let meta = fs::metadata(&plik).map_err(|_| ())?;
        let t = mtime_float(&meta).unwrap_or(0.0);
        let mapa = match v {
            Value::Object(m) => {
                let mut filt = Map::new();
                for k in licznik_klucze() {
                    if let Some(x) = m.get(k) {
                        filt.insert(k.to_owned(), x.clone());
                    }
                }
                filt
            }
            _ => Map::new(),
        };
        Ok((mapa, t))
    })()
    .unwrap_or_else(|_| (Map::new(), 0.0));
    let sesja = match z.plik_sesji(w) {
        Ok(s) => s,
        Err(_) => return puste(),
    };
    let t_sesji = match &sesja {
        Some(p) => match fs::metadata(p).ok().and_then(|m| mtime_float(&m)) {
            Some(t) => t,
            None => return puste(),
        },
        None => 0.0,
    };
    let p_val = if sesja.is_some() {
        match z.podsumowanie_sesji(w) {
            Ok(v) => Some(v),
            Err(_) => return puste(),
        }
    } else {
        None
    };
    let p = p_val.as_ref().and_then(Value::as_object);
    let mut wynik = match licznik_pusty() {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if !zapis.is_empty() {
        let rpc_zyje = match z.proces_skrzynki(w, None) {
            Ok(v) => v.is_some(),
            Err(_) => return puste(),
        };
        if rpc_zyje || t_sesji <= t_zapisu + 5.0 {
            for (k, v) in &zapis {
                wynik.insert(k.clone(), v.clone());
            }
        } else {
            let Some(p) = p else {
                return Value::Object(wynik);
            };
            if !uzupelnij_z_pliku(&mut wynik, p, &zapis, t_sesji) {
                return puste();
            }
        }
    } else {
        let Some(p) = p else {
            return Value::Object(wynik);
        };
        if !uzupelnij_z_pliku(&mut wynik, p, &zapis, t_sesji) {
            return puste();
        }
    }
    if let Some(p) = p {
        for k in ["wejscie", "wyjscie", "cache_odczyt", "cache_zapis", "koszt"] {
            let stara_val = match wynik.get(k) {
                Some(v) if prawdziwa(v) => v.clone(),
                _ => Value::from(0),
            };
            let Some(stara) = float_z_value(&stara_val) else {
                return puste();
            };
            let nowa_val = if k == "koszt" {
                Value::from(round_ties_dec(p.get(k).and_then(float_z_value).unwrap_or(0.0), 6))
            } else {
                Value::from(p.get(k).and_then(int_z_value).unwrap_or(0))
            };
            let nowa = float_z_value(&nowa_val).unwrap_or(0.0);
            wynik.insert(k.to_owned(), if stara >= nowa { stara_val } else { nowa_val });
        }
        wynik.insert(
            "koszt_dzis".to_owned(),
            Value::from(round_ties_dec(
                p.get("koszt_dzis").and_then(float_z_value).unwrap_or(0.0),
                6,
            )),
        );
        if let Some(Value::Object(k)) = p.get("kompresja").filter(|v| prawdziwa(v)) {
            wynik.insert("kompresja".to_owned(), Value::Object(k.clone()));
            let czas_k = k.get("czas").and_then(float_z_value).unwrap_or(0.0);
            let po_truthy = k.get("po").is_some_and(prawdziwa);
            if czas_k > t_zapisu && po_truthy {
                wynik.insert(
                    "kontekst".to_owned(),
                    p.get("kontekst").cloned().unwrap_or_else(|| Value::from(0)),
                );
            }
        }
    }
    let o = match z.opcje_skrzynki(w) {
        Ok(v) => v,
        Err(_) => return puste(),
    };
    let t_wyboru = fs::metadata(skrzynka.join(PLIK_MODELU))
        .ok()
        .and_then(|m| mtime_float(&m))
        .unwrap_or(0.0);
    let (ms, ms_t) = match p {
        Some(p) => (
            str_or_empty(p.get("myslenie_sesji")),
            p.get("myslenie_czas").and_then(float_z_value).unwrap_or(0.0),
        ),
        None => (String::new(), 0.0),
    };
    let (fs, fs_t) = match p {
        Some(p) => (
            p.get("fast_sesji").and_then(Value::as_bool),
            p.get("fast_czas").and_then(float_z_value).unwrap_or(0.0),
        ),
        None => (None, 0.0),
    };
    let o_m = o.get("myslenie").and_then(Value::as_str).unwrap_or("");
    let o_f = o.get("fast").and_then(Value::as_bool);
    let myslenie = if !o_m.is_empty() && (ms.is_empty() || t_wyboru >= ms_t) {
        o_m.to_owned()
    } else if !ms.is_empty() {
        ms
    } else if let Some(v) = zapis.get("myslenie") {
        str_or_empty(Some(v))
    } else {
        String::new()
    };
    let myslenie = if myslenie.is_empty() {
        z.myslenie_z_argumentow(&w.omp_arg)
    } else {
        myslenie
    };
    wynik.insert("myslenie".to_owned(), Value::String(myslenie));
    let fast = match o_f {
        Some(f) if fs.is_none() || t_wyboru >= fs_t => Value::Bool(f),
        _ => match fs {
            Some(f) => Value::Bool(f),
            None => match zapis.get("fast") {
                Some(Value::Bool(b)) => Value::Bool(*b),
                _ => Value::Null,
            },
        },
    };
    wynik.insert("fast".to_owned(), fast);
    let okno = match wynik.get("okno") {
        Some(v) if prawdziwa(v) => match int_z_value(v) {
            Some(x) => x,
            None => return puste(),
        },
        _ => 0,
    };
    let procent = if okno != 0 {
        let kontekst = match wynik.get("kontekst") {
            Some(v) if prawdziwa(v) => match int_z_value(v) {
                Some(x) => x,
                None => return puste(),
            },
            _ => 0,
        };
        round_ties_dec(kontekst as f64 * 100.0 / okno as f64, 1)
    } else {
        0.0
    };
    wynik.insert("procent".to_owned(), Value::from(procent));
    Value::Object(wynik)
}

/// Czyści pamięć dzierżaw (testy i moduły wtyczki).
#[cfg(test)]
pub(crate) fn wyczysc_dzierzawy() {
    DZIERZAWY.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// Liczba wpisów pamięci dzierżaw.
#[cfg(test)]
pub(crate) fn dlugosc_dzierzaw() -> usize {
    DZIERZAWY.lock().unwrap_or_else(|e| e.into_inner()).len()
}

/// Czyści pamięć podsumowań sesji.
#[cfg(test)]
pub(crate) fn wyczysc_podsumowania() {
    PODSUMOWANIA.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn licznik_klucze() -> [&'static str; 14] {
    [
        "model",
        "kontekst",
        "okno",
        "procent",
        "wejscie",
        "wyjscie",
        "cache_odczyt",
        "cache_zapis",
        "koszt",
        "koszt_dzis",
        "czas",
        "myslenie",
        "fast",
        "kompresja",
    ]
}

fn uzupelnij_z_pliku(
    wynik: &mut Map<String, Value>,
    p: &Map<String, Value>,
    zapis: &Map<String, Value>,
    t_sesji: f64,
) -> bool {
    let dostawca = p.get("dostawca").and_then(Value::as_str).unwrap_or("");
    let model = p.get("model").and_then(Value::as_str).unwrap_or("");
    let model_nazwa = if !dostawca.is_empty() && !model.is_empty() {
        format!("{dostawca}/{model}")
    } else {
        model.to_owned()
    };
    let okno = if zapis.get("model").and_then(Value::as_str) == Some(model_nazwa.as_str()) {
        match zapis.get("okno") {
            Some(v) if prawdziwa(v) => match int_z_value(v) {
                Some(x) => x,
                None => return false,
            },
            _ => 0,
        }
    } else {
        0
    };
    wynik.insert("model".to_owned(), Value::String(model_nazwa));
    wynik.insert(
        "kontekst".to_owned(),
        p.get("kontekst").cloned().unwrap_or_else(|| Value::from(0)),
    );
    wynik.insert(
        "wejscie".to_owned(),
        p.get("wejscie").cloned().unwrap_or_else(|| Value::from(0)),
    );
    wynik.insert(
        "wyjscie".to_owned(),
        p.get("wyjscie").cloned().unwrap_or_else(|| Value::from(0)),
    );
    wynik.insert(
        "cache_odczyt".to_owned(),
        p.get("cache_odczyt").cloned().unwrap_or_else(|| Value::from(0)),
    );
    wynik.insert(
        "cache_zapis".to_owned(),
        p.get("cache_zapis").cloned().unwrap_or_else(|| Value::from(0)),
    );
    wynik.insert(
        "koszt".to_owned(),
        Value::from(round_ties_dec(p.get("koszt").and_then(float_z_value).unwrap_or(0.0), 6)),
    );
    wynik.insert("czas".to_owned(), Value::from(t_sesji));
    wynik.insert("okno".to_owned(), Value::from(okno));
    true
}

fn python_str_listy(lista: &[String]) -> String {
    format!(
        "[{}]",
        lista
            .iter()
            .map(|s| system::repr_napisu(s))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn tekst_timeout_expired(polecenie: &[String], timeout_s: u32) -> String {
    let tekst = format!(
        "Command '{}' timed out after {timeout_s} seconds",
        python_str_listy(polecenie)
    );
    let tekst: String = tekst.chars().take(300).collect();
    if tekst.is_empty() {
        "TimeoutExpired".to_owned()
    } else {
        tekst
    }
}

fn uruchom_proces(
    argv: &[OsString],
    stdin_null: bool,
    timeout: Option<Duration>,
    przerwanie: Przerwanie<'_>,
) -> Result<WynikUruchomienia, BladUruchomienia> {
    let Some(program) = argv.first() else {
        return Err(BladUruchomienia::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty argv",
        )));
    };
    let mut cmd = Command::new(program);
    cmd.args(&argv[1..]);
    cmd.stdin(if stdin_null { Stdio::null() } else { Stdio::inherit() });
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(BladUruchomienia::Io)?;
    let mut stdout_handle = child.stdout.take().map(|mut s| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.read_to_end(&mut buf);
            buf
        })
    });
    let mut stderr_handle = child.stderr.take().map(|mut s| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.read_to_end(&mut buf);
            buf
        })
    });
    let start = Instant::now();
    let mut przekroczono = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(BladUruchomienia::Io(e));
            }
        }
        if timeout.is_some_and(|limit| start.elapsed() >= limit) {
            let _ = child.kill();
            przekroczono = true;
            break child.wait().ok();
        }
        if let Err(e) = przerwanie() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(BladUruchomienia::Przerwanie(e));
        }
        thread::sleep(Duration::from_millis(10));
    };
    let stdout = stdout_handle.take().and_then(|h| h.join().ok()).unwrap_or_default();
    let stderr = stderr_handle.take().and_then(|h| h.join().ok()).unwrap_or_default();
    let kod = status.map(kod_status).unwrap_or(-1);
    Ok(WynikUruchomienia {
        kod,
        stdout,
        stderr,
        timeout: przekroczono,
    })
}

struct WynikUruchomienia {
    kod: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    timeout: bool,
}

enum BladUruchomienia {
    Io(io::Error),
    Przerwanie(io::Error),
}

fn kod_status(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(k) = status.code() {
            k
        } else if let Some(s) = status.signal() {
            -s
        } else {
            1
        }
    }
    #[cfg(not(unix))]
    {
        status.code().unwrap_or(1)
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use serde_json::json;
    use std::cell::RefCell;
    use std::io;

    pub(crate) fn wpis_testowy(k: &Katalog) -> Wpis {
        let mut w = Wpis::nowy("gpu", "Kernel");
        w.skrzynka = Some(k.sciezka().join("skrzynka"));
        w.sesje = Some(k.sciezka().join("sesje"));
        w.sesja = "01a13b13-14db".to_owned();
        fs::create_dir_all(w.sesje.as_ref().unwrap()).unwrap();
        katalogi_wpisu(&w).unwrap();
        w
    }

    pub(crate) fn zapisz_json(p: &Path, v: &Value) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, serde_json::to_string(v).unwrap()).unwrap();
    }

    #[derive(Default)]
    pub(crate) struct ZStub {
        pub(crate) program: Option<String>,
        pub(crate) stan: Value,
        pub(crate) czekajace: Vec<PathBuf>,
        pub(crate) zyje: bool,
        pub(crate) rpc: Option<Value>,
        pub(crate) blokada: bool,
        pub(crate) dzierzawa: Option<bool>,
        pub(crate) terminal: bool,
        pub(crate) ostatni: f64,
        pub(crate) tlo: Vec<Value>,
        pub(crate) proces_tury: bool,
        pub(crate) sygnaly: RefCell<Vec<(i64, String)>>,
    }

    impl Wywolania for ZStub {
        fn bezpieczna(&self, surowa: &str, dom: Option<&Path>) -> Result<Option<PathBuf>, Blad> {
            BrakZaleznosci.bezpieczna(surowa, dom)
        }
        fn wpis_z(&self, klucz: &str, surowy: &Value, dom: Option<&Path>) -> Result<Option<Wpis>, Blad> {
            BrakZaleznosci.wpis_z(klucz, surowy, dom)
        }
        fn wpisy(&self, dane: &Path, dom: Option<&Path>) -> Result<Vec<(String, Wpis)>, Blad> {
            BrakZaleznosci.wpisy(dane, dom)
        }
        fn program_omp(&self) -> Result<Option<String>, Blad> {
            Ok(self.program.clone())
        }
        fn plik_sesji(&self, w: &Wpis) -> Result<Option<PathBuf>, Blad> {
            BrakZaleznosci.plik_sesji(w)
        }
        fn czytaj_stan(&self, _w: &Wpis) -> Result<Value, Blad> {
            if self.stan.is_object() {
                Ok(self.stan.clone())
            } else {
                Ok(Value::Object(Map::new()))
            }
        }
        fn zapisz_atomowo(&self, plik: &Path, dane: &Value) -> Result<(), Blad> {
            BrakZaleznosci.zapisz_atomowo(plik, dane)
        }
        fn zyje(&self, _pid: &Value) -> bool {
            self.zyje
        }
        fn log(&self, w: &Wpis, tekst: &str) -> Result<(), Blad> {
            BrakZaleznosci.log(w, tekst)
        }
        fn czekajace(&self, _w: &Wpis) -> Result<Vec<PathBuf>, Blad> {
            Ok(self.czekajace.clone())
        }
        fn ostatni_ruch_s(&self, _w: &Wpis) -> Result<f64, Blad> {
            Ok(self.ostatni)
        }
        fn terminal_w_tle(&self, _pid: &Value, _p: Przerwanie<'_>) -> Result<bool, Blad> {
            Ok(self.terminal)
        }
        fn dzierzawa(&self, _w: &Wpis, _pamiec: f64, _teraz: f64, _p: Przerwanie<'_>) -> Result<Option<bool>, Blad> {
            Ok(self.dzierzawa)
        }
        fn blokada_zajeta(&self, _w: &Wpis) -> Result<bool, Blad> {
            Ok(self.blokada)
        }
        fn proces_skrzynki(&self, _w: &Wpis, _s: Option<&Value>) -> Result<Option<Value>, Blad> {
            Ok(self.rpc.clone())
        }
        fn w_tle(&self, _w: &Wpis) -> Result<Vec<Value>, Blad> {
            Ok(self.tlo.clone())
        }
        fn proces_tury(&self, _w: &Wpis, _pid: &Value, _silnik: &str, _p: Przerwanie<'_>) -> Result<bool, Blad> {
            Ok(self.proces_tury)
        }
        fn stan(&self, _w: &Wpis, _teraz: f64, _p: Przerwanie<'_>) -> Result<Value, Blad> {
            if self.stan.is_object() {
                Ok(self.stan.clone())
            } else {
                Ok(Value::Object(Map::new()))
            }
        }
        fn sygnal(
            &self,
            _w: &Wpis,
            _pid: &Value,
            sig: i64,
            kto: &str,
            _dlaczego: &str,
            _grupa: bool,
        ) -> Result<bool, Blad> {
            self.sygnaly.borrow_mut().push((sig, kto.to_owned()));
            Ok(true)
        }
        fn podsumowanie_sesji(&self, w: &Wpis) -> Result<Value, Blad> {
            BrakZaleznosci.podsumowanie_sesji(w)
        }
        fn silnik_skrzynki(&self, w: &Wpis) -> Result<Value, Blad> {
            BrakZaleznosci.silnik_skrzynki(w)
        }
        fn zapisz_silnik(&self, w: &Wpis, zmiany: &Value) -> Result<Value, Blad> {
            BrakZaleznosci.zapisz_silnik(w, zmiany)
        }
        fn obudz(&self, w: &Wpis) -> Result<(), Blad> {
            BrakZaleznosci.obudz(w)
        }
        fn opcje_skrzynki(&self, w: &Wpis) -> Result<Value, Blad> {
            BrakZaleznosci.opcje_skrzynki(w)
        }
        fn model_skrzynki(&self, w: &Wpis) -> Result<String, Blad> {
            BrakZaleznosci.model_skrzynki(w)
        }
        fn myslenie_z_argumentow(&self, arg: &[String]) -> String {
            BrakZaleznosci.myslenie_z_argumentow(arg)
        }
        fn nazwa_komendy(&self, nazwa: &str, w: Option<&Wpis>) -> Result<String, Blad> {
            BrakZaleznosci.nazwa_komendy(nazwa, w)
        }
        fn wyslij(
            &self,
            w: &Wpis,
            tekst: &str,
            klucz: &str,
            media: &[String],
            dodatki: &Map<String, Value>,
        ) -> Result<Value, Blad> {
            BrakZaleznosci.wyslij(w, tekst, klucz, media, dodatki)
        }
    }

    #[test]
    fn test_bezpieczna() {
        let k = Katalog::nowy();
        let dom = k.sciezka();
        let ok = dom.join("skrzynka");
        let ok_rozw = system::pathlib(system::realpath(ok.as_os_str()).unwrap().as_os_str());
        assert_eq!(
            bezpieczna(ok.to_str().unwrap(), Some(dom)).unwrap(),
            Some(ok_rozw.clone())
        );
        assert_eq!(bezpieczna("/etc/skrzynka", Some(dom)).unwrap(), None);
        assert_eq!(bezpieczna("", Some(dom)).unwrap(), None);
        assert_eq!(bezpieczna("wzgledna", Some(dom)).unwrap(), None);
        // `~` znaczy podany dom, także gdy HOME procesu wskazuje gdzie indziej (proces agenta ma tam dom profilu)
        assert_eq!(bezpieczna("~/skrzynka", Some(dom)).unwrap(), Some(ok_rozw.clone()));
        assert_eq!(bezpieczna("~", Some(dom)).unwrap().as_deref(), ok_rozw.parent());
        assert_eq!(bezpieczna("~konto-ktorego-nie-ma/skrzynka", Some(dom)).unwrap(), None);
        #[cfg(unix)]
        {
            let link = dom.join("link");
            std::os::unix::fs::symlink("/tmp", &link).unwrap();
            assert_eq!(
                bezpieczna(link.join("sesje").to_str().unwrap(), Some(dom)).unwrap(),
                None
            );
        }
    }

    #[test]
    fn test_arg_i_program_narzedzi() {
        assert_eq!(arg("/inne/skrypt.py"), "/inne/skrypt.py");
        let k = Katalog::nowy();
        let venvs = k.sciezka().join("venvs");
        let nowy = venvs.join("narzedzia-7a424e7199dd").join("bin").join("python");
        fs::create_dir_all(nowy.parent().unwrap()).unwrap();
        fs::write(&nowy, "").unwrap();
        let stary = format!("{}/narzedzia-bcc37257827c/bin/python", venvs.display());
        assert_eq!(
            program_narzedzi(&stary).unwrap(),
            format!("{}/bin/python", venvs.join("narzedzia-7a424e7199dd").display())
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(venvs.join("narzedzia-7a424e7199dd"), venvs.join("narzedzia")).unwrap();
            assert_eq!(
                program_narzedzi(&stary).unwrap(),
                format!("{}/narzedzia/bin/python", venvs.display())
            );
        }
        assert_eq!(
            program_narzedzi(nowy.to_str().unwrap()).unwrap(),
            nowy.to_string_lossy().into_owned()
        );
        assert_eq!(program_narzedzi("/inne/skrypt.py").unwrap(), "/inne/skrypt.py");
    }

    #[test]
    fn test_wpis_z_i_wpisy_rozmowcy() {
        let k = Katalog::nowy();
        let dom = k.sciezka();
        let skrzynka = dom.join("k").join("skrzynka");
        let sesje = dom.join("k").join("sesje");
        let surowy = json!({
            "nazwa": "Kernel",
            "skrzynka": skrzynka.to_str().unwrap(),
            "czat": "-1001",
            "watek": "7",
            "panel": {
                "zaplecze": "omp",
                "sesje": sesje.to_str().unwrap(),
                "sesja": "01a13b13-14db",
                "cwd": dom.to_str().unwrap(),
                "omp_arg": ["--no-context-files", "--append-system-prompt", "~/k/system.md"],
                "kolejnosc": 2,
                "komendy": {
                    "Kolejka": {"opis": "Otwarte", "polecenie": ["/bin/echo", "ok"]},
                    "compress": {"polecenie": ["x"]},
                    "zła nazwa": {"polecenie": ["x"]},
                    "pusta": {"polecenie": []}
                }
            }
        });
        let w = wpis_z("gpu", &surowy, Some(dom), &BrakZaleznosci).unwrap().unwrap();
        assert_eq!(w.klucz, "gpu");
        assert_eq!(w.nazwa, "Kernel");
        assert_eq!(w.kolejnosc, 2);
        assert_eq!(w.blad, "");
        assert_eq!(w.sesja, "01a13b13-14db");
        assert!(w.omp_arg.last().unwrap().ends_with("k/system.md"));
        assert!(w.komendy_wpisu.get("kolejka").is_some());
        assert!(w.komendy_wpisu.get("compress").is_none());
        assert!(w.komendy_wpisu.get("pusta").is_none());
        let zly = json!({"skrzynka": "/etc/skrzynka", "panel": {"zaplecze": "omp", "sesje": sesje.to_str().unwrap(), "sesja": "01a13b13-14db"}});
        let wz = wpis_z("zly", &zly, Some(dom), &BrakZaleznosci).unwrap().unwrap();
        assert_eq!(wz.blad, "niebezpieczna ścieżka");
        assert_eq!(
            wpis_z(
                "x",
                &json!({"panel": {"zaplecze": "hermes"}}),
                Some(dom),
                &BrakZaleznosci
            )
            .unwrap()
            .map(|w| w.klucz),
            None
        );
        let konfig = dom.join("jarvo").join("konfig");
        fs::create_dir_all(&konfig).unwrap();
        let sesje_json = json!({
            "GPU": surowy,
            "op": {
                "nazwa": "Operator",
                "skrzynka": dom.join("op").join("skrzynka").to_str().unwrap(),
                "panel": {"zaplecze": "omp", "sesje": dom.join("op").join("sesje").to_str().unwrap(),
                          "sesja": "01a13b13-14db", "kolejnosc": 0, "potwierdzenia": true}
            }
        });
        zapisz_json(&konfig.join(PLIK_KONFIGURACJI), &sesje_json);
        let lista = wpisy(dom, Some(dom), &BrakZaleznosci).unwrap();
        assert_eq!(
            lista.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            vec!["gpu", "op"]
        );
        let rozm = rozmowcy(dom, Some(dom), &BrakZaleznosci).unwrap();
        assert_eq!(rozm.len(), 2);
        assert_eq!(rozm[0].get("klucz").and_then(Value::as_str), Some("op"));
        assert_eq!(rozm[0].get("potwierdzenia"), Some(&Value::Bool(true)));
    }

    #[test]
    fn test_sekrety_odswiez_odcisk_env() {
        let k = Katalog::nowy();
        let dom = k.sciezka();
        let plik = dom.join("konfig").join("numes.env");
        fs::create_dir_all(plik.parent().unwrap()).unwrap();
        fs::write(
            &plik,
            "# konto\nEMAIL=a@b.pl\nexport NUMES_API_KEY='nk-123'\nZLA LINIA\n",
        )
        .unwrap();
        let mut w = wpis_testowy(&k);
        w.sekrety = vec![("NUMES_API_KEY".to_owned(), plik.clone())];
        assert_eq!(
            env_sekretow(&w),
            vec![("NUMES_API_KEY".to_owned(), "nk-123".to_owned())]
        );
        let odcisk = odcisk_sekretow(&w);
        assert_eq!(odcisk.len(), 1);
        assert!(odcisk[0].3 > 0);
        let konfig = dom.join("jarvo").join("konfig").join(PLIK_KONFIGURACJI);
        let surowy = json!({"gpu": {"nazwa": "Kernel", "skrzynka": w.skrzynka.as_ref().unwrap().to_str().unwrap(), "panel": {
            "zaplecze": "omp", "sesje": w.sesje.as_ref().unwrap().to_str().unwrap(), "sesja": w.sesja,
            "sekrety": {"NUMES_API_KEY": plik.to_str().unwrap(), "ZLY": "/etc/passwd", "zla nazwa": plik.to_str().unwrap()}
        }}});
        zapisz_json(&konfig, &surowy);
        w.konfig = Some(konfig);
        assert!(odswiez_sekrety(&mut w, Some(dom), &BrakZaleznosci).unwrap());
        assert_eq!(w.sekrety.len(), 1);
        assert_eq!(w.sekrety[0].0, "NUMES_API_KEY");
    }

    #[test]
    fn test_program_omp_i_blokada() {
        let k = Katalog::nowy();
        let dom = k.sciezka();
        assert_eq!(
            program_omp_z(Some(OsStr::new("/x/omp")), None, dom).as_deref(),
            Some("/x/omp")
        );
        assert_eq!(
            program_omp_z(Some(OsStr::new("")), Some(OsStr::new("/y/omp")), dom).as_deref(),
            Some("/y/omp")
        );
        let zapas = dom.join(".local").join("bin").join("omp");
        fs::create_dir_all(zapas.parent().unwrap()).unwrap();
        fs::write(&zapas, "").unwrap();
        assert_eq!(
            program_omp_z(None, None, dom),
            Some(zapas.to_string_lossy().into_owned())
        );
        assert!(program_omp().is_ok());
        let w = wpis_testowy(&k);
        assert!(!blokada_zajeta(&w).unwrap());
        let blok = skrzynka_path(&w).unwrap().join("sesja.lock");
        fs::create_dir_all(blok.parent().unwrap()).unwrap();
        fs::write(&blok, "").unwrap();
        let zamek = jarvo_fundament::przenosne::Zamek::new(&blok, false);
        let trzymana = zamek.zajmij(&mut || Ok(())).unwrap();
        assert_eq!(blokada_zajeta(&w).unwrap(), cfg!(unix));
        drop(trzymana);
        assert!(!blokada_zajeta(&w).unwrap());
    }

    #[test]
    fn test_czytaj_zapisz_stan_i_atomowo() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        assert_eq!(czytaj_stan(&w).unwrap(), Value::Object(Map::new()));
        let s = zapisz_stan(&w, &json!({"tura": {"id": "t1"}}), &BrakZaleznosci).unwrap();
        assert_eq!(
            s.get("tura").and_then(|v| v.get("id")).and_then(Value::as_str),
            Some("t1")
        );
        let s2 = zapisz_stan(&w, &json!({"limit": null}), &BrakZaleznosci).unwrap();
        assert_eq!(
            s2.get("tura").and_then(|v| v.get("id")).and_then(Value::as_str),
            Some("t1")
        );
        let plik = skrzynka_path(&w).unwrap().join("proba.json");
        zapisz_atomowo(&plik, &json!({"a": 1, "b": "ż"})).unwrap();
        let tekst = fs::read_to_string(&plik).unwrap();
        let nowa_linia = if cfg!(windows) { "\r\n" } else { "\n" };
        assert!(tekst.contains(&format!("{nowa_linia} \"a\": 1,")));
        assert!(tekst.contains("\"b\": \"ż\""));
        assert!(tekst.ends_with(nowa_linia));
        let wczytane: Value = jarvo_fundament::json::loads(&tekst).unwrap();
        assert_eq!(wczytane.get("a"), Some(&Value::from(1)));
    }

    #[test]
    fn test_zyje_log_sygnal_konca() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        assert!(!zyje(&Value::Null));
        assert!(!zyje(&Value::from(0)));
        assert!(!zyje(&Value::from(-1)));
        assert!(!zyje(&Value::from("")));
        assert!(zyje(&Value::from(std::process::id() as i64)));
        log(&w, "próba").unwrap();
        let tekst = fs::read_to_string(skrzynka_path(&w).unwrap().join("sesja.log")).unwrap();
        let nowa_linia = if cfg!(windows) { "\r\n" } else { "\n" };
        assert!(tekst.contains(&format!(" próba{nowa_linia}")));
        assert_eq!(sygnal_konca(Some(-15.0)).as_deref(), Some("SIGTERM"));
        assert_eq!(sygnal_konca(Some(130.0)).as_deref(), Some("SIGINT"));
        assert_eq!(sygnal_konca(Some(-9.0)).as_deref(), cfg!(unix).then_some("SIGKILL"));
        assert_eq!(sygnal_konca(Some(128.0 + 15.0)).as_deref(), Some("SIGTERM"));
        assert_eq!(sygnal_konca(Some(0.0)), None);
        assert_eq!(nazwa_sygnalu(15), "SIGTERM");
        assert_eq!(nazwa_sygnalu(40), "SIG40");
        assert!(!sygnal(&w, &Value::from(2_000_000_000), 15, "test", "powód", false).unwrap());
        let tekst = fs::read_to_string(skrzynka_path(&w).unwrap().join("sesja.log")).unwrap();
        assert!(tekst.contains("sygnał SIGTERM dla omp 2000000000 od test"));
    }

    #[test]
    fn test_nadawca_sygnalu() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let skrzynka = skrzynka_path(&w).unwrap();
        fs::create_dir_all(&skrzynka).unwrap();
        let plik = skrzynka.join("sesja.log");
        fs::write(
            &plik,
            "2026-12-21 10:00:00 sygnał SIGTERM dla omp 123 od ktoś (pid 1: x): powód\n\
             2026-12-21 10:05:00 sygnał SIGKILL dla omp 123 od inny (pid 1: x): powód2\n",
        )
        .unwrap();
        let wynik = nadawca_sygnalu(&w, 123, 0.0).unwrap();
        assert!(wynik.unwrap().starts_with("SIGKILL od inny"));
        let wynik2 = nadawca_sygnalu(&w, 999, 0.0).unwrap();
        assert_eq!(wynik2, None);
    }

    /// Odczyt ostatnich 256 KB może zacząć się w środku linii, więc 19. bajt bywa w środku polskiej litery.
    #[test]
    fn polska_litera_na_granicy_daty_nie_wywraca_odczytu_logu() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        fs::write(
            skrzynka_path(&w).unwrap().join("sesja.log"),
            "ąąąąąąąąąąąą\n2026-12-21 10:05:00 sygnał SIGKILL dla omp 123 od inny (pid 1: x): powód\n",
        )
        .unwrap();
        let wynik = nadawca_sygnalu(&w, 123, 0.0).unwrap();
        assert!(wynik.unwrap().starts_with("SIGKILL od inny"));
    }

    #[test]
    fn dwa_wybory_naraz_w_jednej_sesji_zostaja_oba() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        for nr in 0..200 {
            let model = format!("anthropic/{nr}");
            let myslenie = if nr % 2 == 0 { "high" } else { "low" };
            std::thread::scope(|s| {
                let a = s.spawn(|| ustaw_model_skrzynki(&w, &model, &BrakZaleznosci));
                let b = s.spawn(|| ustaw_opcje_skrzynki(&w, &json!({"myslenie": myslenie}), &BrakZaleznosci));
                a.join().unwrap().unwrap();
                b.join().unwrap().unwrap();
            });
            assert_eq!(
                wybor_skrzynki(&w).unwrap(),
                json!({"model": model, "myslenie": myslenie})
            );
        }
    }

    /// Na Windows bez nazwy w tabeli była dziewiątka, więc zawieszone omp nie ginęło; tu ten sam los miał SIGUSR1
    /// (ma go każdy Unix, a sygnały powyżej 31 tylko Linux).
    #[test]
    fn sygnal_bez_nazwy_w_tabeli_tez_konczy_proces() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        #[cfg(windows)]
        let (program, arg, sig) = ("ping", "-n 60 127.0.0.1", 9);
        #[cfg(unix)]
        let (program, arg, sig) = ("sleep", "60", libc::SIGUSR1);
        let mut proces = std::process::Command::new(program)
            .args(arg.split(' '))
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let wynik = sygnal(&w, &Value::from(proces.id()), sig.into(), "test", "powód", false);
        let _ = proces.kill();
        let status = proces.wait().unwrap();
        assert!(wynik.unwrap());
        #[cfg(unix)]
        assert_eq!(std::os::unix::process::ExitStatusExt::signal(&status), Some(sig));
        #[cfg(windows)]
        assert_eq!(status.code(), Some(9));
    }

    #[test]
    fn test_czekajace_plik_sesji_ostatni_ruch() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let nowe = skrzynka_path(&w).unwrap().join("nowe");
        fs::create_dir_all(&nowe).unwrap();
        fs::write(nowe.join("b.json"), "{}").unwrap();
        fs::write(nowe.join("a.json"), "{}").unwrap();
        fs::write(nowe.join(".budzik"), "1").unwrap();
        let lista = czekajace(&w).unwrap();
        assert_eq!(lista.len(), 2);
        assert!(lista[0].ends_with("a.json"));
        let sesje = w.sesje.as_ref().unwrap();
        let p1 = sesje.join(format!("2026_{}.jsonl", w.sesja));
        let p2 = sesje.join(format!("0000_{}.jsonl", w.sesja));
        fs::write(&p1, "{}\n").unwrap();
        assert_eq!(plik_sesji(&w).unwrap(), Some(p1.clone()));
        fs::write(&p2, "{}\n").unwrap();
        assert_eq!(plik_sesji(&w).unwrap(), Some(p1));
        let ruch = ostatni_ruch_s(&w, &BrakZaleznosci).unwrap();
        assert!(ruch.is_finite());
        let mut bez = Wpis::nowy("x", "X");
        bez.sesje = Some(k.sciezka().join("brak"));
        bez.sesja = "abcdef".to_owned();
        assert_eq!(plik_sesji(&bez).unwrap(), None);
        assert!(ostatni_ruch_s(&bez, &BrakZaleznosci).unwrap().is_infinite());
    }

    #[test]
    fn test_terminal_w_tle_falsy() {
        let mut p = || -> io::Result<()> { Ok(()) };
        assert!(!terminal_w_tle(&Value::Null, &mut p).unwrap());
        assert!(!terminal_w_tle(&Value::from(0), &mut p).unwrap());
        assert_eq!(rodzic_procesu(-1), 0);
    }

    #[test]
    fn test_model_i_opcje_skrzynki() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        assert_eq!(model_skrzynki(&w).unwrap(), "");
        ustaw_model_skrzynki(&w, "anthropic/claude-opus-5", &BrakZaleznosci).unwrap();
        assert_eq!(model_skrzynki(&w).unwrap(), "anthropic/claude-opus-5");
        let opcje = ustaw_opcje_skrzynki(&w, &json!({"myslenie": "high", "fast": true}), &BrakZaleznosci).unwrap();
        assert_eq!(opcje.get("myslenie").and_then(Value::as_str), Some("high"));
        assert_eq!(opcje.get("fast"), Some(&Value::Bool(true)));
        assert_eq!(opcje_skrzynki(&w).unwrap(), opcje);
        let blad = ustaw_opcje_skrzynki(&w, &json!({"myslenie": "bardzo"}), &BrakZaleznosci);
        assert!(blad.is_err());
        assert_eq!(
            opcje_skrzynki(&w).unwrap().get("myslenie").and_then(Value::as_str),
            Some("high")
        );
        let _ = ustaw_opcje_skrzynki(&w, &json!({"myslenie": "", "fast": null}), &BrakZaleznosci).unwrap();
        assert_eq!(opcje_skrzynki(&w).unwrap(), json!({"myslenie": "", "fast": null}));
        ustaw_model_skrzynki(&w, "", &BrakZaleznosci).unwrap();
        assert!(!k.sciezka().join("skrzynka").join(PLIK_MODELU).exists());
        assert_eq!(
            myslenie_z_argumentow(&["--thinking".to_owned(), "high".to_owned()]),
            "high"
        );
        assert_eq!(myslenie_z_argumentow(&["--thinking=xhigh".to_owned()]), "xhigh");
        assert_eq!(myslenie_z_argumentow(&["--model".to_owned(), "x".to_owned()]), "");
        let mut w2 = wpis_testowy(&k);
        w2.omp_arg = vec!["--model".to_owned(), "stary".to_owned(), "--x".to_owned()];
        ustaw_model_skrzynki(&w2, "nowy", &BrakZaleznosci).unwrap();
        assert_eq!(
            argumenty_tury(&w2, &BrakZaleznosci).unwrap(),
            vec!["--x", "--model", "nowy"]
        );
    }
}

#[cfg(test)]
mod testy_drugie {
    use super::testy::*;
    use super::*;
    use chrono::Local;
    use jarvo_fundament::testowe::Katalog;
    use serde_json::json;
    use std::io;

    pub(crate) fn wpis_testowy(k: &Katalog) -> Wpis {
        let mut w = Wpis::nowy("gpu", "Kernel");
        w.skrzynka = Some(k.sciezka().join("skrzynka"));
        w.sesje = Some(k.sciezka().join("sesje"));
        w.sesja = "01a13b13-14db".to_owned();
        fs::create_dir_all(w.sesje.as_ref().unwrap()).unwrap();
        katalogi_wpisu(&w).unwrap();
        w
    }

    pub(crate) fn zapisz_json(p: &Path, v: &Value) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, serde_json::to_string(v).unwrap()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn proces_na_zapas_nie_robi_z_sesji_uzywanej() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let doba = Duration::from_secs(86_400);
        let skrzynka = skrzynka_path(&w).unwrap();
        let zrobione = skrzynka.join("zrobione");
        fs::create_dir_all(&zrobione).unwrap();
        let dawno = std::time::SystemTime::now() - 2 * doba;
        fs::File::open(&zrobione).unwrap().set_modified(dawno).unwrap();
        // start procesu na zapas przepisuje licznik, choć nikt nic nie wysłał
        fs::write(skrzynka.join(PLIK_LICZNIKA), "{}").unwrap();
        assert!(!uzywana_od(&w, doba));
        fs::write(zrobione.join("panel-k1.json"), "{}").unwrap();
        assert!(uzywana_od(&w, doba));
    }

    #[test]
    fn test_podsumowanie_sesji_i_liczba() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        wyczysc_podsumowania();
        let teraz = Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string();
        let plik = w.sesje.as_ref().unwrap().join(format!("2026_{}.jsonl", w.sesja));
        let linie = [
            json!({"type": "message", "id": "a", "parentId": null, "timestamp": teraz,
                   "message": {"role": "assistant", "provider": "anthropic", "model": "claude-opus-5",
                               "usage": {"input": 10, "output": 20, "cacheRead": 100, "cacheWrite": 5,
                                         "cost": {"total": 0.25}}}}),
            json!({"type": "message", "id": "b", "parentId": "a", "timestamp": teraz,
                   "message": {"role": "assistant", "provider": "anthropic", "model": "claude-sonnet-5",
                               "usage": {"input": 1, "output": 2, "cacheRead": 300, "cacheWrite": 0,
                                         "cost": {"total": 0.05}}}}),
        ];
        let mut tekst = String::new();
        for v in &linie {
            tekst.push_str(&serde_json::to_string(v).unwrap());
            tekst.push('\n');
        }
        fs::write(&plik, tekst).unwrap();
        let s = podsumowanie_sesji(&w, &BrakZaleznosci).unwrap();
        assert_eq!(s.get("odpowiedzi").and_then(Value::as_i64), Some(2));
        assert_eq!(s.get("wejscie").and_then(Value::as_i64), Some(11));
        assert_eq!(s.get("wyjscie").and_then(Value::as_i64), Some(22));
        assert_eq!(s.get("kontekst").and_then(Value::as_i64), Some(301));
        assert_eq!(s.get("model").and_then(Value::as_str), Some("claude-sonnet-5"));
        assert!((s.get("koszt").and_then(Value::as_f64).unwrap() - 0.30).abs() < 1e-9);
        assert!((s.get("koszt_dzis").and_then(Value::as_f64).unwrap() - 0.30).abs() < 1e-9);
        let s2 = podsumowanie_sesji(&w, &BrakZaleznosci).unwrap();
        assert_eq!(s2.get("odpowiedzi").and_then(Value::as_i64), Some(2));
        let zmiana = json!({"type": "compaction", "id": "c1", "parentId": "b", "timestamp": teraz,
                            "tokensBefore": 5000, "tokensAfter": 1200});
        let mut f = fs::OpenOptions::new().append(true).open(&plik).unwrap();
        use std::io::Write;
        writeln!(f, "{}", serde_json::to_string(&zmiana).unwrap()).unwrap();
        let s3 = podsumowanie_sesji(&w, &BrakZaleznosci).unwrap();
        assert_eq!(s3.get("kontekst").and_then(Value::as_i64), Some(1200));
        assert_eq!(
            s3.get("kompresja").and_then(|v| v.get("przed")).and_then(Value::as_i64),
            Some(5000)
        );
        assert_eq!(liczba_json(&json!({"x": 12.9, "b": true}), "x"), 12);
        assert_eq!(liczba_json(&json!({"b": true}), "b"), 0);
        assert_eq!(liczba_json(&json!({}), "brak"), 0);
    }

    #[test]
    fn test_pomocnicze_podsumowania() {
        assert_eq!(podsumowanie_puste().get("odpowiedzi"), Some(&Value::from(0)));
        assert_eq!(epoka("2026-12-21T10:00:00+00:00"), 1797847200.0);
        assert_eq!(epoka("zle"), 0.0);
        let linia = br#"{"type":"message","id":"a","parentId":null,"message":{"role":"assistant"}}"#;
        let mut s = StanSesji::nowy(0);
        assert_eq!(wpis_drzewa(&mut s, linia), Some(id_wezla("a")));
        assert_eq!(
            napis_po(br#"xx"model":"m1","usage":{"a":1}"#, br#""model":""#, 100),
            "m1"
        );
        assert_eq!(bez_tury(0, &json!({"najstarsza_s": 5})), "wolny");
        assert_eq!(bez_tury(1, &json!({"najstarsza_s": 5})), "pracuje");
        assert_eq!(bez_tury(1, &json!({"najstarsza_s": 35})), "kolejka");
    }

    /// Kontekst i kompresja z aktywnej gałęzi: porzucona gałąź się nie liczy, a urwany rodzic niczego nie zeruje.
    #[test]
    fn podsumowanie_liczy_aktywna_galaz() {
        let odpowiedz = |id: &str, rodzic: Option<&str>, wejscie: i64| {
            json!({"type": "message", "id": id, "parentId": rodzic,
                   "message": {"role": "assistant", "usage": {"input": wejscie, "cacheRead": 5}}})
        };
        let kompresja = |id: &str, rodzic: &str| json!({"type": "compaction", "id": id, "parentId": rodzic, "tokensBefore": 900, "tokensAfter": 70});
        let policz = |wpisy: &[Value]| {
            let mut s = StanSesji::nowy(0);
            for w in wpisy {
                dolicz(&mut s, w.to_string().as_bytes());
            }
            na_galezi(&mut s);
            (s.wynik.kontekst, s.wynik.kompresja.map(|k| liczba_json(&k, "przed")))
        };
        let a = odpowiedz("a", None, 10);
        assert_eq!(policz(std::slice::from_ref(&a)), (15, None));
        let galaz = [a.clone(), kompresja("b", "a"), odpowiedz("c", Some("a"), 40)];
        assert_eq!(policz(&galaz[..2]), (70, Some(900)));
        assert_eq!(policz(&galaz), (45, None), "powrót przed kompresję");
        let urwana = [a, kompresja("b", "a"), odpowiedz("c", Some("nieznany"), 40)];
        assert_eq!(policz(&urwana), (45, Some(900)));
    }

    #[test]
    fn test_silniki_i_obce_tury() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        assert_eq!(
            silnik_skrzynki(&w).unwrap(),
            json!({"silnik": "omp", "sesja_obca": "", "omp_wie_do": 0})
        );
        let s = ustaw_silnik(&w, "grok", &BrakZaleznosci).unwrap();
        assert_eq!(s.get("silnik").and_then(Value::as_str), Some("grok"));
        assert_eq!(
            silnik_skrzynki(&w).unwrap().get("silnik").and_then(Value::as_str),
            Some("grok")
        );
        assert_eq!(
            ustaw_silnik(&w, "OMP", &BrakZaleznosci).unwrap(),
            json!({"silnik": "omp", "sesja_obca": "", "omp_wie_do": 0})
        );
        assert!(ustaw_silnik(&w, "claude", &BrakZaleznosci).is_err());
        let skrzynka = skrzynka_path(&w).unwrap();
        fs::create_dir_all(&skrzynka).unwrap();
        fs::write(skrzynka.join(PLIK_OBCYCH), "{\"a\": 1}\nzepsute\n[1, 2]\n{\"b\": 2}\n").unwrap();
        let obce = obce_tury(&w).unwrap();
        assert_eq!(obce.len(), 2);
        let mut w2 = w.clone();
        w2.silniki = json!({"agy": {"program": "agy", "model": "x"}, "zle": 1});
        assert_eq!(konfig_silnika(&w2, "agy"), json!({"program": "agy", "model": "x"}));
        assert_eq!(konfig_silnika(&w2, "zle"), json!({}));
        assert_eq!(konfig_silnika(&w2, "brak"), json!({}));
    }

    #[test]
    fn test_proces_skrzynki_i_plik_klucza() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let skrzynka = skrzynka_path(&w).unwrap();
        fs::create_dir_all(&skrzynka).unwrap();
        zapisz_json(
            &skrzynka.join("stan.json"),
            &json!({"rpc": {"pid": std::process::id(), "skrzynka": std::process::id(), "od": 5}}),
        );
        let rpc = proces_skrzynki(&w, None, &BrakZaleznosci).unwrap().unwrap();
        assert_eq!(rpc.get("od"), Some(&Value::from(5)));
        let brak = proces_skrzynki(
            &w,
            Some(&json!({"rpc": {"pid": 0, "skrzynka": 0, "od": 5}})),
            &BrakZaleznosci,
        )
        .unwrap();
        assert_eq!(brak, None);
        assert_eq!(plik_klucza("k1").unwrap(), "panel-k1.json");
        assert!(plik_klucza("../zly").is_err());
    }

    #[test]
    fn test_stan_i_przebieg() {
        let k = Katalog::nowy();
        let mut w = wpis_testowy(&k);
        let mut przerw = || -> io::Result<()> { Ok(()) };
        let z = ZStub {
            program: None,
            ..Default::default()
        };
        let s = stan(&w, 1000.0, &mut przerw, &z).unwrap();
        assert_eq!(s.get("stan").and_then(Value::as_str), Some("offline"));
        w.blad = "zły wpis".to_owned();
        assert_eq!(
            stan(&w, 1000.0, &mut przerw, &z)
                .unwrap()
                .get("powod")
                .and_then(Value::as_str),
            Some("zły wpis")
        );
        w.blad.clear();
        if cfg!(windows) {
            let z = ZStub {
                program: Some("omp".to_owned()),
                stan: json!({"tura": {"id": "t1", "pid": 7}}),
                zyje: true,
                ..Default::default()
            };
            let s = stan(&w, 1000.0, &mut przerw, &z).unwrap();
            assert_eq!(s["stan"], "offline");
            assert_eq!(s["powod"], "blokada plików tylko na Linuksie i macOS");
            assert_eq!(s["tura"], Value::Null);
        } else {
            let z = ZStub {
                program: Some("omp".to_owned()),
                stan: json!({"tura": {"id": "t1", "pid": 7, "start": 1.0, "klucze": ["k1"]}}),
                zyje: true,
                ..Default::default()
            };
            let s = stan(&w, 1000.0, &mut przerw, &z).unwrap();
            assert_eq!(s.get("stan").and_then(Value::as_str), Some("pracuje"));
            let tura = s.get("tura").unwrap();
            assert_eq!(tura.get("id").and_then(Value::as_str), Some("t1"));
            assert!(tura.get("sama").is_some());
            let z = ZStub {
                program: Some("omp".to_owned()),
                stan: json!({"limit": {"do": 4_000_000_000.0}}),
                ..Default::default()
            };
            let s = stan(&w, 1000.0, &mut przerw, &z).unwrap();
            assert_eq!(s.get("stan").and_then(Value::as_str), Some("limit"));
            assert!(
                s.get("powod")
                    .and_then(Value::as_str)
                    .unwrap()
                    .starts_with("limit konta do ")
            );
            let z = ZStub {
                program: Some("omp".to_owned()),
                rpc: Some(json!({"pid": 1, "skrzynka": 2, "od": 9})),
                zyje: true,
                ..Default::default()
            };
            let s = stan(&w, 1000.0, &mut przerw, &z).unwrap();
            assert_eq!(s.get("proces_od"), Some(&Value::from(9)));
            let z = ZStub {
                program: Some("omp".to_owned()),
                blokada: true,
                zyje: true,
                stan: json!({"skrzynka": {"pid": 9, "od": 1.0}}),
                ..Default::default()
            };
            let s = stan(&w, 1000.0, &mut przerw, &z).unwrap();
            assert_eq!(s.get("stan").and_then(Value::as_str), Some("pracuje"));
            let z = ZStub {
                program: Some("omp".to_owned()),
                blokada: true,
                zyje: true,
                terminal: true,
                ostatni: 100.0,
                stan: json!({"terminal": {"pid": 9, "od": 2.0}}),
                ..Default::default()
            };
            let s = stan(&w, 1000.0, &mut przerw, &z).unwrap();
            assert_eq!(s.get("stan").and_then(Value::as_str), Some("wolny"));
            assert_eq!(s.get("powod").and_then(Value::as_str), Some("terminal w tle"));
            let z = ZStub {
                program: Some("omp".to_owned()),
                blokada: true,
                zyje: true,
                terminal: true,
                ostatni: 1.0,
                stan: json!({"terminal": {"pid": 9, "od": 2.0}}),
                ..Default::default()
            };
            let s = stan(&w, 1000.0, &mut przerw, &z).unwrap();
            assert_eq!(s.get("stan").and_then(Value::as_str), Some("terminal"));
            assert_eq!(s.get("powod").and_then(Value::as_str), Some("terminal w tle, pracuje"));
            let z = ZStub {
                program: Some("omp".to_owned()),
                tlo: vec![json!({"opis": "wgranie 177", "od": 1})],
                ..Default::default()
            };
            let s = stan(&w, 1000.0, &mut przerw, &z).unwrap();
            assert_eq!(s.get("stan").and_then(Value::as_str), Some("w_tle"));
            assert_eq!(s.get("powod").and_then(Value::as_str), Some("wgranie 177"));
        }
        let z = ZStub {
            program: Some("omp".to_owned()),
            stan: json!({"stan": "pracuje", "tura": null}),
            ..Default::default()
        };
        let _ = wyslij(&w, "x", "k1", &[], &Map::new(), &BrakZaleznosci).unwrap();
        let pr = przebieg(&w, "k1", 1000.0, &mut przerw, &z).unwrap();
        assert_eq!(pr.get("stan").and_then(Value::as_str), Some("kolejka"));
        assert_eq!(pr.get("start"), Some(&Value::Bool(true)));
    }

    #[test]
    fn test_wyslij_dopisz_przebieg_ogon_wycofaj() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let r1 = wyslij(
            &w,
            "zrób test",
            "k1",
            &["/x/a.png".to_owned()],
            &Map::new(),
            &BrakZaleznosci,
        )
        .unwrap();
        assert_eq!(r1.get("nowy"), Some(&Value::Bool(true)));
        let r2 = wyslij(&w, "zrób test", "k1", &[], &Map::new(), &BrakZaleznosci).unwrap();
        assert_eq!(r2.get("nowy"), Some(&Value::Bool(false)));
        assert_eq!(r1.get("plik"), r2.get("plik"));
        let plik = skrzynka_path(&w).unwrap().join("nowe").join("panel-k1.json");
        let d: Value = jarvo_fundament::json::loads(&fs::read_to_string(&plik).unwrap()).unwrap();
        assert_eq!(d.get("zrodlo").and_then(Value::as_str), Some("panel"));
        assert_eq!(d.get("media"), Some(&json!(["/x/a.png"])));
        assert!(wyslij(&w, "x", "../zly", &[], &Map::new(), &BrakZaleznosci).is_err());
        let dop = dopisz(&w, "i jeszcze", "k2", &[], &BrakZaleznosci).unwrap();
        assert_eq!(dop.get("tryb").and_then(Value::as_str), Some("kolejka"));
        let d2: Value = jarvo_fundament::json::loads(
            &fs::read_to_string(skrzynka_path(&w).unwrap().join("nowe").join("panel-k2.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(d2.get("steer"), Some(&Value::Bool(true)));
        fs::create_dir_all(skrzynka_path(&w).unwrap().join("zrobione")).unwrap();
        let cel = skrzynka_path(&w).unwrap().join("zrobione").join("panel-k1.json");
        fs::rename(&plik, &cel).unwrap();
        zapisz_atomowo(&cel, &json!({"odpowiedz": "ok", "tura": "20261117-120000-abcdef"})).unwrap();
        let mut nic = || -> io::Result<()> { Ok(()) };
        let p = przebieg(&w, "k1", 0.0, &mut nic, &BrakZaleznosci).unwrap();
        assert_eq!(p.get("stan").and_then(Value::as_str), Some("gotowe"));
        assert_eq!(p.get("odpowiedz").and_then(Value::as_str), Some("ok"));
        fs::create_dir_all(skrzynka_path(&w).unwrap().join("bledy")).unwrap();
        fs::write(
            skrzynka_path(&w).unwrap().join("bledy").join("panel-k3.json"),
            r#"{"tura":"t","blad":"błąd"}"#,
        )
        .unwrap();
        let p = przebieg(&w, "k3", 0.0, &mut nic, &BrakZaleznosci).unwrap();
        assert_eq!(p.get("stan").and_then(Value::as_str), Some("blad"));
        assert_eq!(p.get("blad").and_then(Value::as_str), Some("błąd"));
        // Bez fcntl Python nie przenosi wiadomości, nadal oczekuje ona w kolejce.
        assert_eq!(wycofaj(&w, "k2", &BrakZaleznosci).unwrap(), cfg!(unix));
        let katalog = skrzynka_path(&w).unwrap();
        assert_eq!(katalog.join("wycofane").join("panel-k2.json").exists(), cfg!(unix));
        assert_eq!(katalog.join("nowe").join("panel-k2.json").exists(), cfg!(windows));
        assert!(!wycofaj(&w, "k2", &BrakZaleznosci).unwrap());
        let p = przebieg(&w, "k2", 0.0, &mut nic, &BrakZaleznosci).unwrap();
        assert_eq!(p["stan"], if cfg!(unix) { "zatrzymane" } else { "kolejka" });
        let tura = "20261117-120000-abcdef";
        let plik_tury = skrzynka_path(&w).unwrap().join("tura").join(format!("{tura}.jsonl"));
        fs::create_dir_all(plik_tury.parent().unwrap()).unwrap();
        fs::write(
            &plik_tury,
            "{\"typ\": \"delta\", \"tekst\": \"Ala\"}\n{\"typ\": \"narzedzie\", \"nazwa\": \"bash\"}\n{\"typ\": \"del",
        )
        .unwrap();
        let (z, od) = ogon(&w, tura, 0).unwrap();
        assert_eq!(z.len(), 2);
        let mut f = fs::OpenOptions::new().append(true).open(&plik_tury).unwrap();
        use std::io::Write;
        writeln!(f, "ta\", \"tekst\": \" ma\"}}").unwrap();
        let (z2, od2) = ogon(&w, tura, od).unwrap();
        assert_eq!(z2, vec![json!({"typ": "delta", "tekst": " ma"})]);
        assert_eq!(od2, plik_tury.metadata().unwrap().len() as i64);
        assert_eq!(ogon(&w, "../../etc/passwd", 0).unwrap(), (Vec::new(), 0));
        assert_eq!(rozmiar_tury(&w, tura), plik_tury.metadata().unwrap().len() as i64);
        assert_eq!(rozmiar_tury(&w, "../../x"), -1);
    }

    #[test]
    fn test_w_tle() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let katalog = skrzynka_path(&w).unwrap().join("w-tle");
        fs::create_dir_all(&katalog).unwrap();
        let pid = std::process::id();
        zapisz_json(
            &katalog.join(format!("{pid}.json")),
            &json!({"pid": pid, "opis": "wgranie 177", "od": 1}),
        );
        let tlo = w_tle(&w, &BrakZaleznosci).unwrap();
        assert_eq!(tlo.len(), 1);
        assert_eq!(tlo[0].get("opis").and_then(Value::as_str), Some("wgranie 177"));
        let martwy = katalog.join("0.json");
        zapisz_json(&martwy, &json!({"pid": 0, "opis": "x"}));
        assert_eq!(w_tle(&w, &BrakZaleznosci).unwrap().len(), 1);
        assert!(martwy.exists());
        let dawno = std::time::SystemTime::now() - std::time::Duration::from_secs(WPIS_PO_KONCU_S + 60);
        fs::File::options()
            .write(true)
            .open(&martwy)
            .unwrap()
            .set_modified(dawno)
            .unwrap();
        assert_eq!(w_tle(&w, &BrakZaleznosci).unwrap().len(), 1);
        assert!(!martwy.exists());
    }

    #[test]
    fn test_dzierzawa_z_pamieci() {
        wyczysc_dzierzawy();
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        {
            let mut mapa = DZIERZAWY.lock().unwrap();
            mapa.insert(
                w.sesja.clone(),
                WpisLease {
                    czas: 1000.0,
                    wynik: Some(false),
                    slad: None,
                },
            );
        }
        let mut nic = || -> io::Result<()> { Ok(()) };
        let z = ZStub::default();
        let wynik = dzierzawa(&w, 2.0, 1003.0, &mut nic, &z).unwrap();
        assert_eq!(wynik, Some(false));
        let wynik = dzierzawa(&w, 0.0, 1004.0, &mut nic, &z).unwrap();
        assert_eq!(wynik, None);
        assert_eq!(dlugosc_dzierzaw(), 1);
        wyczysc_dzierzawy();
        let _ = slad_sesji(&w, &BrakZaleznosci).unwrap();
    }

    #[test]
    fn test_proces_tury_i_zatrzymaj() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let mut nic = || -> io::Result<()> { Ok(()) };
        assert!(!proces_tury(&w, &Value::from(0), "", &mut nic).unwrap());
        assert!(!proces_tury(&w, &Value::from("zle"), "", &mut nic).unwrap());
        let z = ZStub {
            stan: json!({"tura": {"id": "t", "pid": 123, "klucze": ["k1"]}}),
            zyje: true,
            proces_tury: true,
            ..Default::default()
        };
        let ok = zatrzymaj(&w, Some("k1"), None, &mut nic, &z).unwrap();
        assert!(ok);
        let plik = skrzynka_path(&w).unwrap().join(PLIK_ZATRZYMAJ);
        let d: Value = jarvo_fundament::json::loads(&fs::read_to_string(&plik).unwrap()).unwrap();
        assert_eq!(d.get("id").and_then(Value::as_str), Some("t"));
        assert_eq!(z.sygnaly.borrow().len(), 1);
        assert_eq!(z.sygnaly.borrow()[0].0, 15);
        let z = ZStub {
            stan: json!({"tura": {"id": "t", "pid": 123, "klucze": ["k1"]}}),
            zyje: true,
            proces_tury: true,
            rpc: Some(json!({"pid": 1, "skrzynka": 2})),
            ..Default::default()
        };
        assert!(zatrzymaj(&w, Some("k1"), None, &mut nic, &z).unwrap());
        assert_eq!(z.sygnaly.borrow().len(), 0);
        assert!(zatrzymaj(&w, Some("k1"), Some("t"), &mut nic, &z).is_ok());
        assert!(!zatrzymaj(&w, Some("k1"), Some("t"), &mut nic, &z).unwrap());
        assert!(!zatrzymaj(&w, Some("k2"), None, &mut nic, &z).unwrap());
    }

    #[test]
    fn test_tekst_timeout_expired() {
        assert_eq!(
            tekst_timeout_expired(&["/bin/echo".to_owned(), "Otwarte".to_owned()], 60),
            "Command '['/bin/echo', 'Otwarte']' timed out after 60 seconds"
        );
        let dlugie = vec!["x".repeat(400)];
        let tekst = tekst_timeout_expired(&dlugie, 60);
        assert_eq!(tekst.chars().count(), 300);
        assert!(tekst.starts_with("Command '['"));
    }

    #[test]
    fn potwierdzony_dopisek_w_nowe_juz_nie_czeka_w_kolejce() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let dop = dopisz(&w, "i jeszcze", "k2", &[], &BrakZaleznosci).unwrap();
        let plik = Path::new(dop["plik"].as_str().unwrap());
        let stan = || przebieg(&w, "k2", 0.0, &mut || Ok(()), &BrakZaleznosci).unwrap();
        assert_eq!(stan()["stan"], "kolejka");
        let mut d = wczytaj_json(plik).unwrap().unwrap();
        d["wlaczony"] = json!("20261117-120000-abcdef");
        zapisz_atomowo(plik, &d).unwrap();
        let potwierdzenie = stan();
        assert_eq!(potwierdzenie["stan"], "wlaczony");
        assert_eq!(potwierdzenie["tura"], "20261117-120000-abcdef");
        assert!(!wycofaj(&w, "k2", &BrakZaleznosci).unwrap());
    }

    #[test]
    fn kompresja_w_trakcie_tury_zamyka_komende_bez_powtorki() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let skrzynka = skrzynka_path(&w).unwrap();
        let pid = std::process::id();
        let stan = json!({"rpc": {"pid": pid, "skrzynka": pid}, "tura": {"id": "t1", "pid": pid}});
        zapisz_json(&skrzynka.join("stan.json"), &stan);
        zapisz_json(&skrzynka.join(PLIK_LICZNIKA), &json!({"okno": 100000}));
        let plik = w.sesje.as_ref().unwrap().join(format!("test_{}.jsonl", w.sesja));
        let mut f = File::create(&plik).unwrap();
        let poczatek = Local::now() - chrono::Duration::seconds(10);
        let czas = |s| (poczatek + chrono::Duration::seconds(s)).to_rfc3339();
        let wpis = |id, rodzic: &str, sekunda, po| {
            json!({"type": "compaction", "id": id, "parentId": rodzic,
                   "timestamp": czas(sekunda), "tokensBefore": 90000, "tokensAfter": po})
        };
        writeln!(f, "{}", wpis("stary", "a", 1, 20000)).unwrap();
        let r = komenda(&w, "compact", &Value::Null, "c1", &mut || Ok(()), &BrakZaleznosci).unwrap();
        let p = Path::new(r["plik"].as_str().unwrap());
        let mut d = wczytaj_json(p).unwrap().unwrap();
        d["czas"] = json!(czas(5));
        zapisz_json(p, &d);
        assert_eq!(wynik_komendy(&w, "c1").unwrap()["stan"], "kolejka");
        writeln!(f, "{}", wpis("nowy", "stary", 7, 10000)).unwrap();
        let krok = json!({"type": "message", "id": "krok", "parentId": "nowy", "timestamp": czas(8),
                          "message": {"role": "assistant", "usage": {"input": 11000, "output": 20}}});
        writeln!(f, "{krok}").unwrap();
        let wynik = wynik_komendy(&w, "c1").unwrap();
        assert_eq!(wynik["stan"], "gotowe");
        assert_eq!(wynik["kompresja"]["przed"], 90000);
        assert_eq!(wynik["kompresja"]["po"], 10000);
        assert_eq!(wynik["kompresja"]["procent"], 10.0);
        assert_eq!(czytaj_stan(&w).unwrap()["tura"]["id"], "t1");
        assert!(komendy_czekajace(&w).unwrap().is_empty());
        assert_eq!(wynik_komendy(&w, "c1").unwrap(), wynik);
    }

    #[test]
    fn przeglad_322_rozliczenie_nie_nadpisuje_wyniku_rpc() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let katalog = skrzynka_path(&w).unwrap().join("komendy");
        let p = katalog.join("koniec.json");
        let gotowa = katalog.join("zrobione/koniec.json");
        let zlecenie = json!({"stan":"pracuje", "klucz":"koniec", "nazwa":"compact"});
        zapisz_json(&p, &zlecenie);
        let odczyt = wczytaj_json(&p).unwrap().unwrap();
        assert!(wczytaj_json(&gotowa).unwrap().is_none());
        // Między odczytem a rozliczeniem skrzynka zdążyła zapisać prawdziwy wynik.
        let rpc = json!({"stan":"gotowe","wynik":"RPC","blad":null});
        zapisz_json(&gotowa, &rpc);
        fs::remove_file(&p).unwrap();
        let brak = json!({"stan":"blad","blad":"komenda_przerwana"});
        let wynik = rozlicz_zlecenie(&p, &gotowa, odczyt.as_object().unwrap().clone(), brak).unwrap();
        assert_eq!(wynik["wynik"], "RPC");
        assert_eq!(wczytaj_json(&gotowa).unwrap().unwrap(), rpc);
    }

    #[test]
    fn po_restarcie_skrzynka_nie_powtarza_kompresji_ani_przerwanej_komendy() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let skrzynka = skrzynka_path(&w).unwrap();
        let plik = w.sesje.as_ref().unwrap().join(format!("test_{}.jsonl", w.sesja));
        let mut f = File::create(plik).unwrap();
        for (id, rodzic, po, czas) in [("a", "start", 12000, "18:15:07"), ("b", "a", 9000, "19:15:07")] {
            let komp = json!({"type": "compaction", "id": id, "parentId": rodzic,
                              "timestamp": format!("2026-12-27T{czas}Z"), "tokensBefore": 90000, "tokensAfter": po});
            writeln!(f, "{komp}").unwrap();
        }
        let kolejka = json!({"nazwa": "compact", "czas": "2026-12-27T19:15:05+01:00", "stan": "kolejka"});
        zapisz_json(&skrzynka.join("komendy/c1.json"), &kolejka);
        let przerwana =
            json!({"nazwa": "compact", "czas": "2026-12-27T19:15:07Z", "stan": "pracuje", "skrzynka_pid": 0});
        zapisz_json(&skrzynka.join("komendy/c2.json"), &przerwana);
        assert!(komendy_czekajace(&w).unwrap().is_empty());
        assert_eq!(wynik_komendy(&w, "c1").unwrap()["kompresja"]["po"], 12000);
        assert_eq!(wynik_komendy(&w, "c2").unwrap()["blad"], "komenda_przerwana");
    }

    #[test]
    fn przeglad_322_zlecenie_czeka_za_terminalem_i_za_startem_rpc() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let skrzynka = skrzynka_path(&w).unwrap();
        let pid = std::process::id();
        let od = (Local::now() - chrono::Duration::minutes(1)).to_rfc3339();
        // Terminal trzyma sesję: procesu RPC nie ma, a zlecenie czeka na swoją kolej.
        zapisz_json(&skrzynka.join("stan.json"), &json!({"rpc": null, "terminal": {"pid": pid}}));
        zapisz_json(
            &skrzynka.join("komendy/t.json"),
            &json!({"nazwa": "compact", "czas": od, "stan": "kolejka"}),
        );
        assert_eq!(wynik_komendy(&w, "t").unwrap()["stan"], "kolejka");
        // Skrzynka przejęła zlecenie i dopiero uruchamia proces dużej sesji.
        zapisz_json(&skrzynka.join("stan.json"), &json!({"rpc": null}));
        zapisz_json(
            &skrzynka.join("komendy/s.json"),
            &json!({"nazwa": "compact", "czas": od, "stan": "pracuje", "skrzynka_pid": pid}),
        );
        assert_eq!(wynik_komendy(&w, "s").unwrap()["stan"], "pracuje");
    }

    #[test]
    fn przeglad_322_zawieszona_tura_nie_blokuje_komendy_bez_konca() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let skrzynka = skrzynka_path(&w).unwrap();
        let pid = std::process::id();
        let stan = json!({"rpc": {"pid": pid, "skrzynka": pid}, "tura": {"id": "t1", "pid": pid}});
        zapisz_json(&skrzynka.join("stan.json"), &stan);
        let od = (Local::now() - chrono::Duration::minutes(16)).to_rfc3339();
        let d = json!({"nazwa": "compact", "czas": od, "stan": "kolejka"});
        zapisz_json(&skrzynka.join("komendy/stara.json"), &d);
        let wynik = wynik_komendy(&w, "stara").unwrap();
        assert_eq!(wynik["stan"], "blad");
        assert_eq!(wynik["blad"], "komenda_przerwana");
        assert!(komendy_czekajace(&w).unwrap().is_empty());
    }

    #[test]
    fn test_nowa_tura_obudz_komendy() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let tura = nowa_tura();
        assert!(pelna_tura(&tura));
        obudz(&w).unwrap();
        let budzik = skrzynka_path(&w).unwrap().join("nowe").join(BUDZIK);
        assert!(budzik.exists());
        assert!(fs::read_to_string(&budzik).unwrap().parse::<f64>().is_ok());
        let kom = komendy_omp(&w);
        assert_eq!(kom.len(), 1);
        assert_eq!(kom[0].get("nazwa").and_then(Value::as_str), Some("compact"));
        assert_eq!(kom[0].get("aliasy"), Some(&json!(["compress"])));
        assert_eq!(nazwa_komendy("/compact", None).unwrap(), "compact");
        assert_eq!(nazwa_komendy("compress", Some(&w)).unwrap(), "compact");
        assert!(nazwa_komendy("reboot", Some(&w)).is_err());
        let mut nic = || -> io::Result<()> { Ok(()) };
        let r = komenda(&w, "/compact", &json!("skup się"), "c1", &mut nic, &BrakZaleznosci).unwrap();
        assert_eq!(r.get("nowy"), Some(&Value::Bool(true)));
        let plik = skrzynka_path(&w).unwrap().join("komendy").join("c1.json");
        let d: Value = jarvo_fundament::json::loads(&fs::read_to_string(&plik).unwrap()).unwrap();
        assert_eq!(d.get("stan").and_then(Value::as_str), Some("kolejka"));
        assert_eq!(d.get("argumenty").and_then(Value::as_str), Some("skup się"));
        assert!(budzik.exists());
        assert!(komendy_czekajace(&w).unwrap().iter().any(|p| p.ends_with("c1.json")));
        assert_eq!(
            wynik_komendy(&w, "c1").unwrap().get("stan").and_then(Value::as_str),
            Some("kolejka")
        );
        let zrobione = skrzynka_path(&w).unwrap().join("komendy").join("zrobione");
        fs::create_dir_all(&zrobione).unwrap();
        zapisz_json(
            &zrobione.join("c1.json"),
            &json!({"stan": "gotowe", "wynik": "ok", "blad": null,
                    "kompresja": {"przed": 100, "po": 20, "procent": 1.0}}),
        );
        let wynik = wynik_komendy(&w, "c1").unwrap();
        assert_eq!(wynik.get("stan").and_then(Value::as_str), Some("gotowe"));
        assert_eq!(wynik.get("wynik").and_then(Value::as_str), Some("ok"));
        assert_eq!(
            wynik
                .get("kompresja")
                .and_then(|v| v.get("przed"))
                .and_then(Value::as_i64),
            Some(100)
        );
        assert!(wynik_komendy(&w, "../x").is_err());
        // prośba o proces na zapas budzi skrzynkę tym samym budzikiem, a nie jest wiadomością
        fs::remove_file(&budzik).unwrap();
        przygotuj(&w).unwrap();
        assert!(budzik.is_file() && skrzynka_path(&w).unwrap().join(PLIK_PRZYGOTUJ).is_file());
        assert!(czekajace(&w).unwrap().is_empty());
    }

    #[test]
    fn test_komenda_wlasna_i_licznik() {
        let k = Katalog::nowy();
        let mut w = wpis_testowy(&k);
        let polecenie = if cfg!(windows) {
            vec!["cmd", "/C", "echo Otwarte"]
        } else {
            vec!["/bin/echo", "Otwarte"]
        };
        w.komendy_wpisu = json!({"kolejka": {"opis": "Otwarte polecenia", "polecenie": polecenie}});
        let mut nic = || -> io::Result<()> { Ok(()) };
        let r = komenda(&w, "/kolejka", &json!("ignorowane"), "k1", &mut nic, &BrakZaleznosci).unwrap();
        assert_eq!(r.get("nowy"), Some(&Value::Bool(true)));
        let wynik = wynik_komendy(&w, "k1").unwrap();
        assert_eq!(wynik.get("stan").and_then(Value::as_str), Some("gotowe"));
        assert_eq!(wynik.get("wynik").and_then(Value::as_str), Some("Otwarte"));
        let _ = r;
        assert_eq!(licznik(&w, &BrakZaleznosci), licznik_pusty());
        let skrzynka = skrzynka_path(&w).unwrap();
        zapisz_json(
            &skrzynka.join(PLIK_LICZNIKA),
            &json!({"model": "a/b", "okno": 1000, "kontekst": 10, "procent": 1.0,
                    "myslenie": "high", "fast": true}),
        );
        let lic = licznik(&w, &BrakZaleznosci);
        assert_eq!(lic.get("model").and_then(Value::as_str), Some("a/b"));
        assert_eq!(lic.get("okno").and_then(Value::as_i64), Some(1000));
        assert_eq!(lic.get("procent").and_then(Value::as_f64), Some(1.0));
        assert_eq!(lic.get("myslenie").and_then(Value::as_str), Some("high"));
        assert_eq!(lic.get("fast"), Some(&Value::Bool(true)));
        fs::remove_file(skrzynka.join(PLIK_LICZNIKA)).unwrap();
        let sesja = w.sesje.as_ref().unwrap().join(format!("2026_{}.jsonl", w.sesja));
        let linia = json!({"type": "message", "id": "a", "parentId": null,
                           "message": {"role": "assistant", "provider": "anthropic", "model": "claude-sonnet-5",
                                       "usage": {"input": 10, "output": 20, "cacheRead": 100, "cacheWrite": 5,
                                                 "cost": {"total": 0.25}}}});
        fs::write(&sesja, serde_json::to_string(&linia).unwrap() + "\n").unwrap();
        let lic = licznik(&w, &BrakZaleznosci);
        assert_eq!(
            lic.get("model").and_then(Value::as_str),
            Some("anthropic/claude-sonnet-5")
        );
        assert_eq!(lic.get("kontekst").and_then(Value::as_i64), Some(115));
        assert_eq!(lic.get("okno").and_then(Value::as_i64), Some(0));
        assert_eq!(lic.get("procent").and_then(Value::as_f64), Some(0.0));
    }
}
