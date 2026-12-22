//! Czuwanie komputera, blokada `needs_input` w ciszy i strażnik narzędzi wtyczki `jarvo-wiedza`.
//!
//! Port `wiedza/plugin/czuwanie.py`, `wiedza/plugin/cisza_tablicy.py` oraz `wiedza/plugin/__init__.py`
//! (wiersze 1793-2246) z wyroczni c69cbc2b. Bazy Hermesa nie są otwierane przez `rusqlite`: odczyty
//! idą przez przekazany styk `hermes(nazwa, argumenty)` (zasada 15).

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Map, Value, json};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, wartosc_cyfry};
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::system;
use jarvo_skarbiec::skarbiec::{as_posix, zawiera_sekret};

// ------------------------------------------------------------------------------------------------ stałe

pub const PO_ZAPYTANIU_S: f64 = 120.0;
pub const NAJDLUZEJ_S: f64 = 2.0 * 3600.0;
pub const ES_CONTINUOUS: u32 = 0x8000_0000;
pub const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

pub const ZNACZNIK_RUTYN: &str = "_jarvo_rutyny_po_wybudzeniu";
pub const STAN_SNU_S: f64 = 10.0;

pub const STATUS_BLOKADY: &str = "blocked; needs attention";
pub const MAKS_CZEKA: usize = 64;

pub const ORKIESTRATOR: &str = "jarvo";
pub const LIMITY_GENERACJI: [(&str, &str, i64); 2] = [
    ("video_generate", "JARVO_LIMIT_WIDEO_AI", 3),
    ("image_generate", "JARVO_LIMIT_OBRAZY_AI", 12),
];
pub const BUDZET_WZROKU: [(&str, i64); 1] = [("szybki-audyt", 2)];
pub const NARZEDZIA_WZROKU: [&str; 1] = ["vision_analyze"];
pub const BUDZET_RESEARCHU_W_ROZMOWIE: usize = 12;
pub const NARZEDZIA_RESEARCHU: [&str; 2] = ["web_search", "web_extract"];
pub const WOLNE_W_SKARBCU: [&str; 7] = [
    "brands/",
    "inspiracje/",
    "wideo/",
    "fleet/lekcje.md",
    "fleet/arsenal.md",
    "user/USER.md",
    "briefy/",
];
pub const ZAPISY_CZATU: [&str; 6] = [
    "memory",
    "wiedza_zapisz",
    "wiedza_orzeczenie",
    "cronjob_manage",
    "kanban_create",
    "skill_manage",
];
pub const ODMOWA_CZATU: &str = "To zwykła rozmowa właściciela: nic z niej nie zapisujesz (pamięć, skarbiec, orzeczenia, skille, przypomnienia, rutyny ani zadania na później). Odpowiedz w rozmowie bez zapisu.";

pub const NARZEDZIA_EKRANU: [&str; 2] = ["computer_use", "komputer"];
pub const NARZEDZIA_TELEFONU: &str = "mcp__phone__";
pub const WSPOLNE_DLA_MAREK: [&str; 3] = ["fleet/", "inspiracje/", "bledy/"];

const TEKSTOWE: [&str; 13] = [
    ".html", ".htm", ".css", ".js", ".jsx", ".ts", ".tsx", ".md", ".txt", ".csv", ".svg", ".srt", ".ass",
];
const POMIJANE: [&str; 2] = ["raport.md", "index.md"];
const KATALOGI_POMIJANE: [&str; 5] = ["node_modules", ".git", "strony", ".expo", "dist-cache"];
const MAKS_PLIKOW: usize = 400;
const MAKS_BAJTOW: u64 = 2_000_000;

static MARKA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[a-z0-9][a-z0-9-]*\z").expect("MARKA_RE"));
static LOGOWANIE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(has[łl]o|password|passwd|pin)\b(?:\s+[^\s\d!@#$%^&*]{1,12}){0,3}?\s*(?:[:=]|to\b|jest\b)?\s*\S*[\d!@#$%^&*]\S*",
    )
    .expect("LOGOWANIE_RE")
});
static LOGIN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(login|username|nazwa użytkownika)\b[^\n]{0,40}?\S+@\S+\.\w+").expect("LOGIN_RE")
});
static KARTA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(karta|karty|kartę|card|visa|mastercard)\b").expect("KARTA_RE")
});
static CYFRY_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"(?<!\d)(?:\d[ -]?){12,18}\d(?!\d)").expect("CYFRY_RE")
});
static DZIURA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\[\s*TU\s+(?:WPISZ|WSTAW|DODAJ|UZUPE[ŁL]NIJ)\b|\blorem ipsum\b|\bJARVO-TODO\b")
        .expect("DZIURA_RE")
});
static V4A_PLIK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\*\*\* (?:Update|Add|Delete) File: (.+)$").expect("V4A_PLIK_RE"));
static BUDZENIE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\[kanban\] Task (\S+) (.+?)\.\nTitle: (.*)\nAssignee: @(\S+)\nBoard: (\S+)")
        .expect("BUDZENIE_RE")
});

// ------------------------------------------------------------------------------------------------ pomocnicze

fn blok(action: &str, message: impl Into<String>) -> Value {
    let mut m = Map::new();
    m.insert("action".to_owned(), Value::String(action.to_owned()));
    m.insert("message".to_owned(), Value::String(message.into()));
    Value::Object(m)
}

fn blok_komunikat(message: impl Into<String>) -> Value {
    blok("block", message)
}

fn str_or_empty(v: &Value) -> String {
    if prawdziwa(v) {
        tekst_pythona(v)
    } else {
        String::new()
    }
}

fn tekst_arg(args: &Value, klucz: &str, domyslny: &str) -> String {
    match args.get(klucz) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => domyslny.to_owned(),
        Some(v) => tekst_pythona(v),
    }
}

fn tekst_str_arg(args: &Value, klucz: &str, domyslny: &str) -> String {
    match args.get(klucz) {
        None => domyslny.to_owned(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => tekst_pythona(v),
    }
}

fn ident_zapytania(args: &Value) -> String {
    match args.get("api_request_id") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => tekst_pythona(v),
    }
}

fn env_tekst(nazwa: &str) -> Option<String> {
    std::env::var(nazwa).ok()
}

fn env_sciezka(nazwa: &str) -> Option<PathBuf> {
    match std::env::var_os(nazwa) {
        Some(v) if !v.is_empty() => Some(system::pathlib(&v)),
        _ => None,
    }
}

pub fn korzen(home: &Path) -> PathBuf {
    let h = system::pathlib(home.as_os_str());
    let rodzic = h.parent();
    if rodzic.and_then(Path::file_name).and_then(|n| n.to_str()) == Some("profiles") {
        rodzic
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or(h)
    } else {
        h
    }
}

pub fn profil(home: &Path) -> String {
    let h = system::pathlib(home.as_os_str());
    let rodzic = h.parent();
    if rodzic.and_then(Path::file_name).and_then(|n| n.to_str()) == Some("profiles") {
        h.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        "host".to_owned()
    }
}

pub fn sciezki(home: &Path) -> (PathBuf, PathBuf) {
    let root = korzen(home);
    let skarbiec = env_sciezka("JARVO_KNOWLEDGE_DIR").unwrap_or_else(|| {
        system::pathlib(root.join("jarvo").join("knowledge").as_os_str())
    });
    let stan = env_sciezka("JARVO_STATE_DIR")
        .unwrap_or_else(|| system::pathlib(root.join("jarvo").join("state").as_os_str()));
    (skarbiec, stan)
}

pub fn sprawdz_marke(marka: &Value) -> Result<String, Blad> {
    match marka {
        Value::Null => Ok(String::new()),
        Value::String(s) if s.is_empty() => Ok(String::new()),
        Value::String(s) if MARKA_RE.is_match(s) => Ok(s.clone()),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "Nieprawidłowa marka agenta. Sprawdź przypisanie marki w konfiguracji floty.",
        )),
    }
}

fn marka_agenta(meta: &Map<String, Value>, agent: &str) -> Result<String, Blad> {
    let brak = Value::Null;
    let marka = meta
        .get(agent)
        .and_then(Value::as_object)
        .and_then(|m| m.get("marka"))
        .unwrap_or(&brak);
    sprawdz_marke(marka)
}

pub fn zakres_marki(marka: &str, agent: &str, orzeczenia: &str) -> Result<Vec<String>, Blad> {
    let marka = sprawdz_marke(&Value::String(marka.to_owned()))?;
    if marka.is_empty() {
        return Ok(Vec::new());
    }
    let mut out: Vec<String> = Vec::new();
    let mut dodaj = |z: String| {
        if !out.iter().any(|x| x == &z) {
            out.push(z);
        }
    };
    dodaj(format!("brands/{marka}/"));
    if !agent.is_empty() {
        dodaj(format!("agenci/{agent}/"));
    }
    for w in WSPOLNE_DLA_MAREK {
        dodaj(w.to_owned());
    }
    if !orzeczenia.is_empty() {
        dodaj(orzeczenia.to_owned());
    }
    dodaj(format!("orzeczenia/marki/{marka}"));
    dodaj("orzeczenia/wszyscy".to_owned());
    Ok(out)
}

