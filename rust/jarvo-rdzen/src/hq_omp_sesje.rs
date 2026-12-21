//! Sesje omp jako rozmówcy panelu: wpisy z sesje.json, skrzynka, blokada, dzierżawa, stan, ogon tury.
//! Logika bez Pythona; wiązanie `jarvo-py/src/hq_omp_sesje.rs` tłumaczy ją na moduł `jarvo.jarvo_rdzen.hq_omp_sesje`.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest;
use crate::przenosne::nowe_linie;
use crate::system;

pub const PLIK_KONFIGURACJI: &str = "sesje.json";
pub const STANY: [&str; 6] = ["pracuje", "terminal", "kolejka", "wolny", "w_tle", "offline"];
pub const DZIERZAWA_S: f64 = 2.0;
pub const DZIERZAWA_WOLNA_S: f64 = 60.0;
pub const W_TLE_S: f64 = 60.0;
pub const START_S: f64 = 30.0;
pub const PLIK_LICZNIKA: &str = "licznik.json";
pub const PLIK_ZATRZYMAJ: &str = "zatrzymaj";
pub const PLIK_ZWOLNIJ: &str = "zwolnij";
pub const BUDZIK: &str = ".budzik";
pub const OPIS_KOMENDY_COMPACT: &str =
    "Skompresuj kontekst sesji; po spacji możesz dodać, na czym się skupić";
pub const ALIASY_COMPACT: [&str; 1] = ["compress"];
pub const MYSLENIE: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
pub const KAWALEK: usize = 8 * 1024 * 1024;
pub const PLIK_MODELU: &str = "model.json";
pub const PLIK_SILNIKA: &str = "silnik.json";
pub const PLIK_OBCYCH: &str = "obce.jsonl";
pub const SILNIKI: [&str; 3] = ["omp", "grok", "agy"];
pub const ZMIENNA_SKRZYNKI: &str = "JARVO_SKRZYNKA_SILNIKA";

pub const KLUCZ_WZOR: &str = r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}";
pub const SESJA_WZOR: &str = r"[0-9A-Za-z][0-9A-Za-z-]{5,63}";
pub const TURA_WZOR: &str = r"\d{8}-\d{6}-[0-9a-f]{6}";
pub const VENV_HASZ_WZOR: &str =
    r"^(?P<venvs>.*[/\\]venvs)[/\\]narzedzia-[0-9a-f]{12}(?P<reszta>[/\\].*)$";
pub const NAZWA_ZMIENNEJ_WZOR: &str = r"[A-Z_][A-Z0-9_]*";
pub const NAZWA_KOMENDY_WZOR: &str = r"[a-z][a-z0-9-]{1,30}";
pub const ZMIENNA_RE_WZOR: &str = r"^\s*(?:export\s+)?([A-Z_][A-Z0-9_]*)\s*=\s*(.*?)\s*$";
pub const GLOWA_WZOR: &str =
    r#"\{"type": ?"[^"]+", ?"id": ?"([^"]+)", ?"parentId": ?(?:"([^"]+)"|null)"#;
pub const ZMIANY: [&[u8]; 4] = [
    br#"{"type":"compaction""#,
    br#"{"type":"thinking_level_change""#,
    br#"{"type":"service_tier_change""#,
    br#"{"type":"model_change""#,
];

