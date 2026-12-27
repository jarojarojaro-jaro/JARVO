//! Raporty rutyn (hq/plugin/raporty.py): archiwum raportów rutyn floty dla kanału „Aktualizacje”, bez Pythona.
//! Trasy: `GET /raporty`, `GET /raporty/kalendarz`, `POST /raporty/przeczytane` (Historia), `GET /aktualizacje`,
//! `GET /aktualizacje/{id}/wpisy`, `POST /aktualizacje/{id}`, `POST /aktualizacje/obejrzane` (lista redaktora),
//! `GET /aktualizacje/brief/{dzien}`, `POST /aktualizacje/brief` (poranny brief i jego archiwum); bez prefiksu wtyczki, rodzic dokłada prefiks i wewnętrzne uwierzytelnienie.
//! Streszczenie raportu i parsowanie zapisu przebiegu crona są w podmodule `streszczenie`.

mod redaktor;
mod streszczenie;

use crate::cialo;
use crate::pliki::{MSG_MISSING, blad_pola, parametry_zapytania};
use crate::przypomnienia::{self, Zadanie};
use crate::zbieracz::TEKST_MAKS;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, Once};
use std::time::{Duration, UNIX_EPOCH};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone};
use jarvo_fundament::json;
use jarvo_fundament::otoczenie::Proces;
use jarvo_fundament::system;
use jarvo_fundament::tekst;
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_sciezki;
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{Map, Value};

