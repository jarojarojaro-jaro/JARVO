//! Podagenci sesji omp rozmówców (Operator, Kernel) na żywo w panelu (docs/HQ.md „Podagenci omp”).
//!
//! Ślad omp na dysku: sesja to `<sesje>/<znacznik>_<id>.jsonl`, jej podagenci leżą w katalogu o tej samej nazwie
//! bez `.jsonl`: `<Nazwa>.jsonl` (transkrypt), `<Nazwa>.md` i pusty `.<Nazwa>.jsonl.lock.os`. Stan podagenta
//! wynika z ostatnich wpisów transkryptu czytanych od ostatniego przeczytanego bajtu. Bez inotify gorące
//! transkrypty są sprawdzane w każdym tiku, a pozostałe po kawałku (cały katalog w ZIMNE_OBIEG_S). Proces omp
//! zabity bez `session_exit` zostawia „pracuje”, więc cisza CISZA_S sprawdza `/proc/<pid>/fd`.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::blad::{Blad, Rodzaj};

/// Wspólny stan podagenta: rdzeń i obiekt Pythona widzą tę samą wartość.
pub type WspolnyPodagent = Arc<Mutex<Podagent>>;
/// Wspólny deskryptor inotify: zamknięcie z Pythona zamyka obserwację katalogu.
pub type WspolnyInotify = Arc<Mutex<Inotify>>;
/// Wspólny katalog podagentów: czujnik i obiekt Pythona widzą ten sam stan.
pub type WspolnyKatalog = Arc<Mutex<Katalog>>;

fn zablokuj<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub const GORACE_S: f64 = 600.0;
pub const ZIMNE_OBIEG_S: f64 = 1.0;
pub const PO_KONCU_S: f64 = 20.0;
pub const POMOCNICY_S: f64 = 2.0;
pub const STARY_S: f64 = 6.0 * 3600.0;
pub const CISZA_S: f64 = 120.0;
pub const SPRAWDZ_S: f64 = 60.0;
pub const BEZ_PROC_S: f64 = 3.0 * 3600.0;
pub const ZIARNO_S: f64 = 2.0;
pub const OKNO_START: usize = 64 * 1024;
pub const OKNO_MAKS: usize = 4 * 1024 * 1024;
pub const GLOWA: usize = 4096;
pub const PRZOD: usize = 1024;
pub const TYL: usize = 4096;

pub const WZOR_NAZWY: &str = r"[A-Za-z][A-Za-z0-9_-]{0,63}";
pub const WZOR_TYP: &[u8] = br#"^\{"type": ?"([a-z_]+)"(?:, ?"customType": ?"([A-Za-z_]+)")?"#;
pub const WZOR_ROLA: &[u8] = br#""message": ?\{"role": ?"([A-Za-z]+)""#;
pub const WZOR_STOP: &[u8] = br#""stopReason": ?"([A-Za-z]+)""#;
pub const WZOR_NARZ: &[u8] = br#""toolName": ?"([A-Za-z0-9_.:-]{1,64})""#;
pub const WZOR_MODEL: &[u8] = br#""model": ?"([A-Za-z0-9_./:@-]{1,80})""#;
pub const WZOR_POZIOM: &[u8] = br#""thinkingLevel": ?"([a-z]{1,12})""#;
pub const WZOR_CZAS: &[u8] = br#""(?:timestamp|recordedAt)": ?"(\d{4}-\d\d-\d\dT[0-9:.]+Z?)""#;

pub const POMIN: [&str; 1] = ["changes"];
pub const KONIEC: [&str; 3] = ["gotowe", "przerwany", "blad"];

pub const MODIFY: u32 = 0x2;
pub const MOVED_FROM: u32 = 0x40;
pub const MOVED_TO: u32 = 0x80;
pub const CREATE: u32 = 0x100;
pub const DELETE: u32 = 0x200;
pub const DELETE_SELF: u32 = 0x400;
pub const MOVE_SELF: u32 = 0x800;
pub const Q_OVERFLOW: u32 = 0x4000;
pub const IGNORED: u32 = 0x8000;

/// Skaner nazw w katalogu (Python `os.scandir` albo `std::fs::read_dir` w testach).
pub type Skanuj<'a, E> = &'a mut dyn FnMut(&str) -> Result<Option<Vec<String>>, E>;

/// `(i-węzeł, rozmiar, mtime_ns)` z `stat` transkryptu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Syg {
    pub ino: u64,
    pub rozmiar: i64,
    pub mtime_ns: i64,
}

/// Wartość widoku podagenta, także wpisów pomocników z innych narzędzi.
#[derive(Debug, Clone)]
pub enum Wartosc {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Lista(Vec<Wartosc>),
    Slownik(Vec<(String, Wartosc)>),
}

impl PartialEq for Wartosc {
    fn eq(&self, other: &Self) -> bool {
        use Wartosc::{Bool, Float, Int, Lista, None, Slownik, Str};
        match (self, other) {
            (None, None) => true,
            (Bool(a), Bool(b)) => a == b,
            (Int(a), Int(b)) => a == b,
            (Float(a), Float(b)) => a == b,
            (Str(a), Str(b)) => a == b,
            (Lista(a), Lista(b)) => a == b,
            (Slownik(a), Slownik(b)) => {
                a.len() == b.len() && a.iter().all(|(k, v)| b.iter().any(|(k2, v2)| k == k2 && v == v2))
            }
            (Bool(a), Int(b)) | (Int(b), Bool(a)) => i64::from(*a) == *b,
            (Bool(a), Float(b)) | (Float(b), Bool(a)) => (if *a { 1.0 } else { 0.0 }) == *b,
            (Int(a), Float(b)) | (Float(b), Int(a)) => (*a as f64) == *b,
            _ => false,
        }
    }
}

/// Widok podagenta do panelu: pola w kolejności słownika z Pythona.
#[derive(Debug, Clone, PartialEq)]
pub struct Widok {
    pub nazwa: String,
    pub stan: Option<String>,
    pub faza: String,
    pub narzedzie: String,
    pub od: Option<f64>,
    pub koniec: Option<f64>,
    pub model: Option<String>,
    pub poziom: Option<String>,
}

impl Widok {
    pub fn do_wartosci(&self) -> Wartosc {
        let mut pola = vec![
            ("nazwa".to_string(), Wartosc::Str(self.nazwa.clone())),
            (
                "stan".to_string(),
                self.stan.as_ref().map_or(Wartosc::None, |s| Wartosc::Str(s.clone())),
            ),
            ("faza".to_string(), Wartosc::Str(self.faza.clone())),
            ("narzedzie".to_string(), Wartosc::Str(self.narzedzie.clone())),
            ("od".to_string(), self.od.map_or(Wartosc::None, Wartosc::Float)),
            ("koniec".to_string(), self.koniec.map_or(Wartosc::None, Wartosc::Float)),
        ];
        if let Some(model) = &self.model {
            pola.push(("model".to_string(), Wartosc::Str(model.clone())));
            if let Some(poziom) = &self.poziom {
                pola.push(("poziom".to_string(), Wartosc::Str(poziom.clone())));
            }
        }
        Wartosc::Slownik(pola)
    }
}

/// Stan jednego podagenta z ogona transkryptu.
#[derive(Debug, Clone, PartialEq)]
pub struct Podagent {
    pub nazwa: String,
    pub sciezka: String,
    pub syg: Option<Syg>,
    pub bajt: i64,
    pub stan: Option<String>,
    pub faza: String,
    pub narzedzie: String,
    pub od: Option<f64>,
    pub koniec: Option<f64>,
    pub ruch: f64,
    pub glowa: bool,
    pub zauwazony: f64,
    pub model: String,
    pub poziom: String,
}

impl Podagent {
    pub fn nowy(nazwa: String, sciezka: String) -> Self {
        Podagent {
            nazwa,
            sciezka,
            syg: None,
            bajt: 0,
            stan: None,
            faza: String::new(),
            narzedzie: String::new(),
            od: None,
            koniec: None,
            ruch: 0.0,
            glowa: false,
            zauwazony: 0.0,
            model: String::new(),
            poziom: String::new(),
        }
    }

    /// Jeden wpis transkryptu (pełna linia, bez `\n`) do stanu: tylko początek i koniec linii.
    pub fn linia(&mut self, ln: &[u8], ruch: f64) {
        let przod = if ln.len() > PRZOD { &ln[..PRZOD] } else { ln };
        let Some((typ, rodzaj)) = dopasuj_typ(przod) else {
            return;
        };
        if typ == b"custom" {
            if rodzaj == Some(b"tool_execution_start".as_slice()) {
                let nazwa = szukaj_pola(przod, b"\"toolName\":", Some(64), dozwolone_narz, false)
                    .map(|b| String::from_utf8_lossy(b).into_owned());
                self.pracuje("narzedzie", nazwa);
            } else if rodzaj == Some(b"session_exit".as_slice()) && self.stan.as_deref() == Some("pracuje") {
                let zrodlo = if ln.len() <= TYL { ln } else { przod };
                let kiedy = match szukaj_czas(zrodlo) {
                    Some(g) => epoka(Some(g)),
                    None => Some(ruch),
                };
                self.koniec("przerwany", kiedy);
            }
            return;
        }
        if typ == b"custom_message" {
            self.pracuje("model", None);
            return;
        }
        if typ == b"model_change" {
            self.ustaw_model(ln);
            return;
        }
        if typ == b"thinking_level_change" {
            let tyl = if ln.len() > TYL { &ln[ln.len() - TYL..] } else { ln };
            if let Some(m) = szukaj_pola(tyl, b"\"thinkingLevel\":", Some(12), |b| b.is_ascii_lowercase(), false) {
                self.poziom = String::from_utf8_lossy(m).into_owned();
            }
            return;
        }
        if typ == b"session" {
            if self.od.is_none() {
                self.od = match szukaj_czas(przod) {
                    Some(g) => epoka(Some(g)),
                    None => None,
                };
            }
            self.glowa = true;
            if self.stan.is_none() {
                self.pracuje("model", None);
            }
            return;
        }
        if typ != b"message" {
            return;
        }
        let rola = szukaj_rola(przod).unwrap_or(b"");
        if rola != b"assistant" {
            if rola == b"toolResult" || rola == b"user" || rola == b"developer" || rola == b"bashExecution" {
                self.pracuje("model", None);
            }
            return;
        }
        let tyl = if ln.len() > TYL { &ln[ln.len() - TYL..] } else { ln };
        let stop = szukaj_pola(tyl, b"\"stopReason\":", None, |b| b.is_ascii_alphabetic(), true).unwrap_or(b"");
        if stop == b"stop" || stop == b"aborted" || stop == b"error" {
            let kiedy = match szukaj_czas(przod) {
                Some(g) => epoka(Some(g)),
                None => Some(ruch),
            };
            let stan = if stop == b"stop" {
                "gotowe"
            } else if stop == b"aborted" {
                "przerwany"
            } else {
                "blad"
            };
            self.koniec(stan, kiedy);
        } else {
            self.pracuje("model", None);
        }
    }

    pub fn ustaw_model(&mut self, ln: &[u8]) {
        let tyl = if ln.len() > TYL { &ln[ln.len() - TYL..] } else { ln };
        if let Some(m) = szukaj_pola(tyl, b"\"model\":", Some(80), dozwolone_model, false) {
            self.model = String::from_utf8_lossy(m).into_owned();
        }
    }

    pub fn pracuje(&mut self, faza: &str, narzedzie: Option<String>) {
        self.stan = Some("pracuje".to_string());
        self.faza = faza.to_string();
        self.koniec = None;
        self.zauwazony = 0.0;
        if let Some(n) = narzedzie {
            self.narzedzie = n;
        }
    }

    pub fn koniec(&mut self, stan: &str, kiedy: Option<f64>) {
        self.stan = Some(stan.to_string());
        self.faza.clear();
        self.koniec = kiedy;
    }

    pub fn widok(&self) -> Widok {
        let od = opcjonalne_round(self.od);
        let koniec = opcjonalne_round(self.koniec);
        let model = if self.model.is_empty() {
            None
        } else {
            Some(self.model.clone())
        };
        let poziom = if model.is_some() && !self.poziom.is_empty() {
            Some(self.poziom.clone())
        } else {
            None
        };
        Widok {
            nazwa: self.nazwa.clone(),
            stan: self.stan.clone(),
            faza: self.faza.clone(),
            narzedzie: self.narzedzie.clone(),
            od,
            koniec,
            model,
            poziom,
        }
    }
}

fn opcjonalne_round(v: Option<f64>) -> Option<f64> {
    match v {
        Some(x) if x != 0.0 => Some(zaokraglij_3(x)),
        _ => None,
    }
}

/// `round(x, 3)` z Pythona: poprawnie zaokrąglona liczba dziesiętna, remisy parzyste.
fn zaokraglij_3(v: f64) -> f64 {
    if !v.is_finite() || v.fract() == 0.0 {
        return v;
    }
    match format!("{v:.3}").parse::<f64>() {
        Ok(0.0) => {
            if v.is_sign_negative() {
                -0.0
            } else {
                0.0
            }
        }
        Ok(x) => x,
        Err(_) => v,
    }
}

/// Pełne linie z kawałka i liczba bajtów do nich (z `\n`); `z_przodu` = kawałek zaczyna się w środku linii.
pub fn linie(dane: &[u8], z_przodu: bool) -> (Vec<Vec<u8>>, usize) {
    let Some(koniec) = dane.iter().rposition(|&b| b == b'\n') else {
        return (Vec::new(), 0);
    };
    let poczatek = if z_przodu {
        dane.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1)
    } else {
        0
    };
    if poczatek > koniec {
        return (Vec::new(), koniec + 1);
    }
    let linie = dane[poczatek..koniec]
        .split(|&b| b == b'\n')
        .filter(|x| !x.is_empty())
        .map(|x| x.to_vec())
        .collect();
    (linie, koniec + 1)
}

