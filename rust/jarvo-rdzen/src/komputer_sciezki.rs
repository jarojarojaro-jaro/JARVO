//! Ścieżki Komputera Jarva: zapamiętane przepływy na stronach (cache przepływów, docs/KOMPUTER.md §7).
//!
//! Moduł przeniesiony z `komputer/plugin/sciezki.py`. Cała logika (zapis, odtwarzanie, wzory adresów, znaczniki
//! parametrów, sprawdzanie sekretów) jest tutaj, bez Pythona. Wiązanie PyO3 jest w `rust/jarvo-py/src/komputer_sciezki.rs`.
//!
//! Plik: `<HERMES_HOME>/sciezki-komputera.json` (dane profilu agenta), zapis atomowy.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{prawdziwa, tekst_pythona};
use crate::przenosne::nowe_linie;
use crate::system;

pub const PLIK: &str = "sciezki-komputera.json";
pub const WERSJA: i64 = 1;
pub const MAKS_NAGRANIE: usize = 60;
pub const MAKS_KROKOW: usize = 60;
pub const MAKS_SCIEZEK: usize = 200;
pub const MAKS_PACZKA: usize = 20;
pub const CZAS_CELU: i64 = 8000;
pub const CZAS_OPCJI: i64 = 1500;
pub const CZAS_PO: i64 = 15000;
pub const PONOWIENIA: usize = 5;
pub const PRZERWA_PONOWIENIA: f64 = 0.4;

pub const NAZWA: &str = r"^[\w][\w .,:/+()-]{1,59}$";
pub const ZNACZNIK: &str = r"\{([a-z_][a-z0-9_]{0,30})(\|-)?\}";
pub const NAZWA_PARAMU: &str = r"^[a-z_][a-z0-9_]{0,30}$";
pub const POLE_TAJNE: &str = r"hasł|hasl|password|passw|\bpass\b|\bpin\b|\bkod|code|otp|2fa|\bsms|cvv|cvc|blik|token|sekret|secret|weryfikac|verif";
pub const POLE_HASLA: &str = r"hasł|hasl|password|passw|\bpass\b";
pub const ROLE_TAJNE: [&str; 1] = ["password text"];
pub const SEKRET_TEKST: &str = r"sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|xox[abpr]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{30,}|eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}|-----BEGIN [A-Z ]*PRIVATE KEY|(?<![\d])(?:\d[ -]?){12,18}\d(?![\d])";
pub const DLUGI_TOKEN: &str = r"[A-Za-z0-9]{32,}";
pub const PARAMY_TAJNE: &str = r"token|sess|^sid$|auth|key|^code$|kod|sig|password|passwd|hasl|otp|ticket|nonce|csrf|jwt|secret|^state$|access|refresh";
pub const BANER: &str = r"^(?:akceptuj\w*|zaakceptuj\w*|zgadzam\w*|zgoda|accept\w*|agree|allow\w*|zezwól\w*|ok, rozumiem|rozumiem|odrzuć\w*|odrzucam|reject\w*|decline|tylko niezbędne|only necessary|zamknij|close|nie teraz|później|not now|nie, dziękuję|no thanks|x|×|✕)(?!\w)";
pub const BANER_SLOWA: &str = r"cookie|ciasteczk|plików cookie|zgod";
pub const OBCE: [&str; 6] = [
    "pid",
    "window_id",
    "session",
    "snapshot_id",
    "element_token",
    "delivery_mode",
];
pub const NUMERY: [&str; 3] = ["element_index", "from_element", "to_element"];
pub const ALIASY: [(&str, &str); 6] = [
    ("type", "type_text"),
    ("key", "press_key"),
    ("press", "press_key"),
    ("keypress", "press_key"),
    ("set", "set_value"),
    ("goto", "navigate"),
];

const WZOR_POLE_TAJNE_RDZEN: &str = r"hasł|hasl|password|passw|\bpass\b|\bpin\b|\bkod|code|otp|2fa|\bsms|cvv|cvc|blik|token|sekret|secret|weryfikac|verif";
const WZOR_POLE_HASLA_RDZEN: &str = r"hasł|hasl|password|passw|\bpass\b";
const WZOR_PARAMY_TAJNE_RDZEN: &str = r"token|sess|^sid\n?$|auth|key|^code\n?$|kod|sig|password|passwd|hasl|otp|ticket|nonce|csrf|jwt|secret|^state\n?$|access|refresh";
const WZOR_BANER_RDZEN: &str = r"^(?:akceptuj\w*|zaakceptuj\w*|zgadzam\w*|zgoda|accept\w*|agree|allow\w*|zezwól\w*|ok, rozumiem|rozumiem|odrzuć\w*|odrzucam|reject\w*|decline|tylko niezbędne|only necessary|zamknij|close|nie teraz|później|not now|nie, dziękuję|no thanks|x|×|✕)";
const WZOR_SEKRET_PROSTY: &str = r"sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|xox[abpr]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{30,}|eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}|-----BEGIN [A-Z ]*PRIVATE KEY";

static LOCK: Mutex<()> = Mutex::new(());

static ZNACZNIK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(ZNACZNIK).unwrap());
static POLE_TAJNE_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_POLE_TAJNE_RDZEN)
        .case_insensitive(true)
        .build()
        .unwrap()
});
static POLE_HASLA_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_POLE_HASLA_RDZEN)
        .case_insensitive(true)
        .build()
        .unwrap()
});
static PARAMY_TAJNE_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_PARAMY_TAJNE_RDZEN)
        .case_insensitive(true)
        .build()
        .unwrap()
});
static BANER_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_BANER_RDZEN)
        .case_insensitive(true)
        .build()
        .unwrap()
});
static BANER_SLOWA_RE: LazyLock<Regex> =
    LazyLock::new(|| RegexBuilder::new(BANER_SLOWA).case_insensitive(true).build().unwrap());
static SEKRET_PROSTY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_SEKRET_PROSTY).unwrap());
static DLUGI_TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(DLUGI_TOKEN).unwrap());
static CYFRA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d$").unwrap());
static URL_ZASTAP_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(r"^([a-z][a-z0-9+.-]*://[^/?#]*)?([^?#]*)(.*)$")
        .case_insensitive(true)
        .dot_matches_new_line(true)
        .build()
        .unwrap()
});
static CYFRY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());
static NAWIASY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\[\]?]").unwrap());
static GWIAZDKI_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*+").unwrap());
static NAZWA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w][\w .,:/+()-]{1,59}\n?$").unwrap());

/// Błąd ścieżki: komunikat `BladSciezki`, brak parametru `BrakParametru` albo błąd systemowy rdzenia.
#[derive(Debug)]
pub enum BladSciezki {
    Wiadomosc(String),
    BrakParametru { nazwa: String, tajny: bool },
    Indeks,
    Blad(Blad),
}

impl From<Blad> for BladSciezki {
    fn from(blad: Blad) -> Self {
        BladSciezki::Blad(blad)
    }
}

impl std::fmt::Display for BladSciezki {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BladSciezki::Wiadomosc(tekst) => f.write_str(tekst),
            BladSciezki::BrakParametru { nazwa, .. } => f.write_str(nazwa),
            BladSciezki::Indeks => f.write_str("list index out of range"),
            BladSciezki::Blad(blad) => blad.fmt(f),
        }
    }
}

impl std::error::Error for BladSciezki {}

fn wiadomosc(tekst: impl Into<String>) -> BladSciezki {
    BladSciezki::Wiadomosc(tekst.into())
}

fn prawda(v: &Value) -> bool {
    prawdziwa(v)
}

fn tekst(v: &Value) -> String {
    tekst_pythona(v)
}

fn tekst_lub_pusty(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawda(x) => tekst(x),
        _ => String::new(),
    }
}

fn skroc_znaki(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn dlugosc_znakow(s: &str) -> usize {
    s.chars().count()
}

fn pole_nie_none(m: &Map<String, Value>, klucz: &str) -> bool {
    m.get(klucz).is_some_and(|v| !v.is_null())
}

fn pole_prawda(m: &Map<String, Value>, klucz: &str) -> bool {
    m.get(klucz).is_some_and(prawda)
}

fn pole_tekst<'a>(m: &'a Map<String, Value>, klucz: &str) -> Option<&'a str> {
    m.get(klucz).and_then(Value::as_str)
}

fn cel_pole<'a>(cel: Option<&'a Value>, klucz: &str) -> Option<&'a Value> {
    match cel {
        Some(Value::Object(mapa)) => mapa.get(klucz),
        _ => None,
    }
}

fn czy_znak_slowa(z: char) -> bool {
    z.is_alphanumeric() || z == '_'
}

fn czy_cyfra(z: char) -> bool {
    let mut bufor = [0u8; 4];
    CYFRA_RE.is_match(z.encode_utf8(&mut bufor))
}

fn czy_granica(z: char) -> bool {
    matches!(
        z,
        '0'..='9'
            | 'A'..='Z'
            | 'a'..='z'
            | '_'
            | '{'
            | '}'
            | '|'
            | 'ą'
            | 'ć'
            | 'ę'
            | 'ł'
            | 'ń'
            | 'ó'
            | 'ś'
            | 'ź'
            | 'ż'
            | 'Ą'
            | 'Ć'
            | 'Ę'
            | 'Ł'
            | 'Ń'
            | 'Ó'
            | 'Ś'
            | 'Ź'
            | 'Ż'
    )
}

fn znacznik_re() -> &'static Regex {
    &ZNACZNIK_RE
}

fn pole_tajne(s: &str) -> bool {
    POLE_TAJNE_RE.is_match(s)
}

fn pole_hasla(s: &str) -> bool {
    POLE_HASLA_RE.is_match(s)
}

fn param_tajny(s: &str) -> bool {
    PARAMY_TAJNE_RE.is_match(s)
}

fn baner_match(s: &str) -> bool {
    match BANER_RE.find(s) {
        Some(m) if m.start() == 0 => match s[m.end()..].chars().next() {
            None => true,
            Some(z) => !czy_znak_slowa(z),
        },
        _ => false,
    }
}

fn baner_slowa(s: &str) -> bool {
    BANER_SLOWA_RE.is_match(s)
}

/// `_wyglada_na_token`: napis ma i cyfrę, i literę.
pub fn wyglada_na_token(t: &str) -> bool {
    t.chars().any(|c| c.is_numeric()) && t.chars().any(|c| c.is_alphabetic())
}

fn dlugie_toki(s: &str) -> bool {
    DLUGI_TOKEN_RE.find_iter(s).any(|m| wyglada_na_token(m.as_str()))
}

fn zawiera_sekret_tekst(s: &str) -> bool {
    if SEKRET_PROSTY_RE.is_match(s) {
        return true;
    }
    // Wzór karty: (?<![\d])(?:\d[ -]?){12,18}\d(?![\d]).
    let znaki: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < znaki.len() {
        let poprzedni = if i == 0 { None } else { Some(znaki[i - 1]) };
        if !czy_cyfra(znaki[i]) || poprzedni.is_some_and(czy_cyfra) {
            i += 1;
            continue;
        }
        let mut liczba_cyfr = 0usize;
        let mut poprzednia_cyfra = false;
        let mut j = i;
        while j < znaki.len() {
            if czy_cyfra(znaki[j]) {
                liczba_cyfr += 1;
                poprzednia_cyfra = true;
                j += 1;
                if (13..=19).contains(&liczba_cyfr) {
                    let nastepny = znaki.get(j).copied();
                    if !nastepny.is_some_and(czy_cyfra) {
                        return true;
                    }
                }
            } else if (znaki[j] == ' ' || znaki[j] == '-') && poprzednia_cyfra {
                if j + 1 < znaki.len() && czy_cyfra(znaki[j + 1]) {
                    poprzednia_cyfra = false;
                    j += 1;
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        i += 1;
    }
    false
}

fn ident_watku() -> String {
    format!("{:?}", thread::current().id())
}

fn rodzic_pathlib(p: &Path) -> PathBuf {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if cfg!(windows) { b'\\' } else { b'/' };
    if b == b"." || b.last() == Some(&sep) {
        return n;
    }
    match n.parent() {
        Some(par) if par.as_os_str().is_empty() => PathBuf::from("."),
        Some(par) => system::pathlib(par.as_os_str()),
        None => n,
    }
}

fn nazwa_path(p: &Path) -> String {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if cfg!(windows) { b'\\' } else { b'/' };
    if b.is_empty() || b == b"." || b.last() == Some(&sep) {
        return String::new();
    }
    let start = b.iter().rposition(|&z| z == sep).map_or(0, |i| i + 1);
    let czesc = &b[start..];
    if cfg!(windows) && czesc.len() == 2 && czesc[0].is_ascii_alphabetic() && czesc[1] == b':' {
        return String::new();
    }
    String::from_utf8_lossy(czesc).into_owned()
}

fn plik_z(hermes_home: Option<&OsStr>, dom: Result<PathBuf, Blad>) -> Result<PathBuf, BladSciezki> {
    let dom_hermesa = hermes_home.map(system::py_strip_os).unwrap_or_default();
    let baza = if dom_hermesa.is_empty() {
        dom.map_err(BladSciezki::Blad)?.join(".hermes")
    } else {
        PathBuf::from(dom_hermesa)
    };
    let pelna = system::pathlib(baza.as_os_str()).join(PLIK);
    Ok(system::pathlib(pelna.as_os_str()))
}

/// `<HERMES_HOME>/sciezki-komputera.json` albo `~/.hermes/sciezki-komputera.json`.
pub fn plik() -> Result<PathBuf, BladSciezki> {
    let dom = std::env::var_os("HERMES_HOME");
    plik_z(dom.as_deref(), system::dom())
}

fn json_escaped_napis(s: &str, out: &mut String) {
    out.push('"');
    for z in s.chars() {
        match z {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            z if (z as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", z as u32)),
            z => out.push(z),
        }
    }
    out.push('"');
}

fn repr_float(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    let zapis = format!("{x:e}");
    let (mantysa, wykladnik) = zapis.split_once('e').unwrap_or((&zapis, "0"));
    let wykladnik: i32 = wykladnik.parse().unwrap_or(0);
    let znak = if mantysa.starts_with('-') { "-" } else { "" };
    let cyfry: String = mantysa.chars().filter(char::is_ascii_digit).collect();
    if (-4..16).contains(&wykladnik) {
        let kropka = wykladnik + 1;
        let liczba = if kropka <= 0 {
            format!("0.{}{cyfry}", "0".repeat(kropka.unsigned_abs() as usize))
        } else if kropka as usize >= cyfry.len() {
            format!("{cyfry}{}.0", "0".repeat(kropka as usize - cyfry.len()))
        } else {
            format!("{}.{}", &cyfry[..kropka as usize], &cyfry[kropka as usize..])
        };
        format!("{znak}{liczba}")
    } else {
        let mantysa = if cyfry.len() > 1 {
            format!("{}.{}", &cyfry[..1], &cyfry[1..])
        } else {
            cyfry
        };
        format!(
            "{znak}{mantysa}e{}{:02}",
            if wykladnik < 0 { '-' } else { '+' },
            wykladnik.unsigned_abs()
        )
    }
}

fn json_pisz(v: &Value, indent: Option<usize>, poziom: usize, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&i.to_string());
            } else if let Some(u) = n.as_u64() {
                out.push_str(&u.to_string());
            } else if let Some(f) = n.as_f64() {
                out.push_str(&repr_float(f));
            } else {
                out.push_str(&n.to_string());
            }
        }
        Value::String(s) => json_escaped_napis(s, out),
        Value::Array(lista) => {
            if lista.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, x) in lista.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if let Some(n) = indent {
                    out.push('\n');
                    for _ in 0..(poziom + 1) * n {
                        out.push(' ');
                    }
                } else if i > 0 {
                    out.push(' ');
                }
                json_pisz(x, indent, poziom + 1, out);
            }
            if let Some(n) = indent {
                out.push('\n');
                for _ in 0..poziom * n {
                    out.push(' ');
                }
            }
            out.push(']');
        }
        Value::Object(mapa) => {
            if mapa.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (k, x)) in mapa.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if let Some(n) = indent {
                    out.push('\n');
                    for _ in 0..(poziom + 1) * n {
                        out.push(' ');
                    }
                } else if i > 0 {
                    out.push(' ');
                }
                json_escaped_napis(k, out);
                out.push_str(": ");
                json_pisz(x, indent, poziom + 1, out);
            }
            if let Some(n) = indent {
                out.push('\n');
                for _ in 0..poziom * n {
                    out.push(' ');
                }
            }
            out.push('}');
        }
    }
}

fn json_dumps(v: &Value, indent: Option<usize>) -> String {
    let mut out = String::new();
    json_pisz(v, indent, 0, &mut out);
    out
}

fn int_pythona(v: &Value) -> Result<i64, BladSciezki> {
    match v {
        Value::Null => Ok(0),
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u)
                    .map_err(|_| BladSciezki::Blad(Blad::komunikat(Rodzaj::ZlaWartosc, "int too large".to_owned())))
            } else if let Some(f) = n.as_f64() {
                Ok(f.trunc() as i64)
            } else {
                Ok(0)
            }
        }
        Value::String(s) => {
            let t = system::py_strip(s).replace('_', "");
            t.parse::<i64>().map_err(|_| {
                BladSciezki::Blad(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
                ))
            })
        }
        inne => Err(BladSciezki::Blad(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                crate::manifest::typ_pythona(inne)
            ),
        ))),
    }
}

fn dlugosc_pythona(v: &Value) -> usize {
    match v {
        Value::String(s) => dlugosc_znakow(s),
        Value::Array(a) => a.len(),
        Value::Object(o) => o.len(),
        _ => 0,
    }
}