const RUNDA_S: f64 = 30.0;
const LIMIT: i64 = 40;
const LIMIT_MAKS: i64 = 100;
const KALENDARZ_OKNO_S: f64 = 62.0 * 86400.0;
const KALENDARZ_MAKS: i64 = 5000;
/// Raport z rozstrzygnięciem redaktora (`los`: sprawa, powtorka, reszta albo brak).
const WYBOR: &str = "SELECT raporty.*, (SELECT los FROM losy WHERE raport_id = raporty.id) AS los FROM raporty";
/// Wyniki zadań i końce prac: w rozmowach już stoją jako własne wpisy, więc raporty do rozmów i oś floty ich nie biorą.
pub(crate) const BEZ_PRAC: &str = "rodzaj NOT IN ('karta', 'praca')";
const RODZAJ_GLOWNY: &str = "jarvo-daily-brief";
const ARCHIWUM_PL: &str = "Archiwum raportów jest niedostępne.";
const ARCHIWUM_EN: &str = "The report archive is unavailable.";
const SCHEMAT: &str = r#"
CREATE TABLE IF NOT EXISTS raporty (
  id TEXT PRIMARY KEY, profil TEXT NOT NULL, rodzaj TEXT NOT NULL, nazwa TEXT NOT NULL, ts REAL NOT NULL,
  tekst TEXT NOT NULL, blad INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS raporty_ts ON raporty (ts DESC);
CREATE INDEX IF NOT EXISTS raporty_zadanie ON raporty (profil, rodzaj, ts DESC, id DESC);
CREATE TABLE IF NOT EXISTS widziane (id TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS do_rozmow (id TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS stan (klucz TEXT PRIMARY KEY, wartosc TEXT NOT NULL);
"#;

/// Krótka nazwa do Aktualizacji: nazwa agenta wersalikami (HACKER, STEVEJOBS, WORKOUT…), u Jarva „PORANNY BRIEF”
/// dla porannego briefu i „JARVO” dla pozostałych rutyn.
pub(crate) fn nazwa_raportu(profil: &str, rodzaj: &str) -> String {
    if rodzaj == RODZAJ_GLOWNY {
        return "PORANNY BRIEF".to_owned();
    }
    let mut p = system::py_strip(profil).to_owned();
    if let Some(reszta) = p.strip_prefix("jarvo-") {
        p = reszta.to_owned();
    }
    let baza = if p.is_empty() && rodzaj.is_empty() {
        "JARVO".to_owned()
    } else if p.is_empty() {
        rodzaj.to_owned()
    } else {
        p
    };
    baza.to_uppercase()
}

/// Klucz grupy filtra i kalendarza: poranny brief osobno, reszta po profilu agenta (bez dubli tej samej nazwy).
pub(crate) fn grupa_raportu(profil: &str, rodzaj: &str) -> String {
    if rodzaj == RODZAJ_GLOWNY {
        return RODZAJ_GLOWNY.to_owned();
    }
    let p = system::py_strip(profil);
    if p.is_empty() { rodzaj.to_owned() } else { p.to_owned() }
}

/// `ZADANIE.match(s)` z raporty.py (`^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$`; Python `$` dopuszcza końcowy `\n`).
fn zadanie_pasuje(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    let mut znaki = s.chars();
    let Some(pierwszy) = znaki.next() else {
        return false;
    };
    if !pierwszy.is_ascii_alphanumeric() {
        return false;
    }
    let mut dlugosc = 1usize;
    for c in znaki {
        if !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')) {
            return false;
        }
        dlugosc += 1;
        if dlugosc > 128 {
            return false;
        }
    }
    true
}

/// `Path.read_text()` w trybie tekstowym: uniwersalne końce linii (`\r\n` i `\r` → `\n`).
fn normalizuj_konce_linii(s: &str) -> String {
    if !s.contains('\r') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut znaki = s.chars().peekable();
    while let Some(c) = znaki.next() {
        if c == '\r' {
            if znaki.peek() == Some(&'\n') {
                znaki.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

fn tekst_z<'a>(v: &'a Value, klucz: &str) -> &'a str {
    v.get(klucz).and_then(Value::as_str).unwrap_or("")
}

fn czas_teraz() -> f64 {
    match crate::teraz().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn lokalny_poczatek(data: NaiveDate) -> f64 {
    let polnoc = data.and_hms_opt(0, 0, 0).expect("północ");
    if let Some(dt) = Local
        .from_local_datetime(&polnoc)
        .earliest()
        .or_else(|| Local.from_local_datetime(&polnoc).latest())
    {
        return dt.timestamp() as f64;
    }
    let po = data.and_hms_opt(1, 0, 0).expect("1:00");
    Local.from_local_datetime(&po).earliest().map_or_else(
        || polnoc.and_utc().timestamp() as f64,
        |dt| dt.timestamp() as f64 - 3600.0,
    )
}

/// Północ dnia `ts` i następna północ w czasie lokalnym serwera (zmiana czasu: lokalny czas dla obu dat).
/// Dzień lokalny „RRRR-MM-DD”.
fn dzien_iso(ts: f64) -> String {
    DateTime::from_timestamp(ts as i64, 0)
        .map(|d| d.with_timezone(&Local).format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

fn granice_dnia(ts: f64) -> (f64, f64) {
    let sekundy = ts.trunc() as i64;
    let dt = DateTime::from_timestamp(sekundy, 0)
        .unwrap_or_else(|| DateTime::from_timestamp(0, 0).expect("1970"))
        .with_timezone(&Local);
    let data = NaiveDate::from_ymd_opt(dt.year(), dt.month(), dt.day())
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(1970, 1, 1).expect("1970"));
    let nastepny = data.succ_opt().unwrap_or(data);
    (lokalny_poczatek(data), lokalny_poczatek(nastepny))
}

pub(crate) fn mtime_ns(meta: &std::fs::Metadata) -> i128 {
    let Ok(czas) = meta.modified() else {
        return 0;
    };
    match czas.duration_since(UNIX_EPOCH) {
        Ok(d) => i128::from(d.as_secs()) * 1_000_000_000 + i128::from(d.subsec_nanos()),
        Err(e) => {
            let d = e.duration();
            -(i128::from(d.as_secs()) * 1_000_000_000 + i128::from(d.subsec_nanos()))
        }
    }
}

fn mtime_f64(meta: &std::fs::Metadata) -> f64 {
    let Ok(czas) = meta.modified() else {
        return 0.0;
    };
    match czas.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn py_min(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

fn py_max(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

fn repr_float_py(x: f64) -> String {
    if x.is_nan() {
        "nan".to_owned()
    } else if x == f64::INFINITY {
        "inf".to_owned()
    } else if x == f64::NEG_INFINITY {
        "-inf".to_owned()
    } else {
        json::repr_float(x)
    }
}

fn zwij_puste_linie(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut nowe = 0usize;
    let dopisz = |out: &mut String, nowe: &mut usize| {
        if *nowe >= 3 {
            out.push_str("\n\n");
        } else {
            out.extend(std::iter::repeat_n('\n', *nowe));
        }
        *nowe = 0;
    };
    for c in s.chars() {
        if c == '\n' {
            nowe += 1;
        } else {
            if nowe > 0 {
                dopisz(&mut out, &mut nowe);
            }
            out.push(c);
        }
    }
    if nowe > 0 {
        dopisz(&mut out, &mut nowe);
    }
    out
}

#[derive(Debug)]
pub(crate) enum BladArchiwum {
    Sqlite(rusqlite::Error),
    Inne(String),
}

impl fmt::Display for BladArchiwum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(e) => write!(f, "{e}"),
            Self::Inne(e) => write!(f, "{e}"),
        }
    }
}

impl BladArchiwum {
    fn czy_sqlite(&self) -> bool {
        matches!(self, Self::Sqlite(_))
    }
}

impl From<rusqlite::Error> for BladArchiwum {
    fn from(blad: rusqlite::Error) -> Self {
        Self::Sqlite(blad)
    }
}

#[derive(Default)]
struct Wnetrze {
    db: Option<Connection>,
    katalogi: HashMap<PathBuf, (i128, u64)>,
    runda_at: f64,
}

struct Wiersz {
    id: String,
    profil: String,
    rodzaj: String,
    ts: f64,
    tekst: String,
    blad: i64,
    los: Option<String>,
    streszczenie: Value,
}

/// Archiwum raportów rutyn w `<jarvo>/state/raporty.db` (Archiwum z raporty.py). `archiwum(home)` podłącza
/// `crate::utajnij` jak `plugin_api.py`.
pub(crate) struct Archiwum {
    dane: PathBuf,
    plik: PathBuf,
    utajnij: Box<dyn Fn(&str) -> String + Send + Sync>,
    zegar: Box<dyn Fn() -> f64 + Send + Sync>,
    wewn: Mutex<Wnetrze>,
}

impl fmt::Debug for Archiwum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Archiwum")
            .field("dane", &self.dane)
            .field("plik", &self.plik)
            .finish_non_exhaustive()
    }
}

impl Archiwum {
    pub(crate) fn z_parametrami<U, Z>(dane: PathBuf, plik: PathBuf, utajnij: U, zegar: Z) -> Self
    where
        U: Fn(&str) -> String + Send + Sync + 'static,
        Z: Fn() -> f64 + Send + Sync + 'static,
    {
        let dane = system::pathlib(dane.as_os_str());
        let plik = system::pathlib(plik.as_os_str());
        Self {
            dane,
            plik,
            utajnij: Box::new(utajnij),
            zegar: Box::new(zegar),
            wewn: Mutex::new(Wnetrze::default()),
        }
    }

    pub(crate) fn zegar(&self) -> f64 {
        let zegar: &dyn Fn() -> f64 = &*self.zegar;
        zegar()
    }

    fn blokada(&self) -> MutexGuard<'_, Wnetrze> {
        self.wewn.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ------------------------------------------------------------------------------------------- baza
    fn otworz_baze(&self) -> Result<Connection, BladArchiwum> {
        if let Some(rodzic) = self.plik.parent()
            && !rodzic.as_os_str().is_empty()
        {
            std::fs::create_dir_all(rodzic).map_err(|e| BladArchiwum::Inne(e.to_string()))?;
        }
        let flagi = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let db = Connection::open_with_flags(&self.plik, flagi)?;
        db.busy_timeout(Duration::from_secs(5))?;
        // jak pozostałe bazy panelu: lista czyta swoją migawkę, a zapisy na nią nie czekają
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        db.execute_batch(SCHEMAT)?;
        db.execute_batch(redaktor::SCHEMAT)?;
        db.execute_batch(redaktor::SCHEMAT_BRIEFOW)?;
        let mut kolumny = HashSet::new();
        {
            let mut stmt = db.prepare("PRAGMA table_info(raporty)")?;
            let wiersze = stmt.query_map([], |r| r.get::<_, String>(1))?;
            for k in wiersze {
                kolumny.insert(k?);
            }
        }
        if !kolumny.contains("streszczenie") {
            db.execute("ALTER TABLE raporty ADD COLUMN streszczenie TEXT", [])?;
        }
        if !kolumny.contains("sesja") {
            db.execute_batch(
                "ALTER TABLE raporty ADD COLUMN sesja TEXT;
                 ALTER TABLE raporty ADD COLUMN jednorazowa INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        self.przenies_brief(&db)?;
        Ok(db)
    }

    fn baza<'a>(&self, db: &'a mut Option<Connection>) -> Result<&'a Connection, BladArchiwum> {
        if db.is_none() {
            *db = Some(self.otworz_baze()?);
        }
        Ok(db.as_ref().expect("baza otwarta"))
    }

    fn uaktualnij_streszczenie(&self, db: &Connection, w: &mut Wiersz) -> Result<(), BladArchiwum> {
        let aktualna = w.streszczenie.get("w").and_then(Value::as_f64) == Some(streszczenie::WERSJA as f64);
        if aktualna {
            return Ok(());
        }
        let zapis = streszczenie::zapis(&w.tekst, w.blad != 0);
        db.execute(
            "UPDATE raporty SET streszczenie = ? WHERE id = ?",
            rusqlite::params![zapis.as_str(), w.id.as_str()],
        )?;
        w.streszczenie = serde_json::from_str(&zapis).unwrap_or_else(|_| Value::Object(Map::new()));
        Ok(())
    }

    fn przeczytane_do(&self, db: &Connection) -> Result<f64, BladArchiwum> {
        let wartosc: Option<String> = db
            .query_row("SELECT wartosc FROM stan WHERE klucz = 'przeczytane_do'", [], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(wartosc
            .and_then(|t| json::parsuj::<f64>(&t).or_else(|| cialo::parsuj_float_pydantic(&t)))
            .unwrap_or(0.0))
    }

    fn pobierz_wiersze(db: &Connection, sql: &str, arg: &[SqlValue]) -> Result<Vec<Wiersz>, BladArchiwum> {
        let mut stmt = db.prepare(sql)?;
        let wiersze = stmt.query_map(rusqlite::params_from_iter(arg.iter()), |r| {
            let streszczenie_tekst: Option<String> = r.get("streszczenie")?;
            let streszczenie = streszczenie_tekst
                .as_deref()
                .filter(|t| !t.is_empty())
                .and_then(|t| serde_json::from_str::<Value>(t).ok())
                .unwrap_or_else(|| Value::Object(Map::new()));
            Ok(Wiersz {
                id: r.get("id")?,
                profil: r.get("profil")?,
                rodzaj: r.get("rodzaj")?,
                ts: r.get("ts")?,
                tekst: r.get("tekst")?,
                blad: r.get("blad")?,
                los: r.get("los")?,
                streszczenie,
            })
        })?;
        let mut wynik = Vec::new();
        for w in wiersze {
            wynik.push(w?);
        }
        Ok(wynik)
    }

    fn wiersze(&self, db: &Connection, sql: &str, arg: &[SqlValue]) -> Result<Vec<Wiersz>, BladArchiwum> {
        let mut wynik = Self::pobierz_wiersze(db, sql, arg)?;
        for w in &mut wynik {
            self.uaktualnij_streszczenie(db, w)?;
        }
        Ok(wynik)
    }

    fn rodzaje(&self, db: &Connection) -> Result<Value, BladArchiwum> {
        let omp = self.profile_omp();
        struct Grupa {
            techniczny: bool,
            klucz: String,
            rodzaj: String,
            nazwa: String,
            liczba: i64,
            ostatni: f64,
        }
        let mut grupy: Vec<Grupa> = Vec::new();
        {
            let mut stmt = db.prepare(
                "SELECT profil, rodzaj, COUNT(*) AS liczba, MAX(ts) AS ostatni FROM raporty \
                 GROUP BY profil, rodzaj",
            )?;
            let wiersze = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, f64>(3)?,
                ))
            })?;
            for w in wiersze {
                let (profil, rodzaj, liczba, ostatni) = w?;
                let klucz = grupa_raportu(&profil, &rodzaj);
                let techniczny = rodzaj == "praca" && omp.contains(&profil);
                if let Some(g) = grupy.iter_mut().find(|g| g.klucz == klucz) {
                    g.techniczny &= techniczny;
                    g.liczba += liczba;
                    if ostatni > g.ostatni {
                        g.ostatni = ostatni;
                    }
                } else {
                    grupy.push(Grupa {
                        techniczny,
                        nazwa: nazwa_raportu(&profil, &rodzaj),
                        rodzaj: klucz.clone(),
                        klucz,
                        liczba,
                        ostatni,
                    });
                }
            }
        }
        grupy.sort_by(|a, b| b.ostatni.partial_cmp(&a.ostatni).unwrap_or(std::cmp::Ordering::Equal));
        let out: Vec<Value> = grupy
            .into_iter()
            .map(|g| {
                let mut m = Map::new();
                m.insert("rodzaj".to_owned(), Value::String(g.rodzaj));
                m.insert("nazwa".to_owned(), Value::String(g.nazwa));
                m.insert("liczba".to_owned(), Value::from(g.liczba));
                m.insert("ostatni".to_owned(), Value::from(g.ostatni));
                m.insert("techniczny".to_owned(), Value::Bool(g.techniczny));
                Value::Object(m)
            })
            .collect();
        Ok(Value::Array(out))
    }

    /// Końce prac pomocników sesji omp z czasu, gdy jeszcze były wpisami: widać je dopiero po wybraniu ich filtra.
    fn bez_technicznych(&self) -> (String, Vec<SqlValue>) {
        (
            "NOT (rodzaj = 'praca' AND profil IN (SELECT value FROM json_each(?)))".to_owned(),
            vec![SqlValue::Text(serde_json::json!(self.profile_omp()).to_string())],
        )
    }

    fn filtr_rodzaju(rodzaj: &str) -> (String, Vec<SqlValue>) {
        if rodzaj == RODZAJ_GLOWNY {
            ("rodzaj = ?".to_owned(), vec![SqlValue::Text(rodzaj.to_owned())])
        } else {
            (
                "(rodzaj = ? OR (profil = ? AND rodzaj != ?))".to_owned(),
                vec![
                    SqlValue::Text(rodzaj.to_owned()),
                    SqlValue::Text(rodzaj.to_owned()),
                    SqlValue::Text(RODZAJ_GLOWNY.to_owned()),
                ],
            )
        }
    }

    // ------------------------------------------------------------------------------------------- zbieranie
    /// Katalogi profili z rutynami: (nazwa, ścieżka).
    fn profile_rutyn(&self) -> Vec<(String, PathBuf)> {
        let profiles = self.dane.join("profiles");
        let Ok(wejscie) = std::fs::read_dir(&profiles) else {
            return Vec::new();
        };
        let mut profile_dirs: Vec<(String, PathBuf)> = wejscie
            .filter_map(Result::ok)
            .filter_map(|e| Some((e.file_name().to_str()?.to_owned(), e.path())))
            .filter(|(nazwa, p)| !nazwa.starts_with('.') && p.join("cron").join("output").is_dir())
            .collect();
        profile_dirs.sort();
        profile_dirs
    }

    fn katalogi_zadan(profile: &[(String, PathBuf)]) -> Vec<(String, PathBuf)> {
        let mut out = Vec::new();
        for (profil, wyjscie) in profile {
            let output = wyjscie.join("cron").join("output");
            let Ok(wejscie) = std::fs::read_dir(&output) else {
                continue;
            };
            let mut katy: Vec<PathBuf> = wejscie
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_dir() && p.file_name().and_then(|n| n.to_str()).is_some_and(zadanie_pasuje))
                .collect();
            katy.sort();
            for kat in katy {
                out.push((profil.clone(), kat));
            }
        }
        out
    }

    fn pliki_md(kat: &Path) -> Vec<PathBuf> {
        let Ok(wejscie) = std::fs::read_dir(kat) else {
            return Vec::new();
        };
        let mut pliki: Vec<PathBuf> = wejscie
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| !n.starts_with('.') && n.ends_with(".md"))
            })
            .collect();
        pliki.sort();
        pliki
    }

    pub(crate) fn zbierz(&self) -> Result<Vec<Value>, BladArchiwum> {
        let mut nowe: Vec<Value> = Vec::new();
        let mut guard = self.blokada();
        if guard.db.is_none() {
            guard.db = Some(self.otworz_baze()?);
        }
        let Wnetrze { db, katalogi, .. } = &mut *guard;
        let polaczenie = db.as_ref().expect("baza otwarta");
        let profile = self.profile_rutyn();
        let zadania: HashMap<String, HashMap<String, Zadanie>> = profile
            .iter()
            .map(|(profil, kat)| (profil.clone(), przypomnienia::zadania(kat)))
            .collect();
        for (profil, kat) in Self::katalogi_zadan(&profile) {
            let Ok(meta) = std::fs::metadata(&kat) else {
                continue;
            };
            let znak = (mtime_ns(&meta), meta.len());
            if katalogi.get(&kat) == Some(&znak) {
                continue;
            }
            let Some(nazwa_kat) = kat.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            let pliki = Self::pliki_md(&kat);
            let ids: Vec<String> = pliki
                .iter()
                .map(|p| {
                    let stem = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .and_then(|n| n.strip_suffix(".md"))
                        .unwrap_or("");
                    format!("{profil}/{nazwa_kat}/{stem}")
                })
                .collect();
            let znane: HashSet<String> = if ids.is_empty() {
                HashSet::new()
            } else {
                let placeholders = std::iter::repeat_n("?", ids.len()).collect::<Vec<_>>().join(",");
                let sql = format!("SELECT id FROM widziane WHERE id IN ({placeholders})");
                let mut stmt = polaczenie.prepare(&sql)?;
                let wiersze = stmt.query_map(rusqlite::params_from_iter(ids.iter()), |r| r.get::<_, String>(0))?;
                let mut zbior = HashSet::new();
                for w in wiersze {
                    zbior.insert(w?);
                }
                zbior
            };
            let mut komplet = true;
            for (p, rid) in pliki.iter().zip(ids.iter()) {
                if znane.contains(rid) {
                    continue;
                }
                let Ok(bajty) = std::fs::read(p) else {
                    komplet = false;
                    continue;
                };
                let Ok(meta) = std::fs::metadata(p) else {
                    komplet = false;
                    continue;
                };
                let surowa = String::from_utf8_lossy(&bajty);
                let tresc = normalizuj_konce_linii(&surowa);
                let ts = mtime_f64(&meta);
                if tresc.is_empty() {
                    komplet = false;
                    continue;
                }
                let zadanie = zadania.get(&profil).and_then(|z| z.get(&nazwa_kat));
                let r = streszczenie::raport(&tresc).or_else(|| {
                    zadanie
                        .filter(|z| z.jednorazowe)
                        .and_then(|z| streszczenie::nic_nowego(&tresc, &z.nazwa))
                });
                // „widziane” i sam raport razem: przerwany zapis (zajęta baza) wraca w następnej rundzie
                let zapis = polaczenie.unchecked_transaction()?;
                zapis.execute(
                    "INSERT OR IGNORE INTO widziane (id) VALUES (?)",
                    rusqlite::params![rid.as_str()],
                )?;
                let Some(r) = r else {
                    zapis.commit()?;
                    continue;
                };
                let nazwa_oryg = r.get("nazwa").and_then(Value::as_str).unwrap_or("");
                let tekst_oryg = r.get("tekst").and_then(Value::as_str).unwrap_or("");
                let blad = r.get("blad").is_some_and(json::prawdziwa);
                let nazwa = if nazwa_oryg.is_empty() { &nazwa_kat } else { nazwa_oryg };
                let raport = self.wpisz(&zapis, rid, nazwa, ts, tekst_oryg, blad, zadanie)?;
                zapis.commit()?;
                nowe.extend(raport);
            }
            if komplet {
                katalogi.insert(kat, znak);
            }
        }
        let teraz = self.zegar();
        for (profil, kat) in &profile {
            // zajęta baza wykonań nie zatrzymuje raportów: następna runda sprawdzi jeszcze raz
            for p in przypomnienia::przepadle(kat, &zadania[profil], teraz).unwrap_or_default() {
                let rid = format!("{profil}/{}/{}", p.zadanie, p.klucz);
                let zapis = polaczenie.unchecked_transaction()?;
                let nowy = zapis.execute(
                    "INSERT OR IGNORE INTO widziane (id) VALUES (?)",
                    rusqlite::params![rid.as_str()],
                )?;
                if nowy > 0 {
                    let zadanie = zadania[profil].get(&p.zadanie);
                    let raport = self.wpisz(&zapis, &rid, &p.nazwa, teraz, &p.powod, true, zadanie)?;
                    zapis.commit()?;
                    nowe.extend(raport);
                }
            }
        }
        Ok(nowe)
    }

    /// Powtórka zostaje w archiwum, ale nie budzi redaktora, rozmowy ani strumienia.
    /// Porównujemy z ostatnim wynikiem tego zadania, nie ze wszystkimi: powrót awarii to zmiana.
    #[allow(clippy::too_many_arguments)]
    fn wpisz(
        &self,
        db: &Connection,
        rid: &str,
        nazwa: &str,
        ts: f64,
        tekst: &str,
        blad: bool,
        zadanie: Option<&Zadanie>,
    ) -> Result<Option<Value>, BladArchiwum> {
        let mut czesci = rid.splitn(3, '/');
        let (profil, rodzaj) = (czesci.next().unwrap_or(""), czesci.next().unwrap_or(""));
        let utajnij: &dyn Fn(&str) -> String = &*self.utajnij;
        let tekst: String = utajnij(tekst).chars().take(TEKST_MAKS).collect();
        let zapis = streszczenie::zapis(&tekst, blad);
        let jednorazowa = zadanie.is_some_and(|z| z.jednorazowe);
        let sesja = zadanie.and_then(|z| z.sesja.as_deref());
        // Przypomnienie zamówione w rozmowie ma wrócić nawet tymi samymi słowami.
        let powtorka = !jednorazowa
            && sesja.is_none()
            && rodzaj != RODZAJ_GLOWNY
            && db
                .query_row(
                    "SELECT blad, tekst FROM raporty WHERE profil = ? AND rodzaj = ? AND sesja IS ? \
                     ORDER BY ts DESC, id DESC LIMIT 1",
                    rusqlite::params![profil, rodzaj, sesja],
                    |r| {
                        let stary: String = r.get(1)?;
                        Ok(blad == r.get::<_, bool>(0)? && streszczenie::ten_sam_wynik(&stary, &tekst))
                    },
                )
                .optional()?
                .unwrap_or(false);
        db.execute(
            "INSERT OR IGNORE INTO raporty (id, profil, rodzaj, nazwa, ts, tekst, blad, streszczenie, sesja, jednorazowa) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            rusqlite::params![
                rid,
                profil,
                rodzaj,
                nazwa,
                ts,
                tekst.as_str(),
                blad,
                zapis.as_str(),
                sesja,
                jednorazowa,
            ],
        )?;
        if powtorka {
            db.execute(
                "INSERT INTO losy (raport_id, los, at) VALUES (?, 'powtorka', ?)",
                rusqlite::params![rid, ts],
            )?;
            return Ok(None);
        }
        db.execute(
            "INSERT OR IGNORE INTO do_rozmow (id) VALUES (?)",
            rusqlite::params![rid],
        )?;
        Ok(Some(serde_json::json!({
            "id": rid, "profil": profil, "rodzaj": rodzaj, "nazwa": nazwa, "ts": ts,
            "tekst": tekst, "blad": blad, "streszczenie": zapis,
        })))
    }

    /// Raporty od podanej chwili w kształcie dla wątków rozmów (po starcie panelu; wpisane już wracają bez zmian).
    pub(crate) fn dla_rozmow_od(&self, od: f64) -> Result<Vec<Value>, BladArchiwum> {
        let mut wewn = self.blokada();
        if wewn.db.is_none() && !self.plik.exists() {
            return Ok(Vec::new());
        }
        let db = self.baza(&mut wewn.db)?;
        let wybor = format!(
            "WHERE r.ts >= ? AND r.{BEZ_PRAC} \
             AND NOT EXISTS (SELECT 1 FROM losy WHERE raport_id = r.id AND los = 'powtorka')"
        );
        raporty_dla_rozmow(db, &wybor, &[SqlValue::Real(od)])
    }

    /// Wątek tła silnika: zbiera co RUNDA_S; zwraca {nieprzeczytane, nowe: [{id, rodzaj, nazwa, ts}]} albo None.
    /// `po_nowych` dostaje pełne nowe raporty (z profilem i treścią): silnik wpisuje je do wątków rozmówców;
    /// `true` = wpisane (usuwa `do_rozmow`), `false` = ponów w następnej rundzie.
    pub(crate) fn runda(&self, po_nowych: PoNowych<'_>) -> Result<Option<Value>, BladArchiwum> {
        let teraz = self.zegar();
        {
            let mut wewn = self.blokada();
            if teraz - wewn.runda_at < RUNDA_S {
                return Ok(None);
            }
            wewn.runda_at = teraz;
        }
        let nowe = self.zbierz()?;
        self.zbierz_prace()?;
        if let Some(po_nowych) = po_nowych {
            let oczekujace = {
                let mut wewn = self.blokada();
                let db = self.baza(&mut wewn.db)?;
                raporty_dla_rozmow(db, "JOIN do_rozmow d ON d.id = r.id", &[])?
            };
            if !oczekujace.is_empty() && po_nowych(&oczekujace) {
                let mut wewn = self.blokada();
                let db = self.baza(&mut wewn.db)?;
                for r in &oczekujace {
                    let id = tekst_z(r, "id");
                    db.execute("DELETE FROM do_rozmow WHERE id = ?", rusqlite::params![id])?;
                }
            }
        }
        if nowe.is_empty() {
            return Ok(None);
        }
        let licznik = self.licznik()?;
        let nieprzeczytane = licznik.get("nieprzeczytane").cloned().unwrap_or_else(|| Value::from(0));
        let lista: Vec<Value> = nowe
            .iter()
            .map(|r| {
                let mut m = Map::new();
                let id = tekst_z(r, "id").to_owned();
                let rodzaj = tekst_z(r, "rodzaj").to_owned();
                let nazwa = nazwa_raportu(tekst_z(r, "profil"), &rodzaj);
                m.insert("id".to_owned(), Value::String(id));
                m.insert("rodzaj".to_owned(), Value::String(rodzaj));
                m.insert("nazwa".to_owned(), Value::String(nazwa));
                m.insert("ts".to_owned(), r.get("ts").cloned().unwrap_or(Value::Null));
                Value::Object(m)
            })
            .collect();
        let mut wynik = Map::new();
        wynik.insert("nieprzeczytane".to_owned(), nieprzeczytane);
        wynik.insert("nowe".to_owned(), Value::Array(lista));
        Ok(Some(Value::Object(wynik)))
    }

    // ------------------------------------------------------------------------------------------- odczyt
    pub(crate) fn licznik(&self) -> Result<Value, BladArchiwum> {
        let mut wewn = self.blokada();
        if wewn.db.is_none() && !self.plik.exists() {
            let mut m = Map::new();
            m.insert("nieprzeczytane".to_owned(), Value::from(0i64));
            m.insert("przeczytane_do".to_owned(), Value::from(0.0f64));
            return Ok(Value::Object(m));
        }
        let db = self.baza(&mut wewn.db)?;
        let nieprzeczytane = self.nieobejrzane(db)?;
        let przeczytane_do = self.przeczytane_do(db)?;
        let mut m = Map::new();
        m.insert("nieprzeczytane".to_owned(), Value::from(nieprzeczytane));
        m.insert("przeczytane_do".to_owned(), Value::from(przeczytane_do));
        Ok(Value::Object(m))
    }

    pub(crate) fn lista(
        &self,
        rodzaj: Option<&str>,
        przed: Option<f64>,
        od: Option<f64>,
        limit: i64,
    ) -> Result<Value, BladArchiwum> {
        let limit = limit.clamp(1, LIMIT_MAKS);
        let (wiersze, granica, rodzaje, nieprzeczytane, sasiedzi) = {
            let mut wewn = self.blokada();
            if wewn.db.is_none() && !self.plik.exists() {
                let mut m = Map::new();
                m.insert("raporty".to_owned(), Value::Array(Vec::new()));
                m.insert("rodzaje".to_owned(), Value::Array(Vec::new()));
                m.insert("nieprzeczytane".to_owned(), Value::from(0i64));
                m.insert("przeczytane_do".to_owned(), Value::from(0.0f64));
                return Ok(Value::Object(m));
            }
            let db = self.baza(&mut wewn.db)?;
            let mut gdzie: Vec<String> = Vec::new();
            let mut arg: Vec<SqlValue> = Vec::new();
            let (warunek, tyl) = match rodzaj.filter(|r| !r.is_empty()) {
                Some(r) => Self::filtr_rodzaju(r),
                None => self.bez_technicznych(),
            };
            gdzie.push(warunek.clone());
            arg.extend(tyl.iter().cloned());
            if let Some(p) = przed {
                gdzie.push("ts < ?".to_owned());
                arg.push(SqlValue::Real(p));
            }
            if let Some(o) = od {
                gdzie.push("ts >= ?".to_owned());
                arg.push(SqlValue::Real(o));
            }
            let mut sql = String::from(WYBOR);
            sql.push_str(" WHERE ");
            sql.push_str(&gdzie.join(" AND "));
            sql.push_str(" ORDER BY ts DESC, id DESC LIMIT ?");
            arg.push(SqlValue::Integer(limit));
            let wiersze = self.wiersze(db, &sql, &arg)?;
            let granica = self.przeczytane_do(db)?;
            let rodzaje = self.rodzaje(db)?;
            let nieprzeczytane = self.nieobejrzane(db)?;
            let mut sasiedzi: Vec<(&'static str, Value)> = Vec::new();
            if let Some(o) = od {
                let mut arg_pop = vec![SqlValue::Real(o)];
                arg_pop.extend(tyl.iter().cloned());
                let sql_pop = format!("SELECT MAX(ts) FROM raporty WHERE ts < ? AND {warunek}");
                let poprzedni: Option<f64> =
                    db.query_row(&sql_pop, rusqlite::params_from_iter(arg_pop.iter()), |r| r.get(0))?;
                sasiedzi.push((
                    "poprzedni",
                    match poprzedni {
                        Some(ts) => Value::from(ts),
                        None => Value::Null,
                    },
                ));
                if let Some(p) = przed {
                    let mut arg_nas = vec![SqlValue::Real(p)];
                    arg_nas.extend(tyl);
                    let sql_nas = format!("SELECT MIN(ts) FROM raporty WHERE ts >= ? AND {warunek}");
                    let nastepny: Option<f64> =
                        db.query_row(&sql_nas, rusqlite::params_from_iter(arg_nas.iter()), |r| r.get(0))?;
                    sasiedzi.push((
                        "nastepny",
                        match nastepny {
                            Some(ts) => Value::from(ts),
                            None => Value::Null,
                        },
                    ));
                }
            }
            (wiersze, granica, rodzaje, nieprzeczytane, sasiedzi)
        };
        let raporty: Vec<Value> = wiersze.iter().map(|w| do_widoku(w, granica)).collect();
        let mut wynik = Map::new();
        wynik.insert("raporty".to_owned(), Value::Array(raporty));
        wynik.insert("rodzaje".to_owned(), rodzaje);
        wynik.insert("nieprzeczytane".to_owned(), Value::from(nieprzeczytane));
        wynik.insert("przeczytane_do".to_owned(), Value::from(granica));
        for (k, v) in sasiedzi {
            wynik.insert(k.to_owned(), v);
        }
        Ok(Value::Object(wynik))
    }

    pub(crate) fn kalendarz(&self, od: f64, do_: f64) -> Result<Value, BladArchiwum> {
        let omp = self.profile_omp();
        let (wpisy, rodzaje, briefy, ostatni_brief) = {
            let mut wewn = self.blokada();
            if wewn.db.is_none() && !self.plik.exists() {
                let mut m = Map::new();
                m.insert("wpisy".to_owned(), Value::Array(Vec::new()));
                m.insert("briefy".to_owned(), Value::Array(Vec::new()));
                m.insert("rodzaje".to_owned(), Value::Array(Vec::new()));
                m.insert("ostatni_brief".to_owned(), Value::Null);
                return Ok(Value::Object(m));
            }
            let db = self.baza(&mut wewn.db)?;
            let granica = self.przeczytane_do(db)?;
            let mut wpisy: Vec<Value> = Vec::new();
            {
                let mut stmt = db.prepare(
                    "SELECT profil, ts, rodzaj, blad, \
                     NOT EXISTS (SELECT 1 FROM losy WHERE raport_id = raporty.id AND los = 'powtorka') \
                     FROM raporty WHERE ts >= ? AND ts < ? \
                     ORDER BY ts LIMIT ?",
                )?;
                let wiersze = stmt.query_map(rusqlite::params![od, do_, KALENDARZ_MAKS], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, f64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, bool>(4)?,
                    ))
                })?;
                for w in wiersze {
                    let (profil, ts, rodzaj, blad, zmiana) = w?;
                    let mut m = Map::new();
                    m.insert("ts".to_owned(), Value::from(ts));
                    m.insert("rodzaj".to_owned(), Value::String(grupa_raportu(&profil, &rodzaj)));
                    m.insert("nowy".to_owned(), Value::Bool(zmiana && ts > granica));
                    m.insert("blad".to_owned(), Value::Bool(blad != 0));
                    let techniczny = rodzaj == "praca" && omp.contains(&profil);
                    m.insert("techniczny".to_owned(), Value::Bool(techniczny));
                    wpisy.push(Value::Object(m));
                }
            }
            let rodzaje = self.rodzaje(db)?;
            (
                wpisy,
                rodzaje,
                Self::dni_briefow(db, od, do_)?,
                Self::ostatni_brief(db)?,
            )
        };
        let mut wynik = Map::new();
        wynik.insert("wpisy".to_owned(), Value::Array(wpisy));
        wynik.insert("briefy".to_owned(), Value::Array(briefy));
        wynik.insert("ostatni_brief".to_owned(), Value::from(ostatni_brief));
        wynik.insert("rodzaje".to_owned(), rodzaje);
        Ok(Value::Object(wynik))
    }

    pub(crate) fn przeczytane(&self, do_: f64) -> Result<Value, BladArchiwum> {
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db)?;
        let max_ts: Option<f64> = db.query_row("SELECT MAX(ts) FROM raporty", [], |r| r.get(0))?;
        let najnowszy = match max_ts {
            Some(v) if v != 0.0 => v,
            _ => 0.0,
        };
        let stare = self.przeczytane_do(db)?;
        let nowy = py_max(stare, py_min(do_, najnowszy));
        db.execute(
            "INSERT INTO stan (klucz, wartosc) VALUES ('przeczytane_do', ?) \
             ON CONFLICT(klucz) DO UPDATE SET wartosc = excluded.wartosc",
            rusqlite::params![repr_float_py(nowy)],
        )?;
        let nieprzeczytane = self.nieobejrzane(db)?;
        let mut m = Map::new();
        m.insert("nieprzeczytane".to_owned(), Value::from(nieprzeczytane));
        m.insert("przeczytane_do".to_owned(), Value::from(nowy));
        Ok(Value::Object(m))
    }
}