/// `datetime.datetime.fromisoformat` (Python 3.11+) z czasem naiwnym jako UTC.
pub fn epoka(surowy: Option<&[u8]>) -> Option<f64> {
    let bajty = surowy?;
    if bajty.is_empty() || !bajty.is_ascii() {
        return None;
    }
    let zamienione;
    let bajty = if bajty.contains(&b'Z') {
        let mut wynik = Vec::with_capacity(bajty.len() + 5);
        for &c in bajty {
            if c == b'Z' {
                wynik.extend_from_slice(b"+00:00");
            } else {
                wynik.push(c);
            }
        }
        zamienione = wynik;
        zamienione.as_slice()
    } else {
        bajty
    };
    let (rok, mies, dzien, czas, offset_us) = parsuj_iso(bajty)?;
    let dni = dni_od_1970(rok, mies, dzien);
    let lokal_us = (dni * 86400 + czas.godz * 3600 + czas.min * 60 + czas.sek) * 1_000_000 + czas.mik;
    let total_us = lokal_us - offset_us;
    Some(total_us as f64 / 1_000_000.0)
}

fn parsuj_iso(b: &[u8]) -> Option<(i64, i64, i64, Czas, i64)> {
    let mut i = 0usize;
    let (rok, mies, dzien) = parsuj_date(b, &mut i)?;
    let mut czas = Czas {
        godz: 0,
        min: 0,
        sek: 0,
        mik: 0,
    };
    let mut offset_us = 0i64;
    if i < b.len() {
        // Data i czas są rozdzielone dowolnym jednym znakiem.
        i += 1;
        if i >= b.len() {
            return None;
        }
        let (nowy_czas, nowy_i) = parsuj_czas(b, i)?;
        czas = nowy_czas;
        i = nowy_i;
        if b.get(i)
            .is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
        {
            i += 1;
            if i >= b.len() {
                return None;
            }
        }
        if i < b.len() {
            match b[i] {
                b'Z' => {
                    i += 1;
                    if i != b.len() {
                        return None;
                    }
                }
                b'+' | b'-' => {
                    offset_us = parsuj_strefe(b, &mut i)?;
                    if i != b.len() {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    }
    Some((rok, mies, dzien, czas, offset_us))
}

fn parsuj_date(b: &[u8], i: &mut usize) -> Option<(i64, i64, i64)> {
    if *i + 4 > b.len() {
        return None;
    }
    let rok = pobierz_liczbe(b, i, 4)?;
    if b.get(*i) == Some(&b'-') && b.get(*i + 1) == Some(&b'W') {
        *i += 2;
        let tydzien = pobierz_liczbe(b, i, 2)?;
        let mut dzien_tyg = 1i64;
        if b.get(*i) == Some(&b'-')
            && b.get(*i + 1).is_some_and(|c| (b'1'..=b'7').contains(c))
            && !b.get(*i + 2).is_some_and(u8::is_ascii_digit)
        {
            dzien_tyg = i64::from(b[*i + 1] - b'0');
            *i += 2;
        }
        return data_z_tygodnia_iso(rok, tydzien, dzien_tyg);
    }
    let (mies, dzien) = if b.get(*i) == Some(&b'-') {
        *i += 1;
        let mies = pobierz_liczbe(b, i, 2)?;
        if b.get(*i) != Some(&b'-') {
            return None;
        }
        *i += 1;
        let dzien = pobierz_liczbe(b, i, 2)?;
        (mies, dzien)
    } else if b.get(*i) == Some(&b'W') {
        *i += 1;
        let tydzien = pobierz_liczbe(b, i, 2)?;
        let mut dzien_tyg = 1i64;
        if let Some(&c) = b.get(*i)
            && c.is_ascii_digit()
        {
            if !(b'1'..=b'7').contains(&c) {
                return None;
            }
            dzien_tyg = i64::from(c - b'0');
            *i += 1;
        }
        return data_z_tygodnia_iso(rok, tydzien, dzien_tyg);
    } else {
        let mmdd = pobierz_liczbe(b, i, 4)?;
        (mmdd / 100, mmdd % 100)
    };
    if !(1..=9999).contains(&rok) || !(1..=12).contains(&mies) {
        return None;
    }
    if dzien < 1 || dzien > dni_w_miesiacu(rok, mies) {
        return None;
    }
    Some((rok, mies, dzien))
}

fn parsuj_czas(b: &[u8], start: usize) -> Option<(Czas, usize)> {
    let mut i = start;
    let godz = pobierz_liczbe(b, &mut i, 2)?;
    let mut min = 0i64;
    let mut sek = 0i64;
    let mut mik = 0i64;
    if b.get(i) == Some(&b':') {
        i += 1;
        min = pobierz_liczbe(b, &mut i, 2)?;
        if b.get(i) == Some(&b':') {
            i += 1;
            sek = pobierz_liczbe(b, &mut i, 2)?;
            if matches!(b.get(i), Some(b'.') | Some(b',')) {
                let (wart, nowy_i) = parsuj_ulamek(b, i + 1)?;
                mik = wart;
                i = nowy_i;
            }
        } else if matches!(b.get(i), Some(b'.') | Some(b',')) {
            let (wart, nowy_i) = parsuj_ulamek(b, i + 1)?;
            mik = wart;
            i = nowy_i;
        }
    } else if b.get(i).is_some_and(u8::is_ascii_digit) {
        min = pobierz_liczbe(b, &mut i, 2)?;
        if b.get(i).is_some_and(u8::is_ascii_digit) {
            sek = pobierz_liczbe(b, &mut i, 2)?;
            if matches!(b.get(i), Some(b'.') | Some(b',')) {
                let (wart, nowy_i) = parsuj_ulamek(b, i + 1)?;
                mik = wart;
                i = nowy_i;
            }
        } else if matches!(b.get(i), Some(b'.') | Some(b',')) {
            let (wart, nowy_i) = parsuj_ulamek(b, i + 1)?;
            mik = wart;
            i = nowy_i;
        }
    } else if matches!(b.get(i), Some(b'.') | Some(b',')) {
        let (wart, nowy_i) = parsuj_ulamek(b, i + 1)?;
        mik = wart;
        i = nowy_i;
    }
    if godz > 23 || min > 59 || sek > 59 || mik > 999_999 {
        return None;
    }
    Some((Czas { godz, min, sek, mik }, i))
}

fn parsuj_ulamek(b: &[u8], start: usize) -> Option<(i64, usize)> {
    let mut i = start;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return None;
    }
    let cyfry = &b[start..i];
    let mut mik = 0i64;
    for k in 0..6 {
        mik = mik * 10 + if k < cyfry.len() { i64::from(cyfry[k] - b'0') } else { 0 };
    }
    Some((mik, i))
}

fn parsuj_strefe(b: &[u8], i: &mut usize) -> Option<i64> {
    let znak = match b.get(*i) {
        Some(&b'+') => 1i64,
        Some(&b'-') => -1i64,
        _ => return None,
    };
    *i += 1;
    let godz = pobierz_liczbe(b, i, 2)?;
    let mut min = 0i64;
    let mut sek = 0i64;
    let mut mik = 0i64;
    if b.get(*i) == Some(&b':') {
        *i += 1;
        min = pobierz_liczbe(b, i, 2)?;
        if b.get(*i) == Some(&b':') {
            *i += 1;
            sek = pobierz_liczbe(b, i, 2)?;
            if matches!(b.get(*i), Some(b'.') | Some(b',')) {
                let (wart, nowy_i) = parsuj_ulamek(b, *i + 1)?;
                mik = wart;
                *i = nowy_i;
            }
        } else if matches!(b.get(*i), Some(b'.') | Some(b',')) {
            let (wart, nowy_i) = parsuj_ulamek(b, *i + 1)?;
            mik = wart;
            *i = nowy_i;
        }
    } else if b.get(*i).is_some_and(u8::is_ascii_digit) {
        min = pobierz_liczbe(b, i, 2)?;
        if b.get(*i).is_some_and(u8::is_ascii_digit) {
            sek = pobierz_liczbe(b, i, 2)?;
            if matches!(b.get(*i), Some(b'.') | Some(b',')) {
                let (wart, nowy_i) = parsuj_ulamek(b, *i + 1)?;
                mik = wart;
                *i = nowy_i;
            }
        } else if matches!(b.get(*i), Some(b'.') | Some(b',')) {
            let (wart, nowy_i) = parsuj_ulamek(b, *i + 1)?;
            mik = wart;
            *i = nowy_i;
        }
    } else if matches!(b.get(*i), Some(b'.') | Some(b',')) {
        let (wart, nowy_i) = parsuj_ulamek(b, *i + 1)?;
        mik = wart;
        *i = nowy_i;
    }
    let calkowite = (godz * 3600 + min * 60 + sek) * 1_000_000 + mik;
    let total = znak * calkowite;
    let limit = 24 * 3600 * 1_000_000i64;
    if total <= -limit || total >= limit {
        return None;
    }
    Some(total)
}

fn pobierz_liczbe(b: &[u8], i: &mut usize, ile: usize) -> Option<i64> {
    if *i + ile > b.len() {
        return None;
    }
    let mut wart = 0i64;
    for &c in &b[*i..*i + ile] {
        if !c.is_ascii_digit() {
            return None;
        }
        wart = wart * 10 + i64::from(c - b'0');
    }
    *i += ile;
    Some(wart)
}

struct Czas {
    godz: i64,
    min: i64,
    sek: i64,
    mik: i64,
}

fn jest_przestepny(rok: i64) -> bool {
    (rok % 4 == 0 && rok % 100 != 0) || rok % 400 == 0
}

fn dzien_tygodnia_od_dni(dni: i64) -> i64 {
    (dni + 3).rem_euclid(7) + 1
}

fn rok_ma_53_tygodnie(rok: i64) -> bool {
    let dzien = dzien_tygodnia_od_dni(dni_od_1970(rok, 1, 1));
    dzien == 4 || (dzien == 3 && jest_przestepny(rok))
}

fn data_z_tygodnia_iso(rok: i64, tydzien: i64, dzien_tyg: i64) -> Option<(i64, i64, i64)> {
    if !(1..=9999).contains(&rok) || !(1..=53).contains(&tydzien) || !(1..=7).contains(&dzien_tyg) {
        return None;
    }
    if tydzien == 53 && !rok_ma_53_tygodnie(rok) {
        return None;
    }
    let jan4 = dni_od_1970(rok, 1, 4);
    let poniedzialek = jan4 - (dzien_tygodnia_od_dni(jan4) - 1);
    let dni = poniedzialek + (tydzien - 1) * 7 + (dzien_tyg - 1);
    let (r, m, d) = kalendarz_z_dni(dni);
    if !(1..=9999).contains(&r) {
        return None;
    }
    Some((r, m, d))
}

fn kalendarz_z_dni(dni: i64) -> (i64, i64, i64) {
    let z = dni + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + i64::from(m <= 2), m, d)
}

fn dni_w_miesiacu(rok: i64, mies: i64) -> i64 {
    match mies {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if jest_przestepny(rok) => 29,
        _ => 28,
    }
}

fn dni_od_1970(rok: i64, mies: i64, dzien: i64) -> i64 {
    let y = rok - i64::from(mies <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = mies + if mies > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + dzien - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn znajdz_literal(dane: &[u8], od: usize, literal: &[u8]) -> Option<usize> {
    if literal.is_empty() {
        return Some(od.min(dane.len()));
    }
    if od >= dane.len() || dane.len() - od < literal.len() {
        return None;
    }
    dane[od..]
        .windows(literal.len())
        .position(|w| w == literal)
        .map(|i| i + od)
}

fn dopasuj_typ(przod: &[u8]) -> Option<(&[u8], Option<&[u8]>)> {
    let prefiks = b"{\"type\":";
    if !przod.starts_with(prefiks) {
        return None;
    }
    let mut i = prefiks.len();
    if przod.get(i) == Some(&b' ') {
        i += 1;
    }
    if przod.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    let start = i;
    while i < przod.len() && (przod[i].is_ascii_lowercase() || przod[i] == b'_') {
        i += 1;
    }
    if i == start || przod.get(i) != Some(&b'"') {
        return None;
    }
    let typ = &przod[start..i];
    i += 1;
    let mut rodzaj = None;
    if przod.get(i) == Some(&b',') {
        let mut j = i + 1;
        if przod.get(j) == Some(&b' ') {
            j += 1;
        }
        let klucz = b"\"customType\":";
        if przod.get(j..).is_some_and(|r| r.starts_with(klucz)) {
            j += klucz.len();
            if przod.get(j) == Some(&b' ') {
                j += 1;
            }
            if przod.get(j) == Some(&b'"') {
                j += 1;
                let rstart = j;
                while j < przod.len() && (przod[j].is_ascii_alphabetic() || przod[j] == b'_') {
                    j += 1;
                }
                if j > rstart && przod.get(j) == Some(&b'"') {
                    rodzaj = Some(&przod[rstart..j]);
                }
            }
        }
    }
    Some((typ, rodzaj))
}

fn szukaj_rola(dane: &[u8]) -> Option<&[u8]> {
    let litera = b"\"message\":";
    let mut od = 0;
    while let Some(i) = znajdz_literal(dane, od, litera) {
        let mut j = i + litera.len();
        if dane.get(j) == Some(&b' ') {
            j += 1;
        }
        let rola_lit = b"{\"role\":";
        if dane.get(j..).is_some_and(|r| r.starts_with(rola_lit)) {
            j += rola_lit.len();
            if dane.get(j) == Some(&b' ') {
                j += 1;
            }
            if dane.get(j) == Some(&b'"') {
                j += 1;
                let start = j;
                while j < dane.len() && dane[j].is_ascii_alphabetic() {
                    j += 1;
                }
                if j > start && dane.get(j) == Some(&b'"') {
                    return Some(&dane[start..j]);
                }
            }
        }
        od = i + 1;
    }
    None
}

fn szukaj_pola<'a>(
    dane: &'a [u8],
    prefiks: &[u8],
    maks: Option<usize>,
    dozwolone: impl Fn(u8) -> bool,
    ostatnie: bool,
) -> Option<&'a [u8]> {
    let mut od = 0;
    let mut wynik = None;
    while let Some(i) = znajdz_literal(dane, od, prefiks) {
        let mut j = i + prefiks.len();
        if dane.get(j) == Some(&b' ') {
            j += 1;
        }
        if dane.get(j) == Some(&b'"') {
            j += 1;
            let start = j;
            let mut ile = 0usize;
            while j < dane.len() && dozwolone(dane[j]) {
                j += 1;
                ile += 1;
                if maks.is_some_and(|m| ile == m) {
                    break;
                }
            }
            if ile > 0 && dane.get(j) == Some(&b'"') {
                if ostatnie {
                    wynik = Some(&dane[start..j]);
                    od = j + 1;
                    continue;
                }
                return Some(&dane[start..j]);
            }
        }
        od = i + 1;
    }
    wynik
}

fn szukaj_czas(dane: &[u8]) -> Option<&[u8]> {
    let prefiksy: [&[u8]; 2] = [b"\"timestamp\":", b"\"recordedAt\":"];
    let mut od = 0;
    while od < dane.len() {
        let mut plen = None;
        for p in prefiksy {
            if dane[od..].starts_with(p) {
                plen = Some(p.len());
                break;
            }
        }
        if let Some(plen) = plen {
            let mut j = od + plen;
            if dane.get(j) == Some(&b' ') {
                j += 1;
            }
            if dane.get(j) == Some(&b'"') {
                j += 1;
                let start = j;
                if j + 11 <= dane.len()
                    && dane[j..j + 4].iter().all(u8::is_ascii_digit)
                    && dane[j + 4] == b'-'
                    && dane[j + 5].is_ascii_digit()
                    && dane[j + 6].is_ascii_digit()
                    && dane[j + 7] == b'-'
                    && dane[j + 8].is_ascii_digit()
                    && dane[j + 9].is_ascii_digit()
                    && dane[j + 10] == b'T'
                {
                    j += 11;
                    let tstart = j;
                    while j < dane.len() && matches!(dane[j], b'0'..=b'9' | b':' | b'.') {
                        j += 1;
                    }
                    if j > tstart {
                        if dane.get(j) == Some(&b'Z') {
                            j += 1;
                        }
                        if dane.get(j) == Some(&b'"') {
                            return Some(&dane[start..j]);
                        }
                    }
                }
            }
        }
        od += 1;
    }
    None
}

fn dozwolone_narz(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-')
}

fn dozwolone_model(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b':' | b'@' | b'-')
}

fn nazwa_ok(nazwa: &str) -> bool {
    let mut iter = nazwa.chars();
    let Some(pierwszy) = iter.next() else {
        return false;
    };
    if !pierwszy.is_ascii_alphabetic() {
        return false;
    }
    let mut ile = 1;
    for z in iter {
        if !(z.is_ascii_alphanumeric() || z == '_' || z == '-') {
            return false;
        }
        ile += 1;
        if ile > 64 {
            return false;
        }
    }
    true
}

struct InfoPliku {
    syg: Syg,
    ruch: f64,
}

#[cfg(unix)]
fn stat_plik(sciezka: &str) -> io::Result<InfoPliku> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(sciezka)?;
    let mtime_ns = meta.mtime() * 1_000_000_000 + meta.mtime_nsec();
    Ok(InfoPliku {
        syg: Syg {
            ino: meta.ino(),
            rozmiar: meta.size() as i64,
            mtime_ns,
        },
        ruch: meta.mtime() as f64 + meta.mtime_nsec() as f64 / 1e9,
    })
}