fn napisy_wartosci(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(lista) => {
            for x in lista {
                napisy_wartosci(x, out);
            }
        }
        Value::Object(mapa) => napisy_mapy(mapa, out),
        _ => {}
    }
}

fn napisy_mapy(mapa: &Map<String, Value>, out: &mut Vec<String>) {
    for (k, v) in mapa {
        out.push(k.clone());
        napisy_wartosci(v, out);
    }
}

/// `_napisy`: napisy z wartości (klucze i wartości słowników oraz elementy list).
pub fn napisy(obj: &Value) -> Vec<String> {
    let mut out = Vec::new();
    napisy_wartosci(obj, &mut out);
    out
}

/// `BladSciezki`, gdy w czymkolwiek do zapisu jest coś jak klucz, token albo numer karty.
pub fn sprawdz_bez_sekretow(obj: &Value) -> Result<(), BladSciezki> {
    for s in napisy(obj) {
        if zawiera_sekret_tekst(&s) || dlugie_toki(&s) {
            return Err(wiadomosc(
                "w ścieżce jest coś jak klucz, token albo numer karty; tego nie zapisuję (pole hasła i kodu zostaje parametrem tajnym)",
            ));
        }
    }
    Ok(())
}

fn sprawdz_bez_sekretow_mapy(mapa: &Map<String, Value>) -> Result<(), BladSciezki> {
    let mut lista = Vec::new();
    napisy_mapy(mapa, &mut lista);
    for s in lista {
        if zawiera_sekret_tekst(&s) || dlugie_toki(&s) {
            return Err(wiadomosc(
                "w ścieżce jest coś jak klucz, token albo numer karty; tego nie zapisuję (pole hasła i kodu zostaje parametrem tajnym)",
            ));
        }
    }
    Ok(())
}

/// Odczyt pliku ścieżek; brak pliku, błąd odczytu, dekodowania albo JSON to `{}`.
pub fn wczytaj(p: Option<&Path>) -> Result<Map<String, Value>, BladSciezki> {
    let p = match p {
        Some(p) => p.to_path_buf(),
        None => plik()?,
    };
    let bajty = match fs::read(&p) {
        Ok(b) => b,
        Err(_) => return Ok(Map::new()),
    };
    let tekst = match String::from_utf8(bajty) {
        Ok(t) => nowe_linie(&t).into_owned(),
        Err(_) => return Ok(Map::new()),
    };
    let dane: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => return Ok(Map::new()),
    };
    let Some(obj) = dane.as_object() else {
        return Ok(Map::new());
    };
    let Some(Value::Object(sc)) = obj.get("sciezki") else {
        return Ok(Map::new());
    };
    let mut wynik = Map::new();
    for (k, v) in sc {
        if v.is_object() {
            wynik.insert(k.clone(), v.clone());
        }
    }
    Ok(wynik)
}

fn zajmij_zamek(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<MutexGuard<'static, ()>, BladSciezki> {
    loop {
        przerwanie().map_err(|e| BladSciezki::Blad(Blad::bez_sciezki(e)))?;
        match LOCK.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(poison)) => return Ok(poison.into_inner()),
            Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(5)),
        }
    }
}

fn czekaj_sygnal(czas: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladSciezki> {
    let mut zostalo = czas.max(0.0);
    przerwanie().map_err(|e| BladSciezki::Blad(Blad::bez_sciezki(e)))?;
    while zostalo > 0.0 {
        let krok = zostalo.min(0.05);
        thread::sleep(Duration::from_secs_f64(krok));
        zostalo -= krok;
        przerwanie().map_err(|e| BladSciezki::Blad(Blad::bez_sciezki(e)))?;
    }
    Ok(())
}

pub type Zmieniacz<'a, T, E> = dyn FnMut(&mut Map<String, Value>) -> Result<T, E> + 'a;

/// Odczyt, zmiana `fn(sciezki)` i zapis atomowy (plik tymczasowy obok i os.replace).
pub fn zmien<T, E: From<BladSciezki>>(
    fn_: &mut Zmieniacz<'_, T, E>,
    p: Option<&Path>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<T, E> {
    let p = match p {
        Some(p) => p.to_path_buf(),
        None => plik()?,
    };
    let _zamek = zajmij_zamek(przerwanie)?;
    let mut sciezki = wczytaj(Some(&p))?;
    let wynik = fn_(&mut sciezki)?;
    sprawdz_bez_sekretow_mapy(&sciezki)?;
    let pelna = system::pathlib(p.as_os_str());
    let nazwa = nazwa_path(&pelna);
    if nazwa.is_empty() {
        let klasa = if cfg!(windows) { "WindowsPath" } else { "PosixPath" };
        return Err(BladSciezki::Blad(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "{klasa}({}) has an empty name",
                system::repr_napisu(&pelna.to_string_lossy())
            ),
        ))
        .into());
    }
    let rodzic = rodzic_pathlib(&pelna);
    fs::create_dir_all(&rodzic).map_err(|e| BladSciezki::Blad(Blad::systemu(e, &rodzic)))?;
    let nazwa_tmp = OsString::from(format!(".{}.{}.{}.tmp", nazwa, std::process::id(), ident_watku()));
    let tmp = system::pathlib(rodzic.join(nazwa_tmp).as_os_str());
    let mut dokument = Map::new();
    dokument.insert("wersja".to_owned(), Value::from(WERSJA));
    dokument.insert("sciezki".to_owned(), Value::Object(sciezki));
    let mut tekst = json_dumps(&Value::Object(dokument), Some(1));
    if cfg!(windows) {
        tekst = tekst.replace('\n', "\r\n");
    }
    fs::write(&tmp, tekst.as_bytes()).map_err(|e| BladSciezki::Blad(Blad::systemu(e, &tmp)))?;
    fs::rename(&tmp, &pelna).map_err(|e| BladSciezki::Blad(Blad::systemu2(e, &tmp, &pelna)))?;
    Ok(wynik)
}

/// `urlsplit` z Pythona dla adresów używanych w module.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UrlCzesci {
    scheme: String,
    netloc: String,
    path: String,
    query: String,
    fragment: String,
}

fn podziel_scheme(url: &str) -> Option<(String, &str)> {
    let mut znaki = url.char_indices();
    let (_, pierwszy) = znaki.next()?;
    if !pierwszy.is_ascii_alphabetic() {
        return None;
    }
    for (i, z) in url.char_indices().skip(1) {
        if z == ':' {
            return Some((url[..i].to_string(), &url[i + 1..]));
        }
        if !(z.is_ascii_alphanumeric() || matches!(z, '+' | '.' | '-')) {
            return None;
        }
    }
    None
}

fn urlsplit(url: &str) -> Result<UrlCzesci, ()> {
    let oczyszczony: String = url.chars().filter(|z| !matches!(z, '\t' | '\r' | '\n')).collect();
    let url = oczyszczony.trim_start_matches(|z: char| (z as u32) <= 0x20);
    let (scheme, mut reszta) = match podziel_scheme(url) {
        Some((s, r)) => (s.to_ascii_lowercase(), r),
        None => (String::new(), url),
    };
    let mut netloc = String::new();
    if let Some(po) = reszta.strip_prefix("//") {
        let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
        netloc = po[..koniec].to_string();
        reszta = &po[koniec..];
        if netloc.contains('[') || netloc.contains(']') {
            let hostinfo = netloc.rsplit('@').next().unwrap_or("");
            if hostinfo.contains('[') {
                let Some(otwarcie) = hostinfo.find('[') else {
                    return Err(());
                };
                let Some(zamkniecie) = hostinfo[otwarcie + 1..].find(']').map(|i| otwarcie + 1 + i) else {
                    return Err(());
                };
                let po_zamknieciu = &hostinfo[zamkniecie + 1..];
                if !po_zamknieciu.is_empty() && !po_zamknieciu.starts_with(':') {
                    return Err(());
                }
                let wnetrze = &hostinfo[otwarcie + 1..zamkniecie];
                if wnetrze.is_empty() {
                    return Err(());
                }
                let wyglada_ipv6 = wnetrze.contains(':')
                    && wnetrze
                        .chars()
                        .all(|z| z.is_ascii_hexdigit() || matches!(z, ':' | '.' | '%'));
                let wyglada_ipv4 =
                    wnetrze.chars().all(|z| z.is_ascii_digit() || z == '.') && wnetrze.split('.').count() == 4;
                if !wyglada_ipv6 && !wyglada_ipv4 {
                    return Err(());
                }
                if hostinfo[..otwarcie].contains(']') {
                    return Err(());
                }
            } else if hostinfo.contains(']') {
                return Err(());
            }
        }
    }
    let (przed_fragmentem, fragment) = match reszta.find('#') {
        Some(i) => (&reszta[..i], reszta[i + 1..].to_string()),
        None => (reszta, String::new()),
    };
    let (path, query) = match przed_fragmentem.find('?') {
        Some(i) => (&przed_fragmentem[..i], przed_fragmentem[i + 1..].to_string()),
        None => (przed_fragmentem, String::new()),
    };
    Ok(UrlCzesci {
        scheme,
        netloc,
        path: path.to_string(),
        query,
        fragment,
    })
}

fn urlunsplit(scheme: &str, netloc: &str, path: &str, query: &str, fragment: &str) -> String {
    let mut url = String::new();
    if !netloc.is_empty() {
        url.push_str("//");
        url.push_str(netloc);
    } else if path.starts_with("//") {
        url.push_str("//");
    }
    if !scheme.is_empty() {
        url = format!("{scheme}:{url}");
    }
    url.push_str(path);
    if !query.is_empty() {
        url.push('?');
        url.push_str(query);
    }
    if !fragment.is_empty() {
        url.push('#');
        url.push_str(fragment);
    }
    url
}

fn hostname(cz: &UrlCzesci) -> Result<Option<String>, ()> {
    let hostinfo = cz.netloc.rsplit('@').next().unwrap_or("");
    if hostinfo.is_empty() {
        return Ok(None);
    }
    let host = if let Some(po) = hostinfo.strip_prefix('[') {
        let Some(zamkniecie) = po.find(']') else {
            return Err(());
        };
        po[..zamkniecie].to_string()
    } else {
        hostinfo.split(':').next().unwrap_or(hostinfo).to_string()
    };
    if host.is_empty() {
        return Ok(None);
    }
    Ok(Some(host.to_lowercase()))
}

fn quote_znak(z: char, safe: &str, plus_spacje: bool) -> String {
    if z.is_ascii_alphanumeric() || matches!(z, '_' | '.' | '-' | '~') || safe.contains(z) {
        return z.to_string();
    }
    if plus_spacje && z == ' ' {
        return "+".to_owned();
    }
    let mut bufor = [0u8; 4];
    let kod = z.encode_utf8(&mut bufor);
    let mut wynik = String::new();
    for b in kod.as_bytes() {
        wynik.push('%');
        wynik.push_str(&format!("{:02X}", b));
    }
    wynik
}

fn quote(s: &str, safe: &str) -> String {
    let mut wynik = String::new();
    for z in s.chars() {
        wynik.push_str(&quote_znak(z, safe, false));
    }
    wynik
}