fn do_widoku(w: &Wiersz, granica: f64) -> Value {
    let s = &w.streszczenie;
    let mut m = Map::new();
    m.insert("id".to_owned(), Value::String(w.id.clone()));
    m.insert("profil".to_owned(), Value::String(w.profil.clone()));
    m.insert("rodzaj".to_owned(), Value::String(w.rodzaj.clone()));
    m.insert("nazwa".to_owned(), Value::String(nazwa_raportu(&w.profil, &w.rodzaj)));
    m.insert("ts".to_owned(), Value::from(w.ts));
    m.insert("tekst".to_owned(), Value::String(w.tekst.clone()));
    m.insert("blad".to_owned(), Value::Bool(w.blad != 0));
    m.insert("los".to_owned(), Value::from(w.los.clone()));
    m.insert(
        "nowy".to_owned(),
        Value::Bool(w.ts > granica && w.los.as_deref() != Some("powtorka")),
    );
    m.insert(
        "sedno".to_owned(),
        streszczenie::skrot_wyniku(&w.tekst)
            .map(Value::String)
            .or_else(|| s.get("sedno").cloned())
            .unwrap_or_else(|| Value::String(String::new())),
    );
    m.insert(
        "punkty".to_owned(),
        s.get("punkty").cloned().unwrap_or_else(|| Value::Array(Vec::new())),
    );
    m.insert(
        "stan".to_owned(),
        s.get("stan")
            .cloned()
            .unwrap_or_else(|| Value::String("info".to_owned())),
    );
    m.insert(
        "decyzje".to_owned(),
        s.get("decyzje").cloned().unwrap_or_else(|| Value::from(0i64)),
    );
    m.insert(
        "pytania".to_owned(),
        s.get("pytania").cloned().unwrap_or_else(|| Value::Array(Vec::new())),
    );
    let od_wartosc = s.get("od");
    let od_prawda = od_wartosc.is_some_and(json::prawdziwa);
    let pomin_prawda = s.get("pomin").is_some_and(json::prawdziwa);
    if od_prawda || pomin_prawda {
        let od = od_wartosc.and_then(Value::as_f64).unwrap_or(0.0);
        let pomin: HashSet<i64> = s
            .get("pomin")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default();
        let linie = tekst::linie(system::py_strip(&w.tekst));
        let wybrane: Vec<&str> = linie
            .iter()
            .enumerate()
            .filter(|(i, _)| *i as f64 >= od && !pomin.contains(&(*i as i64)))
            .map(|(_, linia)| *linia)
            .collect();
        let tresc = zwij_puste_linie(&wybrane.join("\n"));
        m.insert(
            "szczegoly".to_owned(),
            Value::String(system::py_strip(&tresc).to_owned()),
        );
    }
    // punkt streszczenia skrócony do kilku słów: treść ma jego pełne zdanie, bez sedna i pytań, które stoją obok
    let uciete = |p: &Value| p["wartosc"].as_str().is_some_and(|w| w.ends_with('…'));
    if m["punkty"].as_array().is_some_and(|l| l.iter().any(uciete)) {
        let (tresc, _) = streszczenie::bez_pytan(&w.tekst);
        let bez_sedna = match tresc.split_once('\n') {
            Some((pierwsza, reszta)) if pierwsza.trim_start().to_uppercase().starts_with("SEDNO") => {
                reszta.trim_start()
            }
            _ => &tresc,
        };
        m.insert("szczegoly".to_owned(), Value::String(bez_sedna.to_owned()));
    }
    Value::Object(m)
}

