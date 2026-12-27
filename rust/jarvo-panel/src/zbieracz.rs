//! Oś zadań floty (`hq/plugin/os_floty.py`): zbieracz wpisów do `<dane>/jarvo/state/os-floty.db`.
//! Zbiera przebiegi panelu (`rozmowy.db`), karty (`kanban.db`), rutyny (`raporty.db`, a w toku
//! `cron/executions.db` profili), sesje omp (skrzynka i `sesje.json`) oraz zasoby z `telefon-zadania.json`; zmienione wpisy nadaje zdarzeniem
//! `flota.os`. Logika w Ruście na `rusqlite`, `jarvo_fundament`, `hq_omp_sesje`, `os_floty::normuj`
//! i `czytnik::odpowiedz_tury`, bez Pythona.

use crate::strumien::teraz_epoch;
pub(crate) use jarvo_fundament::wspolne::SKROT;
use jarvo_fundament::wspolne::tekst_lub_pusty;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Local, LocalResult, NaiveDate, NaiveDateTime, TimeZone};
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, repr_float, tekst_pythona};
use jarvo_fundament::proba;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::rodzic_pathlib;
use jarvo_fundament::sqlite;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_omp_sesje::{self, BrakZaleznosci, Wpis};
use rusqlite::functions::FunctionFlags;
use rusqlite::types::{Type, Value as SqlValue, ValueRef};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde_json::{Map, Number, Value};

use crate::flota_teraz::{Listy, Otwarty, Teraz, ZPanelu};
use crate::przypomnienia;
use crate::redakcja::utajnij_krok;

const RUNDA_S: f64 = 5.0;
/// Wersja ukrywania sekretów w tekstach osi; po jej zmianie baza jest raz przepisywana na nowo.
const UKRYWANIE: &str = "2";
const TYTUL_MAKS: usize = 120;
const WYNIK_MAKS: usize = 300;
pub(crate) const TEKST_MAKS: usize = 20_000;
const ZAKLADKA_S: f64 = 120.0;
const ZAKLADKA_WIERSZY: i64 = 100;
const WYNIK_WSTECZ_S: f64 = 2.0 * 86400.0;
const ZAJETY_S: f64 = 600.0;
/// Rutyna dłuższa niż tyle jest na osi jako praca w toku; krótsza pojawia się dopiero z raportem.
const RUTYNA_W_TOKU_S: f64 = 300.0;
const ZDARZENIE_MAKS: usize = 100;
/// Krótsza wiadomość („A jakiego”) nie mówi, nad czym sesja pracuje.
const TEMAT_OD: usize = 25;
const OPIS_MAKS: usize = 220;

const KOLUMNY: [&str; 17] = [
    "id",
    "rodzaj",
    "agent",
    "zlecil",
    "kanal",
    "tytul",
    "prompt",
    "stan",
    "start_at",
    "koniec_at",
    "wynik",
    "wynik_pelny",
    "wywolania",
    "zasoby",
    "rodzic",
    "watek_id",
    "klucz",
];
const SCHEMAT: &str = r#"
CREATE TABLE IF NOT EXISTS zadania (
  id TEXT PRIMARY KEY,
  rodzaj TEXT NOT NULL,
  agent TEXT NOT NULL,
  zlecil TEXT NOT NULL,
  kanal TEXT NOT NULL,
  tytul TEXT NOT NULL,
  prompt TEXT NOT NULL DEFAULT '',
  stan TEXT NOT NULL,
  start_at REAL,
  koniec_at REAL,
  wynik TEXT NOT NULL DEFAULT '',
  wynik_pelny TEXT NOT NULL DEFAULT '',
  wywolania INTEGER,
  zasoby TEXT NOT NULL DEFAULT '[]',
  rodzic TEXT,
  watek_id TEXT,
  klucz TEXT,
  zmieniono_at REAL NOT NULL,
  szukaj TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS zadania_start ON zadania(start_at);
CREATE INDEX IF NOT EXISTS zadania_stan ON zadania(stan);
CREATE INDEX IF NOT EXISTS zadania_czas ON zadania(COALESCE(start_at, koniec_at, zmieniono_at));
CREATE TABLE IF NOT EXISTS stan (klucz TEXT PRIMARY KEY, wartosc TEXT NOT NULL);
"#;
const INDEKS_KLUCZA: &str = "CREATE INDEX IF NOT EXISTS zadania_klucz ON zadania(klucz)";
const SQL_INSERT: &str = "INSERT OR REPLACE INTO zadania \
    (id, rodzaj, agent, zlecil, kanal, tytul, prompt, stan, start_at, koniec_at, wynik, wynik_pelny, \
     wywolania, zasoby, rodzic, watek_id, klucz, zmieniono_at, szukaj) \
    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";

const BLEDY_KARTY: [&str; 5] = ["crashed", "timed_out", "spawn_failed", "gave_up", "failed"];

#[derive(Debug)]
enum BladZ {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    Tekst(String),
}

impl From<rusqlite::Error> for BladZ {
    fn from(blad: rusqlite::Error) -> Self {
        BladZ::Sqlite(blad)
    }
}

impl From<std::io::Error> for BladZ {
    fn from(blad: std::io::Error) -> Self {
        BladZ::Io(blad)
    }
}

impl std::fmt::Display for BladZ {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BladZ::Sqlite(e) => write!(f, "{e}"),
            BladZ::Io(e) => write!(f, "{e}"),
            BladZ::Tekst(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for BladZ {}

impl BladZ {
    /// Nazwa rodzaju błędu bez treści (dziennik nie może nieść tekstu rozmów).
    fn nazwa(&self) -> &'static str {
        match self {
            BladZ::Sqlite(_) => "OperationalError",
            BladZ::Io(_) => "OSError",
            BladZ::Tekst(_) => "ValueError",
        }
    }
}

type Wynik<T> = Result<T, BladZ>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StatSciezki {
    dev: u64,
    ino: u64,
    mtime_ns: i64,
    size: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Wersja {
    dev: u64,
    ino: u64,
    nr: u64,
    data_version: i64,
}

type WersjaZrodla = (Option<Wersja>, Option<Arc<Mutex<Connection>>>);
type StanTelefonow = (Option<StatSciezki>, Option<Map<String, Value>>);

#[derive(Debug, Clone, PartialEq)]
enum StanZrodla {
    Flaga,
    Wersja(Option<Wersja>),
    /// Najwyższy `rowid` z zatwierdzonego odczytu.
    Wiersz(i64),
    Karty(Option<(Option<Wersja>, Option<Wersja>, bool)>),
    Stat(Option<StatSciezki>),
    OmpTok(Option<(Option<StatSciezki>, Option<StatSciezki>, Value, bool)>),
    Telefony(Option<StanTelefonow>),
}

#[derive(Debug, Clone, Default)]
struct WpisDanych {
    id: String,
    rodzaj: String,
    agent: String,
    zlecil: String,
    kanal: String,
    tytul: String,
    prompt: String,
    stan: String,
    start_at: Option<f64>,
    koniec_at: Option<f64>,
    wynik: String,
    wynik_pelny: String,
    wywolania: Option<i64>,
    zasoby: Vec<Value>,
    rodzic: Option<String>,
    watek_id: Option<String>,
    klucz: Option<String>,
}

impl WpisDanych {
    fn z_wiersza(m: &Map<String, Value>) -> Self {
        WpisDanych {
            id: tekst_lub_pusty(m.get("id")),
            rodzaj: tekst_lub_pusty(m.get("rodzaj")),
            agent: tekst_lub_pusty(m.get("agent")),
            zlecil: tekst_lub_pusty(m.get("zlecil")),
            kanal: tekst_lub_pusty(m.get("kanal")),
            tytul: tekst_lub_pusty(m.get("tytul")),
            prompt: tekst_lub_pusty(m.get("prompt")),
            stan: tekst_lub_pusty(m.get("stan")),
            start_at: liczba_opcjonalna_bez_bledu(m.get("start_at")),
            koniec_at: liczba_opcjonalna_bez_bledu(m.get("koniec_at")),
            wynik: tekst_lub_pusty(m.get("wynik")),
            wynik_pelny: tekst_lub_pusty(m.get("wynik_pelny")),
            wywolania: m
                .get("wywolania")
                .filter(|v| !v.is_null())
                .and_then(|v| int_z_wartosci(v).ok()),
            zasoby: lista_zasobow(m.get("zasoby")),
            rodzic: opcjonalny_tekst(m.get("rodzic")),
            watek_id: opcjonalny_tekst(m.get("watek_id")),
            klucz: opcjonalny_tekst(m.get("klucz")),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Bieg {
    outcome: Value,
    summary: Value,
    error: Value,
    ended_at: Value,
}

type KartaZadania = (Map<String, Value>, Option<Value>, Bieg, Option<Value>);
type PowiazaniaKart = HashMap<String, (Option<String>, Option<String>)>;

struct ZrodloDb {
    ident: (u64, u64),
    nr: u64,
    conn: Arc<Mutex<Connection>>,
}

impl std::fmt::Debug for ZrodloDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZrodloDb")
            .field("ident", &self.ident)
            .field("nr", &self.nr)
            .finish_non_exhaustive()
    }
}

struct Zbieracz {
    plik: PathBuf,
    dane: PathBuf,
    rozmowy_db: PathBuf,
    kanban_db: PathBuf,
    raporty_db: PathBuf,
    telefony: PathBuf,
    dom: Option<PathBuf>,
    db: Option<Arc<Mutex<Connection>>>,
    zrodla_db: HashMap<PathBuf, ZrodloDb>,
    nr_polaczenia: u64,
    stan_zrodel: HashMap<String, StanZrodla>,
    do_zatwierdzenia: Vec<(String, StanZrodla)>,
    runda_wersje: HashMap<PathBuf, WersjaZrodla>,
    wpisy_omp_syg: Option<Option<StatSciezki>>,
    wpisy_omp_cache: Arc<Vec<(String, Wpis)>>,
    runda_at: f64,
    /// Ostatnia wiadomość właściciela w trwającej turze sesji omp, która mówi, nad czym sesja pracuje.
    tematy: HashMap<String, String>,
    /// Zwykły czas pracy o danym tytule (`zwykle_trwa`).
    trwaja: HashMap<String, Option<f64>>,
    /// Podagenci i prace w tle sesji omp na tę rundę: klucz sesji i jej lista z panelu; brak = runda ich nie czytała.
    prace: Option<Listy>,
    zmienione: Vec<(String, Map<String, Value>)>,
}

impl std::fmt::Debug for Zbieracz {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Zbieracz")
            .field("plik", &self.plik)
            .finish_non_exhaustive()
    }
}

fn zablokuj<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn liczba_json(f: f64) -> Value {
    Number::from_f64(f).map_or(Value::Null, Value::Number)
}

fn opcjonalny_tekst(v: Option<&Value>) -> Option<String> {
    match v {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(inne) => Some(tekst_pythona(inne)),
    }
}

fn float_z_wartosci(v: &Value) -> Wynik<f64> {
    match v {
        Value::Null | Value::Array(_) | Value::Object(_) => Err(BladZ::Tekst("float".to_owned())),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64().ok_or_else(|| BladZ::Tekst("float".to_owned())),
        Value::String(s) => parsuj::<f64>(s.as_str()).ok_or_else(|| BladZ::Tekst("float".to_owned())),
    }
}

fn float_lub_zero(v: Option<&Value>) -> Wynik<f64> {
    match v {
        Some(v) if prawdziwa(v) => float_z_wartosci(v),
        _ => Ok(0.0),
    }
}

fn int_z_wartosci(v: &Value) -> Wynik<i64> {
    match v {
        Value::Null | Value::Array(_) | Value::Object(_) => Err(BladZ::Tekst("int".to_owned())),
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_err(|_| BladZ::Tekst("int".to_owned()))
            } else if let Some(f) = n.as_f64() {
                if !f.is_finite() || f < i64::MIN as f64 || f > i64::MAX as f64 {
                    Err(BladZ::Tekst("int".to_owned()))
                } else {
                    Ok(f.trunc() as i64)
                }
            } else {
                Err(BladZ::Tekst("int".to_owned()))
            }
        }
        Value::String(s) => parsuj::<i64>(s.as_str()).ok_or_else(|| BladZ::Tekst("int".to_owned())),
    }
}

fn liczba_opcjonalna(v: Option<&Value>) -> Wynik<Option<f64>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(v) => Ok(Some(float_z_wartosci(v)?)),
    }
}

fn liczba_opcjonalna_bez_bledu(v: Option<&Value>) -> Option<f64> {
    match v {
        None | Some(Value::Null) => None,
        Some(v) => float_z_wartosci(v).ok(),
    }
}

/// Porównanie wartości jak `==` w Pythonie (liczby całkowite i zmiennoprzecinkowe równe wartością).
fn rowne_py(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            if let (Some(i), Some(j)) = (x.as_i64(), y.as_i64()) {
                return i == j;
            }
            if let (Some(u), Some(v)) = (x.as_u64(), y.as_u64()) {
                return u == v;
            }
            match (x.as_f64(), y.as_f64()) {
                (Some(f), Some(g)) => f == g,
                _ => false,
            }
        }
        (Value::Bool(x), Value::Number(y)) | (Value::Number(y), Value::Bool(x)) => {
            y.as_f64().is_some_and(|v| v == if *x { 1.0 } else { 0.0 })
        }
        _ => a == b,
    }
}

fn tekst_utajniony(t: &str, maks: usize) -> String {
    let u = utajnij_krok(t);
    if u.chars().count() <= maks {
        u
    } else {
        u.chars().take(maks).collect()
    }
}

/// Pierwsza niepusta linia, białe znaki zwinięte, ≤ `TYTUL_MAKS` (z „…” gdy ucięta).
fn tytul_z(tekst: &str) -> String {
    for linia in linie(tekst) {
        let linia = system::py_split(linia).collect::<Vec<_>>().join(" ");
        if !linia.is_empty() {
            if linia.chars().count() <= TYTUL_MAKS {
                return linia;
            }
            let obciete: String = linia.chars().take(TYTUL_MAKS - 1).collect();
            let obciete = obciete.trim_end_matches(system::py_isspace).to_owned();
            return format!("{obciete}…");
        }
    }
    String::new()
}

fn skrot_wyniku(tekst: &str) -> String {
    let t = system::py_split(tekst).collect::<Vec<_>>().join(" ");
    if t.chars().count() <= WYNIK_MAKS {
        t
    } else {
        let obciete: String = t.chars().take(WYNIK_MAKS - 1).collect();
        let obciete = obciete.trim_end_matches(system::py_isspace).to_owned();
        format!("{obciete}…")
    }
}

fn json_z(raw: &Value, domyslna: Value) -> Value {
    let Some(s) = raw.as_str() else {
        return domyslna;
    };
    if s.is_empty() {
        return domyslna;
    }
    serde_json::from_str::<Value>(s).unwrap_or(domyslna)
}

fn lista_zasobow(raw: Option<&Value>) -> Vec<Value> {
    let parsed = json_z(raw.unwrap_or(&Value::Null), Value::Array(Vec::new()));
    if !prawdziwa(&parsed) {
        return Vec::new();
    }
    match parsed {
        Value::Array(a) => a,
        Value::Object(m) => m.keys().map(|k| Value::String(k.clone())).collect(),
        Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
        _ => Vec::new(),
    }
}

fn zawiera_zasob(parsed: &Value, zasob: &str) -> bool {
    match parsed {
        Value::Array(lista) => lista.iter().any(|x| x.as_str() == Some(zasob)),
        Value::String(s) => s.contains(zasob),
        Value::Object(m) => m.contains_key(zasob),
        _ => false,
    }
}

fn czy_czat(raw: Option<&Value>) -> bool {
    let v = json_z(raw.unwrap_or(&Value::Null), Value::Null);
    matches!(&v, Value::Object(m) if matches!(m.get("czat"), Some(Value::Bool(true))))
}

fn czytaj_json(p: &Path) -> Option<Map<String, Value>> {
    let tekst = przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10).ok()?;
    match serde_json::from_str::<Value>(&tekst).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

fn lista_jsonow(katalog: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(katalog) else {
        return Vec::new();
    };
    let mut wynik: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().is_some_and(|n| {
                let nazwa = n.to_string_lossy();
                if cfg!(windows) {
                    nazwa.to_lowercase().ends_with(".json")
                } else {
                    nazwa.ends_with(".json")
                }
            })
        })
        .collect();
    wynik.sort_by_key(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    wynik
}

fn mtime_ns_meta(meta: &fs::Metadata) -> Option<i128> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec()))
    }
    #[cfg(not(unix))]
    {
        match meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => Some(i128::from(d.as_secs()) * 1_000_000_000 + i128::from(d.subsec_nanos())),
            Err(e) => {
                let d = e.duration();
                Some(-(i128::from(d.as_secs()) * 1_000_000_000 + i128::from(d.subsec_nanos())))
            }
        }
    }
}

/// `st_mtime` jak w CPython: sekundy bez ułamka bezpośrednio, inaczej `(double)ns / 1e9`.
fn mtime_float(meta: &fs::Metadata) -> Option<f64> {
    let ns = mtime_ns_meta(meta)?;
    if ns % 1_000_000_000 == 0 {
        Some((ns / 1_000_000_000) as f64)
    } else {
        Some(ns as f64 / 1_000_000_000.0)
    }
}

fn stat_sciezki(p: &Path) -> Option<StatSciezki> {
    let meta = fs::metadata(p).ok()?;
    let dev_ino = system::identyfikator_pliku(p, &meta).ok()?;
    let mtime_ns = mtime_ns_meta(&meta)
        .unwrap_or(0)
        .clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    Some(StatSciezki {
        dev: dev_ino.0,
        ino: dev_ino.1,
        mtime_ns,
        size: meta.len() as i64,
    })
}

fn epoch_z_dt<Tz: TimeZone>(dt: DateTime<Tz>) -> f64 {
    let usec = dt.timestamp_subsec_nanos() / 1000;
    dt.timestamp() as f64 + f64::from(usec) / 1_000_000.0
}