fn quote_plus(s: &str, safe: &str) -> String {
    let mut wynik = String::new();
    for z in s.chars() {
        wynik.push_str(&quote_znak(z, safe, true));
    }
    wynik
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn unquote_plus(s: &str) -> String {
    let b = s.as_bytes();
    let mut wynik = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex_val(b[i + 1]), hex_val(b[i + 2]))
        {
            wynik.push(h * 16 + l);
            i += 3;
            continue;
        }
        if b[i] == b'+' {
            wynik.push(b' ');
        } else {
            wynik.push(b[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&wynik).into_owned()
}

fn parse_qsl(query: &str, keep_blank_values: bool) -> Vec<(String, String)> {
    let mut wynik = Vec::new();
    if query.is_empty() {
        return wynik;
    }
    for pole in query.split('&') {
        if pole.is_empty() {
            continue;
        }
        let (nazwa, wartosc) = match pole.split_once('=') {
            Some((k, v)) => (k, v),
            None => {
                if !keep_blank_values {
                    continue;
                }
                (pole, "")
            }
        };
        if nazwa.is_empty() && !keep_blank_values {
            continue;
        }
        wynik.push((unquote_plus(nazwa), unquote_plus(wartosc)));
    }
    wynik
}

fn urlencode(pary: &[(String, String)], safe: &str) -> String {
    pary.iter()
        .map(|(k, v)| format!("{}={}", quote_plus(k, safe), quote_plus(v, safe)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Domena adresu bez `www.`, małymi literami; pusty napis dla złego adresu.
pub fn domena(url: &str) -> String {
    let cz = match urlsplit(url) {
        Ok(cz) => cz,
        Err(()) => return String::new(),
    };
    let host = match hostname(&cz) {
        Ok(Some(h)) => h,
        _ => return String::new(),
    };
    if let Some(reszta) = host.strip_prefix("www.") {
        reszta.to_string()
    } else {
        host
    }
}

/// Adres bez parametrów i fragmentu, które wyglądają na token, sesję, kod albo podpis.
pub fn czysty_adres(url: &str) -> String {
    let cz = match urlsplit(url) {
        Ok(cz) => cz,
        Err(()) => return String::new(),
    };
    let query: Vec<(String, String)> = parse_qsl(&cz.query, true)
        .into_iter()
        .filter(|(k, _)| !param_tajny(k))
        .collect();
    let frag = if cz.fragment.contains('=') || DLUGI_TOKEN_RE.is_match(&cz.fragment) {
        String::new()
    } else {
        cz.fragment.clone()
    };
    urlunsplit(
        &cz.scheme,
        &cz.netloc,
        &cz.path,
        &if query.is_empty() {
            String::new()
        } else {
            urlencode(&query, "[]:,")
        },
        &frag,
    )
}

/// (postać wartości w adresie, filtr znacznika) od najdłuższej: zwykła, +, %20, -.
pub fn odmiany(wartosc: &str) -> Vec<(String, String)> {
    let mut w = vec![
        (wartosc.to_string(), String::new()),
        (quote_plus(wartosc, ""), String::new()),
        (quote(wartosc, ""), String::new()),
    ];
    if wartosc.contains(' ') {
        w.push((wartosc.replace(' ', "-"), "|-".to_owned()));
    }
    w.sort_by_key(|a| std::cmp::Reverse(dlugosc_znakow(&a.0)));
    let mut wynik = Vec::new();
    let mut byly = HashSet::new();
    for (postac, f) in w {
        if !postac.is_empty() && !byly.contains(&postac.to_lowercase()) {
            byly.insert(postac.to_lowercase());
            wynik.push((postac, f));
        }
    }
    wynik
}

fn re_escape(pattern: &str) -> String {
    const SPECJALNE: &str = "()[]{}?*+-|^$\\.&~# \t\n\r\u{0b}\u{0c}";
    let mut wynik = String::new();
    for z in pattern.chars() {
        if SPECJALNE.contains(z) {
            wynik.push('\\');
        }
        wynik.push(z);
    }
    wynik
}

/// Wartość jako całość: nie fragment słowa, liczby ani znacznika `{nazwa}`.
pub fn granica(postac: &str) -> String {
    let znaki = "0-9A-Za-ząćęłńóśźżĄĆĘŁŃÓŚŹŻ_{}|";
    format!("(?<![{znaki}]){}(?![{znaki}])", re_escape(postac))
}

fn zamien_granice(tekst: &str, postac: &str, zamiennik: &str) -> String {
    if postac.is_empty() {
        return tekst.to_string();
    }
    let re = RegexBuilder::new(&regex::escape(postac))
        .case_insensitive(true)
        .build()
        .unwrap();
    let mut wynik = String::new();
    let mut ostatni = 0usize;
    let mut od = 0usize;
    while od <= tekst.len() {
        let Some(m) = re.find(&tekst[od..]) else {
            break;
        };
        let start = od + m.start();
        let end = od + m.end();
        let przed_ok = tekst[..start].chars().next_back().is_none_or(|z| !czy_granica(z));
        let po_ok = tekst[end..].chars().next().is_none_or(|z| !czy_granica(z));
        if przed_ok && po_ok {
            wynik.push_str(&tekst[ostatni..start]);
            wynik.push_str(zamiennik);
            ostatni = end;
            od = end;
        } else {
            let krok = tekst[start..].chars().next().map_or(1, char::len_utf8);
            od = start + krok;
        }
    }
    wynik.push_str(&tekst[ostatni..]);
    wynik
}

/// Wzór adresu po kroku dla wait_for: `*host/ścieżka*`, liczby i wartości parametrów jako `*`, bez zapytania.
pub fn wzor_po(url: &str, wartosci: &Map<String, Value>) -> String {
    let cz = match urlsplit(url) {
        Ok(cz) => cz,
        Err(()) => return String::new(),
    };
    let host = match hostname(&cz) {
        Ok(Some(h)) => h,
        _ => return String::new(),
    };
    let mut sciezka = if cz.path.is_empty() {
        "/".to_owned()
    } else {
        cz.path.clone()
    };
    let mut wartosci_lista: Vec<(String, String)> = wartosci
        .values()
        .filter(|v| prawda(v))
        .map(|v| (String::new(), tekst_lub_pusty(Some(v))))
        .collect();
    wartosci_lista.sort_by_key(|a| std::cmp::Reverse(dlugosc_znakow(&a.1)));
    for (_, wartosc) in wartosci_lista {
        let mut formy = odmiany(&wartosc);
        formy.push((unquote_plus(&wartosc), String::new()));
        for (postac, _) in formy {
            sciezka = zamien_granice(&sciezka, &postac, "*");
        }
    }
    sciezka = CYFRY_RE.replace_all(&sciezka, "*").into_owned();
    sciezka = NAWIASY_RE.replace_all(&sciezka, "*").into_owned();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    GWIAZDKI_RE.replace_all(&format!("*{host}{sciezka}*"), "*").into_owned()
}

fn alias(nazwa: &str) -> Option<&'static str> {
    ALIASY.iter().find(|(z, _)| *z == nazwa).map(|(_, na)| *na)
}

pub type WynikRozbierz = (Option<String>, Map<String, Value>, Map<String, Value>);

/// (narzędzie albo None dla samego wait_for, argumenty, pola kroku wait_for/timeout_ms).
pub fn rozbierz(krok: &Value) -> Result<WynikRozbierz, BladSciezki> {
    let Some(krok_map) = krok.as_object() else {
        return Err(wiadomosc("krok to obiekt {<narzędzie>: args}"));
    };
    let mut pola = Map::new();
    for k in ["wait_for", "timeout_ms"] {
        if let Some(v) = krok_map.get(k) {
            pola.insert(k.to_owned(), v.clone());
        }
    }
    let akcje: Vec<String> = krok_map
        .keys()
        .filter(|k| !matches!(k.as_str(), "tool" | "args" | "wait_for" | "timeout_ms"))
        .cloned()
        .collect();
    let (nazwa_val, a_val): (Value, Value);
    if krok_map.contains_key("tool") && akcje.is_empty() {
        nazwa_val = krok_map.get("tool").cloned().unwrap_or(Value::Null);
        a_val = krok_map
            .get("args")
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
    } else if akcje.len() == 1 && !krok_map.contains_key("tool") {
        let k = &akcje[0];
        nazwa_val = Value::String(k.clone());
        a_val = krok_map.get(k).cloned().unwrap_or(Value::Null);
    } else if akcje.is_empty() && krok_map.contains_key("wait_for") {
        return Ok((None, Map::new(), pola));
    } else {
        return Err(wiadomosc("jeden krok to jedno działanie {<narzędzie>: args}"));
    }
    let Some(nazwa_str) = nazwa_val.as_str() else {
        return Err(wiadomosc("krok to obiekt {<narzędzie>: args}"));
    };
    let Some(a_map) = a_val.as_object() else {
        return Err(wiadomosc("krok to obiekt {<narzędzie>: args}"));
    };
    let nazwa = alias(nazwa_str).unwrap_or(nazwa_str).to_string();
    if nazwa == "wait_for" {
        pola.insert("wait_for".to_owned(), Value::Object(a_map.clone()));
        return Ok((None, Map::new(), pola));
    }
    Ok((Some(nazwa), a_map.clone(), pola))
}

pub fn zloz(nazwa: Option<&str>, a: Map<String, Value>, pola: Map<String, Value>) -> Map<String, Value> {
    let mut wynik = Map::new();
    if let Some(n) = nazwa
        && !n.is_empty()
    {
        wynik.insert(n.to_owned(), Value::Object(a));
    }
    for (k, v) in pola {
        wynik.insert(k, v);
    }
    wynik
}

/// Napis celu kroku (cel napisem), pusty bez celu.
pub fn cel_kroku(nazwa: Option<&str>, a: &Map<String, Value>) -> String {
    if nazwa == Some("type_text") {
        return tekst_lub_pusty(a.get("name"));
    }
    if let Some(v) = a.get("name").filter(|v| prawda(v)) {
        return tekst(v);
    }
    if let Some(v) = a.get("text").filter(|v| prawda(v)) {
        return tekst(v);
    }
    String::new()
}

/// Klik w baner zgody albo okno: „Akceptuję”, „Odrzuć wszystkie”, „Zamknij”, przyciski z cookie/zgodą.
pub fn opcjonalny(nazwa: Option<&str>, napis: &str, w_dialogu: bool) -> bool {
    if nazwa != Some("click") || napis.is_empty() {
        return false;
    }
    let napis: String = system::py_split(napis).collect::<Vec<_>>().join(" ");
    let dl = dlugosc_znakow(&napis);
    let baner = baner_match(&napis);
    let slowa = baner_slowa(&napis);
    (baner && (dl <= 40 || slowa)) || (slowa && dl <= 60) || (w_dialogu && dl <= 25 && baner)
}

/// Wpis nagrania z kroku paczki, który się udał: bez pól sesji, cel numerem zamieniony na napis z `cel`
/// (rola i napis z migawki albo z paragonu), tekst pola tajnego jako znacznik. `uwaga: numer` = cel bez napisu.
pub fn wpis_kroku(
    krok: &Value,
    cel: Option<&Value>,
    adres_przed: Option<&str>,
    adres_po: &str,
) -> Result<Map<String, Value>, BladSciezki> {
    let (nazwa, mut a, pola) = rozbierz(krok)?;
    for k in OBCE {
        a.remove(k);
    }
    let mut uwaga = String::new();
    if NUMERY.iter().any(|k| pole_nie_none(&a, k)) {
        let napis = system::py_strip(&tekst_lub_pusty(cel_pole(cel, "label"))).to_owned();
        if !napis.is_empty() && pole_nie_none(&a, "element_index") && !NUMERY[1..].iter().any(|k| pole_nie_none(&a, k))
        {
            a.remove("element_index");
            let klucz = if nazwa.as_deref() == Some("type_text") {
                "name"
            } else {
                "text"
            };
            let skrocony = skroc_znaki(&system::py_split(&napis).collect::<Vec<_>>().join(" "), 300);
            a.insert(klucz.to_owned(), Value::String(skrocony));
            if let Some(role) = cel_pole(cel, "role").filter(|v| prawda(v)) {
                a.insert("role".to_owned(), role.clone());
            }
        } else {
            uwaga = "numer".to_owned();
        }
    } else if pole_nie_none(&a, "x") || pole_nie_none(&a, "y") {
        uwaga = "punkt".to_owned();
    }
    let rola = if let Some(v) = cel_pole(cel, "role").filter(|v| prawda(v)) {
        tekst(v)
    } else if let Some(v) = a.get("role").filter(|v| prawda(v)) {
        tekst(v)
    } else {
        String::new()
    };
    let napis_celu = {
        let zrodlo = if let Some(v) = cel_pole(cel, "label").filter(|v| prawda(v)) {
            tekst(v)
        } else {
            cel_kroku(nazwa.as_deref(), &a)
        };
        system::py_split(&zrodlo).collect::<Vec<_>>().join(" ")
    };
    let mut tajny = String::new();
    if matches!(nazwa.as_deref(), Some("type_text") | Some("set_value")) {
        let pole = if nazwa.as_deref() == Some("type_text") {
            "text"
        } else {
            "value"
        };
        let tekst_pola = tekst_lub_pusty(a.get(pole));
        if rola.as_str() == ROLE_TAJNE[0] || pole_hasla(&napis_celu) {
            tajny = "haslo".to_owned();
        } else if pole_tajne(&napis_celu) || zawiera_sekret_tekst(&tekst_pola) || dlugie_toki(&tekst_pola) {
            tajny = "kod".to_owned();
        }
        if !tajny.is_empty() && !tekst_pola.is_empty() && !znacznik_pelny(tekst_pola.trim_end_matches('\n')) {
            let mut nowy = format!("{{{tajny}}}");
            if tekst_pola.ends_with('\n') {
                nowy.push('\n');
            }
            a.insert(pole.to_owned(), Value::String(nowy));
        }
    }
    if nazwa.as_deref() == Some("navigate") {
        let url = czysty_adres(&tekst_lub_pusty(a.get("url")));
        a.insert("url".to_owned(), Value::String(url));
    }
    let domena_przed = domena(adres_przed.unwrap_or(""));
    let mut domena_kroku = domena_przed;
    if nazwa.as_deref() == Some("navigate") {
        let url = a.get("url").cloned().unwrap_or(Value::Null);
        let d = domena(&tekst_lub_pusty(Some(&url)));
        if !d.is_empty() {
            domena_kroku = d;
        }
    }
    let mut wpis = Map::new();
    wpis.insert("krok".to_owned(), Value::Object(zloz(nazwa.as_deref(), a, pola)));
    wpis.insert(
        "adres_przed".to_owned(),
        match adres_przed {
            Some(s) => Value::String(s.to_owned()),
            None => Value::Null,
        },
    );
    wpis.insert("domena".to_owned(), Value::String(domena_kroku));
    if !adres_po.is_empty() {
        wpis.insert("po_adres".to_owned(), Value::String(czysty_adres(adres_po)));
    }
    if opcjonalny(
        nazwa.as_deref(),
        &napis_celu,
        rola.as_str() == "dialog" || rola.as_str() == "alert",
    ) {
        wpis.insert("opcjonalny".to_owned(), Value::Bool(true));
    }
    if !uwaga.is_empty() {
        wpis.insert("uwaga".to_owned(), Value::String(uwaga));
    }
    if !tajny.is_empty() {
        wpis.insert("tajne".to_owned(), Value::Array(vec![Value::String(tajny)]));
    }
    Ok(wpis)
}

fn znacznik_pelny(s: &str) -> bool {
    let re = znacznik_re();
    re.find(s).is_some_and(|m| m.start() == 0 && m.end() == s.len())
}

fn dlugosc_wartosci(v: &Value) -> usize {
    if !prawda(v) {
        return 0;
    }
    match v {
        Value::String(s) => dlugosc_znakow(s),
        Value::Array(a) => a.len(),
        Value::Object(o) => o.len(),
        _ => dlugosc_znakow(&tekst(v)),
    }
}

fn wartosc_tekst(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        _ => tekst(v),
    }
}

/// Wartości parametrów na znaczniki. W adresie tylko ścieżka i zapytanie (host zostaje).
pub fn zastap(s: &str, wartosci: &Map<String, Value>, adres: bool) -> String {
    let (poczatek, mut sciezka, mut reszta) = if adres {
        match URL_ZASTAP_RE.captures(s) {
            Some(caps) => (
                caps.get(1).map_or(String::new(), |m| m.as_str().to_owned()),
                caps.get(2).map_or(String::new(), |m| m.as_str().to_owned()),
                caps.get(3).map_or(String::new(), |m| m.as_str().to_owned()),
            ),
            None => (String::new(), String::new(), s.to_owned()),
        }
    } else {
        (String::new(), String::new(), s.to_owned())
    };
    let mut pary: Vec<(&String, &Value)> = wartosci.iter().collect();
    pary.sort_by_key(|a| std::cmp::Reverse(dlugosc_wartosci(a.1)));
    for (nazwa, wartosc) in pary {
        if !prawda(wartosc) {
            continue;
        }
        let w = wartosc_tekst(wartosc);
        if adres {
            for (postac, f) in odmiany(&w) {
                let f_sciezki = if w.contains(' ') { f } else { "|-".to_owned() };
                let zam_path = format!("{{{nazwa}{f_sciezki}}}");
                sciezka = zamien_granice(&sciezka, &postac, &zam_path);
                let zam_reszta = format!("{{{nazwa}}}");
                reszta = zamien_granice(&reszta, &postac, &zam_reszta);
            }
        } else if reszta.trim_end_matches('\n') == w.as_str() {
            let ogon = reszta[w.len()..].to_owned();
            reszta = format!("{{{nazwa}}}{ogon}");
        } else {
            let zam = format!("{{{nazwa}}}");
            reszta = zamien_granice(&reszta, &w, &zam);
        }
    }
    format!("{poczatek}{sciezka}{reszta}")
}

/// Krok z wartościami parametrów zamienionymi na znaczniki (role, klawisze i kierunki bez zmian).
pub fn szablon(krok: &Value, wartosci: &Map<String, Value>) -> Result<Map<String, Value>, BladSciezki> {
    let (nazwa, mut a, mut pola) = rozbierz(krok)?;
    let klucze: Vec<String> = a.keys().cloned().collect();
    for k in klucze {
        if matches!(k.as_str(), "text" | "name" | "value" | "url")
            && let Some(Value::String(v)) = a.get(&k).cloned()
        {
            let nowe = zastap(&v, wartosci, k == "url");
            a.insert(k, Value::String(nowe));
        }
    }
    if let Some(Value::Object(w)) = pola.get("wait_for").cloned() {
        let mut w = w;
        for k in ["text", "url"] {
            if let Some(Value::String(v)) = w.get(k).cloned() {
                let nowe = zastap(&v, wartosci, k == "url");
                w.insert(k.to_owned(), Value::String(nowe));
            }
        }
        pola.insert("wait_for".to_owned(), Value::Object(w));
    }
    Ok(zloz(nazwa.as_deref(), a, pola))
}

/// Krok ze znacznikami zastąpionymi wartościami (w adresie zakodowanymi); BrakParametru bez wartości.
pub fn wypelnij_napis(
    s: &str,
    wartosci: &Map<String, Value>,
    tajne: &HashSet<String>,
    adres: bool,
    zostaw_tajne: bool,
) -> Result<String, BladSciezki> {
    let re = znacznik_re();
    let mut wynik = String::with_capacity(s.len());
    let mut ostatni = 0usize;
    for caps in re.captures_iter(s) {
        let m = caps.get(0).unwrap();
        wynik.push_str(&s[ostatni..m.start()]);
        let nazwa = caps.get(1).map_or("", |m| m.as_str());
        let myslnik = caps.get(2).is_some();
        if tajne.contains(nazwa) && zostaw_tajne {
            wynik.push_str(m.as_str());
        } else {
            if !wartosci.contains_key(nazwa) {
                return Err(BladSciezki::BrakParametru {
                    nazwa: nazwa.to_owned(),
                    tajny: tajne.contains(nazwa),
                });
            }
            let mut w = wartosci.get(nazwa).map(tekst_pythona).unwrap_or_default();
            if myslnik {
                w = w.replace(' ', "-");
            }
            let zam = if adres {
                if myslnik { quote(&w, "-") } else { quote_plus(&w, "") }
            } else {
                w
            };
            wynik.push_str(&zam);
        }
        ostatni = m.end();
    }
    wynik.push_str(&s[ostatni..]);
    Ok(wynik)
}

pub fn wypelnij(
    krok: &Value,
    wartosci: &Map<String, Value>,
    tajne: &HashSet<String>,
    zostaw_tajne: bool,
) -> Result<Map<String, Value>, BladSciezki> {
    let (nazwa, mut a, mut pola) = rozbierz(krok)?;
    let klucze: Vec<String> = a.keys().cloned().collect();
    for k in klucze {
        if let Some(Value::String(v)) = a.get(&k).cloned() {
            let nowe = wypelnij_napis(&v, wartosci, tajne, k == "url", zostaw_tajne)?;
            a.insert(k, Value::String(nowe));
        }
    }
    if let Some(Value::Object(w)) = pola.get("wait_for").cloned() {
        let mut w = w;
        for k in ["text", "url"] {
            if let Some(Value::String(v)) = w.get(k).cloned() {
                let nowe = wypelnij_napis(&v, wartosci, tajne, k == "url", zostaw_tajne)?;
                w.insert(k.to_owned(), Value::String(nowe));
            }
        }
        pola.insert("wait_for".to_owned(), Value::Object(w));
    }
    Ok(zloz(nazwa.as_deref(), a, pola))
}

/// Zbiór nazw znaczników w wartości.
pub fn znaczniki(obj: &Value) -> HashSet<String> {
    let re = znacznik_re();
    let mut zbior = HashSet::new();
    for s in napisy(obj) {
        for caps in re.captures_iter(&s) {
            if let Some(m) = caps.get(1) {
                zbior.insert(m.as_str().to_owned());
            }
        }
    }
    zbior
}

/// Krótki opis kroku dla modelu: `klik „Szukaj” (push button)`, `pisz „{fraza}” w „Czego szukasz?”`.
pub fn opis_kroku(krok: &Value) -> String {
    let (nazwa, a, pola) = match rozbierz(krok) {
        Ok(x) => x,
        Err(_) => return skroc_znaki(&json_dumps(krok, None), 120),
    };
    let cel = cel_kroku(nazwa.as_deref(), &a);
    let rola = match a.get("role").filter(|v| prawda(v)) {
        Some(v) => format!(" ({})", tekst(v)),
        None => String::new(),
    };
    let t = match nazwa.as_deref() {
        Some("navigate") => format!("idź {}", tekst(a.get("url").unwrap_or(&Value::Null))),
        None => {
            let w = pola.get("wait_for").filter(|v| prawda(v)).and_then(Value::as_object);
            let url = w.and_then(|m| m.get("url"));
            if url.is_some_and(prawda) {
                format!("czekaj na adres {}", tekst(url.unwrap()))
            } else {
                let text = w.and_then(|m| m.get("text"));
                format!("czekaj na „{}”", tekst(text.unwrap_or(&Value::Null)))
            }
        }
        Some("type_text") => {
            let tekst_pola = tekst_lub_pusty(a.get("text"));
            let bez = tekst_pola.trim_end_matches('\n');
            let mut s = format!("pisz „{bez}”");
            if tekst_pola.ends_with('\n') {
                s.push_str(" + Enter");
            }
            if !cel.is_empty() {
                s.push_str(&format!(" w „{cel}”{rola}"));
            }
            s
        }
        Some("set_value") => format!(
            "ustaw „{}” w „{cel}”{rola}",
            tekst(a.get("value").unwrap_or(&Value::Null))
        ),
        Some("press_key") => format!("klawisz {}", tekst(a.get("key").unwrap_or(&Value::Null))),
        Some("scroll") => {
            let kier = tekst(a.get("direction").unwrap_or(&Value::Null));
            let ile = match a.get("amount") {
                Some(v) if prawda(v) => tekst(v),
                _ => String::new(),
            };
            system::py_strip(&format!("przewiń {kier} {ile}")).to_owned()
        }
        Some(n) => {
            let polski = match n {
                "click" => "klik",
                "double_click" => "dwuklik",
                "right_click" => "prawy klik",
                _ => n,
            };
            let mut s = format!("{polski} ");
            if !cel.is_empty() {
                s.push_str(&format!("„{cel}”{rola}"));
            } else {
                let mut bez_roli = Map::new();
                for (k, v) in &a {
                    if k != "role" {
                        bez_roli.insert(k.clone(), v.clone());
                    }
                }
                s.push_str(&json_dumps(&Value::Object(bez_roli), None));
            }
            s
        }
    };
    skroc_znaki(&t, 160)
}

/// Odcinek nagrania do zapisu: od wpisu `od` (1...), a bez niego ciągła praca na domenie ostatniego wpisu.
pub fn odcinek(nagranie: &[Value], od: Option<i64>) -> Result<Vec<Value>, BladSciezki> {
    if nagranie.is_empty() {
        return Ok(Vec::new());
    }
    if let Some(od) = od {
        if !(1 <= od && od <= nagranie.len() as i64) {
            return Err(wiadomosc(format!(
                "`od`: numer wpisu nagrania 1–{} (lista w akcja=sciezki)",
                nagranie.len()
            )));
        }
        return Ok(nagranie[(od - 1) as usize..].to_vec());
    }
    let d = nagranie
        .last()
        .and_then(Value::as_object)
        .and_then(|m| m.get("domena"))
        .filter(|v| prawda(v))
        .cloned()
        .unwrap_or(Value::String(String::new()));
    let mut start = nagranie.len() - 1;
    while start > 0 {
        let poprzedni = nagranie[start - 1].as_object().and_then(|m| m.get("domena"));
        let p = match poprzedni {
            Some(v) if prawda(v) => v.clone(),
            _ => d.clone(),
        };
        if p == d {
            start -= 1;
        } else {
            break;
        }
    }
    Ok(nagranie[start..].to_vec())
}

fn wycinek_od(lista: &[Value], start: i128) -> Vec<Value> {
    let n = lista.len() as i128;
    let s = if start < 0 { (n + start).max(0) } else { start.min(n) };
    lista[s as usize..].to_vec()
}

/// Indeks z Pythona: ujemny liczy od końca, poza listą to `IndexError`.
fn indeks_pythona(dlugosc: usize, indeks: i64) -> Result<usize, BladSciezki> {
    let n = dlugosc as i128;
    let i = i128::from(indeks);
    let idx = if i < 0 { n + i } else { i };
    if (0..n).contains(&idx) {
        Ok(idx as usize)
    } else {
        Err(BladSciezki::Indeks)
    }
}

/// Koniec wycinka `lista[:koniec]` z Pythona (ujemny liczy od końca, poza zakresem przycina).
fn koniec_plastra(dlugosc: usize, koniec: i64) -> usize {
    let n = dlugosc as i128;
    let k = i128::from(koniec);
    let e = if k < 0 { n + k } else { k.min(n) };
    e.clamp(0, n) as usize
}

/// Kroki ścieżki z wpisów nagrania: zaczyna od przejścia pod adres (`start`), parametry jako znaczniki.
pub fn kroki_sciezki(wpisy: &[Value], wartosci: &Map<String, Value>, start: bool) -> Result<Vec<Value>, BladSciezki> {
    if wpisy.is_empty() && start {
        return Err(wiadomosc(
            "brak nagranych kroków: najpierw przejdź ścieżkę (idz, kroki), potem zapisz",
        ));
    }
    let zle: Vec<usize> = wpisy
        .iter()
        .enumerate()
        .filter_map(|(i, w)| {
            let uwaga = w.as_object().and_then(|m| pole_tekst(m, "uwaga"));
            (uwaga == Some("numer")).then_some(i + 1)
        })
        .collect();
    if !zle.is_empty() {
        let lista = zle.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
        return Err(wiadomosc(format!(
            "kroki {lista} miały cel numerem bez napisu; zrób je celem napisem (albo pomiń przez `od`) i zapisz jeszcze raz"
        )));
    }
    let mut kroki: Vec<Value> = Vec::new();
    if start {
        let pierwszy = wpisy
            .first()
            .and_then(Value::as_object)
            .and_then(|m| m.get("krok"))
            .cloned()
            .unwrap_or(Value::Null);
        if rozbierz(&pierwszy)?.0.as_deref() != Some("navigate") {
            let adres_przed = wpisy
                .first()
                .and_then(Value::as_object)
                .and_then(|m| m.get("adres_przed"));
            let poczatek = czysty_adres(&tekst_lub_pusty(adres_przed));
            if !(poczatek.starts_with("http://") || poczatek.starts_with("https://")) {
                return Err(wiadomosc(
                    "nie wiem, z jakiej strony zaczyna się ścieżka: zacznij od `idz`",
                ));
            }
            let mut nav = Map::new();
            nav.insert("url".to_owned(), Value::String(poczatek));
            let mut krok_nav = Map::new();
            krok_nav.insert("navigate".to_owned(), Value::Object(nav));
            let szab = szablon(&Value::Object(krok_nav), wartosci)?;
            let mut element = Map::new();
            element.insert("krok".to_owned(), Value::Object(szab));
            kroki.push(Value::Object(element));
        }
    }
    for (n, w) in wpisy.iter().enumerate() {
        let w_obj = w.as_object();
        let krok_val = w_obj.and_then(|m| m.get("krok")).cloned().unwrap_or(Value::Null);
        let nazwa = rozbierz(&krok_val)?.0;
        if nazwa.as_deref() == Some("navigate") && n + 1 < wpisy.len() {
            let nast = wpisy[n + 1]
                .as_object()
                .and_then(|m| m.get("krok"))
                .cloned()
                .unwrap_or(Value::Null);
            if rozbierz(&nast)?.0.as_deref() == Some("navigate") {
                continue;
            }
        }
        let szab = szablon(&krok_val, wartosci)?;
        let mut k = Map::new();
        k.insert("krok".to_owned(), Value::Object(szab));
        if w_obj.and_then(|m| m.get("po")).is_some_and(prawda) {
            k.insert("po".to_owned(), w_obj.unwrap().get("po").unwrap().clone());
        } else if w_obj.and_then(|m| m.get("po_adres")).is_some_and(prawda) {
            let po_adres = tekst_lub_pusty(w_obj.unwrap().get("po_adres"));
            let po = wzor_po(&po_adres, wartosci);
            if !po.is_empty() {
                k.insert("po".to_owned(), Value::String(po));
            }
        }
        if w_obj.and_then(|m| m.get("opcjonalny")).is_some_and(prawda) {
            k.insert("opcjonalny".to_owned(), Value::Bool(true));
        }
        if w_obj.and_then(|m| pole_tekst(m, "uwaga")) == Some("punkt") {
            k.insert("uwaga".to_owned(), Value::String("punkt".to_owned()));
        }
        kroki.push(Value::Object(k));
    }
    if kroki.len() > MAKS_KROKOW {
        return Err(wiadomosc(format!(
            "ścieżka ma {} kroków, najwyżej {MAKS_KROKOW}: zapisz krótszy odcinek (`od`)",
            kroki.len()
        )));
    }
    Ok(kroki)
}

/// Adres, pod którym kończy się ścieżka, ze znacznikami, albo pusty.
pub fn skrot(wpisy: &[Value], wartosci: &Map<String, Value>) -> Result<String, BladSciezki> {
    let mut ostatni: Option<usize> = None;
    for (n, w) in wpisy.iter().enumerate() {
        let w_obj = w.as_object();
        let krok_val = w_obj.and_then(|m| m.get("krok")).cloned().unwrap_or(Value::Null);
        let nazwa = rozbierz(&krok_val)?.0;
        if w_obj.is_some_and(|m| {
            pole_prawda(m, "tajne") || pole_prawda(m, "uwaga") || (m.contains_key("po") && !m.contains_key("po_adres"))
        }) {
            return Ok(String::new());
        }
        if matches!(
            nazwa.as_deref(),
            Some("click" | "double_click" | "right_click" | "drag" | "hotkey")
        ) && !w_obj.and_then(|m| m.get("opcjonalny")).is_some_and(prawda)
            && !w_obj.and_then(|m| m.get("po_adres")).is_some_and(prawda)
        {
            return Ok(String::new());
        }
        if w_obj.and_then(|m| m.get("po_adres")).is_some_and(prawda) && nazwa.is_some() {
            ostatni = Some(n);
        }
    }
    let Some(ostatni) = ostatni else {
        return Ok(String::new());
    };
    for w in &wpisy[ostatni + 1..] {
        let krok_val = w
            .as_object()
            .and_then(|m| m.get("krok"))
            .cloned()
            .unwrap_or(Value::Null);
        if rozbierz(&krok_val)?.0.is_some() {
            return Ok(String::new());
        }
    }
    let po_adres = tekst_lub_pusty(wpisy[ostatni].as_object().and_then(|m| m.get("po_adres")));
    let adres = zastap(&czysty_adres(&po_adres), wartosci, true);
    if !(adres.starts_with("http://") || adres.starts_with("https://")) {
        return Ok(String::new());
    }
    let zn = znaczniki(&Value::String(adres.clone()));
    for (n, v) in wartosci {
        if prawda(v) && !zn.contains(n) {
            return Ok(String::new());
        }
    }
    Ok(adres)
}

fn teraz_lokalnie() -> String {
    #[cfg(unix)]
    {
        let sekundy = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as libc::time_t)
            .unwrap_or(0);
        // SAFETY: localtime_r wypełnia podaną lokalną strukturę tm i czyta wskaźnik na czas.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: wskaźniki dotyczą lokalnych, poprawnych struktur.
        let wynik = unsafe { libc::localtime_r(&sekundy, &mut tm) };
        if wynik.is_null() {
            return String::new();
        }
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min
        )
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        // SAFETY: GetLocalTime wypełnia podaną lokalną strukturę SYSTEMTIME.
        unsafe { GetLocalTime(&mut st) };
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute
        )
    }
}