fn raporty_dla_rozmow(db: &Connection, wybor: &str, arg: &[SqlValue]) -> Result<Vec<Value>, BladArchiwum> {
    let mut stmt = db.prepare(&format!(
        "SELECT r.id, r.profil, r.rodzaj, r.nazwa, r.ts, r.tekst, r.blad, r.sesja, r.jednorazowa \
         FROM raporty r {wybor} ORDER BY r.ts"
    ))?;
    let wiersze = stmt.query_map(rusqlite::params_from_iter(arg.iter()), |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, f64>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, bool>(8)?,
        ))
    })?;
    let mut out = Vec::new();
    for w in wiersze {
        let (id, profil, rodzaj, nazwa, ts, tekst, blad, sesja, jednorazowa) = w?;
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String(id));
        m.insert("profil".to_owned(), Value::String(profil));
        m.insert("rodzaj".to_owned(), Value::String(rodzaj));
        m.insert("nazwa".to_owned(), Value::String(nazwa));
        m.insert("ts".to_owned(), Value::from(ts));
        m.insert("tekst".to_owned(), Value::String(tekst));
        m.insert("blad".to_owned(), Value::from(blad));
        m.insert("sesja".to_owned(), sesja.map_or(Value::Null, Value::String));
        m.insert("jednorazowa".to_owned(), Value::Bool(jednorazowa));
        out.push(Value::Object(m));
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------- trasy
#[derive(Clone)]
struct Stan {
    archiwum: Arc<Archiwum>,
    hub: crate::strumien::Hub,
    zapisy: crate::zapisy::Stan,
}

