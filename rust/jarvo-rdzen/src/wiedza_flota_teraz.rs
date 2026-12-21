//! Blok „Teraz we flocie” przed turą agenta (hak `pre_llm_call` wtyczki jarvo-wiedza, docs/HQ.md „Oś floty”).
//!
//! Agent przed każdą turą widzi inne zadania w toku (innych agentów i swoje z innej rozmowy albo karty, rozróżnione
//! kluczem zadania) i zajęte urządzenia, z osi floty `<stan>/os-floty.db` i `<korzeń>/../stan/telefon-zadania.json`.
//! Bez promptów i wyników, najwyżej `MAKS_LINII` linii; nic innego w toku i wolne urządzenia to pusty blok.
//! Tylko odczyt bazy SQLite (`mode=ro`), bez Pythona. Wiązanie z Pythonem jest w `jarvo-py`.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, params};
use serde_json::Value;

use crate::manifest;
use crate::system;

/// Maksymalna liczba linii bloku razem z nagłówkiem.
pub const MAKS_LINII: usize = 12;
/// Maksymalna długość tytułu zadania w znakach.
pub const TYTUL_MAKS: usize = 80;
/// Okno wpisów „w toku” w sekundach.
pub const OKNO_S: i64 = 24 * 3600;
/// Okno zajętości urządzenia w sekundach.
pub const ZAJETY_S: f64 = 600.0;
/// Nagłówek bloku.
pub const NAGLOWEK: &str = "Teraz we flocie (inne zadania; zajętego urządzenia nie dotykaj):";
/// Dopiski do zadań tego samego profilu z innego klucza.
pub const TWOJE: [(&str, &str); 2] = [("sesja", "twoja inna rozmowa"), ("karta", "twoja karta")];

const CZAS_OCZEKIWANIA_MS: u64 = 500;
const KROK_CZEKANIA_MS: u64 = 10;

/// Wyjątek Pythona zwracany z rdzenia: nazwa klasy (np. `ValueError` albo `sqlite3.OperationalError`) i komunikat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BladFloty {
    pub klasa: &'static str,
    pub tekst: String,
}

impl BladFloty {
    fn nowy(klasa: &'static str, tekst: impl Into<String>) -> Self {
        BladFloty {
            klasa,
            tekst: tekst.into(),
        }
    }

    fn z_io(blad: io::Error) -> Self {
        BladFloty::nowy("OSError", blad.to_string())
    }
}

/// Wartość kolumny SQLite z zachowaniem typu Pythona.
#[derive(Debug, Clone, PartialEq)]
pub enum Wartosc {
    Null,
    Calkowita(i64),
    Rzeczywista(f64),
    Tekst(String),
    Bajty(Vec<u8>),
}

impl Wartosc {
    /// `bool(x)` dla wartości z SQLite.
    pub fn prawdziwa(&self) -> bool {
        match self {
            Wartosc::Null => false,
            Wartosc::Calkowita(i) => *i != 0,
            Wartosc::Rzeczywista(f) => *f != 0.0,
            Wartosc::Tekst(s) => !s.is_empty(),
            Wartosc::Bajty(b) => !b.is_empty(),
        }
    }

    /// `str(x)` dla wartości z SQLite.
    pub fn tekst(&self) -> String {
        match self {
            Wartosc::Null => "None".to_string(),
            Wartosc::Calkowita(i) => i.to_string(),
            Wartosc::Rzeczywista(f) => tekst_float(*f),
            Wartosc::Tekst(s) => s.clone(),
            Wartosc::Bajty(b) => repr_bajtow(b),
        }
    }

    fn w_zbiorze(&self, zbior: &HashSet<String>) -> bool {
        matches!(self, Wartosc::Tekst(s) if zbior.contains(s))
    }

    fn typ_pythona(&self) -> &'static str {
        match self {
            Wartosc::Null => "NoneType",
            Wartosc::Calkowita(_) => "int",
            Wartosc::Rzeczywista(_) => "float",
            Wartosc::Tekst(_) => "str",
            Wartosc::Bajty(_) => "bytes",
        }
    }

    fn float(&self) -> Result<f64, BladFloty> {
        match self {
            Wartosc::Calkowita(i) => Ok(*i as f64),
            Wartosc::Rzeczywista(f) => Ok(*f),
            Wartosc::Tekst(s) => parsuj_float(s).ok_or_else(|| {
                BladFloty::nowy(
                    "ValueError",
                    format!("could not convert string to float: {}", system::repr_napisu(s)),
                )
            }),
            Wartosc::Bajty(b) => match std::str::from_utf8(b).ok().and_then(parsuj_float) {
                Some(f) => Ok(f),
                None => Err(BladFloty::nowy(
                    "ValueError",
                    format!("could not convert string to float: {}", repr_bajtow(b)),
                )),
            },
            Wartosc::Null => Err(BladFloty::nowy(
                "TypeError",
                "float() argument must be a string or a real number, not 'NoneType'",
            )),
        }
    }
}

/// Wiersz tabeli `zadania` w kolejności kolumn zapytania.
#[derive(Debug, Clone, PartialEq)]
pub struct Wiersz {
    pub id: Wartosc,
    pub agent: Wartosc,
    pub tytul: Wartosc,
    pub stan: Wartosc,
    pub start_at: Wartosc,
    pub zasoby: Wartosc,
    pub klucz: Wartosc,
}

/// Urządzenie z `telefon-zadania.json`: nazwa urządzenia, klucz zadania i czas ostatniego kroku.
pub type Zajete = Vec<(String, (String, f64))>;

fn przepelnienie_czasu() -> BladFloty {
    BladFloty::nowy("OverflowError", "timestamp out of range for platform time_t")
}

#[cfg(unix)]
fn czas_lokalny(sekundy: i64) -> Result<(u32, u32), BladFloty> {
    // SAFETY: `libc::tm` to zwykła struktura danych bez wskaźników, zero jest poprawnym stanem początkowym.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let czas = sekundy as libc::time_t;
    // SAFETY: `czas` i `tm` to poprawne wskaźniki dla `localtime_r`.
    let wynik = unsafe { libc::localtime_r(&czas, &mut tm) };
    if wynik.is_null() {
        return Err(przepelnienie_czasu());
    }
    Ok((tm.tm_hour as u32, tm.tm_min as u32))
}

#[cfg(windows)]
fn czas_lokalny(sekundy: i64) -> Result<(u32, u32), BladFloty> {
    use std::ffi::c_void;
    use std::mem;
    use std::ptr;
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FileTimeToSystemTime(lpfiletime: *const FILETIME, lpsystemtime: *mut SYSTEMTIME) -> i32;
        fn SystemTimeToTzSpecificLocalTime(
            lptimezoneinformation: *const c_void,
            lpuniversaltime: *const SYSTEMTIME,
            lplocaltime: *mut SYSTEMTIME,
        ) -> i32;
    }

    let razem = i128::from(sekundy) + 11_644_473_600i128;
    if razem < 0 {
        return Err(przepelnienie_czasu());
    }
    let sto = razem * 10_000_000i128;
    if sto > i128::from(u64::MAX) {
        return Err(przepelnienie_czasu());
    }
    let sto = sto as u64;
    let ft = FILETIME {
        dwLowDateTime: sto as u32,
        dwHighDateTime: (sto >> 32) as u32,
    };
    // SAFETY: `SYSTEMTIME` to zwykła struktura danych bez wskaźników, zero jest poprawnym stanem początkowym.
    let mut utc: SYSTEMTIME = unsafe { mem::zeroed() };
    // SAFETY: `ft` i `utc` to poprawne struktury dla `FileTimeToSystemTime`.
    if unsafe { FileTimeToSystemTime(&ft, &mut utc) } == 0 {
        return Err(przepelnienie_czasu());
    }
    // SAFETY: `SYSTEMTIME` to zwykła struktura danych bez wskaźników, zero jest poprawnym stanem początkowym.
    let mut lokal: SYSTEMTIME = unsafe { mem::zeroed() };
    // SAFETY: `utc` i `lokal` to poprawne struktury, a null oznacza bieżącą strefę czasu.
    if unsafe { SystemTimeToTzSpecificLocalTime(ptr::null(), &utc, &mut lokal) } == 0 {
        return Err(przepelnienie_czasu());
    }
    Ok((u32::from(lokal.wHour), u32::from(lokal.wMinute)))
}

/// `_godz(ts)` z Pythona: `time.strftime("%H:%M", time.localtime(float(ts)))`.
pub fn godz(ts: f64) -> Result<String, BladFloty> {
    if ts.is_nan() {
        return Err(BladFloty::nowy("ValueError", "Invalid value NaN (not a number)"));
    }
    if !ts.is_finite() {
        return Err(przepelnienie_czasu());
    }
    let sekundy_f = ts.floor();
    if !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&sekundy_f) {
        return Err(przepelnienie_czasu());
    }
    let (godzina, minuta) = czas_lokalny(sekundy_f as i64)?;
    Ok(format!("{godzina:02}:{minuta:02}"))
}

/// `_tytul(t)` z Pythona: zwija białe znaki, skraca do `TYTUL_MAKS` i dokleja wielokropek.
pub fn tytul(t: &str) -> String {
    let zlozony = system::py_split(t).collect::<Vec<_>>().join(" ");
    if zlozony.chars().count() <= TYTUL_MAKS {
        return zlozony;
    }
    let skrocony: String = zlozony.chars().take(TYTUL_MAKS - 1).collect();
    let przyciety = skrocony.trim_end_matches(system::py_isspace);
    format!("{przyciety}…")
}