fn nowa_sciezka_walidacja(nazwa: &str) -> bool {
    NAZWA_RE.is_match(nazwa)
}

#[derive(Debug)]
pub struct DaneNowejSciezki<'a> {
    pub nazwa: &'a str,
    pub kroki: &'a [Value],
    pub parametry: &'a Map<String, Value>,
    pub opis: &'a str,
    pub sprawdz: &'a str,
    pub tajne: &'a HashSet<String>,
    pub stara: Option<&'a Value>,
    pub skrot: &'a str,
}

pub fn nowa_sciezka(dane: &DaneNowejSciezki<'_>) -> Result<Map<String, Value>, BladSciezki> {
    let DaneNowejSciezki {
        nazwa,
        kroki,
        parametry,
        opis,
        sprawdz,
        tajne,
        stara,
        skrot,
    } = *dane;
    if !nowa_sciezka_walidacja(nazwa) {
        return Err(wiadomosc(
            "`nazwa`: 2–60 znaków (litery, cyfry, spacje, - _ . : /), np. „olx szukaj z ceną”",
        ));
    }
    let mut uzyte: HashSet<String> = HashSet::new();
    for k in kroki {
        if let Some(krok_val) = k.as_object().and_then(|m| m.get("krok")) {
            uzyte.extend(znaczniki(krok_val));
        }
    }
    uzyte.extend(znaczniki(&Value::String(sprawdz.to_owned())));
    let mut tajne_set = tajne.clone();
    for n in &uzyte {
        if pole_tajne(n) || matches!(n.as_str(), "haslo" | "kod" | "sekret") {
            tajne_set.insert(n.clone());
        }
    }
    let stara_map = stara.and_then(Value::as_object);
    let stara_parametry = stara_map.and_then(|m| m.get("parametry")).and_then(Value::as_object);
    if let Some(sp) = stara_parametry {
        for (n, v) in sp {
            if v.as_object().and_then(|m| m.get("tajny")).is_some_and(prawda) {
                tajne_set.insert(n.clone());
            }
        }
    }
    let mut params = Map::new();
    let mut posort: Vec<String> = uzyte.iter().cloned().collect();
    posort.sort();
    for n in posort {
        if tajne_set.contains(&n) {
            let mut wpis = Map::new();
            wpis.insert("tajny".to_owned(), Value::Bool(true));
            wpis.insert(
                "zrodlo".to_owned(),
                Value::String("parametr przy odtworzeniu albo menedżer haseł przeglądarki".to_owned()),
            );
            params.insert(n, Value::Object(wpis));
        } else if let Some(v) = parametry.get(&n) {
            let mut wpis = Map::new();
            wpis.insert("przyklad".to_owned(), Value::String(skroc_znaki(&tekst(v), 200)));
            params.insert(n, Value::Object(wpis));
        } else if let Some(v) = stara_parametry.and_then(|m| m.get(&n)).filter(|v| v.is_object()) {
            params.insert(n, v.clone());
        } else {
            params.insert(n, Value::Object(Map::new()));
        }
    }
    let adres = if let Some(pierwszy) = kroki.first() {
        let krok_val = pierwszy
            .as_object()
            .and_then(|m| m.get("krok"))
            .cloned()
            .unwrap_or(Value::Null);
        let (_, a, _) = rozbierz(&krok_val)?;
        tekst_lub_pusty(a.get("url"))
    } else {
        String::new()
    };
    let teraz = teraz_lokalnie();
    let opis_czysty = skroc_znaki(&system::py_split(opis).collect::<Vec<_>>().join(" "), 200);
    let utworzona = stara_map
        .and_then(|m| m.get("utworzona"))
        .filter(|v| prawda(v))
        .cloned()
        .unwrap_or_else(|| Value::String(teraz.clone()));
    let uzycia = match stara_map.and_then(|m| m.get("uzycia")).filter(|v| prawda(v)) {
        Some(v) => int_pythona(v)?,
        None => 0,
    };
    let naprawy = match stara_map.and_then(|m| m.get("naprawy")).filter(|v| prawda(v)) {
        Some(v) => int_pythona(v)?,
        None => 0,
    };
    let klucze_params: HashSet<String> = params.keys().cloned().collect();
    let mut sc = Map::new();
    sc.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    sc.insert("domena".to_owned(), Value::String(domena(&adres)));
    sc.insert("opis".to_owned(), Value::String(opis_czysty));
    sc.insert("parametry".to_owned(), Value::Object(params));
    sc.insert("kroki".to_owned(), Value::Array(kroki.to_vec()));
    sc.insert("utworzona".to_owned(), utworzona);
    sc.insert("zmieniona".to_owned(), Value::String(teraz));
    sc.insert("uzycia".to_owned(), Value::from(uzycia));
    sc.insert("naprawy".to_owned(), Value::from(naprawy));
    if !sprawdz.is_empty() {
        sc.insert(
            "sprawdz".to_owned(),
            Value::String(skroc_znaki(
                &system::py_split(sprawdz).collect::<Vec<_>>().join(" "),
                200,
            )),
        );
    } else if let Some(v) = stara_map.and_then(|m| m.get("sprawdz")).filter(|v| prawda(v)) {
        sc.insert("sprawdz".to_owned(), v.clone());
    }
    if !skrot.is_empty() && sc.get("sprawdz").is_some_and(prawda) {
        let zn = znaczniki(&Value::String(skrot.to_owned()));
        let dozwolone: HashSet<String> = klucze_params.into_iter().filter(|n| !tajne_set.contains(n)).collect();
        if zn.is_subset(&dozwolone) {
            sc.insert("skrot".to_owned(), Value::String(skrot.to_owned()));
        }
    }
    sprawdz_bez_sekretow(&Value::Object(sc.clone()))?;
    Ok(sc)
}

/// Zapis ścieżki do pliku (nadpisanie po tej samej nazwie, limit MAKS_SCIEZEK).
pub fn zapisz(sc: &Value, p: Option<&Path>, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladSciezki> {
    let Some(sc_map) = sc.as_object() else {
        return Err(BladSciezki::Blad(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", crate::manifest::typ_pythona(sc)),
        )));
    };
    let Some(Value::String(nazwa)) = sc_map.get("nazwa") else {
        return Err(BladSciezki::Blad(Blad::komunikat(Rodzaj::BrakKlucza, "nazwa")));
    };
    let nazwa = nazwa.clone();
    let mut fn_ = |sciezki: &mut Map<String, Value>| -> Result<(), BladSciezki> {
        if !sciezki.contains_key(&nazwa) && sciezki.len() >= MAKS_SCIEZEK {
            return Err(wiadomosc(format!(
                "masz już {MAKS_SCIEZEK} ścieżek: nadpisz starą tą samą nazwą"
            )));
        }
        sciezki.insert(nazwa.clone(), sc.clone());
        Ok(())
    };
    zmien(&mut fn_, p, przerwanie)
}