pub fn w_zakresie(rel: &str, zakres: &[String]) -> bool {
    if zakres.is_empty() {
        return true;
    }
    let przyciety = system::py_strip(rel).trim_matches('/');
    let rel = przyciety.strip_suffix(".md").unwrap_or(przyciety);
    zakres.iter().any(|z| {
        let bez = z.trim_end_matches('/');
        rel == bez || (z.ends_with('/') && rel.starts_with(z.as_str()))
    })
}

struct ParserJson<'a> {
    tekst: &'a str,
    poz: usize,
}

impl<'a> ParserJson<'a> {
    fn nowy(tekst: &'a str) -> Self {
        Self { tekst, poz: 0 }
    }

    fn biale(&mut self) {
        while let Some(b) = self.tekst.as_bytes().get(self.poz) {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.poz += 1;
            } else {
                break;
            }
        }
    }

    fn znak(&self) -> Option<u8> {
        self.tekst.as_bytes().get(self.poz).copied()
    }

    fn zjedz(&mut self, b: u8) -> Result<(), ()> {
        if self.znak() == Some(b) {
            self.poz += 1;
            Ok(())
        } else {
            Err(())
        }
    }

    fn napis(&mut self) -> Result<String, ()> {
        self.zjedz(b'"')?;
        let start = self.poz - 1;
        let reszta = &self.tekst[start..];
        let mut escape = false;
        for (i, c) in reszta.char_indices() {
            if i == 0 {
                continue;
            }
            if escape {
                escape = false;
                continue;
            }
            if c == '\\' {
                escape = true;
                continue;
            }
            if c == '"' {
                let koniec = start + i + 1;
                let token = &self.tekst[start..koniec];
                let s: String = serde_json::from_str(token).map_err(|_| ())?;
                self.poz = koniec;
                return Ok(s);
            }
        }
        Err(())
    }

    fn liczba(&mut self) -> Result<Value, ()> {
        let start = self.poz;
        while let Some(b) = self.znak() {
            if b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E') {
                self.poz += 1;
            } else {
                break;
            }
        }
        if start == self.poz {
            return Err(());
        }
        let token = &self.tekst[start..self.poz];
        match serde_json::from_str::<Value>(token) {
            Ok(v @ Value::Number(_)) => Ok(v),
            _ => Err(()),
        }
    }

    fn litera(&mut self, slowo: &str, wartosc: Value) -> Result<Value, ()> {
        if self.tekst[self.poz..].starts_with(slowo) {
            self.poz += slowo.len();
            Ok(wartosc)
        } else {
            Err(())
        }
    }

    fn wartosc(&mut self) -> Result<Value, ()> {
        self.biale();
        match self.znak().ok_or(())? {
            b'"' => Ok(Value::String(self.napis()?)),
            b'{' => self.obiekt(),
            b'[' => self.tablica(),
            b't' => self.litera("true", Value::Bool(true)),
            b'f' => self.litera("false", Value::Bool(false)),
            b'n' => self.litera("null", Value::Null),
            b'-' | b'0'..=b'9' => self.liczba(),
            _ => Err(()),
        }
    }

    fn obiekt(&mut self) -> Result<Value, ()> {
        self.zjedz(b'{')?;
        let mut mapa = Map::new();
        self.biale();
        if self.znak() == Some(b'}') {
            self.poz += 1;
            return Ok(Value::Object(mapa));
        }
        loop {
            self.biale();
            if self.znak() != Some(b'"') {
                return Err(());
            }
            let klucz = self.napis()?;
            self.biale();
            self.zjedz(b':')?;
            let wart = self.wartosc()?;
            if mapa.contains_key(&klucz) {
                return Err(());
            }
            mapa.insert(klucz, wart);
            self.biale();
            match self.znak() {
                Some(b',') => {
                    self.poz += 1;
                }
                Some(b'}') => {
                    self.poz += 1;
                    break;
                }
                _ => return Err(()),
            }
        }
        Ok(Value::Object(mapa))
    }

    fn tablica(&mut self) -> Result<Value, ()> {
        self.zjedz(b'[')?;
        let mut lista = Vec::new();
        self.biale();
        if self.znak() == Some(b']') {
            self.poz += 1;
            return Ok(Value::Array(lista));
        }
        loop {
            let wart = self.wartosc()?;
            lista.push(wart);
            self.biale();
            match self.znak() {
                Some(b',') => {
                    self.poz += 1;
                }
                Some(b']') => {
                    self.poz += 1;
                    break;
                }
                _ => return Err(()),
            }
        }
        Ok(Value::Array(lista))
    }
}

fn parsuj_json_bez_powtorzen(tekst: &str) -> Result<Value, ()> {
    let mut p = ParserJson::nowy(tekst);
    let v = p.wartosc()?;
    p.biale();
    if p.poz != tekst.len() {
        return Err(());
    }
    Ok(v)
}

pub fn meta_agentow(stan: &Path) -> Result<Map<String, Value>, Blad> {
    let plik = stan.join("wiedza-agenci.json");
    let bajty = match fs::read(&plik) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(_) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "Nie można odczytać przypisań agentów w skarbcu.",
            ));
        }
    };
    let tekst = match std::str::from_utf8(&bajty) {
        Ok(t) => przenosne::nowe_linie(t).into_owned(),
        Err(_) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "Nie można odczytać przypisań agentów w skarbcu.",
            ));
        }
    };
    let dane = match parsuj_json_bez_powtorzen(&tekst) {
        Ok(v) => v,
        Err(()) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "Nie można odczytać przypisań agentów w skarbcu.",
            ));
        }
    };
    let Value::Object(mapa) = dane else {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "Nieprawidłowe przypisania agentów w skarbcu.",
        ));
    };
    if !mapa.values().all(Value::is_object) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "Nieprawidłowe przypisania agentów w skarbcu.",
        ));
    }
    Ok(mapa)
}

// ------------------------------------------------------------------------------------------------ czuwanie

#[derive(Debug, Clone)]
struct Timer {
    anulowany: Arc<AtomicBool>,
}

impl Timer {
    fn anuluj(&self) {
        self.anulowany.store(true, Ordering::SeqCst);
    }
}

#[derive(Debug)]
struct WindowsWatcher {
    chce: AtomicBool,
    generacja: Mutex<u64>,
    cv: Condvar,
}

impl WindowsWatcher {
    fn nowy() -> Self {
        Self {
            chce: AtomicBool::new(false),
            generacja: Mutex::new(0),
            cv: Condvar::new(),
        }
    }

    fn ustaw_chce(&self, chce: bool) {
        self.chce.store(chce, Ordering::SeqCst);
    }

    fn sygnalizuj(&self) {
        let mut g = self.generacja.lock().unwrap_or_else(|e| e.into_inner());
        *g = g.wrapping_add(1);
        self.cv.notify_all();
    }
}

struct StanCzuwania {
    zapytania: HashMap<String, f64>,
    anon: Vec<f64>,
    zwolnienie: Option<Timer>,
    straznik: Option<Timer>,
    proc: Option<Child>,
    chce: bool,
    watek: Option<JoinHandle<()>>,
}

impl fmt::Debug for StanCzuwania {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StanCzuwania")
            .field("zapytania", &self.zapytania)
            .field("anon", &self.anon)
            .field("chce", &self.chce)
            .field("ma_proces", &self.proc.is_some())
            .field("ma_watek", &self.watek.is_some())
            .finish()
    }
}

struct CzuwanieRdzen {
    system: String,
    zegar: Box<dyn Fn() -> f64 + Send + Sync>,
    stan: Mutex<StanCzuwania>,
    watcher: Arc<WindowsWatcher>,
}

impl fmt::Debug for CzuwanieRdzen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CzuwanieRdzen")
            .field("system", &self.system)
            .finish()
    }
}

#[derive(Clone)]
pub struct Czuwanie {
    rdzen: Arc<CzuwanieRdzen>,
}

impl fmt::Debug for Czuwanie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Czuwanie")
            .field("system", &self.rdzen.system)
            .field("trzyma", &self.rdzen.watcher.chce.load(Ordering::SeqCst))
            .finish()
    }
}

impl Czuwanie {
    pub fn nowy(system: &str) -> Self {
        let start = Instant::now();
        Self::z_zegarem(
            system,
            Box::new(move || start.elapsed().as_secs_f64()),
        )
    }

    pub fn z_zegarem(system: &str, zegar: Box<dyn Fn() -> f64 + Send + Sync>) -> Self {
        Self {
            rdzen: Arc::new(CzuwanieRdzen {
                system: system.to_owned(),
                zegar,
                stan: Mutex::new(StanCzuwania {
                    zapytania: HashMap::new(),
                    anon: Vec::new(),
                    zwolnienie: None,
                    straznik: None,
                    proc: None,
                    chce: false,
                    watek: None,
                }),
                watcher: Arc::new(WindowsWatcher::nowy()),
            }),
        }
    }