fn cyfra_przed(b: &[u8], i: usize) -> bool {
    i > 0 && b[i - 1].is_ascii_digit()
}

fn cyfra_po(b: &[u8], i: usize) -> bool {
    i + 1 < b.len() && b[i + 1].is_ascii_digit()
}

/// `float(napis)` z Pythona dla typowych zapisów dziesiętnych, `inf` i `nan`.
fn parsuj_float(s: &str) -> Option<f64> {
    let t = system::py_strip(s);
    if t.is_empty() {
        return None;
    }
    let (znak, reszta) = match t.as_bytes()[0] {
        b'+' => (1.0, &t[1..]),
        b'-' => (-1.0, &t[1..]),
        _ => (1.0, t),
    };
    let maly = reszta.to_ascii_lowercase();
    if maly == "inf" || maly == "infinity" {
        return Some(znak * f64::INFINITY);
    }
    if maly == "nan" {
        return Some(f64::NAN);
    }
    let b = reszta.as_bytes();
    let mut i = 0;
    let mut przed = 0usize;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            przed += 1;
            i += 1;
        } else if b[i] == b'_' {
            if !cyfra_przed(b, i) || !cyfra_po(b, i) {
                return None;
            }
            i += 1;
        } else {
            break;
        }
    }
    let mut po = 0usize;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() {
            if b[i].is_ascii_digit() {
                po += 1;
                i += 1;
            } else if b[i] == b'_' {
                if !cyfra_przed(b, i) || !cyfra_po(b, i) {
                    return None;
                }
                i += 1;
            } else {
                break;
            }
        }
    }
    if przed + po == 0 {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let mut wykladnik = 0usize;
        while i < b.len() {
            if b[i].is_ascii_digit() {
                wykladnik += 1;
                i += 1;
            } else if b[i] == b'_' {
                if !cyfra_przed(b, i) || !cyfra_po(b, i) {
                    return None;
                }
                i += 1;
            } else {
                return None;
            }
        }
        if wykladnik == 0 {
            return None;
        }
    }
    if i != b.len() {
        return None;
    }
    let mut czysty: String = reszta.chars().filter(|&z| z != '_').collect();
    if czysty.starts_with('.') {
        czysty.insert(0, '0');
    }
    if let Some(pozycja) = czysty.find(['e', 'E']) {
        if czysty.as_bytes().get(pozycja - 1) == Some(&b'.') {
            czysty.insert(pozycja, '0');
        }
    } else if czysty.ends_with('.') {
        czysty.push('0');
    }
    let wartosc: f64 = czysty.parse().unwrap_or(f64::INFINITY);
    Some(znak * wartosc)
}

/// Wartość JSON czytana jak `json.loads` z Pythona: `NaN`, `Infinity`, `-Infinity`, liczby całkowite dowolnej
/// wielkości, kolejność kluczy i ostatnia wartość przy powtórzonym kluczu.
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Calkowita(String),
    Rzeczywista(f64),
    Tekst(String),
    Lista(Vec<Json>),
    Obiekt(Vec<(String, Json)>),
}

impl Json {
    fn prawdziwa(&self) -> bool {
        match self {
            Json::Null => false,
            Json::Bool(b) => *b,
            Json::Calkowita(s) => s != "0",
            Json::Rzeczywista(f) => *f != 0.0,
            Json::Tekst(s) => !s.is_empty(),
            Json::Lista(lista) => !lista.is_empty(),
            Json::Obiekt(pola) => !pola.is_empty(),
        }
    }

    fn typ_pythona(&self) -> &'static str {
        match self {
            Json::Null => "NoneType",
            Json::Bool(_) => "bool",
            Json::Calkowita(_) => "int",
            Json::Rzeczywista(_) => "float",
            Json::Tekst(_) => "str",
            Json::Lista(_) => "list",
            Json::Obiekt(_) => "dict",
        }
    }
}