fn korzen_home(home: &Path) -> PathBuf {
    let os_name = if cfg!(windows) { "nt" } else { "posix" };
    hq_sciezki::korzen_danych(Some(home.as_os_str()), &Proces, os_name, system::SYS_PLATFORM)
        .unwrap_or_else(|_| system::pathlib(home.as_os_str()))
}

type Archiwa = Mutex<HashMap<(PathBuf, PathBuf), Arc<Archiwum>>>;
static ARCHIWA: LazyLock<Archiwa> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Wspólne archiwum procesu dla trasy i silnika rozmów (klucz: katalog danych i plik bazy).
pub(crate) fn archiwum(home: &Path) -> Arc<Archiwum> {
    let dane = korzen_home(home);
    let data_dir = std::env::var("JARVO_DATA_DIR").ok();
    let jarvo_dir = hq_hq_core::jarvo_dir(&dane, data_dir.as_deref());
    let plik = jarvo_dir.join("state").join("raporty.db");
    let mut mapa = ARCHIWA.lock().unwrap_or_else(|e| e.into_inner());
    let klucz = (dane.clone(), plik.clone());
    if let Some(a) = mapa.get(&klucz) {
        return a.clone();
    }
    let a = Arc::new(Archiwum::z_parametrami(dane, plik, crate::utajnij, czas_teraz));
    mapa.insert(klucz, a.clone());
    a
}