    pub fn wspierane(&self) -> bool {
        self.rdzen.system == "darwin" || self.rdzen.system == "win32"
    }

    pub fn trzyma(&self) -> bool {
        let stan = self.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        stan.chce
    }

    pub fn start(&self, api_request_id: &str) {
        start_rdzen(&self.rdzen, api_request_id);
    }

    pub fn stop(&self, api_request_id: &str) {
        stop_rdzen(&self.rdzen, api_request_id);
    }

    pub fn zwolnij(&self) {
        zwolnij_rdzen(&self.rdzen);
    }

    pub fn pilnuj_limit(&self) {
        pilnuj_limit_rdzen(&self.rdzen);
    }
}

pub static CZUWANIE: LazyLock<Czuwanie> = LazyLock::new(|| Czuwanie::nowy(system::SYS_PLATFORM));

fn przytnij(stan: &mut StanCzuwania, teraz: f64) {
    stan.zapytania.retain(|_, t| teraz - *t <= NAJDLUZEJ_S);
    stan.anon.retain(|t| teraz - *t <= NAJDLUZEJ_S);
}

fn ma_zapytania(stan: &StanCzuwania) -> bool {
    !stan.zapytania.is_empty() || !stan.anon.is_empty()
}

fn anuluj_straznika(stan: &mut StanCzuwania) {
    if let Some(t) = stan.straznik.take() {
        t.anuluj();
    }
}

fn nowy_timer(za: f64, rdzen: Arc<CzuwanieRdzen>, akcja: fn(&Arc<CzuwanieRdzen>)) -> Timer {
    let anulowany = Arc::new(AtomicBool::new(false));
    let flaga = Arc::clone(&anulowany);
    let za = if za.is_finite() && za > 0.0 {
        Duration::from_secs_f64(za)
    } else {
        Duration::ZERO
    };
    std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            if flaga.load(Ordering::SeqCst) {
                return;
            }
            let uplynelo = start.elapsed();
            if uplynelo >= za {
                break;
            }
            let pozostalo = za - uplynelo;
            std::thread::sleep(pozostalo.min(Duration::from_millis(50)));
        }
        if !flaga.load(Ordering::SeqCst) {
            akcja(&rdzen);
        }
    });
    Timer { anulowany }
}

fn ustaw_straznika(rdzen: &Arc<CzuwanieRdzen>, stan: &mut StanCzuwania, teraz: f64) {
    anuluj_straznika(stan);
    let mut czasy: Vec<f64> = stan.zapytania.values().copied().collect();
    czasy.extend(stan.anon.iter().copied());
    let Some(min) = czasy.iter().copied().reduce(f64::min) else {
        return;
    };
    let za = (min + NAJDLUZEJ_S - teraz).max(0.05);
    stan.straznik = Some(nowy_timer(za, Arc::clone(rdzen), pilnuj_limit_rdzen));
}

fn start_rdzen(rdzen: &Arc<CzuwanieRdzen>, api_request_id: &str) {
    if !(rdzen.system == "darwin" || rdzen.system == "win32") {
        return;
    }
    let mut stan = rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
    let teraz = (rdzen.zegar)();
    przytnij(&mut stan, teraz);
    if api_request_id.is_empty() {
        stan.anon.push(teraz);
    } else {
        stan.zapytania.insert(api_request_id.to_owned(), teraz);
    }
    if let Some(t) = stan.zwolnienie.take() {
        t.anuluj();
    }
    let padl_mac = rdzen.system == "darwin"
        && (match stan.proc.as_mut() {
            Some(p) => !matches!(p.try_wait(), Ok(None)),
            None => false,
        });
    if !stan.chce || padl_mac {
        stan.chce = true;
        rdzen.watcher.ustaw_chce(true);
        if !ustaw(rdzen, &mut stan) {
            stan.chce = false;
            rdzen.watcher.ustaw_chce(false);
            anuluj_straznika(&mut stan);
            return;
        }
    }
    ustaw_straznika(rdzen, &mut stan, teraz);
}

fn stop_rdzen(rdzen: &Arc<CzuwanieRdzen>, api_request_id: &str) {
    if !(rdzen.system == "darwin" || rdzen.system == "win32") {
        return;
    }
    let mut stan = rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
    let teraz = (rdzen.zegar)();
    przytnij(&mut stan, teraz);
    if !api_request_id.is_empty() {
        stan.zapytania.remove(api_request_id);
    } else if !stan.anon.is_empty() {
        stan.anon.remove(0);
    }
    if ma_zapytania(&stan) || !stan.chce || stan.zwolnienie.is_some() {
        return;
    }
    anuluj_straznika(&mut stan);
    stan.zwolnienie = Some(nowy_timer(PO_ZAPYTANIU_S, Arc::clone(rdzen), zwolnij_rdzen));
}

fn zwolnij_rdzen(rdzen: &Arc<CzuwanieRdzen>) {
    let mut stan = rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
    stan.zwolnienie = None;
    let teraz = (rdzen.zegar)();
    przytnij(&mut stan, teraz);
    if ma_zapytania(&stan) || !stan.chce {
        return;
    }
    anuluj_straznika(&mut stan);
    stan.chce = false;
    rdzen.watcher.ustaw_chce(false);
    let _ = ustaw(rdzen, &mut stan);
}

fn pilnuj_limit_rdzen(rdzen: &Arc<CzuwanieRdzen>) {
    let mut stan = rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
    stan.straznik = None;
    let teraz = (rdzen.zegar)();
    przytnij(&mut stan, teraz);
    if ma_zapytania(&stan) {
        ustaw_straznika(rdzen, &mut stan, teraz);
        return;
    }
    if !stan.chce {
        return;
    }
    if let Some(t) = stan.zwolnienie.take() {
        t.anuluj();
    }
    stan.chce = false;
    rdzen.watcher.ustaw_chce(false);
    let _ = ustaw(rdzen, &mut stan);
}

fn ustaw(rdzen: &CzuwanieRdzen, stan: &mut StanCzuwania) -> bool {
    let wynik = if rdzen.system == "darwin" {
        mac(stan)
    } else {
        windows(rdzen, stan)
    };
    wynik.is_ok()
}

fn mac(stan: &mut StanCzuwania) -> io::Result<()> {
    if stan.chce {
        let padl = match stan.proc.as_mut() {
            None => true,
            Some(p) => !matches!(p.try_wait(), Ok(None)),
        };
        if padl {
            let pid = std::process::id().to_string();
            let dziecko = Command::new("/usr/bin/caffeinate")
                .arg("-i")
                .arg("-w")
                .arg(pid)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            stan.proc = Some(dziecko);
        }
    } else if let Some(mut proc) = stan.proc.take() {
        if matches!(proc.try_wait(), Ok(None))
            && wyslij_sygterm(&proc).is_ok()
            && !czekaj_na_proces(&mut proc, Duration::from_secs(2))
        {
            let _ = proc.kill();
            let _ = czekaj_na_proces(&mut proc, Duration::from_secs(1));
        }
    }
    Ok(())
}

fn czekaj_na_proces(proc: &mut Child, limit: Duration) -> bool {
    let start = Instant::now();
    loop {
        match proc.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) => {
                if start.elapsed() >= limit {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return true,
        }
    }
}

#[cfg(unix)]
// SAFETY: deklaracja funkcji systemowej kill z poprawną sygnaturą C (wysyłanie SIGTERM).
unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

#[cfg(unix)]
fn wyslij_sygterm(proc: &Child) -> io::Result<()> {
    let pid = i32::try_from(proc.id()).map_err(|_| io::Error::from_raw_os_error(22))?;
    // SAFETY: kill wysyła sygnał SIGTERM do istniejącego procesu potomnego.
    let wynik = unsafe { kill(pid, 15) };
    if wynik == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(unix))]
fn wyslij_sygterm(proc: &Child) -> io::Result<()> {
    proc.kill()
}

fn windows(rdzen: &CzuwanieRdzen, stan: &mut StanCzuwania) -> io::Result<()> {
    let zywy = stan.watek.as_ref().is_some_and(|w| !w.is_finished());
    if !zywy {
        let watcher = Arc::clone(&rdzen.watcher);
        let uchwyt = std::thread::Builder::new()
            .name("jarvo-czuwanie".to_owned())
            .spawn(move || watek_windows(watcher))?;
        stan.watek = Some(uchwyt);
    }
    rdzen.watcher.sygnalizuj();
    Ok(())
}