/// Lista linii opisu ścieżki (dla modelu i właściciela).
pub fn opis_sciezki(sc: &Value, z_krokami: bool) -> Vec<String> {
    let sc_map = sc.as_object();
    let mut params: Vec<String> = Vec::new();
    if let Some(Value::Object(parametry)) = sc_map.and_then(|m| m.get("parametry")).filter(|v| prawda(v)) {
        for (n, v) in parametry {
            let v = v.as_object();
            if v.and_then(|m| m.get("tajny")).is_some_and(prawda) {
                params.push(format!("{n} (tajny)"));
            } else if let Some(przyklad) = v.and_then(|m| m.get("przyklad")).filter(|v| prawda(v)) {
                params.push(format!("{n}={}", tekst(przyklad)));
            } else {
                params.push(n.clone());
            }
        }
    }
    let kroki_val = sc_map.and_then(|m| m.get("kroki")).filter(|v| prawda(v));
    let liczba_krokow = kroki_val.map(dlugosc_pythona).unwrap_or(0);
    let nazwa = tekst(sc_map.and_then(|m| m.get("nazwa")).unwrap_or(&Value::Null));
    let domena_wart = tekst(sc_map.and_then(|m| m.get("domena")).unwrap_or(&Value::Null));
    let mut linia = format!("„{nazwa}” ({domena_wart}): {liczba_krokow} kroków");
    if !params.is_empty() {
        linia.push_str(&format!("; parametry: {}", params.join(", ")));
    }
    if let Some(opis) = sc_map.and_then(|m| m.get("opis")).filter(|v| prawda(v)) {
        linia.push_str(&format!("; {}", tekst(opis)));
    }
    let uzycia = sc_map
        .and_then(|m| m.get("uzycia"))
        .map(tekst)
        .unwrap_or_else(|| "0".to_owned());
    let naprawy = sc_map
        .and_then(|m| m.get("naprawy"))
        .map(tekst)
        .unwrap_or_else(|| "0".to_owned());
    let zmieniona = sc_map.and_then(|m| m.get("zmieniona")).map(tekst).unwrap_or_default();
    linia.push_str(&format!("; użycia {uzycia}, naprawy {naprawy}, zmieniona {zmieniona}"));
    let mut linie = vec![linia];
    if z_krokami {
        if let Some(lista) = kroki_val.and_then(Value::as_array) {
            for (i, k) in lista.iter().enumerate() {
                let k_map = k.as_object();
                let krok_val = k_map
                    .and_then(|m| m.get("krok"))
                    .filter(|v| prawda(v))
                    .cloned()
                    .unwrap_or_else(|| Value::Object(Map::new()));
                let mut linia = format!("  {}. {}", i + 1, opis_kroku(&krok_val));
                if k_map.and_then(|m| m.get("opcjonalny")).is_some_and(prawda) {
                    linia.push_str(" (opcjonalny)");
                }
                if let Some(po) = k_map.and_then(|m| m.get("po")).filter(|v| prawda(v)) {
                    linia.push_str(&format!(" → adres {}", tekst(po)));
                }
                linie.push(linia);
            }
        }
        if let Some(sprawdz) = sc_map.and_then(|m| m.get("sprawdz")).filter(|v| prawda(v)) {
            linie.push(format!("  na końcu na stronie: „{}”", tekst(sprawdz)));
        }
        if let Some(skrot_val) = sc_map.and_then(|m| m.get("skrot")).filter(|v| prawda(v)) {
            linie.push(format!(
                "  skrót: {} (sam adres i sprawdzenie; bez `od`)",
                tekst(skrot_val)
            ));
        }
    }
    linie
}

