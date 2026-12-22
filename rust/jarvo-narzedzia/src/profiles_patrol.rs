//! Patrol floty Jarvo: sprawdza tablicę kanban i dziennik misji bez modelu.
//!
//! Uruchamiany przez cron Hermesa (skrypt przed turą agenta). Wypisuje czytelny raport anomalii, a w ostatniej
//! linii JSON dla schedulera: `{"wakeAgent": false}` (cisza, zero tokenów) albo
//! `{"wakeAgent": true, "context": {...}}` (Jarvo dostaje raport i działa, skill `patrol`).
//!
//! Ta sama anomalia nie budzi Jarva częściej niż co `JARVO_PATROL_REALERT_HOURS` (domyślnie 12 h). Brak dziennika
//! misji (`<misje>/INDEX.md`) to też sygnał: bez niego patrol nie widzi misji. Pętla kontroli (`check_loop`): karta
//! pracuje dłużej niż `JARVO_PATROL_CHECK_LOOP_MIN` (5 min), a jej trzy ostatnie notatki postępu (`heartbeat` z
//! `note`) mówią o tym samym niepowodzeniu kontroli, więc Jarvo blokuje kartę z dowodem. Ścieżki z HERMES_HOME
//! (moduł `profiles__sciezki`), nie z `/opt`: natywnie cron uruchamia skrypt z HERMES_HOME profilu jarvo.
//!
//! Tryb testowy: `--fixture plik.json` (tasks/events/diagnostics/index) zamiast wywołań `hermes`.
//!
//! Logika bez Pythona; wiązanie: `rust/jarvo-py/src/profiles_patrol.rs`.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Number, Value};

use crate::profiles__sciezki;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, float_json, parsuj, prawdziwa, tekst_pythona};
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{rodzic_pathlib, zlacz, zlacz_wiele};
use jarvo_fundament::sprawdz_przerwanie;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;

/// Domyślne progi patrolu (zmienne `JARVO_PATROL_*`).
pub const READY_STALE_MIN_DOMYSLNA: i64 = 20;
pub const REVIEW_STALE_MIN_DOMYSLNA: i64 = 60;
pub const RUNNING_STALE_MIN_DOMYSLNA: i64 = 240;
pub const REALERT_HOURS_DOMYSLNA: f64 = 12.0;
pub const CHECK_LOOP_MIN_DOMYSLNA: i64 = 5;
/// Liczba kolejnych notatek kontroli, po której patrol zgłasza pętlę.
pub const CHECK_LOOP_ROUNDS: usize = 3;

/// Limit czasu wywołania `hermes` w sekundach (jak `timeout=120` w `subprocess.run`).
pub const CZAS_HERMESA: u64 = 120;

/// Katalog misji z otoczenia (`profiles__sciezki::misje`).
pub fn misje(env: &impl Otoczenie) -> Result<PathBuf, Blad> {
    profiles__sciezki::misje(env)
}

/// Katalog stanu z otoczenia (`profiles__sciezki::stan`).
pub fn stan(env: &impl Otoczenie) -> Result<PathBuf, Blad> {
    profiles__sciezki::stan(env)
}

/// Polecenie `hermes` z otoczenia (`profiles__sciezki::hermes`).
pub fn hermes(env: &impl Otoczenie) -> OsString {
    profiles__sciezki::hermes(env)
}

const WZOR_ROW: &str = r"^\|\s*(?P<id>[MZ]-[^|]+?)\s*\|(?P<rest>.*)\|\s*$";
const WZOR_RAPORT_NAGLOWEK: &str = r"(?m)^## Raport końcowy[ \t]*\n";
const WZOR_NAGLOWEK_SEKCJI: &str = r"(?m)^## ";
const WZOR_KONTROLA: &str = r"(?i)^KONTROLA\s+(?P<nazwa>[^:]+?)\s*:\s*NIE\b\s*[\x{2014}\x{2013}:-]?\s*(?P<blad>.*)$";
const WZOR_KARTY: &str = r"t_[0-9a-f]+";

static ROW_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_ROW).unwrap());
static RAPORT_NAGLOWEK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_RAPORT_NAGLOWEK).unwrap());
static NAGLOWEK_SEKCJI_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_NAGLOWEK_SEKCJI).unwrap());
static KONTROLA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_KONTROLA).unwrap());
static KARTY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_KARTY).unwrap());

/// Progi i limity patrolu z otoczenia (domyślne, gdy zmiennej nie ma).
#[derive(Debug, Clone, PartialEq)]
pub struct Ustawienia {
    pub ready_stale_min: i64,
    pub review_stale_min: i64,
    pub running_stale_min: i64,
    pub realert_hours: f64,
    pub check_loop_min: i64,
    pub check_loop_rounds: usize,
}

impl Default for Ustawienia {
    fn default() -> Self {
        Ustawienia {
            ready_stale_min: READY_STALE_MIN_DOMYSLNA,
            review_stale_min: REVIEW_STALE_MIN_DOMYSLNA,
            running_stale_min: RUNNING_STALE_MIN_DOMYSLNA,
            realert_hours: REALERT_HOURS_DOMYSLNA,
            check_loop_min: CHECK_LOOP_MIN_DOMYSLNA,
            check_loop_rounds: CHECK_LOOP_ROUNDS,
        }
    }
}

fn liczba_calkowita(s: &OsStr) -> Result<i64, Blad> {
    let tekst = s
        .to_str()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "nieprawidłowa wartość zmiennej"))?;
    parsuj::<i64>(tekst).ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("invalid literal for int() with base 10: {}", system::repr_napisu(tekst)),
        )
    })
}

fn liczba_zmiennoprzecinkowa(s: &OsStr) -> Result<f64, Blad> {
    let tekst = s
        .to_str()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "nieprawidłowa wartość zmiennej"))?;
    parsuj::<f64>(tekst).ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("could not convert string to float: {}", system::repr_napisu(tekst)),
        )
    })
}

/// Ustawienia z wartości zmiennych `JARVO_PATROL_*` (jak `int(...)` i `float(...)` przy imporcie modułu).
pub fn ustawienia(
    ready: Option<&OsStr>,
    review: Option<&OsStr>,
    running: Option<&OsStr>,
    realert: Option<&OsStr>,
    check_loop: Option<&OsStr>,
) -> Result<Ustawienia, Blad> {
    Ok(Ustawienia {
        ready_stale_min: match ready {
            Some(s) => liczba_calkowita(s)?,
            None => READY_STALE_MIN_DOMYSLNA,
        },
        review_stale_min: match review {
            Some(s) => liczba_calkowita(s)?,
            None => REVIEW_STALE_MIN_DOMYSLNA,
        },
        running_stale_min: match running {
            Some(s) => liczba_calkowita(s)?,
            None => RUNNING_STALE_MIN_DOMYSLNA,
        },
        realert_hours: match realert {
            Some(s) => liczba_zmiennoprzecinkowa(s)?,
            None => REALERT_HOURS_DOMYSLNA,
        },
        check_loop_min: match check_loop {
            Some(s) => liczba_calkowita(s)?,
            None => CHECK_LOOP_MIN_DOMYSLNA,
        },
        check_loop_rounds: CHECK_LOOP_ROUNDS,
    })
}

fn skroc_znaki(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn int_z_float(x: f64) -> i64 {
    x.trunc() as i64
}

fn jako_map<'a>(v: &'a Value, opis: &str) -> Result<&'a Map<String, Value>, Blad> {
    v.as_object()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, format!("{opis} musi być słownikiem")))
}

fn jako_lista<'a>(v: &'a Value, opis: &str) -> Result<&'a [Value], Blad> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, format!("{opis} musi być listą")))
}

fn wartosc_lub_zero(v: Option<&Value>) -> Result<f64, Blad> {
    match v {
        None => Ok(0.0),
        Some(x) if !prawdziwa(x) => Ok(0.0),
        Some(x) => float_json(x),
    }
}

fn pierwsza_prawdziwa(v: Option<&Value>) -> Result<Option<f64>, Blad> {
    match v {
        Some(x) if prawdziwa(x) => Ok(Some(float_json(x)?)),
        _ => Ok(None),
    }
}

fn tekst_pola(m: &Map<String, Value>, klucz: &str, domyslny: &str) -> String {
    match m.get(klucz) {
        Some(v) => tekst_pythona(v),
        None => domyslny.to_owned(),
    }
}

fn prawdziwe_pole(m: &Map<String, Value>, klucz: &str) -> Option<String> {
    m.get(klucz).filter(|v| prawdziwa(v)).map(tekst_pythona)
}

fn as_posix(p: &Path) -> String {
    let tekst = p.to_string_lossy();
    if cfg!(windows) {
        tekst.replace('\\', "/")
    } else {
        tekst.into_owned()
    }
}

fn poczatek_wiersza(tekst: &str, linia: usize) -> usize {
    if linia <= 1 {
        return 0;
    }
    let mut numer = 1;
    for (i, b) in tekst.bytes().enumerate() {
        if b == b'\n' {
            numer += 1;
            if numer == linia {
                return i + 1;
            }
        }
    }
    tekst.len()
}

fn granica_znaku(tekst: &str, mut bajt: usize) -> usize {
    bajt = bajt.min(tekst.len());
    while bajt > 0 && !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    bajt
}

fn znak_na_bajcie(tekst: &str, bajt: usize) -> usize {
    tekst[..granica_znaku(tekst, bajt)].chars().count()
}

fn poprzedni_znak(tekst: &str, bajt: usize) -> Option<(usize, char)> {
    let b = granica_znaku(tekst, bajt);
    tekst[..b].char_indices().next_back()
}

fn ostatni_znaczacy(tekst: &str, do_bajtu: usize) -> Option<(usize, char)> {
    let b = granica_znaku(tekst, do_bajtu);
    for (i, c) in tekst[..b].char_indices().rev() {
        if !matches!(c, ' ' | '\t' | '\n' | '\r') {
            return Some((i, c));
        }
    }
    None
}

fn czy_znak_liczby(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E')
}