fn epoch_lokalny(naive: NaiveDateTime) -> f64 {
    match Local.from_local_datetime(&naive) {
        LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => epoch_z_dt(dt),
        LocalResult::None => {
            let utc = naive.and_utc();
            for godz in 1..=48 {
                let wczesniej = naive - chrono::Duration::hours(godz);
                if let LocalResult::Single(offset) | LocalResult::Ambiguous(offset, _) =
                    Local.offset_from_local_datetime(&wczesniej)
                {
                    let sek = utc.timestamp() - i64::from(offset.local_minus_utc());
                    return sek as f64 + f64::from(utc.timestamp_subsec_nanos() / 1000) / 1_000_000.0;
                }
            }
            epoch_z_dt(utc)
        }
    }
}

/// `datetime.fromisoformat(...).timestamp()` dla napisu (czas bez strefy = lokalny).
fn czas_omp_tekst(tekst: &str) -> Option<f64> {
    let ze_strefa = match tekst.strip_suffix('Z') {
        Some(bez_z) => format!("{bez_z}+00:00"),
        None => tekst.to_owned(),
    };
    if let Ok(dt) = DateTime::parse_from_rfc3339(&ze_strefa) {
        return Some(epoch_z_dt(dt));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M:%S%:z",
        "%Y-%m-%dT%H:%M%:z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%:z",
        "%Y-%m-%d %H:%M%:z",
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M:%S%z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(tekst, fmt) {
            return Some(epoch_z_dt(dt));
        }
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(tekst, fmt) {
            return Some(epoch_lokalny(naive));
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(tekst, "%Y-%m-%d")
        && let Some(naive) = d.and_hms_opt(0, 0, 0)
    {
        return Some(epoch_lokalny(naive));
    }
    None
}

fn czas_omp_z(v: Option<&Value>) -> Option<f64> {
    let tekst = tekst_lub_pusty(v);
    czas_omp_tekst(&tekst)
}

/// Start tury z jej id (`20261128-190344-3cdc50`, czas lokalny).
fn czas_tury_tekst(tekst: &str) -> Option<f64> {
    let pierwsze: String = tekst.chars().take(15).collect();
    let naive = NaiveDateTime::parse_from_str(&pierwsze, "%Y%m%d-%H%M%S").ok()?;
    Some(epoch_lokalny(naive))
}

fn czas_tury_z(v: Option<&Value>) -> Option<f64> {
    let tekst = tekst_lub_pusty(v);
    czas_tury_tekst(&tekst)
}

fn stan_przebiegu(stan: &str) -> &'static str {
    match stan {
        "kolejka" => "czeka",
        "wysylanie" | "przyjety" | "pracuje" | "czeka_na_ture" | "zatrzymywanie" | "dopisany" => "w_toku",
        "czeka_na_zgode" => "pytanie",
        "gotowe" | "wlaczony" => "gotowe",
        "zatrzymane" | "przerwane" | "anulowane" => "przerwane",
        "blad" | "zgubione" => "blad",
        _ => "w_toku",
    }
}

fn czy_koncowy_stan(stan: &str) -> bool {
    matches!(stan, "gotowe" | "przerwane" | "blad")
}

fn pierwsza_prawdziwa(vals: [&Value; 3]) -> &Value {
    if prawdziwa(vals[0]) {
        vals[0]
    } else if prawdziwa(vals[1]) {
        vals[1]
    } else {
        vals[2]
    }
}

fn klucz_sortowania(w: &Map<String, Value>) -> f64 {
    let start = w.get("start_at").and_then(Value::as_f64).unwrap_or(0.0);
    if start != 0.0 {
        start
    } else {
        let koniec = w.get("koniec_at").and_then(Value::as_f64).unwrap_or(0.0);
        if koniec != 0.0 { koniec } else { 0.0 }
    }
}

pub(crate) fn wartosc_sql(v: ValueRef<'_>) -> rusqlite::Result<Value> {
    Ok(match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(b) => Value::String(tekst_utf8(b)?),
        ValueRef::Blob(b) => Value::Array(b.iter().map(|x| Value::from(*x)).collect()),
    })
}

pub(crate) fn tekst_utf8(b: &[u8]) -> rusqlite::Result<String> {
    std::str::from_utf8(b)
        .map(str::to_owned)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(e)))
}

fn zapytanie_conn(conn: &Connection, sql: &str, args: &[SqlValue]) -> rusqlite::Result<Vec<Map<String, Value>>> {
    let mut stmt = conn.prepare(sql)?;
    let kolumny: Vec<String> = stmt.column_names().map(str::to_owned).collect();
    let mut rows = stmt.query(params_from_iter(args.iter()))?;
    let mut wynik = Vec::new();
    while let Some(row) = rows.next()? {
        let mut mapa = Map::new();
        for (i, kolumna) in kolumny.iter().enumerate() {
            mapa.insert(kolumna.clone(), wartosc_sql(row.get_ref(i)?)?);
        }
        wynik.push(mapa);
    }
    Ok(wynik)
}

fn zapytanie_arc(
    conn: &Arc<Mutex<Connection>>,
    sql: &str,
    args: &[SqlValue],
) -> rusqlite::Result<Vec<Map<String, Value>>> {
    let g = zablokuj(conn.as_ref());
    zapytanie_conn(&g, sql, args)
}

pub(crate) fn py_float(f: f64) -> String {
    if f.is_nan() {
        "nan".to_owned()
    } else if f.is_infinite() && f > 0.0 {
        "inf".to_owned()
    } else if f.is_infinite() {
        "-inf".to_owned()
    } else {
        repr_float(f)
    }
}

pub(crate) fn repr_bajtow(b: &[u8]) -> String {
    let mut s = String::from("b'");
    for &x in b {
        match x {
            b'\'' => s.push_str("\\'"),
            b'\\' => s.push_str("\\\\"),
            b'\n' => s.push_str("\\n"),
            b'\r' => s.push_str("\\r"),
            b'\t' => s.push_str("\\t"),
            0x20..=0x7e => s.push(x as char),
            _ => s.push_str(&format!("\\x{x:02x}")),
        }
    }
    s.push('\'');
    s
}

pub(crate) fn py_tekst_z_wartosci(v: &SqlValue) -> String {
    match v {
        SqlValue::Null => String::new(),
        SqlValue::Integer(0) => String::new(),
        SqlValue::Integer(i) => i.to_string(),
        SqlValue::Real(f) if *f == 0.0 => String::new(),
        SqlValue::Real(f) => py_float(*f),
        SqlValue::Text(s) if s.is_empty() => String::new(),
        SqlValue::Text(s) => s.clone(),
        SqlValue::Blob(b) if b.is_empty() => String::new(),
        SqlValue::Blob(b) => repr_bajtow(b),
    }
}

fn kolumny_tabeli(conn: &Connection, tabela: &str) -> rusqlite::Result<HashSet<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({tabela})"))?;
    let mut rows = stmt.query([])?;
    let mut wynik = HashSet::new();
    while let Some(row) = rows.next()? {
        let nazwa: String = row.get(1)?;
        wynik.insert(nazwa);
    }
    Ok(wynik)
}

/// Wpisy zapisane przed zmianą `UKRYWANIE` dostają bieżące ukrywanie sekretów, a stare teksty znikają też z wolnych
/// stron pliku i z dziennika WAL.
fn ukryj_w_starych_wpisach(conn: &Connection) -> rusqlite::Result<()> {
    let wersja = conn
        .query_row("SELECT wartosc FROM stan WHERE klucz = 'ukrywanie'", [], |r| {
            r.get::<_, String>(0)
        })
        .optional()?;
    if wersja.as_deref() == Some(UKRYWANIE) {
        return Ok(());
    }
    let mut zmiany = Vec::new();
    let mut zapytanie = conn.prepare("SELECT id, tytul, prompt, wynik, wynik_pelny FROM zadania")?;
    let mut wiersze = zapytanie.query([])?;
    while let Some(w) = wiersze.next()? {
        let mut zmieniony = false;
        let mut pola = Vec::with_capacity(5);
        for i in 0..5 {
            let tekst = String::from_utf8_lossy(w.get_ref(i)?.as_bytes()?).into_owned();
            let nowy = if i == 0 { tekst.clone() } else { utajnij_krok(&tekst) };
            zmieniony |= nowy != tekst;
            pola.push(nowy);
        }
        if zmieniony {
            zmiany.push(pola);
        }
    }
    drop(wiersze);
    drop(zapytanie);
    conn.execute_batch("PRAGMA secure_delete=ON")?;
    let tx = conn.unchecked_transaction()?;
    for pola in &zmiany {
        tx.execute(
            "UPDATE zadania SET tytul = ?2, prompt = ?3, wynik = ?4, wynik_pelny = ?5, szukaj = normuj(?2, ?3, ?5) \
             WHERE id = ?1",
            params_from_iter(pola),
        )?;
    }
    tx.execute(
        "INSERT OR REPLACE INTO stan (klucz, wartosc) VALUES ('ukrywanie', ?)",
        [UKRYWANIE],
    )?;
    tx.commit()?;
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
}

fn otworz_baze_glowna(plik: &Path) -> Wynik<Connection> {
    if let Some(rodzic) = plik.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(rodzic)?;
    }
    if !plik.exists() {
        #[cfg(unix)]
        let utworzenie = {
            use std::os::unix::fs::OpenOptionsExt;
            OpenOptions::new().write(true).create_new(true).mode(0o600).open(plik)
        };
        #[cfg(not(unix))]
        let utworzenie = OpenOptions::new().write(true).create_new(true).open(plik);
        match utworzenie {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        #[cfg(windows)]
        {
            let _ = przenosne::chron(plik, Some(false));
        }
    }
    let conn = Connection::open(plik)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch("PRAGMA journal_mode=WAL")?;
    conn.execute_batch("PRAGMA synchronous=NORMAL")?;
    conn.execute_batch(SCHEMAT)?;
    let kolumny = kolumny_tabeli(&conn, "zadania")?;
    conn.create_scalar_function(
        "normuj",
        3,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let a: SqlValue = ctx.get(0)?;
            let b: SqlValue = ctx.get(1)?;
            let c: SqlValue = ctx.get(2)?;
            let a = py_tekst_z_wartosci(&a);
            let b = py_tekst_z_wartosci(&b);
            let c = py_tekst_z_wartosci(&c);
            Ok(crate::os_floty::normuj(&[a.as_str(), b.as_str(), c.as_str()]))
        },
    )?;
    conn.execute_batch("BEGIN")?;
    let wynik = (|| -> rusqlite::Result<()> {
        if !kolumny.contains("klucz") {
            conn.execute("ALTER TABLE zadania ADD COLUMN klucz TEXT", [])?;
        }
        conn.execute_batch(INDEKS_KLUCZA)?;
        if !kolumny.contains("szukaj") {
            conn.execute("ALTER TABLE zadania ADD COLUMN szukaj TEXT NOT NULL DEFAULT ''", [])?;
        }
        conn.execute(
            "UPDATE zadania SET szukaj = normuj(tytul, prompt, wynik_pelny) WHERE szukaj = ''",
            [],
        )?;
        Ok(())
    })();
    match wynik {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            ukryj_w_starych_wpisach(&conn)?;
            podpisz_nadawcow(&conn)?;
            Ok(conn)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e.into())
        }
    }
}

fn sql_z_value(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                SqlValue::Integer(i)
            } else if let Some(u) = n.as_u64() {
                SqlValue::Integer(i64::try_from(u).unwrap_or(i64::MAX))
            } else if let Some(f) = n.as_f64() {
                SqlValue::Real(f)
            } else {
                SqlValue::Null
            }
        }
        Value::String(s) => SqlValue::Text(s.clone()),
        Value::Array(_) | Value::Object(_) => SqlValue::Text(dumps(v, false, false, None)),
    }
}

fn parametry_wpisu(w: &Map<String, Value>) -> Vec<SqlValue> {
    let mut p = Vec::with_capacity(19);
    for k in KOLUMNY {
        p.push(sql_z_value(w.get(k).unwrap_or(&Value::Null)));
    }
    p.push(sql_z_value(w.get("zmieniono_at").unwrap_or(&Value::Null)));
    p.push(sql_z_value(w.get("szukaj").unwrap_or(&Value::Null)));
    p
}

fn skrot_z_wpisu(w: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for k in SKROT {
        if k == "zasoby" {
            let v = json_z(w.get("zasoby").unwrap_or(&Value::Null), Value::Array(Vec::new()));
            out.insert("zasoby".to_owned(), v);
        } else {
            out.insert(k.to_owned(), w.get(k).cloned().unwrap_or(Value::Null));
        }
    }
    out
}

fn korzen(home: PathBuf) -> PathBuf {
    if home.parent().and_then(Path::file_name) == Some(OsStr::new("profiles"))
        && let Some(korzen) = home.parent().and_then(Path::parent)
    {
        return if korzen.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            korzen.to_path_buf()
        };
    }
    home
}

impl Zbieracz {
    fn nowy(home: PathBuf) -> Self {
        let home = korzen(home);
        let env_data = std::env::var("JARVO_DATA_DIR").ok();
        let jarvo_dir = hq_hq_core::jarvo_dir(&home, env_data.as_deref());
        let state = jarvo_dir.join("state");
        let telefony = rodzic_pathlib(&home).join("stan").join("telefon-zadania.json");
        Zbieracz {
            plik: state.join("os-floty.db"),
            dane: home.clone(),
            rozmowy_db: state.join("rozmowy.db"),
            kanban_db: home.join("kanban.db"),
            raporty_db: state.join("raporty.db"),
            telefony,
            dom: None,
            db: None,
            zrodla_db: HashMap::new(),
            nr_polaczenia: 0,
            stan_zrodel: HashMap::new(),
            do_zatwierdzenia: Vec::new(),
            runda_wersje: HashMap::new(),
            wpisy_omp_syg: None,
            wpisy_omp_cache: Arc::new(Vec::new()),
            runda_at: 0.0,
            tematy: HashMap::new(),
            trwaja: HashMap::new(),
            prace: None,
            zmienione: Vec::new(),
        }
    }

    // ---- baza

    fn baza(&mut self) -> Wynik<Arc<Mutex<Connection>>> {
        if self.db.is_none() {
            let conn = otworz_baze_glowna(&self.plik)?;
            self.db = Some(Arc::new(Mutex::new(conn)));
        }
        Ok(Arc::clone(self.db.as_ref().expect("baza osi otwarta")))
    }