/// Paczka run_steps: kroki, mapa (nr kroku ścieżki od 0, rodzaj: krok|po|sprawdz), czy opcjonalna.
#[derive(Debug, Clone, PartialEq)]
pub struct Paczka {
    pub steps: Vec<Value>,
    pub mapa: Vec<(i64, &'static str)>,
    pub opcja: bool,
}

fn tajne_z_parametrow(v: Option<&Value>) -> HashSet<String> {
    let mut wynik = HashSet::new();
    if let Some(Value::Object(mapa)) = v.filter(|v| prawda(v)) {
        for (n, v) in mapa {
            if v.as_object().and_then(|m| m.get("tajny")).is_some_and(prawda) {
                wynik.insert(n.clone());
            }
        }
    }
    wynik
}

fn zamknij_paczke(paczki: &mut Vec<Paczka>, biezaca: &mut Paczka) {
    if !biezaca.steps.is_empty() {
        paczki.push(Paczka {
            steps: std::mem::take(&mut biezaca.steps),
            mapa: std::mem::take(&mut biezaca.mapa),
            opcja: false,
        });
    }
    *biezaca = Paczka {
        steps: Vec::new(),
        mapa: Vec::new(),
        opcja: false,
    };
}

/// Paczki run_steps: `[{"steps", "mapa" [(nr kroku ścieżki od 0, rodzaj), "opcja"}]`.
pub fn plan(sc: &Value, wartosci: &Map<String, Value>, od: i64) -> Result<Vec<Paczka>, BladSciezki> {
    let sc_map = sc.as_object();
    let kroki: Vec<Value> = sc_map
        .and_then(|m| m.get("kroki"))
        .filter(|v| prawda(v))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let tajne = tajne_z_parametrow(sc_map.and_then(|m| m.get("parametry")));
    let mut paczki: Vec<Paczka> = Vec::new();
    let mut biezaca = Paczka {
        steps: Vec::new(),
        mapa: Vec::new(),
        opcja: false,
    };
    let mut czekaj_po = String::new();
    let n = kroki.len() as i128;
    let mut i = i128::from(od) - 1;
    while i < n {
        let idx = if i < 0 { n + i } else { i };
        if !(0..n).contains(&idx) {
            return Err(BladSciezki::Indeks);
        }
        let idx = idx as usize;
        let i_liczba = i64::try_from(i).map_err(|_| BladSciezki::Indeks)?;
        let wpis_val = &kroki[idx];
        let wpis = wpis_val.as_object();
        let krok_val = wpis.and_then(|m| m.get("krok")).cloned().unwrap_or(Value::Null);
        let krok_map = wypelnij(&krok_val, wartosci, &tajne, false)?;
        let (nazwa, a, mut pola) = rozbierz(&Value::Object(krok_map))?;
        let szuka = !matches!(nazwa.as_deref(), None | Some("navigate")) && !cel_kroku(nazwa.as_deref(), &a).is_empty();
        if wpis.and_then(|m| m.get("opcjonalny")).is_some_and(prawda) {
            zamknij_paczke(&mut paczki, &mut biezaca);
            if szuka {
                pola.insert("timeout_ms".to_owned(), Value::from(CZAS_OPCJI));
            }
            paczki.push(Paczka {
                steps: vec![Value::Object(zloz(nazwa.as_deref(), a, pola))],
                mapa: vec![(i_liczba, "krok")],
                opcja: true,
            });
            i += 1;
            continue;
        }
        if szuka && !pola.contains_key("timeout_ms") {
            pola.insert("timeout_ms".to_owned(), Value::from(CZAS_CELU));
        }
        if biezaca.steps.len() >= MAKS_PACZKA - 1 {
            zamknij_paczke(&mut paczki, &mut biezaca);
        }
        if !czekaj_po.is_empty() {
            let mut warunek = Map::new();
            warunek.insert("url".to_owned(), Value::String(czekaj_po.clone()));
            warunek.insert("timeout_ms".to_owned(), Value::from(CZAS_PO));
            if pola.contains_key("wait_for") {
                let mut step = Map::new();
                step.insert("wait_for".to_owned(), Value::Object(warunek));
                biezaca.steps.push(Value::Object(step));
                biezaca.mapa.push((i_liczba, "po"));
            } else {
                pola.insert("wait_for".to_owned(), Value::Object(warunek));
            }
        }
        biezaca.steps.push(Value::Object(zloz(nazwa.as_deref(), a, pola)));
        biezaca.mapa.push((i_liczba, "krok"));
        czekaj_po = tekst_lub_pusty(wpis.and_then(|m| m.get("po")));
        i += 1;
    }
    if biezaca.steps.len() >= MAKS_PACZKA - 1 {
        zamknij_paczke(&mut paczki, &mut biezaca);
    }
    if !czekaj_po.is_empty() {
        let mut warunek = Map::new();
        warunek.insert("url".to_owned(), Value::String(czekaj_po));
        warunek.insert("timeout_ms".to_owned(), Value::from(CZAS_PO));
        let mut step = Map::new();
        step.insert("wait_for".to_owned(), Value::Object(warunek));
        biezaca.steps.push(Value::Object(step));
        biezaca.mapa.push((kroki.len() as i64, "po"));
    }
    if sc_map.and_then(|m| m.get("sprawdz")).is_some_and(prawda) {
        let sprawdz_tekst = tekst_lub_pusty(sc_map.and_then(|m| m.get("sprawdz")));
        let tekst = wypelnij_napis(&sprawdz_tekst, wartosci, &tajne, false, false)?;
        let mut warunek = Map::new();
        warunek.insert("text".to_owned(), Value::String(tekst));
        warunek.insert("timeout_ms".to_owned(), Value::from(CZAS_PO));
        let mut step = Map::new();
        step.insert("wait_for".to_owned(), Value::Object(warunek));
        biezaca.steps.push(Value::Object(step));
        biezaca.mapa.push((kroki.len() as i64, "sprawdz"));
    }
    zamknij_paczke(&mut paczki, &mut biezaca);
    Ok(paczki)
}

fn strukturalne(w: &Value) -> Map<String, Value> {
    w.as_object()
        .and_then(|m| m.get("structuredContent"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn raporty(s: &Map<String, Value>) -> Vec<Value> {
    s.get("steps").and_then(Value::as_array).cloned().unwrap_or_default()
}

fn format_bledu(r: &Value, max: usize) -> String {
    let mapa = r.as_object();
    let kod = mapa
        .and_then(|m| m.get("code"))
        .filter(|v| prawda(v))
        .map(tekst)
        .unwrap_or_else(|| "blad".to_owned());
    let komunikat = mapa
        .and_then(|m| m.get("message"))
        .filter(|v| prawda(v))
        .map(tekst)
        .unwrap_or_default();
    skroc_znaki(&format!("BŁĄD {kod}: {komunikat}"), max)
}

fn format_skrot_nie(r: &Value, max: usize) -> String {
    let mapa = r.as_object();
    let kod = mapa
        .and_then(|m| m.get("code"))
        .filter(|v| prawda(v))
        .map(tekst)
        .unwrap_or_else(|| "blad".to_owned());
    let komunikat = mapa
        .and_then(|m| m.get("message"))
        .filter(|v| prawda(v))
        .map(tekst)
        .unwrap_or_default();
    skroc_znaki(&format!("{kod}: {komunikat}"), max)
}

fn zaokraglij(x: f64, miejsca: i32) -> f64 {
    let mnoznik = 10f64.powi(miejsca);
    (x * mnoznik).round_ties_even() / mnoznik
}

fn poczatkowy_wynik() -> Map<String, Value> {
    let mut wynik = Map::new();
    wynik.insert("ok".to_owned(), Value::Bool(false));
    wynik.insert("wykonane".to_owned(), Value::Array(Vec::new()));
    wynik.insert("stop".to_owned(), Value::Null);
    wynik.insert("rodzaj".to_owned(), Value::String(String::new()));
    wynik.insert("powod".to_owned(), Value::String(String::new()));
    wynik.insert("wynik".to_owned(), Value::Object(Map::new()));
    wynik.insert("pominiete".to_owned(), Value::Array(Vec::new()));
    wynik.insert("sekundy".to_owned(), Value::from(0.0));
    wynik.insert("paczki".to_owned(), Value::from(0i64));
    wynik
}

fn dopisz_lista(m: &mut Map<String, Value>, klucz: &str, v: Value) {
    if let Some(Value::Array(lista)) = m.get_mut(klucz) {
        lista.push(v);
    }
}

/// Przejście ścieżki paczkami przez `run_steps(args) -> wynik MCP`.
pub fn odtworz<E: From<BladSciezki>>(
    sc: &Value,
    wartosci_wejsciowe: &Map<String, Value>,
    od: i64,
    run_steps: &mut dyn FnMut(&Value) -> Result<Value, E>,
    obserwuj: Option<&Value>,
    ze_skrotem: bool,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Map<String, Value>, E> {
    let start = Instant::now();
    let sc_map = sc.as_object();
    let kroki: Vec<Value> = sc_map
        .and_then(|m| m.get("kroki"))
        .filter(|v| prawda(v))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut wynik = poczatkowy_wynik();
    let params: Map<String, Value> = sc_map
        .and_then(|m| m.get("parametry"))
        .filter(|v| prawda(v))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let tajne = tajne_z_parametrow(Some(&Value::Object(params.clone())));
    let mut wartosci: Map<String, Value> = Map::new();
    for (n, v) in &params {
        if tajne.contains(n) {
            continue;
        }
        if let Some(przyklad) = v.as_object().and_then(|m| m.get("przyklad")).filter(|v| prawda(v)) {
            wartosci.insert(n.clone(), Value::String(tekst(przyklad)));
        }
    }
    for (k, v) in wartosci_wejsciowe {
        wartosci.insert(k.clone(), v.clone());
    }
    let wycinek = wycinek_od(&kroki, i128::from(od) - 1);
    let mut zbior_brak: HashSet<String> = HashSet::new();
    for k in &wycinek {
        if let Some(krok_val) = k.as_object().and_then(|m| m.get("krok")) {
            zbior_brak.extend(znaczniki(krok_val));
        }
    }
    let sprawdz_val = sc_map
        .and_then(|m| m.get("sprawdz"))
        .filter(|v| prawda(v))
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()));
    zbior_brak.extend(znaczniki(&sprawdz_val));
    let mut brak: Vec<String> = zbior_brak
        .into_iter()
        .filter(|n| !wartosci.contains_key(n) && !tajne.contains(n))
        .collect();
    brak.sort();
    if !brak.is_empty() {
        wynik.insert("stop".to_owned(), Value::from(od.saturating_sub(1)));
        wynik.insert("rodzaj".to_owned(), Value::String("parametr".to_owned()));
        wynik.insert(
            "powod".to_owned(),
            Value::String(format!("brak wartości parametru {}", brak.join(", "))),
        );
        wynik.insert("wartosci".to_owned(), Value::Object(Map::new()));
        return Ok(wynik);
    }
    let wartosci_publiczne: Map<String, Value> = wartosci
        .iter()
        .filter(|(k, _)| !tajne.contains(*k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    wynik.insert("wartosci".to_owned(), Value::Object(wartosci_publiczne));
    if ze_skrotem
        && sc_map.and_then(|m| m.get("skrot")).is_some_and(prawda)
        && sc_map.and_then(|m| m.get("sprawdz")).is_some_and(prawda)
        && {
            let zn = znaczniki(sc_map.and_then(|m| m.get("skrot")).unwrap());
            zn.is_disjoint(&tajne)
        }
    {
        let skrot_tekst = tekst_lub_pusty(sc_map.and_then(|m| m.get("skrot")));
        let adres = wypelnij_napis(&skrot_tekst, &wartosci, &tajne, true, false)?;
        let sprawdz_tekst = tekst_lub_pusty(sc_map.and_then(|m| m.get("sprawdz")));
        let tekst_czekaj = wypelnij_napis(&sprawdz_tekst, &wartosci, &tajne, false, false)?;
        let mut args = Map::new();
        let mut nav = Map::new();
        nav.insert("url".to_owned(), Value::String(adres.clone()));
        let mut nav_step = Map::new();
        nav_step.insert("navigate".to_owned(), Value::Object(nav));
        let mut wait = Map::new();
        wait.insert("text".to_owned(), Value::String(tekst_czekaj));
        wait.insert("timeout_ms".to_owned(), Value::from(CZAS_PO));
        let mut wait_step = Map::new();
        wait_step.insert("wait_for".to_owned(), Value::Object(wait));
        args.insert(
            "steps".to_owned(),
            Value::Array(vec![Value::Object(nav_step), Value::Object(wait_step)]),
        );
        args.insert("stop_on".to_owned(), Value::String("error".to_owned()));
        if let Some(o) = obserwuj {
            args.insert("observe".to_owned(), o.clone());
        }
        let w = run_steps(&Value::Object(args))?;
        wynik.insert("paczki".to_owned(), Value::from(1i64));
        let s = strukturalne(&w);
        wynik.insert("wynik".to_owned(), w);
        let raporty = raporty(&s);
        if raporty.len() == 2 && raporty.iter().all(|r| pole_prawda_wartosc(r, "ok")) {
            wynik.insert("ok".to_owned(), Value::Bool(true));
            wynik.insert("skrot".to_owned(), Value::String(adres));
            wynik.insert(
                "sekundy".to_owned(),
                Value::from(zaokraglij(start.elapsed().as_secs_f64(), 2)),
            );
            return Ok(wynik);
        }
        if let Some(r) = raporty
            .iter()
            .find(|r| !pole_prawda_wartosc(r, "ok") && pole_prawda_wartosc(r, "decision"))
        {
            wynik.insert("stop".to_owned(), Value::from(0i64));
            wynik.insert("rodzaj".to_owned(), Value::String("zasady".to_owned()));
            wynik.insert(
                "next_step".to_owned(),
                r.as_object()
                    .and_then(|m| m.get("next_step"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            wynik.insert(
                "decision".to_owned(),
                r.as_object()
                    .and_then(|m| m.get("decision"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            wynik.insert("powod".to_owned(), Value::String(format_bledu(r, 400)));
            wynik.insert(
                "sekundy".to_owned(),
                Value::from(zaokraglij(start.elapsed().as_secs_f64(), 2)),
            );
            return Ok(wynik);
        }
        let skrot_nie = raporty
            .iter()
            .find(|r| !pole_prawda_wartosc(r, "ok"))
            .map(|r| format_skrot_nie(r, 200))
            .unwrap_or_else(|| "brak odpowiedzi".to_owned());
        wynik.insert("skrot_nie".to_owned(), Value::String(skrot_nie));
    }
    let n = kroki.len() as i128;
    let mut i = i128::from(od) - 1;
    let mut tajny_stop: Option<i64> = None;
    while i < n {
        let idx = if i < 0 { n + i } else { i };
        if !(0..n).contains(&idx) {
            return Err(BladSciezki::Indeks.into());
        }
        let krok_wpis = &kroki[idx as usize];
        let krok_val = krok_wpis
            .as_object()
            .and_then(|m| m.get("krok"))
            .cloned()
            .unwrap_or(Value::Null);
        let zn = znaczniki(&krok_val);
        if zn.iter().any(|n| tajne.contains(n) && !wartosci.contains_key(n)) {
            tajny_stop = Some(i64::try_from(i).map_err(|_| BladSciezki::Indeks)?);
            break;
        }
        i += 1;
    }
    let koniec = tajny_stop.unwrap_or(kroki.len() as i64);
    let mut sc_czesc = sc_map.cloned().unwrap_or_default();
    sc_czesc.insert(
        "kroki".to_owned(),
        Value::Array(kroki[..koniec_plastra(kroki.len(), koniec)].to_vec()),
    );
    if tajny_stop.is_some() {
        sc_czesc.remove("sprawdz");
    }
    let sc_czesc_val = Value::Object(sc_czesc);
    let mut ponowienia = PONOWIENIA;
    let mut biezacy_od = od;
    while koniec >= biezacy_od {
        let mut ponow: Option<i64> = None;
        let paczki = plan(&sc_czesc_val, &wartosci, biezacy_od)?;
        for (n, p) in paczki.iter().enumerate() {
            let mut args = Map::new();
            args.insert("steps".to_owned(), Value::Array(p.steps.clone()));
            args.insert(
                "stop_on".to_owned(),
                Value::String(if p.opcja { "refusal" } else { "error" }.to_owned()),
            );
            if let Some(o) = obserwuj
                && (!p.opcja || n == paczki.len() - 1)
            {
                args.insert("observe".to_owned(), o.clone());
            }
            let w = run_steps(&Value::Object(args))?;
            let licznik = wynik.get("paczki").and_then(Value::as_i64).unwrap_or(0) + 1;
            wynik.insert("paczki".to_owned(), Value::from(licznik));
            let s = strukturalne(&w);
            wynik.insert("wynik".to_owned(), w);
            if !s.contains_key("steps") {
                let stop = p.mapa.first().map(|(i, _)| (*i).min(kroki.len() as i64)).unwrap_or(0);
                wynik.insert("stop".to_owned(), Value::from(stop));
                wynik.insert("rodzaj".to_owned(), Value::String("cel".to_owned()));
                wynik.insert("powod".to_owned(), Value::String(format_bledu(&Value::Object(s), 400)));
                break;
            }
            let steps_raport = s.get("steps").and_then(Value::as_array).cloned().unwrap_or_default();
            for r in &steps_raport {
                let Some(j) = r.as_object().and_then(|m| m.get("index")).and_then(Value::as_i64) else {
                    continue;
                };
                if j < 0 || (j as usize) >= p.mapa.len() {
                    continue;
                }
                let (i, rodzaj) = p.mapa[j as usize];
                if pole_prawda_wartosc(r, "ok") {
                    if rodzaj == "krok" {
                        dopisz_lista(&mut wynik, "wykonane", Value::from(i));
                    }
                    continue;
                }
                if p.opcja && !pole_prawda_wartosc(r, "decision") {
                    dopisz_lista(&mut wynik, "pominiete", Value::from(i));
                    continue;
                }
                let zmieniona = r.as_object().is_some_and(|m| {
                    pole_tekst(m, "rule") == Some("element_zmieniony")
                        || pole_tekst(m, "code") == Some("element_zmieniony")
                });
                if rodzaj == "krok" && zmieniona && ponowienia > 0 {
                    ponowienia -= 1;
                    ponow = Some(i);
                    break;
                }
                let opis = format_bledu(r, 400);
                if pole_prawda_wartosc(r, "decision") && !zmieniona {
                    wynik.insert("rodzaj".to_owned(), Value::String("zasady".to_owned()));
                    wynik.insert(
                        "next_step".to_owned(),
                        r.as_object()
                            .and_then(|m| m.get("next_step"))
                            .cloned()
                            .unwrap_or(Value::Null),
                    );
                    wynik.insert(
                        "decision".to_owned(),
                        r.as_object()
                            .and_then(|m| m.get("decision"))
                            .cloned()
                            .unwrap_or(Value::Null),
                    );
                } else if rodzaj == "po"
                    || rodzaj == "sprawdz"
                    || r.as_object().and_then(|m| pole_tekst(m, "phase")) == Some("wait_for")
                {
                    wynik.insert(
                        "rodzaj".to_owned(),
                        Value::String(if rodzaj == "sprawdz" { "sprawdz" } else { "po" }.to_owned()),
                    );
                } else {
                    wynik.insert("rodzaj".to_owned(), Value::String("cel".to_owned()));
                }
                wynik.insert("powod".to_owned(), Value::String(opis));
                wynik.insert("stop".to_owned(), Value::from(i));
                break;
            }
            if ponow.is_some() || wynik.get("stop").is_some_and(|v| !v.is_null()) {
                break;
            }
        }
        if ponow.is_none() {
            break;
        }
        biezacy_od = ponow.unwrap() + 1;
        czekaj_sygnal(PRZERWA_PONOWIENIA * (PONOWIENIA - ponowienia) as f64, przerwanie)?;
    }
    if !wynik.get("stop").is_some_and(|v| !v.is_null()) {
        match tajny_stop {
            Some(ts) => {
                let idx = indeks_pythona(kroki.len(), ts)?;
                let krok_val = kroki[idx]
                    .as_object()
                    .and_then(|m| m.get("krok"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let zn = znaczniki(&krok_val);
                let mut brak: Vec<String> = zn
                    .into_iter()
                    .filter(|n| tajne.contains(n) && !wartosci.contains_key(n))
                    .collect();
                brak.sort();
                wynik.insert("stop".to_owned(), Value::from(ts));
                wynik.insert("rodzaj".to_owned(), Value::String("parametr".to_owned()));
                wynik.insert(
                    "powod".to_owned(),
                    Value::String(format!(
                        "krok wpisuje wartość tajną ({}), której nie ma w parametrach",
                        brak.join(", ")
                    )),
                );
            }
            None => {
                wynik.insert("ok".to_owned(), Value::Bool(true));
            }
        }
    }
    wynik.insert(
        "sekundy".to_owned(),
        Value::from(zaokraglij(start.elapsed().as_secs_f64(), 2)),
    );
    Ok(wynik)
}

fn pole_prawda_wartosc(r: &Value, klucz: &str) -> bool {
    r.as_object().is_some_and(|m| pole_prawda(m, klucz))
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;
    use serde_json::json;

    fn wpis_kroku(
        krok: &Value,
        cel: Option<&Value>,
        adres_przed: &str,
        adres_po: &str,
    ) -> Result<Map<String, Value>, BladSciezki> {
        super::wpis_kroku(krok, cel, Some(adres_przed), adres_po)
    }

    fn mapa(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    fn wartosci(pary: &[(&str, &str)]) -> Map<String, Value> {
        let mut m = Map::new();
        for (k, v) in pary {
            m.insert((*k).to_owned(), Value::String((*v).to_owned()));
        }
        m
    }

    fn tajne(pary: &[&str]) -> HashSet<String> {
        pary.iter().map(|s| (*s).to_owned()).collect()
    }

    fn przerwanie() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    struct Udawany {
        brak: HashSet<String>,
        platnosc: HashSet<String>,
        baner: bool,
        zmienione: HashSet<String>,
        wywolania: Vec<Value>,
    }

    impl Udawany {
        fn nowy() -> Self {
            Udawany {
                brak: HashSet::new(),
                platnosc: HashSet::new(),
                baner: false,
                zmienione: HashSet::new(),
                wywolania: Vec::new(),
            }
        }

        fn wywolaj(&mut self, args: &Value) -> Result<Value, BladSciezki> {
            self.wywolania.push(args.clone());
            let args_obj = args.as_object().unwrap();
            let steps = args_obj.get("steps").and_then(Value::as_array).unwrap();
            let stop_on = args_obj.get("stop_on").and_then(Value::as_str).unwrap_or("error");
            let mut raporty: Vec<Value> = Vec::new();
            for (i, krok) in steps.iter().enumerate() {
                let (nazwa, a, pola) = rozbierz(krok)?;
                let napis = cel_kroku(nazwa.as_deref(), &a);
                let czeka = if nazwa.is_none() {
                    pola.get("wait_for")
                        .and_then(Value::as_object)
                        .and_then(|m| m.get("text"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                } else {
                    None
                };
                if let Some(c) = czeka
                    && self.zmienione.remove(&c)
                {
                    raporty.push(json!({
                        "index": i, "ok": false, "phase": "wait_for",
                        "code": "czas_minal", "message": "tekstu nie ma"
                    }));
                    break;
                }
                if self.zmienione.remove(&napis) {
                    raporty.push(json!({
                        "index": i, "ok": false, "code": "zablokowane",
                        "rule": "element_zmieniony", "decision": "odmowa",
                        "next_step": "fresh_state", "message": "strona zmieniła się"
                    }));
                    break;
                }
                if self.platnosc.contains(&napis) {
                    raporty.push(json!({
                        "index": i, "ok": false, "code": "wymaga_czlowieka",
                        "decision": "czlowiek", "next_step": "ask_owner",
                        "message": "krok właściciela"
                    }));
                    break;
                }
                if self.brak.contains(&napis) || (napis == "Akceptuję" && !self.baner) {
                    raporty.push(json!({
                        "index": i, "ok": false, "phase": "find",
                        "code": "brak_celu", "message": "brak"
                    }));
                    if stop_on != "refusal" {
                        break;
                    }
                    continue;
                }
                raporty.push(json!({"index": i, "ok": true, "message": "ok"}));
            }
            let stop = raporty.iter().position(|r| {
                let m = r.as_object().unwrap();
                let ok = m.get("ok").and_then(Value::as_bool).unwrap_or(false);
                let decision = m.get("decision").is_some_and(prawda);
                !ok && (decision || stop_on != "refusal")
            });
            let stop_idx = stop.map(|i| {
                raporty[i]
                    .as_object()
                    .unwrap()
                    .get("index")
                    .and_then(Value::as_i64)
                    .unwrap()
            });
            Ok(json!({
                "structuredContent": {
                    "steps": raporty_wartosc(raporty),
                    "failed_step": stop_idx,
                    "observation": {
                        "ok": true, "snapshot_id": "m1",
                        "url": "https://www.olx.pl/", "elements": []
                    }
                },
                "isError": stop.is_some()
            }))
        }
    }

    fn raporty_wartosc(raporty: Vec<Value>) -> Value {
        Value::Array(raporty)
    }

    fn nagranie_olx() -> Vec<Value> {
        let pierwszy = wpis_kroku(
            &json!({"navigate": {"url": "https://www.olx.pl/"}}),
            None,
            "",
            "https://www.olx.pl/",
        )
        .unwrap();
        let drugi = wpis_kroku(
            &json!({"click": {"text": "Akceptuję"}}),
            Some(&json!({"role": "push button", "label": "Akceptuję"})),
            "https://www.olx.pl/",
            "",
        )
        .unwrap();
        let trzeci = wpis_kroku(
            &json!({"type_text": {"name": "Czego szukasz?", "text": "telefon\n"}}),
            None,
            "https://www.olx.pl/",
            "https://www.olx.pl/oferty/q-telefon/",
        )
        .unwrap();
        let czwarty = wpis_kroku(
            &json!({"navigate": {"url": "https://www.olx.pl/oferty/q-telefon/?search%5Bfilter_float_price%3Afrom%5D=60&search%5Bfilter_float_price%3Ato%5D=80"}}),
            None,
            "https://www.olx.pl/oferty/q-telefon/",
            "https://www.olx.pl/oferty/q-telefon/?x=1",
        )
        .unwrap();
        vec![
            Value::Object(pierwszy),
            Value::Object(drugi),
            Value::Object(trzeci),
            Value::Object(czwarty),
        ]
    }

    fn sciezka_olx() -> Map<String, Value> {
        let nagranie = nagranie_olx();
        let wartosci = wartosci(&[("fraza", "telefon"), ("cena_od", "60"), ("cena_do", "80")]);
        let wpisy = odcinek(&nagranie, None).unwrap();
        let kroki = kroki_sciezki(&wpisy, &wartosci, true).unwrap();
        nowa_sciezka(&DaneNowejSciezki {
            nazwa: "olx szukaj",
            kroki: &kroki,
            parametry: &wartosci,
            opis: "wyszukanie z ceną",
            sprawdz: "Znaleźliśmy",
            tajne: &HashSet::new(),
            stara: None,
            skrot: "",
        })
        .unwrap()
    }

    #[test]
    fn plik_z_hermes_home_i_domyslny() {
        let p = plik().unwrap();
        assert_eq!(p.file_name().unwrap(), PLIK);
        assert_eq!(
            plik_z(Some(OsStr::new(" /x ")), Ok(PathBuf::from("/dom"))).unwrap(),
            PathBuf::from("/x").join(PLIK)
        );
        assert_eq!(
            plik_z(Some(OsStr::new("   ")), Ok(PathBuf::from("/dom"))).unwrap(),
            PathBuf::from("/dom").join(".hermes").join(PLIK)
        );
    }

    #[test]
    fn wczytaj_filtruje_i_ignoruje_bledy() {
        let k = Katalog::nowy();
        let p = k.sciezka().join(PLIK);
        assert_eq!(wczytaj(Some(&p)).unwrap().len(), 0);
        fs::write(&p, b"{\"sciezki\": {\"a\": {\"x\": 1}, \"b\": 2}}").unwrap();
        let sc = wczytaj(Some(&p)).unwrap();
        assert_eq!(sc.keys().map(String::as_str).collect::<Vec<_>>(), vec!["a"]);
        fs::write(&p, b"{\"sciezki\": []}").unwrap();
        assert!(wczytaj(Some(&p)).unwrap().is_empty());
        fs::write(&p, b"to nie json").unwrap();
        assert!(wczytaj(Some(&p)).unwrap().is_empty());
    }

    #[test]
    fn zmien_zapisuje_atomowo_i_zwraca_wynik() {
        let k = Katalog::nowy();
        let p = k.sciezka().join("pod").join(PLIK);
        let mut przer = przerwanie();
        let wynik = zmien(
            &mut |sciezki| {
                sciezki.insert("x".to_owned(), Value::Object(mapa(json!({"nazwa": "x"}))));
                Ok::<_, BladSciezki>(7)
            },
            Some(&p),
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik, 7);
        let tekst = fs::read_to_string(&p).unwrap();
        assert!(tekst.contains("\"wersja\": 1"));
        assert!(tekst.contains("\"x\": {"));
        assert_eq!(wczytaj(Some(&p)).unwrap().len(), 1);
        let mut przer = przerwanie();
        let err = zmien(
            &mut |sciezki| {
                sciezki.insert(
                    "y".to_owned(),
                    Value::String("sk-proj-ABCDEFGHIJKLMNOPQRSTUV".to_owned()),
                );
                Ok::<_, BladSciezki>(())
            },
            Some(&p),
            &mut przer,
        )
        .unwrap_err();
        assert!(matches!(err, BladSciezki::Wiadomosc(t) if t.contains("w ścieżce jest coś jak klucz")));
        assert_eq!(wczytaj(Some(&p)).unwrap().len(), 1);
    }

    #[test]
    fn napisy_sprawdz_bez_sekretow_i_token() {
        let obj = json!({"a": ["x", 1], "b": {"c": "y"}});
        assert_eq!(napisy(&obj), vec!["a", "x", "b", "c", "y"]);
        assert!(wyglada_na_token("abc123"));
        assert!(!wyglada_na_token("123456"));
        assert!(!wyglada_na_token("abcdef"));
        let blad = sprawdz_bez_sekretow(&json!({"k": "sk-proj-ABCDEFGHIJKLMNOPQRSTUV"})).unwrap_err();
        assert_eq!(
            blad.to_string(),
            "w ścieżce jest coś jak klucz, token albo numer karty; tego nie zapisuję (pole hasła i kodu zostaje parametrem tajnym)"
        );
        assert!(sprawdz_bez_sekretow(&json!({"k": "1234567890123456"})).is_err());
        assert!(sprawdz_bez_sekretow(&json!({"k": "1234 5678 9012 3456"})).is_err());
        assert!(sprawdz_bez_sekretow(&json!({"k": "zwykly tekst"})).is_ok());
    }

    #[test]
    fn domena_czysty_adres_odmiany_granica_i_wzor_po() {
        assert_eq!(domena("https://www.OLX.pl/oferty"), "olx.pl");
        assert_eq!(domena(""), "");
        assert_eq!(domena("http://[::1]/x"), "::1");
        assert_eq!(domena("https://[::1/x"), "");
        assert_eq!(
            czysty_adres("https://x.pl/a?q=1&token=abc123&sessionid=z#access_token=q"),
            "https://x.pl/a?q=1"
        );
        assert_eq!(
            czysty_adres("https://x.pl/a?search%5Bfilter%5D=60#frag"),
            "https://x.pl/a?search[filter]=60#frag"
        );
        assert_eq!(
            odmiany("rower miejski"),
            vec![
                ("rower%20miejski".to_owned(), String::new()),
                ("rower miejski".to_owned(), String::new()),
                ("rower+miejski".to_owned(), String::new()),
                ("rower-miejski".to_owned(), "|-".to_owned()),
            ]
        );
        assert_eq!(
            granica("a b"),
            "(?<![0-9A-Za-ząćęłńóśźżĄĆĘŁŃÓŚŹŻ_{}|])a\\ b(?![0-9A-Za-ząćęłńóśźżĄĆĘŁŃÓŚŹŻ_{}|])"
        );
        let w = wartosci(&[("fraza", "telefon"), ("cena_od", "60")]);
        assert_eq!(
            wzor_po("https://www.olx.pl/oferty/q-telefon/?x=60", &w),
            "*olx.pl/oferty/q-*/*"
        );
        assert_eq!(wzor_po("nie-url", &w), "");
    }

    #[test]
    fn rozbierz_zloz_cel_kroku_i_opcjonalny() {
        let (n, a, pola) = rozbierz(&json!({"click": {"text": "Szukaj"}, "timeout_ms": 5})).unwrap();
        assert_eq!(n.as_deref(), Some("click"));
        assert_eq!(a, mapa(json!({"text": "Szukaj"})));
        assert_eq!(pola, mapa(json!({"timeout_ms": 5})));
        let (n, a, pola) = rozbierz(&json!({"tool": "goto", "args": {"url": "x"}})).unwrap();
        assert_eq!(n.as_deref(), Some("navigate"));
        assert_eq!(a, mapa(json!({"url": "x"})));
        assert!(pola.is_empty());
        let (n, a, pola) = rozbierz(&json!({"wait_for": {"text": "ok"}})).unwrap();
        assert!(n.is_none() && a.is_empty());
        assert_eq!(pola, mapa(json!({"wait_for": {"text": "ok"}})));
        assert!(matches!(rozbierz(&json!({})).unwrap_err(), BladSciezki::Wiadomosc(_)));
        assert!(matches!(rozbierz(&json!([])).unwrap_err(), BladSciezki::Wiadomosc(_)));
        let z = zloz(
            Some("click"),
            mapa(json!({"text": "a"})),
            mapa(json!({"timeout_ms": 1})),
        );
        assert_eq!(z, mapa(json!({"click": {"text": "a"}, "timeout_ms": 1})));
        assert_eq!(
            cel_kroku(Some("type_text"), &mapa(json!({"name": "Pole", "text": "x"}))),
            "Pole"
        );
        assert_eq!(cel_kroku(Some("click"), &mapa(json!({"text": "Szukaj"}))), "Szukaj");
        assert_eq!(cel_kroku(Some("click"), &Map::new()), "");
        assert!(opcjonalny(Some("click"), "Akceptuję wszystkie", false));
        assert!(opcjonalny(Some("click"), "Zamknij", true));
        assert!(!opcjonalny(Some("click"), "Xiaomi Redmi", false));
        assert!(!opcjonalny(Some("type_text"), "Akceptuję", false));
    }

    #[test]
    fn wpis_kroku_z_pytest() {
        let w = wpis_kroku(
            &json!({"click": {"element_index": 7, "window_id": 3}}),
            Some(&json!({"role": "push button", "label": "Szukaj"})),
            "https://www.olx.pl/",
            "https://www.olx.pl/oferty/q-telefon/",
        )
        .unwrap();
        assert_eq!(
            w.get("krok"),
            Some(&json!({"click": {"text": "Szukaj", "role": "push button"}}))
        );
        assert_eq!(w.get("domena").and_then(Value::as_str), Some("olx.pl"));
        assert_eq!(
            w.get("po_adres").and_then(Value::as_str),
            Some("https://www.olx.pl/oferty/q-telefon/")
        );
        assert!(!w.contains_key("opcjonalny"));
        let w = wpis_kroku(
            &json!({"type_text": {"element_index": 4, "text": "Tajne-Haslo-123\n"}}),
            Some(&json!({"role": "password text", "label": "Hasło"})),
            "https://www.vinted.pl/login",
            "",
        )
        .unwrap();
        assert_eq!(
            w.get("krok"),
            Some(&json!({"type_text": {"name": "Hasło", "role": "password text", "text": "{haslo}\n"}}))
        );
        assert_eq!(w.get("tajne"), Some(&json!(["haslo"])));
        assert!(!json_dumps(&Value::Object(w), None).contains("Tajne"));
        let w = wpis_kroku(
            &json!({"type_text": {"name": "Kod z SMS", "text": "123456"}}),
            Some(&json!({"role": "entry", "label": "Kod z SMS"})),
            "",
            "",
        )
        .unwrap();
        assert_eq!(
            w.get("krok")
                .and_then(|v| v.get("type_text"))
                .and_then(|v| v.get("text")),
            Some(&Value::String("{kod}".to_owned()))
        );
        let w = wpis_kroku(
            &json!({"navigate": {"url": "https://x.pl/a?q=1&token=abc123&sessionid=z#access_token=q"}}),
            None,
            "",
            "",
        )
        .unwrap();
        assert_eq!(
            w.get("krok").and_then(|v| v.get("navigate")).and_then(|v| v.get("url")),
            Some(&Value::String("https://x.pl/a?q=1".to_owned()))
        );
        let w = wpis_kroku(
            &json!({"click": {"element_index": 9}}),
            Some(&json!({"role": "push button", "label": ""})),
            "",
            "",
        )
        .unwrap();
        assert_eq!(w.get("uwaga").and_then(Value::as_str), Some("numer"));
        assert_eq!(
            wpis_kroku(&json!({"click": {"text": "Akceptuję wszystkie"}}), None, "", "")
                .unwrap()
                .get("opcjonalny"),
            Some(&Value::Bool(true))
        );
        assert!(
            !wpis_kroku(&json!({"click": {"text": "Xiaomi Redmi"}}), None, "", "")
                .unwrap()
                .contains_key("opcjonalny")
        );
    }

    #[test]
    fn zastap_szablon_wypelnij_i_znaczniki() {
        let w = wartosci(&[("fraza", "rower miejski"), ("cena_od", "60"), ("cena_do", "80")]);
        let url = "https://www.olx.pl/oferty/q-rower%20miejski/?search[filter_float_price:from]=60&search[filter_float_price:to]=80";
        let z = zastap(url, &w, true);
        assert_eq!(
            z,
            "https://www.olx.pl/oferty/q-{fraza}/?search[filter_float_price:from]={cena_od}&search[filter_float_price:to]={cena_do}"
        );
        assert_eq!(
            zastap("telefon\n", &wartosci(&[("fraza", "telefon")]), false),
            "{fraza}\n"
        );
        let szab = szablon(
            &json!({"type_text": {"name": "Szukaj", "text": "telefon\n"}}),
            &wartosci(&[("fraza", "telefon")]),
        )
        .unwrap();
        assert_eq!(
            szab,
            mapa(json!({"type_text": {"name": "Szukaj", "text": "{fraza}\n"}}))
        );
        let krok = json!({"navigate": {"url": "https://www.olx.pl/oferty/q-{fraza|-}/?search[filter_float_price:from]={cena_od}&search[filter_float_price:to]={cena_do}"}});
        let wyp = wypelnij(
            &krok,
            &wartosci(&[("fraza", "rower miejski"), ("cena_od", "10"), ("cena_do", "20")]),
            &HashSet::new(),
            false,
        )
        .unwrap();
        assert_eq!(
            wyp.get("navigate").and_then(|v| v.get("url")).and_then(Value::as_str),
            Some(
                "https://www.olx.pl/oferty/q-rower-miejski/?search[filter_float_price:from]=10&search[filter_float_price:to]=20"
            )
        );
        let err = wypelnij(
            &json!({"click": {"text": "{brak}"}}),
            &Map::new(),
            &tajne(&["brak"]),
            false,
        )
        .unwrap_err();
        assert!(matches!(err, BladSciezki::BrakParametru { ref nazwa, tajny: true } if nazwa == "brak"));
        let zostaw = wypelnij_napis("x {haslo} y", &Map::new(), &tajne(&["haslo"]), false, true).unwrap();
        assert_eq!(zostaw, "x {haslo} y");
        assert_eq!(znaczniki(&json!({"a": "{x}", "b": ["{y|-}", 1]})), tajne(&["x", "y"]));
        assert_eq!(
            wypelnij_napis("{x|-}", &wartosci(&[("x", "a b")]), &HashSet::new(), true, false).unwrap(),
            "a-b"
        );
        assert_eq!(
            wypelnij_napis("{x}", &wartosci(&[("x", "a b")]), &HashSet::new(), true, false).unwrap(),
            "a+b"
        );
    }

    #[test]
    fn opis_kroku_przypadki() {
        assert_eq!(
            opis_kroku(&json!({"click": {"text": "Szukaj", "role": "push button"}})),
            "klik „Szukaj” (push button)"
        );
        assert_eq!(
            opis_kroku(&json!({"type_text": {"name": "Czego szukasz?", "text": "{fraza}\n"}})),
            "pisz „{fraza}” + Enter w „Czego szukasz?”"
        );
        assert_eq!(
            opis_kroku(&json!({"wait_for": {"text": "Znaleziono"}})),
            "czekaj na „Znaleziono”"
        );
        assert_eq!(opis_kroku(&json!({"wait_for": {"url": "*x*"}})), "czekaj na adres *x*");
        assert_eq!(
            opis_kroku(&json!({"navigate": {"url": "https://x.pl/"}})),
            "idź https://x.pl/"
        );
        assert_eq!(opis_kroku(&json!({"scroll": {"direction": "down"}})), "przewiń down");
        assert_eq!(opis_kroku(&json!({"press_key": {"key": "Return"}})), "klawisz Return");
        assert_eq!(
            opis_kroku(&json!({"set_value": {"element_index": 1, "value": "PL"}})),
            "ustaw „PL” w „”"
        );
        assert_eq!(opis_kroku(&json!({"click": {"text": ""}})), "klik {\"text\": \"\"}");
        assert_eq!(opis_kroku(&json!({"zle": {}})), "zle {}");
    }

    #[test]
    fn odcinek_kroki_sciezki_nowa_sciezka_i_opis() {
        let nagranie = nagranie_olx();
        assert_eq!(odcinek(&[], None).unwrap().len(), 0);
        assert!(matches!(
            odcinek(&nagranie, Some(0)).unwrap_err(),
            BladSciezki::Wiadomosc(_)
        ));
        assert!(matches!(
            odcinek(&nagranie, Some(5)).unwrap_err(),
            BladSciezki::Wiadomosc(_)
        ));
        assert_eq!(odcinek(&nagranie, Some(2)).unwrap().len(), 3);
        let wpisy = odcinek(&nagranie, None).unwrap();
        let w = wartosci(&[("fraza", "telefon"), ("cena_od", "60"), ("cena_do", "80")]);
        let kroki = kroki_sciezki(&wpisy, &w, true).unwrap();
        assert_eq!(kroki.len(), 4);
        assert_eq!(kroki[1].get("opcjonalny"), Some(&Value::Bool(true)));
        assert_eq!(
            kroki[2]
                .get("krok")
                .and_then(|k| k.get("type_text"))
                .and_then(|k| k.get("text")),
            Some(&Value::String("{fraza}\n".to_owned()))
        );
        assert_eq!(kroki[2].get("po").and_then(Value::as_str), Some("*olx.pl/oferty/q-*/*"));
        assert_eq!(
            kroki[3]
                .get("krok")
                .and_then(|k| k.get("navigate"))
                .and_then(|k| k.get("url"))
                .and_then(Value::as_str),
            Some(
                "https://www.olx.pl/oferty/q-{fraza|-}/?search[filter_float_price:from]={cena_od}&search[filter_float_price:to]={cena_do}"
            )
        );
        assert!(matches!(
            kroki_sciezki(&[], &w, true).unwrap_err(),
            BladSciezki::Wiadomosc(_)
        ));
        let zle = vec![Value::Object(mapa(
            json!({"uwaga": "numer", "krok": {"click": {"text": "x"}}}),
        ))];
        let blad = kroki_sciezki(&zle, &w, true).unwrap_err();
        assert_eq!(
            blad.to_string(),
            "kroki 1 miały cel numerem bez napisu; zrób je celem napisem (albo pomiń przez `od`) i zapisz jeszcze raz"
        );
        let sc = nowa_sciezka(&DaneNowejSciezki {
            nazwa: "olx szukaj",
            kroki: &kroki,
            parametry: &w,
            opis: "wyszukanie z ceną",
            sprawdz: "Znaleźliśmy",
            tajne: &HashSet::new(),
            stara: None,
            skrot: "",
        })
        .unwrap();
        assert_eq!(sc.get("domena").and_then(Value::as_str), Some("olx.pl"));
        assert_eq!(sc.get("nazwa").and_then(Value::as_str), Some("olx szukaj"));
        assert_eq!(
            sc.get("parametry"),
            Some(&json!({
                "cena_do": {"przyklad": "80"},
                "cena_od": {"przyklad": "60"},
                "fraza": {"przyklad": "telefon"}
            }))
        );
        assert_eq!(sc.get("sprawdz").and_then(Value::as_str), Some("Znaleźliśmy"));
        let opis = opis_sciezki(&Value::Object(sc.clone()), true);
        assert!(opis[0].contains("„olx szukaj” (olx.pl): 4 kroków"));
        assert!(opis.iter().any(|l| l.contains("klik „Akceptuję” (opcjonalny)")));
        assert!(opis.iter().any(|l| l.contains("na końcu na stronie: „Znaleźliśmy”")));
        assert!(matches!(
            nowa_sciezka(&DaneNowejSciezki {
                nazwa: "x",
                kroki: &kroki,
                parametry: &w,
                opis: "",
                sprawdz: "",
                tajne: &HashSet::new(),
                stara: None,
                skrot: "",
            })
            .unwrap_err(),
            BladSciezki::Wiadomosc(_)
        ));
        let blad = nowa_sciezka(&DaneNowejSciezki {
            nazwa: "x klucz",
            kroki: &[Value::Object(mapa(
                json!({"krok": {"navigate": {"url": "https://x.pl/k/sk-proj-ABCDEFGHIJKLMNOPQRSTUV"}}}),
            ))],
            parametry: &Map::new(),
            opis: "",
            sprawdz: "",
            tajne: &HashSet::new(),
            stara: None,
            skrot: "",
        })
        .unwrap_err();
        assert!(blad.to_string().contains("w ścieżce jest coś jak klucz"));
    }

    #[test]
    fn skrot_warunki() {
        let w = wartosci(&[("fraza", "telefon"), ("cena_od", "60")]);
        let start = wpis_kroku(
            &json!({"navigate": {"url": "https://www.olx.pl/"}}),
            None,
            "",
            "https://www.olx.pl/",
        )
        .unwrap();
        let szukaj = wpis_kroku(
            &json!({"type_text": {"name": "Szukaj", "text": "telefon\n"}}),
            None,
            "https://www.olx.pl/",
            "https://www.olx.pl/oferty/q-telefon/",
        )
        .unwrap();
        let cena = wpis_kroku(
            &json!({"type_text": {"name": "Od", "text": "60\n"}}),
            None,
            "https://www.olx.pl/oferty/q-telefon/",
            "https://www.olx.pl/oferty/q-telefon/?search%5Bfilter_float_price%3Afrom%5D=60",
        )
        .unwrap();
        let ulubione = wpis_kroku(
            &json!({"click": {"text": "Obserwuj"}}),
            None,
            "https://www.olx.pl/oferty/q-telefon/",
            "",
        )
        .unwrap();
        let czekaj = wpis_kroku(&json!({"wait_for": {"text": "Znaleźliśmy"}}), None, "", "").unwrap();
        let na_w: fn(Map<String, Value>) -> Value = Value::Object;
        assert_eq!(
            skrot(
                &[
                    na_w(start.clone()),
                    na_w(szukaj.clone()),
                    na_w(cena.clone()),
                    na_w(czekaj.clone())
                ],
                &w
            )
            .unwrap(),
            "https://www.olx.pl/oferty/q-{fraza|-}/?search[filter_float_price:from]={cena_od}"
        );
        assert_eq!(
            skrot(&[na_w(start.clone()), na_w(szukaj.clone()), na_w(czekaj.clone())], &w).unwrap(),
            ""
        );
        assert_eq!(
            skrot(
                &[
                    na_w(start.clone()),
                    na_w(szukaj.clone()),
                    na_w(cena.clone()),
                    na_w(ulubione)
                ],
                &w
            )
            .unwrap(),
            ""
        );
        let haslo = wpis_kroku(
            &json!({"type_text": {"name": "Hasło", "text": "x"}}),
            Some(&json!({"role": "password text", "label": "Hasło"})),
            "",
            "",
        )
        .unwrap();
        assert_eq!(
            skrot(&[na_w(start.clone()), na_w(haslo), na_w(szukaj), na_w(cena)], &w).unwrap(),
            ""
        );
    }

    #[test]
    fn plan_paczki_i_odtworz_paczkami() {
        let sc = sciezka_olx();
        let sc_val = Value::Object(sc.clone());
        let w = wartosci(&[("fraza", "rower"), ("cena_od", "60"), ("cena_do", "80")]);
        let paczki = plan(&sc_val, &w, 1).unwrap();
        assert_eq!(paczki.len(), 3);
        assert!(!paczki[0].opcja && paczki[1].opcja && !paczki[2].opcja);
        assert_eq!(paczki[0].mapa, vec![(0, "krok")]);
        assert_eq!(paczki[1].mapa, vec![(1, "krok")]);
        assert_eq!(
            paczki[2].mapa,
            vec![(2, "krok"), (3, "krok"), (4, "po"), (4, "sprawdz")]
        );
        assert_eq!(
            paczki[2].steps[1].get("wait_for"),
            Some(&json!({"url": "*olx.pl/oferty/q-*/*", "timeout_ms": CZAS_PO}))
        );
        assert_eq!(
            paczki[2].steps.last().unwrap(),
            &json!({"wait_for": {"text": "Znaleźliśmy", "timeout_ms": CZAS_PO}})
        );
        assert_eq!(
            paczki[2].steps[0].get("type_text").and_then(|v| v.get("text")),
            Some(&Value::String("rower\n".to_owned()))
        );
        assert_eq!(paczki[2].steps[0].get("timeout_ms"), Some(&Value::from(CZAS_CELU)));
        let mut przer = przerwanie();
        let mut u = Udawany::nowy();
        let wynik = odtworz::<BladSciezki>(
            &sc_val,
            &wartosci(&[("fraza", "rower")]),
            1,
            &mut |a| u.wywolaj(a),
            Some(&json!({"max_elements": 50})),
            false,
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik.get("ok"), Some(&Value::Bool(true)));
        assert_eq!(wynik.get("wykonane"), Some(&json!([0, 2, 3])));
        assert_eq!(wynik.get("pominiete"), Some(&json!([1])));
        assert_eq!(
            wynik.get("wartosci"),
            Some(&json!({"fraza": "rower", "cena_od": "60", "cena_do": "80"}))
        );
        assert_eq!(u.wywolania.len(), 3);
        let stop_on: Vec<&str> = u
            .wywolania
            .iter()
            .map(|a| a.get("stop_on").and_then(Value::as_str).unwrap())
            .collect();
        assert_eq!(stop_on, vec!["error", "refusal", "error"]);
        let ostatnia = u.wywolania.last().unwrap().get("steps").unwrap().as_array().unwrap();
        assert_eq!(
            ostatnia.last().unwrap(),
            &json!({"wait_for": {"text": "Znaleźliśmy", "timeout_ms": CZAS_PO}})
        );
    }

    #[test]
    fn odtworz_bledy_ponowienia_i_tajne() {
        let sc = sciezka_olx();
        let mut przer = przerwanie();
        let mut u = Udawany::nowy();
        u.brak.insert("Czego szukasz?".to_owned());
        let wynik = odtworz::<BladSciezki>(
            &Value::Object(sc.clone()),
            &Map::new(),
            1,
            &mut |a| u.wywolaj(a),
            None,
            false,
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik.get("ok"), Some(&Value::Bool(false)));
        assert_eq!(wynik.get("stop"), Some(&Value::from(2i64)));
        assert_eq!(wynik.get("rodzaj").and_then(Value::as_str), Some("cel"));
        assert_eq!(wynik.get("wykonane"), Some(&json!([0])));

        let mut sc2 = sc.clone();
        sc2.get_mut("kroki").unwrap().as_array_mut().unwrap().insert(
            3,
            Value::Object(mapa(json!({"krok": {"click": {"text": "Kup teraz"}}}))),
        );
        let mut u = Udawany::nowy();
        u.platnosc.insert("Kup teraz".to_owned());
        let wynik = odtworz::<BladSciezki>(
            &Value::Object(sc2.clone()),
            &Map::new(),
            1,
            &mut |a| u.wywolaj(a),
            None,
            false,
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik.get("stop"), Some(&Value::from(3i64)));
        assert_eq!(wynik.get("rodzaj").and_then(Value::as_str), Some("zasady"));
        assert_eq!(wynik.get("decision").and_then(Value::as_str), Some("czlowiek"));
        assert_eq!(wynik.get("next_step").and_then(Value::as_str), Some("ask_owner"));
        let mut u = Udawany::nowy();
        let wynik = odtworz::<BladSciezki>(
            &Value::Object(sc2),
            &Map::new(),
            5,
            &mut |a| u.wywolaj(a),
            None,
            false,
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik.get("ok"), Some(&Value::Bool(true)));
        assert_eq!(wynik.get("wykonane"), Some(&json!([4])));

        let mut u = Udawany::nowy();
        u.zmienione.insert("Czego szukasz?".to_owned());
        let wynik = odtworz::<BladSciezki>(
            &Value::Object(sc),
            &Map::new(),
            1,
            &mut |a| u.wywolaj(a),
            None,
            false,
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik.get("ok"), Some(&Value::Bool(true)));
        assert_eq!(wynik.get("wykonane"), Some(&json!([0, 2, 3])));
        assert_eq!(u.wywolania.len(), 4);

        let wpisy = vec![
            Value::Object(wpis_kroku(&json!({"navigate": {"url": "https://x.pl/login"}}), None, "", "").unwrap()),
            Value::Object(
                wpis_kroku(
                    &json!({"type_text": {"name": "Hasło", "text": "Tajne-Haslo-123\n"}}),
                    Some(&json!({"role": "password text", "label": "Hasło"})),
                    "https://x.pl/login",
                    "",
                )
                .unwrap(),
            ),
            Value::Object(
                wpis_kroku(
                    &json!({"click": {"text": "Moje konto"}}),
                    None,
                    "https://x.pl/login",
                    "",
                )
                .unwrap(),
            ),
        ];
        let kroki = kroki_sciezki(&wpisy, &Map::new(), true).unwrap();
        let sc_tajne = nowa_sciezka(&DaneNowejSciezki {
            nazwa: "x logowanie",
            kroki: &kroki,
            parametry: &Map::new(),
            opis: "",
            sprawdz: "",
            tajne: &HashSet::new(),
            stara: None,
            skrot: "",
        })
        .unwrap();
        assert_eq!(
            sc_tajne
                .get("parametry")
                .and_then(|v| v.get("haslo"))
                .and_then(|v| v.get("tajny")),
            Some(&Value::Bool(true))
        );
        let mut u = Udawany::nowy();
        let wynik = odtworz::<BladSciezki>(
            &Value::Object(sc_tajne.clone()),
            &Map::new(),
            1,
            &mut |a| u.wywolaj(a),
            None,
            false,
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik.get("stop"), Some(&Value::from(1i64)));
        assert_eq!(wynik.get("rodzaj").and_then(Value::as_str), Some("parametr"));
        assert_eq!(wynik.get("wykonane"), Some(&json!([0])));
        assert_eq!(u.wywolania.len(), 1);
        let mut u = Udawany::nowy();
        let wynik = odtworz::<BladSciezki>(
            &Value::Object(sc_tajne),
            &wartosci(&[("haslo", "Inne-Haslo-9")]),
            1,
            &mut |a| u.wywolaj(a),
            None,
            false,
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik.get("ok"), Some(&Value::Bool(true)));
        assert_eq!(wynik.get("wartosci"), Some(&json!({})));
    }

    #[test]
    fn zapisz_sekret_nie_trafia_do_pliku_i_nadpisuje() {
        let k = Katalog::nowy();
        let p = k.sciezka().join(PLIK);
        let wpisy = vec![
            Value::Object(wpis_kroku(&json!({"navigate": {"url": "https://x.pl/login"}}), None, "", "").unwrap()),
            Value::Object(
                wpis_kroku(
                    &json!({"type_text": {"name": "E-mail", "text": "jan@example.com"}}),
                    None,
                    "https://x.pl/login",
                    "",
                )
                .unwrap(),
            ),
            Value::Object(
                wpis_kroku(
                    &json!({"type_text": {"name": "Hasło", "text": "Tajne-Haslo-123\n"}}),
                    Some(&json!({"role": "password text", "label": "Hasło"})),
                    "https://x.pl/login",
                    "",
                )
                .unwrap(),
            ),
        ];
        let w = wartosci(&[("email", "jan@example.com")]);
        let kroki = kroki_sciezki(&wpisy, &w, true).unwrap();
        let sc = nowa_sciezka(&DaneNowejSciezki {
            nazwa: "x logowanie",
            kroki: &kroki,
            parametry: &w,
            opis: "",
            sprawdz: "",
            tajne: &HashSet::new(),
            stara: None,
            skrot: "",
        })
        .unwrap();
        assert_eq!(
            sc.get("parametry")
                .and_then(|v| v.get("haslo"))
                .and_then(|v| v.get("tajny")),
            Some(&Value::Bool(true))
        );
        assert!(
            sc.get("parametry")
                .and_then(|v| v.get("haslo"))
                .and_then(|v| v.get("przyklad"))
                .is_none()
        );
        let mut przer = przerwanie();
        zapisz(&Value::Object(sc.clone()), Some(&p), &mut przer).unwrap();
        let tekst = fs::read_to_string(&p).unwrap();
        assert!(!tekst.contains("Tajne-Haslo-123"));
        assert!(tekst.contains("{haslo}"));
        assert_eq!(
            wczytaj(Some(&p))
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            vec!["x logowanie"]
        );
        let mut przer = przerwanie();
        zapisz(&Value::Object(sc), Some(&p), &mut przer).unwrap();
        assert_eq!(wczytaj(Some(&p)).unwrap().len(), 1);
    }

    #[test]
    fn odtworz_skrotem_i_powrot_do_calej_sciezki() {
        let w = wartosci(&[("fraza", "telefon"), ("cena_od", "60")]);
        let start = Value::Object(
            wpis_kroku(
                &json!({"navigate": {"url": "https://www.olx.pl/"}}),
                None,
                "",
                "https://www.olx.pl/",
            )
            .unwrap(),
        );
        let szukaj = Value::Object(
            wpis_kroku(
                &json!({"type_text": {"name": "Szukaj", "text": "telefon\n"}}),
                None,
                "https://www.olx.pl/",
                "https://www.olx.pl/oferty/q-telefon/",
            )
            .unwrap(),
        );
        let cena = Value::Object(
            wpis_kroku(
                &json!({"type_text": {"name": "Od", "text": "60\n"}}),
                None,
                "https://www.olx.pl/oferty/q-telefon/",
                "https://www.olx.pl/oferty/q-telefon/?search%5Bfilter_float_price%3Afrom%5D=60",
            )
            .unwrap(),
        );
        let czekaj = Value::Object(wpis_kroku(&json!({"wait_for": {"text": "Znaleźliśmy"}}), None, "", "").unwrap());
        let kroki = kroki_sciezki(&[start.clone(), szukaj.clone(), cena.clone(), czekaj], &w, true).unwrap();
        let sk = skrot(&[start, szukaj, cena], &w).unwrap();
        let sc = nowa_sciezka(&DaneNowejSciezki {
            nazwa: "olx",
            kroki: &kroki,
            parametry: &w,
            opis: "",
            sprawdz: "Znaleźliśmy",
            tajne: &HashSet::new(),
            stara: None,
            skrot: &sk,
        })
        .unwrap();
        assert_eq!(
            sc.get("skrot").and_then(Value::as_str),
            Some("https://www.olx.pl/oferty/q-{fraza|-}/?search[filter_float_price:from]={cena_od}")
        );
        let mut u = Udawany::nowy();
        let mut przer = przerwanie();
        let wynik = odtworz::<BladSciezki>(
            &Value::Object(sc.clone()),
            &wartosci(&[("fraza", "rower miejski")]),
            1,
            &mut |a| u.wywolaj(a),
            None,
            true,
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik.get("ok"), Some(&Value::Bool(true)));
        assert!(
            wynik
                .get("skrot")
                .and_then(Value::as_str)
                .unwrap()
                .starts_with("https://www.olx.pl/oferty/q-rower-miejski/?search[")
        );
        assert_eq!(u.wywolania.len(), 1);
        assert_eq!(
            u.wywolania[0]["steps"][1]["wait_for"]["text"].as_str(),
            Some("Znaleźliśmy")
        );
        let mut u = Udawany::nowy();
        u.zmienione.insert("Znaleźliśmy".to_owned());
        let wynik = odtworz::<BladSciezki>(
            &Value::Object(sc),
            &Map::new(),
            1,
            &mut |a| u.wywolaj(a),
            None,
            true,
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik.get("ok"), Some(&Value::Bool(true)));
        assert!(!wynik.contains_key("skrot"));
        assert!(
            wynik
                .get("skrot_nie")
                .and_then(Value::as_str)
                .unwrap()
                .starts_with("czas_minal")
        );
        assert_eq!(u.wywolania.len(), 2);
    }

    #[test]
    fn opis_sciezki_linie() {
        let sc = sciezka_olx();
        let linie = opis_sciezki(&Value::Object(sc), true);
        assert!(linie[0].contains("„olx szukaj” (olx.pl): 4 kroków"));
        assert!(linie[0].contains("parametry: cena_do=80, cena_od=60, fraza=telefon"));
        assert!(linie[0].contains("użycia 0, naprawy 0"));
        assert!(linie.iter().any(|l| l.contains("klik „Akceptuję” (opcjonalny)")));
        assert!(linie.iter().any(|l| l.contains("na końcu na stronie: „Znaleźliśmy”")));
    }

    fn sc_plan() -> Value {
        json!({
            "nazwa": "x",
            "kroki": [
                {"krok": {"click": {"text": "a"}}},
                {"krok": {"click": {"text": "b"}}},
                {"krok": {"click": {"text": "c"}}}
            ],
            "parametry": {}
        })
    }

    #[test]
    fn plan_podpisane_numery_i_ujemne_od() {
        let sc = sc_plan();
        let paczki = plan(&sc, &Map::new(), 0).unwrap();
        let mapa: Vec<(i64, &str)> = paczki.iter().flat_map(|p| p.mapa.iter().copied()).collect();
        assert_eq!(mapa, vec![(-1, "krok"), (0, "krok"), (1, "krok"), (2, "krok")]);
        let paczki = plan(&sc, &Map::new(), -1).unwrap();
        let mapa: Vec<(i64, &str)> = paczki.iter().flat_map(|p| p.mapa.iter().copied()).collect();
        assert_eq!(
            mapa,
            vec![(-2, "krok"), (-1, "krok"), (0, "krok"), (1, "krok"), (2, "krok")]
        );
        assert!(matches!(
            plan(&sc, &Map::new(), -3).unwrap_err(),
            BladSciezki::Indeks
        ));
        assert!(matches!(
            plan(&json!({"kroki": [], "parametry": {}}), &Map::new(), 0).unwrap_err(),
            BladSciezki::Indeks
        ));
        assert!(plan(&json!({"kroki": [], "parametry": {}}), &Map::new(), 1).unwrap().is_empty());
    }

    #[test]
    fn odtworz_podpisane_numery_i_ujemne_od() {
        let sc = sc_plan();
        let mut przer = przerwanie();
        let mut u = Udawany::nowy();
        let wynik = odtworz::<BladSciezki>(
            &sc,
            &Map::new(),
            0,
            &mut |a| u.wywolaj(a),
            None,
            false,
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik.get("ok"), Some(&Value::Bool(true)));
        assert_eq!(wynik.get("wykonane"), Some(&json!([-1, 0, 1, 2])));
        assert_eq!(u.wywolania.len(), 1);
        let mut u = Udawany::nowy();
        let wynik = odtworz::<BladSciezki>(
            &sc,
            &Map::new(),
            -1,
            &mut |a| u.wywolaj(a),
            None,
            false,
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik.get("ok"), Some(&Value::Bool(true)));
        assert_eq!(wynik.get("wykonane"), Some(&json!([-2, -1, 0, 1, 2])));
        assert!(matches!(
            odtworz::<BladSciezki>(
                &sc,
                &Map::new(),
                -3,
                &mut |a| u.wywolaj(a),
                None,
                false,
                &mut przer
            )
            .unwrap_err(),
            BladSciezki::Indeks
        ));
        assert!(matches!(
            odtworz::<BladSciezki>(
                &json!({"kroki": [], "parametry": {}}),
                &Map::new(),
                0,
                &mut |a| u.wywolaj(a),
                None,
                false,
                &mut przer
            )
            .unwrap_err(),
            BladSciezki::Indeks
        ));
        let sc_brak = json!({"kroki": [{"krok": {"click": {"text": "{x}"}}}], "parametry": {}});
        let wynik = odtworz::<BladSciezki>(
            &sc_brak,
            &Map::new(),
            0,
            &mut |a| u.wywolaj(a),
            None,
            false,
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik.get("stop"), Some(&json!(-1)));
        assert_eq!(wynik.get("rodzaj").and_then(Value::as_str), Some("parametr"));
        let sc_tajne = json!({
            "kroki": [
                {"krok": {"click": {"text": "a"}}},
                {"krok": {"type_text": {"text": "{haslo}"}}}
            ],
            "parametry": {"haslo": {"tajny": true}}
        });
        let mut u = Udawany::nowy();
        let wynik = odtworz::<BladSciezki>(
            &sc_tajne,
            &Map::new(),
            0,
            &mut |a| u.wywolaj(a),
            None,
            false,
            &mut przer,
        )
        .unwrap();
        assert_eq!(wynik.get("stop"), Some(&json!(-1)));
        assert_eq!(wynik.get("wykonane"), Some(&json!([])));
        assert_eq!(wynik.get("paczki"), Some(&json!(0)));
    }

    #[test]
    fn wpis_kroku_none_i_domyslny_adres() {
        let krok = json!({"click": {"text": "x"}});
        let wpis = super::wpis_kroku(&krok, None, None, "").unwrap();
        assert_eq!(wpis.get("adres_przed"), Some(&Value::Null));
        assert_eq!(wpis.get("domena").and_then(Value::as_str), Some(""));
        let wpis = super::wpis_kroku(&krok, None, Some("https://www.olx.pl/"), "").unwrap();
        assert_eq!(
            wpis.get("adres_przed").and_then(Value::as_str),
            Some("https://www.olx.pl/")
        );
        assert_eq!(wpis.get("domena").and_then(Value::as_str), Some("olx.pl"));
        assert!(!wpis.contains_key("po_adres"));
    }
}