fn watek_windows(watcher: Arc<WindowsWatcher>) {
    let mut widziana = 0u64;
    loop {
        {
            let mut g = watcher.generacja.lock().unwrap_or_else(|e| e.into_inner());
            while *g == widziana {
                g = watcher.cv.wait(g).unwrap_or_else(|e| e.into_inner());
            }
            widziana = *g;
        }
        let chce = watcher.chce.load(Ordering::SeqCst);
        let flagi = ES_CONTINUOUS | (if chce { ES_SYSTEM_REQUIRED } else { 0 });
        let _ = ustaw_stan_wykonania(flagi);
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
// SAFETY: deklaracja funkcji systemowej kernel32 SetThreadExecutionState z poprawną sygnaturą C.
unsafe extern "system" {
    fn SetThreadExecutionState(es_flags: u32) -> u32;
}

#[cfg(windows)]
fn ustaw_stan_wykonania(flagi: u32) -> u32 {
    // SAFETY: SetThreadExecutionState nie przyjmuje wskaźników.
    unsafe { SetThreadExecutionState(flagi) }
}

#[cfg(not(windows))]
fn ustaw_stan_wykonania(_flagi: u32) -> u32 {
    0
}

#[derive(Debug)]
struct StanSnuWnetrze {
    t: f64,
    ciemne: bool,
    zgloszone: bool,
}

struct StanSnuRdzen {
    system: String,
    zegar: Box<dyn Fn() -> f64 + Send + Sync>,
    wykonaj: Box<dyn Fn() -> String + Send + Sync>,
    stan: Mutex<StanSnuWnetrze>,
}

impl fmt::Debug for StanSnuRdzen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StanSnuRdzen")
            .field("system", &self.system)
            .finish()
    }
}

#[derive(Clone)]
pub struct StanSnu {
    rdzen: Arc<StanSnuRdzen>,
}

impl fmt::Debug for StanSnu {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StanSnu")
            .field("system", &self.rdzen.system)
            .finish()
    }
}

impl StanSnu {
    pub fn nowy(system: &str) -> Self {
        let start = Instant::now();
        Self::z_funkcjami(
            system,
            Box::new(move || start.elapsed().as_secs_f64()),
            Box::new(Self::pmset),
        )
    }

    pub fn z_funkcjami(
        system: &str,
        zegar: Box<dyn Fn() -> f64 + Send + Sync>,
        wykonaj: Box<dyn Fn() -> String + Send + Sync>,
    ) -> Self {
        Self {
            rdzen: Arc::new(StanSnuRdzen {
                system: system.to_owned(),
                zegar,
                wykonaj,
                stan: Mutex::new(StanSnuWnetrze {
                    t: -STAN_SNU_S,
                    ciemne: false,
                    zgloszone: false,
                }),
            }),
        }
    }

    fn pmset() -> String {
        let mut cmd = Command::new("/usr/bin/pmset");
        cmd.args(["-g", "systemstate"]);
        match proces::proba(&mut cmd, Duration::from_secs(3)) {
            Ok(Some(out)) => proces::tekst(&out.stdout),
            _ => String::new(),
        }
    }

    pub fn system(&self) -> &str {
        &self.rdzen.system
    }

    pub fn ciemne(&self) -> bool {
        if self.rdzen.system != "darwin" {
            return false;
        }
        let mut stan = self.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        let teraz = (self.rdzen.zegar)();
        if teraz - stan.t < STAN_SNU_S {
            return stan.ciemne;
        }
        stan.t = teraz;
        let wyjscie = match catch_unwind(AssertUnwindSafe(|| (self.rdzen.wykonaj)())) {
            Ok(w) => w,
            Err(_) => String::new(),
        };
        let linia = linie(&wyjscie)
            .into_iter()
            .find(|x| x.contains("Capabilities"))
            .unwrap_or("");
        stan.ciemne = !linia.is_empty() && !linia.contains("Graphics") && !linia.contains("Audio");
        stan.zgloszone = stan.ciemne;
        stan.ciemne
    }
}

pub static STAN_SNU: LazyLock<StanSnu> = LazyLock::new(|| StanSnu::nowy(system::SYS_PLATFORM));

pub fn ciemne(stan: Option<&StanSnu>) -> bool {
    match stan {
        Some(s) => s.ciemne(),
        None => STAN_SNU.ciemne(),
    }
}

pub fn rutyny_czekaja(stan: Option<&StanSnu>) -> bool {
    let s = match stan {
        Some(s) => s,
        None => &*STAN_SNU,
    };
    if s.system() != "darwin" {
        return false;
    }
    s.ciemne()
}

pub fn przed_zapytaniem(args: &Value) {
    CZUWANIE.start(&ident_zapytania(args));
}

pub fn po_zapytaniu(args: &Value) {
    CZUWANIE.stop(&ident_zapytania(args));
}

// ------------------------------------------------------------------------------------------------ cisza tablicy

type WpisCzeka = (String, String, String);

static CZEKA: LazyLock<Mutex<Vec<(String, WpisCzeka)>>> = LazyLock::new(|| Mutex::new(Vec::new()));

pub fn blokada_z_budzenia(tekst: &Value) -> Option<(String, String, String)> {
    let tekst = str_or_empty(tekst);
    let m = BUDZENIE_RE.captures(&tekst)?;
    let status = m.get(2)?.as_str();
    if !status.split(", ").any(|x| x == STATUS_BLOKADY) {
        return None;
    }
    let karta = m.get(1)?.as_str().to_owned();
    let tytul = system::py_strip(m.get(3)?.as_str()).to_owned();
    let tablica = m.get(5)?.as_str().to_owned();
    Some((karta, tytul, tablica))
}

pub fn powod_needs_input(
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
    tablica: &str,
    task_id: &str,
) -> Result<Option<String>, Blad> {
    match hermes("powod_needs_input", json!([tablica, task_id]))? {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(system::py_strip(&s).to_owned())),
        inne => Ok(Some(system::py_strip(&tekst_pythona(&inne)).to_owned())),
    }
}

pub fn przed_tura(
    session_id: &str,
    turn_id: &str,
    user_message: &Value,
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
) -> Option<Value> {
    let (karta, tytul, tablica) = blokada_z_budzenia(user_message)?;
    if session_id.is_empty() {
        return None;
    }
    let powod = match powod_needs_input(hermes, &tablica, &karta) {
        Ok(Some(p)) => p,
        Ok(None) | Err(_) => return None,
    };
    {
        let mut czeka = CZEKA.lock().unwrap_or_else(|e| e.into_inner());
        if czeka.len() >= MAKS_CZEKA {
            czeka.remove(0);
        }
        if let Some(pozycja) = czeka.iter().position(|(k, _)| k.as_str() == session_id) {
            czeka[pozycja].1 = (turn_id.to_owned(), tytul.clone(), powod.clone());
        } else {
            czeka.push((
                session_id.to_owned(),
                (turn_id.to_owned(), tytul.clone(), powod.clone()),
            ));
        }
    }
    let powod_tekst = if powod.is_empty() {
        "bez powodu"
    } else {
        powod.as_str()
    };
    let context = format!(
        "Zadanie „{tytul}” czeka na decyzję właściciela (needs_input): {powod_tekst}. Ta blokada nigdy nie kończy się [SILENT]: napisz właścicielowi jednym zdaniem, czego potrzebujesz i gdzie to zrobić (skill decision-queue)."
    );
    let mut m = Map::new();
    m.insert("context".to_owned(), Value::String(context));
    Some(Value::Object(m))
}

pub fn cisza(tekst: &str, hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>) -> bool {
    if let Ok(v) = hermes("is_autonomous_silence_response", json!([tekst]))
        && !v.is_null()
    {
        return prawdziwa(&v);
    }
    let przyciety = system::py_strip(tekst);
    let mut linie_tekstu: Vec<String> = Vec::new();
    for x in linie(przyciety) {
        let s = system::py_strip(x);
        if !s.is_empty() {
            linie_tekstu.push(s.to_uppercase());
        }
    }
    if linie_tekstu.is_empty() {
        return false;
    }
    linie_tekstu[0].starts_with("[SILENT]")
        || linie_tekstu.last().is_some_and(|x| x.as_str() == "[SILENT]")
}

pub fn po_odpowiedzi(
    response_text: &Value,
    session_id: &str,
    turn_id: &str,
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
) -> Option<String> {
    let wpis = {
        let mut czeka = CZEKA.lock().unwrap_or_else(|e| e.into_inner());
        let pozycja = czeka.iter().position(|(k, _)| k.as_str() == session_id)?;
        if czeka[pozycja].1.0.as_str() != turn_id {
            return None;
        }
        czeka.remove(pozycja).1
    };
    let Value::String(tekst) = response_text else {
        return None;
    };
    if !cisza(tekst, hermes) {
        return None;
    }
    let (_, tytul, powod) = wpis;
    if powod.is_empty() {
        Some(format!("Zadanie „{tytul}” czeka na Twoją decyzję."))
    } else {
        Some(format!("Zadanie „{tytul}” czeka na Ciebie: {powod}"))
    }
}

// ------------------------------------------------------------------------------------------------ strażnik

fn parametry_limitu(tool_name: &str) -> Option<(&'static str, i64)> {
    for (nazwa, zmienna, domyslny) in LIMITY_GENERACJI {
        if nazwa == tool_name {
            return Some((zmienna, domyslny));
        }
    }
    None
}