#[cfg(windows)]
fn stat_plik(sciezka: &str) -> io::Result<InfoPliku> {
    use std::mem;
    use std::os::windows::fs::MetadataExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
    let meta = fs::metadata(sciezka)?;
    let ft = meta.last_write_time() as i128;
    let ns = (ft - 116_444_736_000_000_000i128) * 100;
    let mtime_ns = ns as i64;
    let plik = fs::File::open(sciezka)?;
    // SAFETY: struktura z samych liczb, wypełniana przez system dla otwartego uchwytu.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { mem::zeroed() };
    // SAFETY: uchwyt jest otwarty, a wskaźnik wskazuje na poprawną strukturę.
    let ok = unsafe { GetFileInformationByHandle(plik.as_raw_handle(), &mut info) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let ino = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Ok(InfoPliku {
        syg: Syg {
            ino,
            rozmiar: meta.file_size() as i64,
            mtime_ns,
        },
        ruch: mtime_ns as f64 / 1e9,
    })
}

#[cfg(unix)]
fn stat_mtime_ns(sciezka: &str) -> io::Result<i64> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(sciezka)?;
    Ok(meta.mtime() * 1_000_000_000 + meta.mtime_nsec())
}

#[cfg(windows)]
fn stat_mtime_ns(sciezka: &str) -> io::Result<i64> {
    use std::os::windows::fs::MetadataExt;
    let meta = fs::metadata(sciezka)?;
    let ft = meta.last_write_time() as i128;
    Ok(((ft - 116_444_736_000_000_000i128) * 100) as i64)
}

fn join_sciezka(katalog: &str, nazwa: &str) -> String {
    let mut p = PathBuf::from(katalog);
    p.push(nazwa);
    p.to_string_lossy().into_owned()
}

fn czytaj_bajty(plik: &mut fs::File, start: usize, ile: u64) -> Option<Vec<u8>> {
    if plik.seek(SeekFrom::Start(start as u64)).is_err() {
        return None;
    }
    let mut dane = Vec::new();
    if plik.by_ref().take(ile).read_to_end(&mut dane).is_err() {
        return None;
    }
    Some(dane)
}

fn czytaj_podagenta(p: &mut Podagent, rozmiar: i64) {
    let mut plik = match fs::File::open(&p.sciezka) {
        Ok(f) => f,
        Err(_) => return,
    };
    let diff = rozmiar - p.bajt;
    let (linie_wejsciowe, ile, start) = if p.bajt >= 0 && diff <= OKNO_MAKS as i64 {
        let start = p.bajt as usize;
        let do_czytania = if diff >= 0 { diff as u64 } else { u64::MAX };
        let Some(dane) = czytaj_bajty(&mut plik, start, do_czytania) else {
            return;
        };
        let (l, i) = linie(&dane, false);
        (l, i, start)
    } else {
        let start1 = (rozmiar - OKNO_START as i64).max(0) as usize;
        let ile1 = (rozmiar - start1 as i64).max(0) as u64;
        let Some(dane1) = czytaj_bajty(&mut plik, start1, ile1) else {
            return;
        };
        let (l1, i1) = linie(&dane1, start1 > 0);
        if !l1.is_empty() || start1 == 0 {
            (l1, i1, start1)
        } else {
            let start2 = (rozmiar - OKNO_MAKS as i64).max(0) as usize;
            let ile2 = (rozmiar - start2 as i64).max(0) as u64;
            let Some(dane2) = czytaj_bajty(&mut plik, start2, ile2) else {
                return;
            };
            let (l2, i2) = linie(&dane2, start2 > 0);
            (l2, i2, start2)
        }
    };
    for ln in linie_wejsciowe {
        p.linia(&ln, p.ruch);
    }
    if ile > 0 {
        p.bajt = (start + ile) as i64;
    } else if p.bajt < 0 {
        p.bajt = rozmiar;
    }
}

fn glowa_podagenta(p: &mut Podagent) {
    p.glowa = true;
    let mut plik = match fs::File::open(&p.sciezka) {
        Ok(f) => f,
        Err(_) => return,
    };
    let mut dane = Vec::new();
    if plik.by_ref().take(GLOWA as u64).read_to_end(&mut dane).is_err() {
        return;
    }
    let czesci: Vec<&[u8]> = if dane.len() == GLOWA {
        let mut podzielone: Vec<&[u8]> = dane.split(|&b| b == b'\n').collect();
        podzielone.pop();
        podzielone
    } else {
        dane.split(|&b| b == b'\n').collect()
    };
    for ln in czesci {
        let przod = if ln.len() > PRZOD { &ln[..PRZOD] } else { ln };
        let typ = dopasuj_typ(przod).map_or(b"".as_slice(), |(t, _)| t);
        if typ == b"session"
            && let Some(c) = szukaj_czas(przod)
        {
            p.od = epoka(Some(c));
        } else if typ == b"model_change" && p.model.is_empty() {
            p.ustaw_model(ln);
        }
    }
    if p.stan.as_deref() == Some("pracuje") {
        model_ze_srodka(p);
    }
}

fn model_ze_srodka(p: &mut Podagent) {
    let mut brak: Vec<(&[u8], &str)> = vec![(b"\n{\"type\":\"model_change\"", "model")];
    if p.poziom.is_empty() {
        brak.push((b"\n{\"type\":\"thinking_level_change\"", "poziom"));
    }
    let kawalek: i64 = 1 << 20;
    let zakladka: i64 = 4096;
    let mut plik = match fs::File::open(&p.sciezka) {
        Ok(f) => f,
        Err(_) => return,
    };
    let koniec_pliku = match plik.metadata() {
        Ok(m) => m.len() as i64,
        Err(_) => return,
    };
    let dno = (koniec_pliku - (64 << 20)).max(0);
    let mut koniec = koniec_pliku;
    while !brak.is_empty() && koniec > dno {
        let start = dno.max(koniec - kawalek);
        if plik.seek(SeekFrom::Start(start as u64)).is_err() {
            return;
        }
        let ile = (koniec - start + zakladka).max(0) as usize;
        let mut dane = Vec::new();
        if plik.by_ref().take(ile as u64).read_to_end(&mut dane).is_err() {
            return;
        }
        let mut zostaw = Vec::new();
        for (z, pole) in brak {
            let Some(i) = dane.windows(z.len()).rposition(|w| w == z) else {
                zostaw.push((z, pole));
                continue;
            };
            let koniec_ln = match dane[i + 1..].iter().position(|&b| b == b'\n') {
                Some(k) if i + 1 + k > 0 => i + 1 + k,
                _ => dane.len(),
            };
            let ln = &dane[i + 1..koniec_ln];
            let tyl = if ln.len() > TYL { &ln[ln.len() - TYL..] } else { ln };
            if pole == "model"
                && let Some(m) = szukaj_pola(tyl, b"\"model\":", Some(80), dozwolone_model, false)
            {
                p.model = String::from_utf8_lossy(m).into_owned();
            } else if pole != "model"
                && let Some(m) = szukaj_pola(tyl, b"\"thinkingLevel\":", Some(12), |b| b.is_ascii_lowercase(), false)
            {
                p.poziom = String::from_utf8_lossy(m).into_owned();
            }
        }
        brak = zostaw;
        koniec = start;
    }
}

fn sprawdz_jednego(
    uchwyt: &WspolnyPodagent,
    gorace: &mut Vec<(String, WspolnyPodagent)>,
    zimne: &mut Vec<String>,
) -> bool {
    let mut p = zablokuj(uchwyt);
    let Ok(info) = stat_plik(&p.sciezka) else {
        return false;
    };
    let syg = info.syg;
    if p.syg == Some(syg) {
        return false;
    }
    let przed = p.widok();
    if p.syg.is_none_or(|s| s.ino != syg.ino) || syg.rozmiar < p.bajt {
        p.bajt = -1;
        p.stan = None;
        p.faza.clear();
        p.koniec = None;
    }
    p.syg = Some(syg);
    p.ruch = info.ruch;
    let nazwa = p.nazwa.clone();
    if !gorace.iter().any(|(n, _)| n == &nazwa) {
        gorace.push((nazwa.clone(), Arc::clone(uchwyt)));
        zimne.retain(|n| n != &nazwa);
    }
    czytaj_podagenta(&mut p, syg.rozmiar);
    if !p.glowa && p.stan.is_some() {
        glowa_podagenta(&mut p);
    }
    p.widok() != przed
}

/// Zmiany plików jednego katalogu przez inotify (Linux, libc).
#[derive(Debug)]
pub struct Inotify {
    fd: i32,
}

impl Inotify {
    #[cfg(target_os = "linux")]
    pub fn nowy(katalog: &str) -> Result<Self, Blad> {
        // SAFETY: wywołanie systemowe inotify_init1 bez wskaźników.
        let fd = unsafe { libc::inotify_init1(libc::O_NONBLOCK | libc::O_CLOEXEC) };
        if fd < 0 {
            let e = io::Error::last_os_error();
            let kod = e.raw_os_error().unwrap_or(0);
            return Err(Blad::komunikat(Rodzaj::System, format!("[Errno {kod}] inotify_init1")));
        }
        let maska = MODIFY | MOVED_FROM | MOVED_TO | CREATE | DELETE | DELETE_SELF | MOVE_SELF;
        let sciezka = match std::ffi::CString::new(katalog) {
            Ok(s) => s,
            Err(_) => {
                // SAFETY: deskryptor otwartego inotify.
                unsafe { libc::close(fd) };
                return Err(Blad::komunikat(Rodzaj::System, "[Errno 22] inotify_add_watch"));
            }
        };
        // SAFETY: fd i wskaźnik do napisu z NUL są poprawne.
        if unsafe { libc::inotify_add_watch(fd, sciezka.as_ptr(), maska) } < 0 {
            let e = io::Error::last_os_error();
            let kod = e.raw_os_error().unwrap_or(0);
            // SAFETY: deskryptor otwartego inotify.
            unsafe { libc::close(fd) };
            return Err(Blad::komunikat(
                Rodzaj::System,
                format!("[Errno {kod}] inotify_add_watch"),
            ));
        }
        Ok(Inotify { fd })
    }

    #[cfg(not(target_os = "linux"))]
    pub fn nowy(_katalog: &str) -> Result<Self, Blad> {
        Err(Blad::komunikat(Rodzaj::BrakAtrybutu, "inotify_init1"))
    }

    pub fn fd(&self) -> i32 {
        self.fd
    }

    pub fn ustaw_fd(&mut self, fd: i32) {
        self.fd = fd;
    }