fn prefiks_liczby_pythona(s: &str) -> usize {
    let b = s.as_bytes();
    let mut i = 0;
    if b.get(i) == Some(&b'-') {
        i += 1;
    }
    match b.get(i) {
        Some(b'0') => i += 1,
        Some(b'1'..=b'9') => {
            i += 1;
            while matches!(b.get(i), Some(b'0'..=b'9')) {
                i += 1;
            }
        }
        _ => return 0,
    }
    if b.get(i) == Some(&b'.') && matches!(b.get(i + 1), Some(b'0'..=b'9')) {
        i += 1;
        while matches!(b.get(i), Some(b'0'..=b'9')) {
            i += 1;
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if matches!(b.get(j), Some(b'0'..=b'9')) {
            while matches!(b.get(j), Some(b'0'..=b'9')) {
                j += 1;
            }
            i = j;
        }
    }
    i
}

fn blad_liczby(tekst: &str, start: usize, token: &str) -> (String, usize) {
    let prefiks = prefiks_liczby_pythona(token);
    let start_znak = znak_na_bajcie(tekst, start);
    if prefiks == 0 {
        return ("Expecting value".to_owned(), start_znak);
    }
    let pozycja = start_znak + token[..prefiks].chars().count();
    let w_kontenerze = matches!(ostatni_znaczacy(tekst, start).map(|(_, c)| c), Some('[' | ',' | ':'));
    let komunikat = if w_kontenerze {
        "Expecting ',' delimiter"
    } else {
        "Extra data"
    };
    (komunikat.to_owned(), pozycja)
}

fn blad_eof_wartosci(tekst: &str, bajt: usize) -> (String, usize) {
    let koniec = koniec_bez_bialych(tekst, bajt);
    let mut start_liczby = koniec;
    while start_liczby > 0 {
        let Some((i, c)) = poprzedni_znak(tekst, start_liczby) else {
            break;
        };
        if czy_znak_liczby(c) {
            start_liczby = i;
        } else {
            break;
        }
    }
    if start_liczby < koniec {
        return blad_liczby(tekst, start_liczby, &tekst[start_liczby..koniec]);
    }
    let mut start_liter = koniec;
    while start_liter > 0 {
        let Some((i, c)) = poprzedni_znak(tekst, start_liter) else {
            break;
        };
        if c.is_ascii_alphabetic() {
            start_liter = i;
        } else {
            break;
        }
    }
    if start_liter < koniec {
        return ("Expecting value".to_owned(), znak_na_bajcie(tekst, start_liter));
    }
    ("Expecting value".to_owned(), znak_na_bajcie(tekst, bajt))
}

fn koniec_bez_bialych(tekst: &str, bajt: usize) -> usize {
    let mut b = granica_znaku(tekst, bajt);
    while b > 0 {
        let Some((i, c)) = poprzedni_znak(tekst, b) else {
            break;
        };
        if matches!(c, ' ' | '\t' | '\n' | '\r') {
            b = i;
        } else {
            break;
        }
    }
    b
}

fn token_liczbowy_wokol(tekst: &str, bajt: usize) -> (usize, usize) {
    let b = granica_znaku(tekst, bajt);
    let mut start = b;
    let mut end = b;
    if let Some(c) = tekst[b..].chars().next()
        && czy_znak_liczby(c)
    {
        end = b + c.len_utf8();
    }
    while start > 0 {
        let Some((i, c)) = poprzedni_znak(tekst, start) else {
            break;
        };
        if czy_znak_liczby(c) {
            start = i;
        } else {
            break;
        }
    }
    while end < tekst.len() {
        let Some(c) = tekst[end..].chars().next() else {
            break;
        };
        if czy_znak_liczby(c) {
            end += c.len_utf8();
        } else {
            break;
        }
    }
    (start, end)
}

fn poczatek_tokenu_liter(tekst: &str, bajt: usize) -> usize {
    let mut b = granica_znaku(tekst, bajt);
    if let Some(c) = tekst[b..].chars().next()
        && !c.is_ascii_alphabetic()
        && b > 0
    {
        b = poprzedni_znak(tekst, b).map_or(0, |(i, _)| i);
    }
    let mut start = b;
    while start > 0 {
        let Some((i, c)) = poprzedni_znak(tekst, start) else {
            break;
        };
        if c.is_ascii_alphabetic() {
            start = i;
        } else {
            break;
        }
    }
    start
}

fn parzyste_backslashe(tekst: &str, bajt: usize) -> bool {
    let mut i = bajt;
    let mut ile = 0usize;
    while i > 0 {
        let Some((p, c)) = poprzedni_znak(tekst, i) else {
            break;
        };
        if c == '\\' {
            ile += 1;
            i = p;
        } else {
            break;
        }
    }
    ile.is_multiple_of(2)
}

fn otwarcie_stringa(tekst: &str, koniec: usize) -> usize {
    let mut i = granica_znaku(tekst, koniec);
    while i > 0 {
        let Some((j, c)) = poprzedni_znak(tekst, i) else {
            break;
        };
        if c == '"' && parzyste_backslashe(tekst, j) {
            return j;
        }
        i = j;
    }
    0
}

fn blad_eof_stringa(tekst: &str, bajt: usize) -> (String, usize) {
    let koniec = granica_znaku(tekst, bajt);
    let otwarcie = otwarcie_stringa(tekst, koniec);
    let mut i = otwarcie + 1;
    while i < koniec {
        let Some(c) = tekst[i..].chars().next() else {
            break;
        };
        if c == '\\' {
            let nastepny = tekst.get(i + 1..).and_then(|s| s.chars().next());
            match nastepny {
                Some('u') => {
                    let mut j = i + 2;
                    let mut ok = true;
                    for _ in 0..4 {
                        match tekst.get(j..).and_then(|s| s.chars().next()) {
                            Some(h) if h.is_ascii_hexdigit() => j += h.len_utf8(),
                            _ => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if !ok {
                        return ("Invalid \\uXXXX escape".to_owned(), znak_na_bajcie(tekst, i + 1));
                    }
                    i = j;
                }
                Some(e) if matches!(e, '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't') => {
                    i += 1 + e.len_utf8();
                }
                Some(_) => return ("Invalid \\escape".to_owned(), znak_na_bajcie(tekst, i)),
                None => break,
            }
        } else if (c as u32) < 0x20 {
            return ("Invalid control character at".to_owned(), znak_na_bajcie(tekst, i));
        } else {
            i += c.len_utf8();
        }
    }
    (
        "Unterminated string starting at".to_owned(),
        znak_na_bajcie(tekst, otwarcie),
    )
}

fn blad_eof_obiektu(tekst: &str, bajt: usize, pos: usize) -> (String, usize) {
    match ostatni_znaczacy(tekst, bajt) {
        Some((_, '{')) | Some((_, ',')) => ("Expecting property name enclosed in double quotes".to_owned(), pos),
        Some((i, '"')) => {
            let otwarcie = otwarcie_stringa(tekst, i);
            match ostatni_znaczacy(tekst, otwarcie).map(|(_, c)| c) {
                Some('{') | Some(',') => ("Expecting ':' delimiter".to_owned(), pos),
                _ => ("Expecting ',' delimiter".to_owned(), pos),
            }
        }
        Some((_, ':')) => ("Expecting value".to_owned(), pos),
        _ => ("Expecting ',' delimiter".to_owned(), pos),
    }
}

fn blad_eof_listy(tekst: &str, bajt: usize, pos: usize) -> (String, usize) {
    match ostatni_znaczacy(tekst, bajt) {
        Some((_, '[')) | Some((_, ',')) => ("Expecting value".to_owned(), pos),
        _ => ("Expecting ',' delimiter".to_owned(), pos),
    }
}

fn przetlumacz_bled_json(tekst: &str, kod: &str, linia: usize, kolumna: usize) -> (String, usize) {
    let eof = kod.starts_with("EOF while parsing");
    let start_wiersza = poczatek_wiersza(tekst, linia);
    let bajt = granica_znaku(
        tekst,
        start_wiersza + if eof { kolumna } else { kolumna.saturating_sub(1) },
    );
    let pos = znak_na_bajcie(tekst, bajt);
    match kod {
        "expected value" => ("Expecting value".to_owned(), pos),
        "expected ident" => (
            "Expecting value".to_owned(),
            znak_na_bajcie(tekst, poczatek_tokenu_liter(tekst, bajt)),
        ),
        "expected `:`" => ("Expecting ':' delimiter".to_owned(), pos),
        "expected `,` or `}`" | "expected `,` or `]`" => ("Expecting ',' delimiter".to_owned(), pos),
        "trailing characters" => ("Extra data".to_owned(), pos),
        "trailing comma" => {
            let zamkniecie = tekst[bajt..].chars().next();
            let komunikat = if zamkniecie == Some('}') {
                "Illegal trailing comma before end of object"
            } else {
                "Illegal trailing comma before end of array"
            };
            let mut i = bajt;
            let mut przecinek = bajt;
            while i > 0 {
                let Some((j, c)) = poprzedni_znak(tekst, i) else {
                    break;
                };
                if c == ',' {
                    przecinek = j;
                    break;
                }
                if !matches!(c, ' ' | '\t' | '\n' | '\r') {
                    break;
                }
                i = j;
            }
            (komunikat.to_owned(), znak_na_bajcie(tekst, przecinek))
        }
        "key must be a string" | "expected `\"`" => {
            ("Expecting property name enclosed in double quotes".to_owned(), pos)
        }
        "invalid escape" => {
            let backslash = tekst[..bajt].rfind('\\');
            match backslash {
                Some(b) if tekst[b + 1..].starts_with('u') => {
                    ("Invalid \\uXXXX escape".to_owned(), znak_na_bajcie(tekst, b + 1))
                }
                Some(b) => ("Invalid \\escape".to_owned(), znak_na_bajcie(tekst, b)),
                None => ("Invalid \\escape".to_owned(), pos),
            }
        }
        "lone leading surrogate in hex escape" | "unexpected end of hex escape" | "invalid unicode code point" => {
            let backslash = tekst[..bajt].rfind('\\');
            match backslash {
                Some(b) if tekst[b + 1..].starts_with('u') => {
                    ("Invalid \\uXXXX escape".to_owned(), znak_na_bajcie(tekst, b + 1))
                }
                Some(b) => ("Invalid \\uXXXX escape".to_owned(), znak_na_bajcie(tekst, b)),
                None => ("Invalid \\uXXXX escape".to_owned(), pos),
            }
        }
        "control character (\\u0000-\\u001F) found while parsing a string" => {
            ("Invalid control character at".to_owned(), pos)
        }
        "invalid number" => {
            let (start, end) = token_liczbowy_wokol(tekst, bajt);
            blad_liczby(tekst, start, &tekst[start..end])
        }
        "EOF while parsing a value" => blad_eof_wartosci(tekst, bajt),
        "EOF while parsing an object" => blad_eof_obiektu(tekst, bajt, pos),
        "EOF while parsing a list" => blad_eof_listy(tekst, bajt, pos),
        "EOF while parsing a string" => blad_eof_stringa(tekst, bajt),
        _ => (kod.to_owned(), pos),
    }
}

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        });
    }
    jarvo_fundament::json::loads(tekst).map_err(|e| {
        let pelny = e.to_string();
        let sufiks = format!(" at line {} column {}", e.line(), e.column());
        let kod = pelny.strip_suffix(&sufiks).unwrap_or(&pelny);
        let (komunikat, pozycja) = przetlumacz_bled_json(tekst, kod, e.line(), e.column());
        Blad::Json {
            komunikat,
            dokument: tekst.to_owned(),
            pozycja,
        }
    })
}