static OBSERWATOR: Once = Once::new();

const RAPORTY_WSTECZ_S: f64 = 86400.0;

fn uruchom_obserwatora(archiwum: Arc<Archiwum>, hub: crate::strumien::Hub, rej: crate::rejestr::Rejestr) {
    let _ = std::thread::Builder::new()
        .name("jarvo-raporty".to_owned())
        .spawn(move || {
            loop {
                let mut wstrzyknij = |raporty: &[Value]| rej.wstrzyknij_raporty(raporty);
                if let Ok(Some(nowe)) = archiwum.runda(Some(&mut wstrzyknij)) {
                    hub.nadaj("raporty.nowe", nowe, None);
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
}

fn uruchom_redaktora(archiwum: Arc<Archiwum>, hub: crate::strumien::Hub, zapisy: crate::zapisy::Stan) {
    let tokio = tokio::runtime::Handle::current();
    let _ = std::thread::Builder::new()
        .name("jarvo-redaktor".to_owned())
        .spawn(move || {
            redaktor::petla(
                &archiwum,
                || odswiez_liste(&archiwum, &hub),
                |agent, tekst, klucz| tokio.block_on(crate::zapisy::wyslij_automat(&zapisy, agent, tekst, klucz)),
            )
        });
}

pub(crate) const MSG_FLOAT: &str = "Input should be a valid number, unable to parse string as a number";

type PoNowych<'a> = Option<&'a mut dyn FnMut(&[Value]) -> bool>;

fn odpowiedz_walidacji(bledy: Vec<Value>) -> Response {
    let mut m = Map::new();
    m.insert("detail".to_owned(), Value::Array(bledy));
    crate::odpowiedz_json(422, &Value::Object(m))
}

/// `float(wartość)` z JSON-a jak w Pythonie (także `.5`, `5.` i `1.e2`, których parser Rusta może nie znać).
fn float_python(v: &Value) -> Option<f64> {
    match v {
        Value::String(s) => json::parsuj::<f64>(s).or_else(|| cialo::parsuj_float_pydantic(s)),
        _ => json::float_json(v).ok(),
    }
}

fn odczytaj_float_obowiazkowy(parametry: &HashMap<String, String>, pole: &str, bledy: &mut Vec<Value>) -> Option<f64> {
    match parametry.get(pole) {
        None => {
            blad_pola(bledy, "missing", pole, MSG_MISSING, Value::Null);
            None
        }
        Some(s) => match cialo::parsuj_float_pydantic(s) {
            Some(v) => Some(v),
            None => {
                blad_pola(bledy, "float_parsing", pole, MSG_FLOAT, Value::String(s.clone()));
                None
            }
        },
    }
}

fn odczytaj_float_opcjonalny(parametry: &HashMap<String, String>, pole: &str, bledy: &mut Vec<Value>) -> Option<f64> {
    match parametry.get(pole) {
        None => None,
        Some(s) => match cialo::parsuj_float_pydantic(s) {
            Some(v) => Some(v),
            None => {
                blad_pola(bledy, "float_parsing", pole, MSG_FLOAT, Value::String(s.clone()));
                None
            }
        },
    }
}

fn odczytaj_int_domyslny(
    parametry: &HashMap<String, String>,
    pole: &str,
    domyslny: i64,
    bledy: &mut Vec<Value>,
) -> i64 {
    match parametry.get(pole) {
        None => domyslny,
        Some(s) => match crate::parsuj_int_pydantic(s) {
            Ok(v) => v,
            Err(blad) => {
                blad_pola(bledy, blad.typ(), pole, blad.komunikat(), Value::String(s.clone()));
                domyslny
            }
        },
    }
}

fn json_z_bajtow(bajty: &[u8]) -> Option<Value> {
    let bajty: &[u8] = if bajty.is_empty() { b"{}" } else { bajty };
    let tekst = cialo::dekoduj_json(bajty)?;
    serde_json::from_str(&tekst).ok()
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

enum BladTla {
    Archiwum,
    Wewnetrzny,
}

async fn w_tle<T: Send + 'static>(f: impl FnOnce() -> Result<T, BladArchiwum> + Send + 'static) -> Result<T, BladTla> {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) if e.czy_sqlite() => Err(BladTla::Archiwum),
        Ok(Err(_)) | Err(_) => Err(BladTla::Wewnetrzny),
    }
}

fn odpowiedz_bledu_tla(blad: BladTla) -> Response {
    match blad {
        BladTla::Archiwum => crate::blad(503, "archiwum", ARCHIWUM_PL, ARCHIWUM_EN),
        BladTla::Wewnetrzny => blad_wewnetrzny(),
    }
}

fn odpowiedz_archiwum(wynik: Result<Value, BladTla>) -> Response {
    match wynik {
        Ok(v) => crate::odpowiedz_json(200, &v),
        Err(blad) => odpowiedz_bledu_tla(blad),
    }
}

async fn raporty_lista(State(stan): State<Stan>, request: Request) -> Response {
    let parametry = parametry_zapytania(request.uri().query());
    let mut bledy: Vec<Value> = Vec::new();
    let przed = odczytaj_float_opcjonalny(&parametry, "przed", &mut bledy);
    let od = odczytaj_float_opcjonalny(&parametry, "od", &mut bledy);
    let limit = odczytaj_int_domyslny(&parametry, "limit", LIMIT, &mut bledy);
    if !bledy.is_empty() {
        return odpowiedz_walidacji(bledy);
    }
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let rodzaj = parametry.get("rodzaj").cloned();
    if let Some(r) = &rodzaj
        && !zadanie_pasuje(r)
    {
        return crate::blad(422, "zle_dane", "Niepoprawny rodzaj raportu.", "Invalid report type.");
    }
    let rodzaj_arg = rodzaj.filter(|r| !r.is_empty());
    let archiwum = stan.archiwum.clone();
    odpowiedz_archiwum(w_tle(move || archiwum.lista(rodzaj_arg.as_deref(), przed, od, limit)).await)
}

async fn raporty_kalendarz(State(stan): State<Stan>, request: Request) -> Response {
    let parametry = parametry_zapytania(request.uri().query());
    let mut bledy: Vec<Value> = Vec::new();
    let od = odczytaj_float_obowiazkowy(&parametry, "od", &mut bledy);
    let do_ = odczytaj_float_obowiazkowy(&parametry, "do", &mut bledy);
    if !bledy.is_empty() {
        return odpowiedz_walidacji(bledy);
    }
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let (Some(od), Some(do_)) = (od, do_) else {
        return odpowiedz_walidacji(bledy);
    };
    let roznica = do_ - od;
    if roznica.is_nan() || roznica <= 0.0 || roznica > KALENDARZ_OKNO_S {
        return crate::blad(
            422,
            "zle_dane",
            "Niepoprawny zakres kalendarza (od, do).",
            "Invalid calendar range (od, do).",
        );
    }
    let archiwum = stan.archiwum.clone();
    odpowiedz_archiwum(w_tle(move || archiwum.kalendarz(od, do_)).await)
}

fn blad_do() -> Response {
    crate::blad(422, "zle_dane", "Niepoprawne dane (do).", "Invalid data (do).")
}

async fn raporty_przeczytane(State(stan): State<Stan>, request: Request) -> Response {
    let bajty = match axum::body::to_bytes(request.into_body(), usize::MAX).await {
        Ok(b) => b,
        Err(_) => return blad_wewnetrzny(),
    };
    let Some(cialo) = json_z_bajtow(&bajty[..]) else {
        return blad_do();
    };
    let Some(obj) = cialo.as_object() else {
        return blad_do();
    };
    let Some(do_val) = obj.get("do") else {
        return blad_do();
    };
    let Some(do_) = float_python(do_val) else {
        return blad_do();
    };
    let archiwum = stan.archiwum.clone();
    match w_tle(move || archiwum.przeczytane(do_)).await {
        Ok(v) => {
            stan.hub.nadaj("raporty.licznik", v.clone(), None);
            crate::odpowiedz_json(200, &v)
        }
        Err(blad) => odpowiedz_bledu_tla(blad),
    }
}

async fn aktualizacje(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let archiwum = stan.archiwum.clone();
    odpowiedz_archiwum(w_tle(move || archiwum.aktualizacje()).await)
}

fn brak_sprawy() -> Response {
    crate::blad(404, "brak", "Nie ma takiej sprawy.", "No such item.")
}

async fn aktualizacje_wpisy(
    State(stan): State<Stan>,
    axum::extract::Path(id): axum::extract::Path<i64>,
    request: Request,
) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let archiwum = stan.archiwum.clone();
    match w_tle(move || Ok(archiwum.wpisy_sprawy(id)?.unwrap_or(Value::Null))).await {
        Ok(Value::Null) => brak_sprawy(),
        wynik => odpowiedz_archiwum(wynik),
    }
}

/// Licznik i sygnał dla innych urządzeń, żeby pokazały tę samą listę.
fn odswiez_liste(archiwum: &Archiwum, hub: &crate::strumien::Hub) {
    if let Ok(Value::Object(mut licznik)) = archiwum.licznik() {
        licznik.insert("lista".to_owned(), Value::Bool(true));
        hub.nadaj("raporty.licznik", Value::Object(licznik), None);
    }
}

fn inne_pytanie(wyslana: bool) -> Response {
    let (pl, en) = if wyslana {
        (
            "Karta zmieniła się w międzyczasie. Twoja odpowiedź jest w rozmowie z agentem, a tutaj czeka już inne pytanie.",
            "The card changed in the meantime. Your answer is in the agent’s conversation, and a different question is waiting here.",
        )
    } else {
        (
            "Karta zmieniła się w międzyczasie i czeka na niej inne pytanie. Twoja odpowiedź nie poszła do agenta.",
            "The card changed in the meantime and has a different question now. Your answer was not sent to the agent.",
        )
    };
    crate::blad(409, "inne_pytanie", pl, en)
}

/// Odpowiedź z karty niesie też `wiadomosc: {watek, tekst}` do agenta: wiadomość i zapis na karcie to jedno żądanie, więc
/// zamknięta karta przeglądarki nie rozdzieli ich w połowie.
async fn aktualizacje_zmien(
    State(stan): State<Stan>,
    axum::extract::Path(id): axum::extract::Path<i64>,
    request: Request,
) -> Response {
    let (czesci, cialo) = request.into_parts();
    let Ok(bajty) = axum::body::to_bytes(cialo, usize::MAX).await else {
        return blad_wewnetrzny();
    };
    let dane = json_z_bajtow(&bajty).unwrap_or_default();
    let (Some(akcja), Ok(wiadomosc)) = (redaktor::Akcja::z_json(&dane), redaktor::Wiadomosc::z_json(&dane)) else {
        return crate::blad(422, "zle_dane", "Niepoprawne dane (akcja).", "Invalid data (akcja).");
    };
    // osobno od połączenia: zerwane w połowie nie zatrzyma zapisu na karcie po wysłanej wiadomości
    tokio::spawn(zmien_sprawe(stan, czesci.headers, id, akcja, wiadomosc))
        .await
        .unwrap_or_else(|_| blad_wewnetrzny())
}

async fn zmien_sprawe(
    stan: Stan,
    naglowki: axum::http::HeaderMap,
    id: i64,
    akcja: redaktor::Akcja,
    wiadomosc: Option<redaktor::Wiadomosc>,
) -> Response {
    use redaktor::Zmiana;
    let wyslana = wiadomosc.is_some();
    let mut akcja = akcja;
    if let Some(w) = wiadomosc {
        let archiwum = stan.archiwum.clone();
        let sprawdzona = w_tle(move || Ok((archiwum.sprawdz_sprawe(id, &akcja)?, akcja))).await;
        akcja = match sprawdzona {
            Ok((Zmiana::Zapisana, a)) => a,
            Ok((Zmiana::BrakSprawy, _)) => return brak_sprawy(),
            Ok((Zmiana::InnePytanie, _)) => return inne_pytanie(false),
            Err(blad) => return odpowiedz_bledu_tla(blad),
        };
        if let Err(odp) = crate::zapisy::wyslij_z_karty(&stan.zapisy, &naglowki, &w.watek, &w.tekst, &w.klucz).await {
            return odp;
        }
    }
    let (archiwum, hub) = (stan.archiwum.clone(), stan.hub.clone());
    let wynik = w_tle(move || {
        let zmiana = archiwum.zmien_sprawe(id, akcja)?;
        if zmiana != Zmiana::Zapisana {
            return Ok((zmiana, Value::Null));
        }
        odswiez_liste(&archiwum, &hub);
        Ok((zmiana, archiwum.aktualizacje()?))
    })
    .await;
    match wynik {
        Ok((Zmiana::BrakSprawy, _)) => brak_sprawy(),
        Ok((Zmiana::InnePytanie, _)) => inne_pytanie(wyslana),
        Ok((Zmiana::Zapisana, lista)) => crate::odpowiedz_json(200, &lista),
        Err(blad) => odpowiedz_bledu_tla(blad),
    }
}

/// Brief z tego dnia, `null`, gdy go nie było.
async fn aktualizacje_brief_dnia(
    State(stan): State<Stan>,
    axum::extract::Path(dzien): axum::extract::Path<String>,
    request: Request,
) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let archiwum = stan.archiwum.clone();
    odpowiedz_archiwum(w_tle(move || Ok(archiwum.brief_z_dnia(&dzien)?.unwrap_or(Value::Null))).await)
}