    #[cfg(target_os = "linux")]
    pub fn czytaj(&mut self) -> (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>, String) {
        let mut zm = BTreeSet::new();
        let mut nowe = BTreeSet::new();
        let mut usun = BTreeSet::new();
        let mut tryb = String::new();
        if self.fd < 0 {
            return (zm, nowe, usun, "koniec".to_string());
        }
        let mut bufor = [0u8; 65536];
        loop {
            // SAFETY: bufor ma poprawny rozmiar, fd jest otwartym inotify.
            let n = unsafe { libc::read(self.fd, bufor.as_mut_ptr().cast(), bufor.len()) };
            if n < 0 {
                let e = io::Error::last_os_error();
                match e.raw_os_error() {
                    Some(libc::EAGAIN) => break,
                    Some(libc::EINTR) => continue,
                    _ => return (zm, nowe, usun, "koniec".to_string()),
                }
            }
            if n == 0 {
                break;
            }
            let dane = &bufor[..n as usize];
            let mut i = 0usize;
            while i + 16 <= dane.len() {
                let _wd = i32::from_ne_bytes(dane[i..i + 4].try_into().unwrap_or([0; 4]));
                let maska = u32::from_ne_bytes(dane[i + 4..i + 8].try_into().unwrap_or([0; 4]));
                let _c = u32::from_ne_bytes(dane[i + 8..i + 12].try_into().unwrap_or([0; 4]));
                let nlen = u32::from_ne_bytes(dane[i + 12..i + 16].try_into().unwrap_or([0; 4]));
                let od = i + 16;
                let do_ = od.saturating_add(nlen as usize).min(dane.len());
                let mut nazwa = &dane[od..do_];
                while nazwa.last() == Some(&0) {
                    nazwa = &nazwa[..nazwa.len() - 1];
                }
                i = od.saturating_add(nlen as usize);
                if maska & (DELETE_SELF | MOVE_SELF | IGNORED) != 0 {
                    tryb = "koniec".to_string();
                } else if maska & Q_OVERFLOW != 0 && tryb.is_empty() {
                    tryb = "przeglad".to_string();
                } else if let Some(baza) = nazwa.strip_suffix(b".jsonl") {
                    let s = String::from_utf8_lossy(baza).into_owned();
                    if maska & (DELETE | MOVED_FROM) != 0 {
                        usun.insert(s.clone());
                        nowe.remove(&s);
                    } else if maska & (CREATE | MOVED_TO) != 0 {
                        nowe.insert(s.clone());
                        usun.remove(&s);
                    } else {
                        zm.insert(s);
                    }
                }
            }
        }
        (zm, nowe, usun, tryb)
    }

    #[cfg(target_os = "linux")]
    pub fn zamknij(&mut self) {
        if self.fd >= 0 {
            // SAFETY: fd jest otwartym deskryptorem inotify.
            unsafe { libc::close(self.fd) };
            self.fd = -1;
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub fn czytaj(&mut self) -> (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>, String) {
        (BTreeSet::new(), BTreeSet::new(), BTreeSet::new(), "koniec".to_string())
    }

    #[cfg(not(target_os = "linux"))]
    pub fn zamknij(&mut self) {
        self.fd = -1;
    }

    #[cfg(target_os = "linux")]
    pub fn duplikuj(&self) -> Option<Inotify> {
        if self.fd < 0 {
            return None;
        }
        // SAFETY: fd jest otwartym deskryptorem inotify.
        let fd = unsafe { libc::dup(self.fd) };
        if fd < 0 { None } else { Some(Inotify { fd }) }
    }

    #[cfg(not(target_os = "linux"))]
    pub fn duplikuj(&self) -> Option<Inotify> {
        None
    }
}

impl Drop for Inotify {
    fn drop(&mut self) {
        self.zamknij();
    }
}

/// Podagenci jednej sesji omp: katalog `<plik sesji bez .jsonl>/`.
#[derive(Debug)]
pub struct Katalog {
    pub katalog: String,
    pub proc: Option<PathBuf>,
    pub inotify: bool,
    pub in_: Option<WspolnyInotify>,
    pub jest: bool,
    pub mtime: Option<i64>,
    pub przeglad_t: f64,
    pub podagenci: Vec<(String, WspolnyPodagent)>,
    pub gorace: Vec<(String, WspolnyPodagent)>,
    pub zimne: Vec<String>,
    pub zimne_i: usize,
    pub zimne_t: Option<f64>,
    pub lista: Vec<Widok>,
    pub wygasa: Option<f64>,
    pub sprawdzone: f64,
    pub pid: Option<i64>,
}

impl Katalog {
    pub fn nowy(katalog: String, proc: Option<PathBuf>, inotify: bool, linux: bool) -> Self {
        Katalog {
            katalog,
            proc: proc.filter(|p| p.is_dir()),
            inotify: inotify && linux,
            in_: None,
            jest: false,
            mtime: None,
            przeglad_t: 0.0,
            podagenci: Vec::new(),
            gorace: Vec::new(),
            zimne: Vec::new(),
            zimne_i: 0,
            zimne_t: None,
            lista: Vec::new(),
            wygasa: None,
            sprawdzone: -SPRAWDZ_S,
            pid: None,
        }
    }

    pub fn tryb(&self) -> &'static str {
        if self.in_.is_some() { "inotify" } else { "stat" }
    }

    pub fn lista(&self) -> &[Widok] {
        &self.lista
    }

    pub fn lista_wartosci(&self) -> Vec<Wartosc> {
        self.lista.iter().map(Widok::do_wartosci).collect()
    }

    pub fn zamknij(&mut self) {
        if let Some(i) = self.in_.take() {
            zablokuj(&i).zamknij();
        }
    }

    fn znajdz_idx(&self, nazwa: &str) -> Option<usize> {
        self.podagenci.iter().position(|(n, _)| n == nazwa)
    }

    fn znajdz_uchwyt(&self, nazwa: &str) -> Option<WspolnyPodagent> {
        self.znajdz_idx(nazwa).map(|i| Arc::clone(&self.podagenci[i].1))
    }

    fn wstaw_podagenta(&mut self, nazwa: String, p: WspolnyPodagent) {
        if let Some(i) = self.znajdz_idx(&nazwa) {
            self.podagenci[i].1 = p;
        } else {
            self.podagenci.push((nazwa, p));
        }
    }

    fn usun_podagenta(&mut self, nazwa: &str) -> bool {
        if let Some(i) = self.znajdz_idx(nazwa) {
            self.podagenci.remove(i);
            true
        } else {
            false
        }
    }

    fn wstaw_goracego(&mut self, nazwa: String, p: WspolnyPodagent) {
        if let Some((_, stary)) = self.gorace.iter_mut().find(|(n, _)| n == &nazwa) {
            *stary = p;
        } else {
            self.gorace.push((nazwa, p));
        }
    }

    fn usun_goracego(&mut self, nazwa: &str) -> bool {
        if let Some(i) = self.gorace.iter().position(|(n, _)| n == nazwa) {
            self.gorace.remove(i);
            true
        } else {
            false
        }
    }

    fn sprawdz_nazwa(&mut self, nazwa: &str, _teraz: f64) -> bool {
        let Some(p) = self.znajdz_uchwyt(nazwa) else {
            return false;
        };
        sprawdz_jednego(&p, &mut self.gorace, &mut self.zimne)
    }

    /// `_sprawdz` z Pythona: sprawdza podanego podagenta i wstawia go do gorących.
    pub fn sprawdz(&mut self, p: &WspolnyPodagent, _teraz: f64) -> bool {
        sprawdz_jednego(p, &mut self.gorace, &mut self.zimne)
    }

    /// `_czytaj` z Pythona.
    pub fn czytaj_podagenta(&mut self, p: &WspolnyPodagent, rozmiar: i64) {
        let mut p = zablokuj(p);
        crate::hq_podagenci_omp::czytaj_podagenta(&mut p, rozmiar);
    }

    /// `_glowa` z Pythona.
    pub fn glowa_podagenta(&mut self, p: &WspolnyPodagent) {
        let mut p = zablokuj(p);
        crate::hq_podagenci_omp::glowa_podagenta(&mut p);
    }

    /// `_model_ze_srodka` z Pythona.
    pub fn model_ze_srodka_podagenta(p: &WspolnyPodagent) {
        let mut p = zablokuj(p);
        crate::hq_podagenci_omp::model_ze_srodka(&mut p);
    }

    pub fn tik<E>(&mut self, teraz: f64, skanuj: Skanuj<'_, E>) -> Result<bool, E> {
        let zmiana = if self.in_.is_some() {
            self.zdarzenia(teraz, skanuj)?
        } else {
            self.odpytaj(teraz, skanuj)?
        };
        self.ochlodz(teraz);
        let zmiana = zmiana | self.martwi(teraz);
        if !zmiana && (self.wygasa.is_none() || self.wygasa.is_some_and(|w| teraz < w)) && self.jest {
            return Ok(false);
        }
        Ok(self.ustaw_liste(teraz))
    }

    pub fn zdarzenia<E>(&mut self, teraz: f64, skanuj: Skanuj<'_, E>) -> Result<bool, E> {
        let (mut zm, nowe, usun, tryb) = match self.in_.as_ref() {
            Some(i) => zablokuj(i).czytaj(),
            None => return self.odpytaj(teraz, skanuj),
        };
        if tryb == "koniec" {
            self.zamknij();
            return self.odpytaj(teraz, skanuj);
        }
        if tryb == "przeglad" {
            let a = self.przeglad(teraz, skanuj)?;
            let b = self.wszystkie(teraz);
            return Ok(a | b);
        }
        let mut zmiana = false;
        for n in usun {
            if self.usun_podagenta(&n) {
                zmiana |= self.usun_goracego(&n);
                self.zimne.retain(|x| x != &n);
            }
        }
        for n in nowe {
            if self.znajdz_uchwyt(&n).is_none() && nazwa_ok(&n) && n != POMIN[0] {
                let sciezka = join_sciezka(&self.katalog, &format!("{n}.jsonl"));
                let p = Arc::new(Mutex::new(Podagent::nowy(n.clone(), sciezka)));
                self.wstaw_podagenta(n.clone(), Arc::clone(&p));
                self.wstaw_goracego(n.clone(), p);
                zm.insert(n);
            }
        }
        for n in zm {
            if self.znajdz_uchwyt(&n).is_some() {
                zmiana |= self.sprawdz_nazwa(&n, teraz);
            }
        }
        Ok(zmiana)
    }

    pub fn wszystkie(&mut self, teraz: f64) -> bool {
        let nazwy: Vec<String> = self.podagenci.iter().map(|(n, _)| n.clone()).collect();
        let mut zmiana = false;
        for n in nazwy {
            zmiana |= self.sprawdz_nazwa(&n, teraz);
        }
        zmiana
    }

    pub fn odpytaj<E>(&mut self, teraz: f64, skanuj: Skanuj<'_, E>) -> Result<bool, E> {
        let mt = match stat_mtime_ns(&self.katalog) {
            Ok(mt) => mt,
            Err(_) => {
                let byl = self.jest;
                self.podagenci.clear();
                self.gorace.clear();
                self.zimne.clear();
                self.mtime = None;
                self.jest = false;
                return Ok(byl);
            }
        };
        self.jest = true;
        if self.inotify {
            match Inotify::nowy(&self.katalog) {
                Ok(i) => self.in_ = Some(Arc::new(Mutex::new(i))),
                Err(_) => self.inotify = false,
            }
            if self.in_.is_some() {
                let a = self.przeglad(teraz, skanuj)?;
                let b = self.wszystkie(teraz);
                return Ok(a | b);
            }
        }
        let mut zmiana = false;
        if self.mtime != Some(mt) || self.przeglad_t - (mt as f64) / 1e9 < ZIARNO_S {
            self.mtime = Some(mt);
            self.przeglad_t = teraz;
            zmiana = self.przeglad(teraz, skanuj)?;
        }
        let gorace = self.gorace.clone();
        for (_, p) in gorace {
            zmiana |= sprawdz_jednego(&p, &mut self.gorace, &mut self.zimne);
        }
        if !self.zimne.is_empty() {
            let n = self.zimne.len();
            let ile = match self.zimne_t {
                None => n,
                Some(t) => {
                    let wartosc = n as f64 * (teraz - t).max(0.0) / ZIMNE_OBIEG_S;
                    let c = wartosc.ceil() as i64;
                    (n as i64).min(c).max(0) as usize
                }
            };
            self.zimne_t = Some(teraz);
            for _ in 0..ile {
                if self.zimne.is_empty() {
                    break;
                }
                let len = self.zimne.len();
                self.zimne_i %= len;
                let nazwa = self.zimne[self.zimne_i].clone();
                self.zimne_i += 1;
                if self.znajdz_uchwyt(&nazwa).is_some() && !self.gorace.iter().any(|(g, _)| g == &nazwa) {
                    zmiana |= self.sprawdz_nazwa(&nazwa, teraz);
                }
                if self.zimne.is_empty() {
                    break;
                }
            }
        }
        Ok(zmiana)
    }

    pub fn przeglad<E>(&mut self, teraz: f64, skanuj: Skanuj<'_, E>) -> Result<bool, E> {
        let Some(wejsciowe) = skanuj(&self.katalog)? else {
            return Ok(false);
        };
        let mut nazwy = BTreeSet::new();
        for n in wejsciowe {
            if let Some(baza) = n.strip_suffix(".jsonl")
                && nazwa_ok(baza)
                && baza != POMIN[0]
            {
                nazwy.insert(baza.to_string());
            }
        }
        let mut zmiana = false;
        let stare: Vec<String> = self
            .podagenci
            .iter()
            .map(|(n, _)| n.clone())
            .filter(|n| !nazwy.contains(n))
            .collect();
        for n in stare {
            self.usun_podagenta(&n);
            zmiana |= self.usun_goracego(&n);
        }
        let nowe: Vec<String> = nazwy.into_iter().filter(|n| self.znajdz_uchwyt(n).is_none()).collect();
        for n in nowe {
            let sciezka = join_sciezka(&self.katalog, &format!("{n}.jsonl"));
            let p = Arc::new(Mutex::new(Podagent::nowy(n.clone(), sciezka.clone())));
            self.wstaw_podagenta(n.clone(), Arc::clone(&p));
            match stat_plik(&sciezka) {
                Ok(info) => {
                    if teraz - info.ruch > STARY_S {
                        let mut p = zablokuj(&p);
                        p.syg = Some(info.syg);
                        p.bajt = info.syg.rozmiar;
                        p.ruch = info.ruch;
                    } else {
                        self.wstaw_goracego(n.clone(), p);
                    }
                }
                Err(_) => continue,
            }
        }
        self.zimne = self
            .podagenci
            .iter()
            .map(|(n, _)| n.clone())
            .filter(|n| !self.gorace.iter().any(|(g, _)| g == n))
            .collect();
        self.zimne.sort();
        Ok(zmiana)
    }

    pub fn ochlodz(&mut self, teraz: f64) {
        let do_przeniesienia: Vec<String> = self
            .gorace
            .iter()
            .filter_map(|(n, uchwyt)| {
                let p = zablokuj(uchwyt);
                if p.stan.as_deref() != Some("pracuje") && teraz - p.ruch > GORACE_S {
                    Some(n.clone())
                } else {
                    None
                }
            })
            .collect();
        for n in do_przeniesienia {
            if self.usun_goracego(&n) {
                self.zimne.push(n);
            }
        }
    }

    pub fn martwi(&mut self, teraz: f64) -> bool {
        let cisi: Vec<WspolnyPodagent> = self
            .gorace
            .iter()
            .filter_map(|(_, uchwyt)| {
                let p = zablokuj(uchwyt);
                if p.stan.as_deref() == Some("pracuje") && teraz - p.ruch > CISZA_S {
                    Some(Arc::clone(uchwyt))
                } else {
                    None
                }
            })
            .collect();
        if cisi.is_empty() || teraz - self.sprawdzone < SPRAWDZ_S {
            return false;
        }
        self.sprawdzone = teraz;
        let mut zmiana = false;
        if self.proc.is_none() {
            for uchwyt in cisi {
                let mut p = zablokuj(&uchwyt);
                if teraz - p.ruch > BEZ_PROC_S {
                    let ruch = p.ruch;
                    p.koniec("przerwany", Some(ruch));
                    p.zauwazony = teraz;
                    zmiana = true;
                }
            }
            return zmiana;
        }
        let sciezki: BTreeSet<String> = cisi.iter().map(|p| zablokuj(p).sciezka.clone()).collect();
        let trzymane = self.trzymane(&sciezki);
        for uchwyt in cisi {
            let mut p = zablokuj(&uchwyt);
            if !trzymane.contains(&p.sciezka) {
                let ruch = p.ruch;
                p.koniec("przerwany", Some(ruch));
                p.zauwazony = teraz;
                zmiana = true;
            }
        }
        zmiana
    }

    pub fn fd(&self, pid: &str, sciezki: &BTreeSet<String>) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let Some(proc_dir) = &self.proc else {
            return out;
        };
        let baza = proc_dir.join(pid).join("fd");
        let Ok(fds) = fs::read_dir(&baza) else {
            return out;
        };
        for fd in fds.flatten() {
            let Ok(cel) = fs::read_link(fd.path()) else {
                continue;
            };
            let cel = cel.to_string_lossy().into_owned();
            if sciezki.contains(&cel) {
                out.insert(cel);
            }
        }
        out
    }