/// MISSION.md ma raport końcowy: sekcja „## Raport końcowy” z treścią, nie pusta i nie znacznik szablonu
/// („<wklejony przy zamknięciu>”). Raport w dzienniku = właściciel go dostał (mission-ledger: najpierw wiadomość).
pub fn ma_raport(mission_md: &str) -> bool {
    let Some(naglowek) = RAPORT_NAGLOWEK_RE.find(mission_md) else {
        return false;
    };
    let reszta = &mission_md[naglowek.end()..];
    let koniec = NAGLOWEK_SEKCJI_RE.find(reszta).map_or(reszta.len(), |m| m.start());
    let tresc = system::py_strip(&reszta[..koniec]);
    !tresc.is_empty() && !(tresc.starts_with('<') && tresc.ends_with('>'))
}

fn wiersze_indeksu(index_md: &str) -> Vec<Map<String, Value>> {
    let mut rows = Vec::new();
    let mut section: Option<String> = None;
    for line in linie(index_md) {
        if let Some(reszta) = line.strip_prefix("## ") {
            section = Some(system::py_strip(reszta).to_lowercase());
            continue;
        }
        if section.as_deref() != Some("aktywne") {
            continue;
        }
        let line = system::py_strip(line);
        let Some(caps) = ROW_RE.captures(line) else {
            continue;
        };
        let id = caps
            .name("id")
            .map(|m| system::py_strip(m.as_str()).to_owned())
            .unwrap_or_default();
        let rest = caps.name("rest").map_or("", |m| m.as_str());
        let cells: Vec<&str> = rest.split('|').map(system::py_strip).collect();
        let title = cells.first().copied().unwrap_or("").to_owned();
        let status = cells.get(1).copied().unwrap_or("").to_owned();
        let cards: Vec<Value> = match cells.get(2) {
            Some(cell) => KARTY_RE
                .find_iter(cell)
                .map(|m| Value::String(m.as_str().to_owned()))
                .collect(),
            None => Vec::new(),
        };
        let mut row = Map::new();
        row.insert("id".to_owned(), Value::String(id));
        row.insert("title".to_owned(), Value::String(title));
        row.insert("status".to_owned(), Value::String(status));
        row.insert("cards".to_owned(), Value::Array(cards));
        rows.push(row);
    }
    rows
}

/// Wiersze sekcji „## Aktywne” z INDEX.md: id, tytuł, status, karty.
pub fn parse_index(index_md: &str) -> Value {
    Value::Array(wiersze_indeksu(index_md).into_iter().map(Value::Object).collect())
}

fn zdarzenie_slownik(v: &Value) -> Result<&Map<String, Value>, Blad> {
    v.as_object()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "zdarzenie musi być słownikiem"))
}

fn last_event<'a>(events: &'a [Value], kind: &str) -> Result<Option<&'a Map<String, Value>>, Blad> {
    let mut najlepszy: Option<(f64, &'a Map<String, Value>)> = None;
    for e in events {
        let m = zdarzenie_slownik(e)?;
        if m.get("kind").and_then(Value::as_str) != Some(kind) {
            continue;
        }
        let czas = wartosc_lub_zero(m.get("created_at"))?;
        match najlepszy {
            None => najlepszy = Some((czas, m)),
            Some((c, _)) if czas > c => najlepszy = Some((czas, m)),
            _ => {}
        }
    }
    Ok(najlepszy.map(|(_, m)| m))
}

/// Trzy kolejne notatki postępu z tym samym niepowodzeniem kontroli to dowód, inaczej None.
/// Kontrolę rozpoznaje po nazwie z formatu kontraktu; notatki bez formatu liczą się, gdy są identyczne.
pub fn check_loop(events: &[Value], ust: &Ustawienia) -> Result<Option<Value>, Blad> {
    let mut notatki: Vec<(f64, &Map<String, Value>, &Value)> = Vec::new();
    for e in events {
        let m = zdarzenie_slownik(e)?;
        if m.get("kind").and_then(Value::as_str) != Some("heartbeat") {
            continue;
        }
        let note = match m.get("payload") {
            Some(Value::Object(p)) => p.get("note"),
            Some(v) if prawdziwa(v) => {
                return Err(Blad::komunikat(Rodzaj::ZlyTyp, "payload zdarzenia musi być słownikiem"));
            }
            _ => None,
        };
        let Some(note) = note else {
            continue;
        };
        if !prawdziwa(note) {
            continue;
        }
        let czas = wartosc_lub_zero(m.get("created_at"))?;
        notatki.push((czas, m, note));
    }
    notatki.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    if notatki.len() < ust.check_loop_rounds {
        return Ok(None);
    }
    let start = notatki.len() - ust.check_loop_rounds;
    let notatki = &notatki[start..];
    let mut klucze = HashSet::new();
    let mut check = String::new();
    let mut error = String::new();
    for (_, _, note) in notatki {
        let surowy = tekst_pythona(note);
        let text = system::py_split(&surowy).collect::<Vec<_>>().join(" ");
        if let Some(caps) = KONTROLA_RE.captures(&text) {
            let nazwa = caps.name("nazwa").map_or("", |m| m.as_str());
            let blad = caps.name("blad").map_or("", |m| m.as_str());
            check = nazwa.to_owned();
            error = if blad.is_empty() { text.clone() } else { blad.to_owned() };
            klucze.insert(check.to_lowercase());
        } else {
            check = skroc_znaki(&text, 80);
            error = text.clone();
            klucze.insert(text.to_lowercase());
        }
    }
    if klucze.len() != 1 {
        return Ok(None);
    }
    let mut times = Vec::new();
    for (_, m, _) in notatki {
        let czas = wartosc_lub_zero(m.get("created_at"))?;
        times.push(Value::Number(int_z_float(czas).into()));
    }
    let mut wynik = Map::new();
    wynik.insert("check".to_owned(), Value::String(check));
    wynik.insert("times".to_owned(), Value::Array(times));
    wynik.insert("error".to_owned(), Value::String(skroc_znaki(&error, 300)));
    Ok(Some(Value::Object(wynik)))
}

fn dodaj_anomalie(
    out: &mut Vec<Value>,
    key: String,
    severity: Value,
    kind: &str,
    message: String,
    extra: &[(&str, Value)],
) {
    let mut m = Map::new();
    m.insert("key".to_owned(), Value::String(key));
    m.insert("severity".to_owned(), severity);
    m.insert("kind".to_owned(), Value::String(kind.to_owned()));
    m.insert("message".to_owned(), Value::String(message));
    for (k, v) in extra {
        m.insert((*k).to_owned(), v.clone());
    }
    out.push(Value::Object(m));
}

fn status_zadania(m: &Map<String, Value>) -> Option<&str> {
    m.get("status").and_then(Value::as_str)
}