    fn zrodlo_db(&mut self, sciezka: &Path) -> WersjaZrodla {
        if let Some(wynik) = self.runda_wersje.get(sciezka) {
            return wynik.clone();
        }
        let ident = fs::metadata(sciezka)
            .ok()
            .filter(|m| m.is_file())
            .and_then(|meta| system::identyfikator_pliku(sciezka, &meta).ok());
        let Some(ident) = ident else {
            self.zrodla_db.remove(sciezka);
            let wynik = (None, None);
            self.runda_wersje.insert(sciezka.to_path_buf(), wynik.clone());
            return wynik;
        };
        let wymaga_nowego = match self.zrodla_db.get(sciezka) {
            Some(z) => z.ident != ident,
            None => true,
        };
        if wymaga_nowego {
            self.zrodla_db.remove(sciezka);
            self.nr_polaczenia += 1;
            match sqlite::otworz_ro(sciezka, Duration::from_secs(2)) {
                Ok(conn) => {
                    let nr = self.nr_polaczenia;
                    self.zrodla_db.insert(
                        sciezka.to_path_buf(),
                        ZrodloDb {
                            ident,
                            nr,
                            conn: Arc::new(Mutex::new(conn)),
                        },
                    );
                }
                Err(_) => {
                    self.zrodla_db.remove(sciezka);
                    let wynik = (None, None);
                    self.runda_wersje.insert(sciezka.to_path_buf(), wynik.clone());
                    return wynik;
                }
            }
        }
        let (nr, conn) = match self.zrodla_db.get(sciezka) {
            Some(z) => (z.nr, Arc::clone(&z.conn)),
            None => {
                let wynik = (None, None);
                self.runda_wersje.insert(sciezka.to_path_buf(), wynik.clone());
                return wynik;
            }
        };
        let dv = {
            let g = zablokuj(conn.as_ref());
            g.query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0))
        };
        match dv {
            Ok(data_version) => {
                let wersja = Wersja {
                    dev: ident.0,
                    ino: ident.1,
                    nr,
                    data_version,
                };
                let wynik = (Some(wersja), Some(conn));
                self.runda_wersje.insert(sciezka.to_path_buf(), wynik.clone());
                wynik
            }
            Err(_) => {
                self.zrodla_db.remove(sciezka);
                let wynik = (None, None);
                self.runda_wersje.insert(sciezka.to_path_buf(), wynik.clone());
                wynik
            }
        }
    }

    fn znak(&mut self, klucz: &str, domyslny: &str) -> Wynik<String> {
        let db = self.baza()?;
        let g = zablokuj(db.as_ref());
        let mut stmt = g.prepare("SELECT wartosc FROM stan WHERE klucz = ?")?;
        let mut rows = stmt.query(params![klucz])?;
        if let Some(row) = rows.next()? {
            let v = wartosc_sql(row.get_ref(0)?)?;
            Ok(tekst_pythona(&v))
        } else {
            Ok(domyslny.to_owned())
        }
    }

    fn ustaw_znak(&mut self, klucz: &str, wartosc: &str) -> Wynik<()> {
        let db = self.baza()?;
        let g = zablokuj(db.as_ref());
        if g.is_autocommit() {
            g.execute_batch("BEGIN")?;
        }
        g.execute(
            "INSERT INTO stan (klucz, wartosc) VALUES (?, ?) ON CONFLICT(klucz) DO UPDATE SET \
             wartosc = excluded.wartosc",
            params![klucz, wartosc],
        )?;
        Ok(())
    }

    fn float_z_znaku(&mut self, klucz: &str, domyslny: &str) -> Wynik<f64> {
        let s = self.znak(klucz, domyslny)?;
        if s.is_empty() {
            return Ok(0.0);
        }
        parsuj::<f64>(s.as_str()).ok_or_else(|| BladZ::Tekst("float".to_owned()))
    }

    fn int_z_znaku(&mut self, klucz: &str, domyslny: &str) -> Wynik<i64> {
        let s = self.znak(klucz, domyslny)?;
        if s.is_empty() {
            return Ok(0);
        }
        parsuj::<i64>(s.as_str()).ok_or_else(|| BladZ::Tekst("int".to_owned()))
    }

    fn stary_wpis(&mut self, id: &str) -> Wynik<Option<Map<String, Value>>> {
        let db = self.baza()?;
        let g = zablokuj(db.as_ref());
        let rows = zapytanie_conn(
            &g,
            "SELECT * FROM zadania WHERE id = ?",
            &[SqlValue::Text(id.to_owned())],
        )?;
        Ok(rows.into_iter().next())
    }

    /// Ostatnia wiadomość właściciela do agenta z doby przed `do_kiedy`, tak jak ją pokazuje obraz „teraz”.
    fn zlecenie_wlasciciela(&mut self, agent: &str, do_kiedy: Option<f64>) -> Wynik<Option<String>> {
        let Some(do_kiedy) = do_kiedy else { return Ok(None) };
        let db = self.baza()?;
        let g = zablokuj(db.as_ref());
        let rows = zapytanie_conn(
            &g,
            "SELECT substr(prompt, 1, 600) AS prompt, zlecil, start_at, koniec_at FROM zadania WHERE agent = ? \
             AND rodzaj IN ('panel', 'omp') AND start_at >= ? AND start_at < ? ORDER BY start_at DESC LIMIT 20",
            &[
                SqlValue::Text(agent.to_owned()),
                SqlValue::Real(do_kiedy - 86_400.0),
                SqlValue::Real(do_kiedy),
            ],
        )?;
        // Wstecz po wiadomościach automatów do zlecenia właściciela, dopóki praca szła bez przerwy: po przerwie
        // automat zaczyna własną pracę i jej opisem jest jego wiadomość.
        let mut nastepna_od = do_kiedy;
        for r in &rows {
            let start = r.get("start_at").and_then(Value::as_f64).unwrap_or(nastepna_od);
            let koniec = r.get("koniec_at").and_then(Value::as_f64).unwrap_or(nastepna_od);
            if nastepna_od - koniec > PRZERWA_W_PRACY_S {
                return Ok(None);
            }
            nastepna_od = start;
            let surowy = tekst_lub_pusty(r.get("prompt"));
            if crate::os_floty::automat(&surowy).is_some() {
                continue;
            }
            if tekst_lub_pusty(r.get("zlecil")) != "JARO" {
                return Ok(None);
            }
            let opis = opis_wiadomosci(&surowy);
            if !opis.is_empty() {
                return Ok(Some(opis));
            }
        }
        Ok(None)
    }

    fn otwarte_wpisy(&mut self, prefiks: &str) -> Wynik<Vec<Map<String, Value>>> {
        let db = self.baza()?;
        let g = zablokuj(db.as_ref());
        let wzor = format!("{prefiks}%");
        Ok(zapytanie_conn(
            &g,
            "SELECT * FROM zadania WHERE id LIKE ? AND stan IN ('w_toku', 'pytanie', 'czeka')",
            &[SqlValue::Text(wzor)],
        )?)
    }

    fn zapisz_wpis(&mut self, nowy: &WpisDanych, stary: Option<&Map<String, Value>>, stary_znany: bool) -> Wynik<bool> {
        let stary_wlasny = if stary_znany { None } else { self.stary_wpis(&nowy.id)? };
        let stary_ref = if stary_znany { stary } else { stary_wlasny.as_ref() };
        let mut w = Map::new();
        w.insert("id".to_owned(), Value::String(nowy.id.clone()));
        w.insert("rodzaj".to_owned(), Value::String(nowy.rodzaj.clone()));
        w.insert("agent".to_owned(), Value::String(nowy.agent.clone()));
        w.insert("zlecil".to_owned(), Value::String(nowy.zlecil.clone()));
        w.insert("kanal".to_owned(), Value::String(nowy.kanal.clone()));
        w.insert("tytul".to_owned(), Value::String(nowy.tytul.clone()));
        w.insert("prompt".to_owned(), Value::String(nowy.prompt.clone()));
        w.insert("stan".to_owned(), Value::String(nowy.stan.clone()));
        w.insert(
            "start_at".to_owned(),
            nowy.start_at.map(liczba_json).unwrap_or(Value::Null),
        );
        w.insert(
            "koniec_at".to_owned(),
            nowy.koniec_at.map(liczba_json).unwrap_or(Value::Null),
        );
        w.insert("wynik".to_owned(), Value::String(nowy.wynik.clone()));
        w.insert("wynik_pelny".to_owned(), Value::String(nowy.wynik_pelny.clone()));
        w.insert(
            "wywolania".to_owned(),
            nowy.wywolania.map(Value::from).unwrap_or(Value::Null),
        );
        w.insert("zasoby".to_owned(), Value::Array(nowy.zasoby.clone()));
        w.insert(
            "rodzic".to_owned(),
            nowy.rodzic.clone().map(Value::String).unwrap_or(Value::Null),
        );
        w.insert(
            "watek_id".to_owned(),
            nowy.watek_id.clone().map(Value::String).unwrap_or(Value::Null),
        );
        w.insert(
            "klucz".to_owned(),
            nowy.klucz.clone().map(Value::String).unwrap_or(Value::Null),
        );

        if let Some(stary) = stary_ref {
            for k in ["tytul", "prompt", "wynik", "wynik_pelny"] {
                let puste = w.get(k).and_then(Value::as_str).is_none_or(|s| s.is_empty());
                if puste && let Some(stare) = stary.get(k).filter(|v| prawdziwa(v)) {
                    w.insert(k.to_owned(), stare.clone());
                }
            }
            for k in ["start_at", "wywolania", "rodzic", "watek_id", "klucz"] {
                if w.get(k).is_none_or(|v| v.is_null())
                    && let Some(stare) = stary.get(k).filter(|v| !v.is_null())
                {
                    w.insert(k.to_owned(), stare.clone());
                }
            }
            let mut zasoby = lista_zasobow(stary.get("zasoby"));
            if let Some(Value::Array(nowe)) = w.get("zasoby") {
                zasoby.extend(nowe.iter().cloned());
            }
            let mut unikalne: Vec<Value> = Vec::new();
            for z in zasoby {
                if !unikalne.iter().any(|u| rowne_py(u, &z)) {
                    unikalne.push(z);
                }
            }
            w.insert(
                "zasoby".to_owned(),
                Value::String(dumps(&Value::Array(unikalne), false, false, None)),
            );
        } else {
            let lista = match w.get("zasoby") {
                Some(Value::Array(a)) => a.clone(),
                _ => Vec::new(),
            };
            w.insert(
                "zasoby".to_owned(),
                Value::String(dumps(&Value::Array(lista), false, false, None)),
            );
        }

        if let Some(stary) = stary_ref {
            let takie_same = KOLUMNY
                .iter()
                .all(|k| rowne_py(stary.get(*k).unwrap_or(&Value::Null), w.get(*k).unwrap_or(&Value::Null)));
            if takie_same {
                return Ok(false);
            }
        }

        let zmieniono_at = teraz_epoch();
        w.insert("zmieniono_at".to_owned(), liczba_json(zmieniono_at));
        let tytul = tekst_lub_pusty(w.get("tytul"));
        let prompt = tekst_lub_pusty(w.get("prompt"));
        let wynik = tekst_lub_pusty(w.get("wynik_pelny"));
        let szukaj = crate::os_floty::normuj(&[tytul.as_str(), prompt.as_str(), wynik.as_str()]);
        w.insert("szukaj".to_owned(), Value::String(szukaj));

        let db = self.baza()?;
        let parametry = parametry_wpisu(&w);
        {
            let g = zablokuj(db.as_ref());
            if g.is_autocommit() {
                g.execute_batch("BEGIN")?;
            }
            g.execute(SQL_INSERT, params_from_iter(parametry.iter()))?;
        }
        self.zapamietaj_zmiane(&nowy.id, w);
        Ok(true)
    }

    fn zapamietaj_zmiane(&mut self, id: &str, w: Map<String, Value>) {
        if let Some((_, stare)) = self.zmienione.iter_mut().find(|wpis| wpis.0.as_str() == id) {
            *stare = w;
        } else {
            self.zmienione.push((id.to_owned(), w));
        }
    }

    fn zbuduj_wpis(&self, raw: WpisDanych) -> WpisDanych {
        let prompt = tekst_utajniony(&raw.prompt, TEKST_MAKS);
        let wynik_pelny = tekst_utajniony(&raw.wynik, TEKST_MAKS);
        let tytul = if !raw.tytul.is_empty() {
            tytul_z(&utajnij_krok(&raw.tytul))
        } else {
            tytul_z(&prompt)
        };
        let agent = if raw.agent.is_empty() {
            "?".to_owned()
        } else {
            raw.agent
        };
        WpisDanych {
            id: raw.id,
            rodzaj: raw.rodzaj,
            agent,
            zlecil: raw.zlecil,
            kanal: raw.kanal,
            tytul,
            prompt,
            stan: raw.stan,
            start_at: raw.start_at,
            koniec_at: raw.koniec_at,
            wynik: skrot_wyniku(&wynik_pelny),
            wynik_pelny,
            wywolania: raw.wywolania,
            zasoby: raw.zasoby,
            rodzic: raw.rodzic,
            watek_id: raw.watek_id,
            klucz: raw.klucz,
        }
    }

    // ---- obieg

    fn runda(&mut self) -> Wynik<Option<Vec<Map<String, Value>>>> {
        let teraz = teraz_epoch();
        if teraz - self.runda_at < RUNDA_S {
            return Ok(None);
        }
        self.runda_at = teraz;
        let zmiany = match self.zbierz(Some(teraz)) {
            Ok(zmiany) => zmiany,
            Err(e) => {
                self.wycofaj();
                return Err(e);
            }
        };
        Ok(if zmiany.is_empty() { None } else { Some(zmiany) })
    }

    fn zbierz(&mut self, teraz: Option<f64>) -> Wynik<Vec<Map<String, Value>>> {
        let teraz = teraz.unwrap_or_else(teraz_epoch);
        self.zmienione.clear();
        self.runda_wersje.clear();
        let _ = self.baza()?;

        if !self.stan_zrodel.contains_key("t:") {
            let otwarte = self.otwarte_wpisy("t:")?;
            for stary in otwarte {
                if tekst_lub_pusty(stary.get("stan")) == "w_toku" {
                    let mut nowy = WpisDanych::z_wiersza(&stary);
                    nowy.zasoby = lista_zasobow(stary.get("zasoby"));
                    nowy.stan = "gotowe".to_owned();
                    nowy.koniec_at = Some(teraz);
                    self.zapisz_wpis(&nowy, Some(&stary), true)?;
                    let klucz_tg = format!("tg:{}", tekst_pythona(stary.get("id").unwrap_or(&Value::Null)));
                    let db = self.baza()?;
                    let g = zablokuj(db.as_ref());
                    if g.is_autocommit() {
                        g.execute_batch("BEGIN")?;
                    }
                    g.execute("DELETE FROM stan WHERE klucz = ?", params![klucz_tg])?;
                }
            }
            self.zatwierdz()?;
            self.stan_zrodel.insert("t:".to_owned(), StanZrodla::Flaga);
        }

        for nazwa in [
            "przebiegi",
            "karty",
            "rutyny_w_toku",
            "rutyny",
            "omp",
            "podagenci",
            "zasoby",
        ] {
            self.do_zatwierdzenia.clear();
            let wynik = match nazwa {
                "przebiegi" => self.przebiegi(teraz),
                "karty" => self.karty(teraz),
                "rutyny_w_toku" => self.rutyny_w_toku(teraz),
                "rutyny" => self.rutyny(teraz),
                "omp" => self.omp(teraz),
                "podagenci" => self.podagenci(teraz),
                "zasoby" => self.zasoby(teraz),
                _ => Ok(()),
            };
            match wynik {
                Ok(()) => match self.zatwierdz() {
                    Ok(()) => {
                        let zatwierdzone = std::mem::take(&mut self.do_zatwierdzenia);
                        for (klucz, wartosc) in zatwierdzone {
                            self.stan_zrodel.insert(klucz, wartosc);
                        }
                    }
                    Err(e) => {
                        self.wycofaj();
                        self.zaloguj_blad(nazwa, &e);
                    }
                },
                Err(e) => {
                    self.wycofaj();
                    self.zaloguj_blad(nazwa, &e);
                }
            }
        }
        self.runda_wersje.clear();
        let mut zmienione = std::mem::take(&mut self.zmienione);
        zmienione.sort_by(|a, b| {
            let ka = klucz_sortowania(&a.1);
            let kb = klucz_sortowania(&b.1);
            kb.partial_cmp(&ka).unwrap_or(std::cmp::Ordering::Equal)
        });
        zmienione.truncate(ZDARZENIE_MAKS);
        Ok(zmienione.into_iter().map(|(_, w)| skrot_z_wpisu(&w)).collect())
    }

    fn zatwierdz(&mut self) -> Wynik<()> {
        if let Some(db) = &self.db {
            let g = zablokuj(db.as_ref());
            if !g.is_autocommit() {
                g.execute_batch("COMMIT")?;
            }
        }
        Ok(())
    }

    fn wycofaj(&mut self) {
        if let Some(db) = &self.db {
            let g = zablokuj(db.as_ref());
            if !g.is_autocommit() {
                let _ = g.execute_batch("ROLLBACK");
            }
        }
    }

    fn zaloguj_blad(&self, nazwa: &str, blad: &BladZ) {
        log_hq!("jarvo-hq: oś floty {nazwa}: {}", blad.nazwa());
    }

    // ---- przebiegi panelu

    fn przebiegi(&mut self, teraz: f64) -> Wynik<()> {
        let sciezka = self.rozmowy_db.clone();
        let (wersja, conn) = self.zrodlo_db(&sciezka);
        let Some(conn) = conn else {
            self.do_zatwierdzenia
                .push(("przebiegi".to_owned(), StanZrodla::Wersja(None)));
            return Ok(());
        };
        if matches!(
            self.stan_zrodel.get("przebiegi"),
            Some(StanZrodla::Wersja(v)) if *v == wersja
        ) {
            return Ok(());
        }
        let znak = self.float_z_znaku("przebiegi", "0")?;
        let otwarte_wpisy = self.otwarte_wpisy("p:")?;
        let otwarte: Vec<String> = otwarte_wpisy
            .iter()
            .map(|w| tekst_lub_pusty(w.get("id")).chars().skip(2).collect::<String>())
            .collect();
        let sql = "SELECT p.*, w.tekst AS wpis_tekst, w.dane AS wpis_dane, c.sesja_id AS sesja_czlonka \
                   FROM przebiegi p LEFT JOIN wpisy w ON w.id = p.wpis_id \
                   LEFT JOIN czlonkowie c ON c.watek_id = p.watek_id AND c.agent = p.agent AND c.rola = p.rola \
                   WHERE ";
        let mut wiersze: Map<String, Value> = Map::new();
        let ostatni: i64 =
            zablokuj(conn.as_ref()).query_row("SELECT COALESCE(MAX(rowid), 0) FROM przebiegi", [], |r| r.get(0))?;
        // Od drugiego odczytu bazę czyta się tylko od tego miejsca, bo kolumna czasu nie ma indeksu, a wiersze są duże. Przy
        // pustej albo podmienionej bazie zapas schodzi poniżej zera i czyta się całość.
        let poprzedni = match self.stan_zrodel.get("przebiegi_rowid") {
            Some(StanZrodla::Wiersz(n)) => *n,
            _ => 0,
        };
        let od_wiersza = poprzedni.min(ostatni) - ZAKLADKA_WIERSZY;
        for row in zapytanie_arc(
            &conn,
            &format!("{sql}p.rowid > ? AND p.utworzony_at > ? ORDER BY p.utworzony_at"),
            &[SqlValue::Integer(od_wiersza), SqlValue::Real(znak - ZAKLADKA_S)],
        )? {
            let id = tekst_lub_pusty(row.get("id"));
            wiersze.insert(id, Value::Object(row));
        }
        for kawalek in otwarte.chunks(500) {
            let q = vec!["?"; kawalek.len()].join(",");
            let args: Vec<SqlValue> = kawalek.iter().map(|s| SqlValue::Text(s.clone())).collect();
            for row in zapytanie_arc(&conn, &format!("{sql}p.id IN ({q})"), &args)? {
                let id = tekst_lub_pusty(row.get("id"));
                wiersze.insert(id, Value::Object(row));
            }
        }
        // przebieg usunięty na stałe razem z rozmową nie dostanie już stanu końcowego
        for (id, stary) in otwarte.iter().zip(&otwarte_wpisy) {
            if !wiersze.contains_key(id) {
                let mut nowy = WpisDanych::z_wiersza(stary);
                nowy.zasoby = lista_zasobow(stary.get("zasoby"));
                nowy.stan = stan_przebiegu("zatrzymane").to_owned();
                nowy.koniec_at = Some(teraz);
                self.zapisz_wpis(&nowy, Some(stary), true)?;
            }
        }
        let mut cele: Vec<String> = Vec::new();
        let mut widziane_cele: HashSet<String> = HashSet::new();
        for value in wiersze.values() {
            let Some(r) = value.as_object() else {
                continue;
            };
            if let Some(v) = r.get("dopisany_do")
                && prawdziwa(v)
            {
                let klucz = tekst_pythona(v);
                if !wiersze.contains_key(&klucz) && widziane_cele.insert(klucz.clone()) {
                    cele.push(klucz);
                }
            }
        }
        let mut stany_celow: HashMap<String, String> = HashMap::new();
        if !cele.is_empty() {
            let q = vec!["?"; cele.len()].join(",");
            let args: Vec<SqlValue> = cele.iter().map(|s| SqlValue::Text(s.clone())).collect();
            for row in zapytanie_arc(
                &conn,
                &format!("SELECT id, stan FROM przebiegi WHERE id IN ({q})"),
                &args,
            )? {
                stany_celow.insert(tekst_lub_pusty(row.get("id")), tekst_lub_pusty(row.get("stan")));
            }
        }
        for value in wiersze.values() {
            if let Some(r) = value.as_object() {
                stany_celow.insert(tekst_lub_pusty(r.get("id")), tekst_lub_pusty(r.get("stan")));
            }
        }
        let mut przekazy_set: BTreeSet<String> = BTreeSet::new();
        for value in wiersze.values() {
            if let Some(r) = value.as_object()
                && let Some(v) = r.get("przekaz_z")
                && prawdziwa(v)
            {
                przekazy_set.insert(tekst_pythona(v));
            }
        }
        let przekazy: Vec<String> = przekazy_set.into_iter().collect();
        let mut agenci_przekazu: HashMap<String, String> = HashMap::new();
        if !przekazy.is_empty() {
            let q = vec!["?"; przekazy.len()].join(",");
            let args: Vec<SqlValue> = przekazy.iter().map(|s| SqlValue::Text(s.clone())).collect();
            for row in zapytanie_arc(
                &conn,
                &format!("SELECT id, agent FROM przebiegi WHERE id IN ({q})"),
                &args,
            )? {
                agenci_przekazu.insert(tekst_lub_pusty(row.get("id")), tekst_lub_pusty(row.get("agent")));
            }
        }

        let tury_omp = tury_omp(&conn)?;
        self.tematy = tury_omp
            .iter()
            .filter(|(_, t)| !t.temat.is_empty())
            .map(|(a, t)| (a.trim_start_matches("s:").to_owned(), opis_wiadomosci(&t.temat)))
            .collect();
        for t in tury_omp.values() {
            if wiersze.contains_key(&t.ostatnia) {
                continue;
            }
            for row in zapytanie_arc(&conn, &format!("{sql}p.id = ?"), &[SqlValue::Text(t.ostatnia.clone())])? {
                wiersze.insert(t.ostatnia.clone(), Value::Object(row));
            }
        }
        let mut wpisy_omp: Option<Arc<Vec<(String, Wpis)>>> = None;
        let mut nowy_znak = znak;
        for value in wiersze.values() {
            let Some(r) = value.as_object() else {
                continue;
            };
            let utworzony = float_lub_zero(r.get("utworzony_at"))?;
            if utworzony > nowy_znak {
                nowy_znak = utworzony;
            }
            let lancuch = tekst_lub_pusty(r.get("lancuch_id"));
            let zrodlo = tekst_lub_pusty(r.get("zrodlo"));
            if lancuch.starts_with("tura:") && zrodlo == "system" && !r.get("wpis_id").is_some_and(prawdziwa) {
                continue;
            }
            if czy_czat(r.get("payload"))
                || czy_czat(r.get("wpis_dane"))
                || proba::watek(&tekst_lub_pusty(r.get("watek_id")))
            {
                continue;
            }
            let id_ = format!("p:{}", tekst_pythona(r.get("id").unwrap_or(&Value::Null)));
            let stary = self.stary_wpis(&id_)?;
            if let Some(stare) = &stary
                && czy_koncowy_stan(&tekst_lub_pusty(stare.get("stan")))
            {
                // ostatnia wiadomość dopisana do trwającej tury sesji omp wraca na oś jako praca w toku
                let trwa = tury_omp
                    .get(&tekst_lub_pusty(r.get("agent")))
                    .is_some_and(|t| t.ostatnia == tekst_lub_pusty(r.get("id")));
                if !trwa {
                    continue;
                }
            }
            let mut stan_p = tekst_lub_pusty(r.get("stan"));
            if stan_p == "wlaczony"
                && let Some(v) = r.get("dopisany_do")
                && prawdziwa(v)
            {
                let klucz = tekst_pythona(v);
                stan_p = stany_celow.get(&klucz).cloned().unwrap_or_else(|| "gotowe".to_owned());
            }
            let mut stan = stan_przebiegu(&stan_p);
            let mut agent = tekst_lub_pusty(r.get("agent"));
            let omp = r.get("zaplecze").and_then(Value::as_str) == Some("omp") || agent.starts_with("s:");
            let tura = tury_omp.get(&agent);
            let mut koniec_w_turze = None;
            if let Some(t) = tura {
                (stan, koniec_w_turze) = t.stan(&tekst_lub_pusty(r.get("id")), utworzony, &stan_p, stan);
            } else if omp && stan_p == "wlaczony" && stary.is_some() {
                // tura skończyła się teraz, a nie w chwili, gdy doszła do niej ta wiadomość
                koniec_w_turze = Some(teraz);
            }
            if let Some(reszta) = agent.strip_prefix("s:") {
                agent = reszta.to_owned();
            }
            let payload_parsed = json_z(r.get("payload").unwrap_or(&Value::Null), Value::Object(Map::new()));
            let payload = if prawdziwa(&payload_parsed) {
                payload_parsed
            } else {
                Value::Object(Map::new())
            };
            let prosba = match &payload {
                Value::Object(m) => m.get("prosba").cloned().unwrap_or(Value::Null),
                _ => Value::Null,
            };
            let wpis_tekst = match slowa_wlasciciela(r.get("wpis_dane")) {
                Some(slowa) => Value::String(slowa),
                None => r.get("wpis_tekst").cloned().unwrap_or(Value::Null),
            };
            let prompt_val = if prawdziwa(&wpis_tekst) {
                wpis_tekst
            } else if prawdziwa(&prosba) {
                prosba
            } else {
                Value::String(String::new())
            };
            let prompt = tekst_pythona(&prompt_val);
            let koncowy = czy_koncowy_stan(stan);
            let koniec = if koncowy {
                let puste = Value::Null;
                let a = r.get("zakonczony_at").unwrap_or(&puste);
                let b = r.get("ostatnie_zdarzenie_at").unwrap_or(&puste);
                let c = r.get("utworzony_at").unwrap_or(&puste);
                let v = pierwsza_prawdziwa([a, b, c]);
                if koniec_w_turze.is_some() {
                    koniec_w_turze
                } else if v.is_null() {
                    None
                } else {
                    Some(float_z_wartosci(v)?)
                }
            } else {
                None
            };
            let wynik = if koncowy {
                if omp && wpisy_omp.is_none() {
                    wpisy_omp = Some(self.wpisy_omp());
                }
                let wpisy_slice: &[(String, Wpis)] = wpisy_omp.as_deref().map(|v| v.as_slice()).unwrap_or(&[]);
                self.wynik_przebiegu(r, &agent, omp, wpisy_slice, teraz)?
            } else {
                String::new()
            };
            let kroki = json_z(r.get("kroki").unwrap_or(&Value::Null), Value::Null);
            let wywolania = match &kroki {
                Value::Array(lista) => Some(
                    lista
                        .iter()
                        .filter(|k| k.as_object().is_some_and(|m| m.get("narzedzie").is_some_and(prawdziwa)))
                        .count() as i64,
                ),
                _ => None,
            };
            let mut zlecil = match zrodlo.as_str() {
                "wlasciciel" | "decyzja" | "nadzor" => "JARO".to_owned(),
                _ => agent.clone(),
            };
            if zlecil == "JARO"
                && let Some(nadawca) = crate::os_floty::nadawca(&prompt)
            {
                zlecil = nadawca.to_owned();
            }
            if zrodlo == "przekaz"
                && let Some(v) = r.get("przekaz_z")
                && prawdziwa(v)
            {
                let klucz = tekst_pythona(v);
                let z = match agenci_przekazu.get(&klucz) {
                    Some(v) if !v.is_empty() => v.clone(),
                    _ => agent.clone(),
                };
                zlecil = match z.strip_prefix("s:") {
                    Some(reszta) => reszta.to_owned(),
                    None => z,
                };
            }
            let rodzic_val = match r.get("dopisany_do") {
                Some(v) if prawdziwa(v) => Some(v),
                _ => match r.get("przekaz_z") {
                    Some(v) if prawdziwa(v) => Some(v),
                    _ => None,
                },
            };
            let rodzic = rodzic_val.map(|v| format!("p:{}", tekst_pythona(v)));
            let watek_id = opcjonalny_tekst(r.get("watek_id"));
            let klucz = if omp {
                None
            } else {
                let sesja = match r.get("sesja_id") {
                    Some(v) if prawdziwa(v) => Some(v),
                    _ => match r.get("sesja_czlonka") {
                        Some(v) if prawdziwa(v) => Some(v),
                        _ => None,
                    },
                };
                sesja.map(|v| format!("sesja:{}", tekst_pythona(v)))
            };
            let start_at = liczba_opcjonalna(r.get("utworzony_at"))?;
            let nowy = self.zbuduj_wpis(WpisDanych {
                id: id_.clone(),
                rodzaj: "panel".to_owned(),
                agent,
                zlecil,
                kanal: "panel".to_owned(),
                tytul: String::new(),
                prompt,
                stan: stan.to_owned(),
                start_at,
                koniec_at: koniec,
                wynik,
                wywolania,
                zasoby: Vec::new(),
                rodzic,
                watek_id,
                klucz,
                ..Default::default()
            });
            self.zapisz_wpis(&nowy, stary.as_ref(), true)?;
        }
        if nowy_znak != znak {
            self.ustaw_znak("przebiegi", &repr_float(nowy_znak))?;
        }
        self.do_zatwierdzenia
            .push(("przebiegi".to_owned(), StanZrodla::Wersja(wersja)));
        // razem z wersją, dopiero po zatwierdzeniu: po wycofanej rundzie następna czyta te same wiersze
        self.do_zatwierdzenia
            .push(("przebiegi_rowid".to_owned(), StanZrodla::Wiersz(ostatni)));
        Ok(())
    }

    fn wynik_przebiegu(
        &self,
        r: &Map<String, Value>,
        agent: &str,
        omp: bool,
        wpisy_omp: &[(String, Wpis)],
        teraz: f64,
    ) -> Wynik<String> {
        let blad = json_z(r.get("blad").unwrap_or(&Value::Null), Value::Null);
        if let Value::Object(m) = &blad {
            let komunikat = m.get("komunikat");
            let szczegoly = m.get("szczegoly");
            if komunikat.is_some_and(prawdziwa) || szczegoly.is_some_and(prawdziwa) {
                let tekst = format!("{} {}", tekst_lub_pusty(komunikat), tekst_lub_pusty(szczegoly));
                return Ok(system::py_strip(&tekst).to_owned());
            }
        }
        if omp {
            let w = wpisy_omp
                .iter()
                .find(|wpis| wpis.0.as_str() == agent)
                .map(|wpis| &wpis.1);
            if let Some(w) = w
                && let Some(skrzynka) = w.skrzynka.as_ref()
            {
                let id_tury = tekst_pythona(r.get("id").unwrap_or(&Value::Null));
                for gdzie in ["zrobione", "bledy"] {
                    let plik = skrzynka.join(gdzie).join(format!("panel-{id_tury}.json"));
                    if let Some(d) = czytaj_json(&plik)
                        && !d.is_empty()
                    {
                        let wynik = if d.get("odpowiedz").is_some_and(prawdziwa) {
                            d.get("odpowiedz")
                        } else if d.get("blad").is_some_and(prawdziwa) {
                            d.get("blad")
                        } else {
                            None
                        };
                        return Ok(tekst_lub_pusty(wynik));
                    }
                }
            }
            return Ok(String::new());
        }
        let zero = Value::from(0);
        let puste = Value::Null;
        let a = r.get("zakonczony_at").unwrap_or(&puste);
        let b = r.get("ostatnie_zdarzenie_at").unwrap_or(&puste);
        let v = if prawdziwa(a) {
            a
        } else if prawdziwa(b) {
            b
        } else {
            &zero
        };
        let koniec = float_z_wartosci(v)?;
        if !r.get("sesja_id").is_some_and(prawdziwa)
            || !r.get("user_msg_id").is_some_and(prawdziwa)
            || teraz - koniec > WYNIK_WSTECZ_S
        {
            return Ok(String::new());
        }
        let sesja = tekst_pythona(r.get("sesja_id").unwrap_or(&Value::Null));
        let po_id = int_z_wartosci(r.get("user_msg_id").unwrap_or(&Value::Null))?;
        let wynik =
            crate::czytnik::odpowiedz_tury(&self.dane, agent, std::slice::from_ref(&sesja), po_id).unwrap_or_default();
        Ok(wynik)
    }

    // ---- karty kanbana

    fn karty(&mut self, _teraz: f64) -> Wynik<()> {
        let sciezka = self.kanban_db.clone();
        let (vk, conn) = self.zrodlo_db(&sciezka);
        let Some(conn) = conn else {
            self.do_zatwierdzenia
                .push(("karty".to_owned(), StanZrodla::Karty(None)));
            return Ok(());
        };
        let pop_karty = match self.stan_zrodel.get("karty") {
            Some(StanZrodla::Karty(Some((pop_vk, pop_vr, pop_otwarte)))) => {
                Some(((*pop_vk).clone(), (*pop_vr).clone(), *pop_otwarte))
            }
            _ => None,
        };
        if let Some((pop_vk, pop_vr, pop_otwarte)) = pop_karty
            && pop_vk == vk
        {
            if !pop_otwarte {
                return Ok(());
            }
            let rozmowy = self.rozmowy_db.clone();
            let (vr_spr, _) = self.zrodlo_db(&rozmowy);
            if vr_spr == pop_vr {
                return Ok(());
            }
        }
        let znak = self.int_z_znaku("karty_zdarzenie", "0")?;
        let maks: i64 = {
            let g = zablokuj(conn.as_ref());
            g.query_row("SELECT COALESCE(MAX(id), 0) FROM task_events", [], |row| row.get(0))?
        };
        let ids: Vec<String> = if znak <= 0 || maks < znak {
            zapytanie_arc(&conn, "SELECT id FROM tasks", &[])?
                .into_iter()
                .map(|r| tekst_lub_pusty(r.get("id")))
                .collect()
        } else {
            let mut ids: Vec<String> = zapytanie_arc(
                &conn,
                "SELECT DISTINCT task_id FROM task_events WHERE id > ?",
                &[SqlValue::Integer(znak)],
            )?
            .into_iter()
            .map(|r| tekst_lub_pusty(r.get("task_id")))
            .collect();
            let mut widziane: HashSet<String> = ids.iter().cloned().collect();
            for w in self.otwarte_wpisy("k:")? {
                let id = tekst_lub_pusty(w.get("id"));
                let skrot: String = id.chars().skip(2).collect();
                if widziane.insert(skrot.clone()) {
                    ids.push(skrot);
                }
            }
            ids
        };

        let mut karty: Vec<KartaZadania> = Vec::new();
        for kawalek in ids.chunks(500) {
            let q = vec!["?"; kawalek.len()].join(",");
            let args: Vec<SqlValue> = kawalek.iter().map(|s| SqlValue::Text(s.clone())).collect();
            let (rodzice_rows, biegi_rows, ostatnie_rows, zadania_rows) = {
                let g = zablokuj(conn.as_ref());
                let rodzice = zapytanie_conn(
                    &g,
                    &format!("SELECT child_id, parent_id FROM task_links WHERE child_id IN ({q})"),
                    &args,
                )?;
                let biegi = zapytanie_conn(
                    &g,
                    &format!(
                        "SELECT task_id, outcome, summary, error, ended_at FROM task_runs \
                         WHERE task_id IN ({q}) ORDER BY id"
                    ),
                    &args,
                )?;
                let ostatnie = zapytanie_conn(
                    &g,
                    &format!(
                        "SELECT task_id, MAX(created_at) AS maks FROM task_events \
                         WHERE task_id IN ({q}) GROUP BY task_id"
                    ),
                    &args,
                )?;
                let zadania = zapytanie_conn(&g, &format!("SELECT * FROM tasks WHERE id IN ({q})"), &args)?;
                (rodzice, biegi, ostatnie, zadania)
            };
            let mut rodzice: HashMap<String, Value> = HashMap::new();
            for r in rodzice_rows {
                rodzice.insert(
                    tekst_lub_pusty(r.get("child_id")),
                    r.get("parent_id").cloned().unwrap_or(Value::Null),
                );
            }
            let mut biegi: HashMap<String, Bieg> = HashMap::new();
            for r in biegi_rows {
                let task_id = tekst_lub_pusty(r.get("task_id"));
                let b = biegi.entry(task_id).or_default();
                let outcome = r.get("outcome").cloned().unwrap_or(Value::Null);
                if prawdziwa(&outcome) {
                    b.outcome = outcome;
                }
                let ended = r.get("ended_at").cloned().unwrap_or(Value::Null);
                if prawdziwa(&ended) {
                    b.ended_at = ended;
                }
                let summary = r.get("summary").cloned().unwrap_or(Value::Null);
                if prawdziwa(&summary) {
                    b.summary = summary;
                }
                let error = r.get("error").cloned().unwrap_or(Value::Null);
                if prawdziwa(&error) {
                    b.error = error;
                }
            }
            let mut ostatnie: HashMap<String, Value> = HashMap::new();
            for r in ostatnie_rows {
                ostatnie.insert(
                    tekst_lub_pusty(r.get("task_id")),
                    r.get("maks").cloned().unwrap_or(Value::Null),
                );
            }
            for r in zadania_rows {
                if proba::sesja(&tekst_lub_pusty(r.get("session_id"))) {
                    continue;
                }
                let id = tekst_lub_pusty(r.get("id"));
                let rodzic = rodzice.get(&id).cloned();
                let bieg = biegi.get(&id).cloned().unwrap_or_default();
                let ostat = ostatnie.get(&id).cloned();
                karty.push((r, rodzic, bieg, ostat));
            }
        }
        let powiazania = {
            let do_powiazan: Vec<&Map<String, Value>> = karty.iter().map(|wpis| &wpis.0).collect();
            self.karty_z_rozmow(&do_powiazan)?
        };
        for (t, rodzic, bieg, ostatnie) in &karty {
            let status = tekst_lub_pusty(t.get("status"));
            let stan = match status.as_str() {
                "running" | "review" => "w_toku",
                // karta odłożona albo jeszcze nieprzydzielona: nikt nad nią nie pracuje
                "triage" | "todo" | "ready" | "scheduled" => "czeka",
                "blocked" => "pytanie",
                "done" => "gotowe",
                "failed" => "blad",
                _ => {
                    if status == "archived" {
                        if t.get("completed_at").is_some_and(prawdziwa) {
                            "gotowe"
                        } else if bieg.outcome.as_str().is_some_and(|s| BLEDY_KARTY.contains(&s)) {
                            "blad"
                        } else {
                            "przerwane"
                        }
                    } else {
                        "w_toku"
                    }
                }
            };
            let koniec = if czy_koncowy_stan(stan) {
                let puste = Value::Null;
                let a = t.get("completed_at").unwrap_or(&puste);
                let b = &bieg.ended_at;
                let c = ostatnie.as_ref().unwrap_or(&puste);
                let v = pierwsza_prawdziwa([a, b, c]);
                if v.is_null() { None } else { Some(float_z_wartosci(v)?) }
            } else {
                None
            };
            let mut wynik_val = Value::String(String::new());
            if prawdziwa(&bieg.summary) {
                wynik_val = bieg.summary.clone();
            } else if let Some(v) = t.get("result")
                && prawdziwa(v)
            {
                wynik_val = v.clone();
            }
            if stan == "blad" && !prawdziwa(&wynik_val) {
                wynik_val = Value::String(String::new());
                if prawdziwa(&bieg.error) {
                    wynik_val = bieg.error.clone();
                } else if let Some(v) = t.get("last_failure_error")
                    && prawdziwa(v)
                {
                    wynik_val = v.clone();
                }
            }
            let wynik = tekst_lub_pusty(Some(&wynik_val));
            // świeżo skończone zadanie; starsze filmy dostają lżejszą wersję przy otwarciu
            if stan == "gotowe" && koniec.is_some_and(|k| teraz_epoch() - k < 3600.0) {
                crate::lekka::z_odpowiedzi(&self.dane, &wynik);
                let id = SqlValue::Text(tekst_lub_pusty(t.get("id")));
                let zalaczniki = zapytanie_arc(
                    &conn,
                    "SELECT stored_path FROM task_attachments WHERE task_id = ?",
                    &[id],
                );
                for z in zalaczniki.unwrap_or_default() {
                    crate::lekka::z_odpowiedzi(&self.dane, &format!("MEDIA:{}", tekst_lub_pusty(z.get("stored_path"))));
                }
            }
            let tworca = system::py_strip(&tekst_lub_pusty(t.get("created_by"))).to_owned();
            let zlecil = match tworca.to_lowercase().as_str() {
                "" | "user" | "dashboard" | "cli" => "JARO".to_owned(),
                "operator" => "Operator".to_owned(),
                _ => tworca.clone(),
            };
            let id_karty = tekst_pythona(t.get("id").unwrap_or(&Value::Null));
            let (watek, z_przebiegu) = powiazania.get(&id_karty).cloned().unwrap_or((None, None));
            let tytul = tekst_lub_pusty(t.get("title"));
            let mut czesci: Vec<String> = Vec::new();
            if let Some(v) = t.get("title")
                && prawdziwa(v)
            {
                czesci.push(tekst_pythona(v));
            }
            if let Some(v) = t.get("body")
                && prawdziwa(v)
            {
                czesci.push(tekst_pythona(v));
            }
            let prompt = czesci.join("\n\n");
            let rodzic_str = match rodzic.as_ref() {
                Some(v) if prawdziwa(v) => Some(format!("k:{}", tekst_pythona(v))),
                _ => match z_przebiegu.as_ref() {
                    Some(z) if !z.is_empty() => Some(format!("p:{z}")),
                    _ => None,
                },
            };
            let start_at = liczba_opcjonalna(t.get("created_at"))?;
            let agent = tekst_lub_pusty(t.get("assignee"));
            let nowy = self.zbuduj_wpis(WpisDanych {
                id: format!("k:{id_karty}"),
                rodzaj: "karta".to_owned(),
                agent,
                zlecil,
                kanal: "lista".to_owned(),
                tytul,
                prompt,
                stan: stan.to_owned(),
                start_at,
                koniec_at: koniec,
                wynik,
                wywolania: None,
                zasoby: Vec::new(),
                rodzic: rodzic_str,
                watek_id: watek,
                klucz: Some(format!("karta:{id_karty}")),
                ..Default::default()
            });
            self.zapisz_wpis(&nowy, None, false)?;
        }
        if maks != znak {
            self.ustaw_znak("karty_zdarzenie", &maks.to_string())?;
        }
        let rozmowy = self.rozmowy_db.clone();
        let (vr_po, _) = self.zrodlo_db(&rozmowy);
        let otwarte = self.otwarte_wpisy("k:")?;
        self.do_zatwierdzenia.push((
            "karty".to_owned(),
            StanZrodla::Karty(Some((vk, vr_po, !otwarte.is_empty()))),
        ));
        Ok(())
    }

    fn karty_z_rozmow(&mut self, karty: &[&Map<String, Value>]) -> Wynik<PowiazaniaKart> {
        if karty.is_empty() {
            return Ok(HashMap::new());
        }
        let sciezka = self.rozmowy_db.clone();
        let (_vr, conn) = self.zrodlo_db(&sciezka);
        let Some(conn) = conn else {
            return Ok(HashMap::new());
        };
        let g = zablokuj(conn.as_ref());
        let mut out: PowiazaniaKart = HashMap::new();
        for t in karty {
            let task_id = tekst_pythona(t.get("id").unwrap_or(&Value::Null));
            let r = zapytanie_conn(
                &g,
                "SELECT watek_id FROM karty WHERE task_id = ?",
                &[SqlValue::Text(task_id.clone())],
            )?
            .into_iter()
            .next();
            let r_watek = r
                .and_then(|row| row.get("watek_id").cloned())
                .and_then(|v| opcjonalny_tekst(Some(&v)));
            let p = match t.get("session_id") {
                Some(v) if prawdziwa(v) => {
                    let sesja = tekst_pythona(v);
                    let created = float_lub_zero(t.get("created_at"))? + 1.0;
                    zapytanie_conn(
                        &g,
                        "SELECT id, watek_id FROM przebiegi WHERE sesja_id = ? AND utworzony_at <= ? \
                         ORDER BY utworzony_at DESC LIMIT 1",
                        &[SqlValue::Text(sesja), SqlValue::Real(created)],
                    )?
                    .into_iter()
                    .next()
                }
                _ => None,
            };
            let p_watek = p
                .as_ref()
                .and_then(|row| row.get("watek_id").cloned())
                .and_then(|v| opcjonalny_tekst(Some(&v)));
            let p_id = p
                .as_ref()
                .and_then(|row| row.get("id").cloned())
                .and_then(|v| opcjonalny_tekst(Some(&v)));
            let watek = if r_watek.as_deref().is_some_and(|s| !s.is_empty()) {
                r_watek
            } else {
                p_watek
            };
            out.insert(task_id, (watek, p_id));
        }
        Ok(out)
    }

    // ---- rutyny

    /// Rutyny, które trwają dłużej niż `RUTYNA_W_TOKU_S` (`w:<wykonanie>`). Wpis zamyka raport (`rutyny`), a gdy
    /// raportu nie ma, stan wykonania z księgi harmonogramu.
    fn rutyny_w_toku(&mut self, teraz: f64) -> Wynik<()> {
        let mut otwarte: HashMap<String, Map<String, Value>> = self
            .otwarte_wpisy("w:")?
            .into_iter()
            .map(|w| (tekst_lub_pusty(w.get("id")), w))
            .collect();
        let Ok(profile) = fs::read_dir(self.dane.join("profiles")) else {
            return Ok(());
        };
        for profil in profile.filter_map(Result::ok) {
            let kat = profil.path();
            let agent = profil.file_name().to_string_lossy().into_owned();
            let (_, Some(conn)) = self.zrodlo_db(&przypomnienia::plik_wykonan(&kat)) else {
                continue;
            };
            let dlugie: Vec<_> = przypomnienia::trwajace(&zablokuj(conn.as_ref()))?
                .into_iter()
                .filter(|w| w.start.is_some_and(|s| teraz - s >= RUTYNA_W_TOKU_S))
                .collect();
            if !dlugie.is_empty() {
                let zadania = przypomnienia::zadania(&kat);
                for w in dlugie {
                    let id = format!("w:{}", w.id);
                    if otwarte.remove(&id).is_some() {
                        continue;
                    }
                    let zadanie = zadania.get(&w.zadanie).cloned().unwrap_or_default();
                    let nowy = self.zbuduj_wpis(WpisDanych {
                        id,
                        rodzaj: "rutyna".to_owned(),
                        agent: agent.clone(),
                        zlecil: "rutyna".to_owned(),
                        kanal: "cron".to_owned(),
                        tytul: if zadanie.nazwa.is_empty() {
                            w.zadanie.clone()
                        } else {
                            zadanie.nazwa
                        },
                        prompt: zadanie.prompt,
                        stan: "w_toku".to_owned(),
                        start_at: w.start,
                        klucz: Some(klucz_rutyny(&agent, &w.zadanie)),
                        ..Default::default()
                    });
                    self.zapisz_wpis(&nowy, None, false)?;
                }
            }
            for (id, stary) in otwarte.iter().filter(|(_, w)| tekst_lub_pusty(w.get("agent")) == agent) {
                let wykonanie = przypomnienia::wykonanie(&zablokuj(conn.as_ref()), &id[2..])?;
                let (stan, koniec) = match &wykonanie {
                    Some(w) if w.stan == "claimed" || w.stan == "running" => continue,
                    // raport trafia do archiwum chwilę po końcu pracy i to on zamyka wpis
                    Some(w) if w.koniec.is_some_and(|k| teraz - k < przypomnienia::ZAPIS_S) => continue,
                    Some(w) => (
                        match w.stan.as_str() {
                            "completed" => "gotowe",
                            "cancelled" => "przerwane",
                            _ => "blad",
                        },
                        w.koniec,
                    ),
                    None => ("przerwane", None),
                };
                let mut nowy = WpisDanych::z_wiersza(stary);
                nowy.stan = stan.to_owned();
                nowy.koniec_at = koniec.or(Some(teraz));
                self.zapisz_wpis(&nowy, Some(stary), true)?;
            }
        }
        Ok(())
    }

    /// Wpis `w:` tej rutyny, który czeka na raport z chwili `ts`.
    fn w_toku_do_raportu(&mut self, klucz: &str, ts: Option<f64>) -> Wynik<Option<Map<String, Value>>> {
        let db = self.baza()?;
        let g = zablokuj(db.as_ref());
        let wiersze = zapytanie_conn(
            &g,
            "SELECT * FROM zadania WHERE klucz = ? AND id LIKE 'w:%' AND wynik = '' AND start_at <= ? \
             ORDER BY start_at DESC LIMIT 1",
            &[
                SqlValue::Text(klucz.to_owned()),
                ts.map_or(SqlValue::Null, SqlValue::Real),
            ],
        )?;
        Ok(wiersze.into_iter().next())
    }

    fn rutyny(&mut self, _teraz: f64) -> Wynik<()> {
        let sciezka = self.raporty_db.clone();
        let (vr, conn) = self.zrodlo_db(&sciezka);
        let Some(conn) = conn else {
            self.do_zatwierdzenia
                .push(("rutyny".to_owned(), StanZrodla::Wersja(None)));
            return Ok(());
        };
        if matches!(
            self.stan_zrodel.get("rutyny"),
            Some(StanZrodla::Wersja(v)) if *v == vr
        ) {
            return Ok(());
        }
        let znak = self.int_z_znaku("rutyny_rowid", "0")?;
        let mut nowy_znak = znak;
        let wiersze = zapytanie_arc(
            &conn,
            &format!(
                "SELECT rowid, * FROM raporty WHERE rowid > ? AND {} ORDER BY rowid",
                crate::raporty::BEZ_PRAC
            ),
            &[SqlValue::Integer(znak)],
        )?;
        for r in wiersze {
            let rowid = int_z_wartosci(r.get("rowid").unwrap_or(&Value::Null))?;
            if rowid > nowy_znak {
                nowy_znak = rowid;
            }
            let nazwa = tekst_lub_pusty(r.get("nazwa"));
            let rodzaj = tekst_lub_pusty(r.get("rodzaj"));
            let tytul = if !nazwa.is_empty() { nazwa } else { rodzaj };
            let stan = if r.get("blad").is_some_and(prawdziwa) {
                "blad"
            } else {
                "gotowe"
            };
            let ts = liczba_opcjonalna(r.get("ts"))?;
            let wynik = tekst_lub_pusty(r.get("tekst"));
            let agent = tekst_lub_pusty(r.get("profil"));
            let w_toku = self.w_toku_do_raportu(&klucz_rutyny(&agent, &tekst_lub_pusty(r.get("rodzaj"))), ts)?;
            let id = match &w_toku {
                Some(w) => tekst_lub_pusty(w.get("id")),
                None => format!("r:{}", tekst_pythona(r.get("id").unwrap_or(&Value::Null))),
            };
            let nowy = self.zbuduj_wpis(WpisDanych {
                id,
                rodzaj: "rutyna".to_owned(),
                agent,
                zlecil: "rutyna".to_owned(),
                kanal: "cron".to_owned(),
                tytul,
                prompt: String::new(),
                stan: stan.to_owned(),
                start_at: w_toku
                    .as_ref()
                    .map_or(ts, |w| liczba_opcjonalna_bez_bledu(w.get("start_at"))),
                koniec_at: ts,
                wynik,
                ..Default::default()
            });
            self.zapisz_wpis(&nowy, None, false)?;
        }
        if nowy_znak != znak {
            self.ustaw_znak("rutyny_rowid", &nowy_znak.to_string())?;
        }
        self.do_zatwierdzenia
            .push(("rutyny".to_owned(), StanZrodla::Wersja(vr)));
        Ok(())
    }

    // ---- sesje omp

    fn wpisy_omp(&mut self) -> Arc<Vec<(String, Wpis)>> {
        let plik = self
            .dane
            .join("jarvo")
            .join("konfig")
            .join(hq_omp_sesje::PLIK_KONFIGURACJI);
        let syg = stat_sciezki(&plik);
        if self.wpisy_omp_syg != Some(syg) {
            let z = BrakZaleznosci;
            match hq_omp_sesje::wpisy(&self.dane, self.dom.as_deref(), &z) {
                Ok(lista) => {
                    let przefiltrowane: Vec<(String, Wpis)> = lista
                        .into_iter()
                        .filter(|wpis| wpis.1.blad.is_empty() && wpis.1.skrzynka.is_some())
                        .collect();
                    self.wpisy_omp_cache = Arc::new(przefiltrowane);
                    self.wpisy_omp_syg = Some(syg);
                }
                Err(_) => {
                    self.wpisy_omp_cache = Arc::new(Vec::new());
                    self.wpisy_omp_syg = None;
                }
            }
        }
        Arc::clone(&self.wpisy_omp_cache)
    }

    fn omp(&mut self, teraz: f64) -> Wynik<()> {
        let wpisy = self.wpisy_omp();
        for (klucz, w) in wpisy.iter() {
            let Some(skrzynka) = w.skrzynka.as_ref() else {
                continue;
            };
            let zrobione = skrzynka.join("zrobione");
            let bledy = skrzynka.join("bledy");
            let nowe = skrzynka.join("nowe");
            let plik_stanu = skrzynka.join("stan.json");
            let s_zrobione = stat_sciezki(&zrobione);
            let s_bledy = stat_sciezki(&bledy);
            let mut widziane: HashSet<String> = HashSet::new();
            let mut zmiana_kat = false;
            let mut znak: Option<f64> = None;
            let mut nowy_znak = 0.0f64;
            for (gdzie, s_kat, katalog) in [("zrobione", s_zrobione, &zrobione), ("bledy", s_bledy, &bledy)] {
                let klucz_kat = format!("omp_kat:{klucz}:{gdzie}");
                let zapisane = match self.stan_zrodel.get(&klucz_kat) {
                    Some(StanZrodla::Stat(v)) => *v,
                    _ => None,
                };
                if s_kat == zapisane {
                    continue;
                }
                zmiana_kat = true;
                self.do_zatwierdzenia.push((klucz_kat.clone(), StanZrodla::Stat(s_kat)));
                if s_kat.is_none() || !katalog.is_dir() {
                    continue;
                }
                if znak.is_none() {
                    let z = self.float_z_znaku(&format!("omp:{klucz}"), "0")?;
                    znak = Some(z);
                    nowy_znak = z;
                }
                let znak_w = znak.unwrap_or(0.0);
                for p in lista_jsonow(katalog) {
                    let stem = p
                        .file_stem()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let meta = match fs::metadata(&p) {
                        Ok(m) => m,
                        Err(_) => continue,
                    };
                    let Some(mtime) = mtime_float(&meta) else {
                        continue;
                    };
                    // plik z panelu poznaje się po polu `zrodlo`: nazwę „panel-…” ma też wiadomość z `wrzuc_do_kernel`
                    if mtime <= znak_w - ZAKLADKA_S {
                        continue;
                    }
                    let Some(d) = czytaj_json(&p) else {
                        continue;
                    };
                    if d.is_empty() {
                        continue;
                    }
                    if d.get("zrodlo").and_then(Value::as_str) == Some("panel") {
                        continue;
                    }
                    if mtime > nowy_znak {
                        nowy_znak = mtime;
                    }
                    widziane.insert(stem.clone());
                    let start = czas_omp_z(d.get("czas")).filter(|t| *t != 0.0).unwrap_or(mtime);
                    let sek = d.get("sekundy").and_then(liczba_sekund);
                    let koniec = match sek {
                        Some(sek) => {
                            let baza = czas_tury_z(d.get("tura")).filter(|t| *t != 0.0).unwrap_or(start);
                            baza + sek
                        }
                        None => mtime,
                    };
                    let wynik_val = if gdzie == "zrobione" {
                        d.get("odpowiedz")
                    } else {
                        d.get("blad")
                    };
                    let wynik = tekst_lub_pusty(wynik_val);
                    let stan = if gdzie == "zrobione" { "gotowe" } else { "blad" };
                    let nowy = self.wpis_omp(w, &stem, &d, stan, Some(start), Some(koniec), wynik);
                    self.zapisz_wpis(&nowy, None, false)?;
                }
            }
            if let Some(znak_w) = znak
                && nowy_znak != znak_w
            {
                self.ustaw_znak(&format!("omp:{klucz}"), &repr_float(nowy_znak))?;
            }
            let s_stan = stat_sciezki(&plik_stanu);
            let s_nowe = stat_sciezki(&nowe);
            let klucz_tok = format!("omp_tok:{klucz}");
            let pop = match self.stan_zrodel.get(&klucz_tok) {
                Some(StanZrodla::OmpTok(Some(v))) => Some(v.clone()),
                _ => None,
            };
            let trzeba = match &pop {
                None => true,
                Some((pop_stan, pop_nowe, pop_pid, pop_ma_start)) => {
                    zmiana_kat
                        || s_stan != *pop_stan
                        || s_nowe != *pop_nowe
                        || (!pop_pid.is_null() && (!*pop_ma_start || !hq_omp_sesje::zyje(pop_pid)))
                }
            };
            if trzeba {
                let (aktywny_pid, ma_start) = self.omp_w_toku(w, teraz, &widziane)?;
                self.do_zatwierdzenia.push((
                    klucz_tok,
                    StanZrodla::OmpTok(Some((s_stan, s_nowe, aktywny_pid, ma_start))),
                ));
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn wpis_omp(
        &self,
        w: &Wpis,
        stem: &str,
        d: &Map<String, Value>,
        stan: &str,
        start: Option<f64>,
        koniec: Option<f64>,
        wynik: String,
    ) -> WpisDanych {
        let zrodlo_raw = tekst_lub_pusty(d.get("zrodlo"));
        let zrodlo = if zrodlo_raw.is_empty() {
            "telegram".to_owned()
        } else {
            zrodlo_raw
        };
        let (mut zlecil, mut kanal) = match zrodlo.as_str() {
            "telegram" => ("JARO".to_owned(), "telegram".to_owned()),
            "terminal" => ("JARO".to_owned(), "terminal".to_owned()),
            "operator" => ("Operator".to_owned(), "terminal".to_owned()),
            "reczne" => ("Operator".to_owned(), "terminal".to_owned()),
            _ => ("rutyna".to_owned(), "cron".to_owned()),
        };
        if zrodlo == "telegram" {
            let nazwa_d = tekst_lub_pusty(d.get("nazwa"));
            let nazwa = if nazwa_d.is_empty() { w.nazwa.clone() } else { nazwa_d };
            if nazwa != w.nazwa {
                zlecil = "rutyna".to_owned();
                kanal = "cron".to_owned();
            }
        }
        let prompt = tekst_lub_pusty(d.get("tekst"));
        if zlecil == "Operator" && prompt.trim_start().starts_with("Od Jarva") {
            zlecil = "jarvo".to_owned();
        }
        self.zbuduj_wpis(WpisDanych {
            id: format!("o:{}:{}", w.klucz, stem),
            rodzaj: "omp".to_owned(),
            agent: w.klucz.clone(),
            zlecil,
            kanal,
            tytul: String::new(),
            prompt,
            stan: stan.to_owned(),
            start_at: start,
            koniec_at: koniec,
            wynik,
            ..Default::default()
        })
    }

    fn omp_w_toku(&mut self, w: &Wpis, teraz: f64, widziane: &HashSet<String>) -> Wynik<(Value, bool)> {
        let stan = hq_omp_sesje::czytaj_stan(w).unwrap_or_else(|_| Value::Object(Map::new()));
        let tura = stan.get("tura").and_then(Value::as_object).filter(|m| !m.is_empty());
        let mut w_turze: HashSet<String> = HashSet::new();
        let mut aktywny_pid = Value::Null;
        let mut ma_start = false;
        let skrzynka = w.skrzynka.clone().unwrap_or_default();
        let zrobione = skrzynka.join("zrobione");
        let bledy = skrzynka.join("bledy");
        let nowe = skrzynka.join("nowe");
        if let Some(tura) = tura {
            let puste = Value::Null;
            let pid = tura.get("pid").unwrap_or(&puste);
            if hq_omp_sesje::zyje(pid) {
                aktywny_pid = pid.clone();
                ma_start = tura.get("start").is_some_and(prawdziwa);
                let start_tury = match tura.get("start") {
                    Some(v) if prawdziwa(v) => float_z_wartosci(v)?,
                    _ => teraz,
                };
                if nowe.is_dir() {
                    for p in lista_jsonow(&nowe) {
                        let stem = p
                            .file_stem()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let Some(d) = czytaj_json(&p) else {
                            continue;
                        };
                        if d.is_empty() {
                            continue;
                        }
                        if d.get("zrodlo").and_then(Value::as_str) == Some("panel") {
                            continue;
                        }
                        let Some(start) = czas_omp_z(d.get("czas")) else {
                            continue;
                        };
                        if start > start_tury + 2.0 {
                            continue;
                        }
                        w_turze.insert(stem.clone());
                        let nowy = self.wpis_omp(w, &stem, &d, "w_toku", Some(start), None, String::new());
                        self.zapisz_wpis(&nowy, None, false)?;
                    }
                }
            }
        }
        let wzor = format!("o:{}:", w.klucz);
        for stary in self.otwarte_wpisy(&wzor)? {
            let id_ = tekst_lub_pusty(stary.get("id"));
            let stem = id_.splitn(3, ':').nth(2).unwrap_or("").to_owned();
            if w_turze.contains(&stem) || widziane.contains(&stem) {
                continue;
            }
            if zrobione.join(format!("{stem}.json")).exists()
                || bledy.join(format!("{stem}.json")).exists()
                || nowe.join(format!("{stem}.json")).exists()
            {
                continue;
            }
            let mut nowy = WpisDanych::z_wiersza(&stary);
            nowy.zasoby = lista_zasobow(stary.get("zasoby"));
            nowy.stan = "przerwane".to_owned();
            nowy.koniec_at = Some(teraz);
            self.zapisz_wpis(&nowy, Some(&stary), true)?;
        }
        Ok((aktywny_pid, ma_start))
    }

    // ---- podagenci i prace w tle sesji omp

    /// Podagenci (`a:`) i prace w tle (`b:`) z listy rozmówcy: jeden wpis na bieg, od startu do końca z wynikiem.
    /// Zlecenie i odpowiedź zostają w rozmowie sesji; na osi jest nazwa, jedno zdanie, model i maszyny.
    fn podagenci(&mut self, teraz: f64) -> Wynik<()> {
        let Some(prace) = self.prace.take() else {
            return Ok(());
        };
        let mut otwarte: HashMap<String, Map<String, Value>> = HashMap::new();
        for prefiks in ["a:", "b:"] {
            for w in self.otwarte_wpisy(prefiks)? {
                otwarte.insert(tekst_lub_pusty(w.get("id")), w);
            }
        }
        for (klucz, lista) in prace {
            for p in &lista {
                let napis = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("");
                let Some(od) = p.get("od").and_then(Value::as_f64) else {
                    continue;
                };
                let (nazwa, opis, w_tle) = (napis("nazwa"), napis("opis"), !napis("id").is_empty());
                let id = if w_tle {
                    format!("b:{klucz}:{}", napis("id"))
                } else {
                    format!("a:{klucz}:{nazwa}:{}", od as i64)
                };
                let stary = match otwarte.remove(&id) {
                    Some(w) => Some(w),
                    None => self.stary_wpis(&id)?,
                };
                let stan = match napis("stan") {
                    "gotowe" | "koniec" => "gotowe",
                    "przerwany" => "przerwane",
                    "blad" => "blad",
                    "czeka" if w_tle => "czeka",
                    _ => "w_toku",
                };
                let stary_stan = stary
                    .as_ref()
                    .map(|w| tekst_lub_pusty(w.get("stan")))
                    .unwrap_or_default();
                if czy_koncowy_stan(&stary_stan) && czy_koncowy_stan(stan) {
                    continue;
                }
                let zasoby = p.get("zasoby").and_then(Value::as_array).cloned().unwrap_or_default();
                let nowy = self.zbuduj_wpis(WpisDanych {
                    id,
                    rodzaj: if w_tle { "praca" } else { "podagent" }.to_owned(),
                    agent: klucz.clone(),
                    zlecil: klucz.clone(),
                    kanal: "terminal".to_owned(),
                    tytul: crate::flota_teraz::tytul_pracy(nazwa, opis),
                    stan: stan.to_owned(),
                    start_at: Some(od),
                    koniec_at: czy_koncowy_stan(stan).then(|| p.get("koniec").and_then(Value::as_f64).unwrap_or(teraz)),
                    wywolania: p.get("kroki").and_then(Value::as_i64),
                    zasoby,
                    ..Default::default()
                });
                // sam licznik kroków nie jest zmianą, o której trzeba mówić co 5 sekund
                let tylko_kroki = stary.as_ref().is_some_and(|s| {
                    stary_stan == stan
                        && tekst_lub_pusty(s.get("tytul")) == nowy.tytul
                        && nowy.zasoby.iter().all(|z| lista_zasobow(s.get("zasoby")).contains(z))
                });
                if !tylko_kroki {
                    self.zapisz_wpis(&nowy, stary.as_ref(), true)?;
                }
            }
        }
        // wpis, którego lista już nie pokazuje: sesja skończyła go poza naszym wzrokiem
        for stary in otwarte.values() {
            let mut nowy = WpisDanych::z_wiersza(stary);
            nowy.zasoby = lista_zasobow(stary.get("zasoby"));
            nowy.stan = "gotowe".to_owned();
            nowy.koniec_at = Some(teraz);
            self.zapisz_wpis(&nowy, Some(stary), true)?;
        }
        Ok(())
    }

    // ---- obraz „teraz”

    /// Otwarte wpisy osi od najstarszego i to, czy czeka na nie właściciel: jego wiadomość, zadanie z jego rozmowy.
    /// Dopisek do trwającej tury liczy się sam, bo do tury właściciela potrafi dopisać się automat.
    fn otwarte(&mut self) -> Wynik<Vec<Otwarty>> {
        let db = self.baza()?;
        let wpisy = zapytanie_arc(
            &db,
            "SELECT id, rodzaj, agent, zlecil, tytul, stan, start_at, zasoby, rodzic, watek_id, klucz, \
             CASE WHEN rodzaj IN ('panel', 'omp') THEN substr(prompt, 1, 600) ELSE '' END AS prompt FROM zadania \
             WHERE stan IN ('w_toku', 'pytanie') ORDER BY COALESCE(start_at, zmieniono_at), id",
            &[],
        )?;
        wpisy
            .into_iter()
            .map(|wpis| {
                let agent = tekst_lub_pusty(wpis.get("agent"));
                let mut wlasciciela = tekst_lub_pusty(wpis.get("zlecil")) == "JARO";
                let mut rodzic = opcjonalny_tekst(wpis.get("rodzic"));
                for _ in 0..5 {
                    let Some(id) = rodzic.take().filter(|_| !wlasciciela) else {
                        break;
                    };
                    let Some(r) = self.stary_wpis(&id)? else { break };
                    if id.starts_with("p:") && tekst_lub_pusty(r.get("agent")) == agent {
                        break;
                    }
                    wlasciciela = tekst_lub_pusty(r.get("zlecil")) == "JARO";
                    rodzic = opcjonalny_tekst(r.get("rodzic"));
                }
                let mut prompt = opis_wiadomosci(&tekst_lub_pusty(wpis.get("prompt")));
                // wiadomość automatu w trakcie pracy nie jest jej opisem: agent dalej robi to, o co prosił właściciel
                if crate::os_floty::automat(&tekst_lub_pusty(wpis.get("prompt"))).is_some()
                    && let Some(od_wlasciciela) =
                        self.zlecenie_wlasciciela(&agent, wpis.get("start_at").and_then(Value::as_f64))?
                {
                    prompt = od_wlasciciela;
                }
                let opis = match self.tematy.get(&agent) {
                    Some(t) => t.clone(),
                    None if prompt.is_empty() => tekst_lub_pusty(wpis.get("tytul")),
                    None => prompt,
                };
                Ok(Otwarty {
                    wpis,
                    wlasciciela,
                    opis,
                    model: None,
                })
            })
            .collect()
    }

    /// Model, na którym idzie ta praca agenta Hermesa. `None`: model z ustawień agenta.
    fn model_pracy(&mut self, wpis: &Map<String, Value>, rej: &crate::rejestr::Rejestr) -> Option<String> {
        let t = |k: &str| tekst_lub_pusty(wpis.get(k));
        let id = t("id");
        let (_, nr) = id.split_once(':')?;
        match t("rodzaj").as_str() {
            "panel" => rej.model_pracy(nr, &t("watek_id"), &t("agent")),
            "karta" => {
                let baza = self.kanban_db.clone();
                let conn = self.zrodlo_db(&baza).1?;
                let sql = "SELECT model_override FROM tasks WHERE id = ?";
                let wiersze = zapytanie_arc(&conn, sql, &[SqlValue::Text(nr.to_owned())]).ok()?;
                opcjonalny_tekst(wiersze.first()?.get("model_override"))
            }
            "rutyna" => {
                let klucz = t("klucz");
                let (profil, zadanie) = klucz.strip_prefix("rutyna:")?.split_once('/')?;
                let mut zadania = przypomnienia::zadania(&self.dane.join("profiles").join(profil));
                Some(zadania.remove(zadanie)?.model)
            }
            _ => None,
        }
        .filter(|m| !m.is_empty())
    }

    /// Ile zwykle trwa praca o tym tytule: środkowy z ostatnich udanych biegów (co najmniej dwóch).
    fn zwykle_trwa(&mut self, tytul: &str) -> Option<f64> {
        if let Some(t) = self.trwaja.get(tytul) {
            return *t;
        }
        let db = self.baza().ok()?;
        let mut czasy: Vec<f64> = zapytanie_arc(
            &db,
            "SELECT koniec_at - start_at AS ile FROM zadania WHERE tytul = ? AND stan = 'gotowe' \
             AND koniec_at > start_at ORDER BY start_at DESC LIMIT 9",
            &[SqlValue::Text(tytul_z(tytul))],
        )
        .ok()?
        .iter()
        .filter_map(|w| w.get("ile")?.as_f64())
        .collect();
        czasy.sort_by(f64::total_cmp);
        let ile = (czasy.len() >= 2).then(|| czasy[czasy.len() / 2]);
        if self.trwaja.len() > 300 {
            self.trwaja.clear();
        }
        self.trwaja.insert(tytul.to_owned(), ile);
        ile
    }

    // ---- zasoby

    fn zasoby(&mut self, teraz: f64) -> Wynik<()> {
        let syg = stat_sciezki(&self.telefony);
        let pop = match self.stan_zrodel.get("telefony") {
            Some(StanZrodla::Telefony(Some(v))) => Some(v.clone()),
            _ => None,
        };
        let zmiana_pliku = match &pop {
            None => true,
            Some((pop_syg, _)) => *pop_syg != syg,
        };
        let dane: Option<Map<String, Value>> = if zmiana_pliku {
            if syg.is_some() {
                czytaj_json(&self.telefony)
            } else {
                None
            }
        } else {
            pop.as_ref().and_then(|(_, d)| d.clone())
        };
        if zmiana_pliku {
            self.do_zatwierdzenia
                .push(("telefony".to_owned(), StanZrodla::Telefony(Some((syg, dane.clone())))));
        }
        let dane = match dane {
            Some(d) if !d.is_empty() => d,
            _ => return Ok(()),
        };
        if !zmiana_pliku && self.zmienione.is_empty() {
            return Ok(());
        }
        let db = self.baza()?;
        for (nazwa, z) in dane.iter() {
            let Some(zm) = z.as_object() else {
                continue;
            };
            let puste = Value::Null;
            let klucz_val = zm.get("klucz").unwrap_or(&puste);
            if !prawdziwa(klucz_val) {
                continue;
            }
            let t = float_lub_zero(zm.get("t"))?;
            if teraz - t >= ZAJETY_S {
                continue;
            }
            let klucz = tekst_pythona(klucz_val);
            let zasob = if nazwa.as_str() == "pulpit" {
                "pulpit".to_owned()
            } else {
                format!("telefon:{nazwa}")
            };
            let rows = {
                let g = zablokuj(db.as_ref());
                zapytanie_conn(
                    &g,
                    "SELECT * FROM zadania WHERE klucz = ? AND stan IN ('w_toku', 'pytanie')",
                    &[SqlValue::Text(klucz)],
                )?
            };
            for stary in rows {
                let stare_zasoby = json_z(stary.get("zasoby").unwrap_or(&Value::Null), Value::Array(Vec::new()));
                if zawiera_zasob(&stare_zasoby, &zasob) {
                    continue;
                }
                let mut nowy = WpisDanych::z_wiersza(&stary);
                let mut lista = lista_zasobow(stary.get("zasoby"));
                lista.push(Value::String(zasob.clone()));
                nowy.zasoby = lista;
                self.zapisz_wpis(&nowy, Some(&stary), true)?;
            }
        }
        Ok(())
    }
}

/// Trwająca tura sesji omp: wiadomości dosłane w trakcie należą do niej, a pracą w toku jest ostatnia z nich
/// (meldunek automatu nie zmienia tego, nad czym sesja pracuje).
/// Bez tego pierwsza wisiała „w toku” wiele godzin (24.12: od 02:12), a najnowsza była od razu „gotowa”.
struct TuraOmp {
    start: f64,
    /// Chwile kolejnych wiadomości tury, rosnąco.
    wiadomosci: Vec<f64>,
    ostatnia: String,
    temat: String,
}

/// Dopisek właściciela pod wklejoną wiadomością (`dane.wlasne`): to on jest zleceniem, a nie cytat.
fn slowa_wlasciciela(dane: Option<&Value>) -> Option<String> {
    let dane = json_z(dane?, Value::Null);
    let slowa = dane.get("wlasne")?.as_str()?;
    (!slowa.trim().is_empty()).then(|| slowa.to_owned())
}

/// Najdłuższa przerwa między turami, po której wiadomość automatu dalej należy do pracy zleconej przez właściciela.
const PRZERWA_W_PRACY_S: f64 = 1800.0;

/// Słowa zlecenia do pokazania w dwóch liniach: bez sekretów, białe znaki zwinięte, ucięte na granicy słowa.
fn opis_wiadomosci(tekst: &str) -> String {
    let t = tekst_utajniony(tekst, TEKST_MAKS);
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    match t.char_indices().nth(OPIS_MAKS) {
        Some((i, _)) => format!("{}…", &t[..t[..i].rfind(' ').unwrap_or(i)]),
        None => t,
    }
}

impl TuraOmp {
    /// Stan i koniec wiadomości: starszą zamyka chwila następnej. Wiadomość spoza tury zostaje przy swoim stanie.
    fn stan(&self, id: &str, utworzony: f64, surowy: &str, stan: &'static str) -> (&'static str, Option<f64>) {
        if id == self.ostatnia {
            return ("w_toku", None);
        }
        if surowy == "przyjety" {
            // przyjęta, ale tura jej nie wzięła: czeka w kolejce sesji
            return ("czeka", None);
        }
        let nastepna = self.wiadomosci.iter().copied().find(|t| *t > utworzony);
        if utworzony >= self.start && matches!(surowy, "pracuje" | "wlaczony") && nastepna.is_some() {
            return ("gotowe", nastepna);
        }
        (stan, None)
    }
}

fn tury_omp(conn: &Arc<Mutex<Connection>>) -> Wynik<HashMap<String, TuraOmp>> {
    // lista stanów taka jak w indeksie `przebiegi_aktywne`, a dalej indeks wątku: tabela ma tysiące dużych wierszy
    let trwajace = zapytanie_arc(
        conn,
        "SELECT agent, watek_id, MAX(utworzony_at) AS start FROM przebiegi WHERE stan IN \
         ('kolejka','wysylanie','przyjety','pracuje','czeka_na_ture','czeka_na_zgode','zatrzymywanie','dopisany') \
         AND stan = 'pracuje' AND agent LIKE 's:%' GROUP BY agent",
        &[],
    )?;
    let mut wiersze = Vec::new();
    for t in trwajace {
        let start = t.get("start").cloned().unwrap_or(Value::Null);
        for mut r in zapytanie_arc(
            conn,
            "SELECT p.agent, p.id, p.utworzony_at, w.tekst, w.dane FROM przebiegi p LEFT JOIN wpisy w ON w.id = p.wpis_id \
             WHERE p.watek_id = ? AND p.utworzony_at >= ? AND p.agent = ? AND p.stan IN ('pracuje', 'wlaczony') \
             ORDER BY p.utworzony_at",
            &[
                sql_z_value(t.get("watek_id").unwrap_or(&Value::Null)),
                sql_z_value(&start),
                sql_z_value(t.get("agent").unwrap_or(&Value::Null)),
            ],
        )? {
            r.insert("start".to_owned(), start.clone());
            wiersze.push(r);
        }
    }
    let mut tury: HashMap<String, TuraOmp> = HashMap::new();
    for r in wiersze {
        let kiedy = float_lub_zero(r.get("utworzony_at"))?;
        let tekst = slowa_wlasciciela(r.get("dane")).unwrap_or_else(|| tekst_lub_pusty(r.get("tekst")));
        let meldunek = crate::os_floty::automat(&tekst).is_some();
        let t = tury.entry(tekst_lub_pusty(r.get("agent"))).or_insert(TuraOmp {
            start: float_lub_zero(r.get("start"))?,
            wiadomosci: Vec::new(),
            ostatnia: String::new(),
            temat: String::new(),
        });
        if !meldunek || t.ostatnia.is_empty() {
            t.wiadomosci.push(kiedy);
            t.ostatnia = tekst_lub_pusty(r.get("id"));
            if !meldunek && (tekst.chars().count() >= TEMAT_OD || t.temat.is_empty()) {
                t.temat = tekst;
            }
        }
    }
    Ok(tury)
}

/// Wpisy sprzed rozpoznawania nadawców: zlecił je program, Operator albo Jarvo, a nie ten, kto był wpisany. Raz na bazę.
fn podpisz_nadawcow(conn: &Connection) -> rusqlite::Result<()> {
    let zrobione: Option<String> = conn
        .query_row("SELECT wartosc FROM stan WHERE klucz = 'nadawcy'", [], |r| r.get(0))
        .optional()?;
    if zrobione.is_some() {
        return Ok(());
    }
    let wpisy: Vec<(String, String)> = conn
        .prepare("SELECT id, prompt FROM zadania WHERE zlecil = 'JARO'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let t = conn.unchecked_transaction()?;
    for (id, prompt) in wpisy {
        if let Some(kto) = crate::os_floty::nadawca(&prompt) {
            t.execute("UPDATE zadania SET zlecil = ? WHERE id = ?", params![kto, id])?;
        }
    }
    // te same warunki co przy nowym wpisie: białe znaki na początku nie liczą się, wielkość liter tak
    let od_jarva: Vec<(String, String)> = t
        .prepare("SELECT id, prompt FROM zadania WHERE zlecil = 'Operator' AND rodzaj = 'omp'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, _) in od_jarva.iter().filter(|(_, p)| p.trim_start().starts_with("Od Jarva")) {
        t.execute("UPDATE zadania SET zlecil = 'jarvo' WHERE id = ?", [id])?;
    }
    t.execute(
        "INSERT OR REPLACE INTO stan (klucz, wartosc) VALUES ('nadawcy', '1')",
        [],
    )?;
    t.commit()
}

fn klucz_rutyny(profil: &str, zadanie: &str) -> String {
    format!("rutyna:{profil}/{zadanie}")
}

fn liczba_sekund(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// Runda osi i obrazu „teraz”: pomiar i listy sesji omp idą najpierw, bo z nich są wpisy podagentów. Gdy nikt nie
/// patrzy, obraz jest co drugą rundę; polecenie i blok przed turą biorą obraz do 20 s.
fn runda_z_obrazem(
    z: &mut Zbieracz,
    teraz: &mut Teraz,
    rej: &crate::rejestr::Rejestr,
) -> Wynik<Option<Vec<Map<String, Value>>>> {
    if teraz.odpoczywa() {
        return z.runda();
    }
    let wpisy = z.wpisy_omp();
    let konf = teraz.konfiguracja();
    let mut listy: Listy = wpisy
        .iter()
        .map(|(k, _)| (k.clone(), rej.podagenci_sesji(&format!("s:{k}"))))
        .collect();
    let obraz = teraz.zmierz(&konf, &wpisy, &mut listy);
    z.prace = Some(listy.clone());
    let zmiany = z.runda();
    let mut otwarte = z.otwarte()?;
    for o in &mut otwarte {
        o.model = z.model_pracy(&o.wpis, rej);
    }
    let mut z_panelu = ZPanelu {
        zwykle_trwa: &mut |t| z.zwykle_trwa(t),
        model_rozmowcy: &|a| rej.model_rozmowcy(a),
    };
    teraz.zapisz(&konf, &wpisy, &listy, &otwarte, obraz.as_ref(), &mut z_panelu);
    zmiany
}

/// Tło zbieracza: pierwsza runda od razu, potem co `RUNDA_S`; blokujące zasoby w `spawn_blocking`.
pub(crate) fn uruchom(home: std::path::PathBuf, hub: crate::strumien::Hub, rej: crate::rejestr::Rejestr) {
    tokio::spawn(async move {
        let glowny = korzen(home.clone());
        let teraz = Teraz::nowy(&glowny);
        let mut tematy = crate::wiedza::zmiana_tematow(&glowny);
        let zbieracz = Arc::new(Mutex::new((Zbieracz::nowy(home), teraz)));
        loop {
            let (z, rej) = (Arc::clone(&zbieracz), rej.clone());
            let wynik = tokio::task::spawn_blocking(move || {
                let mut z = z.lock().unwrap_or_else(|e| e.into_inner());
                let (z, teraz) = &mut *z;
                runda_z_obrazem(z, teraz, &rej)
            })
            .await;
            match wynik {
                Ok(Ok(Some(zmiany))) if !zmiany.is_empty() => {
                    let mut dane = Map::new();
                    dane.insert(
                        "zadania".to_owned(),
                        Value::Array(zmiany.into_iter().map(Value::Object).collect()),
                    );
                    hub.nadaj("flota.os", Value::Object(dane), None);
                }
                Ok(Ok(_)) => {}
                Ok(Err(e)) => log_hq!("jarvo-hq: oś floty: {}", e.nazwa()),
                Err(_) => log_hq!("jarvo-hq: oś floty: panic"),
            }
            // otwarty Mózg wczytuje się od nowa, gdy powstał albo zmienił się główny temat
            let nowe = crate::wiedza::zmiana_tematow(&glowny);
            if nowe != tematy {
                tematy = nowe;
                hub.nadaj("mozg.zmiana", Value::Object(Map::new()), None);
            }
            tokio::time::sleep(Duration::from_secs_f64(RUNDA_S)).await;
        }
    });
}

#[cfg(test)]
mod testy {
    use super::*;

    fn wklejony_klucz() -> String {
        format!("apikey_{}", "q7_x2k".repeat(16))
    }

    #[test]
    fn klucz_wklejony_przez_wlasciciela_nie_trafia_na_os() {
        let kat = tempfile::tempdir().unwrap();
        let klucz = wklejony_klucz();
        let z = Zbieracz::nowy(kat.path().to_path_buf());
        let w = z.zbuduj_wpis(WpisDanych {
            id: "o:jarvo:1".to_owned(),
            prompt: format!("masz klucz {klucz} i hasło: password=tajne1234 użyj"),
            wynik: format!("zapisany {klucz}"),
            ..Default::default()
        });
        for tekst in [&w.tytul, &w.prompt, &w.wynik, &w.wynik_pelny] {
            assert!(!tekst.contains("q7_x2k") && !tekst.contains("tajne1234"), "{tekst}");
        }
        assert!(w.tytul.starts_with("masz klucz [ukryte]"), "{}", w.tytul);
    }

    #[test]
    fn dzien_osi_czyta_sie_z_indeksu_a_nie_z_calej_tabeli() {
        let kat = tempfile::tempdir().unwrap();
        let mut z = Zbieracz::nowy(kat.path().to_path_buf());
        let db = z.baza().unwrap();
        let g = zablokuj(db.as_ref());
        let czas = crate::os_floty::CZAS_WPISU;
        let sql = format!(
            "EXPLAIN QUERY PLAN SELECT * FROM zadania WHERE {czas} >= 1 AND {czas} < 2 ORDER BY {czas} DESC, id"
        );
        let plan: String = g.query_row(&sql, [], |w| w.get(3)).unwrap();
        assert!(plan.contains("zadania_czas"), "{plan}");
    }

    /// Wiersz osi: tytuł, stan, start, koniec, wynik.
    type Wiersz = (String, String, Option<f64>, Option<f64>, String);

    fn os(z: &mut Zbieracz, teraz: f64) -> Vec<Wiersz> {
        z.zbierz(Some(teraz)).unwrap();
        let db = z.baza().unwrap();
        let g = zablokuj(db.as_ref());
        g.prepare("SELECT tytul, stan, start_at, koniec_at, wynik FROM zadania ORDER BY start_at")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// 27.12: rozmowa Jarva szła na Astrze, pasek pod nią mówił „Astra”, a Oś „DS Flash” z ustawień profilu.
    #[tokio::test]
    async fn model_na_osi_jest_ten_sam_co_pod_rozmowa() {
        use crate::rejestr::z_k;
        use serde_json::json;
        let kat = tempfile::tempdir_in(std::env::var("HOME").unwrap()).unwrap();
        let home = kat.path().to_path_buf();
        let p = |s: &str| home.join(s);
        for k in [
            "profiles/jarvo",
            "jarvo/konfig",
            "jarvo/state",
            "op/skrzynka",
            "op/sesje",
        ] {
            fs::create_dir_all(p(k)).unwrap();
        }
        let profil = "model:\n  provider: deepseek\n  default: deepseek/deepseek-v4.1-flash\n";
        fs::write(p("profiles/jarvo/config.yaml"), profil).unwrap();
        let flota = crate::aplikacja::fleet_file(&home);
        fs::create_dir_all(flota.parent().unwrap()).unwrap();
        fs::write(flota, r#"{"agents": [{"name": "jarvo"}]}"#).unwrap();
        let op = json!({"op": {"nazwa": "Operator", "skrzynka": p("op/skrzynka"),
            "panel": {"zaplecze": "omp", "sesje": p("op/sesje"), "sesja": "01a13b13-14db"}}});
        fs::write(p("jarvo/konfig/sesje.json"), op.to_string()).unwrap();
        let odpowiedz = json!({"type": "message", "timestamp": "2026-12-27T01:00:00Z", "message": {"role": "assistant",
            "provider": "anthropic", "model": "claude-fable-5-2", "usage": {"input": 5, "output": 1, "cost": {"total": 0.1}}}});
        fs::write(p("op/sesje/1_01a13b13-14db.jsonl"), format!("{odpowiedz}\n")).unwrap();
        let hub = crate::strumien::Hub::default();
        let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
        let brama = crate::brama::Brama::z_profilami(home.clone());
        let rej = crate::rejestr::Rejestr::nowy(home.clone(), hub, brama, lokalne.clone());
        rej.omp_synchronizuj();
        let db = rej.db().unwrap();
        let tekst = |m: &Map<String, Value>, k: &str| tekst_lub_pusty(m.get(k));
        let w = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
        let jarvo = tekst(&w, "id");
        let operator = tekst(&db.rozmowca(db.polaczenie(), "s:op").unwrap().unwrap(), "watek_id");
        let zmien = |id: &str, pola: Value| {
            z_k(|k| db.zmien_przebieg(k, id, pola.as_object().unwrap().clone())).unwrap();
        };
        let tura = |wid: &str, agent: &str, stan: &str| {
            let zaplecze = if agent == "jarvo" { "hermes" } else { "omp" };
            let pola = json!({"watek_id": wid, "agent": agent, "rola": "rozmowa", "zrodlo": "wlasciciel", "lancuch_id": "a",
                "lancuch_zrodlo": "wpis", "zaplecze": zaplecze, "payload": {"prosba": "zrób", "obrazy": []}});
            let r = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
            zmien(&tekst(&r, "id"), json!({"stan": stan}));
            tekst(&r, "id")
        };
        let wybierz = |model: &str| {
            let m = json!({"model": model, "provider": "openai-codex"});
            z_k(|k| db.ustaw_model_czlonka(k, &jarvo, "jarvo", m.as_object())).unwrap();
        };
        let (mut z, mut teraz) = (Zbieracz::nowy(home.clone()), Teraz::nowy(&home));
        let mut na_osi = |agent: &str| {
            z.runda_at = 0.0;
            runda_z_obrazem(&mut z, &mut teraz, &rej).unwrap();
            let d = czytaj_json(&p("jarvo/state/flota-teraz.json")).unwrap();
            let prace = d["prace"].as_array().unwrap();
            let praca = prace.iter().find(|p| p["agent"] == agent && p["stan"] == "pracuje");
            praca.unwrap_or_else(|| panic!("{agent}: {prace:?}"))["model"].clone()
        };
        let pod_rozmowa = |wid: String| {
            let (rej, lokalne) = (rej.clone(), lokalne.clone());
            async move { crate::komendy::model_pod_rozmowa(&rej, lokalne, &wid).await }
        };

        // wiadomość przed wysłaniem: liczy się wybór w rozmowie
        wybierz("gpt-6.3-astra");
        let id = tura(&jarvo, "jarvo", "wysylanie");
        assert_eq!(pod_rozmowa(jarvo.clone()).await, "gpt-6.3-astra");
        assert_eq!(na_osi("jarvo"), "gpt-6.3-astra");
        // tura w toku idzie na modelu, z którym ją wysłano, także po zmianie wyboru w jej trakcie
        let wyslana =
            json!({"prosba": "zrób", "obrazy": [], "model": {"model": "gpt-6.3-astra", "provider": "openai-codex"}});
        zmien(&id, json!({"stan": "pracuje", "payload": wyslana}));
        wybierz("gpt-6.2-astra");
        assert_eq!(pod_rozmowa(jarvo.clone()).await, "gpt-6.2-astra");
        assert_eq!(na_osi("jarvo"), "gpt-6.3-astra");
        // sesja omp bez wyboru w panelu: model z jej ostatniej odpowiedzi, potem wybrany
        tura(&operator, "s:op", "pracuje");
        assert_eq!(pod_rozmowa(operator.clone()).await, "anthropic/claude-fable-5-2");
        assert_eq!(na_osi("op"), "anthropic/claude-fable-5-2");
        fs::write(
            p("op/skrzynka/model.json"),
            r#"{"model": "openai-codex/gpt-6.3-astra"}"#,
        )
        .unwrap();
        assert_eq!(pod_rozmowa(operator.clone()).await, "openai-codex/gpt-6.3-astra");
        assert_eq!(na_osi("op"), "openai-codex/gpt-6.3-astra");
    }

    #[test]
    fn dluga_rutyna_jest_w_toku_a_raport_zamyka_ten_sam_wpis() {
        use crate::przypomnienia::proby::{przypomnienie, wykonanie, zapisz_zadania};
        const T: f64 = 1_798_052_100.0;
        let kat = tempfile::tempdir().unwrap();
        let profil = kat.path().join("profiles/jarvo");
        zapisz_zadania(&profil, &[przypomnienie("dm", T, true, "s")]);
        wykonanie(&profil, "e1", "dm", "running", T, None);
        let mut z = Zbieracz::nowy(kat.path().to_path_buf());
        fs::create_dir_all(z.plik.parent().unwrap()).unwrap();
        assert!(os(&mut z, T + 299.0).is_empty());
        let w_toku = (
            "Sprawdź DM".to_owned(),
            "w_toku".to_owned(),
            Some(T),
            None,
            String::new(),
        );
        assert_eq!(os(&mut z, T + 300.0), std::slice::from_ref(&w_toku));

        wykonanie(&profil, "e1", "dm", "completed", T, Some(T + 400.0));
        assert_eq!(os(&mut z, T + 410.0), [w_toku], "czeka na raport");
        let raporty = Connection::open(&z.raporty_db).unwrap();
        raporty
            .execute_batch(&format!(
                "CREATE TABLE raporty (id TEXT PRIMARY KEY, profil TEXT, rodzaj TEXT, nazwa TEXT, ts REAL, tekst TEXT, \
                 blad INTEGER);
                 INSERT INTO raporty VALUES ('jarvo/dm/x', 'jarvo', 'dm', 'Sprawdź DM', {}, 'Odpisał.', 0);",
                T + 401.0
            ))
            .unwrap();
        assert_eq!(
            os(&mut z, T + 420.0),
            [(
                "Sprawdź DM".to_owned(),
                "gotowe".to_owned(),
                Some(T),
                Some(T + 401.0),
                "Odpisał.".to_owned()
            )]
        );

        wykonanie(&profil, "e2", "dm", "running", T + 1000.0, None);
        assert_eq!(os(&mut z, T + 1400.0)[1].1, "w_toku");
        wykonanie(&profil, "e2", "dm", "failed", T + 1000.0, Some(T + 1500.0));
        let zamkniete = &os(&mut z, T + 1700.0)[1];
        assert_eq!((zamkniete.1.as_str(), zamkniete.3), ("blad", Some(T + 1500.0)));
    }

    fn rozmowy(z: &Zbieracz, wiersze: &str) {
        fs::create_dir_all(z.rozmowy_db.parent().unwrap()).unwrap();
        Connection::open(&z.rozmowy_db)
            .unwrap()
            .execute_batch(&format!(
                "DROP TABLE IF EXISTS przebiegi; DROP TABLE IF EXISTS wpisy; DROP TABLE IF EXISTS czlonkowie;
                 CREATE TABLE przebiegi (id TEXT, watek_id TEXT, wpis_id TEXT, agent TEXT, rola TEXT, zrodlo TEXT, \
                 stan TEXT, dopisany_do TEXT, utworzony_at REAL, zakonczony_at REAL);
                 CREATE TABLE wpisy (id TEXT, tekst TEXT, dane TEXT);
                 CREATE TABLE czlonkowie (watek_id TEXT, agent TEXT, rola TEXT, sesja_id TEXT);
                 {wiersze}"
            ))
            .unwrap();
    }

    /// 24.12: wiadomość z 02:12 wisiała „w toku” cały dzień, a najnowsza, nad którą sesja pracowała, była „gotowa”.
    #[test]
    fn w_turze_omp_w_toku_jest_ostatnia_wiadomosc_a_starsze_sa_zamkniete() {
        let kat = tempfile::tempdir().unwrap();
        let mut z = Zbieracz::nowy(kat.path().to_path_buf());
        let wiadomosc = |id: &str, t: f64, stan: &str, koniec: &str| {
            format!(
                "INSERT INTO wpisy VALUES ('{id}', 'wiadomość {id}', NULL);
                 INSERT INTO przebiegi VALUES ('{id}', 'w', '{id}', 's:op', 'rozmowa', 'wlasciciel', '{stan}', NULL, {t}, {koniec});"
            )
        };
        let (a, b) = (
            wiadomosc("a", 100.0, "pracuje", "NULL"),
            wiadomosc("b", 200.0, "wlaczony", "201"),
        );
        let czeka = wiadomosc("q", 250.0, "przyjety", "NULL");
        let stany = |w: Vec<Wiersz>| -> Vec<(String, Option<f64>)> { w.into_iter().map(|w| (w.1, w.3)).collect() };
        let s = |t: &str, k: Option<f64>| (t.to_owned(), k);
        rozmowy(&z, &a);
        assert_eq!(stany(os(&mut z, 110.0)), [s("w_toku", None)]);
        // meldunek automatu dosłany po niej nie zabiera jej miejsca
        let automat =
            wiadomosc("m", 260.0, "wlaczony", "261").replace("wiadomość m", "[Automat Operatora, nie JARO] ok");
        rozmowy(&z, &format!("{a}{b}{czeka}{automat}"));
        assert_eq!(
            stany(os(&mut z, 262.0)),
            [
                s("gotowe", Some(200.0)),
                s("w_toku", None),
                s("czeka", None),
                s("gotowe", Some(261.0))
            ]
        );
        let koniec = format!(
            "{}{b}{automat}{}",
            wiadomosc("a", 100.0, "gotowe", "900"),
            wiadomosc("q", 250.0, "gotowe", "950")
        );
        rozmowy(&z, &koniec);
        assert_eq!(
            stany(os(&mut z, 901.0)),
            [
                s("gotowe", Some(200.0)),
                s("gotowe", Some(901.0)),
                s("gotowe", Some(950.0)),
                s("gotowe", Some(261.0))
            ]
        );
    }

    /// Neon 320.3: po jednej nieudanej rundzie przebiegi sprzed ostatnich stu znikały z osi na stałe.
    #[test]
    fn nieudana_runda_nie_gubi_przebiegow() {
        let kat = tempfile::tempdir().unwrap();
        let mut z = Zbieracz::nowy(kat.path().to_path_buf());
        let wiersze: String = (1..=250)
            .map(|n| {
                format!(
                    "INSERT INTO wpisy VALUES ('p{n}', 'wiadomość {n}', NULL);
                     INSERT INTO przebiegi VALUES ('p{n}', 'w', 'p{n}', 'jarvo', 'rozmowa', 'wlasciciel', 'gotowe', NULL, {n}, {n});"
                )
            })
            .collect();
        rozmowy(&z, &wiersze);
        zablokuj(z.baza().unwrap().as_ref())
            .execute_batch(
                "CREATE TEMP TRIGGER awaria BEFORE INSERT ON zadania WHEN NEW.id = 'p:p200'
                 BEGIN SELECT RAISE(ABORT, 'database is locked'); END;",
            )
            .unwrap();
        assert_eq!(os(&mut z, 300.0).len(), 0, "runda z błędem jest wycofana w całości");
        zablokuj(z.baza().unwrap().as_ref())
            .execute_batch("DROP TRIGGER awaria")
            .unwrap();
        assert_eq!(os(&mut z, 305.0).len(), 250);
    }

    /// Po wklejeniu odpowiedzi agenta z dopiskiem zleceniem jest dopisek, a nie cytat.
    #[test]
    fn zleceniem_jest_dopisek_a_nie_wklejony_cytat() {
        let kat = tempfile::tempdir().unwrap();
        let mut z = Zbieracz::nowy(kat.path().to_path_buf());
        let dane = |wlasne: &str| serde_json::json!({"cytaty": [{"od": 0, "do": 9}], "wlasne": wlasne}).to_string();
        rozmowy(
            &z,
            &format!(
                "INSERT INTO wpisy VALUES ('a', 'Proponuję zwrot. przetłumacz to', '{}'), ('b', 'Proponuję zwrot.', '{}'),
                  ('c', 'Proponuję zwrot. a co z ceną?', '{}');
                 INSERT INTO przebiegi VALUES ('a', 'w', 'a', 'jarvo', 'rozmowa', 'wlasciciel', 'pracuje', NULL, 100, NULL),
                  ('b', 'w', 'b', 'jarvo', 'rozmowa', 'wlasciciel', 'pracuje', NULL, 101, NULL),
                  ('c', 'v', 'c', 's:op', 'rozmowa', 'wlasciciel', 'pracuje', NULL, 102, NULL);",
                dane("przetłumacz to"),
                dane(""),
                dane("a co z ceną?")
            ),
        );
        os(&mut z, 110.0);
        let opisy: Vec<String> = z.otwarte().unwrap().into_iter().map(|o| o.opis).collect();
        assert_eq!(opisy, ["przetłumacz to", "Proponuję zwrot.", "a co z ceną?"]);
    }

    /// 27.12: Oś pokazywała jako pracę Operatora „[Automat Operatora, nie JARO] Limit podagentów…”.
    #[test]
    fn opisem_pracy_po_wiadomosci_automatu_zostaje_zlecenie_wlasciciela() {
        let kat = tempfile::tempdir().unwrap();
        let mut z = Zbieracz::nowy(kat.path().to_path_buf());
        rozmowy(
            &z,
            "INSERT INTO wpisy VALUES ('a', 'napraw audyt kodu', NULL), ('a2', '  ', NULL),
              ('b', '[Automat Operatora, nie JARO] Limit podagentów', NULL),
              ('c', '[Strażnik CPU serwera, nie właściciel] Zatrzymaj', NULL), ('d', 'policz ceny', NULL),
              ('e', '[Operator] sprawdź wynik', NULL);
             INSERT INTO przebiegi VALUES ('a', 'v', 'a', 's:op', 'rozmowa', 'wlasciciel', 'gotowe', NULL, 100, 101),
              ('a2', 'v', 'a2', 's:op', 'rozmowa', 'wlasciciel', 'gotowe', NULL, 101, 101),
              ('b', 'v', 'b', 's:op', 'rozmowa', 'wlasciciel', 'pracuje', NULL, 102, NULL),
              ('c', 'w', 'c', 'jarvo', 'rozmowa', 'wlasciciel', 'pracuje', NULL, 103, NULL),
              ('d', 'u', 'd', 'web', 'rozmowa', 'wlasciciel', 'gotowe', NULL, 104, 105),
              ('e', 'u', 'e', 'web', 'rozmowa', 'wlasciciel', 'pracuje', NULL, 106, NULL);",
        );
        os(&mut z, 110.0);
        let opisy: Vec<String> = z.otwarte().unwrap().into_iter().map(|o| o.opis).collect();
        // pusta wiadomość właściciela nie zasłania zlecenia; agent bez wcześniejszej wiadomości właściciela pokazuje
        // to, co dostał; zlecenie od Operatora to praca, a nie automat
        assert_eq!(
            opisy,
            [
                "napraw audyt kodu",
                "[Strażnik CPU serwera, nie właściciel] Zatrzymaj",
                "[Operator] sprawdź wynik"
            ]
        );
    }

    /// Astra 319.4: automat, który po przerwie zaczyna własną pracę, nie dostaje opisu dawnego zlecenia właściciela.
    #[test]
    fn automat_po_przerwie_ma_wlasny_opis_a_ciag_automatow_opis_zlecenia() {
        let kat = tempfile::tempdir().unwrap();
        let mut z = Zbieracz::nowy(kat.path().to_path_buf());
        rozmowy(
            &z,
            "INSERT INTO wpisy VALUES ('a', 'przygotuj ofertę', NULL),
              ('b', '[Aktualizacje, nie właściciel] Rozstrzygnij sam sprawy z raportu', NULL),
              ('c', 'napraw audyt kodu', NULL), ('d', '[Automat Operatora, nie JARO] Pomocnik skończył', NULL),
              ('e', '[Kontrola stan-jarva, nie JARO] Nowy czerwony wiersz', NULL);
             INSERT INTO przebiegi VALUES ('a', 'w', 'a', 'jarvo', 'rozmowa', 'wlasciciel', 'gotowe', NULL, 100, 200),
              ('b', 'w', 'b', 'jarvo', 'rozmowa', 'wlasciciel', 'pracuje', NULL, 30000, NULL),
              ('c', 'v', 'c', 's:op', 'rozmowa', 'wlasciciel', 'gotowe', NULL, 100, 200),
              ('d', 'v', 'd', 's:op', 'rozmowa', 'wlasciciel', 'gotowe', NULL, 900, 1000),
              ('e', 'v', 'e', 's:op', 'rozmowa', 'wlasciciel', 'pracuje', NULL, 2000, NULL);",
        );
        os(&mut z, 30100.0);
        let opisy: Vec<String> = z.otwarte().unwrap().into_iter().map(|o| o.opis).collect();
        assert_eq!(
            opisy,
            [
                "napraw audyt kodu",
                "[Aktualizacje, nie właściciel] Rozstrzygnij sam sprawy z raportu"
            ]
        );
    }

    #[test]
    fn wiadomosc_automatu_nie_jest_podpisana_wlascicielem_takze_w_historii() {
        let kat = tempfile::tempdir().unwrap();
        let mut z = Zbieracz::nowy(kat.path().to_path_buf());
        rozmowy(
            &z,
            "INSERT INTO wpisy VALUES ('a', '[Strażnik CPU serwera, nie właściciel] Zatrzymaj', NULL), ('b', '[do Oli] cześć', NULL),
              ('c', '[Operator] Za 4 minuty restart bramy', NULL);
             INSERT INTO przebiegi VALUES ('a', 'w', 'a', 'jarvo', 'rozmowa', 'wlasciciel', 'gotowe', NULL, 100, 101),
              ('b', 'w', 'b', 'jarvo', 'rozmowa', 'wlasciciel', 'gotowe', NULL, 102, 103),
              ('c', 'w', 'c', 'jarvo', 'rozmowa', 'wlasciciel', 'gotowe', NULL, 104, 105);",
        );
        os(&mut z, 110.0);
        let zlecil = |z: &mut Zbieracz| -> Vec<String> {
            let db = z.baza().unwrap();
            let g = zablokuj(db.as_ref());
            g.prepare("SELECT zlecil FROM zadania ORDER BY start_at")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        assert_eq!(zlecil(&mut z), ["Strażnik CPU serwera", "JARO", "Operator"]);
        zablokuj(z.baza().unwrap().as_ref())
            .execute_batch("UPDATE zadania SET zlecil = 'JARO'; DELETE FROM stan WHERE klucz = 'nadawcy'")
            .unwrap();
        let mut z = Zbieracz::nowy(kat.path().to_path_buf());
        assert_eq!(zlecil(&mut z), ["Strażnik CPU serwera", "JARO", "Operator"]);
    }

    /// Neon 318.1: `jarvo skrypt wrzuc_do_kernel` zapisuje plik o nazwie „panel-…”, a wiadomość nie szła z panelu.
    #[test]
    fn wiadomosc_z_wrzuc_do_kernel_jest_na_osi_a_z_panelu_nie_wchodzi_drugi_raz() {
        let kat = tempfile::tempdir_in(std::env::var("HOME").unwrap()).unwrap();
        let p = |s: &str| kat.path().join(s);
        for k in ["jarvo/konfig", "op/skrzynka/zrobione", "op/sesje"] {
            fs::create_dir_all(p(k)).unwrap();
        }
        let op = serde_json::json!({"op": {"nazwa": "Operator", "skrzynka": p("op/skrzynka"),
            "panel": {"zaplecze": "omp", "sesje": p("op/sesje"), "sesja": "01a13b13-14db"}}});
        fs::write(p("jarvo/konfig/sesje.json"), op.to_string()).unwrap();
        for (plik, zrodlo, tekst) in [
            ("panel-p_1-r1.json", "reczne", "Od Jarva: sprawdź pomiar"),
            ("panel-p_2.json", "panel", "wiadomość z panelu"),
        ] {
            let d =
                serde_json::json!({"tekst": tekst, "czas": "2026-12-27 01:00:00", "zrodlo": zrodlo, "odpowiedz": "ok"});
            fs::write(p("op/skrzynka/zrobione").join(plik), d.to_string()).unwrap();
        }
        let mut z = Zbieracz::nowy(kat.path().to_path_buf());
        let tytuly: Vec<String> = os(&mut z, 2_000_000_000.0).into_iter().map(|w| w.0).collect();
        assert_eq!(tytuly, ["Od Jarva: sprawdź pomiar"]);
    }

    #[test]
    fn podagent_i_praca_w_tle_maja_wpis_od_startu_do_konca() {
        let kat = tempfile::tempdir().unwrap();
        let mut z = Zbieracz::nowy(kat.path().to_path_buf());
        let prace = |stan: &str| {
            let w = serde_json::json!([
                {"nazwa": "Render", "opis": "film", "stan": stan, "od": 100.0, "koniec": 180.0, "zasoby": ["flota-02", "model:opus"]},
                {"id": "w.7.120", "nazwa": "budowa", "stan": "pracuje", "od": 120.0}
            ]);
            vec![("op".to_owned(), w.as_array().unwrap().clone())]
        };
        z.prace = Some(prace("pracuje"));
        assert_eq!(
            os(&mut z, 130.0).iter().map(|w| w.1.as_str()).collect::<Vec<_>>(),
            ["w_toku", "w_toku"]
        );
        z.prace = Some(prace("gotowe"));
        let w = os(&mut z, 190.0);
        assert_eq!(
            (w[0].0.as_str(), w[0].1.as_str(), w[0].3),
            ("Render: film", "gotowe", Some(180.0))
        );
        assert_eq!(w[1].1, "w_toku");
        // runda bez listy niczego nie zamyka, a lista bez pracy mówi, że skończyła się poza nią
        assert_eq!(os(&mut z, 195.0)[1].1, "w_toku");
        z.prace = Some(Vec::new());
        assert_eq!(os(&mut z, 200.0)[1].1, "gotowe");
    }

    #[test]
    fn film_skonczonego_zadania_idzie_po_lzejsza_wersje() {
        let kat = tempfile::tempdir().unwrap();
        let mut z = Zbieracz::nowy(kat.path().to_path_buf());
        fs::create_dir_all(z.plik.parent().unwrap()).unwrap();
        let teraz = teraz_epoch();
        let kanban = Connection::open(&z.kanban_db).unwrap();
        kanban
            .execute_batch(&format!(
                "CREATE TABLE tasks (id TEXT, title TEXT, body TEXT, status TEXT, assignee TEXT, created_by TEXT, \
                 created_at INTEGER, completed_at INTEGER, result TEXT, session_id TEXT);
                 CREATE TABLE task_links (child_id TEXT, parent_id TEXT);
                 CREATE TABLE task_runs (id INTEGER, task_id TEXT, outcome TEXT, summary TEXT, error TEXT, ended_at REAL);
                 CREATE TABLE task_events (id INTEGER, task_id TEXT, created_at INTEGER);
                 CREATE TABLE task_attachments (task_id TEXT, stored_path TEXT);
                 INSERT INTO tasks VALUES
                   ('nowe', 'Film', '', 'done', 'wideo', 'user', {t}, {t}, 'Gotowe: /dane/z-wyniku.mp4', ''),
                   ('dawne', 'Film', '', 'done', 'wideo', 'user', {d}, {d}, 'Gotowe: /dane/dawny.mp4', ''),
                   ('trwa', 'Film', '', 'running', 'wideo', 'user', {t}, NULL, 'Robię /dane/w-toku.mp4', '');
                 INSERT INTO task_events VALUES (1, 'nowe', {t}), (2, 'dawne', {d}), (3, 'trwa', {t});
                 INSERT INTO task_attachments VALUES ('nowe', '/dane/kanban/moj film.mp4');",
                t = teraz as i64 - 5,
                d = teraz as i64 - 86400,
            ))
            .unwrap();
        assert_eq!(os(&mut z, teraz).len(), 3);
        let zlecone = crate::lekka::ZLECONE.lock().unwrap().clone();
        for (film, jest) in [
            ("/dane/z-wyniku.mp4", true),
            ("/dane/kanban/moj film.mp4", true),
            ("/dane/dawny.mp4", false),
            ("/dane/w-toku.mp4", false),
        ] {
            assert_eq!(zlecone.contains(film), jest, "{film}");
        }
    }

    #[test]
    fn stare_wpisy_osi_traca_klucz_takze_z_plikow_bazy() {
        let kat = tempfile::tempdir().unwrap();
        let plik = kat.path().join("os-floty.db");
        let klucz = wklejony_klucz();
        let tresc = format!("masz klucz {klucz}");
        {
            let conn = otworz_baze_glowna(&plik).unwrap();
            conn.execute("DELETE FROM stan", []).unwrap();
            conn.execute(
                "INSERT INTO zadania (id, rodzaj, agent, zlecil, kanal, tytul, prompt, stan, zmieniono_at, szukaj) \
                 VALUES ('a', 'omp', 'jarvo', 'JARO', 'telegram', ?1, ?1, 'gotowe', 1.0, ?1)",
                [&tresc],
            )
            .unwrap();
        }
        let conn = otworz_baze_glowna(&plik).unwrap();
        let (tytul, szukaj): (String, String) = conn
            .query_row("SELECT tytul, szukaj FROM zadania", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(tytul, "masz klucz [ukryte]");
        assert!(!szukaj.contains("q7"), "{szukaj}");
        for wpis in fs::read_dir(kat.path()).unwrap() {
            let bajty = fs::read(wpis.unwrap().path()).unwrap();
            assert!(!bajty.windows(6).any(|o| o == b"q7_x2k"));
        }
    }
}