pub fn numer_karty(tekst: &str) -> bool {
    if !KARTA_RE.is_match(tekst) {
        return false;
    }
    for wynik in CYFRY_RE.find_iter(tekst) {
        let Ok(m) = wynik else { continue };
        let mut cyfry: Vec<i64> = Vec::new();
        for c in m.as_str().chars() {
            if let Some(d) = wartosc_cyfry(c) {
                cyfry.push(i64::from(d));
            }
        }
        let suma: i64 = cyfry
            .iter()
            .rev()
            .enumerate()
            .map(|(i, &c)| {
                if i % 2 == 0 {
                    c
                } else if c > 4 {
                    c * 2 - 9
                } else {
                    c * 2
                }
            })
            .sum();
        if suma % 10 == 0 {
            return true;
        }
    }
    false
}

fn dekoduj_utf8_ignoruj(bajty: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    while i < bajty.len() {
        match std::str::from_utf8(&bajty[i..]) {
            Ok(s) => {
                out.push_str(s);
                break;
            }
            Err(e) => {
                let poprawny = e.valid_up_to();
                if poprawny > 0
                    && let Ok(s) = std::str::from_utf8(&bajty[i..i + poprawny])
                {
                    out.push_str(s);
                }
                i += poprawny;
                match e.error_len() {
                    Some(n) => i += n,
                    None => break,
                }
            }
        }
    }
    out
}

pub fn dziury_w_wyniku(out: &Path) -> Vec<String> {
    let mut znalezione = Vec::new();
    if !out.is_dir() {
        return znalezione;
    }
    let mut przejrzane = 0usize;
    let _ = chodz_wynik(out, out, &mut przejrzane, &mut znalezione);
    znalezione
}

fn chodz_wynik(
    out: &Path,
    katalog: &Path,
    przejrzane: &mut usize,
    znalezione: &mut Vec<String>,
) -> bool {
    let Ok(odczyt) = fs::read_dir(katalog) else {
        return false;
    };
    let mut katalogi: Vec<(String, PathBuf)> = Vec::new();
    let mut pliki: Vec<(String, PathBuf)> = Vec::new();
    for wpis in odczyt.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        let sciezka = wpis.path();
        match fs::metadata(&sciezka) {
            Ok(meta) if meta.is_dir() => {
                let dowiazanie = fs::symlink_metadata(&sciezka)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false);
                if !dowiazanie {
                    katalogi.push((nazwa, sciezka));
                }
            }
            _ => pliki.push((nazwa, sciezka)),
        }
    }
    katalogi.sort_by(|a, b| a.0.cmp(&b.0));
    pliki.sort_by(|a, b| a.0.cmp(&b.0));
    for (nazwa, p) in pliki {
        let nazwa_lower = nazwa.to_lowercase();
        let rozszerzenie = Path::new(&nazwa)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_lowercase()));
        let jest_tekstowy = rozszerzenie
            .as_deref()
            .is_some_and(|e| TEKSTOWE.iter().any(|x| *x == e));
        if !jest_tekstowy || POMIJANE.iter().any(|x| *x == nazwa_lower.as_str()) {
            continue;
        }
        *przejrzane += 1;
        if *przejrzane > MAKS_PLIKOW || znalezione.len() >= 5 {
            return true;
        }
        let Ok(meta) = fs::metadata(&p) else { continue };
        if meta.len() > MAKS_BAJTOW {
            continue;
        }
        let Ok(bajty) = fs::read(&p) else { continue };
        let tekst = dekoduj_utf8_ignoruj(&bajty);
        let tekst = przenosne::nowe_linie(&tekst).into_owned();
        if let Some(m) = DZIURA_RE.find(&tekst) {
            let rel = p.strip_prefix(out).unwrap_or(p.as_path());
            znalezione.push(format!("{}: {}", as_posix(rel), m.as_str()));
        }
    }
    for (nazwa, katalog_pod) in katalogi {
        let nazwa_lower = nazwa.to_lowercase();
        if KATALOGI_POMIJANE
            .iter()
            .any(|x| *x == nazwa_lower.as_str())
        {
            continue;
        }
        if chodz_wynik(out, &katalog_pod, przejrzane, znalezione) {
            return true;
        }
    }
    false
}

fn artefakty_oddania(args: &Value) -> Vec<String> {
    let pusta = Map::new();
    let mapa = args.as_object().unwrap_or(&pusta);
    let meta = mapa
        .get("metadata")
        .and_then(Value::as_object)
        .unwrap_or(&pusta);
    let mut out: Vec<String> = Vec::new();
    for zrodlo in [meta.get("artifacts"), mapa.get("artifacts")] {
        let elementy: Vec<&Value> = match zrodlo {
            Some(v) => match v {
                Value::String(s) if !system::py_strip(s).is_empty() => vec![v],
                Value::Array(a) => a.iter().collect(),
                _ => continue,
            },
            None => continue,
        };
        for x in elementy {
            let s = system::py_strip(&str_or_empty(x)).to_owned();
            if !s.is_empty() && !out.iter().any(|y| y == &s) {
                out.push(s);
            }
        }
    }
    out
}

fn dod_check_pusty(meta: &Map<String, Value>) -> bool {
    match meta.get("dod_check") {
        Some(Value::Object(m)) => !m
            .values()
            .any(|v| !system::py_strip(&str_or_empty(v)).is_empty()),
        Some(Value::Array(a)) => {
            for x in a {
                match x {
                    Value::Object(m) => {
                        if m.values()
                            .any(|v| !system::py_strip(&str_or_empty(v)).is_empty())
                        {
                            return false;
                        }
                    }
                    inne => {
                        if !system::py_strip(&str_or_empty(inne)).is_empty() {
                            return false;
                        }
                    }
                }
            }
            true
        }
        Some(Value::String(s)) => system::py_strip(s).is_empty(),
        _ => true,
    }
}

fn task_id_zgadza(args: &Map<String, Value>, karta: &str) -> bool {
    let wartosc = match args.get("task_id") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => karta.to_owned(),
    };
    system::py_strip(&wartosc) == karta
}

pub fn sprawdz_zamkniecie_karty(home: &Path, args: &Value) -> Option<Value> {
    let env_karta = env_tekst("HERMES_KANBAN_TASK").unwrap_or_default();
    let karta = system::py_strip(&env_karta).to_owned();
    let pusta = Map::new();
    let mapa = args.as_object().unwrap_or(&pusta);
    if karta.is_empty() || !task_id_zgadza(mapa, &karta) {
        return None;
    }
    let profil = profil(home);
    if profil == "host" {
        return None;
    }
    let mut braki: Vec<String> = Vec::new();
    let env_ws = env_tekst("HERMES_KANBAN_WORKSPACE").unwrap_or_default();
    let ws = system::py_strip(&env_ws).to_owned();
    if !ws.is_empty() {
        let out = system::pathlib(OsStr::new(ws.as_str())).join("out");
        let dziury = dziury_w_wyniku(&out);
        if !dziury.is_empty() {
            braki.push(format!(
                "treść zastępcza w out/: {} (wpisz prawdziwe dane z karty, brand kitu albo strony firmy, albo wiarygodny przykład opisany w RAPORT.md; brak kluczowego faktu zgłoś przez kanban_block(kind=\"needs_input\"))",
                dziury.join("; ")
            ));
        }
        if profil == "jarvo-sherlock" && !out.join("zrodla.json").is_file() {
            braki.push(
                "brak rejestru źródeł out/zrodla.json (zapisz źródła przez sources.py, wygeneruj raport przez render i sprawdź verify)"
                    .to_owned(),
            );
        }
    }
    let pusta_meta = Map::new();
    let meta = mapa
        .get("metadata")
        .and_then(Value::as_object)
        .unwrap_or(&pusta_meta);
    let artefakty = artefakty_oddania(args);
    if artefakty.is_empty() {
        braki.push("puste metadata.artifacts (podaj ścieżki plików wynikowych)".to_owned());
    } else {
        let mut brakujace: Vec<String> = Vec::new();
        for a in &artefakty {
            let p = system::pathlib(OsStr::new(a.as_str()));
            if p.is_absolute() {
                if !p.exists() {
                    brakujace.push(a.clone());
                }
            } else if !ws.is_empty()
                && !system::pathlib(OsStr::new(ws.as_str())).join(&p).exists()
            {
                brakujace.push(a.clone());
            }
        }
        if !brakujace.is_empty() {
            let pokaz: Vec<String> = brakujace.iter().take(5).cloned().collect();
            braki.push(format!(
                "pliki z artifacts nie istnieją: {}",
                pokaz.join(", ")
            ));
        }
    }
    if dod_check_pusty(meta) {
        braki.push("brak metadata.dod_check (wpisz każdy punkt DoD ze stanem i dowodem)".to_owned());
    }
    if braki.is_empty() {
        None
    } else {
        Some(blok_komunikat(format!(
            "Zadanie nie jest gotowe do zamknięcia. Popraw braki i wywołaj kanban_complete ponownie:\n- {}",
            braki.join("\n- ")
        )))
    }
}