fn repr_json(v: &Json) -> String {
    match v {
        Json::Null => "None".to_string(),
        Json::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Json::Calkowita(s) => s.clone(),
        Json::Rzeczywista(f) => tekst_float(*f),
        Json::Tekst(s) => system::repr_napisu(s),
        Json::Lista(lista) => format!("[{}]", lista.iter().map(repr_json).collect::<Vec<_>>().join(", ")),
        Json::Obiekt(pola) => format!(
            "{{{}}}",
            pola.iter()
                .map(|(k, v)| format!("{}: {}", system::repr_napisu(k), repr_json(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn tekst_pythona_json(v: &Json) -> String {
    match v {
        Json::Tekst(s) => s.clone(),
        inne => repr_json(inne),
    }
}

fn kanoniczna_calkowita(zapis: &str) -> String {
    let (znak, cyfry) = match zapis.strip_prefix('-') {
        Some(cyfry) => ("-", cyfry),
        None => ("", zapis),
    };
    let cyfry = cyfry.trim_start_matches('0');
    if cyfry.is_empty() {
        "0".to_string()
    } else {
        format!("{znak}{cyfry}")
    }
}

fn calkowita_do_f64(zapis: &str) -> Result<f64, BladFloty> {
    if zapis == "0" {
        return Ok(0.0);
    }
    let wartosc: f64 = zapis
        .parse()
        .map_err(|_| BladFloty::nowy("OverflowError", "int too large to convert to float"))?;
    if wartosc.is_infinite() {
        return Err(BladFloty::nowy("OverflowError", "int too large to convert to float"));
    }
    Ok(wartosc)
}

fn float_z_json(v: Option<&Json>) -> Result<f64, BladFloty> {
    let Some(w) = v else {
        return Ok(0.0);
    };
    if !w.prawdziwa() {
        return Ok(0.0);
    }
    match w {
        Json::Null => Ok(0.0),
        Json::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Json::Calkowita(s) => calkowita_do_f64(s),
        Json::Rzeczywista(f) => Ok(*f),
        Json::Tekst(s) => parsuj_float(s).ok_or_else(|| {
            BladFloty::nowy(
                "ValueError",
                format!("could not convert string to float: {}", system::repr_napisu(s)),
            )
        }),
        Json::Lista(_) | Json::Obiekt(_) => Err(BladFloty::nowy(
            "TypeError",
            format!(
                "float() argument must be a string or a real number, not '{}'",
                w.typ_pythona()
            ),
        )),
    }
}

fn tekst_z_json(v: Option<&Json>) -> String {
    match v {
        Some(w) if w.prawdziwa() => tekst_pythona_json(w),
        _ => String::new(),
    }
}

struct ParserJson<'a> {
    tekst: &'a str,
    bajty: &'a [u8],
    i: usize,
}

impl<'a> ParserJson<'a> {
    fn nowy(tekst: &'a str) -> Self {
        ParserJson {
            tekst,
            bajty: tekst.as_bytes(),
            i: 0,
        }
    }

    fn pomin_biale(&mut self) {
        while let Some(b) = self.bajty.get(self.i).copied() {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn literal(&mut self, slowo: &str) -> Option<()> {
        if self.tekst[self.i..].starts_with(slowo) {
            self.i += slowo.len();
            Some(())
        } else {
            None
        }
    }

    fn parsuj(&mut self, glebokosc: usize) -> Option<Json> {
        if glebokosc > 500 {
            return None;
        }
        self.pomin_biale();
        let b = self.bajty.get(self.i).copied()?;
        match b {
            b'n' => {
                self.literal("null")?;
                Some(Json::Null)
            }
            b't' => {
                self.literal("true")?;
                Some(Json::Bool(true))
            }
            b'f' => {
                self.literal("false")?;
                Some(Json::Bool(false))
            }
            b'N' => {
                self.literal("NaN")?;
                Some(Json::Rzeczywista(f64::NAN))
            }
            b'I' => {
                self.literal("Infinity")?;
                Some(Json::Rzeczywista(f64::INFINITY))
            }
            b'"' => self.parsuj_napis().map(Json::Tekst),
            b'[' => self.parsuj_liste(glebokosc + 1),
            b'{' => self.parsuj_obiekt(glebokosc + 1),
            b'-' if self.tekst[self.i..].starts_with("-Infinity") => {
                self.i += "-Infinity".len();
                Some(Json::Rzeczywista(f64::NEG_INFINITY))
            }
            b'-' | b'0'..=b'9' => self.parsuj_liczbe(),
            _ => None,
        }
    }

    fn parsuj_napis(&mut self) -> Option<String> {
        self.i += 1;
        let mut wynik = String::new();
        loop {
            let start = self.i;
            while self.i < self.bajty.len() {
                let b = self.bajty[self.i];
                if b == b'"' || b == b'\\' || b < 0x20 {
                    break;
                }
                self.i += 1;
            }
            if self.i > start {
                wynik.push_str(&self.tekst[start..self.i]);
            }
            let b = *self.bajty.get(self.i)?;
            match b {
                b'"' => {
                    self.i += 1;
                    return Some(wynik);
                }
                b'\\' => {
                    self.i += 1;
                    let esc = *self.bajty.get(self.i)?;
                    self.i += 1;
                    match esc {
                        b'"' => wynik.push('"'),
                        b'\\' => wynik.push('\\'),
                        b'/' => wynik.push('/'),
                        b'b' => wynik.push('\u{0008}'),
                        b'f' => wynik.push('\u{000c}'),
                        b'n' => wynik.push('\n'),
                        b'r' => wynik.push('\r'),
                        b't' => wynik.push('\t'),
                        b'u' => {
                            let kod = self.parsuj_hex4()?;
                            self.dodaj_kod_unicode(&mut wynik, kod)?;
                        }
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
    }

    fn parsuj_hex4(&mut self) -> Option<u32> {
        if self.i + 4 > self.bajty.len() {
            return None;
        }
        let mut wartosc = 0u32;
        for _ in 0..4 {
            let b = self.bajty[self.i];
            self.i += 1;
            let cyfra = match b {
                b'0'..=b'9' => u32::from(b - b'0'),
                b'a'..=b'f' => u32::from(b - b'a') + 10,
                b'A'..=b'F' => u32::from(b - b'A') + 10,
                _ => return None,
            };
            wartosc = wartosc * 16 + cyfra;
        }
        Some(wartosc)
    }

    fn dodaj_kod_unicode(&mut self, wynik: &mut String, kod: u32) -> Option<()> {
        if (0xd800..=0xdbff).contains(&kod) {
            if self.bajty.get(self.i) == Some(&b'\\') && self.bajty.get(self.i + 1) == Some(&b'u') {
                self.i += 2;
                let niski = self.parsuj_hex4()?;
                if (0xdc00..=0xdfff).contains(&niski) {
                    let punkt = 0x10000 + ((kod - 0xd800) << 10) + (niski - 0xdc00);
                    wynik.push(char::from_u32(punkt)?);
                    return Some(());
                }
                wynik.push(char::REPLACEMENT_CHARACTER);
                return self.dodaj_kod_unicode(wynik, niski);
            }
            wynik.push(char::REPLACEMENT_CHARACTER);
            Some(())
        } else if (0xdc00..=0xdfff).contains(&kod) {
            wynik.push(char::REPLACEMENT_CHARACTER);
            Some(())
        } else {
            wynik.push(char::from_u32(kod)?);
            Some(())
        }
    }

    fn parsuj_liczbe(&mut self) -> Option<Json> {
        let start = self.i;
        if self.bajty.get(self.i).copied() == Some(b'-') {
            self.i += 1;
        }
        match self.bajty.get(self.i).copied() {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => {
                self.i += 1;
                while matches!(self.bajty.get(self.i).copied(), Some(b'0'..=b'9')) {
                    self.i += 1;
                }
            }
            _ => return None,
        }
        let mut ulamkowa = false;
        if self.bajty.get(self.i).copied() == Some(b'.') {
            ulamkowa = true;
            self.i += 1;
            if !matches!(self.bajty.get(self.i).copied(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.bajty.get(self.i).copied(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        if matches!(self.bajty.get(self.i).copied(), Some(b'e' | b'E')) {
            ulamkowa = true;
            self.i += 1;
            if matches!(self.bajty.get(self.i).copied(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !matches!(self.bajty.get(self.i).copied(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.bajty.get(self.i).copied(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        let zapis = &self.tekst[start..self.i];
        if ulamkowa {
            let wartosc: f64 = match zapis.parse() {
                Ok(wartosc) => wartosc,
                Err(_) => {
                    if zapis.starts_with('-') {
                        f64::NEG_INFINITY
                    } else {
                        f64::INFINITY
                    }
                }
            };
            Some(Json::Rzeczywista(wartosc))
        } else {
            Some(Json::Calkowita(kanoniczna_calkowita(zapis)))
        }
    }

    fn parsuj_liste(&mut self, glebokosc: usize) -> Option<Json> {
        self.i += 1;
        self.pomin_biale();
        let mut lista = Vec::new();
        if self.bajty.get(self.i).copied() == Some(b']') {
            self.i += 1;
            return Some(Json::Lista(lista));
        }
        loop {
            lista.push(self.parsuj(glebokosc)?);
            self.pomin_biale();
            match self.bajty.get(self.i).copied() {
                Some(b',') => {
                    self.i += 1;
                    self.pomin_biale();
                }
                Some(b']') => {
                    self.i += 1;
                    return Some(Json::Lista(lista));
                }
                _ => return None,
            }
        }
    }

    fn parsuj_obiekt(&mut self, glebokosc: usize) -> Option<Json> {
        self.i += 1;
        self.pomin_biale();
        let mut pola: Vec<(String, Json)> = Vec::new();
        if self.bajty.get(self.i).copied() == Some(b'}') {
            self.i += 1;
            return Some(Json::Obiekt(pola));
        }
        loop {
            self.pomin_biale();
            if self.bajty.get(self.i).copied() != Some(b'"') {
                return None;
            }
            let klucz = self.parsuj_napis()?;
            self.pomin_biale();
            if self.bajty.get(self.i).copied() != Some(b':') {
                return None;
            }
            self.i += 1;
            let wartosc = self.parsuj(glebokosc)?;
            if let Some((_, poprzednia)) = pola.iter_mut().find(|(k, _)| *k == klucz) {
                *poprzednia = wartosc;
            } else {
                pola.push((klucz, wartosc));
            }
            self.pomin_biale();
            match self.bajty.get(self.i).copied() {
                Some(b',') => {
                    self.i += 1;
                }
                Some(b'}') => {
                    self.i += 1;
                    return Some(Json::Obiekt(pola));
                }
                _ => return None,
            }
        }
    }
}

fn parsuj_json(tekst: &str) -> Option<Json> {
    if tekst.starts_with('\u{feff}') {
        return None;
    }
    let mut parser = ParserJson::nowy(tekst);
    let wartosc = parser.parsuj(0)?;
    parser.pomin_biale();
    if parser.i == parser.bajty.len() {
        Some(wartosc)
    } else {
        None
    }
}

fn dekoduj_utf16(b: &[u8], duzy: bool) -> Option<String> {
    if !b.len().is_multiple_of(2) {
        return None;
    }
    let mut jednostki = Vec::with_capacity(b.len() / 2);
    for para in b.as_chunks::<2>().0 {
        let wartosc = if duzy {
            u16::from_be_bytes(*para)
        } else {
            u16::from_le_bytes(*para)
        };
        jednostki.push(wartosc);
    }
    let mut wynik = String::with_capacity(b.len());
    for znak in char::decode_utf16(jednostki) {
        match znak {
            Ok(z) => wynik.push(z),
            Err(_) => wynik.push(char::REPLACEMENT_CHARACTER),
        }
    }
    Some(wynik)
}

fn dekoduj_utf32(b: &[u8], duzy: bool) -> Option<String> {
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let mut wynik = String::with_capacity(b.len());
    for czworka in b.as_chunks::<4>().0 {
        let wartosc = if duzy {
            u32::from_be_bytes(*czworka)
        } else {
            u32::from_le_bytes(*czworka)
        };
        match char::from_u32(wartosc) {
            Some(z) => wynik.push(z),
            None => wynik.push(char::REPLACEMENT_CHARACTER),
        }
    }
    Some(wynik)
}

/// `json.loads(bytes)`: kodowanie rozpoznane po BOM i zerowych bajtach jak `json.detect_encoding`.
fn tekst_z_bajtow_json(b: &[u8]) -> Option<String> {
    if b.starts_with(&[0x00, 0x00, 0xfe, 0xff]) {
        return dekoduj_utf32(&b[4..], true);
    }
    if b.starts_with(&[0xff, 0xfe, 0x00, 0x00]) {
        return dekoduj_utf32(&b[4..], false);
    }
    if b.starts_with(&[0xfe, 0xff]) {
        return dekoduj_utf16(&b[2..], true);
    }
    if b.starts_with(&[0xff, 0xfe]) {
        return dekoduj_utf16(&b[2..], false);
    }
    if b.starts_with(&[0xef, 0xbb, 0xbf]) {
        return std::str::from_utf8(&b[3..]).ok().map(str::to_owned);
    }
    if b.len() >= 4 {
        if b[0] == 0 {
            return if b[1] != 0 {
                dekoduj_utf16(b, true)
            } else {
                dekoduj_utf32(b, true)
            };
        }
        if b[1] == 0 {
            return if b[2] != 0 || b[3] != 0 {
                dekoduj_utf16(b, false)
            } else {
                dekoduj_utf32(b, false)
            };
        }
    } else if b.len() == 2 {
        if b[0] == 0 {
            return dekoduj_utf16(b, true);
        }
        if b[1] == 0 {
            return dekoduj_utf16(b, false);
        }
    }
    std::str::from_utf8(b).ok().map(str::to_owned)
}

/// `zajete(telefony, wlasne, teraz)` z Pythona: urządzenia z krokiem innego zadania w ostatnich `ZAJETY_S` sekundach.
pub fn zajete(telefony: &Path, wlasne: &HashSet<String>, teraz: f64) -> Result<Zajete, BladFloty> {
    let Ok(dane) = fs::read(telefony) else {
        return Ok(Vec::new());
    };
    let Ok(tekst) = std::str::from_utf8(&dane) else {
        return Ok(Vec::new());
    };
    let Some(Json::Obiekt(mapa)) = parsuj_json(tekst) else {
        return Ok(Vec::new());
    };
    let mut wynik = Vec::new();
    for (nazwa, z) in mapa {
        let Json::Obiekt(pola) = z else {
            continue;
        };
        let klucz = tekst_z_json(pola.iter().find(|(k, _)| k == "klucz").map(|(_, v)| v));
        if wlasne.contains(&klucz) {
            continue;
        }
        let t = match float_z_json(pola.iter().find(|(k, _)| k == "t").map(|(_, v)| v)) {
            Ok(t) => t,
            Err(blad) if blad.klasa == "OverflowError" => return Err(blad),
            Err(_) => continue,
        };
        let roznica = teraz - t;
        if !(0.0..ZAJETY_S).contains(&roznica) {
            continue;
        }
        let urzadzenie = if nazwa == "pulpit" {
            "pulpit".to_string()
        } else {
            format!("telefon:{nazwa}")
        };
        wynik.push((urzadzenie, (klucz, t)));
    }
    Ok(wynik)
}

enum BladZapytania {
    Sqlite(rusqlite::Error),
    Floty(BladFloty),
}

impl From<rusqlite::Error> for BladZapytania {
    fn from(blad: rusqlite::Error) -> Self {
        BladZapytania::Sqlite(blad)
    }
}

impl From<BladFloty> for BladZapytania {
    fn from(blad: BladFloty) -> Self {
        BladZapytania::Floty(blad)
    }
}

fn wartosc_z_kolumny(row: &rusqlite::Row<'_>, indeks: usize, nazwa: &str) -> Result<Wartosc, BladZapytania> {
    let wartosc = row.get_ref(indeks)?;
    Ok(match wartosc {
        ValueRef::Null => Wartosc::Null,
        ValueRef::Integer(i) => Wartosc::Calkowita(i),
        ValueRef::Real(f) => Wartosc::Rzeczywista(f),
        ValueRef::Text(b) => match std::str::from_utf8(b) {
            Ok(s) => Wartosc::Tekst(s.to_string()),
            Err(_) => {
                return Err(BladZapytania::Floty(BladFloty::nowy(
                    "sqlite3.OperationalError",
                    format!("Could not decode to UTF-8 column '{nazwa}'"),
                )));
            }
        },
        ValueRef::Blob(b) => Wartosc::Bajty(b.to_vec()),
    })
}

fn wykonaj_zapytanie(conn: &Connection, prog: f64) -> Result<Vec<Wiersz>, BladZapytania> {
    let mut stmt = conn.prepare(
        "SELECT id, agent, tytul, stan, start_at, zasoby, klucz FROM zadania \
         WHERE stan IN ('w_toku', 'pytanie') \
         AND COALESCE(start_at, zmieniono_at) >= ? ORDER BY start_at",
    )?;
    let mut rows = stmt.query(params![prog])?;
    let mut wynik = Vec::new();
    while let Some(row) = rows.next()? {
        wynik.push(Wiersz {
            id: wartosc_z_kolumny(row, 0, "id")?,
            agent: wartosc_z_kolumny(row, 1, "agent")?,
            tytul: wartosc_z_kolumny(row, 2, "tytul")?,
            stan: wartosc_z_kolumny(row, 3, "stan")?,
            start_at: wartosc_z_kolumny(row, 4, "start_at")?,
            zasoby: wartosc_z_kolumny(row, 5, "zasoby")?,
            klucz: wartosc_z_kolumny(row, 6, "klucz")?,
        });
    }
    Ok(wynik)
}

fn czy_zajeta(blad: &rusqlite::Error) -> bool {
    match blad {
        rusqlite::Error::SqliteFailure(err, _) => {
            let kod = err.extended_code.get() & 0xff;
            kod == 5 || kod == 6
        }
        _ => false,
    }
}

fn blad_sqlite(blad: rusqlite::Error) -> BladFloty {
    match &blad {
        rusqlite::Error::SqliteFailure(err, komunikat) => {
            let kod = err.extended_code.get() & 0xff;
            let klasa = match kod {
                19 => "sqlite3.IntegrityError",
                20 => "sqlite3.DataError",
                21 => "sqlite3.ProgrammingError",
                2 | 11 | 26 => "sqlite3.DatabaseError",
                _ => "sqlite3.OperationalError",
            };
            let tekst = komunikat.clone().unwrap_or_else(|| blad.to_string());
            BladFloty::nowy(klasa, tekst)
        }
        _ => BladFloty::nowy("sqlite3.OperationalError", blad.to_string()),
    }
}

/// `w_toku(baza, wlasne, teraz)` z Pythona: wpisy w toku i z pytaniem poza zadaniami o kluczach `wlasne`,
/// od najstarszego startu. Czekanie na zablokowaną bazę (do 0,5 s) woła `przerwanie`, więc Ctrl+C działa.
pub fn w_toku(
    baza: &Path,
    wlasne: &HashSet<String>,
    teraz: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Wiersz>, BladFloty> {
    if !baza.is_file() {
        return Ok(Vec::new());
    }
    let conn = Connection::open_with_flags(baza, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(blad_sqlite)?;
    conn.busy_timeout(Duration::from_millis(0)).map_err(blad_sqlite)?;
    let prog = teraz - OKNO_S as f64;
    let poczatek = Instant::now();
    let wiersze = loop {
        match wykonaj_zapytanie(&conn, prog) {
            Ok(wiersze) => break wiersze,
            Err(BladZapytania::Sqlite(blad)) if czy_zajeta(&blad) => {
                przerwanie().map_err(BladFloty::z_io)?;
                if poczatek.elapsed() >= Duration::from_millis(CZAS_OCZEKIWANIA_MS) {
                    return Err(blad_sqlite(blad));
                }
                thread::sleep(Duration::from_millis(KROK_CZEKANIA_MS));
            }
            Err(BladZapytania::Sqlite(blad)) => return Err(blad_sqlite(blad)),
            Err(BladZapytania::Floty(blad)) => return Err(blad),
        }
    };
    Ok(wiersze
        .into_iter()
        .filter(|w| !w.klucz.prawdziwa() || !w.klucz.w_zbiorze(wlasne))
        .take(MAKS_LINII)
        .collect())
}

fn parsuj_zasoby(v: &Wartosc) -> Result<Vec<String>, BladFloty> {
    if !v.prawdziwa() {
        return Ok(Vec::new());
    }
    let wartosc = match v {
        Wartosc::Tekst(s) => match parsuj_json(s) {
            Some(w) => w,
            None => return Ok(Vec::new()),
        },
        Wartosc::Bajty(b) => match tekst_z_bajtow_json(b).and_then(|t| parsuj_json(t.as_str())) {
            Some(w) => w,
            None => return Ok(Vec::new()),
        },
        inne => {
            return Err(BladFloty::nowy(
                "TypeError",
                format!(
                    "the JSON object must be str, bytes or bytearray, not {}",
                    inne.typ_pythona()
                ),
            ));
        }
    };
    match wartosc {
        Json::Lista(lista) => Ok(lista
            .into_iter()
            .filter_map(|x| match x {
                Json::Tekst(s) => Some(s),
                _ => None,
            })
            .collect()),
        Json::Obiekt(pola) => Ok(pola.into_iter().map(|(k, _)| k).collect()),
        Json::Tekst(s) => Ok(s.chars().map(|z| z.to_string()).collect()),
        inne => Err(BladFloty::nowy(
            "TypeError",
            format!("'{}' object is not iterable", inne.typ_pythona()),
        )),
    }
}

fn tytul_z_wartosci(v: &Wartosc) -> String {
    let tekst = if v.prawdziwa() { v.tekst() } else { String::new() };
    tytul(&tekst)
}

fn prefiks_klucza(v: &Wartosc) -> String {
    let tekst = if v.prawdziwa() { v.tekst() } else { String::new() };
    tekst.split(':').next().unwrap_or("").to_string()
}

fn twoje(prefiks: &str) -> &'static str {
    match prefiks {
        "sesja" => "twoja inna rozmowa",
        "karta" => "twoja karta",
        _ => "twoje inne zadanie",
    }
}

fn tekst_float(f: f64) -> String {
    if f.is_nan() {
        return "nan".to_string();
    }
    if f.is_infinite() {
        return (if f > 0.0 { "inf" } else { "-inf" }).to_string();
    }
    match serde_json::Number::from_f64(f) {
        Some(n) => manifest::tekst_pythona(&Value::Number(n)),
        None => f.to_string(),
    }
}

fn repr_bajtow(b: &[u8]) -> String {
    let cudzyslow = if b.contains(&b'\'') && !b.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut wynik = String::from("b");
    wynik.push(cudzyslow);
    for &z in b {
        match z {
            b'\\' => wynik.push_str("\\\\"),
            b'\t' => wynik.push_str("\\t"),
            b'\n' => wynik.push_str("\\n"),
            b'\r' => wynik.push_str("\\r"),
            z if z == cudzyslow as u8 => {
                wynik.push('\\');
                wynik.push(cudzyslow);
            }
            0x20..=0x7e => wynik.push(z as char),
            _ => wynik.push_str(&format!("\\x{z:02x}")),
        }
    }
    wynik.push(cudzyslow);
    wynik
}

/// `blok(baza, telefony, profil, wlasne, teraz)` z Pythona: tekst bloku albo pusty napis.
/// Czekanie na zablokowaną bazę woła `przerwanie`, więc Ctrl+C działa.
pub fn blok(
    baza: &Path,
    telefony: &Path,
    profil: &str,
    wlasne: &HashSet<String>,
    teraz: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, BladFloty> {
    let zadania = w_toku(baza, wlasne, teraz, przerwanie)?;
    let mut urzadzenia = zajete(telefony, wlasne, teraz)?;
    let mut linie = Vec::new();
    for z in zadania {
        let mut zasoby = parsuj_zasoby(&z.zasoby)?;
        let kopia = urzadzenia.clone();
        for (x, (klucz, _t)) in kopia {
            let pasuje_zasob = zasoby.iter().any(|z| z == &x);
            let pasuje_klucz = matches!(&z.klucz, Wartosc::Tekst(s) if !s.is_empty() && s == &klucz);
            if pasuje_zasob || pasuje_klucz {
                if let Some(i) = urzadzenia.iter().position(|(k, _)| k == &x) {
                    urzadzenia.remove(i);
                }
                if !zasoby.iter().any(|z| z == &x) {
                    zasoby.push(x);
                }
            }
        }
        let kto = match &z.agent {
            Wartosc::Tekst(agent) => {
                let mut kto = agent.clone();
                if kto == profil {
                    kto.push_str(&format!(" ({})", twoje(&prefiks_klucza(&z.klucz))));
                }
                if kto.is_empty() { None } else { Some(kto) }
            }
            Wartosc::Null => None,
            Wartosc::Calkowita(0) => None,
            Wartosc::Rzeczywista(f) if *f == 0.0 => None,
            Wartosc::Bajty(b) if b.is_empty() => None,
            inne => {
                return Err(BladFloty::nowy(
                    "TypeError",
                    format!("sequence item 0: expected str instance, {} found", inne.typ_pythona()),
                ));
            }
        };
        let tytul_bazowy = tytul_z_wartosci(&z.tytul);
        let stan_pytanie = matches!(&z.stan, Wartosc::Tekst(s) if s == "pytanie");
        let tytul_czesc = if stan_pytanie {
            format!("{tytul_bazowy} (czeka na odpowiedź)")
        } else {
            tytul_bazowy
        };
        let mut czesci = Vec::new();
        if let Some(kto) = kto {
            czesci.push(kto);
        }
        if !tytul_czesc.is_empty() {
            czesci.push(tytul_czesc);
        }
        if z.start_at.prawdziwa() {
            let t = z.start_at.float()?;
            czesci.push(format!("od {}", godz(t)?));
        }
        let zasoby_tekst = zasoby.join(", ");
        if !zasoby_tekst.is_empty() {
            czesci.push(zasoby_tekst);
        }
        linie.push(czesci.join(" · "));
    }
    urzadzenia.sort_by(|a, b| a.0.cmp(&b.0));
    for (zasob, (klucz, t)) in urzadzenia {
        let klucz_tekst = if klucz.is_empty() { "?" } else { klucz.as_str() };
        let ostatni = godz(t)?;
        linie.push(format!(
            "{zasob} · zajęty przez inne zadanie ({klucz_tekst}) · ostatni krok {ostatni}"
        ));
    }
    if linie.is_empty() {
        return Ok(String::new());
    }
    let mut wynik = String::from(NAGLOWEK);
    for linia in linie.iter().take(MAKS_LINII - 1) {
        wynik.push('\n');
        wynik.push_str(linia);
    }
    Ok(wynik)
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;

    fn zrob_baze(sciezka: &Path) -> Connection {
        let conn = Connection::open(sciezka).unwrap();
        conn.execute_batch(
            "CREATE TABLE zadania (
                id TEXT PRIMARY KEY,
                agent TEXT,
                tytul TEXT,
                stan TEXT,
                start_at REAL,
                zasoby TEXT,
                klucz TEXT,
                zmieniono_at REAL
            );",
        )
        .unwrap();
        conn
    }

    #[allow(clippy::too_many_arguments)]
    fn dodaj_zadanie(
        conn: &Connection,
        id: &str,
        agent: &str,
        tytul: &str,
        stan: &str,
        start_at: Option<f64>,
        zasoby: &str,
        klucz: Option<&str>,
        zmieniono_at: f64,
    ) {
        conn.execute(
            "INSERT INTO zadania (id, agent, tytul, stan, start_at, zasoby, klucz, zmieniono_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![id, agent, tytul, stan, start_at, zasoby, klucz, zmieniono_at],
        )
        .unwrap();
    }

    fn zapisz_json(sciezka: &Path, tekst: &str) {
        if let Some(rodzic) = sciezka.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        fs::write(sciezka, tekst).unwrap();
    }

    fn zbior(klucze: &[&str]) -> HashSet<String> {
        klucze.iter().map(|k| (*k).to_string()).collect()
    }

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    #[cfg(unix)]
    static PRZERWANE_SIGINT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    #[cfg(unix)]
    extern "C" fn obsluz_sigint(_sygnal: libc::c_int) {
        PRZERWANE_SIGINT.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(unix)]
    fn czas_lokalny_test(rok: i32, mies: i32, dzien: i32, godzina: i32, minuta: i32, sekunda: i32) -> f64 {
        // SAFETY: `libc::tm` to zwykła struktura danych bez wskaźników, zero jest poprawnym stanem początkowym.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_year = rok - 1900;
        tm.tm_mon = mies - 1;
        tm.tm_mday = dzien;
        tm.tm_hour = godzina;
        tm.tm_min = minuta;
        tm.tm_sec = sekunda;
        tm.tm_isdst = -1;
        // SAFETY: `tm` to poprawna struktura czasu lokalnego.
        let czas = unsafe { libc::mktime(&mut tm) };
        assert!(czas != -1, "mktime nie przeliczył czasu lokalnego");
        czas as f64
    }

    #[cfg(windows)]
    fn czas_lokalny_test(_rok: i32, _mies: i32, _dzien: i32, _godzina: i32, _minuta: i32, _sekunda: i32) -> f64 {
        1_795_867_200.0
    }

    fn swiat_z_pytest(t: &Katalog) -> (std::path::PathBuf, std::path::PathBuf, f64) {
        let t0 = czas_lokalny_test(2026, 11, 28, 10, 0, 0);
        let baza = t.sciezka().join("os-floty.db");
        let conn = zrob_baze(&baza);
        dodaj_zadanie(
            &conn,
            "p:p1",
            "jarvo",
            "Znajdź 5 ofert OLX na telefonie",
            "w_toku",
            Some(t0 + 60.0),
            "[\"telefon:first\"]",
            Some("sesja:S1"),
            t0 + 60.0,
        );
        dodaj_zadanie(
            &conn,
            "p:p3",
            "jarvo",
            "i jeszcze ceny",
            "w_toku",
            Some(t0 + 90.0),
            "[\"telefon:first\"]",
            Some("sesja:S1"),
            t0 + 90.0,
        );
        dodaj_zadanie(
            &conn,
            "p:p6",
            "jarvo",
            "Wyślij SMS do Michała",
            "w_toku",
            Some(t0 + 300.0),
            "[]",
            Some("sesja:S2"),
            t0 + 300.0,
        );
        dodaj_zadanie(
            &conn,
            "k:t1",
            "jarvo-web",
            "Strona OLX",
            "w_toku",
            Some(t0 + 100.0),
            "[]",
            Some("karta:t1"),
            t0 + 100.0,
        );
        dodaj_zadanie(
            &conn,
            "k:t3",
            "jarvo-ads",
            "Hasło do panelu",
            "pytanie",
            Some(t0 + 120.0),
            "[]",
            Some("karta:t3"),
            t0 + 120.0,
        );
        conn.close().unwrap();
        let telefony = t.sciezka().join("stan").join("telefon-zadania.json");
        let json = format!(
            "{{\"first\":{{\"klucz\":\"sesja:S1\",\"t\":{}}},\"pulpit\":{{\"klucz\":\"karta:t1\",\"t\":{}}},\
             \"second\":{{\"klucz\":\"sesja:TG1\",\"t\":{}}},\"third\":{{\"klucz\":\"sesja:STARA\",\"t\":{}}}}}",
            t0 + 3650.0,
            t0 + 3600.0,
            t0 + 3690.0,
            t0 - 5000.0
        );
        zapisz_json(&telefony, &json);
        (baza, telefony, t0)
    }

    #[test]
    fn tytul_zwija_biale_znaki_i_skraca_z_wielokropkiem() {
        assert_eq!(tytul("  Strona   OLX \n"), "Strona OLX");
        assert_eq!(tytul("Wyślij SMS do Michała"), "Wyślij SMS do Michała");
        assert_eq!(tytul(""), "");
        assert_eq!(tytul("\t\n  "), "");
        let osiemdziesiat = "a".repeat(TYTUL_MAKS);
        assert_eq!(tytul(&osiemdziesiat), osiemdziesiat);
        let dlugi = format!("{} bc", "a".repeat(78));
        let skrocony = tytul(&dlugi);
        assert_eq!(skrocony, format!("{}…", "a".repeat(78)));
        assert_eq!(skrocony.chars().count(), 79);
        let polski = format!("{} żółć", "x".repeat(80));
        let skrocony_polski = tytul(&polski);
        assert!(skrocony_polski.ends_with('…'));
        assert_eq!(skrocony_polski.chars().count(), TYTUL_MAKS);
    }

    #[test]
    fn godz_formatuje_czas_lokalny_i_blad_zakresu() {
        let tekst = godz(0.0).unwrap();
        assert_eq!(tekst.len(), 5);
        assert_eq!(tekst.as_bytes()[2], b':');
        assert!(tekst.bytes().enumerate().all(|(i, z)| i == 2 || z.is_ascii_digit()));
        assert_eq!(godz(-0.1).unwrap(), godz(-1.0).unwrap());
        assert_eq!(godz(-60.1).unwrap(), godz(-61.0).unwrap());
        assert_ne!(godz(-60.1).unwrap(), godz(-60.0).unwrap());
        let nan = godz(f64::NAN).unwrap_err();
        assert_eq!(nan.klasa, "ValueError");
        assert_eq!(nan.tekst, "Invalid value NaN (not a number)");
        let inf = godz(f64::INFINITY).unwrap_err();
        assert_eq!(inf.klasa, "OverflowError");
        assert_eq!(inf.tekst, "timestamp out of range for platform time_t");
        let duzy = godz(1e20).unwrap_err();
        assert_eq!(duzy.klasa, "OverflowError");
        #[cfg(unix)]
        {
            let t0 = czas_lokalny_test(2026, 11, 28, 10, 0, 0);
            assert_eq!(godz(t0 + 60.0).unwrap(), "10:01");
            assert_eq!(godz(t0 + 120.0).unwrap(), "10:02");
            assert_eq!(godz(t0 + 300.0).unwrap(), "10:05");
        }
    }

    #[test]
    fn w_toku_zbiera_otwarte_wpisy_z_filtrami_i_oknem() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        let conn = zrob_baze(&baza);
        let t0 = 1_800_000_000.0;
        let teraz = t0 + 3700.0;
        dodaj_zadanie(
            &conn,
            "p:p1",
            "jarvo",
            "Znajdź 5 ofert OLX na telefonie",
            "w_toku",
            Some(t0 + 60.0),
            "[\"telefon:first\"]",
            Some("sesja:S1"),
            t0 + 60.0,
        );
        dodaj_zadanie(
            &conn,
            "p:p3",
            "jarvo",
            "i jeszcze ceny",
            "w_toku",
            Some(t0 + 90.0),
            "[\"telefon:first\"]",
            Some("sesja:S1"),
            t0 + 90.0,
        );
        dodaj_zadanie(
            &conn,
            "p:p6",
            "jarvo",
            "Wyślij SMS do Michała",
            "w_toku",
            Some(t0 + 300.0),
            "[]",
            Some("sesja:S2"),
            t0 + 300.0,
        );
        dodaj_zadanie(
            &conn,
            "k:t1",
            "jarvo-web",
            "Strona OLX",
            "w_toku",
            Some(t0 + 100.0),
            "[]",
            Some("karta:t1"),
            t0 + 100.0,
        );
        dodaj_zadanie(
            &conn,
            "k:t3",
            "jarvo-ads",
            "Hasło do panelu",
            "pytanie",
            Some(t0 + 120.0),
            "[]",
            Some("karta:t3"),
            t0 + 120.0,
        );
        dodaj_zadanie(
            &conn,
            "p:stare",
            "jarvo",
            "Stare",
            "w_toku",
            Some(t0 - OKNO_S as f64 - 1.0),
            "[]",
            None,
            t0,
        );
        dodaj_zadanie(
            &conn,
            "p:gotowe",
            "jarvo",
            "Gotowe",
            "gotowe",
            Some(t0 + 50.0),
            "[]",
            None,
            t0 + 50.0,
        );
        dodaj_zadanie(
            &conn,
            "p:bez_startu",
            "jarvo",
            "Bez startu",
            "w_toku",
            None,
            "[]",
            Some(""),
            t0 + 100.0,
        );
        conn.close().unwrap();
        let wiersze = w_toku(&baza, &zbior(&["sesja:S1"]), teraz, &mut bez_przerwania()).unwrap();
        let id: Vec<String> = wiersze.iter().map(|w| w.id.tekst()).collect();
        assert_eq!(id, ["p:bez_startu", "k:t1", "k:t3", "p:p6"]);
        assert_eq!(wiersze[0].start_at, Wartosc::Null);
        assert_eq!(wiersze[0].klucz, Wartosc::Tekst(String::new()));
        assert_eq!(wiersze[1].agent, Wartosc::Tekst("jarvo-web".to_string()));
        assert_eq!(wiersze[1].start_at, Wartosc::Rzeczywista(t0 + 100.0));
        assert_eq!(wiersze[2].stan, Wartosc::Tekst("pytanie".to_string()));
        assert_eq!(wiersze[3].zasoby, Wartosc::Tekst("[]".to_string()));
        assert!(
            w_toku(
                &t.sciezka().join("brak.db"),
                &HashSet::new(),
                teraz,
                &mut bez_przerwania()
            )
            .unwrap()
            .is_empty()
        );
    }

    #[test]
    fn w_toku_ogranicza_do_dwunastu_i_sortuje_po_starcie() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        let conn = zrob_baze(&baza);
        let t0 = 1_800_000_000.0;
        for i in 0..15 {
            dodaj_zadanie(
                &conn,
                &format!("p:{i:02}"),
                "jarvo",
                &format!("Zadanie {i}"),
                "w_toku",
                Some(t0 + i as f64),
                "[]",
                None,
                t0 + i as f64,
            );
        }
        conn.close().unwrap();
        let wiersze = w_toku(&baza, &HashSet::new(), t0 + 100.0, &mut bez_przerwania()).unwrap();
        assert_eq!(wiersze.len(), MAKS_LINII);
        let id: Vec<String> = wiersze.iter().map(|w| w.id.tekst()).collect();
        let oczekiwane: Vec<String> = (0..MAKS_LINII).map(|i| format!("p:{i:02}")).collect();
        assert_eq!(id, oczekiwane);
    }

    #[test]
    fn w_toku_bledy_bazy_i_przerwanie_czekania() {
        let t = Katalog::nowy();
        let pusta = t.sciezka().join("pusta.db");
        let conn = Connection::open(&pusta).unwrap();
        conn.close().unwrap();
        let blad = w_toku(&pusta, &HashSet::new(), 0.0, &mut bez_przerwania()).unwrap_err();
        assert_eq!(blad.klasa, "sqlite3.OperationalError");
        assert!(blad.tekst.contains("no such table"), "{}", blad.tekst);

        let zly = t.sciezka().join("zly.db");
        fs::write(&zly, b"to nie jest baza sqlite").unwrap();
        let blad = w_toku(&zly, &HashSet::new(), 0.0, &mut bez_przerwania()).unwrap_err();
        assert_eq!(blad.klasa, "sqlite3.DatabaseError");
        assert!(blad.tekst.contains("not a database"), "{}", blad.tekst);

        let baza = t.sciezka().join("zablokowana.db");
        let conn = zrob_baze(&baza);
        conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let mut wywolania = 0usize;
        let mut przerwanie = || -> io::Result<()> {
            wywolania += 1;
            Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"))
        };
        let blad = w_toku(&baza, &HashSet::new(), 1_800_000_000.0, &mut przerwanie).unwrap_err();
        assert_eq!(blad.klasa, "OSError");
        assert!(wywolania >= 1);
        conn.execute_batch("ROLLBACK").unwrap();
        conn.close().unwrap();
    }

    #[test]
    fn zajete_zbiera_urzadzenia_w_oknie_i_pomija_wlasne() {
        let t = Katalog::nowy();
        let telefony = t.sciezka().join("stan").join("telefon-zadania.json");
        let t0 = 1_800_000_000.0;
        let teraz = t0 + 3700.0;
        let json = format!(
            "{{\"first\":{{\"klucz\":\"sesja:S1\",\"t\":{}}},\"pulpit\":{{\"klucz\":\"karta:t1\",\"t\":{}}},\
             \"second\":{{\"klucz\":\"sesja:TG1\",\"t\":{}}},\"third\":{{\"klucz\":\"sesja:STARA\",\"t\":{}}},\
             \"zly\":{{\"klucz\":\"sesja:X\",\"t\":\"nie\"}},\"przyszlosc\":{{\"klucz\":\"sesja:F\",\"t\":{}}},\
             \"nie_slownik\":5,\"tekstowy\":{{\"klucz\":\"\",\"t\":\"{}\"}},\
             \"granica\":{{\"klucz\":\"sesja:G\",\"t\":{}}}}}",
            t0 + 3650.0,
            t0 + 3600.0,
            t0 + 3690.0,
            t0 - 5000.0,
            t0 + 3800.0,
            t0 + 3695.0,
            t0 + 3100.0
        );
        zapisz_json(&telefony, &json);
        let wynik = zajete(&telefony, &zbior(&["sesja:S1"]), teraz).unwrap();
        let nazwy: Vec<&str> = wynik.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(nazwy, vec!["pulpit", "telefon:second", "telefon:tekstowy"]);
        assert_eq!(wynik[0].1, ("karta:t1".to_string(), t0 + 3600.0));
        assert_eq!(wynik[1].1, ("sesja:TG1".to_string(), t0 + 3690.0));
        assert_eq!(wynik[2].1, (String::new(), t0 + 3695.0));
        assert!(
            zajete(&t.sciezka().join("brak.json"), &HashSet::new(), teraz)
                .unwrap()
                .is_empty()
        );
        zapisz_json(&telefony, "{nie-json");
        assert!(zajete(&telefony, &HashSet::new(), teraz).unwrap().is_empty());
        zapisz_json(&telefony, "[]");
        assert!(zajete(&telefony, &HashSet::new(), teraz).unwrap().is_empty());
        zapisz_json(&telefony, "{\"a\":{\"t\":0}}");
        let wynik = zajete(&telefony, &HashSet::new(), 10.0).unwrap();
        assert_eq!(wynik, vec![("telefon:a".to_string(), (String::new(), 0.0))]);
        let wynik = zajete(&telefony, &HashSet::new(), 601.0).unwrap();
        assert!(wynik.is_empty());
    }

    #[test]
    fn zajete_czyta_json_jak_python_nan_infinity_i_duze_liczby() {
        let t = Katalog::nowy();
        let telefony = t.sciezka().join("telefon-zadania.json");
        let duza = "1".repeat(400);
        let json = format!(
            "{{\"nan_klucz\":{{\"klucz\":NaN,\"t\":100.0}},\"inf\":{{\"klucz\":\"sesja:I\",\"t\":Infinity}},\
             \"duzy\":{{\"klucz\":\"sesja:D\",\"t\":1e400}},\"tekst_inf\":{{\"klucz\":\"sesja:TI\",\"t\":\"Infinity\"}},\
             \"duza_calkowita\":{{\"klucz\":{duza},\"t\":100.0}},\
             \"dobry\":{{\"klucz\":\"sesja:OK\",\"t\":100.0,\"extra\":-Infinity}},\
             \"powtorzony\":{{\"klucz\":\"sesja:1\",\"t\":10.0}},\
             \"powtorzony\":{{\"klucz\":\"sesja:2\",\"t\":20.0}}}}"
        );
        zapisz_json(&telefony, &json);
        let wynik = zajete(&telefony, &zbior(&["nan"]), 200.0).unwrap();
        let nazwy: Vec<&str> = wynik.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            nazwy,
            vec!["telefon:duza_calkowita", "telefon:dobry", "telefon:powtorzony"]
        );
        assert_eq!(wynik[0].1, (duza.clone(), 100.0));
        assert_eq!(wynik[1].1, ("sesja:OK".to_string(), 100.0));
        assert_eq!(wynik[2].1, ("sesja:2".to_string(), 20.0));

        let json = format!("{{\"x\":{{\"klucz\":\"sesja:X\",\"t\":{duza}}}}}");
        zapisz_json(&telefony, &json);
        let blad = zajete(&telefony, &HashSet::new(), 200.0).unwrap_err();
        assert_eq!(blad.klasa, "OverflowError");
        assert_eq!(blad.tekst, "int too large to convert to float");
    }

    #[test]
    fn zajete_zamienia_klucz_na_str_jak_python() {
        let t = Katalog::nowy();
        let telefony = t.sciezka().join("telefon-zadania.json");
        zapisz_json(
            &telefony,
            "{\"a\":{\"klucz\":\"x\",\"klucz\":1.5,\"t\":10},\"b\":{\"klucz\":true,\"t\":10},\
             \"c\":{\"klucz\":[1,\"a\"],\"t\":10},\"d\":{\"klucz\":{\"a\":NaN},\"t\":10},\
             \"e\":{\"klucz\":-0.0,\"t\":10},\"f\":{\"klucz\":\"\\ud83d\\ude00\",\"t\":10}}",
        );
        let wynik = zajete(&telefony, &HashSet::new(), 100.0).unwrap();
        let klucze: Vec<&str> = wynik.iter().map(|(_, (k, _))| k.as_str()).collect();
        assert_eq!(klucze, vec!["1.5", "True", "[1, 'a']", "{'a': nan}", "", "😀"]);
        assert!(wynik.iter().all(|(_, (_, t))| *t == 10.0));
    }

    #[test]
    fn parsuj_json_jak_python() {
        assert!(parsuj_json("01").is_none());
        assert!(parsuj_json("1.").is_none());
        assert!(parsuj_json(".5").is_none());
        assert!(parsuj_json("+1").is_none());
        assert!(parsuj_json("1e").is_none());
        assert!(parsuj_json("{\"a\":1,}").is_none());
        assert!(parsuj_json("[1,]").is_none());
        assert!(parsuj_json("\"\\x\"").is_none());
        assert!(parsuj_json("\"\u{1}\"").is_none());
        assert!(parsuj_json("\u{feff}{}").is_none());
        assert_eq!(parsuj_json("-0"), Some(Json::Calkowita("0".to_string())));
        assert_eq!(parsuj_json("1e400"), Some(Json::Rzeczywista(f64::INFINITY)));
        assert_eq!(parsuj_json("-1e400"), Some(Json::Rzeczywista(f64::NEG_INFINITY)));
        assert!(matches!(parsuj_json("NaN"), Some(Json::Rzeczywista(f)) if f.is_nan()));
        assert_eq!(parsuj_json("\"\\ud83d\\ude00\""), Some(Json::Tekst("😀".to_string())));
        assert_eq!(parsuj_json("\"\\u0041\\n\\/\""), Some(Json::Tekst("A\n/".to_string())));
        assert_eq!(
            parsuj_json("{\"a\":1,\"b\":2,\"a\":3}"),
            Some(Json::Obiekt(vec![
                ("a".to_string(), Json::Calkowita("3".to_string())),
                ("b".to_string(), Json::Calkowita("2".to_string())),
            ]))
        );
    }

    #[test]
    fn parsuj_zasoby_czyta_tekst_i_bajty_jak_json_loads() {
        assert_eq!(parsuj_zasoby(&Wartosc::Null).unwrap(), Vec::<String>::new());
        assert_eq!(
            parsuj_zasoby(&Wartosc::Tekst(String::new())).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            parsuj_zasoby(&Wartosc::Tekst(
                "[\"a\", NaN, Infinity, 1e400, 123456789012345678901234567890]".to_string()
            ))
            .unwrap(),
            vec!["a"]
        );
        assert_eq!(
            parsuj_zasoby(&Wartosc::Tekst("{\"a\": NaN, \"b\": Infinity}".to_string())).unwrap(),
            vec!["a", "b"]
        );
        let utf8_bom: Vec<u8> = [0xef, 0xbb, 0xbf].into_iter().chain("[\"a\"]".bytes()).collect();
        assert_eq!(parsuj_zasoby(&Wartosc::Bajty(utf8_bom)).unwrap(), vec!["a"]);
        let utf16_le_bom: Vec<u8> = [0xff, 0xfe]
            .into_iter()
            .chain("[\"b\"]".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(parsuj_zasoby(&Wartosc::Bajty(utf16_le_bom)).unwrap(), vec!["b"]);
        let utf16_be_bez_bom: Vec<u8> = "[\"c\"]".encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert_eq!(parsuj_zasoby(&Wartosc::Bajty(utf16_be_bez_bom)).unwrap(), vec!["c"]);
        let utf32_be_bom: Vec<u8> = [0x00, 0x00, 0xfe, 0xff]
            .into_iter()
            .chain("[\"d\"]".chars().flat_map(|z| u32::from(z).to_be_bytes()))
            .collect();
        assert_eq!(parsuj_zasoby(&Wartosc::Bajty(utf32_be_bom)).unwrap(), vec!["d"]);
        assert_eq!(
            parsuj_zasoby(&Wartosc::Tekst("NaN".to_string())).unwrap_err(),
            BladFloty::nowy("TypeError", "'float' object is not iterable")
        );
    }

    #[test]
    fn blok_jak_w_pytest_z_wlasna_sesja_i_urzadzeniami() {
        let t = Katalog::nowy();
        let (baza, telefony, t0) = swiat_z_pytest(&t);
        let teraz = t0 + 3700.0;
        let wynik = blok(
            &baza,
            &telefony,
            "jarvo",
            &zbior(&["sesja:S1"]),
            teraz,
            &mut bez_przerwania(),
        )
        .unwrap();
        let linie: Vec<&str> = wynik.lines().collect();
        assert_eq!(linie[0], NAGLOWEK);
        assert!(linie.len() <= MAKS_LINII);
        let g60 = godz(t0 + 60.0).unwrap();
        let g100 = godz(t0 + 100.0).unwrap();
        let g120 = godz(t0 + 120.0).unwrap();
        let g300 = godz(t0 + 300.0).unwrap();
        let g3690 = godz(t0 + 3690.0).unwrap();
        assert!(
            linie
                .iter()
                .any(|l| *l == format!("jarvo-web · Strona OLX · od {g100} · pulpit"))
        );
        assert!(
            linie
                .iter()
                .any(|l| *l == format!("jarvo-ads · Hasło do panelu (czeka na odpowiedź) · od {g120}"))
        );
        assert!(
            linie
                .iter()
                .any(|l| *l == format!("jarvo (twoja inna rozmowa) · Wyślij SMS do Michała · od {g300}"))
        );
        assert!(linie.iter().any(|l| *l
            == format!("telefon:second · zajęty przez inne zadanie (sesja:TG1) · ostatni krok {g3690}")));
        assert!(
            linie
                .iter()
                .all(|l| !l.contains("Znajdź 5 ofert") && !l.contains("i jeszcze ceny"))
        );
        assert!(
            linie
                .iter()
                .all(|l| !l.contains("telefon:first") && !l.contains("third"))
        );
        #[cfg(unix)]
        {
            assert_eq!(g60, "10:01");
            assert_eq!(g100, "10:01");
            assert_eq!(g120, "10:02");
            assert_eq!(g300, "10:05");
        }

        let wynik = blok(
            &baza,
            &telefony,
            "jarvo-web",
            &HashSet::new(),
            teraz,
            &mut bez_przerwania(),
        )
        .unwrap();
        assert!(
            wynik
                .lines()
                .any(|l| l == format!("jarvo · Znajdź 5 ofert OLX na telefonie · od {g60} · telefon:first"))
        );

        let wynik = blok(
            &baza,
            &telefony,
            "jarvo-web",
            &zbior(&["karta:t1"]),
            teraz,
            &mut bez_przerwania(),
        )
        .unwrap();
        assert!(!wynik.contains("Strona OLX"));
        assert!(!wynik.contains("pulpit"));

        assert_eq!(
            blok(
                &baza.with_file_name("brak.db"),
                &telefony.with_file_name("brak.json"),
                "jarvo",
                &HashSet::new(),
                teraz,
                &mut bez_przerwania(),
            )
            .unwrap(),
            ""
        );
    }

    #[test]
    fn blok_dwie_sesje_jak_w_pytest() {
        let t = Katalog::nowy();
        let (baza, telefony, t0) = swiat_z_pytest(&t);
        let teraz = t0 + 3700.0;
        let linie = blok(
            &baza,
            &telefony,
            "jarvo",
            &zbior(&["sesja:S2"]),
            teraz,
            &mut bez_przerwania(),
        )
        .unwrap();
        let linie: Vec<&str> = linie.lines().collect();
        let g60 = godz(t0 + 60.0).unwrap();
        assert!(linie.iter().any(|l| *l
            == format!("jarvo (twoja inna rozmowa) · Znajdź 5 ofert OLX na telefonie · od {g60} · telefon:first")));
        assert!(
            linie
                .iter()
                .any(|l| *l == format!("jarvo (twoja inna rozmowa) · i jeszcze ceny · od {g60} · telefon:first"))
        );
        assert!(linie.iter().all(|l| !l.contains("Wyślij SMS do Michała")));
        assert!(linie.iter().all(|l| !l.starts_with("telefon:first ·")));

        let json = format!("{{\"first\":{{\"klucz\":\"sesja:S2\",\"t\":{}}}}}", t0 + 3710.0);
        zapisz_json(&telefony, &json);
        let linie = blok(
            &baza,
            &telefony,
            "jarvo",
            &zbior(&["sesja:S1"]),
            t0 + 3715.0,
            &mut bez_przerwania(),
        )
        .unwrap();
        let g300 = godz(t0 + 300.0).unwrap();
        assert!(linie.lines().any(|l| l
            == format!("jarvo (twoja inna rozmowa) · Wyślij SMS do Michała · od {g300} · telefon:first")));
    }

    #[test]
    fn blok_ogranicza_linie_do_maks_linii_i_radzi_sobie_z_pustym() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        let conn = zrob_baze(&baza);
        let t0 = 1_800_000_000.0;
        for i in 0..15 {
            let klucz = format!("p:{i:02}");
            dodaj_zadanie(
                &conn,
                &klucz,
                "jarvo-web",
                &format!("Zadanie {i}"),
                "w_toku",
                Some(t0 + i as f64),
                "[]",
                Some(klucz.as_str()),
                t0 + i as f64,
            );
        }
        conn.close().unwrap();
        let telefony = t.sciezka().join("brak.json");
        let tekst = blok(
            &baza,
            &telefony,
            "jarvo",
            &HashSet::new(),
            t0 + 100.0,
            &mut bez_przerwania(),
        )
        .unwrap();
        let linie: Vec<&str> = tekst.lines().collect();
        assert_eq!(linie.len(), MAKS_LINII);
        assert_eq!(linie[0], NAGLOWEK);
        let g0 = godz(t0).unwrap();
        assert!(linie.iter().any(|l| *l == format!("jarvo-web · Zadanie 0 · od {g0}")));
        assert!(!tekst.contains("Zadanie 14"));
        let tylko_wlasne: HashSet<String> = (0..15).map(|i| format!("p:{i:02}")).collect();
        let tekst = blok(
            &baza,
            &telefony,
            "jarvo",
            &tylko_wlasne,
            t0 + 100.0,
            &mut bez_przerwania(),
        )
        .unwrap();
        assert_eq!(tekst, "");
    }

    #[test]
    fn blok_zasoby_tekstowe_i_bledy_wartosci() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        let conn = zrob_baze(&baza);
        let t0 = 1_800_000_000.0;
        dodaj_zadanie(
            &conn,
            "p:tekst",
            "jarvo",
            "Tytuł",
            "w_toku",
            Some(t0 + 60.0),
            "\"abc\"",
            None,
            t0 + 60.0,
        );
        dodaj_zadanie(
            &conn,
            "p:zle",
            "jarvo",
            "Tytuł",
            "w_toku",
            Some(t0 + 120.0),
            "nie-json",
            None,
            t0 + 120.0,
        );
        conn.close().unwrap();
        let telefony = t.sciezka().join("brak.json");
        let tekst = blok(
            &baza,
            &telefony,
            "jarvo",
            &HashSet::new(),
            t0 + 100.0,
            &mut bez_przerwania(),
        )
        .unwrap();
        assert!(tekst.contains("a, b, c"));
        assert!(tekst.contains("Tytuł"));
        assert_eq!(tekst.lines().filter(|l| l.contains("Tytuł")).count(), 2);

        let conn = Connection::open(&baza).unwrap();
        conn.execute("UPDATE zadania SET zasoby = '5' WHERE id = 'p:tekst'", [])
            .unwrap();
        conn.close().unwrap();
        let blad = blok(
            &baza,
            &telefony,
            "jarvo",
            &HashSet::new(),
            t0 + 100.0,
            &mut bez_przerwania(),
        )
        .unwrap_err();
        assert_eq!(blad.klasa, "TypeError");
        assert_eq!(blad.tekst, "'int' object is not iterable");

        let conn = Connection::open(&baza).unwrap();
        conn.execute(
            "UPDATE zadania SET start_at = 'nie', zasoby = '[]' WHERE id = 'p:tekst'",
            [],
        )
        .unwrap();
        conn.close().unwrap();
        let blad = blok(
            &baza,
            &telefony,
            "jarvo",
            &HashSet::new(),
            t0 + 100.0,
            &mut bez_przerwania(),
        )
        .unwrap_err();
        assert_eq!(blad.klasa, "ValueError");
        assert_eq!(blad.tekst, "could not convert string to float: 'nie'");
    }

    #[cfg(unix)]
    const TEST_SIGINT: &str = "w_toku_przerywa_czekanie_prawdziwym_sygnalem_sigint";
    #[cfg(unix)]
    const ZMIENNA_SIGINT: &str = "JARVO_WIEDZA_FLOTA_TERAZ_TEST_SIGINT";

    #[cfg(unix)]
    fn sigint_dziecko() {
        use std::sync::atomic::Ordering;
        struct PrzywrocHandler(libc::sighandler_t);
        impl Drop for PrzywrocHandler {
            fn drop(&mut self) {
                // SAFETY: przywracamy poprzednią obsługę SIGINT.
                unsafe {
                    libc::signal(libc::SIGINT, self.0);
                }
            }
        }
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        let conn = zrob_baze(&baza);
        conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
        PRZERWANE_SIGINT.store(false, Ordering::SeqCst);
        // SAFETY: `obsluz_sigint` tylko ustawia atomową flagę, więc nadaje się do obsługi sygnału.
        let poprzedni = unsafe { libc::signal(libc::SIGINT, obsluz_sigint as *const () as libc::sighandler_t) };
        let _przywroc = PrzywrocHandler(poprzedni);
        let watek = thread::spawn(|| {
            thread::sleep(Duration::from_millis(30));
            // SAFETY: wysyłamy SIGINT do własnego procesu potomnego.
            unsafe {
                libc::kill(libc::getpid(), libc::SIGINT);
            }
        });
        let poczatek = Instant::now();
        let mut przerwanie = || -> io::Result<()> {
            if PRZERWANE_SIGINT.load(Ordering::SeqCst) {
                Err(io::Error::new(io::ErrorKind::Interrupted, "SIGINT"))
            } else {
                Ok(())
            }
        };
        let blad = w_toku(&baza, &HashSet::new(), 1_800_000_000.0, &mut przerwanie).unwrap_err();
        let czas = poczatek.elapsed();
        watek.join().unwrap();
        assert_eq!(blad.klasa, "OSError");
        assert!(PRZERWANE_SIGINT.load(Ordering::SeqCst));
        assert!(czas < Duration::from_millis(400), "{czas:?}");
        conn.execute_batch("ROLLBACK").unwrap();
        conn.close().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn w_toku_przerywa_czekanie_prawdziwym_sygnalem_sigint() {
        // Obsługa sygnału i SIGINT działają w osobnym procesie potomnym, żeby nie zmieniać
        // ustawień sygnałów procesu, w którym równolegle biegną inne testy.
        if std::env::var_os(ZMIENNA_SIGINT).is_some() {
            sigint_dziecko();
            return;
        }
        let wyjscie = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--test-threads=1", TEST_SIGINT])
            .env(ZMIENNA_SIGINT, "1")
            .output()
            .unwrap();
        assert!(
            wyjscie.status.success(),
            "proces potomny zakończył się błędem: {}\nstdout:\n{}\nstderr:\n{}",
            wyjscie.status,
            String::from_utf8_lossy(&wyjscie.stdout),
            String::from_utf8_lossy(&wyjscie.stderr)
        );
    }

    #[test]
    fn blok_przerywa_czekanie_na_zablokowanej_bazie() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        let conn = zrob_baze(&baza);
        conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let mut wywolania = 0usize;
        let mut przerwanie = || -> io::Result<()> {
            wywolania += 1;
            Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"))
        };
        let blad = blok(
            &baza,
            &t.sciezka().join("brak.json"),
            "jarvo",
            &HashSet::new(),
            1_800_000_000.0,
            &mut przerwanie,
        )
        .unwrap_err();
        assert_eq!(blad.klasa, "OSError");
        assert!(wywolania >= 1);
        conn.execute_batch("ROLLBACK").unwrap();
        conn.close().unwrap();
    }
}