/// Zwraca listę anomalii: {key, severity, kind, task_id?, mission?, message}.
pub fn analyze(data: &Value, now: f64, ust: &Ustawienia) -> Result<Value, Blad> {
    let data_map = jako_map(data, "dane patrolu")?;
    let puste_listy: Vec<Value> = Vec::new();
    let tasks_arr: &[Value] = match data_map.get("tasks") {
        Some(v) => jako_lista(v, "tasks")?,
        None => &puste_listy,
    };
    let puste_events = Map::new();
    let events_map = match data_map.get("events") {
        Some(v) => jako_map(v, "events")?,
        None => &puste_events,
    };
    let mut tasks: Map<String, Value> = Map::new();
    for t in tasks_arr {
        let tm = jako_map(t, "zadanie")?;
        let id = match tm.get("id") {
            Some(Value::String(s)) => s.clone(),
            Some(v) => tekst_pythona(v),
            None => return Err(Blad::komunikat(Rodzaj::BrakKlucza, "id")),
        };
        tasks.insert(id, t.clone());
    }
    let mut out: Vec<Value> = Vec::new();
    for (tid, t) in tasks.iter() {
        let tm = jako_map(t, "zadanie")?;
        let status = status_zadania(tm);
        let title = tekst_pola(tm, "title", "");
        let who = match tm.get("assignee") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => "?".to_owned(),
        };
        let evs: &[Value] = match events_map.get(tid) {
            Some(v) => jako_lista(v, "events zadania")?,
            None => &[],
        };
        match status {
            Some("blocked") => {
                let ev = last_event(evs, "blocked")?;
                let puste_payload = Map::new();
                let payload = match ev.and_then(|m| m.get("payload")) {
                    Some(v) if prawdziwa(v) => match v {
                        Value::Object(p) => p,
                        _ => {
                            return Err(Blad::komunikat(Rodzaj::ZlyTyp, "payload zdarzenia musi być słownikiem"));
                        }
                    },
                    _ => &puste_payload,
                };
                let since = match pierwsza_prawdziwa(ev.and_then(|m| m.get("created_at")))? {
                    Some(v) => v,
                    None => match pierwsza_prawdziwa(tm.get("created_at"))? {
                        Some(v) => v,
                        None => now,
                    },
                };
                let reason = prawdziwe_pole(payload, "reason").unwrap_or_else(|| "brak".to_owned());
                let block_kind = payload.get("kind").cloned().unwrap_or(Value::Null);
                let since_min = int_z_float((now - since) / 60.0);
                let key = format!("blocked:{tid}:{}", int_z_float(since));
                let message = format!("Zablokowana: „{title}” ({who}), powód: {reason}");
                dodaj_anomalie(
                    &mut out,
                    key,
                    Value::String("high".to_owned()),
                    "blocked",
                    message,
                    &[
                        ("task_id", Value::String(tid.clone())),
                        ("block_kind", block_kind),
                        ("since_min", Value::Number(since_min.into())),
                    ],
                );
            }
            Some("triage") => {
                let key = format!("triage:{tid}");
                let message = format!("W triage (pętla blokad albo brak specyfikacji): „{title}” ({who})");
                dodaj_anomalie(
                    &mut out,
                    key,
                    Value::String("high".to_owned()),
                    "triage",
                    message,
                    &[("task_id", Value::String(tid.clone()))],
                );
            }
            Some("ready") => {
                let mut last: Option<f64> = None;
                for e in evs {
                    let em = zdarzenie_slownik(e)?;
                    let c = wartosc_lub_zero(em.get("created_at"))?;
                    last = Some(match last {
                        Some(x) if x >= c => x,
                        _ => c,
                    });
                }
                let tc = wartosc_lub_zero(tm.get("created_at"))?;
                let last = match last {
                    Some(x) if x >= tc => x,
                    _ => tc,
                };
                let last = if last == 0.0 { now } else { last };
                let age = (now - last) / 60.0;
                if age > ust.ready_stale_min as f64 {
                    let key = format!("ready:{tid}");
                    let message = format!(
                        "Gotowa od {} min i nikt jej nie podjął: „{title}” ({who}). Dispatcher/gateway działa?",
                        int_z_float(age)
                    );
                    dodaj_anomalie(
                        &mut out,
                        key,
                        Value::String("medium".to_owned()),
                        "ready_stale",
                        message,
                        &[("task_id", Value::String(tid.clone()))],
                    );
                }
            }
            Some("review") => {
                let ev = last_event(evs, "review_requested")?;
                let since = match pierwsza_prawdziwa(ev.and_then(|m| m.get("created_at")))? {
                    Some(v) => v,
                    None => match pierwsza_prawdziwa(tm.get("started_at"))? {
                        Some(v) => v,
                        None => match pierwsza_prawdziwa(tm.get("created_at"))? {
                            Some(v) => v,
                            None => now,
                        },
                    },
                };
                let age = (now - since) / 60.0;
                if age > ust.review_stale_min as f64 {
                    let key = format!("review:{tid}:{}", int_z_float(since));
                    let message = format!("Recenzja czeka {} min: „{title}” ({who})", int_z_float(age));
                    dodaj_anomalie(
                        &mut out,
                        key,
                        Value::String("medium".to_owned()),
                        "review_stale",
                        message,
                        &[("task_id", Value::String(tid.clone()))],
                    );
                }
            }
            Some("running") => {
                let started = match pierwsza_prawdziwa(tm.get("started_at"))? {
                    Some(v) => v,
                    None => match pierwsza_prawdziwa(tm.get("created_at"))? {
                        Some(v) => v,
                        None => now,
                    },
                };
                let limit_seconds = match pierwsza_prawdziwa(tm.get("max_runtime_seconds"))? {
                    Some(v) => v,
                    None => (ust.running_stale_min * 60) as f64,
                };
                let limit = limit_seconds / 60.0;
                let age = (now - started) / 60.0;
                if age > limit.max(ust.running_stale_min as f64) {
                    let key = format!("running:{tid}:{}", int_z_float(started));
                    let message = format!(
                        "Pracuje od {} min (limit {}): „{title}” ({who})",
                        int_z_float(age),
                        int_z_float(limit)
                    );
                    dodaj_anomalie(
                        &mut out,
                        key,
                        Value::String("medium".to_owned()),
                        "running_long",
                        message,
                        &[("task_id", Value::String(tid.clone()))],
                    );
                }
                if age > ust.check_loop_min as f64
                    && let Some(loop_val) = check_loop(evs, ust)?
                {
                    let lm = jako_map(&loop_val, "check_loop")?;
                    let check = lm.get("check").and_then(Value::as_str).unwrap_or("").to_owned();
                    let times = lm.get("times").and_then(Value::as_array).cloned().unwrap_or_default();
                    let error = lm.get("error").and_then(Value::as_str).unwrap_or("").to_owned();
                    let godziny = times
                        .iter()
                        .map(|t| format_godzina(t.as_f64().unwrap_or(0.0)))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let ostatni = times.last().and_then(Value::as_i64).unwrap_or(0);
                    let key = format!("check_loop:{tid}:{ostatni}");
                    let message = format!(
                        "Ta sama kontrola nie przechodzi {} razy z rzędu: „{title}” ({who}); kontrola: {check}; \
                         notatki: {godziny}; ostatni błąd: {error}",
                        ust.check_loop_rounds
                    );
                    dodaj_anomalie(
                        &mut out,
                        key,
                        Value::String("high".to_owned()),
                        "check_loop",
                        message,
                        &[
                            ("task_id", Value::String(tid.clone())),
                            ("check", Value::String(check)),
                            ("times", Value::Array(times)),
                            ("error", Value::String(error)),
                        ],
                    );
                }
            }
            _ => {}
        }
    }
    let puste_diag: Vec<Value> = Vec::new();
    let diagnostics: &[Value] = match data_map.get("diagnostics") {
        Some(v) => jako_lista(v, "diagnostics")?,
        None => &puste_diag,
    };
    for d in diagnostics {
        let dm = jako_map(d, "diagnostyka")?;
        let msg = match prawdziwe_pole(dm, "message") {
            Some(v) => v,
            None => match prawdziwe_pole(dm, "summary") {
                Some(v) => v,
                None => skroc_znaki(&dumps(d, false, false, None), 200),
            },
        };
        let task_id = dm.get("task_id").cloned().unwrap_or(Value::Null);
        let code = match prawdziwe_pole(dm, "code") {
            Some(v) => v,
            None => skroc_znaki(&msg, 40),
        };
        let key = format!("diag:{}:{}", tekst_pythona(&task_id), code);
        let severity = dm
            .get("severity")
            .cloned()
            .unwrap_or_else(|| Value::String("warning".to_owned()));
        let message = format!("Diagnostyka Hermesa: {msg}");
        dodaj_anomalie(&mut out, key, severity, "diagnostic", message, &[("task_id", task_id)]);
    }
    if let Some(v) = data_map.get("index_brak")
        && prawdziwa(v)
    {
        let message = format!(
            "Brak dziennika misji {}: patrol nie widzi misji. Odtwórz go z szablonu skilla mission-ledger \
             (references/INDEX.template.md).",
            tekst_pythona(v)
        );
        dodaj_anomalie(
            &mut out,
            "mission_index_missing".to_owned(),
            Value::String("medium".to_owned()),
            "mission_index_missing",
            message,
            &[],
        );
    }
    let puste_raporty: Vec<Value> = Vec::new();
    let raporty: &[Value] = match data_map.get("raporty") {
        Some(v) => jako_lista(v, "raporty")?,
        None => &puste_raporty,
    };
    let raporty_set: HashSet<String> = raporty.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect();
    let index = match data_map.get("index") {
        Some(Value::String(s)) => s.as_str(),
        Some(Value::Null) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "'NoneType' object has no attribute 'splitlines'",
            ));
        }
        Some(_) => return Err(Blad::komunikat(Rodzaj::ZlyTyp, "index musi być napisem")),
        None => "",
    };
    for m in wiersze_indeksu(index) {
        let id = m.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
        let title = m.get("title").and_then(Value::as_str).unwrap_or("").to_owned();
        let status = m.get("status").and_then(Value::as_str).unwrap_or("").to_owned();
        let cards: Vec<String> = m
            .get("cards")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        if cards.is_empty() {
            continue;
        }
        let missing: Vec<String> = cards
            .iter()
            .filter(|c| !tasks.contains_key(c.as_str()))
            .cloned()
            .collect();
        let statuses: Vec<Option<&str>> = cards
            .iter()
            .filter_map(|c| tasks.get(c.as_str()))
            .map(|t| t.as_object().and_then(status_zadania))
            .collect();
        let poinformowany = raporty_set.contains(&id) || status.to_lowercase().starts_with("czeka na");
        if !statuses.is_empty()
            && statuses.iter().all(|s| matches!(s, Some("done") | Some("archived")))
            && missing.is_empty()
            && !poinformowany
        {
            let key = format!("mission_done:{id}");
            let message = format!("Misja {id} („{title}”): wszystkie karty zakończone, brak raportu końcowego.");
            dodaj_anomalie(
                &mut out,
                key,
                Value::String("high".to_owned()),
                "mission_ready",
                message,
                &[("mission", Value::String(id.clone()))],
            );
        }
        if !missing.is_empty() {
            let key = format!("mission_missing:{id}:{}", missing.join(","));
            let message = format!(
                "Misja {id}: w INDEX są karty, których nie ma na tablicy: {}",
                missing.join(", ")
            );
            dodaj_anomalie(
                &mut out,
                key,
                Value::String("low".to_owned()),
                "mission_inconsistent",
                message,
                &[("mission", Value::String(id))],
            );
        }
    }
    Ok(Value::Array(out))
}

/// Nowe anomalie: te, których nie było w stanie albo minęło okno ponownego alertu.
pub fn select_new(anomalies: &[Value], state: &Value, now: f64, ust: &Ustawienia) -> Result<Value, Blad> {
    let state_map = jako_map(state, "stan")?;
    let mut fresh = Vec::new();
    for a in anomalies {
        let am = jako_map(a, "anomalia")?;
        let key = am
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "key"))?;
        let swieza = match state_map.get(key) {
            None | Some(Value::Null) => true,
            Some(v) => {
                let last = float_json(v)?;
                (now - last) > ust.realert_hours * 3600.0
            }
        };
        if swieza {
            fresh.push(a.clone());
        }
    }
    Ok(Value::Array(fresh))
}

/// Stan po patrolu: zapamiętane klucze żywych anomalii i czas zgłoszenia nowych; rozwiązane znikają.
pub fn update_state(state: &Value, reported: &[Value], anomalies: &[Value], now: f64) -> Result<Value, Blad> {
    let state_map = jako_map(state, "stan")?;
    let mut live = HashSet::new();
    for a in anomalies {
        let am = jako_map(a, "anomalia")?;
        let key = am
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "key"))?;
        live.insert(key.to_owned());
    }
    let mut nowy = Map::new();
    for (k, v) in state_map {
        if live.contains(k) {
            nowy.insert(k.clone(), v.clone());
        }
    }
    let now_val = Number::from_f64(now).map(Value::Number).unwrap_or(Value::Null);
    for a in reported {
        let am = jako_map(a, "anomalia")?;
        let key = am
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "key"))?;
        nowy.insert(key.to_owned(), now_val.clone());
    }
    Ok(Value::Object(nowy))
}