pub fn bez_etapu_oceny(home: &Path, tool_name: &str, args: &Value) -> Option<Value> {
    let env_karta = env_tekst("HERMES_KANBAN_TASK").unwrap_or_default();
    let karta = system::py_strip(&env_karta).to_owned();
    let pusta = Map::new();
    let mapa = args.as_object().unwrap_or(&pusta);
    if karta.is_empty() || !task_id_zgadza(mapa, &karta) || profil(home) == "host" {
        return None;
    }
    Some(blok_komunikat(format!(
        "Narzędzie {tool_name} nie jest częścią pracy floty: nie ma etapu oceny przez Jarva. Sprawdź wynik ze swoją listą DoD i zamknij zadanie sam przez kanban_complete(summary=..., metadata={{artifacts, dod_check, risks}})."
    )))
}

pub fn teksty_pamieci(args: &Value) -> Vec<String> {
    let pusta = Map::new();
    let mapa = args.as_object().unwrap_or(&pusta);
    let ops: Vec<&Value> = match mapa.get("operations") {
        Some(Value::Array(a)) => a.iter().collect(),
        _ => vec![args],
    };
    let mut out = Vec::new();
    for o in ops {
        if let Some(m) = o.as_object() {
            let brak = Value::Null;
            for k in ["content", "new_text"] {
                out.push(str_or_empty(m.get(k).unwrap_or(&brak)));
            }
        }
    }
    out
}

fn zajmij_zamek(plik: &Path, czekaj_s: f64) -> Option<przenosne::Blokada> {
    let zamek = przenosne::Zamek::new(plik, false);
    let koniec = Instant::now() + Duration::from_secs_f64(czekaj_s.max(0.0));
    loop {
        match zamek.zajmij(&mut || Ok::<(), io::Error>(())) {
            Ok(b) => return Some(b),
            Err(e) if przenosne::zajety(&e) => {
                if Instant::now() >= koniec {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return None,
        }
    }
}

fn zamien_z_ponowieniem(tmp: &Path, plik: &Path) -> Result<(), Blad> {
    for proba in 0..10u64 {
        match przenosne::zamien(tmp, plik) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let ponow =
                    cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33)) && proba < 9;
                if ponow {
                    std::thread::sleep(Duration::from_millis(50 * (proba + 1)));
                    continue;
                }
                return Err(Blad::systemu2(e, tmp, plik));
            }
        }
    }
    Ok(())
}

static GENERACJE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

pub fn limit_generacji(
    home: &Path,
    tool_name: &str,
    task_id: &str,
    session_id: &str,
) -> Result<Option<Value>, Blad> {
    let (zmienna, domyslny) = parametry_limitu(tool_name)
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, tool_name.to_owned()))?;
    let limit = match env_tekst(zmienna) {
        Some(s) if !s.is_empty() => match parsuj::<i64>(&s) {
            Some(n) => n,
            None => domyslny,
        },
        _ => domyslny,
    };
    let klucz = env_tekst("HERMES_KANBAN_TASK")
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if task_id.is_empty() {
                None
            } else {
                Some(task_id.to_owned())
            }
        })
        .or_else(|| {
            if session_id.is_empty() {
                None
            } else {
                Some(session_id.to_owned())
            }
        })
        .unwrap_or_else(|| "bez-karty".to_owned());
    let (_skarbiec, stan) = sciezki(home);
    let plik = stan.join("generacje-ai.json");
    let _proces = GENERACJE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(_zamek) = zajmij_zamek(&stan.join("generacje-ai.lock"), 10.0) else {
        return Err(Blad::komunikat(
            Rodzaj::System,
            "brak blokady licznika generacji",
        ));
    };
    let liczniki_val: Value = match fs::read(&plik) {
        Ok(bajty) => {
            let tekst = match std::str::from_utf8(&bajty) {
                Ok(t) => przenosne::nowe_linie(t).into_owned(),
                Err(e) => return Err(Blad::utf8(&bajty, e)),
            };
            serde_json::from_str(&tekst)
                .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string()))?
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Value::Object(Map::new()),
        Err(e) => return Err(Blad::systemu(e, &plik)),
    };
    let mut liczniki = match liczniki_val {
        Value::Object(m) => m,
        _ => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "uszkodzony licznik generacji",
            ));
        }
    };
    let n: i64 = match liczniki.get(&klucz) {
        None => 0,
        Some(Value::Object(mapa)) => match mapa.get(tool_name) {
            None => 0,
            Some(Value::Number(liczba)) => {
                let wartosc = if liczba.is_i64() {
                    liczba.as_i64()
                } else if liczba.is_u64() {
                    liczba.as_u64().and_then(|u| i64::try_from(u).ok())
                } else {
                    None
                };
                match wartosc {
                    Some(v) if v >= 0 => v,
                    _ => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlaWartosc,
                            "uszkodzony licznik generacji",
                        ));
                    }
                }
            }
            Some(_) => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "uszkodzony licznik generacji",
                ));
            }
        },
        Some(_) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "uszkodzony licznik generacji",
            ));
        }
    };
    if n >= limit {
        let mut m = Map::new();
        m.insert("action".to_owned(), Value::String("approve".to_owned()));
        m.insert(
            "rule_key".to_owned(),
            Value::String(format!("jarvo-generacje-{tool_name}")),
        );
        m.insert(
            "message".to_owned(),
            Value::String(format!(
                "Limit płatnej generacji na kartę wyczerpany ({tool_name}: {n}/{limit}). Kolejna to wydatek (A2): potrzebna zgoda człowieka. Bez niej zgłoś blokadę z liczbą generacji, której potrzebujesz."
            )),
        );
        return Ok(Some(Value::Object(m)));
    }
    if !liczniki.contains_key(&klucz) {
        liczniki.insert(klucz.clone(), Value::Object(Map::new()));
    }
    {
        let Some(Value::Object(mapa_wpisu)) = liczniki.get_mut(&klucz) else {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "uszkodzony licznik generacji",
            ));
        };
        mapa_wpisu.insert(tool_name.to_owned(), Value::from(n + 1));
    }
    let tresc = dumps(&Value::Object(liczniki), false, false, None);
    let tmp = plik.with_file_name(format!(
        "{}.tmp",
        plik.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("generacje-ai.json")
    ));
    let mut f = fs::File::create(&tmp).map_err(|e| Blad::systemu(e, &tmp))?;
    f.write_all(tresc.as_bytes())
        .map_err(|e| Blad::systemu(e, &tmp))?;
    f.flush().map_err(|e| Blad::systemu(e, &tmp))?;
    f.sync_all().map_err(|e| Blad::systemu(e, &tmp))?;
    drop(f);
    zamien_z_ponowieniem(&tmp, &plik)?;
    if cfg!(unix) {
        let katalog = fs::File::open(&stan).map_err(|e| Blad::systemu(e, &stan))?;
        katalog
            .sync_all()
            .map_err(|e| Blad::systemu(e, &stan))?;
    }
    Ok(None)
}

#[derive(Default)]
struct WzrokStan {
    karty: HashMap<(String, String, String), Vec<String>>,
    licznik: HashMap<(String, String, String), i64>,
}

static WZROK_STAN: LazyLock<Mutex<WzrokStan>> = LazyLock::new(|| Mutex::new(WzrokStan::default()));
static RESEARCH_LICZNIK: LazyLock<Mutex<HashMap<String, i64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn json_lista(v: &Value) -> Vec<String> {
    let lista_val: Value = match v {
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(w) => w,
            Err(_) => return Vec::new(),
        },
        inne => inne.clone(),
    };
    let Value::Array(lista) = lista_val else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for s in lista {
        let tekst = tekst_pythona(&s);
        let przyciety = system::py_strip(&tekst);
        if przyciety.is_empty() {
            continue;
        }
        let ostatni = przyciety.rsplit('/').next().unwrap_or(przyciety);
        out.push(ostatni.to_owned());
    }
    out
}

