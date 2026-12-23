//! Podagenci sesji omp na żywo w panelu (docs/HQ.md „Podagenci omp”).

use std::collections::{BTreeSet, HashMap};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, NaiveDateTime};
use serde_json::{Map, Number, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::zaokraglij;
use jarvo_fundament::system;

use crate::hq_prace_w_tle::{Ochrona, Prace, Zrodlo};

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

pub const POMIN: [&str; 1] = ["changes"];
pub const KONIEC: [&str; 3] = ["gotowe", "przerwany", "blad"];

#[cfg(target_os = "linux")]
use libc::{
    IN_CREATE, IN_DELETE, IN_DELETE_SELF, IN_IGNORED, IN_MODIFY, IN_MOVE_SELF, IN_MOVED_FROM, IN_MOVED_TO,
    IN_Q_OVERFLOW,
};

/// `(i-węzeł, rozmiar, mtime_ns)` z `stat` transkryptu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Syg {
    pub ino: u64,
    pub rozmiar: i64,
    pub mtime_ns: i64,
}

pub(crate) fn liczba(v: f64) -> Value {
    Number::from_f64(v).map_or(Value::Null, Value::Number)
}

/// Tokeny i koszt (ceny API) zsumowane z wpisów `usage` transkryptu.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Zuzycie {
    pub wejscie: u64,
    pub wyjscie: u64,
    pub pamiec: u64,
    pub koszt: f64,
}

impl Zuzycie {
    /// Pole `usage` stoi na końcu wpisu asystenta; ostatnie wystąpienie, bo treść wiadomości może mieć własne.
    fn dodaj(&mut self, tyl: &[u8]) {
        let pole = b"\"usage\":";
        let Some(i) = memchr::memmem::rfind(tyl, pole) else {
            return;
        };
        let dane = &tyl[i + pole.len()..];
        let Some(Ok(u)) = serde_json::Deserializer::from_slice(dane).into_iter::<Value>().next() else {
            return;
        };
        let ile = |klucz: &str| u[klucz].as_u64().unwrap_or(0);
        self.wejscie += ile("input") + ile("cacheWrite");
        self.wyjscie += ile("output");
        self.pamiec += ile("cacheRead");
        self.koszt += u["cost"]["total"].as_f64().unwrap_or(0.0);
    }

    fn json(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("wejscie".to_owned(), Value::from(self.wejscie));
        mapa.insert("wyjscie".to_owned(), Value::from(self.wyjscie));
        mapa.insert("pamiec".to_owned(), Value::from(self.pamiec));
        mapa.insert("koszt".to_owned(), liczba(zaokraglij(self.koszt, 4)));
        Value::Object(mapa)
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
    /// Liczba kroków i zużycie; brak, gdy transkrypt nie był policzony od początku.
    pub licznik: Option<(u32, Zuzycie)>,
}

impl Widok {
    pub fn json(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("nazwa".to_owned(), Value::String(self.nazwa.clone()));
        mapa.insert(
            "stan".to_owned(),
            self.stan.as_ref().map_or(Value::Null, |s| Value::String(s.clone())),
        );
        mapa.insert("faza".to_owned(), Value::String(self.faza.clone()));
        mapa.insert("narzedzie".to_owned(), Value::String(self.narzedzie.clone()));
        mapa.insert("od".to_owned(), self.od.map_or(Value::Null, liczba));
        mapa.insert("koniec".to_owned(), self.koniec.map_or(Value::Null, liczba));
        if let Some(model) = &self.model {
            mapa.insert("model".to_owned(), Value::String(model.clone()));
            if let Some(poziom) = &self.poziom {
                mapa.insert("poziom".to_owned(), Value::String(poziom.clone()));
            }
        }
        if let Some((kroki, zuzycie)) = &self.licznik {
            mapa.insert("kroki".to_owned(), Value::from(*kroki));
            mapa.insert("zuzycie".to_owned(), zuzycie.json());
        }
        Value::Object(mapa)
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
    pub kroki: u32,
    pub zuzycie: Zuzycie,
    /// Licznik obejmuje cały transkrypt do `bajt`.
    pub policzone: bool,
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
            kroki: 0,
            zuzycie: Zuzycie::default(),
            policzone: true,
        }
    }