/// Czytelny raport anomalii posortowanych według wagi (stabilnie w obrębie wagi).
pub fn render(anomalies: &[Value]) -> Result<String, Blad> {
    let mut posortowane: Vec<&Value> = anomalies.iter().collect();
    posortowane.sort_by_key(|a| {
        let severity = a.as_object().and_then(|m| m.get("severity")).and_then(Value::as_str);
        match severity {
            Some("critical") => 0,
            Some("high") | Some("error") => 1,
            Some("medium") | Some("warning") => 2,
            Some("low") => 3,
            _ => 9,
        }
    });
    let mut linie = vec![format!("PATROL FLOTY: {} sygnałów wymaga uwagi", anomalies.len())];
    for a in posortowane {
        let m = jako_map(a, "anomalia")?;
        let severity = m
            .get("severity")
            .map(tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        let message = m.get("message").map(tekst_pythona).unwrap_or_default();
        linie.push(format!("- [{severity}] {message}"));
    }
    Ok(linie.join("\n"))
}

/// Błąd wywołania `hermes`: zwykły błąd rdzenia albo przekroczenie limitu czasu (`subprocess.TimeoutExpired`).
#[derive(Debug)]
pub enum BladHermesa {
    Blad(Blad),
    Timeout { argv: Vec<OsString>, timeout: u64 },
}

impl From<Blad> for BladHermesa {
    fn from(blad: Blad) -> Self {
        BladHermesa::Blad(blad)
    }
}

impl fmt::Display for BladHermesa {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BladHermesa::Blad(blad) => fmt::Display::fmt(blad, f),
            BladHermesa::Timeout { argv, timeout } => {
                let lista = argv
                    .iter()
                    .map(|a| system::repr_napisu(a.to_string_lossy().as_ref()))
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(f, "Command '[{lista}]' timed out after {timeout} seconds")
            }
        }
    }
}

fn przerwane(blad: &Blad) -> bool {
    blad.zrodlo_systemu()
        .is_some_and(|e| e.kind() == io::ErrorKind::Interrupted)
}

fn przerwane_hermesa(blad: &BladHermesa) -> bool {
    matches!(blad, BladHermesa::Blad(b) if przerwane(b))
}

fn uruchom_hermes(
    hermes_bin: &OsStr,
    args: &[&str],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, BladHermesa> {
    let mut cmd = Command::new(hermes_bin);
    cmd.args(args);
    let wynik = proces::wynik::<io::Error>(
        &mut cmd,
        Duration::from_secs(CZAS_HERMESA),
        false,
        None,
        przerwanie,
        &mut proces::spij,
    );
    let wyjscie = match wynik {
        Err(e) => return Err(BladHermesa::Blad(Blad::bez_sciezki(e))),
        Ok(Err(e)) => return Err(BladHermesa::Blad(Blad::systemu(e, Path::new(hermes_bin)))),
        Ok(Ok(None)) => {
            let mut argv = Vec::with_capacity(args.len() + 1);
            argv.push(hermes_bin.to_os_string());
            argv.extend(args.iter().map(|a| OsString::from(*a)));
            return Err(BladHermesa::Timeout {
                argv,
                timeout: CZAS_HERMESA,
            });
        }
        Ok(Ok(Some(out))) => out,
    };
    let kod = proces::kod(wyjscie.status);
    if kod != 0 {
        let stderr = proces::tekst(&wyjscie.stderr);
        let skrocony = skroc_znaki(system::py_strip(&stderr), 300);
        return Err(BladHermesa::Blad(Blad::komunikat(
            Rodzaj::BrakDomu,
            format!("hermes {} → {kod}: {skrocony}", args.join(" ")),
        )));
    }
    Ok(proces::tekst(&wyjscie.stdout))
}

fn hermes_json(
    hermes_bin: &OsStr,
    args: &[&str],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladHermesa> {
    let tekst = uruchom_hermes(hermes_bin, args, przerwanie)?;
    let tekst = if tekst.is_empty() { "[]" } else { tekst.as_str() };
    parsuj_json(tekst).map_err(BladHermesa::Blad)
}

/// Dane na żywo z `hermes kanban list/show/diagnostics` i dziennika misji.
pub fn load_live(
    misje: &Path,
    hermes_bin: &OsStr,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladHermesa> {
    let tasks_val = hermes_json(hermes_bin, &["kanban", "list", "--json"], przerwanie)?;
    let tasks = jako_lista(&tasks_val, "tasks")?;
    let mut events = Map::new();
    for t in tasks {
        let tm = jako_map(t, "zadanie")?;
        let status = status_zadania(tm);
        if !matches!(status, Some("blocked" | "review" | "running" | "triage" | "ready")) {
            continue;
        }
        let id_val = tm
            .get("id")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?;
        let id = match &id_val {
            Value::String(s) => s.clone(),
            v => tekst_pythona(v),
        };
        let show = uruchom_hermes(hermes_bin, &["kanban", "show", &id, "--json"], przerwanie)?;
        let show_val = parsuj_json(&show).map_err(BladHermesa::Blad)?;
        let sm = jako_map(&show_val, "show")?;
        let ev = sm.get("events").cloned().unwrap_or_else(|| Value::Array(Vec::new()));
        events.insert(id, ev);
    }
    let diag_raw = match hermes_json(
        hermes_bin,
        &["kanban", "diagnostics", "--json", "--severity", "warning"],
        przerwanie,
    ) {
        Ok(v) => v,
        Err(b) if przerwane_hermesa(&b) => return Err(b),
        Err(b) => {
            let mut d = Map::new();
            d.insert("severity".to_owned(), Value::String("warning".to_owned()));
            d.insert("message".to_owned(), Value::String(format!("diagnostics failed: {b}")));
            let mut blok = Map::new();
            blok.insert("task_id".to_owned(), Value::Null);
            blok.insert("diagnostics".to_owned(), Value::Array(vec![Value::Object(d)]));
            Value::Array(vec![Value::Object(blok)])
        }
    };
    let mut diagnostics = Vec::new();
    let bloki: Vec<&Value> = match &diag_raw {
        Value::Array(a) => a.iter().collect(),
        inne => vec![inne],
    };
    for blok in bloki {
        let bm = jako_map(blok, "diagnostyka")?;
        let lista_d: &[Value] = match bm.get("diagnostics") {
            Some(v) if prawdziwa(v) => jako_lista(v, "diagnostics")?,
            _ => &[],
        };
        let task_id_bloku = bm.get("task_id").cloned().unwrap_or(Value::Null);
        for d in lista_d {
            let dm = jako_map(d, "diagnostyka")?;
            let mut kopia = dm.clone();
            if !kopia.contains_key("task_id") {
                kopia.insert("task_id".to_owned(), task_id_bloku.clone());
            }
            diagnostics.push(Value::Object(kopia));
        }
    }
    let index_file = zlacz(misje, "INDEX.md");
    let ma_indeks = index_file.exists();
    let index = if ma_indeks {
        przenosne::czytaj_tekst(&index_file, Kodowanie::Utf8, 10).map_err(BladHermesa::Blad)?
    } else {
        String::new()
    };
    let mut raporty = Vec::new();
    for m in wiersze_indeksu(&index) {
        let id = m.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
        let dziennik = zlacz_wiele(misje, &[id.as_str(), "MISSION.md"]);
        match przenosne::czytaj_tekst(&dziennik, Kodowanie::Utf8, 10) {
            Ok(tekst) => {
                if ma_raport(&tekst) {
                    raporty.push(Value::String(id));
                }
            }
            Err(Blad::System { .. } | Blad::Utf8 { .. }) => {}
            Err(b) => return Err(BladHermesa::Blad(b)),
        }
    }
    let mut wynik = Map::new();
    wynik.insert("tasks".to_owned(), tasks_val);
    wynik.insert("events".to_owned(), Value::Object(events));
    wynik.insert("diagnostics".to_owned(), Value::Array(diagnostics));
    wynik.insert("index".to_owned(), Value::String(index));
    wynik.insert("raporty".to_owned(), Value::Array(raporty));
    if !ma_indeks {
        wynik.insert("index_brak".to_owned(), Value::String(as_posix(&index_file)));
    }
    Ok(Value::Object(wynik))
}

#[cfg(unix)]
fn format_godzina(t: f64) -> String {
    // SAFETY: wskaźnik na czas i lokalną strukturę tm są poprawne, localtime_r nie współdzieli stanu.
    unsafe {
        let czas = t as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&czas, &mut tm).is_null() {
            return String::new();
        }
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    }
}

#[cfg(windows)]
fn format_godzina(t: f64) -> String {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    use windows_sys::Win32::System::Time::FileTimeToSystemTime;
    let sekundy = t as i128;
    let ticks = (sekundy + 11_644_473_600i128) * 10_000_000i128;
    let ticks = ticks as u64;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    // SAFETY: zerowa struktura FILETIME jest poprawna przed wypełnieniem.
    let mut lokalny: FILETIME = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźniki na poprawne struktury FILETIME.
    if unsafe { FileTimeToLocalFileTime(&ft, &mut lokalny) } == 0 {
        return String::new();
    }
    // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem.
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźnik na lokalny FILETIME i lokalną strukturę SYSTEMTIME.
    if unsafe { FileTimeToSystemTime(&lokalny, &mut st) } == 0 {
        return String::new();
    }
    format!("{:02}:{:02}", st.wHour, st.wMinute)
}

#[cfg(not(any(unix, windows)))]
fn format_godzina(t: f64) -> String {
    let sekundy = t as i64;
    let godzina = sekundy.div_euclid(3600).rem_euclid(24);
    let minuta = sekundy.div_euclid(60).rem_euclid(60);
    format!("{godzina:02}:{minuta:02}")
}

fn teraz_zegara() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn zapisz_plik(p: &Path, tekst: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    sprawdz_przerwanie(przerwanie)?;
    let p = system::pathlib(p.as_os_str());
    let katalog = rodzic_pathlib(&p);
    fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
    sprawdz_przerwanie(przerwanie)?;
    #[cfg(windows)]
    let tekst = tekst.replace('\n', "\r\n");
    #[cfg(not(windows))]
    let tekst = tekst.to_owned();
    let mut plik = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&p)
        .map_err(|e| Blad::systemu(e, &p))?;
    plik.write_all(tekst.as_bytes()).map_err(|e| Blad::systemu(e, &p))?;
    sprawdz_przerwanie(przerwanie)?;
    Ok(())
}

/// Wynik `main`: zwykłe wyjście z kodem, pomoc CLI (`SystemExit(0)`) albo błąd argumentów (`SystemExit(2)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikCli {
    Zakonczony { kod: i32, wyjscie: String },
    Pomoc { tekst: String },
    Blad { tekst: String },
}