/// `{dzien?, krok, koniec}`: gdzie właściciel jest w briefie z tego dnia, bez dnia w najnowszym.
async fn aktualizacje_brief(State(stan): State<Stan>, request: Request) -> Response {
    let Ok(bajty) = axum::body::to_bytes(request.into_body(), usize::MAX).await else {
        return blad_wewnetrzny();
    };
    let v = json_z_bajtow(&bajty).unwrap_or_default();
    let Some(krok) = v.get("krok").and_then(Value::as_i64) else {
        return crate::blad(422, "zle_dane", "Niepoprawne dane (krok).", "Invalid data (krok).");
    };
    let koniec = v.get("koniec").and_then(Value::as_bool) == Some(true);
    let dzien = v.get("dzien").and_then(Value::as_str).map(str::to_owned);
    let (archiwum, hub) = (stan.archiwum.clone(), stan.hub.clone());
    let wynik = w_tle(move || {
        if !archiwum.krok_briefu(dzien.as_deref(), krok, koniec)? {
            return Ok(Value::Null);
        }
        odswiez_liste(&archiwum, &hub);
        archiwum.aktualizacje()
    })
    .await;
    match wynik {
        Ok(Value::Null) => crate::blad(404, "brak", "Nie ma takiego briefu.", "There is no such brief."),
        wynik => odpowiedz_archiwum(wynik),
    }
}

async fn aktualizacje_obejrzane(State(stan): State<Stan>) -> Response {
    let archiwum = stan.archiwum.clone();
    let wynik = w_tle(move || archiwum.obejrzane()).await;
    if let Ok(v) = &wynik {
        stan.hub.nadaj("raporty.licznik", v.clone(), None);
    }
    odpowiedz_archiwum(wynik)
}