    fn licz(&mut self, rola: &[u8], ln: &[u8]) {
        if rola == b"toolResult" {
            self.kroki += 1;
        } else if rola == b"assistant" {
            self.zuzycie.dodaj(&ln[ln.len().saturating_sub(TYL)..]);
        }
    }

    /// Licznik z całego transkryptu; stan czyta się z ogona, więc długi plik wymaga osobnego przejścia.
    fn policz_od_poczatku(&mut self) {
        let Ok(plik) = fs::File::open(&self.sciezka) else {
            return;
        };
        self.kroki = 0;
        self.zuzycie = Zuzycie::default();
        let mut dane = BufReader::with_capacity(1 << 16, plik.take(self.bajt.max(0) as u64));
        let mut ln = Vec::new();
        while dane.read_until(b'\n', &mut ln).is_ok_and(|n| n > 0) {
            let przod = &ln[..ln.len().min(PRZOD)];
            if dopasuj_typ(przod).is_some_and(|(typ, _)| typ == b"message") {
                self.licz(szukaj_rola(przod).unwrap_or(b""), &ln);
            }
            ln.clear();
        }
        self.policzone = true;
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
                    Some(g) => epoka(g),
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
                    Some(g) => epoka(g),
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
        self.licz(rola, ln);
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
                Some(g) => epoka(g),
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
            licznik: self.policzone.then_some((self.kroki, self.zuzycie)),
        }
    }
}