const UZYCIE: &str = "[-h] [--fixture FIXTURE] [--now NOW] [--state STATE]";

fn tekst_pomocy(prog: &str) -> String {
    format!(
        "usage: {prog} {UZYCIE}\n\noptions:\n  -h, --help         show this help message and exit\n  \
         --fixture FIXTURE  JSON z tasks/events/diagnostics/index (testy)\n  --now NOW\n  --state STATE\n"
    )
}

fn tekst_bledu(prog: &str, komunikat: &str) -> String {
    format!("usage: {prog} {UZYCIE}\n{prog}: error: {komunikat}\n")
}

fn liczba_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    if reszta.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    let mut czesci = reszta.split('.');
    match (czesci.next(), czesci.next(), czesci.next()) {
        (Some(a), Some(b), None) => {
            !b.is_empty() && a.bytes().all(|x| x.is_ascii_digit()) && b.bytes().all(|x| x.is_ascii_digit())
        }
        _ => false,
    }
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.len() > 1 && s.starts_with('-') && !liczba_ujemna(s)
}

struct Opcje {
    fixture: Option<String>,
    now: Option<f64>,
    state: String,
}

enum WynikParsowania {
    Uruchom(Opcje),
    Pomoc,
    Blad(String),
}

fn parsuj_argumenty(argv: &[String], state_domyslny: &str) -> WynikParsowania {
    let mut fixture = None;
    let mut now = None;
    let mut state = state_domyslny.to_owned();
    let mut nieznane: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--" {
            nieznane.push(arg.clone());
            nieznane.extend(argv[i + 1..].iter().cloned());
            break;
        }
        if let Some(dlugi) = arg.strip_prefix("--") {
            let (nazwa, wartosc) = match dlugi.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (dlugi, None),
            };
            const OPCJE: [&str; 4] = ["help", "fixture", "now", "state"];
            let pasujace: Vec<&str> = OPCJE.iter().copied().filter(|o| o.starts_with(nazwa)).collect();
            let opcja = if pasujace.len() == 1 {
                Some(pasujace[0])
            } else if pasujace.len() > 1 {
                let mozliwe = pasujace.iter().map(|o| format!("--{o}")).collect::<Vec<_>>().join(", ");
                return WynikParsowania::Blad(format!("ambiguous option: {arg} could match {mozliwe}"));
            } else {
                None
            };
            match opcja {
                None => nieznane.push(arg.clone()),
                Some("help") => {
                    if let Some(v) = wartosc {
                        return WynikParsowania::Blad(format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(v)
                        ));
                    }
                    return WynikParsowania::Pomoc;
                }
                Some(nazwa_opt) => {
                    let wartosc = match wartosc {
                        Some(v) => v.to_owned(),
                        None => match argv.get(i + 1) {
                            Some(n) if !wyglada_na_opcje(n) => {
                                i += 1;
                                n.clone()
                            }
                            _ => {
                                return WynikParsowania::Blad(format!("argument --{nazwa_opt}: expected one argument"));
                            }
                        },
                    };
                    match nazwa_opt {
                        "fixture" => fixture = Some(wartosc),
                        "state" => state = wartosc,
                        "now" => match parsuj::<f64>(&wartosc) {
                            Some(v) => now = Some(v),
                            None => {
                                return WynikParsowania::Blad(format!(
                                    "argument --now: invalid float value: {}",
                                    system::repr_napisu(&wartosc)
                                ));
                            }
                        },
                        _ => unreachable!(),
                    }
                }
            }
        } else if arg.starts_with("-h") && !arg.starts_with("-h=") {
            return WynikParsowania::Pomoc;
        } else if let Some(v) = arg.strip_prefix("-h=") {
            return WynikParsowania::Blad(format!(
                "argument -h/--help: ignored explicit argument {}",
                system::repr_napisu(v)
            ));
        } else {
            nieznane.push(arg.clone());
        }
        i += 1;
    }
    if !nieznane.is_empty() {
        return WynikParsowania::Blad(format!("unrecognized arguments: {}", nieznane.join(" ")));
    }
    WynikParsowania::Uruchom(Opcje { fixture, now, state })
}

fn wczytaj_fixture(plik: &str) -> Result<Value, Blad> {
    let p = system::pathlib(OsStr::new(plik));
    let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?;
    parsuj_json(&tekst)
}

fn wynik_bledu(blad: &impl fmt::Display) -> WynikCli {
    let tekst = blad.to_string();
    let mut kontekst = Map::new();
    kontekst.insert("patrol_error".to_owned(), Value::String(skroc_znaki(&tekst, 500)));
    let mut verdict = Map::new();
    verdict.insert("wakeAgent".to_owned(), Value::Bool(true));
    verdict.insert("context".to_owned(), Value::Object(kontekst));
    let wyjscie = format!(
        "PATROL: błąd odczytu tablicy: {tekst}\n{}\n",
        dumps(&Value::Object(verdict), true, false, None)
    );
    WynikCli::Zakonczony { kod: 0, wyjscie }
}