/// Typ przerywania czekania (sygnał Pythona sprawdzany w wiązaniu).
pub type Przerwanie<'a> = &'a mut dyn FnMut() -> io::Result<()>;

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
    fn proces_tury(
        &self,
        w: &Wpis,
        pid: &Value,
        silnik: &str,
        przerwanie: Przerwanie<'_>,
    ) -> Result<bool, Blad>;
    fn stan(
        &self,
        w: &Wpis,
        teraz_monotonic: f64,
        przerwanie: Przerwanie<'_>,
    ) -> Result<Value, Blad>;
    fn sygnal(
        &self,
        w: &Wpis,
        pid: &Value,
        sig: i64,
        kto: &str,
        dlaczego: &str,
        grupa: bool,
    ) -> Result<bool, Blad>;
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
    fn proces_tury(
        &self,
        w: &Wpis,
        pid: &Value,
        silnik: &str,
        przerwanie: Przerwanie<'_>,
    ) -> Result<bool, Blad> {
        proces_tury(w, pid, silnik, przerwanie)
    }
    fn stan(
        &self,
        w: &Wpis,
        teraz_monotonic: f64,
        przerwanie: Przerwanie<'_>,
    ) -> Result<Value, Blad> {
        stan(w, teraz_monotonic, przerwanie, self)
    }
    fn sygnal(
        &self,
        w: &Wpis,
        pid: &Value,
        sig: i64,
        kto: &str,
        dlaczego: &str,
        grupa: bool,
    ) -> Result<bool, Blad> {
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

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn str_py(v: &Value) -> String {
    manifest::tekst_pythona(v)
}

fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(x) if truthy(x) => str_py(x),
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
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'-')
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
    if !(pierwszy.is_ascii_uppercase() || pierwszy == '_') {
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

fn splitlines_py(s: &str) -> Vec<&str> {
    let mut wynik = Vec::new();
    let mut start = 0usize;
    let mut iter = s.char_indices().peekable();
    while let Some((i, z)) = iter.next() {
        let granica = matches!(
            z,
            '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if granica {
            wynik.push(&s[start..i]);
            let dlugosc = if z == '\r' && iter.peek().is_some_and(|(_, n)| *n == '\n') {
                let (j, n) = iter.next().unwrap();
                j + n.len_utf8()
            } else {
                i + z.len_utf8()
            };
            start = dlugosc;
        }
    }
    if start < s.len() {
        wynik.push(&s[start..]);
    }
    wynik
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

fn napis_json(s: &str, ascii: bool) -> String {
    let mut wynik = String::with_capacity(s.len() + 2);
    wynik.push('"');
    for z in s.chars() {
        match z {
            '"' => wynik.push_str("\\\""),
            '\\' => wynik.push_str("\\\\"),
            '\u{08}' => wynik.push_str("\\b"),
            '\u{09}' => wynik.push_str("\\t"),
            '\u{0a}' => wynik.push_str("\\n"),
            '\u{0c}' => wynik.push_str("\\f"),
            '\u{0d}' => wynik.push_str("\\r"),
            z if (z as u32) < 0x20 => wynik.push_str(&format!("\\u{:04x}", z as u32)),
            z if ascii && (z as u32) > 0x7f => {
                let kod = z as u32;
                if kod <= 0xffff {
                    wynik.push_str(&format!("\\u{kod:04x}"));
                } else {
                    let kod = kod - 0x10000;
                    let wysoki = 0xd800 + (kod >> 10);
                    let niski = 0xdc00 + (kod & 0x3ff);
                    wynik.push_str(&format!("\\u{wysoki:04x}\\u{niski:04x}"));
                }
            }
            z => wynik.push(z),
        }
    }
    wynik.push('"');
    wynik
}

fn wartosc_json(v: &Value, poziom: usize, ascii: bool, wciecie: Option<usize>) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => i.to_string(),
            (_, Some(u), _) => u.to_string(),
            (_, _, Some(_)) => manifest::tekst_pythona(v),
            _ => n.to_string(),
        },
        Value::String(s) => napis_json(s, ascii),
        Value::Array(lista) => {
            if lista.is_empty() {
                return "[]".to_owned();
            }
            match wciecie {
                None => format!(
                    "[{}]",
                    lista
                        .iter()
                        .map(|x| wartosc_json(x, poziom, ascii, None))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                Some(krok) => {
                    let w = " ".repeat(krok * (poziom + 1));
                    let konc = " ".repeat(krok * poziom);
                    let elementy: Vec<String> = lista
                        .iter()
                        .map(|x| format!("{w}{}", wartosc_json(x, poziom + 1, ascii, Some(krok))))
                        .collect();
                    format!("[\n{}\n{konc}]", elementy.join(",\n"))
                }
            }
        }
        Value::Object(mapa) => {
            if mapa.is_empty() {
                return "{}".to_owned();
            }
            match wciecie {
                None => format!(
                    "{{{}}}",
                    mapa.iter()
                        .map(|(k, x)| format!(
                            "{}: {}",
                            napis_json(k, ascii),
                            wartosc_json(x, poziom, ascii, None)
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                Some(krok) => {
                    let w = " ".repeat(krok * (poziom + 1));
                    let konc = " ".repeat(krok * poziom);
                    let elementy: Vec<String> = mapa
                        .iter()
                        .map(|(k, x)| {
                            format!(
                                "{w}{}: {}",
                                napis_json(k, ascii),
                                wartosc_json(x, poziom + 1, ascii, Some(krok))
                            )
                        })
                        .collect();
                    format!("{{\n{}\n{konc}}}", elementy.join(",\n"))
                }
            }
        }
    }
}

fn dumps_py_indent(v: &Value, indent: usize) -> String {
    wartosc_json(v, 0, false, Some(indent))
}

fn dumps_py_kompakt(v: &Value, ascii: bool) -> String {
    wartosc_json(v, 0, ascii, None)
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

fn zamien(z: &Path, na: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        fs::rename(z, na)
    }
    #[cfg(windows)]
    {
        system::windows::zamien(z, na)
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
        Ok(tekst) => Ok(serde_json::from_str::<Value>(&tekst).ok()),
        Err(_) => Ok(None),
    }
}

fn czas_lokalny_format(format: &str) -> String {
    Local::now().format(format).to_string()
}

fn teraz_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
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
    let mut wypelnione = false;
    #[cfg(unix)]
    {
        if let Ok(mut f) = File::open("/dev/urandom") {
            if f.read_exact(&mut buf).is_ok() {
                wypelnione = true;
            }
        }
    }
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
        if let Some(dt) = data.and_hms_opt(0, 0, 0) {
            return Some(IsoCzas::Naiwny(dt));
        }
    }
    None
}

enum IsoCzas {
    Swiadomy(DateTime<chrono::FixedOffset>),
    Naiwny(NaiveDateTime),
}

fn iso_epoch(s: &str) -> Option<f64> {
    match parsuj_iso(s)? {
        IsoCzas::Swiadomy(dt) => Some(
            dt.timestamp() as f64 + f64::from(dt.timestamp_subsec_nanos()) / 1_000_000_000.0,
        ),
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
    let nanos = ((epoch.fract().abs()) * 1_000_000_000.0) as u32;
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

fn napis_po(linia: &[u8], klucz: &[u8], przed: usize) -> String {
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
pub fn bezpieczna(surowa: &str, dom: Option<&Path>) -> Result<Option<PathBuf>, Blad> {
    let dom_zrodlo = match dom {
        Some(d) => d.to_path_buf(),
        None => system::dom()?,
    };
    let dom_res = system::realpath(dom_zrodlo.as_os_str()).map_err(Blad::bez_sciezki)?;
    let dom = system::pathlib(dom_res.as_os_str());
    let rozwin = system::rozwin_dom_os(OsStr::new(surowa));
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
pub fn arg(a: &str) -> String {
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
pub fn program_narzedzi(a: &str) -> Result<String, Blad> {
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
    kandydaci.sort_by(|a, b| b.1.cmp(&a.1));
    for (k, _) in kandydaci {
        let sciezka = format!("{}{}", path_string(&k), reszta);
        if exists(Path::new(&sciezka)) {
            return Ok(sciezka);
        }
    }
    Ok(a.to_owned())
}

/// `_sekrety_z(panel, dom)`.
pub fn sekrety_z_public(
    panel: &Value,
    dom: Option<&Path>,
    z: &dyn Wywolania,
) -> Result<Vec<(String, PathBuf)>, Blad> {
    sekrety_z(panel, dom, z)
}

fn sekrety_z(
    panel: &Value,
    dom: Option<&Path>,
    z: &dyn Wywolania,
) -> Result<Vec<(String, PathBuf)>, Blad> {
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
pub fn wpis_z(
    klucz: &str,
    surowy: &Value,
    dom: Option<&Path>,
    z: &dyn Wywolania,
) -> Result<Option<Wpis>, Blad> {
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
        Some(v) if truthy(v) => str_py(v),
        _ => klucz.to_owned(),
    };
    let mut w = Wpis::nowy(klucz, nazwa);
    w.opis = str_or_empty(panel.get("opis"));
    w.czat = str_or_empty(surowy_obj.get("czat"));
    w.watek = str_or_empty(surowy_obj.get("watek"));
    w.potwierdzenia = panel.get("potwierdzenia").is_some_and(truthy);
    let domyslna_kolejnosc = Value::from(99);
    let kolejnosc_val = panel.get("kolejnosc").unwrap_or(&domyslna_kolejnosc);
    match int_z_value(kolejnosc_val) {
        Some(v) => w.kolejnosc = v,
        None => w.blad = "zły wpis".to_owned(),
    }
    if w.blad.is_empty() {
        let zamykaj_val = panel.get("zamykaj_bezczynna_min");
        let zamykaj = match zamykaj_val {
            Some(v) if truthy(v) => float_z_value(v),
            _ => Some(0.0),
        };
        match zamykaj {
            Some(v) => w.zamykaj_bezczynna_min = v,
            None => w.blad = "zły wpis".to_owned(),
        }
    }
    let mut omp_arg = Vec::new();
    if let Some(v) = panel.get("omp_arg").filter(|v| truthy(v)) {
        for element in iteruj(v)? {
            if matches!(element, Value::String(_) | Value::Number(_) | Value::Bool(_)) {
                omp_arg.push(arg(&str_py(&element)));
            }
        }
    }
    w.omp_arg = omp_arg;
    let mut pobierz = Vec::new();
    if let Some(v) = panel.get("pobierz_linki").filter(|v| truthy(v)) {
        for element in iteruj(v)? {
            if let Value::String(s) = element {
                pobierz.push(program_narzedzi(&arg(&s))?);
            }
        }
    }
    w.pobierz_linki = pobierz;
    let mut przed = Vec::new();
    if let Some(v) = panel.get("przed_tura").filter(|v| truthy(v)) {
        for element in iteruj(v)? {
            if let Value::String(s) = element {
                przed.push(arg(&s));
            }
        }
    }
    w.przed_tura = przed;
    let mut na_start = Vec::new();
    if let Some(v) = panel.get("na_start").filter(|v| truthy(v)) {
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
                Some(v) if truthy(v) => str_py(v),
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
    if !pelny_klucz(klucz) {
        if w.blad.is_empty() {
            w.blad = "zły klucz".to_owned();
        }
    } else if !pelna_sesja(&w.sesja) {
        if w.blad.is_empty() {
            w.blad = "brak sesji".to_owned();
        }
    }
    let skrzynka_tekst = str_or_empty(surowy_obj.get("skrzynka"));
    w.skrzynka = z.bezpieczna(&skrzynka_tekst, dom)?;
    let sesje_tekst = str_or_empty(panel.get("sesje"));
    w.sesje = z.bezpieczna(&sesje_tekst, dom)?;
    let cwd_tekst = match panel.get("cwd") {
        Some(v) if truthy(v) => str_py(v),
        _ => "~".to_owned(),
    };
    let cwd_rozwin = system::rozwin_dom_os(OsStr::new(&cwd_tekst));
    w.cwd = Some(system::pathlib(&cwd_rozwin));
    if w.skrzynka.is_none() || w.sesje.is_none() {
        if w.blad.is_empty() {
            w.blad = "niebezpieczna ścieżka".to_owned();
        }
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

fn typ_py(v: &Value) -> &'static str {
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
pub fn odswiez_sekrety(
    w: &mut Wpis,
    dom: Option<&Path>,
    z: &dyn Wywolania,
) -> Result<bool, Blad> {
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
    sekrety.sort_by(|a, b| a.0.cmp(&b.0));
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
        for linia in splitlines_py(&tekst) {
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
pub fn wpisy(
    dane: &Path,
    dom: Option<&Path>,
    z: &dyn Wywolania,
) -> Result<Vec<(String, Wpis)>, Blad> {
    let plik = system::pathlib(dane.join("jarvo").join("konfig").join(PLIK_KONFIGURACJI).as_os_str());
    let Some(Value::Object(surowe)) = wczytaj_json(&plik)? else {
        return Ok(Vec::new());
    };
    let mut wynik: Vec<(String, Wpis)> = Vec::new();
    for (k, v) in surowe {
        let klucz = system::py_strip(&k).to_lowercase();
        if let Some(mut w) = z.wpis_z(&klucz, &v, dom)? {
            w.konfig = Some(plik.clone());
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
pub fn rozmowcy(
    dane: &Path,
    dom: Option<&Path>,
    z: &dyn Wywolania,
) -> Result<Vec<Value>, Blad> {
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
pub fn program_omp_z(
    jarvo_omp: Option<&OsStr>,
    which: Option<&OsStr>,
    dom: &Path,
) -> Option<String> {
    if let Some(v) = jarvo_omp {
        if !v.is_empty() {
            return Some(v.to_string_lossy().into_owned());
        }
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

#[cfg(unix)]
fn flok_nieb(plik: &File) -> io::Result<bool> {
    use std::os::unix::io::AsRawFd;
    // SAFETY: deskryptor otwartego pliku.
    let r = unsafe { libc::flock(plik.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if r == 0 {
        // SAFETY: deskryptor otwartego pliku.
        let _ = unsafe { libc::flock(plik.as_raw_fd(), libc::LOCK_UN) };
        return Ok(false);
    }
    let e = io::Error::last_os_error();
    if e.kind() == io::ErrorKind::WouldBlock {
        Ok(true)
    } else {
        Err(e)
    }
}

/// Próbny flock (bez czekania): True, gdy blokadę trzyma terminal albo tura skrzynki.
pub fn blokada_zajeta(w: &Wpis) -> Result<bool, Blad> {
    if !cfg!(unix) {
        return Ok(false);
    }
    let p = skrzynka_path(w)?.join("sesja.lock");
    if !exists(&p) {
        return Ok(false);
    }
    let plik = OpenOptions::new()
        .append(true)
        .create(true)
        .open(&p)
        .map_err(|e| Blad::systemu(e, &p))?;
    #[cfg(unix)]
    {
        flok_nieb(&plik).map_err(|e| Blad::systemu(e, &p))
    }
    #[cfg(not(unix))]
    {
        let _ = plik;
        Ok(false)
    }
}

/// `_slad_sesji(w)`.
pub fn slad_sesji_public(
    w: &Wpis,
    z: &dyn Wywolania,
) -> Result<Option<(i64, u64)>, Blad> {
    slad_sesji(w, z)
}

fn slad_sesji(w: &Wpis, z: &dyn Wywolania) -> Result<Option<(i64, u64)>, Blad> {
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

static DZIERZAWY: LazyLock<Mutex<HashMap<String, WpisLease>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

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
        if let Some(jest) = mapa.get(&w.sesja) {
            if pamiec != 0.0 {
                let wiek = teraz - jest.czas;
                if wiek < pamiec
                    || (jest.wynik == Some(false)
                        && jest.slad == slad
                        && wiek < DZIERZAWA_WOLNA_S)
                {
                    return Ok(jest.wynik);
                }
            }
        }
    }
    let omp = z.program_omp()?;
    let mut wynik: Option<bool> = None;
    if let Some(omp) = omp {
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
            Err(BladUruchomienia::Io(_)) => wynik = None,
            Ok(wynik_procesu) if wynik_procesu.timeout => wynik = None,
            Ok(wynik_procesu) if wynik_procesu.kod == 0 => {
                let stdout = String::from_utf8_lossy(&wynik_procesu.stdout);
                let tekst = if stdout.is_empty() { "{}" } else { stdout.as_ref() };
                match serde_json::from_str::<Value>(tekst) {
                    Ok(Value::Object(mapa)) => match mapa.get("held") {
                        Some(Value::Array(held)) => {
                            let mut jest = false;
                            for h in held {
                                if !truthy(h) {
                                    continue;
                                }
                                let s = str_py(h);
                                if s.starts_with(&w.sesja) || w.sesja.starts_with(&s) {
                                    jest = true;
                                    break;
                                }
                            }
                            wynik = Some(jest);
                        }
                        Some(v) if !truthy(v) => wynik = Some(false),
                        _ => wynik = None,
                    },
                    _ => wynik = None,
                }
            }
            Ok(_) => wynik = None,
        }
    }
    let mut mapa = DZIERZAWY.lock().unwrap_or_else(|e| e.into_inner());
    mapa.insert(
        w.sesja.clone(),
        WpisLease {
            czas: teraz,
            wynik,
            slad,
        },
    );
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
pub fn zapisz_stan(
    w: &Wpis,
    zmiany: &Value,
    z: &dyn Wywolania,
) -> Result<Value, Blad> {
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

/// Zapis atomowy JSON (indent=1, ensure_ascii=False) przez plik tymczasowy.
pub fn zapisz_atomowo(plik: &Path, dane: &Value) -> Result<(), Blad> {
    let plik = system::pathlib(plik.as_os_str());
    let rodzic = plik.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
    let nazwa = plik
        .file_name()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "empty name"))?
        .to_string_lossy();
    let tmp = plik.with_file_name(format!(".{nazwa}.{}.tmp", std::process::id()));
    let tekst = format!("{}\n", dumps_py_indent(dane, 1));
    fs::write(&tmp, tekst.as_bytes()).map_err(|e| Blad::systemu(e, &tmp))?;
    zamien(&tmp, &plik).map_err(|e| Blad::systemu2(e, &tmp, &plik))?;
    Ok(())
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
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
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
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        false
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
    plik.write_all(linia.as_bytes()).map_err(|e| Blad::systemu(e, &p))
}

/// Nazwa sygnału jak `signal.Signals(sig).name`.
pub fn nazwa_sygnalu(sig: i64) -> Result<String, Blad> {
    let nazwa = match sig {
        1 => "SIGHUP",
        2 => "SIGINT",
        3 => "SIGQUIT",
        4 => "SIGILL",
        5 => "SIGTRAP",
        6 => "SIGABRT",
        7 => "SIGBUS",
        8 => "SIGFPE",
        9 => "SIGKILL",
        10 => "SIGUSR1",
        11 => "SIGSEGV",
        12 => "SIGUSR2",
        13 => "SIGPIPE",
        14 => "SIGALRM",
        15 => "SIGTERM",
        16 => "SIGSTKFLT",
        17 => "SIGCHLD",
        18 => "SIGCONT",
        19 => "SIGSTOP",
        20 => "SIGTSTP",
        21 => "SIGTTIN",
        22 => "SIGTTOU",
        23 => "SIGURG",
        24 => "SIGXCPU",
        25 => "SIGXFSZ",
        26 => "SIGVTALRM",
        27 => "SIGPROF",
        28 => "SIGWINCH",
        29 => "SIGIO",
        30 => "SIGPWR",
        31 => "SIGSYS",
        _ => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("{sig} is not a valid Signals"),
            ))
        }
    };
    Ok(nazwa.to_owned())
}

#[allow(clippy::too_many_arguments)]
fn sygnal_z_nazwa(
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
    let pid_tekst = str_py(pid);
    let linia = format!(
        "sygnał {nazwa} dla omp {pid_tekst} od {kto} (pid {}: {wolajacy}): {dlaczego}",
        std::process::id()
    );
    z.log(w, &linia)?;
    let Some(pid_int) = int_z_value(pid) else {
        return Ok(false);
    };
    let Ok(pid_i) = libc_pid(pid_int) else {
        return Ok(false);
    };
    #[cfg(unix)]
    {
        let pid_t = pid_i as libc::pid_t;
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
    #[cfg(not(unix))]
    {
        let _ = (grupa, pid_i);
        Ok(false)
    }
}

fn libc_pid(pid: i64) -> Result<i32, ()> {
    i32::try_from(pid).map_err(|_| ())
}

/// Jedyna droga sygnału do procesu omp sesji wpisu (z nazwą i wołającym z Pythona).
#[allow(clippy::too_many_arguments)]
pub fn sygnal_z_nazwa_public(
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
    sygnal_z_nazwa(w, pid, sig, nazwa, kto, dlaczego, grupa, wolajacy, z)
}

/// Sygnał do procesu omp sesji wpisu (nazwa z tabeli sygnałów).
pub fn sygnal(
    w: &Wpis,
    pid: &Value,
    sig: i64,
    kto: &str,
    dlaczego: &str,
    grupa: bool,
) -> Result<bool, Blad> {
    let nazwa = nazwa_sygnalu(sig)?;
    sygnal_z_nazwa(w, pid, sig, &nazwa, kto, dlaczego, grupa, "", &BrakZaleznosci)
}

/// Nazwa sygnału, którym skończył się proces (kod -N albo 128+N).
pub fn sygnal_konca(kod: Option<f64>) -> Option<String> {
    let kod = kod?;
    let sygnaly: [(&str, f64); 5] = [
        ("SIGTERM", 15.0),
        ("SIGKILL", 9.0),
        ("SIGINT", 2.0),
        ("SIGHUP", 1.0),
        ("SIGQUIT", 3.0),
    ];
    for (nazwa, s) in sygnaly {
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
    let koniec = plik.seek(SeekFrom::End(0)).map_err(|e| Blad::systemu(e, &p))?;
    let start = koniec.saturating_sub(256 * 1024);
    plik.seek(SeekFrom::Start(start)).map_err(|e| Blad::systemu(e, &p))?;
    let mut dane = Vec::new();
    plik.read_to_end(&mut dane).map_err(|e| Blad::systemu(e, &p))?;
    let tekst = String::from_utf8_lossy(&dane);
    let mut wynik = None;
    let szukany = format!("{pid} od ");
    for linia in tekst.split('\n') {
        if linia.len() < 19 {
            continue;
        }
        let data = &linia[..19];
        let Some(czas) = czas_z_napisu(data) else {
            continue;
        };
        let reszta = &linia[19..];
        let Some(po_sygnal) = reszta.strip_prefix(" sygnał ") else {
            continue;
        };
        let Some((nazwa, reszta2)) = po_sygnal.split_once(" dla omp ") else {
            continue;
        };
        if !nazwa.starts_with("SIG")
            || nazwa.len() <= 3
            || !nazwa[3..].chars().all(|c| c.is_alphanumeric() || c == '_')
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
    if w.sesje.is_none() || w.sesja.is_empty() {
        return Ok(None);
    }
    let sesje = w.sesje.as_ref().unwrap();
    let Ok(wpisy) = fs::read_dir(sesje) else {
        return Ok(None);
    };
    let mut pliki: Vec<PathBuf> = Vec::new();
    for wpis in wpisy.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if nazwa.ends_with(".jsonl")
            && (nazwa.contains(&format!("_{}", w.sesja)) || nazwa.contains(&w.sesja))
        {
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
pub fn rodzic_procesu(pid: i64) -> i64 {
    let Ok(dane) = fs::read(format!("/proc/{pid}/stat")) else {
        return 0;
    };
    let tekst = String::from_utf8_lossy(&dane);
    let Some(i) = tekst.rfind(')') else {
        return 0;
    };
    let reszta = &tekst[i + 2..];
    let Some(czesc) = reszta.split_whitespace().nth(1) else {
        return 0;
    };
    czesc.parse::<i64>().unwrap_or(0)
}

/// Terminal sesji siedzi w tmux bez podłączonego ekranu.
pub fn terminal_w_tle(pid: &Value, przerwanie: Przerwanie<'_>) -> Result<bool, Blad> {
    let dom = system::dom()?;
    let zapas = dom.join(".local").join("bin").join("tmux");
    let tmux = system::ktory(OsStr::new("tmux"), None)
        .or_else(|| if is_file(&zapas) { Some(zapas.into_os_string()) } else { None });
    let Some(tmux) = tmux else {
        return Ok(false);
    };
    if !truthy(pid) {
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
        {
            if let (Ok(k), Ok(v)) = (a[0].parse::<i64>(), a[1].parse::<i64>()) {
                panele.insert(k, v);
            }
        }
    }
    let Some(mut p) = int_z_value(pid) else {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "invalid literal for int()",
        ));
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
pub fn wybor_skrzynki_public(w: &Wpis) -> Result<Value, Blad> {
    wybor_skrzynki(w)
}

fn wybor_skrzynki(w: &Wpis) -> Result<Value, Blad> {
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
pub fn zapisz_wybor_public(
    w: &Wpis,
    d: &Value,
    z: &dyn Wywolania,
) -> Result<(), Blad> {
    zapisz_wybor(w, d, z)
}

fn zapisz_wybor(w: &Wpis, d: &Value, z: &dyn Wywolania) -> Result<(), Blad> {
    let skrzynka = skrzynka_path(w)?;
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
        Some(v) if truthy(v) => str_py(v),
        _ => String::new(),
    })
}

/// Zapis modelu skrzynki i budzik przy aktywnym limicie.
pub fn ustaw_model_skrzynki(
    w: &Wpis,
    model: &str,
    z: &dyn Wywolania,
) -> Result<(), Blad> {
    let mut d = wybor_skrzynki(w)?;
    if let Value::Object(ref mut mapa) = d {
        mapa.insert("model".to_owned(), Value::String(model.to_owned()));
    }
    zapisz_wybor(w, &d, z)?;
    let stan = z.czytaj_stan(w)?;
    if stan
        .get("limit")
        .is_some_and(|v| v.is_object())
        && w.skrzynka.is_some()
    {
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
        Some(v) if truthy(v) => str_py(v),
        _ => String::new(),
    };
    let f = mapa.and_then(|m| m.get("fast"));
    let mut wynik = Map::new();
    wynik.insert(
        "myslenie".to_owned(),
        Value::String(if MYSLENIE.contains(&m.as_str()) { m } else { String::new() }),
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
pub fn ustaw_opcje_skrzynki(
    w: &Wpis,
    zmiany: &Value,
    z: &dyn Wywolania,
) -> Result<Value, Blad> {
    let mut d = wybor_skrzynki(w)?;
    let Some(zm_map) = zmiany.as_object() else {
        return Ok(opcje_skrzynki(w)?);
    };
    let Value::Object(mapa) = &mut d else {
        return Ok(opcje_skrzynki(w)?);
    };
    if let Some(v) = zm_map.get("myslenie") {
        let m = match v {
            x if truthy(x) => str_py(x),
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

fn podsumowanie_puste() -> Value {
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

fn licznik_pusty() -> Value {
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

fn epoka(kiedy: &str) -> f64 {
    iso_epoch(kiedy).unwrap_or(0.0)
}

fn liczba_json(u: &Value, k: &str) -> i64 {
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
        m.insert(
            "kompresja".to_owned(),
            self.kompresja.clone().unwrap_or(Value::Null),
        );
        Value::Object(m)
    }
}

#[derive(Debug, Clone)]
pub struct StanSesji {
    ino: u64,
    od: u64,
    wynik: WynikSesji,
    dni: HashMap<String, f64>,
    rodzic: HashMap<String, Option<String>>,
    galaz: HashMap<String, (i64, Option<Value>)>,
    lisc: Option<String>,
    lisc_policzony: Option<String>,
    wpis: Option<String>,
}

impl StanSesji {
    fn nowy(ino: u64) -> Self {
        StanSesji {
            ino,
            od: 0,
            wynik: WynikSesji::puste(),
            dni: HashMap::new(),
            rodzic: HashMap::new(),
            galaz: HashMap::new(),
            lisc: None,
            lisc_policzony: None,
            wpis: None,
        }
    }
}

static PODSUMOWANIA: LazyLock<Mutex<HashMap<String, StanSesji>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn wpis_drzewa(s: &mut StanSesji, linia: &[u8]) -> Option<String> {
    let (i, rodzic) = if let Some((id, par)) = parsuj_glowe(linia) {
        (id, par)
    } else if linia.starts_with(b"{") && !linia.starts_with(br#"{"type":"message""#) {
        let Ok(v) = serde_json::from_slice::<Value>(linia) else {
            return None;
        };
        let Some(mapa) = v.as_object() else {
            return None;
        };
        let Some(Value::String(id)) = mapa.get("id") else {
            return None;
        };
        let rodzic = match mapa.get("parentId") {
            Some(Value::String(p)) => Some(p.clone()),
            _ => None,
        };
        (id.clone(), rodzic)
    } else {
        return None;
    };
    s.rodzic.insert(i.clone(), rodzic);
    s.lisc = Some(i.clone());
    Some(i)
}

fn zmiana(s: &mut StanSesji, linia: &[u8]) {
    let Ok(Value::Object(e)) = serde_json::from_slice::<Value>(linia) else {
        return;
    };
    let typ = e.get("type").and_then(Value::as_str);
    let czas = match e.get("timestamp") {
        Some(v) => epoka(&str_py(v)),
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
            if let Some(wpis) = &s.wpis {
                s.galaz.insert(wpis.clone(), (po, Some(kompresja)));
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
            s.wynik.fast_sesji =
                Some(e.get("serviceTier").and_then(Value::as_str) == Some("priority"));
            s.wynik.fast_czas = czas;
        }
        Some("model_change") => {
            if let Some(model) = e.get("model").filter(|v| truthy(v)) {
                s.wynik.model = str_py(model);
                s.wynik.dostawca = String::new();
            }
        }
        _ => {}
    }
}

fn na_galezi(s: &mut StanSesji) {
    let Some(lisc) = s.lisc.clone() else {
        return;
    };
    if s.lisc_policzony.as_deref() == Some(lisc.as_str()) {
        return;
    }
    let mut kontekst = 0i64;
    let mut kompresja: Option<Value> = None;
    let mut i = Some(lisc.clone());
    let mut ostatni = lisc.clone();
    let mut widziane: HashSet<String> = HashSet::new();
    while let Some(obecny) = i.clone() {
        if widziane.contains(&obecny) || (kontekst != 0 && kompresja.is_some()) {
            break;
        }
        widziane.insert(obecny.clone());
        if let Some((k, z)) = s.galaz.get(&obecny) {
            if kontekst == 0 {
                kontekst = *k;
            }
            if kompresja.is_none() {
                kompresja = z.clone();
            }
        }
        ostatni = obecny.clone();
        i = match s.rodzic.get(&obecny) {
            Some(Some(rodzic)) => Some(rodzic.clone()),
            _ => None,
        };
    }
    if kontekst != 0 {
        s.wynik.kontekst = kontekst;
    }
    if kompresja.is_some() || (i.is_none() && s.rodzic.contains_key(&ostatni)) {
        s.wynik.kompresja = kompresja;
    }
    s.lisc_policzony = Some(lisc);
}

fn dolicz_usage(s: &mut StanSesji, u: &Value, model: &str, dostawca: &str, kiedy: &str) {
    let koszt = match u.get("cost").and_then(Value::as_object).and_then(|c| c.get("total")) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::Bool(b)) => if *b { 1.0 } else { 0.0 },
        _ => 0.0,
    };
    let kontekst =
        liczba_json(u, "input") + liczba_json(u, "cacheRead") + liczba_json(u, "cacheWrite");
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
    if kontekst != 0 {
        if let Some(wpis) = &s.wpis {
            s.galaz.insert(wpis.clone(), (kontekst, None));
        }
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
        let Ok(Value::Object(e)) = serde_json::from_slice::<Value>(linia) else {
            return;
        };
        let Some(Value::Object(m)) = e.get("message") else {
            return;
        };
        if m.get("role").and_then(Value::as_str) == Some("assistant") {
            if let Some(Value::Object(u)) = m.get("usage") {
                dolicz_usage(
                    s,
                    &Value::Object(u.clone()),
                    &str_or_empty(m.get("model")),
                    &str_or_empty(m.get("provider")),
                    &str_or_empty(e.get("timestamp")),
                );
            }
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
            let koniec = (t + 37).min(linia.len());
            let fragment = dekoduj_ascii_replace(&linia[start..koniec]);
            fragment.split('"').next().unwrap_or("").to_owned()
        }
        _ => String::new(),
    };
    let model = napis_po(linia, b"\"model\":\"", i);
    let provider = napis_po(linia, b"\"provider\":\"", i);
    dolicz_usage(s, &u, &model, &provider, &kiedy);
}

/// Model ostatniej odpowiedzi i zużycie sesji z pliku *.jsonl (przyrostowo).
pub fn podsumowanie_sesji(w: &Wpis, z: &dyn Wywolania) -> Result<Value, Blad> {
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
    let meta = match fs::metadata(&plik) {
        Ok(m) => m,
        Err(_) => {
            let mut v = podsumowanie_puste();
            if let Value::Object(ref mut m) = v {
                m.insert("koszt_dzis".to_owned(), Value::from(0.0));
            }
            return Ok(v);
        }
    };
    let ino = ino_z_meta(&meta);
    let rozmiar = meta.len();
    let mut s = match mapa.get(&klucz) {
        Some(istniejacy) if istniejacy.ino == ino && rozmiar >= istniejacy.od => {
            istniejacy.clone()
        }
        _ => StanSesji::nowy(ino),
    };
    if rozmiar > s.od {
        let wynik = (|| -> Result<(), Blad> {
            let mut plik_otwarty = File::open(&plik).map_err(|e| Blad::systemu(e, &plik))?;
            plik_otwarty
                .seek(SeekFrom::Start(s.od))
                .map_err(|e| Blad::systemu(e, &plik))?;
            let mut reszta: Vec<u8> = Vec::new();
            loop {
                let mut bufor = vec![0u8; KAWALEK];
                let n = plik_otwarty
                    .read(&mut bufor)
                    .map_err(|e| Blad::systemu(e, &plik))?;
                if n == 0 {
                    break;
                }
                let mut dane = reszta.clone();
                dane.extend_from_slice(&bufor[..n]);
                let koniec = dane
                    .iter()
                    .rposition(|&b| b == b'\n')
                    .map(|i| i + 1)
                    .unwrap_or(0);
                for linia in dane[..koniec].split(|&b| b == b'\n') {
                    dolicz(&mut s, linia);
                }
                s.od += koniec as u64;
                reszta = dane[koniec..].to_vec();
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
    mapa.insert(klucz, s);
    if let Value::Object(ref mut m) = wynik {
        m.insert("koszt_dzis".to_owned(), Value::from(koszt_dzis));
    }
    Ok(wynik)
}

fn ino_z_meta(meta: &fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.ino() as u64
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_index().unwrap_or(0)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = meta;
        0
    }
}

/// Wartość ZMIENNA_SKRZYNKI procesu (Linux: /proc/<pid>/environ); bez /proc pusty tekst.
pub fn znak_skrzynki(pid: Option<i64>) -> String {
    let Some(pid) = pid else {
        return String::new();
    };
    let Ok(dane) = fs::read(format!("/proc/{pid}/environ")) else {
        return String::new();
    };
    let prefiks = format!("{ZMIENNA_SKRZYNKI}=");
    for z in dane.split(|&b| b == 0) {
        if z.starts_with(prefiks.as_bytes()) {
            return String::from_utf8_lossy(&z[prefiks.len()..]).into_owned();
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
    if let Some(Value::String(s)) = d.get("silnik") {
        if SILNIKI.contains(&s.as_str()) {
            wynik.insert("silnik".to_owned(), Value::String(s.clone()));
        }
    }
    wynik.insert("sesja_obca".to_owned(), Value::String(str_or_empty(d.get("sesja_obca"))));
    if let Some(v) = d.get("omp_wie_do") {
        if !matches!(v, Value::Bool(_)) {
            if let Some(i) = v.as_i64() {
                wynik.insert("omp_wie_do".to_owned(), Value::from(i.max(0)));
            }
        }
    }
    Ok(Value::Object(wynik))
}

/// Zapis silnik.json z scaleniem zmian.
pub fn zapisz_silnik(
    w: &Wpis,
    zmiany: &Value,
    z: &dyn Wywolania,
) -> Result<Value, Blad> {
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
    for linia in splitlines_py(&tekst) {
        if let Ok(Value::Object(d)) = serde_json::from_str::<Value>(linia) {
            wynik.push(Value::Object(d));
        }
    }
    Ok(wynik)
}

/// Konfiguracja silnika wpisu.
pub fn konfig_silnika(w: &Wpis, nazwa: &str) -> Value {
    let Some(Value::Object(silniki)) = Some(&w.silniki) else {
        return Value::Object(Map::new());
    };
    match silniki.get(nazwa) {
        Some(v) if v.is_object() => v.clone(),
        _ => Value::Object(Map::new()),
    }
}

/// rpc ze stanu, gdy żyją i skrzynka, i jej proces omp.
pub fn proces_skrzynki(
    w: &Wpis,
    s: Option<&Value>,
    z: &dyn Wywolania,
) -> Result<Option<Value>, Blad> {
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

fn bez_tury(nowe_len: usize, wynik: &Value) -> &'static str {
    if nowe_len == 0 {
        return "wolny";
    }
    let najstarsza = wynik
        .get("najstarsza_s")
        .and_then(float_z_value)
        .unwrap_or(0.0);
    if najstarsza < START_S {
        "pracuje"
    } else {
        "kolejka"
    }
}

/// Stan rozmówcy dla odznak.
pub fn stan(
    w: &Wpis,
    teraz_monotonic: f64,
    przerwanie: Przerwanie<'_>,
    z: &dyn Wywolania,
) -> Result<Value, Blad> {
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
    if let Some(pierwszy) = nowe.first() {
        if let Ok(meta) = fs::metadata(pierwszy) {
            if let Some(mtime) = mtime_float(&meta) {
                let wiek = round_ties(teraz_epoch() - mtime);
                wynik.insert("najstarsza_s".to_owned(), Value::from(wiek as i64));
            }
        }
    }
    let s = z.czytaj_stan(w)?;
    let null = Value::Null;
    let tura_val = s.get("tura");
    let tura = match tura_val {
        Some(Value::Object(m)) if !m.is_empty() => Some(Value::Object(m.clone())),
        _ => None,
    };
    if let Some(tura_obj) = &tura {
        let pid = tura_obj.get("pid").unwrap_or(&null);
        if z.zyje(pid) {
            let mut t = Map::new();
            for k in ["id", "pid", "start", "klucze", "sama"] {
                t.insert(k.to_owned(), tura_obj.get(k).cloned().unwrap_or(Value::Null));
            }
            if let Some(silnik) = tura_obj.get("silnik") {
                if truthy(silnik) {
                    t.insert("silnik".to_owned(), silnik.clone());
                }
            }
            wynik.insert("stan".to_owned(), Value::String("pracuje".to_owned()));
            wynik.insert("tura".to_owned(), Value::Object(t));
            return Ok(Value::Object(wynik));
        }
    }
    let limit = match s.get("limit") {
        Some(Value::Object(m)) if !m.is_empty() => Some(m),
        _ => None,
    };
    if let Some(lim) = limit {
        let do_val = match lim.get("do") {
            Some(v) if truthy(v) => float_z_value(v),
            _ => Some(0.0),
        };
        let do_f = match do_val {
            Some(v) => v,
            None => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "could not convert value to float",
                ))
            }
        };
        if do_f > teraz_epoch() {
            let limit_do = match lim.get("do").and_then(float_z_value) {
                Some(v) => v,
                None => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "could not convert value to float",
                    ))
                }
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
        wynik.insert(
            "proces_od".to_owned(),
            r.get("od").cloned().unwrap_or(Value::Null),
        );
    }
    let term = match s.get("terminal") {
        Some(Value::Object(m)) if !m.is_empty() => Some(Value::Object(m.clone())),
        _ => None,
    };
    let term_zyje = term
        .as_ref()
        .is_some_and(|t| z.zyje(t.get("pid").unwrap_or(&null)));
    if rpc.is_none() {
        let blokada = z.blokada_zajeta(w)?;
        let dzier = if blokada {
            true
        } else {
            z.dzierzawa(w, DZIERZAWA_S, teraz_monotonic, przerwanie)? == Some(true)
        };
        if dzier {
            let sk = match s.get("skrzynka") {
                Some(Value::Object(m)) if !m.is_empty() => Some(m),
                _ => None,
            };
            if !term_zyje && sk.is_some_and(|m| z.zyje(m.get("pid").unwrap_or(&null))) {
                wynik.insert("stan".to_owned(), Value::String("pracuje".to_owned()));
                return Ok(Value::Object(wynik));
            }
            if term_zyje
                && z.terminal_w_tle(term.as_ref().unwrap().get("pid").unwrap_or(&null), przerwanie)?
            {
                if z.ostatni_ruch_s(w)? >= W_TLE_S {
                    let stan_str = bez_tury(nowe.len(), &Value::Object(wynik.clone()));
                    wynik.insert("stan".to_owned(), Value::String(stan_str.to_owned()));
                    wynik.insert("powod".to_owned(), Value::String("terminal w tle".to_owned()));
                    return Ok(Value::Object(wynik));
                }
                wynik.insert(
                    "powod".to_owned(),
                    Value::String("terminal w tle, pracuje".to_owned()),
                );
            }
            wynik.insert("stan".to_owned(), Value::String("terminal".to_owned()));
            if term_zyje {
                wynik.insert(
                    "terminal_od".to_owned(),
                    term.as_ref()
                        .unwrap()
                        .get("od")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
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
                Some(v) if truthy(v) => str_py(v),
                _ => "praca w tle".to_owned(),
            };
            let opis: String = opis.chars().take(120).collect();
            let mut wpis = Map::new();
            wpis.insert("opis".to_owned(), Value::String(opis));
            wpis.insert("od".to_owned(), mapa.get("od").cloned().unwrap_or(Value::Null));
            out.push(Value::Object(wpis));
        } else {
            unlink_brak(&p)?;
        }
    }
    Ok(out)
}

/// Pomocnicy sesji z innych narzędzi (wpis w-tle z polem pomocnik).
pub fn pomocnicy(w: &Wpis, z: &dyn Wywolania) -> Result<Vec<Value>, Blad> {
    let Some(skrzynka) = &w.skrzynka else {
        return Ok(Vec::new());
    };
    let k = skrzynka.join("w-tle");
    if !is_dir(&k) {
        return Ok(Vec::new());
    }
    let pliki = pliki_json(&k)?;
    let mut out: Vec<Value> = Vec::new();
    let null = Value::Null;
    for p in pliki {
        let Ok(Some(Value::Object(d))) = wczytaj_json(&p) else {
            continue;
        };
        let Some(Value::Object(pom)) = d.get("pomocnik") else {
            continue;
        };
        if !z.zyje(d.get("pid").unwrap_or(&null)) {
            continue;
        }
        let nazwa = match pom.get("nazwa") {
            Some(v) if truthy(v) => str_py(v),
            _ => match d.get("opis") {
                Some(v) if truthy(v) => str_py(v),
                _ => "pomocnik".to_owned(),
            },
        };
        let nazwa: String = nazwa.chars().take(60).collect();
        let narzedzie = match pom.get("narzedzie") {
            Some(v) if truthy(v) => str_py(v),
            _ => String::new(),
        };
        let narzedzie: String = narzedzie.chars().take(40).collect();
        let od = match d.get("od") {
            Some(v @ Value::Number(_)) | Some(v @ Value::Bool(_)) => v.clone(),
            _ => Value::Null,
        };
        let mut widok = Map::new();
        widok.insert("nazwa".to_owned(), Value::String(nazwa));
        widok.insert("stan".to_owned(), Value::String("pracuje".to_owned()));
        widok.insert("faza".to_owned(), Value::String("narzedzie".to_owned()));
        widok.insert("narzedzie".to_owned(), Value::String(narzedzie));
        widok.insert("od".to_owned(), od);
        widok.insert("koniec".to_owned(), Value::Null);
        if let Some(model) = pom.get("model").filter(|v| truthy(v)) {
            let model: String = str_py(model).chars().take(80).collect();
            widok.insert("model".to_owned(), Value::String(model));
            if let Some(poziom) = pom.get("poziom").filter(|v| truthy(v)) {
                let poziom: String = str_py(poziom).chars().take(20).collect();
                widok.insert("poziom".to_owned(), Value::String(poziom));
            }
        }
        out.push(Value::Object(widok));
    }
    out.sort_by(|a, b| {
        let oa = a.get("od").and_then(float_z_value).unwrap_or(0.0);
        let ob = b.get("od").and_then(float_z_value).unwrap_or(0.0);
        oa.partial_cmp(&ob)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                a.get("nazwa")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .cmp(b.get("nazwa").and_then(Value::as_str).unwrap_or(""))
            })
    });
    Ok(out)
}

/// `_plik_klucza(klucz)`.
pub fn plik_klucza_public(klucz: &str) -> Result<String, Blad> {
    plik_klucza(klucz)
}

fn plik_klucza(klucz: &str) -> Result<String, Blad> {
    if !pelny_klucz(klucz) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "zły klucz wiadomości",
        ));
    }
    Ok(format!("panel-{klucz}.json"))
}

/// `_znajdz(w, nazwa)`.
pub fn znajdz_public(
    w: &Wpis,
    nazwa: &str,
) -> Result<Option<(String, PathBuf)>, Blad> {
    znajdz(w, nazwa)
}

fn znajdz(w: &Wpis, nazwa: &str) -> Result<Option<(String, PathBuf)>, Blad> {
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
pub fn tura_trwa_public(w: &Wpis, z: &dyn Wywolania) -> Result<bool, Blad> {
    tura_trwa(w, z)
}

fn tura_trwa(w: &Wpis, z: &dyn Wywolania) -> Result<bool, Blad> {
    let s = z.czytaj_stan(w)?;
    let tura = match s.get("tura") {
        Some(Value::Object(m)) => Some(m),
        _ => None,
    };
    if let Some(t) = tura {
        let null = Value::Null;
        if t.get("silnik").is_some_and(truthy) {
            return Ok(false);
        }
        return Ok(z.zyje(t.get("pid").unwrap_or(&null))
            && z.proces_skrzynki(w, Some(&s))?.is_some());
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
        let _ = (w, z);
        return Ok(false);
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
        let Ok(Value::Object(d)) = serde_json::from_str::<Value>(&tekst) else {
            return Ok(false);
        };
        if d.get("wlaczony").is_some_and(truthy) {
            return Ok(false);
        }
        let t = z.czytaj_stan(w)?;
        let tura = match t.get("tura") {
            Some(Value::Object(m)) => Some(m),
            _ => None,
        };
        let null = Value::Null;
        if let Some(t) = tura {
            if z.zyje(t.get("pid").unwrap_or(&null)) {
                if let Some(Value::Array(klucze)) = t.get("klucze") {
                    if klucze.iter().any(|v| v.as_str() == Some(klucz)) {
                        return Ok(false);
                    }
                }
            }
        }
        let wycofane = katalog_skrzynki(w, "wycofane")?;
        if let Err(e) = fs::create_dir(&wycofane) {
            if !is_dir(&wycofane) {
                return Ok(false);
            }
            let _ = e;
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
pub fn dopisz(
    w: &Wpis,
    tekst: &str,
    klucz: &str,
    media: &[String],
    z: &dyn Wywolania,
) -> Result<Value, Blad> {
    let mut dodatki = Map::new();
    dodatki.insert("steer".to_owned(), Value::Bool(true));
    let r = z.wyslij(w, tekst, klucz, media, &dodatki)?;
    let tryb = if tura_trwa(w, z)? {
        "steer"
    } else {
        "kolejka"
    };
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
    if d.get("wlaczony").is_some_and(truthy) {
        wynik.insert("stan".to_owned(), Value::String("wlaczony".to_owned()));
        wynik.insert(
            "tura".to_owned(),
            d.get("wlaczony").cloned().unwrap_or(Value::Null),
        );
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
            let start = stan_str == "pracuje"
                && !s.get("tura").is_some_and(truthy);
            wynik.insert("start".to_owned(), Value::Bool(start));
        }
        return Ok(Value::Object(wynik));
    }
    if gdzie == "zrobione" {
        let stan_str = if d.get("zatrzymana").is_some_and(truthy) {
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
        Some(v) if truthy(v) => str_py(v),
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
        let Ok(Value::Object(z)) = serde_json::from_slice::<Value>(linia) else {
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
pub fn proces_tury(
    w: &Wpis,
    pid: &Value,
    silnik: &str,
    przerwanie: Przerwanie<'_>,
) -> Result<bool, Blad> {
    let Some(pid_int) = int_z_value(pid) else {
        return Ok(false);
    };
    let argv: Vec<String>;
    match fs::read(format!("/proc/{pid_int}/cmdline")) {
        Ok(dane) => {
            argv = dane
                .split(|&b| b == 0)
                .filter(|a| !a.is_empty())
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect();
        }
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
                    argv = tekst.split_whitespace().map(str::to_owned).collect();
                }
            }
        }
    }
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
    Ok(tekst.contains("omp")
        && argv.iter().any(|a| a == &sesje_str)
        && argv.iter().any(|a| a == "--session-dir"))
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
        Some(v) if truthy(v) => return Ok(false),
        _ => Map::new(),
    };
    let Some(Value::Array(klucze)) = tura.get("klucze") else {
        return Ok(false);
    };
    let ident = system::py_strip(&str_or_empty(tura.get("id"))).to_owned();
    if ident.is_empty() {
        return Ok(false);
    }
    if let Some(id) = id_tury {
        if klucz.is_some() || id != ident.as_str() {
            return Ok(false);
        }
    } else {
        let Some(k) = klucz else {
            return Ok(false);
        };
        if k.is_empty() || !klucze.iter().any(|v| v.as_str() == Some(k)) {
            return Ok(false);
        }
    }
    let null = Value::Null;
    let pid = tura.get("pid").unwrap_or(&null);
    if !truthy(pid) {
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
    let nazwa = cel
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| PLIK_ZATRZYMAJ.to_owned());
    let tmp = cel.with_file_name(format!(".{nazwa}.{}.tmp", token_hex(8)));
    let wynik_zapisu = (|| -> Result<(), Blad> {
        let mut plik = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| Blad::systemu(e, &tmp))?;
        let mut d = Map::new();
        d.insert("id".to_owned(), Value::String(ident.clone()));
        d.insert(
            "pliki".to_owned(),
            tura.get("pliki").cloned().unwrap_or(Value::Array(Vec::new())),
        );
        d.insert(
            "klucze".to_owned(),
            tura.get("klucze").cloned().unwrap_or(Value::Array(Vec::new())),
        );
        let tekst = dumps_py_kompakt(&Value::Object(d), true);
        plik.write_all(tekst.as_bytes()).map_err(|e| Blad::systemu(e, &tmp))?;
        plik.sync_all().map_err(|e| Blad::systemu(e, &tmp))?;
        drop(plik);
        zamien(&tmp, &cel).map_err(|e| Blad::systemu2(e, &tmp, &cel))?;
        Ok(())
    })();
    let _ = unlink_brak(&tmp);
    wynik_zapisu?;
    if z.proces_skrzynki(w, Some(&s))?.is_some() {
        return Ok(true);
    }
    let id_tekst = match tura.get("id") {
        Some(v) if truthy(v) => str_py(v),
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
    let tekst = manifest::tekst_pythona(&Value::from(teraz_epoch()));
    fs::write(&p, tekst.as_bytes()).map_err(|e| Blad::systemu(e, &p))
}

/// Komendy, które skrzynka wykonuje.
pub fn komendy_omp(w: &Wpis) -> Vec<Value> {
    if !w.blad.is_empty() {
        return Vec::new();
    }
    let mut wynik = Vec::new();
    let mut compact = Map::new();
    compact.insert("nazwa".to_owned(), Value::String("compact".to_owned()));
    compact.insert(
        "opis".to_owned(),
        Value::String(OPIS_KOMENDY_COMPACT.to_owned()),
    );
    compact.insert(
        "aliasy".to_owned(),
        Value::Array(
            ALIASY_COMPACT
                .iter()
                .map(|a| Value::String((*a).to_owned()))
                .collect(),
        ),
    );
    wynik.push(Value::Object(compact));
    if let Value::Object(komendy) = &w.komendy_wpisu {
        for (n, d) in komendy {
            let opis = d.get("opis").cloned().unwrap_or(Value::String(String::new()));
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
    let n = system::py_strip(nazwa)
        .trim_start_matches('/')
        .to_lowercase();
    if let Some(w) = w {
        if let Value::Object(mapa) = &w.komendy_wpisu {
            if mapa.contains_key(&n) {
                return Ok(n);
            }
        }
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
    for p in [komendy.join(format!("{klucz}.json")), komendy.join("zrobione").join(format!("{klucz}.json"))] {
        if exists(&p) {
            let mut m = Map::new();
            m.insert("plik".to_owned(), Value::String(path_string(&p)));
            m.insert("nowy".to_owned(), Value::Bool(false));
            return Ok(Value::Object(m));
        }
    }
    let wlasna = match &w.komendy_wpisu {
        Value::Object(mapa) => match mapa.get(&n) {
            Some(Value::Object(d)) => Some(d.clone()),
            _ => None,
        },
        _ => None,
    };
    if let Some(d) = wlasna {
        let polecenie = d
            .get("polecenie")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(OsString::from)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let uruchomienie = uruchom_proces(&polecenie, true, Some(Duration::from_secs(60)), przerwanie);
        let (wynik, blad): (String, Option<String>) = match uruchomienie {
            Err(BladUruchomienia::Przerwanie(e)) => return Err(Blad::bez_sciezki(e)),
            Err(BladUruchomienia::Io(e)) => {
                let tekst = format!("{e}");
                let b = if tekst.is_empty() {
                    "OSError".to_owned()
                } else {
                    tekst.chars().take(300).collect()
                };
                (String::new(), Some(b))
            }
            Ok(wynik) if wynik.timeout => (
                String::new(),
                Some("TimeoutExpired".to_owned()),
            ),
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
        dane.insert(
            "blad".to_owned(),
            blad.map(Value::String).unwrap_or(Value::Null),
        );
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
        Value::Array(a) => a.iter().map(str_py).collect::<Vec<_>>().join(" "),
        v if truthy(v) => str_py(v),
        _ => String::new(),
    };
    let arg_trim: String = system::py_strip(&arg).chars().take(4000).collect();
    let plik = komendy.join(format!("{klucz}.json"));
    let mut dane = Map::new();
    dane.insert("nazwa".to_owned(), Value::String(n));
    dane.insert("argumenty".to_owned(), Value::String(arg_trim));
    dane.insert("klucz".to_owned(), Value::String(klucz.to_owned()));
    dane.insert("stan".to_owned(), Value::String("kolejka".to_owned()));
    dane.insert(
        "czas".to_owned(),
        Value::String(czas_lokalny_format("%Y-%m-%d %H:%M:%S")),
    );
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
    pliki_json(&komendy)
}

/// Wynik komendy: {stan, wynik, blad} i opcjonalnie kompresja.
pub fn wynik_komendy(w: &Wpis, klucz: &str) -> Result<Value, Blad> {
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
    let sciezki = [
        (komendy.join("zrobione").join(format!("{klucz}.json")), true),
        (komendy.join(format!("{klucz}.json")), false),
    ];
    for (p, gotowa) in sciezki {
        let dane = match fs::read(&p) {
            Ok(dane) => dane,
            Err(_) => continue,
        };
        let d = match std::str::from_utf8(&dane) {
            Ok(tekst) => match serde_json::from_str::<Value>(tekst) {
                Ok(Value::Object(m)) => m,
                _ => Map::new(),
            },
            Err(_) => Map::new(),
        };
        if gotowa {
            let mut w_wynik = Map::new();
            let blad_val = d.get("blad").filter(|v| truthy(v)).cloned();
            w_wynik.insert(
                "stan".to_owned(),
                Value::String(if blad_val.is_some() { "blad" } else { "gotowe" }.to_owned()),
            );
            w_wynik.insert(
                "wynik".to_owned(),
                Value::String(str_or_empty(d.get("wynik"))),
            );
            w_wynik.insert(
                "blad".to_owned(),
                blad_val.as_ref().map(|v| Value::String(str_py(v))).unwrap_or(Value::Null),
            );
            if let Some(Value::Object(k)) = d.get("kompresja") {
                let mut komp = Map::new();
                for klucz_k in ["przed", "po", "procent"] {
                    if let Some(v) = k.get(klucz_k) {
                        if matches!(v, Value::Number(_) | Value::Bool(_)) {
                            komp.insert(klucz_k.to_owned(), v.clone());
                        }
                    }
                }
                w_wynik.insert("kompresja".to_owned(), Value::Object(komp));
            }
            return Ok(Value::Object(w_wynik));
        }
        let stan = if d.get("stan").and_then(Value::as_str) == Some("pracuje") {
            "pracuje"
        } else {
            "kolejka"
        };
        wynik.insert("stan".to_owned(), Value::String(stan.to_owned()));
        return Ok(Value::Object(wynik));
    }
    Ok(Value::Object(wynik))
}

/// Zużycie sesji dla panelu.
pub fn licznik(w: &Wpis, z: &dyn Wywolania) -> Value {
    let puste = || licznik_pusty();
    if !w.blad.is_empty() || w.skrzynka.is_none() {
        return puste();
    }
    let skrzynka = w.skrzynka.as_ref().unwrap();
    let plik = skrzynka.join(PLIK_LICZNIKA);
    let (zapis, t_zapisu) = (|| -> Result<(Map<String, Value>, f64), ()> {
        let tekst = wczytaj_tekst(&plik).map_err(|_| ())?;
        let v: Value = serde_json::from_str(&tekst).map_err(|_| ())?;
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
        } else if let Some(p) = p {
            if !uzupelnij_z_pliku(&mut wynik, p, &zapis, t_sesji) {
                return puste();
            }
        } else {
            return Value::Object(wynik);
        }
    } else if let Some(p) = p {
        if !uzupelnij_z_pliku(&mut wynik, p, &zapis, t_sesji) {
            return puste();
        }
    } else {
        return Value::Object(wynik);
    }
    if let Some(p) = p {
        for k in ["wejscie", "wyjscie", "cache_odczyt", "cache_zapis", "koszt"] {
            let stara = match wynik.get(k) {
                Some(v) if truthy(v) => match liczba_wartosc(v) {
                    Some(x) => x,
                    None => return puste(),
                },
                _ => LiczbaWartosc::Int(0),
            };
            let nowa = if k == "koszt" {
                LiczbaWartosc::Float(round_ties_dec(p.get(k).and_then(float_z_value).unwrap_or(0.0), 6))
            } else {
                LiczbaWartosc::Int(p.get(k).and_then(int_z_value).unwrap_or(0))
            };
            wynik.insert(k.to_owned(), max_liczba(stara, nowa));
        }
        wynik.insert(
            "koszt_dzis".to_owned(),
            Value::from(round_ties_dec(
                p.get("koszt_dzis").and_then(float_z_value).unwrap_or(0.0),
                6,
            )),
        );
        if let Some(Value::Object(k)) = p.get("kompresja").filter(|v| truthy(v)) {
            wynik.insert("kompresja".to_owned(), Value::Object(k.clone()));
            let czas_k = k.get("czas").and_then(float_z_value).unwrap_or(0.0);
            let po_truthy = k.get("po").is_some_and(truthy);
            if czas_k > t_zapisu && po_truthy {
                wynik.insert(
                    "kontekst".to_owned(),
                    p.get("kontekst").cloned().unwrap_or(Value::from(0)),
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
    let fast = if o_f.is_some() && (fs.is_none() || t_wyboru >= fs_t) {
        Value::Bool(o_f.unwrap())
    } else if let Some(f) = fs {
        Value::Bool(f)
    } else {
        match zapis.get("fast") {
            Some(Value::Bool(b)) => Value::Bool(*b),
            _ => Value::Null,
        }
    };
    wynik.insert("fast".to_owned(), fast);
    let okno = match wynik.get("okno") {
        Some(v) if truthy(v) => match int_z_value(v) {
            Some(x) => x,
            None => return puste(),
        },
        _ => 0,
    };
    let procent = if okno != 0 {
        let kontekst = match wynik.get("kontekst") {
            Some(v) if truthy(v) => match int_z_value(v) {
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
pub fn wyczysc_dzierzawy() {
    DZIERZAWY.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// Liczba wpisów pamięci dzierżaw.
pub fn dlugosc_dzierzaw() -> usize {
    DZIERZAWY.lock().unwrap_or_else(|e| e.into_inner()).len()
}

/// Czyści pamięć podsumowań sesji.
pub fn wyczysc_podsumowania() {
    PODSUMOWANIA.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// Liczba wpisów pamięci podsumowań sesji.
pub fn dlugosc_podsumowan() -> usize {
    PODSUMOWANIA.lock().unwrap_or_else(|e| e.into_inner()).len()
}

/// Pusty słownik podsumowania sesji (jak `_podsumowanie_puste`).
pub fn podsumowanie_puste_public() -> Value {
    podsumowanie_puste()
}

/// Pusty licznik (jak `LICZNIK_PUSTY`).
pub fn licznik_pusty_public() -> Value {
    licznik_pusty()
}

/// `_liczba(u, k)`.
pub fn liczba_public(u: &Value, k: &str) -> i64 {
    liczba_json(u, k)
}

/// `_epoka(kiedy)`.
pub fn epoka_public(kiedy: &str) -> f64 {
    epoka(kiedy)
}

/// `_bez_tury(nowe, wynik)`.
pub fn bez_tury_public(nowe_len: usize, wynik: &Value) -> &'static str {
    bez_tury(nowe_len, wynik)
}

/// Stan podsumowania z wartości Pythona (słownika stanu).
pub fn stan_z_value(v: &Value) -> StanSesji {
    let mapa = v.as_object();
    let get = |k: &str| mapa.and_then(|m| m.get(k));
    let ino = get("ino").and_then(int_z_value).unwrap_or(0).max(0) as u64;
    let od = get("od").and_then(int_z_value).unwrap_or(0).max(0) as u64;
    let wynik = match get("wynik") {
        Some(Value::Object(m)) => {
            let mut w = WynikSesji::puste();
            w.model = str_or_empty(m.get("model"));
            w.dostawca = str_or_empty(m.get("dostawca"));
            w.odpowiedzi = m.get("odpowiedzi").and_then(int_z_value).unwrap_or(0);
            w.wejscie = m.get("wejscie").and_then(int_z_value).unwrap_or(0);
            w.wyjscie = m.get("wyjscie").and_then(int_z_value).unwrap_or(0);
            w.cache_odczyt = m.get("cache_odczyt").and_then(int_z_value).unwrap_or(0);
            w.cache_zapis = m.get("cache_zapis").and_then(int_z_value).unwrap_or(0);
            w.koszt = m.get("koszt").and_then(float_z_value).unwrap_or(0.0);
            w.kontekst = m.get("kontekst").and_then(int_z_value).unwrap_or(0);
            w.myslenie_sesji = str_or_empty(m.get("myslenie_sesji"));
            w.myslenie_czas = m.get("myslenie_czas").and_then(float_z_value).unwrap_or(0.0);
            w.fast_sesji = m.get("fast_sesji").and_then(Value::as_bool);
            w.fast_czas = m.get("fast_czas").and_then(float_z_value).unwrap_or(0.0);
            w.kompresja = m.get("kompresja").filter(|x| truthy(x)).cloned();
            w
        }
        _ => WynikSesji::puste(),
    };
    let mut dni = HashMap::new();
    if let Some(Value::Object(m)) = get("dni") {
        for (k, v) in m {
            if let Some(f) = float_z_value(v) {
                dni.insert(k.clone(), f);
            }
        }
    }
    let mut rodzic = HashMap::new();
    if let Some(Value::Object(m)) = get("rodzic") {
        for (k, v) in m {
            rodzic.insert(
                k.clone(),
                match v {
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                },
            );
        }
    }
    let mut galaz = HashMap::new();
    if let Some(Value::Object(m)) = get("galaz") {
        for (k, v) in m {
            if let Value::Array(a) = v {
                let kt = a.first().and_then(int_z_value).unwrap_or(0);
                let z = a.get(1).filter(|x| truthy(x)).cloned();
                galaz.insert(k.clone(), (kt, z));
            }
        }
    }
    StanSesji {
        ino,
        od,
        wynik,
        dni,
        rodzic,
        galaz,
        lisc: get("lisc").and_then(Value::as_str).map(str::to_owned),
        lisc_policzony: get("lisc_policzony").and_then(Value::as_str).map(str::to_owned),
        wpis: get("wpis").and_then(Value::as_str).map(str::to_owned),
    }
}

/// Słownik stanu podsumowania z wartości rdzenia.
pub fn stan_do_value(s: &StanSesji) -> Value {
    let mut m = Map::new();
    m.insert("ino".to_owned(), Value::from(s.ino));
    m.insert("od".to_owned(), Value::from(s.od));
    m.insert("wynik".to_owned(), s.wynik.do_value());
    let mut dni = Map::new();
    let mut dni_posortowane: Vec<(&String, &f64)> = s.dni.iter().collect();
    dni_posortowane.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in dni_posortowane {
        dni.insert(k.clone(), Value::from(*v));
    }
    m.insert("dni".to_owned(), Value::Object(dni));
    let mut rodzic = Map::new();
    let mut rodzic_posortowane: Vec<(&String, &Option<String>)> = s.rodzic.iter().collect();
    rodzic_posortowane.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in rodzic_posortowane {
        rodzic.insert(
            k.clone(),
            v.as_ref().map(|x| Value::String(x.clone())).unwrap_or(Value::Null),
        );
    }
    m.insert("rodzic".to_owned(), Value::Object(rodzic));
    let mut galaz = Map::new();
    let mut galaz_posortowane: Vec<(&String, &(i64, Option<Value>))> = s.galaz.iter().collect();
    galaz_posortowane.sort_by(|a, b| a.0.cmp(b.0));
    for (k, (kt, z)) in galaz_posortowane {
        galaz.insert(
            k.clone(),
            Value::Array(vec![
                Value::from(*kt),
                z.clone().unwrap_or(Value::Null),
            ]),
        );
    }
    m.insert("galaz".to_owned(), Value::Object(galaz));
    m.insert(
        "lisc".to_owned(),
        s.lisc.clone().map(Value::String).unwrap_or(Value::Null),
    );
    m.insert(
        "lisc_policzony".to_owned(),
        s.lisc_policzony
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    m.insert(
        "wpis".to_owned(),
        s.wpis.clone().map(Value::String).unwrap_or(Value::Null),
    );
    Value::Object(m)
}

/// `_wpis_drzewa(s, linia)` na słowniku stanu.
pub fn wpis_drzewa_public(s: &mut StanSesji, linia: &[u8]) -> Option<String> {
    wpis_drzewa(s, linia)
}

/// `_zmiana(s, linia)` na słowniku stanu.
pub fn zmiana_public(s: &mut StanSesji, linia: &[u8]) {
    zmiana(s, linia)
}

/// `_na_galezi(s)` na słowniku stanu.
pub fn na_galezi_public(s: &mut StanSesji) {
    na_galezi(s)
}

/// `_dolicz(s, linia)` na słowniku stanu.
pub fn dolicz_public(s: &mut StanSesji, linia: &[u8]) {
    dolicz(s, linia)
}

/// `_dolicz_usage(s, u, model, dostawca, kiedy)` na słowniku stanu.
pub fn dolicz_usage_public(
    s: &mut StanSesji,
    u: &Value,
    model: &str,
    dostawca: &str,
    kiedy: &str,
) {
    dolicz_usage(s, u, model, dostawca, kiedy)
}

/// `_napis_po(linia, klucz, przed)`.
pub fn napis_po_public(linia: &[u8], klucz: &[u8], przed: usize) -> String {
    napis_po(linia, klucz, przed)
}

fn licznik_klucze() -> [&'static str; 14] {
    [
        "model", "kontekst", "okno", "procent", "wejscie", "wyjscie", "cache_odczyt", "cache_zapis",
        "koszt", "koszt_dzis", "czas", "myslenie", "fast", "kompresja",
    ]
}

#[derive(Debug, Clone, Copy)]
enum LiczbaWartosc {
    Int(i64),
    Float(f64),
}

impl LiczbaWartosc {
    fn f64(self) -> f64 {
        match self {
            LiczbaWartosc::Int(i) => i as f64,
            LiczbaWartosc::Float(f) => f,
        }
    }
}

fn liczba_wartosc(v: &Value) -> Option<LiczbaWartosc> {
    match v {
        Value::Bool(b) => Some(LiczbaWartosc::Int(i64::from(*b))),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(LiczbaWartosc::Int(i))
            } else {
                Some(LiczbaWartosc::Float(n.as_f64()?))
            }
        }
        _ => None,
    }
}

fn max_liczba(a: LiczbaWartosc, b: LiczbaWartosc) -> Value {
    let wybor = if a.f64() >= b.f64() { a } else { b };
    match wybor {
        LiczbaWartosc::Int(i) => Value::from(i),
        LiczbaWartosc::Float(f) => Value::from(f),
    }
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
            Some(v) if truthy(v) => match int_z_value(v) {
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
        p.get("kontekst").cloned().unwrap_or(Value::from(0)),
    );
    wynik.insert(
        "wejscie".to_owned(),
        p.get("wejscie").cloned().unwrap_or(Value::from(0)),
    );
    wynik.insert(
        "wyjscie".to_owned(),
        p.get("wyjscie").cloned().unwrap_or(Value::from(0)),
    );
    wynik.insert(
        "cache_odczyt".to_owned(),
        p.get("cache_odczyt").cloned().unwrap_or(Value::from(0)),
    );
    wynik.insert(
        "cache_zapis".to_owned(),
        p.get("cache_zapis").cloned().unwrap_or(Value::from(0)),
    );
    wynik.insert(
        "koszt".to_owned(),
        Value::from(round_ties_dec(
            p.get("koszt").and_then(float_z_value).unwrap_or(0.0),
            6,
        )),
    );
    wynik.insert("czas".to_owned(), Value::from(t_sesji));
    wynik.insert("okno".to_owned(), Value::from(okno));
    true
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
        if let Some(limit) = timeout {
            if start.elapsed() >= limit {
                let _ = child.kill();
                przekroczono = true;
                break child.wait().ok();
            }
        }
        if let Err(e) = przerwanie() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(BladUruchomienia::Przerwanie(e));
        }
        thread::sleep(Duration::from_millis(10));
    };
    let stdout = stdout_handle
        .take()
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .take()
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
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
    use crate::testowe::Katalog;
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
        fn wpis_z(
            &self,
            klucz: &str,
            surowy: &Value,
            dom: Option<&Path>,
        ) -> Result<Option<Wpis>, Blad> {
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
        fn dzierzawa(
            &self,
            _w: &Wpis,
            _pamiec: f64,
            _teraz: f64,
            _p: Przerwanie<'_>,
        ) -> Result<Option<bool>, Blad> {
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
        fn proces_tury(
            &self,
            _w: &Wpis,
            _pid: &Value,
            _silnik: &str,
            _p: Przerwanie<'_>,
        ) -> Result<bool, Blad> {
            Ok(self.proces_tury)
        }
        fn stan(
            &self,
            _w: &Wpis,
            _teraz: f64,
            _p: Przerwanie<'_>,
        ) -> Result<Value, Blad> {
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
        assert_eq!(bezpieczna(ok.to_str().unwrap(), Some(dom)).unwrap(), Some(ok_rozw));
        assert_eq!(bezpieczna("/etc/skrzynka", Some(dom)).unwrap(), None);
        assert_eq!(bezpieczna("", Some(dom)).unwrap(), None);
        assert_eq!(bezpieczna("wzgledna", Some(dom)).unwrap(), None);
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
        assert_eq!(program_narzedzi(&stary).unwrap(), nowy.to_string_lossy().into_owned());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(venvs.join("narzedzia-7a424e7199dd"), venvs.join("narzedzia"))
                .unwrap();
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
        let w = wpis_z("gpu", &surowy, Some(dom), &BrakZaleznosci)
            .unwrap()
            .unwrap();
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
        let wz = wpis_z("zly", &zly, Some(dom), &BrakZaleznosci)
            .unwrap()
            .unwrap();
        assert_eq!(wz.blad, "niebezpieczna ścieżka");
        assert_eq!(
            wpis_z("x", &json!({"panel": {"zaplecze": "hermes"}}), Some(dom), &BrakZaleznosci).unwrap().map(|w| w.klucz),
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
        assert_eq!(lista.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), vec!["gpu", "op"]);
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
        fs::write(&plik, "# konto\nEMAIL=a@b.pl\nexport NUMES_API_KEY='nk-123'\nZLA LINIA\n").unwrap();
        let mut w = wpis_testowy(&k);
        w.sekrety = vec![("NUMES_API_KEY".to_owned(), plik.clone())];
        assert_eq!(env_sekretow(&w), vec![("NUMES_API_KEY".to_owned(), "nk-123".to_owned())]);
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
        assert_eq!(program_omp_z(Some(OsStr::new("/x/omp")), None, dom).as_deref(), Some("/x/omp"));
        assert_eq!(program_omp_z(Some(OsStr::new("")), Some(OsStr::new("/y/omp")), dom).as_deref(), Some("/y/omp"));
        let zapas = dom.join(".local").join("bin").join("omp");
        fs::create_dir_all(zapas.parent().unwrap()).unwrap();
        fs::write(&zapas, "").unwrap();
        assert_eq!(program_omp_z(None, None, dom), Some(zapas.to_string_lossy().into_owned()));
        assert!(program_omp().is_ok());
        let w = wpis_testowy(&k);
        assert!(!blokada_zajeta(&w).unwrap());
        let blok = skrzynka_path(&w).unwrap().join("sesja.lock");
        fs::create_dir_all(blok.parent().unwrap()).unwrap();
        fs::write(&blok, "").unwrap();
        let zamek = crate::przenosne::Zamek::new(&blok, false);
        let trzymana = zamek.zajmij(&mut || Ok(())).unwrap();
        assert!(blokada_zajeta(&w).unwrap());
        drop(trzymana);
        assert!(!blokada_zajeta(&w).unwrap());
    }

    #[test]
    fn test_czytaj_zapisz_stan_i_atomowo() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        assert_eq!(czytaj_stan(&w).unwrap(), Value::Object(Map::new()));
        let s = zapisz_stan(&w, &json!({"tura": {"id": "t1"}}), &BrakZaleznosci).unwrap();
        assert_eq!(s.get("tura").and_then(|v| v.get("id")).and_then(Value::as_str), Some("t1"));
        let s2 = zapisz_stan(&w, &json!({"limit": null}), &BrakZaleznosci).unwrap();
        assert_eq!(s2.get("tura").and_then(|v| v.get("id")).and_then(Value::as_str), Some("t1"));
        let plik = skrzynka_path(&w).unwrap().join("proba.json");
        zapisz_atomowo(&plik, &json!({"a": 1, "b": "ż"})).unwrap();
        let tekst = fs::read_to_string(&plik).unwrap();
        assert!(tekst.contains("\n \"a\": 1,"));
        assert!(tekst.contains("\"b\": \"ż\""));
        let wczytane: Value = serde_json::from_str(&tekst).unwrap();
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
        assert!(tekst.contains(" próba\n"));
        assert_eq!(sygnal_konca(Some(-15.0)).as_deref(), Some("SIGTERM"));
        assert_eq!(sygnal_konca(Some(130.0)).as_deref(), Some("SIGINT"));
        assert_eq!(sygnal_konca(Some(0.0)), None);
        assert_eq!(nazwa_sygnalu(15).unwrap(), "SIGTERM");
        assert!(nazwa_sygnalu(999).is_err());
        assert!(!sygnal(&w, &Value::from(0), 15, "test", "powód", false).unwrap());
        let tekst = fs::read_to_string(skrzynka_path(&w).unwrap().join("sesja.log")).unwrap();
        assert!(tekst.contains("sygnał SIGTERM dla omp 0 od test"));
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
        let p2 = sesje.join(format!("x_{}.jsonl", w.sesja));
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
        let opcje = ustaw_opcje_skrzynki(
            &w,
            &json!({"myslenie": "high", "fast": true}),
            &BrakZaleznosci,
        )
        .unwrap();
        assert_eq!(opcje.get("myslenie").and_then(Value::as_str), Some("high"));
        assert_eq!(opcje.get("fast"), Some(&Value::Bool(true)));
        assert_eq!(opcje_skrzynki(&w).unwrap(), opcje);
        let blad = ustaw_opcje_skrzynki(&w, &json!({"myslenie": "bardzo"}), &BrakZaleznosci);
        assert!(blad.is_err());
        assert_eq!(opcje_skrzynki(&w).unwrap().get("myslenie").and_then(Value::as_str), Some("high"));
        let _ = ustaw_opcje_skrzynki(
            &w,
            &json!({"myslenie": "", "fast": null}),
            &BrakZaleznosci,
        )
        .unwrap();
        assert_eq!(opcje_skrzynki(&w).unwrap(), json!({"myslenie": "", "fast": null}));
        ustaw_model_skrzynki(&w, "", &BrakZaleznosci).unwrap();
        assert!(!k.sciezka().join("skrzynka").join(PLIK_MODELU).exists());
        assert_eq!(myslenie_z_argumentow(&["--thinking".to_owned(), "high".to_owned()]), "high");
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
    use crate::testowe::Katalog;
    use chrono::Local;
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
        let tekst: String = linie
            .iter()
            .map(|v| serde_json::to_string(v).unwrap() + "\n")
            .collect();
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
        assert_eq!(liczba_public(&json!({"x": 12.9, "b": true}), "x"), 12);
        assert_eq!(liczba_public(&json!({"b": true}), "b"), 0);
        assert_eq!(liczba_public(&json!({}), "brak"), 0);
    }

    #[test]
    fn test_pomocnicze_podsumowania() {
        assert_eq!(podsumowanie_puste_public().get("odpowiedzi"), Some(&Value::from(0)));
        assert_eq!(epoka_public("2026-12-21T10:00:00+00:00"), 1797847200.0);
        assert_eq!(epoka_public("zle"), 0.0);
        let linia = br#"{"type":"message","id":"a","parentId":null,"message":{"role":"assistant"}}"#;
        let mut s = StanSesji::nowy(0);
        assert_eq!(wpis_drzewa_public(&mut s, linia).as_deref(), Some("a"));
        assert_eq!(napis_po_public(br#"xx"model":"m1","usage":{"a":1}"#, br#""model":""#, 100), "m1");
        assert_eq!(bez_tury_public(0, &json!({"najstarsza_s": 5})), "wolny");
        assert_eq!(bez_tury_public(1, &json!({"najstarsza_s": 5})), "pracuje");
        assert_eq!(bez_tury_public(1, &json!({"najstarsza_s": 35})), "kolejka");
        let mut s = StanSesji::nowy(0);
        let wpis = json!({"type": "message", "id": "a", "parentId": null,
                          "message": {"role": "assistant", "usage": {"input": 10, "cacheRead": 5}}});
        dolicz_public(&mut s, serde_json::to_string(&wpis).unwrap().as_bytes());
        let st = stan_do_value(&s);
        assert_eq!(st.get("wynik").and_then(|v| v.get("kontekst")).and_then(Value::as_i64), Some(15));
        let s2 = stan_z_value(&st);
        assert_eq!(stan_do_value(&s2).get("wynik").and_then(|v| v.get("kontekst")), Some(&Value::from(15)));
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
        assert_eq!(silnik_skrzynki(&w).unwrap().get("silnik").and_then(Value::as_str), Some("grok"));
        assert_eq!(
            ustaw_silnik(&w, "OMP", &BrakZaleznosci).unwrap(),
            json!({"silnik": "omp", "sesja_obca": "", "omp_wie_do": 0})
        );
        assert!(ustaw_silnik(&w, "claude", &BrakZaleznosci).is_err());
        let skrzynka = skrzynka_path(&w).unwrap();
        fs::create_dir_all(&skrzynka).unwrap();
        fs::write(
            skrzynka.join(PLIK_OBCYCH),
            "{\"a\": 1}\nzepsute\n[1, 2]\n{\"b\": 2}\n",
        )
        .unwrap();
        let obce = obce_tury(&w).unwrap();
        assert_eq!(obce.len(), 2);
        let mut w2 = w.clone();
        w2.silniki = json!({"agy": {"program": "agy", "model": "x"}, "zle": 1});
        assert_eq!(
            konfig_silnika(&w2, "agy"),
            json!({"program": "agy", "model": "x"})
        );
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
        assert_eq!(plik_klucza_public("k1").unwrap(), "panel-k1.json");
        assert!(plik_klucza_public("../zly").is_err());
    }

    #[test]
    fn test_stan_i_przebieg() {
        let k = Katalog::nowy();
        let mut w = wpis_testowy(&k);
        let p = || -> io::Result<()> { Ok(()) };
        let mut przerw = p;
        let z = ZStub {
            program: None,
            ..Default::default()
        };
        let s = stan(&w, 1000.0, &mut przerw, &z).unwrap();
        assert_eq!(s.get("stan").and_then(Value::as_str), Some("offline"));
        w.blad = "zły wpis".to_owned();
        assert_eq!(stan(&w, 1000.0, &mut przerw, &z).unwrap().get("powod").and_then(Value::as_str), Some("zły wpis"));
        w.blad.clear();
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
        assert!(s.get("powod").and_then(Value::as_str).unwrap().starts_with("limit konta do "));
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
        let r1 = wyslij(&w, "zrób test", "k1", &["/x/a.png".to_owned()], &Map::new(), &BrakZaleznosci).unwrap();
        assert_eq!(r1.get("nowy"), Some(&Value::Bool(true)));
        let r2 = wyslij(&w, "zrób test", "k1", &[], &Map::new(), &BrakZaleznosci).unwrap();
        assert_eq!(r2.get("nowy"), Some(&Value::Bool(false)));
        assert_eq!(r1.get("plik"), r2.get("plik"));
        let plik = skrzynka_path(&w).unwrap().join("nowe").join("panel-k1.json");
        let d: Value = serde_json::from_str(&fs::read_to_string(&plik).unwrap()).unwrap();
        assert_eq!(d.get("zrodlo").and_then(Value::as_str), Some("panel"));
        assert_eq!(d.get("media"), Some(&json!(["/x/a.png"])));
        assert!(wyslij(&w, "x", "../zly", &[], &Map::new(), &BrakZaleznosci).is_err());
        let dop = dopisz(&w, "i jeszcze", "k2", &[], &BrakZaleznosci).unwrap();
        assert_eq!(dop.get("tryb").and_then(Value::as_str), Some("kolejka"));
        let d2: Value = serde_json::from_str(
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
        assert!(wycofaj(&w, "k2", &BrakZaleznosci).unwrap());
        assert!(skrzynka_path(&w).unwrap().join("wycofane").join("panel-k2.json").exists());
        assert!(!wycofaj(&w, "k2", &BrakZaleznosci).unwrap());
        let p = przebieg(&w, "k2", 0.0, &mut nic, &BrakZaleznosci).unwrap();
        assert_eq!(p.get("stan").and_then(Value::as_str), Some("zatrzymane"));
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
        write!(f, "ta\", \"tekst\": \" ma\"}}\n").unwrap();
        let (z2, od2) = ogon(&w, tura, od).unwrap();
        assert_eq!(z2, vec![json!({"typ": "delta", "tekst": " ma"})]);
        assert_eq!(od2, plik_tury.metadata().unwrap().len() as i64);
        assert_eq!(ogon(&w, "../../etc/passwd", 0).unwrap(), (Vec::new(), 0));
        assert_eq!(rozmiar_tury(&w, tura), plik_tury.metadata().unwrap().len() as i64);
        assert_eq!(rozmiar_tury(&w, "../../x"), -1);
    }

    #[test]
    fn test_w_tle_i_pomocnicy() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        let katalog = skrzynka_path(&w).unwrap().join("w-tle");
        fs::create_dir_all(&katalog).unwrap();
        let pid = std::process::id();
        zapisz_json(&katalog.join(format!("{pid}.json")), &json!({"pid": pid, "opis": "wgranie 177", "od": 1}));
        let tlo = w_tle(&w, &BrakZaleznosci).unwrap();
        assert_eq!(tlo.len(), 1);
        assert_eq!(tlo[0].get("opis").and_then(Value::as_str), Some("wgranie 177"));
        zapisz_json(&katalog.join("0.json"), &json!({"pid": 0, "opis": "x"}));
        let tlo = w_tle(&w, &BrakZaleznosci).unwrap();
        assert_eq!(tlo.len(), 1);
        assert!(!katalog.join("0.json").exists());
        zapisz_json(
            &katalog.join(format!("{pid}.json")),
            &json!({"pid": pid, "opis": "Neon", "od": 2,
                    "pomocnik": {"nazwa": "Neon: przegląd", "model": "gemini-4-neon", "poziom": "high", "narzedzie": "agy"}}),
        );
        let pom = pomocnicy(&w, &BrakZaleznosci).unwrap();
        assert_eq!(pom.len(), 1);
        assert_eq!(pom[0].get("nazwa").and_then(Value::as_str), Some("Neon: przegląd"));
        assert_eq!(pom[0].get("model").and_then(Value::as_str), Some("gemini-4-neon"));
        assert_eq!(pom[0].get("poziom").and_then(Value::as_str), Some("high"));
        assert_eq!(pom[0].get("narzedzie").and_then(Value::as_str), Some("agy"));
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
        let wynik = dzierzawa(&w, 2.0, 1001.0, &mut || Ok(()), &BrakZaleznosci).unwrap();
        assert_eq!(wynik, Some(false));
        wyczysc_dzierzawy();
        let _ = slad_sesji_public(&w, &BrakZaleznosci).unwrap();
    }

    #[test]
    fn test_proces_tury_i_zatrzymaj() {
        let k = Katalog::nowy();
        let w = wpis_testowy(&k);
        assert!(!proces_tury(&w, &Value::from(0), "", &mut || Ok(())).unwrap());
        assert!(!proces_tury(&w, &Value::from("zle"), "", &mut || Ok(())).unwrap());
        let z = ZStub {
            stan: json!({"tura": {"id": "t", "pid": 123, "klucze": ["k1"]}}),
            zyje: true,
            proces_tury: true,
            ..Default::default()
        };
        let mut nic = || -> io::Result<()> { Ok(()) };
        let ok = zatrzymaj(&w, Some("k1"), None, &mut nic, &z).unwrap();
        assert!(ok);
        let plik = skrzynka_path(&w).unwrap().join(PLIK_ZATRZYMAJ);
        let d: Value = serde_json::from_str(&fs::read_to_string(&plik).unwrap()).unwrap();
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
        let d: Value = serde_json::from_str(&fs::read_to_string(&plik).unwrap()).unwrap();
        assert_eq!(d.get("stan").and_then(Value::as_str), Some("kolejka"));
        assert_eq!(d.get("argumenty").and_then(Value::as_str), Some("skup się"));
        assert!(budzik.exists());
        assert!(komendy_czekajace(&w).unwrap().iter().any(|p| p.ends_with("c1.json")));
        assert_eq!(wynik_komendy(&w, "c1").unwrap().get("stan").and_then(Value::as_str), Some("kolejka"));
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
        assert_eq!(wynik.get("kompresja").and_then(|v| v.get("przed")).and_then(Value::as_i64), Some(100));
        assert!(wynik_komendy(&w, "../x").is_err());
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
        assert_eq!(licznik(&w, &BrakZaleznosci), licznik_pusty_public());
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
        assert_eq!(lic.get("model").and_then(Value::as_str), Some("anthropic/claude-sonnet-5"));
        assert_eq!(lic.get("kontekst").and_then(Value::as_i64), Some(115));
        assert_eq!(lic.get("okno").and_then(Value::as_i64), Some(0));
        assert_eq!(lic.get("procent").and_then(Value::as_f64), Some(0.0));
    }
}