pub fn karta_z_bazy(
    db: &Path,
    task_id: &str,
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
) -> Map<String, Value> {
    if task_id.is_empty() || !db.exists() {
        return Map::new();
    }
    let sciezka = tekst_sciezki(db);
    match hermes("karta_z_bazy", json!([sciezka, task_id])) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn limit_wzroku(skill: &str) -> Option<i64> {
    BUDZET_WZROKU
        .iter()
        .find(|(nazwa, _)| *nazwa == skill)
        .map(|(_, limit)| *limit)
}

pub fn budzet_wzroku(
    home: &Path,
    tool_name: &str,
    session_id: &str,
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
) -> Option<Value> {
    let env_karta = env_tekst("HERMES_KANBAN_TASK").unwrap_or_default();
    let karta = system::py_strip(&env_karta).to_owned();
    if karta.is_empty() {
        return None;
    }
    let env_run = env_tekst("HERMES_KANBAN_RUN_ID").unwrap_or_default();
    let run_id = system::py_strip(&env_run).to_owned();
    let db = match env_sciezka("HERMES_KANBAN_DB") {
        Some(p) => p,
        None => system::pathlib(korzen(home).join("kanban.db").as_os_str()),
    };
    let klucz_karty = (tekst_sciezki(&db), karta.clone(), run_id.clone());
    let mut stan = WZROK_STAN.lock().unwrap_or_else(|e| e.into_inner());
    if !stan.karty.contains_key(&klucz_karty) {
        let dane = karta_z_bazy(&db, &karta, hermes);
        let brak = Value::Null;
        let skille = json_lista(dane.get("skills").unwrap_or(&brak));
        stan.karty.insert(klucz_karty.clone(), skille);
    }
    let skille = stan.karty.get(&klucz_karty).cloned().unwrap_or_default();
    let Some((skill, limit)) = skille.iter().find_map(|s| {
        let nazwa = s.as_str();
        limit_wzroku(nazwa).map(|l| (nazwa.to_owned(), l))
    }) else {
        return None;
    };
    let drugi = if run_id.is_empty() {
        session_id.to_owned()
    } else {
        run_id.clone()
    };
    let klucz = (karta, drugi, "wykonawca".to_owned());
    let n = stan.licznik.get(&klucz).copied().unwrap_or(0);
    if n < limit {
        stan.licznik.insert(klucz, n + 1);
        return None;
    }
    Some(blok_komunikat(format!(
        "Limit wzroku na karcie `{skill}` wyczerpany ({tool_name}: {n}/{limit}: montaż zrzuty.jpg i jedno przybliżenie). Kolejnego wywołania nie będzie: podejrzany problem wizualny zapisz słowami w raport.md, w „## Uwagi wizualne” albo w linii „Do głębszej analizy”, i zamknij zadanie przez kanban_complete."
    )))
}

pub fn budzet_researchu(
    home: &Path,
    tool_name: &str,
    session_id: &str,
    turn_id: &str,
) -> Option<Value> {
    let env_karta = env_tekst("HERMES_KANBAN_TASK").unwrap_or_default();
    if !system::py_strip(&env_karta).is_empty() || profil(home) != ORKIESTRATOR {
        return None;
    }
    let klucz = if !turn_id.is_empty() {
        turn_id
    } else {
        session_id
    };
    if klucz.is_empty() {
        return None;
    }
    let mut licznik = RESEARCH_LICZNIK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if licznik.len() > 500 {
        licznik.clear();
    }
    let n = licznik.get(klucz).copied().unwrap_or(0);
    if n < BUDZET_RESEARCHU_W_ROZMOWIE as i64 {
        licznik.insert(klucz.to_owned(), n + 1);
        return None;
    }
    Some(blok_komunikat(format!(
        "Limit szybkiego researchu w rozmowie wyczerpany ({tool_name}: {n}/{BUDZET_RESEARCHU_W_ROZMOWIE} wyszukiwań i stron na jedną wiadomość). Odpowiedz teraz z tym, co masz (luki nazwij wprost), a głębsze sprawdzenie zaproponuj jednym zdaniem: na „zbadaj głęboko” karta Sherlocka."
    )))
}

fn sciezki_z_argsow(args: &Value) -> Vec<String> {
    let pusta = Map::new();
    let mapa = args.as_object().unwrap_or(&pusta);
    let mut out: Vec<String> = Vec::new();
    if let Some(Value::String(s)) = mapa.get("path") {
        out.push(s.clone());
    }
    let brak = Value::Null;
    let patch_val = mapa.get("patch").unwrap_or(&brak);
    let patch = str_or_empty(patch_val);
    for caps in V4A_PLIK_RE.captures_iter(&patch) {
        if let Some(m) = caps.get(1) {
            out.push(m.as_str().to_owned());
        }
    }
    out
}

fn rel_w_skarbcu(s: &str, korzen: &Path) -> Option<String> {
    let s = system::py_strip(s);
    if s.is_empty() {
        return None;
    }
    let rozwinieta = system::rozwin_dom_os(OsStr::new(s));
    let realna = system::realpath(&rozwinieta).ok()?;
    let realna = system::pathlib(realna.as_os_str());
    let rel = realna.strip_prefix(korzen).ok()?;
    if rel.as_os_str().is_empty() {
        Some(".".to_owned())
    } else {
        Some(as_posix(rel))
    }
}

pub fn zapis_w_skarbcu(home: &Path, args: &Value) -> Option<Value> {
    let (skarbiec, _stan) = sciezki(home);
    let Ok(realny) = system::realpath(skarbiec.as_os_str()) else {
        return None;
    };
    let korzen = system::pathlib(realny.as_os_str());
    for s in sciezki_z_argsow(args) {
        if system::py_strip(&s).is_empty() {
            continue;
        }
        let Some(rel) = rel_w_skarbcu(&s, &korzen) else {
            continue;
        };
        let wolne = WOLNE_W_SKARBCU.iter().any(|w| {
            let w = *w;
            rel.as_str() == w.trim_end_matches('/') || rel.starts_with(w)
        });
        if rel.as_str() != "." && !wolne {
            return Some(blok_komunikat(format!(
                "`{rel}` w skarbcu pisze tylko kompilacja (SCHEMA, zasada 9). Poprawkę albo nowy fakt zapisz `wiedza_zapisz` (szkic; kompilacja zaktualizuje notatkę w kilka minut i powiedz, że zmiana wejdzie po kompilacji), a słowa właściciela, które mają obowiązywać zawsze, `wiedza_orzeczenie`."
            )));
        }
    }
    None
}

fn poza_zakresem_komunikat(rel: &str, marka: &str, zakres: &[String]) -> String {
    let widzi: Vec<String> = zakres.iter().map(|z| format!("`{z}`")).collect();
    format!(
        "`{rel}` jest poza Twoim zakresem skarbca (agent marki `{marka}`). Widzisz tylko: {}. Wiedzę bierz przez wiedza_szukaj i wiedza_czytaj w tym zakresie.",
        widzi.join(", ")
    )
}

pub fn poza_zakresem_marki(home: &Path, args: &Value) -> Option<Value> {
    let agent = profil(home);
    let (skarbiec, stan) = sciezki(home);
    let meta = match meta_agentow(&stan) {
        Ok(m) => m,
        Err(e) => return Some(blok_komunikat(e.to_string())),
    };
    let marka = match marka_agenta(&meta, &agent) {
        Ok(m) => m,
        Err(e) => return Some(blok_komunikat(e.to_string())),
    };
    if marka.is_empty() {
        return None;
    }
    let orzeczenie_val = meta
        .get(&agent)
        .and_then(Value::as_object)
        .and_then(|m| m.get("orzeczenia"));
    let orzeczenia = match orzeczenie_val {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => format!("orzeczenia/{agent}"),
    };
    let zakres = match zakres_marki(&marka, &agent, &orzeczenia) {
        Ok(z) => z,
        Err(_) => return None,
    };
    let Ok(realny) = system::realpath(skarbiec.as_os_str()) else {
        return None;
    };
    let korzen = system::pathlib(realny.as_os_str());
    for s in sciezki_z_argsow(args) {
        if system::py_strip(&s).is_empty() {
            continue;
        }
        let Some(rel) = rel_w_skarbcu(&s, &korzen) else {
            continue;
        };
        if rel.as_str() == "." || !w_zakresie(&rel, &zakres) {
            let pokaz = if rel.as_str() == "." {
                "skarbiec".to_owned()
            } else {
                rel.clone()
            };
            return Some(blok_komunikat(poza_zakresem_komunikat(
                &pokaz, &marka, &zakres,
            )));
        }
    }
    None
}

static SESJE_EKRANU: LazyLock<Mutex<HashSet<String>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

pub fn narzedzie_ekranu(nazwa: &str) -> bool {
    NARZEDZIA_EKRANU.contains(&nazwa) || nazwa.starts_with(NARZEDZIA_TELEFONU)
}

pub fn oznacz_ekran(sid: &str) {
    if !sid.is_empty() {
        SESJE_EKRANU
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(sid.to_owned());
    }
}

pub fn zdejmij_ekran(sid: &str) -> bool {
    if sid.is_empty() {
        return false;
    }
    SESJE_EKRANU
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(sid)
}

pub fn czat_sesji(
    home: &Path,
    sid: &str,
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
) -> (bool, bool) {
    if sid.is_empty() {
        return (false, false);
    }
    let (_skarbiec, stan) = sciezki(home);
    let stan_tekst = tekst_sciezki(&stan);
    match hermes("czat_sesji", json!([sid, stan_tekst])) {
        Ok(Value::Array(a)) if a.len() >= 2 => (prawdziwa(&a[0]), prawdziwa(&a[1])),
        Ok(Value::Object(m)) => {
            let pierwszy = m
                .get("czat")
                .or_else(|| m.get("sesja"))
                .is_some_and(prawdziwa);
            let drugi = m
                .get("tura")
                .or_else(|| m.get("zwykla"))
                .is_some_and(prawdziwa);
            (pierwszy, drugi)
        }
        _ => (false, false),
    }
}

pub fn straznik(
    home: &Path,
    tool_name: &str,
    args: &Value,
    task_id: &str,
    session_id: &str,
    turn_id: &str,
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
) -> Option<Value> {
    if narzedzie_ekranu(tool_name) {
        oznacz_ekran(session_id);
    }
    match straznik_wewnatrz(
        home, tool_name, args, task_id, session_id, turn_id, hermes,
    ) {
        Ok(wynik) => wynik,
        Err(_) => {
            if parametry_limitu(tool_name).is_some() {
                Some(blok_komunikat(
                    "Nie potwierdzono zapisu limitu generacji. Nie uruchomiono narzędzia. Sprawdź blokadę, miejsce i licznik generacji przed ponowieniem.",
                ))
            } else {
                None
            }
        }
    }
}

fn straznik_wewnatrz(
    home: &Path,
    tool_name: &str,
    args: &Value,
    task_id: &str,
    session_id: &str,
    turn_id: &str,
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
) -> Result<Option<Value>, Blad> {
    if ZAPISY_CZATU.contains(&tool_name) && czat_sesji(home, session_id, hermes).1 {
        return Ok(Some(blok_komunikat(ODMOWA_CZATU)));
    }
    if tool_name == "memory" {
        for tekst in teksty_pamieci(args) {
            if zawiera_sekret(&tekst).is_some()
                || LOGOWANIE_RE.is_match(&tekst)
                || LOGIN_RE.is_match(&tekst)
                || numer_karty(&tekst)
            {
                return Ok(Some(blok_komunikat(
                    "Pamięć nie przechowuje danych logowania, haseł, kluczy ani numerów kart (zasada 16 kontraktu). Zapisz fakt bez danych dostępowych, np. „właściciel loguje się sam”.",
                )));
            }
        }
    } else if parametry_limitu(tool_name).is_some() {
        return limit_generacji(home, tool_name, task_id, session_id);
    } else if tool_name == "kanban_request_review" || tool_name == "kanban_request_changes" {
        return Ok(bez_etapu_oceny(home, tool_name, args));
    } else if tool_name == "kanban_complete" {
        return Ok(sprawdz_zamkniecie_karty(home, args));
    } else if NARZEDZIA_WZROKU.contains(&tool_name) {
        return Ok(budzet_wzroku(home, tool_name, session_id, hermes));
    } else if NARZEDZIA_RESEARCHU.contains(&tool_name) {
        return Ok(budzet_researchu(home, tool_name, session_id, turn_id));
    } else if tool_name == "read_file" || tool_name == "search_files" {
        return Ok(poza_zakresem_marki(home, args));
    } else if tool_name == "write_file" || tool_name == "patch" {
        return Ok(poza_zakresem_marki(home, args).or_else(|| zapis_w_skarbcu(home, args)));
    }
    Ok(None)
}

// ------------------------------------------------------------------------------------------------ punkt wejścia

pub fn hak(
    home: &Path,
    nazwa: &str,
    args: &Value,
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
) -> Result<Value, Blad> {
    match nazwa {
        "straznik" | "pre_tool_call" => {
            let tool_name = tekst_arg(args, "tool_name", "");
            let brak = Value::Null;
            let tool_args = args.get("args").unwrap_or(&brak);
            let task_id = tekst_arg(args, "task_id", "");
            let session_id = tekst_arg(args, "session_id", "");
            let turn_id = tekst_arg(args, "turn_id", "");
            Ok(straznik(
                home,
                &tool_name,
                tool_args,
                &task_id,
                &session_id,
                &turn_id,
                hermes,
            )
            .unwrap_or(Value::Null))
        }
        "przed_tura" | "blokada_przed_tura" => {
            let session_id = tekst_arg(args, "session_id", "");
            let turn_id = tekst_str_arg(args, "turn_id", "");
            let user_message = args.get("user_message").cloned().unwrap_or(Value::Null);
            Ok(przed_tura(&session_id, &turn_id, &user_message, hermes).unwrap_or(Value::Null))
        }
        "po_odpowiedzi" => {
            let response_text = args.get("response_text").cloned().unwrap_or(Value::Null);
            let session_id = tekst_arg(args, "session_id", "");
            let turn_id = tekst_str_arg(args, "turn_id", "");
            Ok(po_odpowiedzi(&response_text, &session_id, &turn_id, hermes)
                .map(Value::String)
                .unwrap_or(Value::Null))
        }
        "blokada_z_budzenia" => {
            let tekst = args.get("tekst").cloned().unwrap_or(Value::Null);
            Ok(blokada_z_budzenia(&tekst)
                .map(|(karta, tytul, tablica)| json!([karta, tytul, tablica]))
                .unwrap_or(Value::Null))
        }
        "powod_needs_input" => {
            let tablica = {
                let t = tekst_arg(args, "tablica", "");
                if t.is_empty() {
                    tekst_arg(args, "board", "")
                } else {
                    t
                }
            };
            let task_id = {
                let t = tekst_arg(args, "task_id", "");
                if t.is_empty() {
                    tekst_arg(args, "karta", "")
                } else {
                    t
                }
            };
            match powod_needs_input(hermes, &tablica, &task_id)? {
                Some(s) => Ok(Value::String(s)),
                None => Ok(Value::Null),
            }
        }
        "przed_zapytaniem" | "pre_api_request" => {
            przed_zapytaniem(args);
            Ok(Value::Null)
        }
        "po_zapytaniu" | "post_api_request" | "api_request_error" => {
            po_zapytaniu(args);
            Ok(Value::Null)
        }
        "karta_z_bazy" | "_karta_z_bazy" => {
            let db = {
                let t = tekst_arg(args, "db", "");
                if t.is_empty() {
                    tekst_arg(args, "sciezka", "")
                } else {
                    t
                }
            };
            let task_id = tekst_arg(args, "task_id", "");
            Ok(Value::Object(karta_z_bazy(
                Path::new(&db),
                &task_id,
                hermes,
            )))
        }
        "limit_generacji" | "_limit_generacji" => {
            let tool_name = tekst_arg(args, "tool_name", "");
            let task_id = tekst_arg(args, "task_id", "");
            let session_id = tekst_arg(args, "session_id", "");
            match limit_generacji(home, &tool_name, &task_id, &session_id)? {
                Some(v) => Ok(v),
                None => Ok(Value::Null),
            }
        }
        "bez_etapu_oceny" | "_bez_etapu_oceny" => {
            let tool_name = tekst_arg(args, "tool_name", "");
            let tool_args = args.get("args").unwrap_or(args);
            Ok(bez_etapu_oceny(home, &tool_name, tool_args).unwrap_or(Value::Null))
        }
        "sprawdz_zamkniecie_karty" | "_sprawdz_zamkniecie_karty" => {
            let tool_args = args.get("args").unwrap_or(args);
            Ok(sprawdz_zamkniecie_karty(home, tool_args).unwrap_or(Value::Null))
        }
        "budzet_wzroku" | "_budzet_wzroku" => {
            let tool_name = tekst_arg(args, "tool_name", "");
            let session_id = tekst_arg(args, "session_id", "");
            Ok(budzet_wzroku(home, &tool_name, &session_id, hermes).unwrap_or(Value::Null))
        }
        "budzet_researchu" | "_budzet_researchu" => {
            let tool_name = tekst_arg(args, "tool_name", "");
            let session_id = tekst_arg(args, "session_id", "");
            let turn_id = tekst_arg(args, "turn_id", "");
            Ok(
                budzet_researchu(home, &tool_name, &session_id, &turn_id)
                    .unwrap_or(Value::Null),
            )
        }
        "poza_zakresem_marki" | "_poza_zakresem_marki" => {
            let tool_args = args.get("args").unwrap_or(args);
            Ok(poza_zakresem_marki(home, tool_args).unwrap_or(Value::Null))
        }
        "zapis_w_skarbcu" | "_zapis_w_skarbcu" => {
            let tool_args = args.get("args").unwrap_or(args);
            Ok(zapis_w_skarbcu(home, tool_args).unwrap_or(Value::Null))
        }
        "dziury_w_wyniku" | "_dziury_w_wyniku" => {
            let sciezka = {
                let t = tekst_arg(args, "out", "");
                if t.is_empty() {
                    tekst_arg(args, "sciezka", "")
                } else {
                    t
                }
            };
            let lista: Vec<Value> = dziury_w_wyniku(Path::new(&sciezka))
                .into_iter()
                .map(Value::String)
                .collect();
            Ok(Value::Array(lista))
        }
        "numer_karty" | "_numer_karty" => {
            let tekst = tekst_arg(args, "tekst", "");
            Ok(Value::Bool(numer_karty(&tekst)))
        }
        "ciemne" | "rutyny_czekaja" => Ok(Value::Bool(ciemne(None))),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja: {nazwa}"),
        )),
    }
}