/// Logika `main` modułu: argparse, odczyt tablicy, analiza, stan i raport dla schedulera.
pub fn main_cli(
    argv: &[String],
    argv0: &str,
    state_domyslny: &Path,
    misje: &Path,
    hermes_bin: &OsStr,
    ust: &Ustawienia,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikCli, Blad> {
    let prog = system::basename(OsStr::new(argv0)).to_string_lossy().into_owned();
    let dom = state_domyslny.to_string_lossy();
    let a = match parsuj_argumenty(argv, &dom) {
        WynikParsowania::Pomoc => {
            return Ok(WynikCli::Pomoc {
                tekst: tekst_pomocy(&prog),
            });
        }
        WynikParsowania::Blad(k) => {
            return Ok(WynikCli::Blad {
                tekst: tekst_bledu(&prog, &k),
            });
        }
        WynikParsowania::Uruchom(a) => a,
    };
    sprawdz_przerwanie(przerwanie)?;
    let now = match a.now {
        Some(v) if v != 0.0 => v,
        _ => teraz_zegara(),
    };
    let fixture = a.fixture.as_deref().filter(|s| !s.is_empty());
    let data = match fixture {
        Some(plik) => match wczytaj_fixture(plik) {
            Ok(v) => v,
            Err(b) => {
                sprawdz_przerwanie(przerwanie)?;
                return Ok(wynik_bledu(&b));
            }
        },
        None => match load_live(misje, hermes_bin, przerwanie) {
            Ok(v) => v,
            Err(b) => {
                sprawdz_przerwanie(przerwanie)?;
                return Ok(wynik_bledu(&b));
            }
        },
    };
    let state_path = system::pathlib(OsStr::new(&a.state));
    let state = if state_path.exists() {
        match przenosne::czytaj_tekst(&state_path, Kodowanie::Utf8, 10).and_then(|t| parsuj_json(&t)) {
            Ok(v) => v,
            Err(_) => Value::Object(Map::new()),
        }
    } else {
        Value::Object(Map::new())
    };
    let anomalies_val = analyze(&data, now, ust)?;
    let anomalies = anomalies_val.as_array().map(Vec::as_slice).unwrap_or(&[]);
    let fresh_val = select_new(anomalies, &state, now, ust)?;
    let fresh = fresh_val.as_array().map(Vec::as_slice).unwrap_or(&[]);
    let nowy_stan = update_state(&state, fresh, anomalies, now)?;
    sprawdz_przerwanie(przerwanie)?;
    let stan_tekst = dumps(&nowy_stan, true, false, Some(1));
    zapisz_plik(&state_path, &stan_tekst, przerwanie)?;
    if fresh.is_empty() {
        let mut verdict = Map::new();
        verdict.insert("wakeAgent".to_owned(), Value::Bool(false));
        return Ok(WynikCli::Zakonczony {
            kod: 0,
            wyjscie: format!("{}\n", dumps(&Value::Object(verdict), true, false, None)),
        });
    }
    let render_tekst = render(fresh)?;
    let mut kontekst = Map::new();
    kontekst.insert("anomalies".to_owned(), Value::Array(fresh.to_vec()));
    let mut verdict = Map::new();
    verdict.insert("wakeAgent".to_owned(), Value::Bool(true));
    verdict.insert("context".to_owned(), Value::Object(kontekst));
    let wyjscie = format!(
        "{render_tekst}\n{}\n",
        dumps(&Value::Object(verdict), false, false, None)
    );
    Ok(WynikCli::Zakonczony { kod: 0, wyjscie })
}

#[cfg(test)]
mod testy {
    use std::ffi::OsString;
    use std::io;
    use std::sync::atomic::{AtomicU32, Ordering};

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    static LICZNIK: AtomicU32 = AtomicU32::new(0);

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    fn args(lista: &[&str]) -> Vec<String> {
        lista.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn ustawienia_z_otoczenia_i_bledy() {
        let dom = Ustawienia::default();
        assert_eq!(dom.ready_stale_min, 20);
        assert_eq!(dom.review_stale_min, 60);
        assert_eq!(dom.running_stale_min, 240);
        assert_eq!(dom.realert_hours, 12.0);
        assert_eq!(dom.check_loop_min, 5);
        assert_eq!(dom.check_loop_rounds, 3);
        let ust = ustawienia(
            Some(OsStr::new(" 30 ")),
            Some(OsStr::new("70")),
            Some(OsStr::new("300")),
            Some(OsStr::new("0.5")),
            Some(OsStr::new("10")),
        )
        .unwrap();
        assert_eq!(ust.ready_stale_min, 30);
        assert_eq!(ust.review_stale_min, 70);
        assert_eq!(ust.running_stale_min, 300);
        assert_eq!(ust.realert_hours, 0.5);
        assert_eq!(ust.check_loop_min, 10);
        assert_eq!(ust.check_loop_rounds, 3);
        let blad = ustawienia(Some(OsStr::new("abc")), None, None, None, None).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
        assert!(ustawienia(Some(OsStr::new("")), None, None, None, None).is_err());
        assert!(ustawienia(None, None, None, Some(OsStr::new("x")), None).is_err());
    }

    #[test]
    fn ma_raport_granice() {
        assert!(!ma_raport("# M\n\n## Raport końcowy\n<wklejony przy zamknięciu>\n"));
        assert!(!ma_raport("# M\n\n## Raport końcowy\n\n## Artefakty\n- x\n"));
        assert!(ma_raport("# M\n\n## Raport końcowy\n✅ Gotowe.\n\n## Inne\n"));
        assert!(ma_raport("## Raport końcowy\nTreść bez końcowego nagłówka"));
        assert!(!ma_raport("## Raport końcowy"));
        assert!(!ma_raport("## Raport końcowy\r\nTreść\r\n"));
        assert!(ma_raport("## Raport końcowy \t\nA\nB"));
        assert!(!ma_raport("## Raport końcowy\n## Następna sekcja\nTreść\n"));
    }

    #[test]
    fn parse_index_sekcje_i_braki_kolumn() {
        let tekst = "# Misje\n\n## AKTYWNE\n| M-1 | Tytuł | w toku | t_aa01, t_zz |\n\
                     | Z-2 | Bez kart |\n| M-3 | x | y | t_dead |\n\n## Zamknięte\n\
                     | M-4 | Stara | zamknięta | t_bb01 |\n";
        let rows = parse_index(tekst);
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["id"], "M-1");
        assert_eq!(rows[0]["cards"], json!(["t_aa01"]));
        assert_eq!(rows[1]["status"], "");
        assert_eq!(rows[1]["cards"], json!([]));
        assert_eq!(rows[2]["cards"], json!(["t_dead"]));
        let klucze: Vec<&String> = rows[0].as_object().unwrap().keys().collect();
        assert_eq!(klucze, vec!["id", "title", "status", "cards"]);
    }

    #[test]
    fn check_loop_sortowanie_i_granice() {
        let ust = Ustawienia::default();
        let notes = vec![
            json!({"kind": "heartbeat", "created_at": 30, "payload": {"note": "KONTROLA Build: NIE \u{2014} błąd 3"}}),
            json!({"kind": "heartbeat", "created_at": 10, "payload": {"note": "KONTROLA build: NIE \u{2013} błąd 1"}}),
            json!({"kind": "heartbeat", "created_at": 20, "payload": {"note": "KONTROLA BUILD: NIE - błąd 2"}}),
        ];
        let wynik = check_loop(&notes, &ust).unwrap().unwrap();
        assert_eq!(wynik["check"], "Build");
        assert_eq!(wynik["times"], json!([10, 20, 30]));
        assert_eq!(wynik["error"], "błąd 3");
        let klucze: Vec<&String> = wynik.as_object().unwrap().keys().collect();
        assert_eq!(klucze, vec!["check", "times", "error"]);
        assert!(check_loop(&notes[..2], &ust).unwrap().is_none());
        let rozne = vec![
            json!({"kind": "heartbeat", "created_at": 1, "payload": {"note": "KONTROLA a: NIE x"}}),
            json!({"kind": "heartbeat", "created_at": 2, "payload": {"note": "KONTROLA b: NIE x"}}),
            json!({"kind": "heartbeat", "created_at": 3, "payload": {"note": "KONTROLA a: NIE x"}}),
        ];
        assert!(check_loop(&rozne, &ust).unwrap().is_none());
        let bez = vec![
            json!({"kind": "heartbeat", "created_at": 1, "payload": {"note": "  to   samo  "}}),
            json!({"kind": "heartbeat", "created_at": 2, "payload": {"note": "to samo"}}),
            json!({"kind": "heartbeat", "created_at": 3, "payload": {"note": "to   samo"}}),
        ];
        let w = check_loop(&bez, &ust).unwrap().unwrap();
        assert_eq!(w["check"], "to samo");
        assert_eq!(w["error"], "to samo");
        let dlugi = "x".repeat(400);
        let dlugie = vec![
            json!({"kind": "heartbeat", "created_at": 1, "payload": {"note": format!("KONTROLA a: NIE {dlugi}")}}),
            json!({"kind": "heartbeat", "created_at": 2, "payload": {"note": format!("KONTROLA a: NIE {dlugi}")}}),
            json!({"kind": "heartbeat", "created_at": 3, "payload": {"note": format!("KONTROLA a: NIE {dlugi}")}}),
        ];
        let w = check_loop(&dlugie, &ust).unwrap().unwrap();
        assert_eq!(w["error"].as_str().unwrap().chars().count(), 300);
        let bez_payloadu = vec![
            json!({"kind": "heartbeat", "created_at": 1, "payload": {}}),
            json!({"kind": "heartbeat", "created_at": 2, "payload": {"note": ""}}),
            json!({"kind": "heartbeat", "created_at": 3, "payload": {"note": "x"}}),
        ];
        assert!(check_loop(&bez_payloadu, &ust).unwrap().is_none());
    }

    #[test]
    fn analyze_granice_progow_diagnostyki_i_misji() {
        let ust = Ustawienia::default();
        let now = 1_800_000_000.0_f64;
        let data = json!({
            "tasks": [
                {"id": "t_ready", "title": "R", "status": "ready", "assignee": "a", "created_at": now - 20.0 * 60.0},
                {"id": "t_ready2", "title": "R2", "status": "ready", "created_at": now - 20.0 * 60.0 - 1.0},
                {"id": "t_run", "title": "Run", "status": "running", "assignee": "",
                 "started_at": now - 6.0 * 60.0, "created_at": now - 6.0 * 60.0},
                {"id": "t_diag", "title": "D", "status": "done", "created_at": now}
            ],
            "events": {
                "t_run": [
                    {"kind": "heartbeat", "created_at": now - 3.0 * 60.0, "payload": {"note": "KONTROLA x: NIE y"}},
                    {"kind": "heartbeat", "created_at": now - 2.0 * 60.0, "payload": {"note": "KONTROLA x: NIE y"}},
                    {"kind": "heartbeat", "created_at": now - 1.0 * 60.0, "payload": {"note": "KONTROLA x: NIE z"}}
                ]
            },
            "diagnostics": [
                {"task_id": "t_diag", "severity": "error", "message": "błąd"},
                {"code": "c1", "summary": "podsumowanie"},
                {"message": ""}
            ],
            "index": "## Aktywne\n| M-1 | Tytuł | czeka na decyzję | t_diag |\n| M-2 | Brak | w toku | t_beef |\n",
            "raporty": [],
            "index_brak": "/x/INDEX.md"
        });
        let found = analyze(&data, now, &ust).unwrap();
        let arr = found.as_array().unwrap();
        assert!(!arr.iter().any(|a| a["key"] == "ready:t_ready"));
        assert!(arr.iter().any(|a| a["key"] == "ready:t_ready2"));
        let loop_a = arr.iter().find(|a| a["kind"] == "check_loop").unwrap();
        assert_eq!(loop_a["check"], "x");
        assert_eq!(
            loop_a["times"],
            json!([now as i64 - 180, now as i64 - 120, now as i64 - 60])
        );
        assert_eq!(loop_a["error"], "z");
        assert!(loop_a["message"].as_str().unwrap().contains("(?)"));
        let diag: Vec<&Value> = arr.iter().filter(|a| a["kind"] == "diagnostic").collect();
        assert_eq!(diag.len(), 3);
        assert_eq!(diag[0]["key"], "diag:t_diag:błąd");
        assert_eq!(diag[0]["severity"], "error");
        assert_eq!(diag[1]["key"], "diag:None:c1");
        assert_eq!(diag[1]["severity"], "warning");
        assert_eq!(diag[1]["task_id"], Value::Null);
        assert_eq!(diag[2]["key"], "diag:None:{\"message\": \"\"}");
        assert!(arr.iter().any(|a| a["kind"] == "mission_index_missing"));
        assert!(
            arr.iter()
                .any(|a| a["kind"] == "mission_inconsistent" && a["key"] == "mission_missing:M-2:t_beef")
        );
        assert!(!arr.iter().any(|a| a["kind"] == "mission_ready"));
    }

    #[test]
    fn analyze_bledy_typow_i_render_kolejnosc() {
        let ust = Ustawienia::default();
        assert!(matches!(
            analyze(&json!([]), 0.0, &ust).unwrap_err(),
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));
        assert!(matches!(
            analyze(&json!({"tasks": "zle"}), 0.0, &ust).unwrap_err(),
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));
        let anomalies = vec![
            json!({"key": "a", "severity": "low", "kind": "x", "message": "A"}),
            json!({"key": "b", "severity": "warning", "kind": "x", "message": "B"}),
            json!({"key": "c", "severity": "high", "kind": "x", "message": "C"}),
            json!({"key": "d", "severity": "warning", "kind": "x", "message": "D"}),
            json!({"key": "e", "severity": "nieznana", "kind": "x", "message": "E"}),
        ];
        assert_eq!(
            render(&anomalies).unwrap(),
            "PATROL FLOTY: 5 sygnałów wymaga uwagi\n- [high] C\n- [warning] B\n- [warning] D\n\
             - [low] A\n- [nieznana] E"
        );
    }

    #[test]
    fn select_new_i_update_state_granice() {
        let ust = Ustawienia::default();
        let now = 100_000.0;
        let anomalies = vec![
            json!({"key": "a", "severity": "high", "kind": "x", "message": "A"}),
            json!({"key": "b", "severity": "low", "kind": "x", "message": "B"}),
        ];
        let state = json!({
            "a": now - 12.0 * 3600.0,
            "b": now - 12.0 * 3600.0 - 1.0,
            "c": now
        });
        let fresh = select_new(&anomalies, &state, now, &ust).unwrap();
        let fresh = fresh.as_array().unwrap();
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0]["key"], "b");
        let nowy = update_state(&state, fresh, &anomalies, now).unwrap();
        let mapa = nowy.as_object().unwrap();
        let klucze: Vec<&String> = mapa.keys().collect();
        assert_eq!(klucze, vec!["a", "b"]);
        assert_eq!(mapa["a"], json!(now - 12.0 * 3600.0));
        assert_eq!(mapa["b"], json!(now));
        let state2 = json!({"a": null});
        let fresh2 = select_new(&anomalies, &state2, now, &ust).unwrap();
        assert_eq!(fresh2.as_array().unwrap().len(), 2);
        let state3 = json!({"b": 1, "a": 2});
        let upd = update_state(&state3, &anomalies, &anomalies, now).unwrap();
        let klucze: Vec<&String> = upd.as_object().unwrap().keys().collect();
        assert_eq!(klucze, vec!["b", "a"]);
        assert!(select_new(&anomalies, &json!([]), now, &ust).is_err());
    }

    #[test]
    fn main_cli_pomoc_bledy_fixture_i_przerwanie() {
        let k = Katalog::nowy();
        let misje = k.sciezka().join("missions");
        let stan = k.sciezka().join("state.json");
        let ust = Ustawienia::default();
        let hermes = OsStr::new("hermes");
        let mut p = bez_przerwania();
        let pomoc = main_cli(&args(&["--help"]), "/x/patrol.py", &stan, &misje, hermes, &ust, &mut p).unwrap();
        let WynikCli::Pomoc { tekst } = pomoc else {
            panic!("oczekiwano pomocy");
        };
        assert_eq!(
            tekst,
            "usage: patrol.py [-h] [--fixture FIXTURE] [--now NOW] [--state STATE]\n\noptions:\n  \
             -h, --help         show this help message and exit\n  --fixture FIXTURE  \
             JSON z tasks/events/diagnostics/index (testy)\n  --now NOW\n  --state STATE\n"
        );
        let blad = main_cli(
            &args(&["--now", "abc"]),
            "/x/patrol.py",
            &stan,
            &misje,
            hermes,
            &ust,
            &mut p,
        )
        .unwrap();
        assert_eq!(
            blad,
            WynikCli::Blad {
                tekst: "usage: patrol.py [-h] [--fixture FIXTURE] [--now NOW] [--state STATE]\n\
                        patrol.py: error: argument --now: invalid float value: 'abc'\n"
                    .to_owned()
            }
        );
        let blad = main_cli(&args(&["--zly"]), "/x/patrol.py", &stan, &misje, hermes, &ust, &mut p).unwrap();
        assert!(matches!(
            blad,
            WynikCli::Blad { tekst } if tekst.ends_with("unrecognized arguments: --zly\n")
        ));
        let brak = k.sciezka().join("brak.json");
        let brak_s = brak.to_string_lossy().into_owned();
        let stan_s = stan.to_string_lossy().into_owned();
        let wynik = main_cli(
            &args(&[
                "--fixture",
                brak_s.as_str(),
                "--now",
                "1800000000",
                "--state",
                stan_s.as_str(),
            ]),
            "/x/patrol.py",
            &stan,
            &misje,
            hermes,
            &ust,
            &mut p,
        )
        .unwrap();
        let WynikCli::Zakonczony { kod: 0, wyjscie } = wynik else {
            panic!("oczekiwano zakończenia");
        };
        let linie: Vec<&str> = wyjscie.lines().collect();
        assert_eq!(linie.len(), 2);
        assert!(linie[0].starts_with("PATROL: błąd odczytu tablicy: "));
        let verdict: Value = jarvo_fundament::json::loads(linie[1]).unwrap();
        assert_eq!(verdict["wakeAgent"], Value::Bool(true));
        assert!(verdict["context"]["patrol_error"].as_str().is_some());
        let fixture = k.sciezka().join("board.json");
        std::fs::write(
            &fixture,
            r#"{"tasks": [], "events": {}, "diagnostics": [], "index": ""}"#,
        )
        .unwrap();
        let fixture_s = fixture.to_string_lossy().into_owned();
        let wynik = main_cli(
            &args(&[
                "--fixture",
                fixture_s.as_str(),
                "--now",
                "1800000000",
                "--state",
                stan_s.as_str(),
            ]),
            "/x/patrol.py",
            &stan,
            &misje,
            hermes,
            &ust,
            &mut p,
        )
        .unwrap();
        let WynikCli::Zakonczony { kod: 0, wyjscie } = wynik else {
            panic!("oczekiwano zakończenia");
        };
        assert_eq!(wyjscie, "{\"wakeAgent\": false}\n");
        assert_eq!(std::fs::read_to_string(&stan).unwrap(), "{}");
        let mut przerwanie = || Err(io::Error::from(io::ErrorKind::Interrupted));
        let wynik = main_cli(
            &args(&["--fixture", fixture_s.as_str()]),
            "/x/patrol.py",
            &stan,
            &misje,
            hermes,
            &ust,
            &mut przerwanie,
        );
        assert!(matches!(wynik, Err(Blad::System { .. })));
    }

    #[test]
    fn load_live_brak_programu_jest_bledem_systemu() {
        let k = Katalog::nowy();
        let mut p = bez_przerwania();
        let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let nazwa = OsString::from(format!("jarvo-test-brak-programu-{}-{numer}", std::process::id()));
        let wynik = load_live(k.sciezka(), nazwa.as_os_str(), &mut p);
        assert!(matches!(wynik, Err(BladHermesa::Blad(Blad::System { .. }))));
    }

    #[test]
    fn json_bledy_maja_komunikaty_jak_json_loads() {
        let przypadki = [
            ("", "Expecting value: line 1 column 1 (char 0)"),
            (
                "{",
                "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
            ),
            (
                "{zle",
                "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
            ),
            ("to nie json", "Expecting value: line 1 column 1 (char 0)"),
            ("{\"a\": }", "Expecting value: line 1 column 7 (char 6)"),
            (
                "{\"a\": 1,}",
                "Illegal trailing comma before end of object: line 1 column 8 (char 7)",
            ),
            (
                "[1,]",
                "Illegal trailing comma before end of array: line 1 column 3 (char 2)",
            ),
            (
                "[1, ]",
                "Illegal trailing comma before end of array: line 1 column 3 (char 2)",
            ),
            ("{\"a\": 1", "Expecting ',' delimiter: line 1 column 8 (char 7)"),
            ("{\"a\"", "Expecting ':' delimiter: line 1 column 5 (char 4)"),
            ("[1,", "Expecting value: line 1 column 4 (char 3)"),
            ("\"abc", "Unterminated string starting at: line 1 column 1 (char 0)"),
            (
                "{\"a\": \"x}",
                "Unterminated string starting at: line 1 column 7 (char 6)",
            ),
            ("{\"a\": \"\\x\"}", "Invalid \\escape: line 1 column 8 (char 7)"),
            ("{\"a\": \"\\u12\"}", "Invalid \\uXXXX escape: line 1 column 9 (char 8)"),
            ("{\"a\": \"\\u12", "Invalid \\uXXXX escape: line 1 column 9 (char 8)"),
            ("null x", "Extra data: line 1 column 6 (char 5)"),
            (
                "{\"a\": \"żółć\", x}",
                "Expecting property name enclosed in double quotes: line 1 column 15 (char 14)",
            ),
            ("\"żółć\\x\"", "Invalid \\escape: line 1 column 6 (char 5)"),
            ("{\"a\": tru}", "Expecting value: line 1 column 7 (char 6)"),
            ("{\"a\": tru", "Expecting value: line 1 column 7 (char 6)"),
            ("[1e", "Expecting ',' delimiter: line 1 column 3 (char 2)"),
            ("1e", "Extra data: line 1 column 2 (char 1)"),
            ("01", "Extra data: line 1 column 2 (char 1)"),
            ("[01]", "Expecting ',' delimiter: line 1 column 3 (char 2)"),
            (
                "\n\n{",
                "Expecting property name enclosed in double quotes: line 3 column 2 (char 3)",
            ),
        ];
        for (tekst, oczekiwany) in przypadki {
            assert_eq!(
                parsuj_json(tekst).unwrap_err().to_string(),
                oczekiwany,
                "tekst: {tekst:?}"
            );
        }
    }

    #[test]
    fn timeout_hermesa_ma_komunikat_timeout_expired() {
        let blad = BladHermesa::Timeout {
            argv: vec![
                OsString::from("hermes"),
                OsString::from("kanban"),
                OsString::from("list"),
                OsString::from("--json"),
            ],
            timeout: CZAS_HERMESA,
        };
        assert_eq!(
            blad.to_string(),
            "Command '['hermes', 'kanban', 'list', '--json']' timed out after 120 seconds"
        );
    }

    #[test]
    fn main_cli_uszkodzona_fixture_ma_komunikat_json_i_kod_zero() {
        let k = Katalog::nowy();
        let misje = k.sciezka().join("missions");
        let stan = k.sciezka().join("state.json");
        let fixture = k.sciezka().join("zla.json");
        std::fs::write(&fixture, "{zle").unwrap();
        let ust = Ustawienia::default();
        let hermes = OsStr::new("hermes");
        let mut p = bez_przerwania();
        let fixture_s = fixture.to_string_lossy().into_owned();
        let stan_s = stan.to_string_lossy().into_owned();
        let wynik = main_cli(
            &args(&[
                "--fixture",
                fixture_s.as_str(),
                "--now",
                "1800000000",
                "--state",
                stan_s.as_str(),
            ]),
            "/x/patrol.py",
            &stan,
            &misje,
            hermes,
            &ust,
            &mut p,
        )
        .unwrap();
        assert_eq!(
            wynik,
            WynikCli::Zakonczony {
                kod: 0,
                wyjscie: "PATROL: błąd odczytu tablicy: Expecting property name enclosed in double quotes: \
                          line 1 column 2 (char 1)\n{\"wakeAgent\": true, \"context\": {\"patrol_error\": \
                          \"Expecting property name enclosed in double quotes: line 1 column 2 (char 1)\"}}\n"
                    .to_owned()
            }
        );
    }

    #[cfg(unix)]
    #[test]
    fn zapis_stanu_idzie_przez_dowiazanie_i_odmawia_tylko_do_odczytu() {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::fs::symlink;

        let k = Katalog::nowy();
        let cel = k.sciezka().join("cel.json");
        let link = k.sciezka().join("stan.json");
        std::fs::write(&cel, "{}").unwrap();
        symlink(&cel, &link).unwrap();
        let mut p = bez_przerwania();
        zapisz_plik(&link, "{\"a\": 1}", &mut p).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&cel).unwrap(), "{\"a\": 1}");
        std::fs::set_permissions(&cel, std::fs::Permissions::from_mode(0o444)).unwrap();
        let wynik = zapisz_plik(&link, "{\"b\": 2}", &mut p);
        assert!(matches!(wynik, Err(Blad::System { .. })));
        assert_eq!(std::fs::read_to_string(&cel).unwrap(), "{\"a\": 1}");
        std::fs::set_permissions(&cel, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
}