pub(crate) fn router(home: PathBuf, hub: crate::strumien::Hub, zapisy: crate::zapisy::Stan) -> axum::Router {
    let rej = zapisy.rejestr();
    let archiwum = archiwum(&home);
    if std::env::var("JARVO_PANEL_OBSERWATOR").as_deref() == Ok("1") {
        if let Ok(raporty) = archiwum.dla_rozmow_od(archiwum.zegar() - RAPORTY_WSTECZ_S)
            && !raporty.is_empty()
        {
            let _ = rej.wstrzyknij_raporty(&raporty);
        }
        let archiwum_obs = archiwum.clone();
        let hub_obs = hub.clone();
        let zapisy_obs = zapisy.clone();
        OBSERWATOR.call_once(move || {
            uruchom_redaktora(archiwum_obs.clone(), hub_obs.clone(), zapisy_obs);
            uruchom_obserwatora(archiwum_obs, hub_obs, rej);
        });
    }
    Router::new()
        .route("/raporty", get(raporty_lista))
        .route("/raporty/kalendarz", get(raporty_kalendarz))
        .route("/raporty/przeczytane", post(raporty_przeczytane))
        .route("/aktualizacje", get(aktualizacje))
        .route("/aktualizacje/obejrzane", post(aktualizacje_obejrzane))
        .route("/aktualizacje/brief", post(aktualizacje_brief))
        .route("/aktualizacje/brief/{dzien}", get(aktualizacje_brief_dnia))
        .route("/aktualizacje/{id}", post(aktualizacje_zmien))
        .route("/aktualizacje/{id}/wpisy", get(aktualizacje_wpisy))
        .with_state(Stan { archiwum, hub, zapisy })
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::przypomnienia::proby::{przypomnienie, wykonanie, zapisz_zadania};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn raporty_dla_panelu(a: &Archiwum) -> Vec<(String, String, bool, String)> {
        let mut wpisane = Vec::new();
        a.runda(Some(&mut |lista: &[Value]| {
            for r in lista {
                wpisane.push((
                    tekst_z(r, "rodzaj").to_owned(),
                    tekst_z(r, "tekst").to_owned(),
                    r.get("blad").is_some_and(json::prawdziwa),
                    tekst_z(r, "sesja").to_owned(),
                ));
            }
            true
        }))
        .unwrap();
        wpisane.sort();
        wpisane
    }

    #[test]
    fn przypomnienie_zawsze_konczy_sie_wiadomoscia_w_swojej_rozmowie() {
        let kat = tempfile::tempdir().unwrap();
        let profil = kat.path().join("profiles/jarvo");
        let teraz = czas_teraz().floor();
        let mut patrol = przypomnienie("patrol", teraz, true, "s-patrol");
        patrol["schedule"]["kind"] = Value::from("interval");
        zapisz_zadania(
            &profil,
            &[
                przypomnienie("wynik", teraz, false, "s-1"),
                przypomnienie("cisza", teraz, false, "s-2"),
                przypomnienie("padlo", teraz, false, "s-3"),
                przypomnienie("milczy", teraz, false, "s-4"),
                patrol,
            ],
        );
        for (id, tresc) in [
            ("wynik", "Andre odpisał."),
            ("cisza", "[SILENT]"),
            ("patrol", "[SILENT]"),
            ("milczy", "(No response generated)"),
        ] {
            let wyjscie = profil.join("cron/output").join(id);
            std::fs::create_dir_all(&wyjscie).unwrap();
            std::fs::write(
                wyjscie.join("2026-12-23_20-00-00.md"),
                format!("# Cron Job: {id}\n\n## Prompt\n\nx\n\n## Response\n\n{tresc}\n"),
            )
            .unwrap();
        }
        wykonanie(&profil, "e3", "padlo", "failed", teraz, Some(teraz + 10.0));
        let zegar = Arc::new(AtomicU64::new(teraz as u64 + 60));
        let czytany = zegar.clone();
        let a = Archiwum::z_parametrami(
            kat.path().to_path_buf(),
            kat.path().join("raporty.db"),
            str::to_owned,
            move || czytany.load(Ordering::Relaxed) as f64,
        );
        let w =
            |id: &str, tekst: &str, blad: bool, sesja: &str| (id.to_owned(), tekst.to_owned(), blad, sesja.to_owned());
        assert_eq!(
            raporty_dla_panelu(&a),
            [
                w("cisza", "Sprawdziłem: nic nowego.", false, "s-2"),
                w("milczy", "(No response generated)", true, "s-4"),
                w("wynik", "Andre odpisał.", false, "s-1"),
            ]
        );
        zegar.fetch_add(600, Ordering::Relaxed);
        assert_eq!(
            raporty_dla_panelu(&a),
            [w("padlo", "praca przerwała się w trakcie", true, "s-3")]
        );
        zegar.fetch_add(600, Ordering::Relaxed);
        assert!(raporty_dla_panelu(&a).is_empty(), "jedno zdanie, bez powtórek");
    }

    #[test]
    fn runda2_godzina_pomiaru_nie_budzi_rozmowy_ale_zmiana_tresci_tak() {
        let kat = tempfile::tempdir().unwrap();
        let plik = kat.path().join("raporty.db");
        let a = Archiwum::z_parametrami(kat.path().to_path_buf(), plik, str::to_owned, || 100.0);
        let mut wewn = a.blokada();
        let db = a.baza(&mut wewn.db).unwrap();
        for (i, (szczegoly, nowy)) in [
            ("Godzina pomiaru: 12:00\nZapłać 20 zł.", true),
            ("Godzina pomiaru: 12:01\nZapłać 20 zł.", false),
            ("Godzina pomiaru: 12:02\nZapłać 200 zł.", true),
            ("Godzina pomiaru: 12:03\nNie płać 200 zł.", true),
            ("- Pomiary: 1", true),
            ("- Pomiary: 2", true),
            ("Proszę o zgodę do 16:00.", true),
            ("Proszę o zgodę do 17:00.", true),
        ]
        .into_iter()
        .enumerate()
        {
            let id = format!("jarvo/pomiar/{i}");
            let tekst = format!("SEDNO: Monitoring.\n{szczegoly}");
            let wpis = a.wpisz(db, &id, "Pomiar", i as f64, &tekst, false, None).unwrap();
            assert_eq!(wpis.is_some(), nowy, "{tekst}");
        }
    }

    #[test]
    fn aktualizacje_powtorki_nie_wysylaja_wiadomosci_takze_po_restarcie() {
        let kat = tempfile::tempdir().unwrap();
        let wyjscie = kat.path().join("profiles/jarvo/cron/output/pomiar");
        std::fs::create_dir_all(&wyjscie).unwrap();
        let zegar = Arc::new(AtomicU64::new(1_798_104_000));
        let otworz = || {
            let czas = zegar.clone();
            Archiwum::z_parametrami(
                kat.path().to_path_buf(),
                kat.path().join("raporty.db"),
                str::to_owned,
                move || czas.load(Ordering::Relaxed) as f64,
            )
        };
        let mut wyslane = Vec::new();
        let mut sygnaly = Vec::new();
        let w_drodze = "SEDNO: Sprawdziłem stan przesyłki.\n\nPrzesyłka jest w drodze.";
        let zwrot = "SEDNO: Sprawdziłem stan przesyłki.\n\nPrzesyłkę zwrócono do nadawcy.";
        for (i, wynik) in [w_drodze, w_drodze, zwrot, zwrot, w_drodze].iter().enumerate() {
            let ts = zegar.fetch_add(60, Ordering::Relaxed);
            let plik = wyjscie.join(format!("{i}.md"));
            let tresc = format!("# Cron Job: pomiar\n\n## Response\n\n{wynik}\n");
            std::fs::write(&plik, tresc).unwrap();
            let czas = std::time::UNIX_EPOCH + Duration::from_secs(ts);
            std::fs::File::open(plik).unwrap().set_modified(czas).unwrap();
            let nowa = otworz()
                .runda(Some(&mut |r| {
                    wyslane.extend(r.iter().map(|w| w["id"].clone()));
                    true
                }))
                .unwrap();
            if let Some(v) = nowa {
                sygnaly.push(v["nowe"][0]["id"].clone());
            }
        }
        let a = otworz();
        let oczekiwane = [0, 2, 4].map(|i| Value::from(format!("jarvo/pomiar/{i}")));
        assert_eq!(sygnaly, oczekiwane);
        assert_eq!(wyslane, oczekiwane);
        assert_eq!(a.dla_rozmow_od(0.0).unwrap().len(), 3);
        let lista = a.lista(None, None, None, 100).unwrap();
        let wpisy = lista["raporty"].as_array().unwrap();
        assert_eq!(wpisy.len(), 5, "archiwum nie gubi pomiarów");
        assert_eq!(wpisy.iter().filter(|w| w["nowy"] == true).count(), 3);
        assert_eq!(wpisy.iter().filter(|w| w["los"] == "powtorka").count(), 2);
    }

    #[test]
    fn aktualizacje_cykliczne_przypomnienie_wraca_do_swojej_rozmowy() {
        let kat = tempfile::tempdir().unwrap();
        let plik = kat.path().join("raporty.db");
        let a = Archiwum::z_parametrami(kat.path().to_path_buf(), plik, str::to_owned, || 100.0);
        let mut zadanie = Zadanie::default();
        zadanie.sesja = Some("s1".into());
        {
            let mut wewn = a.blokada();
            let db = a.baza(&mut wewn.db).unwrap();
            for i in 1..=2 {
                let id = format!("jarvo/przypomnienie/{i}");
                a.wpisz(db, &id, "Lek", f64::from(i), "Weź lek.", false, Some(&zadanie))
                    .unwrap();
            }
        }
        let wpisy = a.dla_rozmow_od(0.0).unwrap();
        assert_eq!(wpisy.len(), 2);
        assert!(wpisy.iter().all(|w| w["sesja"] == "s1" && w["tekst"] == "Weź lek."));
    }

    #[test]
    fn runda2_piec_powtorek_z_licznikiem_nie_trafia_do_rozmowy() {
        let kat = tempfile::tempdir().unwrap();
        let plik = kat.path().join("raporty.db");
        let a = Archiwum::z_parametrami(kat.path().to_path_buf(), plik, str::to_owned, || 100.0);
        {
            let mut wewn = a.blokada();
            let db = a.baza(&mut wewn.db).unwrap();
            for i in 0..7 {
                let sedno = if i < 6 {
                    "Zostaje obecna metoda."
                } else {
                    "Nowa metoda działa."
                };
                let tekst = format!("SEDNO: {sedno}\n\nPomiary: {i}");
                let id = format!("jarvo/pomiar/{i}");
                a.wpisz(db, &id, "Pomiar", f64::from(i), &tekst, false, None).unwrap();
            }
        }
        let rozmowa = a.dla_rozmow_od(0.0).unwrap();
        assert_eq!(rozmowa.len(), 2);
        assert_eq!(rozmowa[1]["id"], "jarvo/pomiar/6");
        let lista = a.lista(None, None, None, 100).unwrap();
        let wpisy = lista["raporty"].as_array().unwrap();
        assert_eq!(wpisy.iter().filter(|w| w["los"] == "powtorka").count(), 5);
    }

    #[test]
    fn raport_wraca_gdy_baza_przerwie_zapis() {
        let kat = tempfile::tempdir().unwrap();
        let profil = kat.path().join("profiles/jarvo");
        let teraz = czas_teraz().floor();
        zapisz_zadania(&profil, &[przypomnienie("wynik", teraz, false, "s-1")]);
        let wyjscie = profil.join("cron/output/wynik");
        std::fs::create_dir_all(&wyjscie).unwrap();
        std::fs::write(
            wyjscie.join("2026-12-23_20-00-00.md"),
            "# Cron Job: wynik\n\n## Prompt\n\nx\n\n## Response\n\nAndre odpisał.\n",
        )
        .unwrap();
        let plik = kat.path().join("raporty.db");
        let a = Archiwum::z_parametrami(kat.path().to_path_buf(), plik.clone(), str::to_owned, move || {
            teraz + 60.0
        });
        a.otworz_baze().unwrap();
        let obca = Connection::open(&plik).unwrap();
        obca.execute_batch("CREATE TRIGGER awaria BEFORE INSERT ON raporty BEGIN SELECT RAISE(ABORT, 'zajęta'); END")
            .unwrap();
        assert!(a.zbierz().is_err());
        obca.execute_batch("DROP TRIGGER awaria").unwrap();
        assert_eq!(
            a.zbierz().unwrap().len(),
            1,
            "przerwany zapis nie może zostawić raportu jako widzianego"
        );
    }
}