    pub fn trzymane(&mut self, sciezki: &BTreeSet<String>) -> BTreeSet<String> {
        if let Some(pid) = self.pid {
            let out = self.fd(&pid.to_string(), sciezki);
            if out == *sciezki {
                return out;
            }
        }
        let mut out = BTreeSet::new();
        let Some(proc_dir) = &self.proc else {
            return sciezki.clone();
        };
        let pidy: Vec<String> = match fs::read_dir(proc_dir) {
            Ok(rd) => rd
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit()))
                .collect(),
            Err(_) => return sciezki.clone(),
        };
        for pid in pidy {
            let jest = self.fd(&pid, sciezki);
            if !jest.is_empty() {
                if let Ok(p) = pid.parse::<i64>() {
                    self.pid = Some(p);
                }
                out.extend(jest);
                if out == *sciezki {
                    break;
                }
            }
        }
        out
    }

    pub fn ustaw_liste(&mut self, teraz: f64) -> bool {
        let mut lista = Vec::new();
        let mut wygasa: Option<f64> = None;
        let gorace = self.gorace.clone();
        for (_, uchwyt) in gorace {
            let p = zablokuj(&uchwyt);
            let Some(stan) = p.stan.as_deref() else {
                continue;
            };
            if KONIEC.contains(&stan) {
                let baza = match p.koniec {
                    Some(k) if k != 0.0 => k,
                    _ => p.ruch,
                };
                let kiedy = max_py(baza, p.zauwazony) + PO_KONCU_S;
                if kiedy <= teraz {
                    continue;
                }
                wygasa = Some(match wygasa {
                    None => kiedy,
                    Some(w) => min_py(w, kiedy),
                });
            }
            lista.push(p.widok());
        }
        lista.sort_by(|a, b| {
            let oa = a.od.filter(|v| *v != 0.0).unwrap_or(0.0);
            let ob = b.od.filter(|v| *v != 0.0).unwrap_or(0.0);
            oa.partial_cmp(&ob)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.nazwa.cmp(&b.nazwa))
        });
        self.wygasa = wygasa;
        if lista == self.lista {
            return false;
        }
        self.lista = lista;
        true
    }
}