fn opcjonalne_round(v: Option<f64>) -> Option<f64> {
    match v {
        Some(x) if x != 0.0 => Some(zaokraglij(x, 3)),
        _ => None,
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

/// Czas z wpisu omp (ISO 8601 z `Z` albo strefą; czas naiwny jako UTC).
pub fn epoka(surowy: &[u8]) -> Option<f64> {
    let tekst = std::str::from_utf8(surowy).ok()?;
    let czas = match DateTime::parse_from_rfc3339(tekst) {
        Ok(czas) => czas,
        Err(_) => NaiveDateTime::parse_from_str(tekst, "%Y-%m-%dT%H:%M:%S%.f")
            .or_else(|_| NaiveDateTime::parse_from_str(tekst, "%Y-%m-%dT%H:%M:%S"))
            .ok()?
            .and_utc()
            .fixed_offset(),
    };
    Some(czas.timestamp() as f64 + f64::from(czas.timestamp_subsec_nanos()) / 1_000_000_000.0)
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

pub(crate) struct InfoPliku {
    pub(crate) syg: Syg,
    pub(crate) ruch: f64,
}

#[cfg(unix)]
pub(crate) fn stat_plik(sciezka: &str) -> io::Result<InfoPliku> {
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
pub(crate) fn stat_plik(sciezka: &str) -> io::Result<InfoPliku> {
    use system::windows::{informacje_pliku, zloz_u64};
    let info = informacje_pliku(std::path::Path::new(sciezka), true)?;
    let czas = info.ftLastWriteTime;
    let ft = i128::from(zloz_u64(czas.dwHighDateTime, czas.dwLowDateTime));
    let mtime_ns = ((ft - 116_444_736_000_000_000) * 100) as i64;
    Ok(InfoPliku {
        syg: Syg {
            ino: zloz_u64(info.nFileIndexHigh, info.nFileIndexLow),
            rozmiar: zloz_u64(info.nFileSizeHigh, info.nFileSizeLow) as i64,
            mtime_ns,
        },
        ruch: mtime_ns as f64 / 1e9,
    })
}

#[cfg(unix)]
pub(crate) fn stat_mtime_ns(sciezka: &str) -> io::Result<i64> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(sciezka)?;
    Ok(meta.mtime() * 1_000_000_000 + meta.mtime_nsec())
}

#[cfg(windows)]
pub(crate) fn stat_mtime_ns(sciezka: &str) -> io::Result<i64> {
    use std::os::windows::fs::MetadataExt;
    let meta = fs::metadata(sciezka)?;
    let ft = meta.last_write_time() as i128;
    Ok(((ft - 116_444_736_000_000_000i128) * 100) as i64)
}

fn sciezka_transkryptu(katalog: &str, nazwa: &str) -> String {
    let plik = format!("{nazwa}.jsonl");
    system::join(OsStr::new(katalog), OsStr::new(&plik))
        .to_string_lossy()
        .into_owned()
}

fn nazwy_katalogu(katalog: &str) -> Option<Vec<String>> {
    let wejscie = fs::read_dir(katalog).ok()?;
    let mut nazwy = Vec::new();
    for element in wejscie {
        nazwy.push(element.ok()?.file_name().to_string_lossy().into_owned());
    }
    Some(nazwy)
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

/// Nowe linie transkryptu, gdy plik się zmienił: `Some(czy zmienił się widok)`, bez zmiany pliku `None`.
pub(crate) fn odswiez(p: &mut Podagent) -> Option<bool> {
    let info = stat_plik(&p.sciezka).ok()?;
    let syg = info.syg;
    if p.syg == Some(syg) {
        return None;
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
    czytaj_podagenta(p, syg.rozmiar);
    if !p.glowa && p.stan.is_some() {
        glowa_podagenta(p);
    }
    if !p.policzone && p.stan.as_deref() == Some("pracuje") {
        p.policz_od_poczatku();
    }
    Some(p.widok() != przed)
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
        p.kroki = 0;
        p.zuzycie = Zuzycie::default();
        p.policzone = start1 == 0;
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
            p.od = epoka(c);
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
    let Some(zmiana) = odswiez(&mut p) else {
        return false;
    };
    if !gorace.iter().any(|(n, _)| n == &p.nazwa) {
        gorace.push((p.nazwa.clone(), Arc::clone(uchwyt)));
        zimne.retain(|n| n != &p.nazwa);
    }
    zmiana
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
        let maska = IN_MODIFY | IN_MOVED_FROM | IN_MOVED_TO | IN_CREATE | IN_DELETE | IN_DELETE_SELF | IN_MOVE_SELF;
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
                let maska = u32::from_ne_bytes(dane[i + 4..i + 8].try_into().unwrap_or([0; 4]));
                let nlen = u32::from_ne_bytes(dane[i + 12..i + 16].try_into().unwrap_or([0; 4]));
                let od = i + 16;
                let do_ = od.saturating_add(nlen as usize).min(dane.len());
                let mut nazwa = &dane[od..do_];
                while nazwa.last() == Some(&0) {
                    nazwa = &nazwa[..nazwa.len() - 1];
                }
                i = od.saturating_add(nlen as usize);
                if maska & (IN_DELETE_SELF | IN_MOVE_SELF | IN_IGNORED) != 0 {
                    tryb = "koniec".to_string();
                } else if maska & IN_Q_OVERFLOW != 0 && tryb.is_empty() {
                    tryb = "przeglad".to_string();
                } else if let Some(baza) = nazwa.strip_suffix(b".jsonl") {
                    let s = String::from_utf8_lossy(baza).into_owned();
                    if maska & (IN_DELETE | IN_MOVED_FROM) != 0 {
                        usun.insert(s.clone());
                        nowe.remove(&s);
                    } else if maska & (IN_CREATE | IN_MOVED_TO) != 0 {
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
    pub fn nowy(katalog: String, proc: Option<PathBuf>, inotify: bool) -> Self {
        Katalog {
            katalog,
            proc: proc.filter(|p| p.is_dir()),
            inotify: inotify && cfg!(target_os = "linux"),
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
    pub fn tik(&mut self, teraz: f64) -> bool {
        let zmiana = if self.in_.is_some() {
            self.zdarzenia(teraz)
        } else {
            self.odpytaj(teraz)
        };
        self.ochlodz(teraz);
        let zmiana = zmiana | self.martwi(teraz);
        if !zmiana && (self.wygasa.is_none() || self.wygasa.is_some_and(|w| teraz < w)) && self.jest {
            return false;
        }
        self.ustaw_liste(teraz)
    }

    pub fn zdarzenia(&mut self, teraz: f64) -> bool {
        let (mut zm, nowe, usun, tryb) = match self.in_.as_ref() {
            Some(i) => zablokuj(i).czytaj(),
            None => return self.odpytaj(teraz),
        };
        if tryb == "koniec" {
            self.zamknij();
            return self.odpytaj(teraz);
        }
        if tryb == "przeglad" {
            let a = self.przeglad(teraz);
            let b = self.wszystkie(teraz);
            return a | b;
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
                let sciezka = sciezka_transkryptu(&self.katalog, &n);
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
        zmiana
    }

    pub fn wszystkie(&mut self, teraz: f64) -> bool {
        let nazwy: Vec<String> = self.podagenci.iter().map(|(n, _)| n.clone()).collect();
        let mut zmiana = false;
        for n in nazwy {
            zmiana |= self.sprawdz_nazwa(&n, teraz);
        }
        zmiana
    }

    pub fn odpytaj(&mut self, teraz: f64) -> bool {
        let mt = match stat_mtime_ns(&self.katalog) {
            Ok(mt) => mt,
            Err(_) => {
                let byl = self.jest;
                self.podagenci.clear();
                self.gorace.clear();
                self.zimne.clear();
                self.mtime = None;
                self.jest = false;
                return byl;
            }
        };
        self.jest = true;
        if self.inotify {
            match Inotify::nowy(&self.katalog) {
                Ok(i) => self.in_ = Some(Arc::new(Mutex::new(i))),
                Err(_) => self.inotify = false,
            }
            if self.in_.is_some() {
                let a = self.przeglad(teraz);
                let b = self.wszystkie(teraz);
                return a | b;
            }
        }
        let mut zmiana = false;
        if self.mtime != Some(mt) || self.przeglad_t - (mt as f64) / 1e9 < ZIARNO_S {
            self.mtime = Some(mt);
            self.przeglad_t = teraz;
            zmiana = self.przeglad(teraz);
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
        zmiana
    }

    pub fn przeglad(&mut self, teraz: f64) -> bool {
        let Some(wejsciowe) = nazwy_katalogu(&self.katalog) else {
            return false;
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
            let sciezka = sciezka_transkryptu(&self.katalog, &n);
            let p = Arc::new(Mutex::new(Podagent::nowy(n.clone(), sciezka.clone())));
            self.wstaw_podagenta(n.clone(), Arc::clone(&p));
            match stat_plik(&sciezka) {
                Ok(info) => {
                    if teraz - info.ruch > STARY_S {
                        let mut p = zablokuj(&p);
                        p.syg = Some(info.syg);
                        p.bajt = info.syg.rozmiar;
                        p.policzone = false;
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
        zmiana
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
    pub podagenci: Vec<Value>,
    pub podagenci_at: f64,
}

impl StanCzujnika {
    pub fn json(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("podagenci".to_owned(), Value::Array(self.podagenci.clone()));
        mapa.insert("podagenci_at".to_owned(), liczba(self.podagenci_at));
        Value::Object(mapa)
    }
}

/// Zdarzenie `rozmowca.podagenci`.
#[derive(Debug, Clone, PartialEq)]
pub struct Zdarzenie {
    pub klucz: String,
    pub podagenci: Vec<Value>,
    pub at: f64,
}

impl Zdarzenie {
    pub fn json(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("klucz".to_owned(), Value::String(self.klucz.clone()));
        mapa.insert("podagenci".to_owned(), Value::Array(self.podagenci.clone()));
        mapa.insert("at".to_owned(), liczba(self.at));
        Value::Object(mapa)
    }
}

/// Błąd wywołania zwrotnego otoczenia czujnika z nazwą wyjątku Pythona.
pub trait BladOtoczenia {
    fn nazwa_wyjatku(&self) -> String;
}

/// Operacje otoczenia czujnika (panel albo atrapa w testach).
pub trait OtoczenieCzujnika: Ochrona {
    type Wpis;
    type Blad: BladOtoczenia;

    fn wpisy(&mut self) -> Result<Vec<Self::Wpis>, Self::Blad>;
    fn czy_pominac(&mut self, w: &Self::Wpis) -> Result<bool, Self::Blad>;
    fn klucz(&mut self, w: &Self::Wpis) -> Result<String, Self::Blad>;
    fn sygnatura_katalogu(&mut self, w: &Self::Wpis) -> Result<Option<SygKatalogu>, Self::Blad>;
    fn plik_sesji(&mut self, w: &Self::Wpis) -> Result<Option<String>, Self::Blad>;
    /// Rejestr prac w tle sesji (`<skrzynka>/w-tle`).
    fn katalog_prac(&mut self, w: &Self::Wpis) -> Option<PathBuf>;
    fn proc_katalogu(&mut self) -> Result<Option<PathBuf>, Self::Blad>;
    fn nadaj(&mut self, typ: &str, zdarzenie: &Zdarzenie) -> Result<(), Self::Blad>;
    fn log(&mut self, tekst: &str) -> Result<(), Self::Blad>;
}

/// Podagenci sesji wszystkich rozmówców omp.
#[derive(Debug)]
pub struct Czujnik {
    pub prace: HashMap<String, Prace>,
    pub katalogi: HashMap<String, WspolnyKatalog>,
    pub pliki: HashMap<String, (Option<SygKatalogu>, Option<String>)>,
    pub stan: HashMap<String, StanCzujnika>,
}

impl Czujnik {
    pub fn nowy() -> Self {
        Czujnik {
            prace: HashMap::new(),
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
        klucze.extend(self.prace.keys().cloned());
        for klucz in klucze {
            if widziane.contains(&klucz) {
                continue;
            }
            if let Some(k) = self.katalogi.remove(&klucz) {
                zablokuj(&k).zamknij();
            }
            self.prace.remove(&klucz);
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
        let (inni, mut zmiana) = self.prace_w_tle(klucz, w, teraz, ot)?;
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
            let nowy = Arc::new(Mutex::new(Katalog::nowy(katalog, proc, true)));
            self.katalogi.insert(klucz.to_string(), nowy);
        }
        let zmiana_tik = {
            let Some(k) = self.katalogi.get(klucz) else {
                return Ok(zdarzenia);
            };
            let mut k = zablokuj(k);
            k.tik(teraz)
        };
        let lista: Vec<Value> = match self.katalogi.get(klucz) {
            Some(k) => zablokuj(k).lista.iter().map(Widok::json).collect(),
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

    /// Prace puszczone poza listą podagentów (osobne programy) w tym samym kształcie co podagenci.
    fn prace_w_tle<O: OtoczenieCzujnika>(
        &mut self,
        klucz: &str,
        w: &O::Wpis,
        teraz: f64,
        ot: &mut O,
    ) -> Result<(Vec<Value>, bool), O::Blad> {
        let Some(katalog) = ot.katalog_prac(w) else {
            let bylo = self.prace.remove(klucz).is_some_and(|p| !p.lista().is_empty());
            return Ok((Vec::new(), bylo));
        };
        if self.prace.get(klucz).is_none_or(|p| p.katalog() != katalog) {
            let proc = ot.proc_katalogu()?;
            self.prace.insert(klucz.to_string(), Prace::nowe(katalog, proc));
        }
        let Some(prace) = self.prace.get_mut(klucz) else {
            return Ok((Vec::new(), false));
        };
        let zmiana = prace.tik(teraz, ot);
        Ok((prace.lista().to_vec(), zmiana))
    }

    /// Skąd czytać podgląd wiersza listy: `p.<nazwa>` to podagent, reszta to praca w tle.
    pub fn zrodlo(&self, klucz: &str, id: &str) -> Option<Zrodlo> {
        if let Some(nazwa) = id.strip_prefix("p.") {
            let k = zablokuj(self.katalogi.get(klucz)?);
            let p = k.znajdz_uchwyt(nazwa)?;
            let sciezka = PathBuf::from(&zablokuj(&p).sciezka);
            return Some(Zrodlo::Sesja(sciezka));
        }
        self.prace.get(klucz)?.zrodlo(id)
    }

    pub fn nadaj(&mut self, klucz: &str, lista: Vec<Value>, teraz: f64) -> Option<Zdarzenie> {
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
    use std::fs::{self, File, OpenOptions};
    use std::io::Write;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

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

    fn teraz() -> f64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64()
    }

    fn nowy_plik(katalog: &TempKatalog, nazwa: &str) -> PathBuf {
        let p = katalog.sciezka.join(format!("{nazwa}.jsonl"));
        let mut f = File::create(&p).unwrap();
        writeln!(
            f,
            "{{\"type\":\"session\",\"version\":3,\"id\":\"01a2\",\"timestamp\":\"2026-11-28T21:06:40.000Z\",\"cwd\":\"/tmp\"}}"
        )
        .unwrap();
        p
    }

    fn dopisz(p: &Path, linia: &str) {
        let mut f = OpenOptions::new().append(true).open(p).unwrap();
        f.write_all(linia.as_bytes()).unwrap();
        f.write_all(b"\n").unwrap();
    }

    #[test]
    fn epoka_czyta_czas_omp_i_odrzuca_zle_formy() {
        let t = 1_795_900_000.0;
        assert!((epoka(b"2026-11-28T21:06:40.000Z").unwrap() - t).abs() < 1e-6);
        assert!((epoka(b"2026-11-28T22:06:40+01:00").unwrap() - t).abs() < 1e-6);
        assert!((epoka(b"2026-11-28T21:06:40.123").unwrap() - (t + 0.123)).abs() < 1e-6);
        assert_eq!(epoka(b"2026-W47-6"), None);
        assert_eq!(epoka(b"2026-11-28T21.5"), None);
        assert_eq!(epoka(b"2026-02-30T00:00:00Z"), None);
        assert_eq!(epoka(b""), None);
        assert_eq!(epoka(b"\xff"), None);
    }

    #[test]
    fn linie_dzieli_kawalek_na_pelne_linie() {
        assert_eq!(linie(b"", false), (Vec::new(), 0));
        assert_eq!(linie(b"abc", false), (Vec::new(), 0));
        let (l, ile) = linie(b"a\nb\nc", false);
        assert_eq!(l, vec![b"a".to_vec(), b"b".to_vec()]);
        assert_eq!(ile, 4);
        let (l, ile) = linie(b"ogon\n\nx\ny\n", true);
        assert_eq!(l, vec![b"x".to_vec(), b"y".to_vec()]);
        assert_eq!(ile, 10);
    }

    #[test]
    fn podagent_zmienia_stan_i_json_zachowuje_kolejnosc() {
        let t = 1_795_900_000.0;
        let mut p = Podagent::nowy("P".to_owned(), "/tmp/P.jsonl".to_owned());
        p.linia(
            br#"{"type":"session","timestamp":"2026-11-28T21:06:10.000Z"}"#,
            t - 30.0,
        );
        assert_eq!(p.stan.as_deref(), Some("pracuje"));
        assert_eq!(p.od, Some(t - 30.0));
        p.linia(
            br#"{"type":"custom","customType":"tool_execution_start","data":{"toolName":"bash"},"timestamp":"2026-11-28T21:06:35.000Z"}"#,
            t - 5.0,
        );
        assert_eq!(p.faza, "narzedzie");
        assert_eq!(p.narzedzie, "bash");
        p.linia(br#"{"type":"message","message":{"role":"toolResult"}}"#, t - 4.0);
        assert_eq!(p.faza, "model");
        p.linia(
            br#"{"type":"message","message":{"role":"assistant","stopReason":"stop"},"timestamp":"2026-11-28T21:06:38.000Z"}"#,
            t - 2.0,
        );
        assert_eq!(p.stan.as_deref(), Some("gotowe"));
        assert_eq!(p.koniec, Some(t - 2.0));
        p.linia(br#"{"type":"model_change","model":"openai/gpt-6"}"#, t);
        p.linia(br#"{"type":"thinking_level_change","thinkingLevel":"high"}"#, t);
        let widok = p.widok().json();
        let klucze: Vec<&str> = widok.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            vec![
                "nazwa",
                "stan",
                "faza",
                "narzedzie",
                "od",
                "koniec",
                "model",
                "poziom",
                "kroki",
                "zuzycie"
            ]
        );
        assert_eq!(widok["nazwa"].as_str(), Some("P"));
        assert!((widok["od"].as_f64().unwrap() - (t - 30.0)).abs() < 1e-3);
        assert_eq!(widok["model"].as_str(), Some("openai/gpt-6"));
        p.linia(br#"{"type":"custom_message","customType":"irc"}"#, t);
        p.linia(
            br#"{"type":"custom","customType":"session_exit","recordedAt":"2026-11-28T21:06:39.000Z"}"#,
            t,
        );
        assert_eq!(p.stan.as_deref(), Some("przerwany"));
        assert_eq!(p.koniec, Some(t - 1.0));
        p.linia(
            br#"{"type":"message","message":{"role":"assistant","stopReason":"error"}}"#,
            t,
        );
        assert_eq!(p.stan.as_deref(), Some("blad"));
    }

    #[test]
    fn kroki_i_zuzycie_takie_same_z_calosci_i_z_ogona() {
        let katalog = TempKatalog::nowy("licznik");
        let plik = nowy_plik(&katalog, "Licznik");
        let odpowiedz = r#"{"type":"message","message":{"role":"assistant","content":[{"type":"text","text":"\"usage\":{\"input\":9}"}],"usage":{"input":2,"output":10,"cacheRead":100,"cacheWrite":5,"cost":{"total":0.25}},"stopReason":"toolUse"}}"#;
        let wynik = r#"{"type":"message","message":{"role":"toolResult","content":[]}}"#;
        for _ in 0..3 {
            dopisz(&plik, odpowiedz);
            dopisz(&plik, wynik);
        }
        let oczekiwane = Zuzycie {
            wejscie: 21,
            wyjscie: 30,
            pamiec: 300,
            koszt: 0.75,
        };
        let sciezka = plik.to_string_lossy().into_owned();
        let mut p = Podagent::nowy("Licznik".to_owned(), sciezka.clone());
        assert_eq!(odswiez(&mut p), Some(true));
        assert_eq!(p.widok().licznik, Some((3, oczekiwane)));
        assert_eq!(odswiez(&mut p), None);
        // plik większy niż okno ogona: stan z ogona, licznik z osobnego przejścia
        let dopisek = format!(r#"{{"type":"custom_message","content":"{}"}}"#, "x".repeat(OKNO_START));
        dopisz(&plik, &dopisek);
        dopisz(&plik, wynik);
        let mut z_ogona = Podagent::nowy("Licznik".to_owned(), sciezka);
        assert_eq!(odswiez(&mut z_ogona), Some(true));
        assert_eq!(z_ogona.widok().licznik, Some((4, oczekiwane)));
        odswiez(&mut p);
        assert_eq!(p.widok().licznik, Some((4, oczekiwane)));
    }

    #[test]
    fn katalog_czyta_przyrostowo_i_usuwa_podagenta() {
        let katalog = TempKatalog::nowy("przyrost");
        let t = teraz();
        let p = nowy_plik(&katalog, "NaZywo");
        dopisz(
            &p,
            r#"{"type":"custom","customType":"tool_execution_start","data":{"toolName":"bash"}}"#,
        );
        let mut k = Katalog::nowy(katalog.str(), None, false);
        assert!(k.tik(t));
        assert_eq!(k.lista().len(), 1);
        assert_eq!(k.lista()[0].stan.as_deref(), Some("pracuje"));
        let kawalek = r#"{"type":"message","message":{"role":"assistant","stopReason":"stop"}}"#;
        {
            let mut f = OpenOptions::new().append(true).open(&p).unwrap();
            f.write_all(&kawalek.as_bytes()[..20]).unwrap();
        }
        assert!(!k.tik(t));
        dopisz(&p, &kawalek[20..]);
        assert!(k.tik(t));
        assert_eq!(k.lista()[0].stan.as_deref(), Some("gotowe"));
        fs::remove_file(&p).unwrap();
        k.tik(t + 0.1);
        k.tik(t + 0.2);
        assert!(k.lista().is_empty());
        let mut brak = Katalog::nowy(katalog.str() + "/nie-ma", None, false);
        assert!(!brak.tik(t));
    }

    struct AtrapaWpis {
        klucz: String,
    }

    struct AtrapaOtoczenia {
        wpisy: Vec<AtrapaWpis>,
        plik: String,
        zdarzenia: Vec<(String, Zdarzenie)>,
        logi: Vec<String>,
        blad_nadaj: Option<String>,
    }

    #[derive(Debug)]
    struct BladAtrapy(String);

    impl BladOtoczenia for BladAtrapy {
        fn nazwa_wyjatku(&self) -> String {
            self.0.clone()
        }
    }

    impl Ochrona for AtrapaOtoczenia {
        fn utajnij(&mut self, tekst: &str) -> String {
            tekst.to_owned()
        }

        fn poufny(&mut self, _tekst: &str) -> bool {
            false
        }
    }

    impl OtoczenieCzujnika for AtrapaOtoczenia {
        type Wpis = AtrapaWpis;
        type Blad = BladAtrapy;

        fn wpisy(&mut self) -> Result<Vec<Self::Wpis>, Self::Blad> {
            Ok(self
                .wpisy
                .iter()
                .map(|w| AtrapaWpis { klucz: w.klucz.clone() })
                .collect())
        }

        fn czy_pominac(&mut self, _w: &Self::Wpis) -> Result<bool, Self::Blad> {
            Ok(false)
        }

        fn klucz(&mut self, w: &Self::Wpis) -> Result<String, Self::Blad> {
            Ok(format!("s:{}", w.klucz))
        }

        fn sygnatura_katalogu(&mut self, _w: &Self::Wpis) -> Result<Option<SygKatalogu>, Self::Blad> {
            Ok(None)
        }

        fn plik_sesji(&mut self, _w: &Self::Wpis) -> Result<Option<String>, Self::Blad> {
            Ok(Some(self.plik.clone()))
        }

        fn katalog_prac(&mut self, _w: &Self::Wpis) -> Option<PathBuf> {
            None
        }

        fn proc_katalogu(&mut self) -> Result<Option<PathBuf>, Self::Blad> {
            Ok(None)
        }

        fn nadaj(&mut self, typ: &str, zdarzenie: &Zdarzenie) -> Result<(), Self::Blad> {
            if let Some(blad) = &self.blad_nadaj {
                return Err(BladAtrapy(blad.clone()));
            }
            self.zdarzenia.push((typ.to_owned(), zdarzenie.clone()));
            Ok(())
        }

        fn log(&mut self, tekst: &str) -> Result<(), Self::Blad> {
            self.logi.push(tekst.to_owned());
            Ok(())
        }
    }

    #[test]
    fn czujnik_nadaje_zdarzenie_i_loguje_blad() {
        let tmp = TempKatalog::nowy("czujnik");
        let sesje = tmp.sciezka.join("sesje");
        fs::create_dir_all(&sesje).unwrap();
        let plik = sesje.join("2026-11-15T13-42-44-107Z_01a1df72-2c8b.jsonl");
        File::create(&plik).unwrap();
        let katalog_sesji = sesje.join("2026-11-15T13-42-44-107Z_01a1df72-2c8b");
        fs::create_dir_all(&katalog_sesji).unwrap();
        let p = katalog_sesji.join("Zaplecze.jsonl");
        let mut f = File::create(&p).unwrap();
        writeln!(
            f,
            "{{\"type\":\"session\",\"version\":3,\"id\":\"01a2\",\"timestamp\":\"2026-11-28T21:06:40.000Z\",\"cwd\":\"/tmp\"}}"
        )
        .unwrap();
        dopisz(
            &p,
            r#"{"type":"custom","customType":"tool_execution_start","data":{"toolName":"wait"}}"#,
        );
        let t = teraz();
        let mut ot = AtrapaOtoczenia {
            wpisy: vec![AtrapaWpis { klucz: "op".to_owned() }],
            plik: plik.to_string_lossy().into_owned(),
            zdarzenia: Vec::new(),
            logi: Vec::new(),
            blad_nadaj: None,
        };
        let mut cz = Czujnik::nowy();
        let zdarzenia = cz.tik(t, &mut ot).unwrap();
        assert_eq!(zdarzenia.len(), 1);
        assert_eq!(ot.zdarzenia.len(), 1);
        assert_eq!(ot.zdarzenia[0].0, "rozmowca.podagenci");
        let json = zdarzenia[0].json();
        assert_eq!(json["klucz"].as_str(), Some("s:op"));
        assert_eq!(json["podagenci"][0]["nazwa"].as_str(), Some("Zaplecze"));
        assert_eq!(cz.stan("s:op").podagenci, zdarzenia[0].podagenci);
        assert!(cz.tik(t + 0.1, &mut ot).unwrap().is_empty());
        ot.blad_nadaj = Some("RuntimeError".to_owned());
        let mut f = OpenOptions::new().append(true).open(&p).unwrap();
        f.write_all(b"{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"stopReason\":\"stop\"}}\n")
            .unwrap();
        let wynik = cz.tik(t + 0.2, &mut ot);
        assert!(wynik.is_ok());
        assert!(wynik.unwrap().is_empty());
        assert!(ot.logi.iter().any(|l| l == "jarvo-hq: podagenci omp: RuntimeError"));
        cz.zamknij();
    }
}