fn max_py(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

fn min_py(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

/// Sygnatura katalogu sesji wpisu: ścieżka, id sesji, i-węzeł i mtime katalogu.
#[derive(Debug, Clone, PartialEq)]
pub struct SygKatalogu {
    pub sesje: String,
    pub sesja: String,
    pub ino: u64,
    pub mtime_ns: i64,
}

/// Stan rozmówcy dla panelu: lista podagentów i czas ostatniej zmiany.
#[derive(Debug, Clone, PartialEq)]
pub struct StanCzujnika {
    pub podagenci: Vec<Wartosc>,
    pub podagenci_at: f64,
}

impl StanCzujnika {
    pub fn do_wartosci(&self) -> Wartosc {
        Wartosc::Slownik(vec![
            ("podagenci".to_string(), Wartosc::Lista(self.podagenci.clone())),
            ("podagenci_at".to_string(), Wartosc::Float(self.podagenci_at)),
        ])
    }
}

/// Zdarzenie `rozmowca.podagenci`.
#[derive(Debug, Clone, PartialEq)]
pub struct Zdarzenie {
    pub klucz: String,
    pub podagenci: Vec<Wartosc>,
    pub at: f64,
}

impl Zdarzenie {
    pub fn do_wartosci(&self) -> Wartosc {
        Wartosc::Slownik(vec![
            ("klucz".to_string(), Wartosc::Str(self.klucz.clone())),
            ("podagenci".to_string(), Wartosc::Lista(self.podagenci.clone())),
            ("at".to_string(), Wartosc::Float(self.at)),
        ])
    }
}

/// Błąd wywołania zwrotnego otoczenia czujnika z nazwą wyjątku Pythona.
pub trait BladOtoczenia {
    fn nazwa_wyjatku(&self) -> String;
}

/// Operacje otoczenia czujnika (Python albo atrapa w testach).
pub trait OtoczenieCzujnika {
    type Wpis;
    type Blad: BladOtoczenia;

    fn wpisy(&mut self) -> Result<Vec<Self::Wpis>, Self::Blad>;
    fn czy_pominac(&mut self, w: &Self::Wpis) -> Result<bool, Self::Blad>;
    fn klucz(&mut self, w: &Self::Wpis) -> Result<String, Self::Blad>;
    fn sygnatura_katalogu(&mut self, w: &Self::Wpis) -> Result<Option<SygKatalogu>, Self::Blad>;
    fn plik_sesji(&mut self, w: &Self::Wpis) -> Result<Option<String>, Self::Blad>;
    fn ma_pomocnikow(&self) -> bool;
    fn pomocnicy(&mut self, w: &Self::Wpis) -> Result<Vec<Wartosc>, Self::Blad>;
    fn proc_katalogu(&mut self) -> Result<Option<PathBuf>, Self::Blad>;
    fn nadaj(&mut self, typ: &str, zdarzenie: &Zdarzenie) -> Result<(), Self::Blad>;
    fn log(&mut self, tekst: &str) -> Result<(), Self::Blad>;
    fn skanuj(&mut self, katalog: &str) -> Result<Option<Vec<String>>, Self::Blad>;
}

/// Podagenci sesji wszystkich rozmówców omp.
#[derive(Debug)]
pub struct Czujnik {
    pub linux: bool,
    pub pomocnicy: HashMap<String, (f64, Vec<Wartosc>)>,
    pub katalogi: HashMap<String, WspolnyKatalog>,
    pub pliki: HashMap<String, (Option<SygKatalogu>, Option<String>)>,
    pub stan: HashMap<String, StanCzujnika>,
}

impl Czujnik {
    pub fn nowy(linux: bool) -> Self {
        Czujnik {
            linux,
            pomocnicy: HashMap::new(),
            katalogi: HashMap::new(),
            pliki: HashMap::new(),
            stan: HashMap::new(),
        }
    }

    pub fn tik<O: OtoczenieCzujnika>(&mut self, teraz: f64, ot: &mut O) -> Result<Vec<Zdarzenie>, O::Blad> {
        let wpisy = ot.wpisy()?;
        let mut zdarzenia = Vec::new();
        let mut widziane = BTreeSet::new();
        for w in &wpisy {
            if ot.czy_pominac(w)? {
                continue;
            }
            let klucz = ot.klucz(w)?;
            widziane.insert(klucz.clone());
            let syg = ot.sygnatura_katalogu(w)?;
            let katalog = self.katalog_sesji(&klucz, syg, w, ot)?;
            match self.krok(&klucz, w, teraz, katalog, ot) {
                Ok(nowe) => zdarzenia.extend(nowe),
                Err(e) => {
                    let tekst = format!("jarvo-hq: podagenci omp: {}", e.nazwa_wyjatku());
                    ot.log(&tekst)?;
                }
            }
        }
        let mut klucze = BTreeSet::new();
        klucze.extend(self.katalogi.keys().cloned());
        klucze.extend(self.pomocnicy.keys().cloned());
        for klucz in klucze {
            if widziane.contains(&klucz) {
                continue;
            }
            if let Some(k) = self.katalogi.remove(&klucz) {
                zablokuj(&k).zamknij();
            }
            self.pomocnicy.remove(&klucz);
            if let Some(z) = self.nadaj(&klucz, Vec::new(), teraz) {
                ot.nadaj("rozmowca.podagenci", &z)?;
                zdarzenia.push(z);
            }
        }
        Ok(zdarzenia)
    }

    pub fn katalog_sesji<O: OtoczenieCzujnika>(
        &mut self,
        klucz: &str,
        syg: Option<SygKatalogu>,
        w: &O::Wpis,
        ot: &mut O,
    ) -> Result<Option<String>, O::Blad> {
        if let Some((stary_syg, stary_katalog)) = self.pliki.get(klucz)
            && syg.is_some()
            && *stary_syg == syg
        {
            return Ok(stary_katalog.clone());
        }
        let plik = ot.plik_sesji(w)?;
        let katalog = match plik {
            Some(s) if s.ends_with(".jsonl") => Some(s[..s.len() - 6].to_string()),
            _ => None,
        };
        self.pliki.insert(klucz.to_string(), (syg, katalog.clone()));
        Ok(katalog)
    }

    fn krok<O: OtoczenieCzujnika>(
        &mut self,
        klucz: &str,
        w: &O::Wpis,
        teraz: f64,
        katalog: Option<String>,
        ot: &mut O,
    ) -> Result<Vec<Zdarzenie>, O::Blad> {
        let mut zdarzenia = Vec::new();
        let (inni, mut zmiana) = self.inni(klucz, w, teraz, ot)?;
        let Some(katalog) = katalog else {
            if self.katalogi.contains_key(klucz) {
                if let Some(k) = self.katalogi.remove(klucz) {
                    zablokuj(&k).zamknij();
                }
                zmiana = true;
            }
            if zmiana && let Some(z) = self.nadaj(klucz, inni, teraz) {
                ot.nadaj("rozmowca.podagenci", &z)?;
                zdarzenia.push(z);
            }
            return Ok(zdarzenia);
        };
        let trzeba_nowy = match self.katalogi.get(klucz) {
            None => true,
            Some(k) => zablokuj(k).katalog != katalog,
        };
        if trzeba_nowy {
            if let Some(k) = self.katalogi.remove(klucz) {
                zablokuj(&k).zamknij();
            }
            let proc = ot.proc_katalogu()?;
            let nowy = Arc::new(Mutex::new(Katalog::nowy(katalog, proc, true, self.linux)));
            self.katalogi.insert(klucz.to_string(), nowy);
        }
        let zmiana_tik = {
            let Some(k) = self.katalogi.get(klucz) else {
                return Ok(zdarzenia);
            };
            let mut k = zablokuj(k);
            k.tik(teraz, &mut |sciezka| ot.skanuj(sciezka))?
        };
        let lista = match self.katalogi.get(klucz) {
            Some(k) => zablokuj(k).lista_wartosci(),
            None => Vec::new(),
        };
        if zmiana_tik || zmiana || !self.stan.contains_key(klucz) {
            let mut podagenci = lista;
            podagenci.extend(inni);
            if let Some(z) = self.nadaj(klucz, podagenci, teraz) {
                ot.nadaj("rozmowca.podagenci", &z)?;
                zdarzenia.push(z);
            }
        }
        Ok(zdarzenia)
    }

    pub fn inni<O: OtoczenieCzujnika>(
        &mut self,
        klucz: &str,
        w: &O::Wpis,
        teraz: f64,
        ot: &mut O,
    ) -> Result<(Vec<Wartosc>, bool), O::Blad> {
        if !ot.ma_pomocnikow() {
            return Ok((Vec::new(), false));
        }
        let (kiedy, lista) = match self.pomocnicy.get(klucz) {
            Some((k, l)) => (*k, l.clone()),
            None => (0.0, Vec::new()),
        };
        if teraz - kiedy < POMOCNICY_S {
            return Ok((lista, false));
        }
        let nowa = ot.pomocnicy(w)?;
        self.pomocnicy.insert(klucz.to_string(), (teraz, nowa.clone()));
        let zmiana = nowa != lista;
        Ok((nowa, zmiana))
    }

    pub fn nadaj(&mut self, klucz: &str, lista: Vec<Wartosc>, teraz: f64) -> Option<Zdarzenie> {
        let stary = self.stan.get(klucz).cloned();
        self.stan.insert(
            klucz.to_string(),
            StanCzujnika {
                podagenci: lista.clone(),
                podagenci_at: teraz,
            },
        );
        if stary.is_none() && lista.is_empty() {
            return None;
        }
        if stary.as_ref().is_some_and(|s| s.podagenci == lista) {
            return None;
        }
        Some(Zdarzenie {
            klucz: klucz.to_string(),
            podagenci: lista,
            at: teraz,
        })
    }

    pub fn stan(&self, klucz: &str) -> StanCzujnika {
        self.stan.get(klucz).cloned().unwrap_or(StanCzujnika {
            podagenci: Vec::new(),
            podagenci_at: 0.0,
        })
    }

    pub fn zamknij(&mut self) {
        for (_, k) in self.katalogi.drain() {
            zablokuj(&k).zamknij();
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::cell::Cell;
    use std::fs::{self, File, OpenOptions};
    use std::io::Write;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    static LICZNIK: AtomicU64 = AtomicU64::new(0);

    struct TempKatalog {
        sciezka: PathBuf,
    }

    impl TempKatalog {
        fn nowy(nazwa: &str) -> Self {
            let id = LICZNIK.fetch_add(1, Ordering::SeqCst);
            let sciezka =
                std::env::temp_dir().join(format!("jarvo-hq-podagenci-{}-{}-{}", std::process::id(), nazwa, id));
            let _ = fs::remove_dir_all(&sciezka);
            fs::create_dir_all(&sciezka).unwrap();
            TempKatalog { sciezka }
        }

        fn str(&self) -> String {
            self.sciezka.to_string_lossy().into_owned()
        }
    }

    impl Drop for TempKatalog {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.sciezka);
        }
    }

    use std::time::{SystemTime, UNIX_EPOCH};

    fn teraz() -> f64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64()
    }

    fn iso(t: f64) -> String {
        let sekundy = t.floor() as i64;
        let mili = ((t - t.floor()) * 1000.0).round() as i64;
        let dni = sekundy.div_euclid(86400);
        let reszta = sekundy.rem_euclid(86400);
        let (rok, mies, dzien) = data_z_dni(dni);
        format!(
            "{rok:04}-{mies:02}-{dzien:02}T{:02}:{:02}:{:02}.{mili:03}Z",
            reszta / 3600,
            (reszta % 3600) / 60,
            reszta % 60
        )
    }

    fn data_z_dni(dni: i64) -> (i64, i64, i64) {
        let z = dni + 719468;
        let era = if z >= 0 { z } else { z - 146096 } / 146097;
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = mp + if mp < 10 { 3 } else { -9 };
        (y + i64::from(m <= 2), m, d)
    }

    fn linia(typ: &str, t: f64, reszta: &str) -> Vec<u8> {
        let ts = iso(t);
        match typ {
            "narzedzie" => format!(
                "{{\"type\":\"custom\",\"customType\":\"tool_execution_start\",\"data\":{{\"toolCallId\":\"toolu_1\",\"toolName\":\"{reszta}\",\"startedAt\":\"{ts}\",\"args\":{{\"command\":\"x\"}}}},\"id\":\"a\",\"parentId\":null,\"timestamp\":\"{ts}\"}}"
            ),
            "wynik" => format!(
                "{{\"type\":\"message\",\"id\":\"b\",\"parentId\":\"a\",\"timestamp\":\"{ts}\",\"runtime\":{{\"version\":\"19.2.1\"}},\"message\":{{\"role\":\"toolResult\",\"content\":[{{\"type\":\"text\",\"text\":\"{reszta}\"}}]}}}}"
            ),
            "asystent" => format!(
                "{{\"type\":\"message\",\"id\":\"c\",\"parentId\":\"b\",\"timestamp\":\"{ts}\",\"runtime\":{{\"version\":\"19.2.1\"}},\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"ok\"}}],\"usage\":{{\"input\":1}},\"stopReason\":\"{reszta}\",\"timestamp\":{}}}}}",
                (t * 1000.0) as i64
            ),
            "wyjscie" => format!(
                "{{\"type\":\"custom\",\"customType\":\"session_exit\",\"data\":{{\"reason\":\"dispose\",\"kind\":\"normal\",\"recordedAt\":\"{ts}\"}},\"id\":\"d\",\"parentId\":\"c\",\"timestamp\":\"{ts}\"}}"
            ),
            "dopisek" => format!(
                "{{\"type\":\"custom_message\",\"customType\":\"irc\",\"content\":\"hej\",\"id\":\"e\",\"parentId\":\"d\",\"timestamp\":\"{ts}\"}}"
            ),
            _ => panic!("zły typ"),
        }
        .into_bytes()
    }

    fn nowy_plik(katalog: &TempKatalog, nazwa: &str, t: f64) -> PathBuf {
        let p = katalog.sciezka.join(format!("{nazwa}.jsonl"));
        let mut f = File::create(&p).unwrap();
        writeln!(
            f,
            "{{\"type\":\"title\",\"v\":1,\"title\":\"\",\"pad\":\"{}\"}}",
            " ".repeat(100)
        )
        .unwrap();
        writeln!(
            f,
            "{{\"type\":\"session\",\"version\":3,\"id\":\"01a2\",\"timestamp\":\"{}\",\"cwd\":\"/tmp\"}}",
            iso(t)
        )
        .unwrap();
        File::create(katalog.sciezka.join(format!(".{nazwa}.jsonl.lock.os"))).unwrap();
        p
    }

    fn dopisz(p: &Path, linie: &[Vec<u8>]) {
        let mut f = OpenOptions::new().append(true).open(p).unwrap();
        for l in linie {
            f.write_all(l).unwrap();
            f.write_all(b"\n").unwrap();
        }
    }

    fn ustaw_mtime(p: &Path, t: SystemTime) {
        let f = OpenOptions::new().write(true).open(p).unwrap();
        f.set_modified(t).unwrap();
    }

    fn skanuj_std(katalog: &str) -> Result<Option<Vec<String>>, ()> {
        match fs::read_dir(katalog) {
            Ok(rd) => Ok(Some(
                rd.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect(),
            )),
            Err(_) => Ok(None),
        }
    }

    fn lista_nazw(k: &Katalog) -> Vec<String> {
        k.lista().iter().map(|w| w.nazwa.clone()).collect()
    }

    #[test]
    fn epoka_czyta_iso_z_z_i_ze_strefa() {
        assert_eq!(epoka(None), None);
        assert_eq!(epoka(Some(b"")), None);
        assert_eq!(epoka(Some(b"zly")), None);
        assert_eq!(epoka(Some(b"\xff")), None);
        let t = 1_795_900_000.0;
        let tekst = iso(t);
        assert!((epoka(Some(tekst.as_bytes())).unwrap() - t).abs() < 1e-3);
        assert!((epoka(Some(b"2026-11-28T21:06:40+00:00")).unwrap() - 1_795_900_000.0).abs() < 1e-6);
        assert!((epoka(Some(b"2026-11-28T22:06:40+01:00")).unwrap() - 1_795_900_000.0).abs() < 1e-6);
        assert_eq!(epoka(Some(b"2026-13-01T00:00:00Z")), None);
        assert_eq!(epoka(Some(b"2026-02-30T00:00:00Z")), None);
    }

    #[test]
    fn epoka_zgodna_z_pythonem() {
        let t = 1_795_900_000.0;
        let przypadki: &[(&[u8], f64)] = &[
            (b"20261128", 1_795_824_000.0),
            (b"20261128T210640Z", t),
            (b"2026-11-28 21:06:40", t),
            (b"2026-11-28t21:06:40", t),
            (b"2026-11-28T21:06:40,1234567", t + 0.123456),
            (b"2026-11-28T21:06:40+01", t - 3600.0),
            (b"2026-11-28T21:06:40+0100", t - 3600.0),
            (b"2026-11-28T21:06:40+01:60", t - 7200.0),
            (b"2026-11-28T21:06:40+01:00:30.5", t - 3630.5),
            (b"2026-11-28T21:06:40+01.5", t - 3600.5),
            (b"2026-11-28T21:06:40+01:30.5", t - 5400.5),
            (b"2026-11-28T21:06:40+0100.5", t - 3600.5),
            (b"2026-11-28T21:06:40+00:00:00.5", t - 0.5),
            (b"2026-11-28T21:06.5", 1_795_899_960.5),
            (b"2026-11-28T21.5", 1_795_899_600.5),
            (b"2026-11-28T21:06:40.123456+01:00:30.999999", t - 3630.876543),
            (b"2026-11-28T21:06:40 Z", t),
            (b"2026-W47-6", 1_795_219_200.0),
            (b"2026W476", 1_795_219_200.0),
            (b"2026-W47", 1_794_787_200.0),
            (b"2026-W53-1", 1_798_416_000.0),
            (b"2020W537", 1_609_632_000.0),
        ];
        for (tekst, oczekiwana) in przypadki {
            let wartosc = epoka_wartosc(tekst);
            assert!(
                (wartosc - oczekiwana).abs() < 1e-6,
                "{tekst:?}: {wartosc} != {oczekiwana}"
            );
        }
        for zly in [
            b"2026-11-28T23:59:60".as_slice(),
            b"2026-11-28T24:00",
            b"2026-11-28T24:00:01",
            b"2026-11-28T21:06:40z",
            b"2021-W53-1",
            b"2026-11-28T21:06:40+24:00",
            b"2026-11-28T21:06:40.",
            b"2026-11-28Z21:06:40",
            b"0000-01-01",
        ] {
            assert_eq!(epoka(Some(zly)), None, "{zly:?}");
        }
    }

    fn epoka_wartosc(tekst: &[u8]) -> f64 {
        epoka(Some(tekst)).unwrap_or_else(|| panic!("nie sparsowano {tekst:?}"))
    }

    #[test]
    fn round_zgodny_z_pythonem() {
        assert_eq!(zaokraglij_3(1.2345), 1.234);
        assert_eq!(zaokraglij_3(1.23456789012345), 1.235);
        assert_eq!(zaokraglij_3(0.0625), 0.062);
        assert_eq!(zaokraglij_3(0.1875), 0.188);
        assert_eq!(zaokraglij_3(1795900000.1235), 1795900000.124);
        assert_eq!(zaokraglij_3(1e20), 1e20);
        let z = zaokraglij_3(-0.0001);
        assert_eq!(z, 0.0);
        assert!(z.is_sign_negative());
        assert!(zaokraglij_3(f64::NAN).is_nan());
        assert_eq!(zaokraglij_3(f64::INFINITY), f64::INFINITY);
    }

    #[test]
    fn linie_zwraca_pelne_linie_i_przesuniecie() {
        assert_eq!(linie(b"", false), (Vec::new(), 0));
        assert_eq!(linie(b"abc", false), (Vec::new(), 0));
        let (l, ile) = linie(b"a\nb\nc", false);
        assert_eq!(l, vec![b"a".to_vec(), b"b".to_vec()]);
        assert_eq!(ile, 4);
        let (l, ile) = linie(b"reszta\na\nb\n", true);
        assert_eq!(l, vec![b"a".to_vec(), b"b".to_vec()]);
        assert_eq!(ile, 11);
        let (l, ile) = linie(b"reszta\n", true);
        assert!(l.is_empty());
        assert_eq!(ile, 7);
        let (l, ile) = linie(b"a\n\nb\n", false);
        assert_eq!(l, vec![b"a".to_vec(), b"b".to_vec()]);
        assert_eq!(ile, 5);
    }

    #[test]
    fn podagent_czyta_wpisy_i_widok() {
        let t = 1_795_900_000.0;
        let mut p = Podagent::nowy("P".to_string(), "/tmp/P.jsonl".to_string());
        assert_eq!(p.widok().stan, None);
        p.linia(
            &format!("{{\"type\":\"session\",\"timestamp\":\"{}\"}}", iso(t - 30.0)).into_bytes(),
            t - 30.0,
        );
        assert_eq!(p.stan.as_deref(), Some("pracuje"));
        assert_eq!(p.faza, "model");
        assert_eq!(p.od, Some(t - 30.0));
        assert!(p.glowa);
        p.linia(&format!("{{\"type\":\"custom\",\"customType\":\"tool_execution_start\",\"data\":{{\"toolName\":\"bash\"}},\"timestamp\":\"{}\"}}", iso(t - 5.0)).into_bytes(), t - 5.0);
        assert_eq!(p.faza, "narzedzie");
        assert_eq!(p.narzedzie, "bash");
        p.linia(
            &format!(
                "{{\"type\":\"message\",\"message\":{{\"role\":\"toolResult\"}},\"timestamp\":\"{}\"}}",
                iso(t - 4.0)
            )
            .into_bytes(),
            t - 4.0,
        );
        assert_eq!(p.faza, "model");
        p.linia(&format!("{{\"type\":\"message\",\"message\":{{\"role\":\"assistant\",\"stopReason\":\"stop\"}},\"timestamp\":\"{}\"}}", iso(t - 2.0)).into_bytes(), t - 2.0);
        assert_eq!(p.stan.as_deref(), Some("gotowe"));
        assert_eq!(p.faza, "");
        assert_eq!(p.koniec, Some(t - 2.0));
        let w = p.widok();
        assert_eq!(w.nazwa, "P");
        assert_eq!(w.stan.as_deref(), Some("gotowe"));
        assert_eq!(w.od, Some(zaokraglij_3(t - 30.0)));
        assert_eq!(w.koniec, Some(zaokraglij_3(t - 2.0)));
        assert!(w.model.is_none());
        p.ustaw_model(b"{\"type\":\"model_change\",\"model\":\"openai/gpt-6\"}");
        p.linia(b"{\"type\":\"thinking_level_change\",\"thinkingLevel\":\"high\"}", t);
        let w = p.widok();
        assert_eq!(w.model.as_deref(), Some("openai/gpt-6"));
        assert_eq!(w.poziom.as_deref(), Some("high"));
    }

    #[test]
    fn podagent_restart_aborted_error_i_session_exit() {
        let t = 1_795_900_000.0;
        let mut p = Podagent::nowy("P".to_string(), "/tmp/P.jsonl".to_string());
        p.linia(
            b"{\"type\":\"custom\",\"customType\":\"tool_execution_start\",\"data\":{\"toolName\":\"edit\"}}",
            t,
        );
        assert_eq!(p.stan.as_deref(), Some("pracuje"));
        p.linia(
            &format!(
                "{{\"type\":\"custom\",\"customType\":\"session_exit\",\"recordedAt\":\"{}\"}}",
                iso(t - 1.0)
            )
            .into_bytes(),
            t,
        );
        assert_eq!(p.stan.as_deref(), Some("przerwany"));
        assert_eq!(p.koniec, Some(t - 1.0));
        p.linia(b"{\"type\":\"custom_message\",\"customType\":\"irc\"}", t);
        assert_eq!(p.stan.as_deref(), Some("pracuje"));
        assert_eq!(p.koniec, None);
        p.linia(
            b"{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"stopReason\":\"aborted\"}}",
            t,
        );
        assert_eq!(p.stan.as_deref(), Some("przerwany"));
        p.linia(
            b"{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"stopReason\":\"error\"}}",
            t,
        );
        assert_eq!(p.stan.as_deref(), Some("blad"));
        p.linia(
            b"{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"stopReason\":\"toolUse\"}}",
            t,
        );
        assert_eq!(p.stan.as_deref(), Some("pracuje"));
        p.linia(b"{\"type\":\"custom\",\"customType\":\"session_exit\"}", t);
        assert_eq!(p.koniec, Some(t));
        p.linia(b"{\"type\":\"custom\",\"customType\":\"session_exit\"}", t + 1.0);
        assert_eq!(p.koniec, Some(t));
    }

    #[test]
    fn podagent_niepelnianie_linii_i_rola() {
        let t = 1_795_900_000.0;
        let mut p = Podagent::nowy("P".to_string(), "/tmp/P.jsonl".to_string());
        p.linia(b"{\"type\":\"message\",\"message\":{\"role\":\"user\"}}", t);
        assert_eq!(p.stan.as_deref(), Some("pracuje"));
        p.linia(b"{\"type\":\"message\",\"message\":{\"role\":\"developer\"}}", t);
        p.linia(b"{\"type\":\"message\",\"message\":{\"role\":\"bashExecution\"}}", t);
        p.linia(b"{\"type\":\"message\",\"message\":{\"role\":\"inny\"}}", t);
        p.linia(b"{\"type\":\"nieznany\"}", t);
        assert_eq!(p.stan.as_deref(), Some("pracuje"));
    }

    #[test]
    fn katalog_praca_narzedzie_koniec_i_znikniecie() {
        for inotify in [false, true] {
            if inotify && !cfg!(target_os = "linux") {
                continue;
            }
            let katalog = TempKatalog::nowy("praca");
            let t = teraz();
            let mut k = Katalog::nowy(katalog.str(), None, inotify, cfg!(target_os = "linux"));
            assert!(!k.tik(t, &mut skanuj_std).unwrap());
            assert!(k.lista().is_empty());
            let p = nowy_plik(&katalog, "PisanieNaZywo", t - 30.0);
            dopisz(&p, &[linia("narzedzie", t - 5.0, "bash")]);
            assert!(k.tik(t, &mut skanuj_std).unwrap());
            let widok = k.lista().to_vec();
            assert_eq!(widok.len(), 1);
            assert_eq!(widok[0].nazwa, "PisanieNaZywo");
            assert_eq!(widok[0].stan.as_deref(), Some("pracuje"));
            assert_eq!(widok[0].faza, "narzedzie");
            assert_eq!(widok[0].narzedzie, "bash");
            assert!((widok[0].od.unwrap() - (t - 30.0)).abs() < 0.01);
            assert!(!k.tik(t, &mut skanuj_std).unwrap());
            dopisz(&p, &[linia("wynik", t - 4.0, "y")]);
            assert!(k.tik(t, &mut skanuj_std).unwrap());
            assert_eq!(k.lista()[0].faza, "model");
            dopisz(&p, &[linia("wynik", t - 3.0, "y")]);
            assert!(!k.tik(t, &mut skanuj_std).unwrap());
            dopisz(&p, &[linia("asystent", t - 2.0, "stop")]);
            assert!(k.tik(t, &mut skanuj_std).unwrap());
            assert_eq!(k.lista()[0].stan.as_deref(), Some("gotowe"));
            assert!((k.lista()[0].koniec.unwrap() - (t - 2.0)).abs() < 0.01);
            dopisz(&p, &[linia("wyjscie", t - 1.0, "")]);
            assert!(!k.tik(t, &mut skanuj_std).unwrap());
            assert!(k.tik(t - 2.0 + PO_KONCU_S + 0.1, &mut skanuj_std).unwrap());
            assert!(k.lista().is_empty());
            k.zamknij();
        }
    }

    #[test]
    fn katalog_przerwany_restart_i_wznowienie() {
        let katalog = TempKatalog::nowy("restart");
        let t = teraz();
        let mut k = Katalog::nowy(katalog.str(), None, false, false);
        let p = nowy_plik(&katalog, "WidokiSzybciej", t - 60.0);
        dopisz(
            &p,
            &[linia("narzedzie", t - 9.0, "edit"), linia("wyjscie", t - 8.0, "")],
        );
        k.tik(t, &mut skanuj_std).unwrap();
        assert_eq!(k.lista()[0].stan.as_deref(), Some("przerwany"));
        assert!((k.lista()[0].koniec.unwrap() - (t - 8.0)).abs() < 0.01);
        dopisz(&p, &[linia("dopisek", t - 1.0, "")]);
        assert!(k.tik(t, &mut skanuj_std).unwrap());
        assert_eq!(k.lista()[0].stan.as_deref(), Some("pracuje"));
        assert_eq!(k.lista()[0].koniec, None);
        dopisz(&p, &[linia("asystent", t, "aborted")]);
        k.tik(t, &mut skanuj_std).unwrap();
        assert_eq!(k.lista()[0].stan.as_deref(), Some("przerwany"));
        k.zamknij();
    }

    #[test]
    fn katalog_ogon_duzego_transkryptu_i_niepelna_linia() {
        let katalog = TempKatalog::nowy("ogon");
        let t = teraz();
        let p = nowy_plik(&katalog, "Duzy", t - 3600.0);
        let duzo = "y".repeat(5000);
        let mut linie_duze = Vec::new();
        for _ in 0..400 {
            linie_duze.push(linia("wynik", t - 100.0, &duzo));
        }
        dopisz(&p, &linie_duze);
        dopisz(&p, &[linia("narzedzie", t - 2.0, "grep")]);
        let mut k = Katalog::nowy(katalog.str(), None, false, false);
        k.tik(t, &mut skanuj_std).unwrap();
        assert_eq!(k.lista()[0].narzedzie, "grep");
        assert!((k.lista()[0].od.unwrap() - (t - 3600.0)).abs() < 0.01);
        let idx = k.znajdz_idx("Duzy").unwrap();
        let bajt = zablokuj(&k.podagenci[idx].1).bajt;
        assert_eq!(bajt, fs::metadata(&p).unwrap().len() as i64);
        let kawalek = linia("asystent", t - 1.0, "stop");
        {
            let mut f = OpenOptions::new().append(true).open(&p).unwrap();
            f.write_all(&kawalek[..40]).unwrap();
        }
        assert!(!k.tik(t, &mut skanuj_std).unwrap());
        assert_eq!(k.lista()[0].stan.as_deref(), Some("pracuje"));
        {
            let mut f = OpenOptions::new().append(true).open(&p).unwrap();
            f.write_all(&kawalek[40..]).unwrap();
            f.write_all(b"\n").unwrap();
        }
        assert!(k.tik(t, &mut skanuj_std).unwrap());
        assert_eq!(k.lista()[0].stan.as_deref(), Some("gotowe"));
        let q = nowy_plik(&katalog, "Wielki", t - 50.0);
        dopisz(
            &q,
            &[
                linia("narzedzie", t - 3.0, "read"),
                linia("wynik", t - 2.0, &"z".repeat(OKNO_START * 2)),
            ],
        );
        let mut k2 = Katalog::nowy(katalog.str(), None, false, false);
        k2.tik(t, &mut skanuj_std).unwrap();
        let w = k2.lista().iter().find(|w| w.nazwa == "Wielki").unwrap();
        assert_eq!(w.faza, "model");
        k.zamknij();
        k2.zamknij();
    }

    #[test]
    fn katalog_stare_nieczytane_az_do_wznowienia_i_pominiete_pliki() {
        let katalog = TempKatalog::nowy("stare");
        let t = teraz();
        let stary = nowy_plik(&katalog, "AktualneHack", t - 3.0 * 86400.0);
        dopisz(&stary, &[linia("narzedzie", t - 3.0 * 86400.0, "bash")]);
        ustaw_mtime(&stary, SystemTime::now() - Duration::from_secs(3 * 86400));
        let mut f = File::create(katalog.sciezka.join("changes.jsonl")).unwrap();
        f.write_all(&linia("narzedzie", t, "bash")).unwrap();
        f.write_all(b"\n").unwrap();
        let mut f = File::create(katalog.sciezka.join("2026-10-14T15-41-26-227Z_01a13b13.jsonl")).unwrap();
        f.write_all(&linia("narzedzie", t, "bash")).unwrap();
        f.write_all(b"\n").unwrap();
        File::create(katalog.sciezka.join("1041.bash.log")).unwrap();
        let mut k = Katalog::nowy(katalog.str(), None, false, false);
        k.tik(t, &mut skanuj_std).unwrap();
        assert!(k.lista().is_empty());
        dopisz(&stary, &[linia("dopisek", t, "")]);
        let mut t2 = t;
        let mut znaleziono = false;
        for _ in 0..(ZIMNE_OBIEG_S / 0.15) as i32 + 2 {
            t2 += 0.15;
            if k.tik(t2, &mut skanuj_std).unwrap() {
                znaleziono = true;
                break;
            }
        }
        assert!(znaleziono);
        assert_eq!(lista_nazw(&k), vec!["AktualneHack".to_string()]);
        assert_eq!(k.lista()[0].stan.as_deref(), Some("pracuje"));
        fs::remove_file(&stary).unwrap();
        k.tik(t2 + 0.15, &mut skanuj_std).unwrap();
        k.tik(t2 + 0.3, &mut skanuj_std).unwrap();
        assert!(k.lista().is_empty());
        k.zamknij();
    }

    #[test]
    fn katalog_ziarno_mtime_katalogu_powtarza_przeglad() {
        let katalog = TempKatalog::nowy("ziarno");
        let mt_ns = stat_mtime_ns(&katalog.str()).unwrap();
        let mt = mt_ns as f64 / 1e9;
        let skany = Cell::new(0);
        let mut skanuj = |sciezka: &str| -> Result<Option<Vec<String>>, ()> {
            skany.set(skany.get() + 1);
            skanuj_std(sciezka)
        };
        let mut k = Katalog::nowy(katalog.str(), None, false, false);
        assert!(!k.tik(mt + 0.5, &mut skanuj).unwrap());
        assert_eq!(skany.get(), 1);
        assert!(!k.tik(mt + 3.0, &mut skanuj).unwrap());
        assert_eq!(skany.get(), 2);
        assert!(!k.tik(mt + 3.0, &mut skanuj).unwrap());
        assert_eq!(skany.get(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn katalog_martwy_proces_bez_session_exit() {
        use std::os::unix::fs::symlink;
        let katalog = TempKatalog::nowy("proc");
        let t = teraz();
        let p = nowy_plik(&katalog, "Zabity", t - 600.0);
        dopisz(&p, &[linia("narzedzie", t - 300.0, "bash")]);
        ustaw_mtime(&p, SystemTime::now() - Duration::from_secs(300));
        let q = nowy_plik(&katalog, "Czeka", t - 600.0);
        dopisz(&q, &[linia("narzedzie", t - 300.0, "wait")]);
        ustaw_mtime(&q, SystemTime::now() - Duration::from_secs(300));
        let proc = TempKatalog::nowy("proc-fd");
        fs::create_dir_all(proc.sciezka.join("4242").join("fd")).unwrap();
        symlink(&q, proc.sciezka.join("4242").join("fd").join("7")).unwrap();
        fs::create_dir_all(proc.sciezka.join("self")).unwrap();
        let mut k = Katalog::nowy(
            katalog.str(),
            Some(proc.sciezka.clone()),
            false,
            cfg!(target_os = "linux"),
        );
        assert!(k.tik(t, &mut skanuj_std).unwrap());
        let mapa: HashMap<String, String> = k
            .lista()
            .iter()
            .map(|w| (w.nazwa.clone(), w.stan.clone().unwrap_or_default()))
            .collect();
        assert_eq!(mapa.get("Czeka").map(String::as_str), Some("pracuje"));
        assert_eq!(mapa.get("Zabity").map(String::as_str), Some("przerwany"));
        assert_eq!(k.pid, Some(4242));
    }

    #[test]
    fn katalog_bez_proc_cisza_dluzsza_niz_limit() {
        let katalog = TempKatalog::nowy("bezproc");
        let t = teraz();
        let p = nowy_plik(&katalog, "Cichy", t - 600.0);
        dopisz(&p, &[linia("narzedzie", t - 200.0, "bash")]);
        ustaw_mtime(&p, SystemTime::now() - Duration::from_secs(200));
        let mut k = Katalog::nowy(katalog.str(), None, false, false);
        k.tik(t, &mut skanuj_std).unwrap();
        assert_eq!(k.lista()[0].stan.as_deref(), Some("pracuje"));
        assert!(k.tik(t + BEZ_PROC_S, &mut skanuj_std).unwrap());
        assert_eq!(k.lista()[0].stan.as_deref(), Some("przerwany"));
    }

    #[test]
    fn katalog_model_i_poziom_myslenia() {
        let katalog = TempKatalog::nowy("model");
        let t0 = 1_795_900_000.0;
        let zm = |t: f64, model: &str| {
            format!(
                "{{\"type\":\"model_change\",\"id\":\"m\",\"parentId\":null,\"timestamp\":\"{}\",\"runtime\":{{\"version\":\"19.2.1\"}},\"model\":\"{model}\"}}",
                iso(t)
            )
            .into_bytes()
        };
        let poziom = format!(
            "{{\"type\":\"thinking_level_change\",\"id\":\"t\",\"parentId\":\"m\",\"timestamp\":\"{}\",\"thinkingLevel\":\"medium\",\"configured\":\"medium\"}}",
            iso(t0)
        )
        .into_bytes();
        let p = nowy_plik(&katalog, "Stary", t0 - 600.0);
        dopisz(
            &p,
            &[
                zm(t0 - 600.0, "anthropic/claude-fable-5-2"),
                poziom,
                zm(t0 - 500.0, "anthropic/claude-opus-5-5"),
                linia("wynik", t0 - 400.0, &"x".repeat(OKNO_START * 2)),
                linia("narzedzie", t0 - 5.0, "bash"),
            ],
        );
        let q = nowy_plik(&katalog, "BezModelu", t0 - 60.0);
        dopisz(&q, &[linia("narzedzie", t0 - 5.0, "read")]);
        let mut k = Katalog::nowy(katalog.str(), None, false, false);
        k.tik(t0, &mut skanuj_std).unwrap();
        let widok: HashMap<String, Widok> = k.lista().iter().map(|w| (w.nazwa.clone(), w.clone())).collect();
        assert_eq!(widok["Stary"].model.as_deref(), Some("anthropic/claude-opus-5-5"));
        assert_eq!(widok["Stary"].poziom.as_deref(), Some("medium"));
        assert!(widok["BezModelu"].model.is_none());
        assert!(widok["BezModelu"].poziom.is_none());
        dopisz(&p, &[zm(t0 + 1.0, "openai/gpt-6")]);
        ustaw_mtime(&p, SystemTime::now() + Duration::from_secs(1));
        assert!(k.tik(t0 + 3.0, &mut skanuj_std).unwrap());
        let widok: HashMap<String, Widok> = k.lista().iter().map(|w| (w.nazwa.clone(), w.clone())).collect();
        assert_eq!(widok["Stary"].model.as_deref(), Some("openai/gpt-6"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn inotify_czyta_zdarzenia_i_zamyka() {
        let katalog = TempKatalog::nowy("inotify");
        let mut inotify = Inotify::nowy(&katalog.str()).unwrap();
        assert!(inotify.fd() >= 0);
        let p = katalog.sciezka.join("Nowy.jsonl");
        File::create(&p).unwrap();
        let (_zm, nowe, usun, tryb) = inotify.czytaj();
        assert!(nowe.contains("Nowy"));
        assert!(usun.is_empty());
        assert_eq!(tryb, "");
        inotify.zamknij();
        assert_eq!(inotify.fd(), -1);
        inotify.zamknij();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn katalog_inotify_wykrywa_nowy_plik_i_dopisek() {
        let katalog = TempKatalog::nowy("inotify-katalog");
        let t = teraz();
        let mut k = Katalog::nowy(katalog.str(), None, true, true);
        assert!(!k.tik(t, &mut skanuj_std).unwrap());
        assert_eq!(k.tryb(), "inotify");
        let p = nowy_plik(&katalog, "NaZywo", t - 10.0);
        dopisz(&p, &[linia("narzedzie", t - 5.0, "bash")]);
        assert!(k.tik(t, &mut skanuj_std).unwrap());
        assert_eq!(lista_nazw(&k), vec!["NaZywo".to_string()]);
        assert_eq!(k.lista()[0].stan.as_deref(), Some("pracuje"));
        k.zamknij();
        assert_eq!(k.tryb(), "stat");
    }

    struct AtrapaWpis {
        klucz: String,
        blad: bool,
        sesje: Option<String>,
        sesja: String,
    }

    struct AtrapaOtoczenia {
        wpisy: Vec<AtrapaWpis>,
        pliki: HashMap<String, String>,
        sygnatury: HashMap<String, Option<SygKatalogu>>,
        pomocnicy: HashMap<String, Vec<Wartosc>>,
        pomocnicy_czytane: usize,
        pomocnicy_nie: bool,
        zdarzenia: Vec<(String, Zdarzenie)>,
        logi: Vec<String>,
        proc: Option<PathBuf>,
        blad_pliku: Option<String>,
        blad_nadaj: Option<String>,
        skan: Vec<String>,
    }

    #[derive(Debug)]
    struct BladAtrapy(String);

    impl BladOtoczenia for BladAtrapy {
        fn nazwa_wyjatku(&self) -> String {
            self.0.clone()
        }
    }

    impl AtrapaOtoczenia {
        fn nowe() -> Self {
            AtrapaOtoczenia {
                wpisy: Vec::new(),
                pliki: HashMap::new(),
                sygnatury: HashMap::new(),
                pomocnicy: HashMap::new(),
                pomocnicy_czytane: 0,
                pomocnicy_nie: false,
                zdarzenia: Vec::new(),
                logi: Vec::new(),
                proc: None,
                blad_pliku: None,
                blad_nadaj: None,
                skan: Vec::new(),
            }
        }
    }

    impl OtoczenieCzujnika for AtrapaOtoczenia {
        type Wpis = AtrapaWpis;
        type Blad = BladAtrapy;

        fn wpisy(&mut self) -> Result<Vec<Self::Wpis>, Self::Blad> {
            Ok(self
                .wpisy
                .iter()
                .map(|w| AtrapaWpis {
                    klucz: w.klucz.clone(),
                    blad: w.blad,
                    sesje: w.sesje.clone(),
                    sesja: w.sesja.clone(),
                })
                .collect())
        }

        fn czy_pominac(&mut self, w: &Self::Wpis) -> Result<bool, Self::Blad> {
            Ok(w.blad || w.sesje.is_none() || w.sesja.is_empty())
        }

        fn klucz(&mut self, w: &Self::Wpis) -> Result<String, Self::Blad> {
            Ok(format!("s:{}", w.klucz))
        }

        fn sygnatura_katalogu(&mut self, w: &Self::Wpis) -> Result<Option<SygKatalogu>, Self::Blad> {
            Ok(self.sygnatury.get(&w.klucz).cloned().flatten())
        }

        fn plik_sesji(&mut self, w: &Self::Wpis) -> Result<Option<String>, Self::Blad> {
            if let Some(b) = &self.blad_pliku {
                return Err(BladAtrapy(b.clone()));
            }
            Ok(self.pliki.get(&w.klucz).cloned())
        }

        fn ma_pomocnikow(&self) -> bool {
            !self.pomocnicy_nie
        }

        fn pomocnicy(&mut self, w: &Self::Wpis) -> Result<Vec<Wartosc>, Self::Blad> {
            self.pomocnicy_czytane += 1;
            Ok(self.pomocnicy.get(&w.klucz).cloned().unwrap_or_default())
        }

        fn proc_katalogu(&mut self) -> Result<Option<PathBuf>, Self::Blad> {
            Ok(self.proc.clone())
        }

        fn nadaj(&mut self, typ: &str, zdarzenie: &Zdarzenie) -> Result<(), Self::Blad> {
            if let Some(b) = &self.blad_nadaj {
                return Err(BladAtrapy(b.clone()));
            }
            self.zdarzenia.push((typ.to_string(), zdarzenie.clone()));
            Ok(())
        }

        fn log(&mut self, tekst: &str) -> Result<(), Self::Blad> {
            self.logi.push(tekst.to_string());
            Ok(())
        }

        fn skanuj(&mut self, katalog: &str) -> Result<Option<Vec<String>>, Self::Blad> {
            self.skan.push(katalog.to_string());
            skanuj_std(katalog).map_err(|_| BladAtrapy("OSError".to_string()))
        }
    }

    #[test]
    fn czujnik_zdarzenie_tylko_przy_zmianie() {
        let tmp = TempKatalog::nowy("czujnik");
        let sesje = tmp.sciezka.join("sesje");
        fs::create_dir_all(&sesje).unwrap();
        let plik = sesje.join("2026-11-15T13-42-44-107Z_01a1df72-2c8b.jsonl");
        File::create(&plik).unwrap();
        let katalog_sesji = plik.to_string_lossy().trim_end_matches(".jsonl").to_string();
        let t = teraz();
        let mut ot = AtrapaOtoczenia::nowe();
        ot.wpisy.push(AtrapaWpis {
            klucz: "op".to_string(),
            blad: false,
            sesje: Some(sesje.to_string_lossy().into_owned()),
            sesja: "01a1df72-2c8b".to_string(),
        });
        ot.pliki.insert("op".to_string(), plik.to_string_lossy().into_owned());
        ot.sygnatury.insert(
            "op".to_string(),
            Some(SygKatalogu {
                sesje: sesje.to_string_lossy().into_owned(),
                sesja: "01a1df72-2c8b".to_string(),
                ino: 1,
                mtime_ns: 1,
            }),
        );
        ot.pomocnicy_nie = true;
        let mut cz = Czujnik::nowy(false);
        assert!(cz.tik(t, &mut ot).unwrap().is_empty());
        assert!(ot.zdarzenia.is_empty());
        assert_eq!(cz.stan("s:op").podagenci_at, t);
        let kat = PathBuf::from(&katalog_sesji);
        fs::create_dir_all(&kat).unwrap();
        let p = kat.join("ZapleczeSzybciej.jsonl");
        {
            let mut f = File::create(&p).unwrap();
            writeln!(
                f,
                "{{\"type\":\"session\",\"version\":3,\"id\":\"01a2\",\"timestamp\":\"{}\",\"cwd\":\"/tmp\"}}",
                iso(t - 10.0)
            )
            .unwrap();
        }
        dopisz(&p, &[linia("narzedzie", t, "wait")]);
        let z = cz.tik(t + 0.1, &mut ot).unwrap();
        assert_eq!(z.len(), 1);
        assert_eq!(ot.zdarzenia.len(), 1);
        assert_eq!(ot.zdarzenia[0].0, "rozmowca.podagenci");
        assert_eq!(z[0].klucz, "s:op");
        assert_eq!(cz.stan("s:op").podagenci, z[0].podagenci);
        assert!(cz.tik(t + 0.2, &mut ot).unwrap().is_empty());
        assert_eq!(ot.zdarzenia.len(), 1);
        cz.zamknij();
    }

    #[test]
    fn czujnik_pomocnicy_i_znikanie_klucza() {
        let tmp = TempKatalog::nowy("czujnik-pom");
        let sesje = tmp.sciezka.join("sesje");
        fs::create_dir_all(&sesje).unwrap();
        let plik = sesje.join("sesja.jsonl");
        File::create(&plik).unwrap();
        fs::create_dir_all(sesje.join("sesja")).unwrap();
        let t = teraz();
        let mut ot = AtrapaOtoczenia::nowe();
        ot.wpisy.push(AtrapaWpis {
            klucz: "op".to_string(),
            blad: false,
            sesje: Some(sesje.to_string_lossy().into_owned()),
            sesja: "id".to_string(),
        });
        ot.pliki.insert("op".to_string(), plik.to_string_lossy().into_owned());
        let pomocnik = vec![Wartosc::Slownik(vec![
            ("nazwa".to_string(), Wartosc::Str("Neon: przegląd".to_string())),
            ("stan".to_string(), Wartosc::Str("pracuje".to_string())),
        ])];
        let mut cz = Czujnik::nowy(false);
        assert!(cz.tik(t, &mut ot).unwrap().is_empty());
        assert_eq!(ot.pomocnicy_czytane, 1);
        ot.pomocnicy.insert("op".to_string(), pomocnik.clone());
        assert!(cz.tik(t + 0.1, &mut ot).unwrap().is_empty());
        assert_eq!(ot.pomocnicy_czytane, 1);
        let z = cz.tik(t + POMOCNICY_S + 0.1, &mut ot).unwrap();
        assert_eq!(z.len(), 1);
        assert_eq!(z[0].podagenci, pomocnik);
        ot.pomocnicy.clear();
        let z = cz.tik(t + 2.0 * POMOCNICY_S + 0.2, &mut ot).unwrap();
        assert_eq!(z.len(), 1);
        assert!(z[0].podagenci.is_empty());
        ot.wpisy.clear();
        let z = cz.tik(t + 2.0 * POMOCNICY_S + 0.3, &mut ot).unwrap();
        assert!(z.is_empty());
        assert_eq!(cz.stan("s:op").podagenci_at, t + 2.0 * POMOCNICY_S + 0.3);
        cz.zamknij();
    }

    #[test]
    fn czujnik_blad_pomocnikow_jest_logowany_i_klucz_znika() {
        let tmp = TempKatalog::nowy("czujnik-blad");
        let sesje = tmp.sciezka.join("sesje");
        fs::create_dir_all(&sesje).unwrap();
        let plik = sesje.join("sesja.jsonl");
        File::create(&plik).unwrap();
        let t = teraz();
        let mut ot = AtrapaOtoczenia::nowe();
        ot.wpisy.push(AtrapaWpis {
            klucz: "op".to_string(),
            blad: false,
            sesje: Some(sesje.to_string_lossy().into_owned()),
            sesja: "id".to_string(),
        });
        ot.pliki.insert("op".to_string(), plik.to_string_lossy().into_owned());
        ot.blad_pliku = Some("ValueError".to_string());
        let mut cz = Czujnik::nowy(false);
        assert!(cz.tik(t, &mut ot).is_err());
        ot.blad_pliku = None;
        let kat = sesje.join("sesja");
        fs::create_dir_all(&kat).unwrap();
        let p = kat.join("Nowy.jsonl");
        let mut f = File::create(&p).unwrap();
        writeln!(
            f,
            "{{\"type\":\"session\",\"version\":3,\"id\":\"01a2\",\"timestamp\":\"{}\",\"cwd\":\"/tmp\"}}",
            iso(t - 10.0)
        )
        .unwrap();
        dopisz(&p, &[linia("narzedzie", t, "bash")]);
        ot.blad_nadaj = Some("RuntimeError".to_string());
        let wynik = cz.tik(t, &mut ot);
        assert!(wynik.is_ok());
        assert!(ot.logi.iter().any(|l| l == "jarvo-hq: podagenci omp: RuntimeError"));
        cz.zamknij();
    }

    #[test]
    fn wartosc_i_stan_maja_pythonowe_porownanie() {
        assert_eq!(Wartosc::Int(1), Wartosc::Float(1.0));
        assert_eq!(Wartosc::Bool(true), Wartosc::Int(1));
        let a = Wartosc::Slownik(vec![
            ("a".to_string(), Wartosc::Int(1)),
            ("b".to_string(), Wartosc::Str("x".to_string())),
        ]);
        let b = Wartosc::Slownik(vec![
            ("b".to_string(), Wartosc::Str("x".to_string())),
            ("a".to_string(), Wartosc::Float(1.0)),
        ]);
        assert_eq!(a, b);
        let stan = StanCzujnika {
            podagenci: vec![a],
            podagenci_at: 12.5,
        };
        match stan.do_wartosci() {
            Wartosc::Slownik(pola) => assert_eq!(pola.len(), 2),
            _ => panic!("oczekiwano słownika"),
        }
    }
}
