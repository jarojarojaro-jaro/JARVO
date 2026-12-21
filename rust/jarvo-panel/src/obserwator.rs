//! Obserwator plików silnika rozmów (`hq/plugin/obserwator.py`): pętla co 1 s (co 0,5 s, gdy jakiś przebieg pracuje),
//! same `stat`, SQL tylko dla ścieżek, które się zmieniły. Obejmuje:
//! - `state.db` profili członków (rodowody po kompresji z rotacją, nowe wiersze spoza naszej tury, kompresja w miejscu,
//!   podpowiedź osi, licznik nieprzeczytanych i budzenie kanbana),
//! - `agenci.json` (`agenci.zmiana`), `update.json` (`aktualizacja`), `praca.json` i dzierżawy tur,
//! - budzenia kanbana z `kanban.db` (subskrypcje `api_server`, kursor w `rozmowy.db`),
//! - podagentów w tle (`manifest.json` + `task-<n>.log`, budzenie po końcu albo po restarcie bramy),
//! - przypinanie sesji co minutę i dobowe sprzątanie (osobne zadanie), `aktualizacja_po_pracy` po 30 s ciszy.
//! Bez Pythona; czyta `rozmowy.db` przez `Rejestr::db`, `state.db` tylko do odczytu, a zdarzenia nadaje przez `Hub`.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, float_json, parsuj, prawdziwa, repr_float, tekst_pythona};
use jarvo_rdzen::fundament::sciezka::{nazwa_path, tekst_sciezki};
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::fundament::sqlite;
use jarvo_rdzen::hq_agenci::{self, Agenci};
use jarvo_rdzen::hq_budzenia::{self, BladBudzenia};
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::hq_kontekst;
use jarvo_rdzen::hq_prace;
use jarvo_rdzen::hq_rozmowy::{self, BazaSqlite, BladSqlite, Rozmowy, WersjaDanych};
use jarvo_rdzen::hq_scalanie;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use regex::Regex;
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{params_from_iter, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use tokio::task::JoinHandle;

use crate::rejestr::Rejestr;

const PRZYPINANIE_S: f64 = 60.0;
const SPRZATANIE_S: f64 = 86400.0;
const PRACA_ODSWIEZ_S: f64 = 60.0;
const DZIERZAWY_S: f64 = 10.0;
const PO_PRACY_CISZA_S: f64 = 30.0;
const PODAGENCI_S: f64 = 15.0;
const PODAGENCI_OKNO_S: f64 = 86400.0;
const BUDZENIA_KANBANA_META: &str = "kanban_budzenie_kursory";
const BUDZENIA_PO_BLEDZIE_S: f64 = 10.0;
const DELEGACJA_WZOR: &str = r"deleg_[0-9a-f]{6,32}";
const KONIEC_W_DZIENNIKU_WZOR: &str = r"(?m)^\S+ final\s*\|\s*(?:end )?status=(\w+)";
const PREFIKS_JSON: &str = "\0json:";
const KONTEKST_TURY: &str = "\n<memory-context>";
const UPDATER_STALE_S: f64 = 300.0;
const PRACA_STALE_S: f64 = 120.0;
const RADA_POMOCNIKA_PL: &str = concat!(
    "Pomocnik aktualizacji nie działa. W terminalu: jarvo serwis --restart aktualizacje (gdy serwis Jarva ",
    "stoi: jarvo up). Zaktualizować możesz też poleceniem jarvo update.",
);
const RADA_POMOCNIKA_EN: &str = concat!(
    "The update helper is not running. In a terminal run: jarvo serwis --restart aktualizacje (if the Jarvo ",
    "service is stopped: jarvo up). You can also update with: jarvo update.",
);
const RADA_POMOCNIKA_POLECENIE: &str = "jarvo serwis --restart aktualizacje";

static DELEGACJA: LazyLock<Regex> = LazyLock::new(|| Regex::new(DELEGACJA_WZOR).expect("wzór delegacji"));
static KONIEC_W_DZIENNIKU: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(KONIEC_W_DZIENNIKU_WZOR).expect("wzór końca dziennika"));
static PLATFORMA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r":platform=([^:]+)$").expect("wzór platformy"));

fn zablokuj<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn zegar() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn tekst_wartosci(v: Option<&Value>) -> String {
    v.map(hq_rozmowy::tekst_z_value).unwrap_or_default()
}

fn pole_tekst(m: &Map<String, Value>, klucz: &str) -> String {
    tekst_wartosci(m.get(klucz))
}

fn wartosc_f64_or0(v: Option<&Value>) -> f64 {
    match v {
        None | Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn wartosc_i64(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .unwrap_or(0),
        Some(Value::Bool(b)) => i64::from(*b),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

/// Błąd obserwatora: nazwa wyjątku jak w Pythonie (log bez treści rozmów).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BladObs {
    nazwa: &'static str,
}

impl BladObs {
    fn new(nazwa: &'static str) -> Self {
        Self { nazwa }
    }

    fn runtime() -> Self {
        Self::new("RuntimeError")
    }

    fn czy_value(&self) -> bool {
        self.nazwa == "ValueError"
    }

    fn catchable_budzenia(&self) -> bool {
        matches!(
            self.nazwa,
            "OperationalError"
                | "DataError"
                | "InternalError"
                | "InterfaceError"
                | "ProgrammingError"
                | "DatabaseError"
                | "IntegrityError"
                | "OSError"
                | "TimeoutError"
                | "ValueError"
                | "JSONDecodeError"
                | "UnicodeDecodeError"
        )
    }
}

fn nazwa_bledu(b: &Blad) -> &'static str {
    match b {
        Blad::Komunikat { rodzaj, .. } => match rodzaj {
            Rodzaj::ZlaWartosc => "ValueError",
            Rodzaj::ZlyTyp => "TypeError",
            Rodzaj::BrakKlucza => "KeyError",
            Rodzaj::BrakAtrybutu => "AttributeError",
            Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety => "OSError",
            Rodzaj::Sqlite | Rodzaj::SqliteZajety => "OperationalError",
            Rodzaj::SqliteBaza => "DatabaseError",
            Rodzaj::SqliteIntegralnosc => "IntegrityError",
            Rodzaj::SqliteDane => "DataError",
            Rodzaj::SqliteWewnetrzny => "InternalError",
            Rodzaj::SqliteInterfejs => "InterfaceError",
            Rodzaj::SqliteProgramowanie => "ProgrammingError",
            Rodzaj::SqlitePamiec => "MemoryError",
            Rodzaj::Timeout => "TimeoutError",
            _ => "RuntimeError",
        },
        Blad::System { .. } => "OSError",
        Blad::Utf8 { .. } => "UnicodeDecodeError",
        Blad::Json { .. } => "JSONDecodeError",
    }
}

impl From<Blad> for BladObs {
    fn from(b: Blad) -> Self {
        Self::new(nazwa_bledu(&b))
    }
}

impl From<BladSqlite> for BladObs {
    fn from(b: BladSqlite) -> Self {
        Self::from(b.0)
    }
}

impl From<rusqlite::Error> for BladObs {
    fn from(e: rusqlite::Error) -> Self {
        Self::from(Blad::from(e))
    }
}

impl From<BladBudzenia> for BladObs {
    fn from(b: BladBudzenia) -> Self {
        match b {
            BladBudzenia::Rdzen(blad) => Self::from(blad),
            BladBudzenia::Overflow(_) => Self::new("OverflowError"),
        }
    }
}

fn jest_value_error(e: &BladSqlite) -> bool {
    matches!(
        &e.0,
        Blad::Komunikat {
            rodzaj: Rodzaj::ZlaWartosc,
            ..
        }
    )
}

// ------------------------------------------------------------------------------------------- pliki i sygnatury

type Syg = (Option<(i64, i64)>, Option<(i64, i64)>);

fn mtime_ns_meta(meta: &fs::Metadata) -> i64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let ns = i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec());
        ns.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
    }
    #[cfg(not(unix))]
    {
        match meta.modified() {
            Ok(t) => match t.duration_since(UNIX_EPOCH) {
                Ok(d) => (d.as_secs() as i64)
                    .saturating_mul(1_000_000_000)
                    .saturating_add(d.subsec_nanos() as i64),
                Err(e) => {
                    let d = e.duration();
                    -((d.as_secs() as i64)
                        .saturating_mul(1_000_000_000)
                        .saturating_add(d.subsec_nanos() as i64))
                }
            },
            Err(_) => 0,
        }
    }
}

fn mtime_f64_meta(meta: &fs::Metadata) -> f64 {
    let ns = mtime_ns_meta(meta);
    if ns % 1_000_000_000 == 0 {
        (ns / 1_000_000_000) as f64
    } else {
        ns as f64 / 1_000_000_000.0
    }
}

fn identyfikator_meta(meta: &fs::Metadata) -> (u64, u64) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        (
            u64::from(meta.volume_serial_number().unwrap_or(0)),
            meta.file_index().unwrap_or(0),
        )
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = meta;
        (0, 0)
    }
}

fn z_nazwa_sufiks(p: &Path, sufiks: &str) -> PathBuf {
    let nazwa = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    p.with_file_name(format!("{nazwa}{sufiks}"))
}

fn stat_mtime_size(p: &Path) -> Option<(i64, i64)> {
    let meta = fs::metadata(p).ok()?;
    Some((mtime_ns_meta(&meta), meta.len() as i64))
}

fn syg_pliku(p: &Path) -> Syg {
    let wal = z_nazwa_sufiks(p, "-wal");
    (stat_mtime_size(p), stat_mtime_size(&wal))
}

#[derive(Debug, Clone, Copy)]
struct SygStat {
    mode: u32,
    dev: u64,
    ino: u64,
    mtime_ns: i64,
    size: i64,
    symlink: bool,
}

impl SygStat {
    fn taki_sam(&self, inny: &SygStat) -> bool {
        self.mode == inny.mode
            && self.dev == inny.dev
            && self.ino == inny.ino
            && self.mtime_ns == inny.mtime_ns
            && self.size == inny.size
            && self.symlink == inny.symlink
    }
}

fn syg_stat(meta: &fs::Metadata) -> SygStat {
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::MetadataExt;
        meta.mode()
    };
    #[cfg(not(unix))]
    let mode = 0u32;
    let (dev, ino) = identyfikator_meta(meta);
    SygStat {
        mode,
        dev,
        ino,
        mtime_ns: mtime_ns_meta(meta),
        size: meta.len() as i64,
        symlink: meta.file_type().is_symlink(),
    }
}

fn lstat_syg(p: &Path) -> Option<SygStat> {
    let meta = fs::symlink_metadata(p).ok()?;
    Some(syg_stat(&meta))
}

fn stat_syg(p: &Path) -> Option<SygStat> {
    let meta = fs::metadata(p).ok()?;
    Some(syg_stat(&meta))
}

type SygSciezkiProfilu = (Option<SygStat>, Option<SygStat>, Option<SygStat>);

fn syg_sciezki_taki_sam(a: &SygSciezkiProfilu, b: &SygSciezkiProfilu) -> bool {
    let rowny = |x: &Option<SygStat>, y: &Option<SygStat>| match (x, y) {
        (None, None) => true,
        (Some(x), Some(y)) => x.taki_sam(y),
        _ => false,
    };
    rowny(&a.0, &b.0) && rowny(&a.1, &b.1) && rowny(&a.2, &b.2)
}

fn syg_sciezki_profilu(katalog: &Path, plik: &Path) -> SygSciezkiProfilu {
    let sk = lstat_syg(katalog);
    let sp = lstat_syg(plik);
    let cel = if sk.is_some_and(|s| s.symlink) || sp.is_some_and(|s| s.symlink) {
        stat_syg(plik)
    } else {
        None
    };
    (sk, sp, cel)
}

fn rozwiaz_sciezke(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(p),
            Err(_) => p.to_path_buf(),
        }
    };
    let mut wynik = PathBuf::new();
    if rozwiaz_sciezke_wew(&abs, &mut wynik, 0).is_none() {
        return fs::canonicalize(&abs).unwrap_or(abs);
    }
    if wynik.as_os_str().is_empty() { abs } else { wynik }
}

fn rozwiaz_sciezke_wew(p: &Path, wynik: &mut PathBuf, glebokosc: usize) -> Option<()> {
    if glebokosc > 40 {
        return None;
    }
    for comp in p.components() {
        match comp {
            Component::Prefix(pre) => wynik.push(pre.as_os_str()),
            Component::RootDir => {
                if !wynik.has_root() {
                    wynik.push(comp.as_os_str());
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                wynik.pop();
            }
            Component::Normal(czesc) => {
                let kandydat = wynik.join(czesc);
                match fs::symlink_metadata(&kandydat) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        let cel = fs::read_link(&kandydat).ok()?;
                        if cel.is_absolute() {
                            wynik.clear();
                        }
                        rozwiaz_sciezke_wew(&cel, wynik, glebokosc + 1)?;
                    }
                    _ => *wynik = kandydat,
                }
            }
        }
    }
    Some(())
}

// ------------------------------------------------------------------------------------------- czytnik state.db

/// Potrzebne obserwatorowi sondy `state.db` (jak `Czytnik._sonda` w Pythonie): tylko odczyt, pamięć znanej ścieżki
/// profilu po sygnaturze `lstat` (bez `resolve` w spoczynku) i domyślne wyniki przy błędzie SQLite.
#[derive(Clone)]
struct Czytnik {
    home: PathBuf,
    root_r: PathBuf,
    agenci: Arc<Mutex<Agenci>>,
    sciezki: Arc<Mutex<HashMap<String, (SygSciezkiProfilu, PathBuf)>>>,
}

impl Czytnik {
    fn nowy(home: PathBuf, jarvo_dir: PathBuf) -> Self {
        let fleet_json = home
            .join("plugins")
            .join("jarvo-hq")
            .join("dashboard")
            .join("fleet.json");
        let agenci_json = jarvo_dir.join("state").join("agenci.json");
        let root = home.join("profiles");
        let root_r = rozwiaz_sciezke(&root);
        Czytnik {
            home,
            root_r,
            agenci: Arc::new(Mutex::new(Agenci::nowy(fleet_json, agenci_json))),
            sciezki: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn tryb() -> bool {
        hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref())
    }

    fn agenci_nazwy(&self) -> Result<Vec<String>, BladObs> {
        let tryb = Self::tryb();
        let mut agenci = zablokuj(&self.agenci);
        let lista = agenci.nazwy(tryb).map_err(BladObs::from)?;
        Ok(lista.iter().map(tekst_pythona).collect())
    }

    fn agenci_nazwy_wyswietlane(&self) -> Result<Map<String, Value>, BladObs> {
        let tryb = Self::tryb();
        let mut agenci = zablokuj(&self.agenci);
        agenci.nazwy_wyswietlane(tryb).map_err(BladObs::from)
    }

    fn state_db(&self, profil: &str) -> Result<PathBuf, BladObs> {
        let mut znani: HashSet<String> = self.agenci_nazwy()?.into_iter().collect();
        if znani.contains("jarvo") {
            znani.insert("jarvo-lekki".to_owned());
        }
        if !hq_agenci::profil_pasuje(profil) || !znani.contains(profil) {
            return Err(BladObs::new("ValueError"));
        }
        let katalog = self.home.join("profiles").join(profil);
        let plik = katalog.join("state.db");
        let syg = syg_sciezki_profilu(&katalog, &plik);
        {
            let mapa = zablokuj(&self.sciezki);
            if let Some((stara_syg, stara_sciezka)) = mapa.get(profil)
                && syg_sciezki_taki_sam(stara_syg, &syg)
            {
                return Ok(stara_sciezka.clone());
            }
        }
        let sciezka = rozwiaz_sciezke(&plik);
        if sciezka == self.root_r || !sciezka.starts_with(&self.root_r) {
            {
                let mut mapa = zablokuj(&self.sciezki);
                mapa.remove(profil);
            }
            return Err(BladObs::new("ValueError"));
        }
        {
            let mut mapa = zablokuj(&self.sciezki);
            mapa.insert(profil.to_owned(), (syg, sciezka.clone()));
        }
        Ok(sciezka)
    }

    fn dzierzawy_profilu(&self, profil: &str, teraz: f64) -> Vec<Dzierzawa> {
        let sciezka = match self.state_db(profil) {
            Ok(p) => p,
            Err(e) if e.czy_value() => return Vec::new(),
            Err(e) => {
                eprintln!("jarvo-hq: sonda state.db {profil} ({})", e.nazwa);
                return Vec::new();
            }
        };
        if !sciezka.exists() {
            return Vec::new();
        }
        let conn = match otworz_odczyt(&sciezka) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("jarvo-hq: sonda state.db {profil} ({})", e.nazwa);
                return Vec::new();
            }
        };
        match dzierzawy_profilu_conn(&conn, teraz) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("jarvo-hq: sonda state.db {profil} ({})", e.nazwa);
                Vec::new()
            }
        }
    }
}

fn otworz_odczyt(sciezka: &Path) -> Result<Connection, BladObs> {
    let conn = sqlite::otworz_ro(sciezka, Duration::from_secs(5)).map_err(|e| BladObs::from(Blad::from(e)))?;
    conn.execute_batch("PRAGMA query_only = 1")
        .map_err(|e| BladObs::from(Blad::from(e)))?;
    Ok(conn)
}

fn sesje_miejsca(n: usize) -> String {
    vec!["?"; n].join(", ")
}

fn parametry_sesji(sesje: &[String]) -> Vec<SqlValue> {
    sesje.iter().map(|s| SqlValue::Text(s.clone())).collect()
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
            b'\n' => wynik.push_str("\\n"),
            b'\r' => wynik.push_str("\\r"),
            b'\t' => wynik.push_str("\\t"),
            z if z == cudzyslow as u8 => {
                wynik.push('\\');
                wynik.push(z as char);
            }
            0x20..=0x7e => wynik.push(z as char),
            z => wynik.push_str(&format!("\\x{z:02x}")),
        }
    }
    wynik.push(cudzyslow);
    wynik
}

fn wartosc_sql(v: ValueRef<'_>) -> Result<Value, BladObs> {
    match v {
        ValueRef::Null => Ok(Value::Null),
        ValueRef::Integer(i) => Ok(Value::from(i)),
        ValueRef::Real(f) => Ok(serde_json::Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(repr_float(f)))),
        ValueRef::Text(b) => match std::str::from_utf8(b) {
            Ok(s) => Ok(Value::String(s.to_owned())),
            Err(_) => Err(BladObs::from(Blad::komunikat(
                Rodzaj::Sqlite,
                "Could not decode to UTF-8",
            ))),
        },
        ValueRef::Blob(b) => Ok(Value::String(repr_bajtow(b))),
    }
}

#[derive(Debug, Clone)]
struct Dzierzawa {
    sesja_id: String,
    platforma: String,
}

fn platforma_z_holdera(holder: &str) -> String {
    PLATFORMA_RE
        .captures(holder)
        .and_then(|m| m.get(1))
        .map(|m| m.as_str().to_owned())
        .unwrap_or_default()
}

fn dzierzawy_profilu_conn(conn: &Connection, teraz: f64) -> Result<Vec<Dzierzawa>, BladObs> {
    let mut stmt = conn.prepare(
        "SELECT conversation_id, holder FROM session_turn_leases WHERE expires_at > ?",
    )?;
    let mut rows = stmt.query([teraz])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let conversation = wartosc_sql(row.get_ref(0)?)?;
        let sesja_id = tekst_wartosci(Some(&conversation));
        let holder = wartosc_sql(row.get_ref(1)?)?;
        let holder_tekst = if prawdziwa(&holder) {
            tekst_pythona(&holder)
        } else {
            String::new()
        };
        out.push(Dzierzawa {
            sesja_id,
            platforma: platforma_z_holdera(&holder_tekst),
        });
    }
    Ok(out)
}

fn dzieci_kompresji_conn(conn: &Connection, sesje: &[String]) -> Result<Vec<(String, String)>, BladObs> {
    if sesje.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT s.id, s.parent_session_id FROM sessions s JOIN sessions p ON p.id = s.parent_session_id \
         WHERE s.parent_session_id IN ({}) AND p.end_reason = 'compression' ORDER BY s.started_at, s.id",
        sesje_miejsca(sesje.len())
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(parametry_sesji(sesje)))?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let id = wartosc_sql(row.get_ref(0)?)?;
        let rodzic_val = wartosc_sql(row.get_ref(1)?)?;
        out.push((tekst_wartosci(Some(&id)), tekst_wartosci(Some(&rodzic_val))));
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct StanSesji {
    max_id: i64,
    skompaktowane: i64,
}

fn stan_sesji_conn(conn: &Connection, sesje: &[String]) -> Result<StanSesji, BladObs> {
    if sesje.is_empty() {
        return Ok(StanSesji::default());
    }
    let sql = format!(
        "SELECT COALESCE(MAX(id), 0), COALESCE(SUM(compacted = 1), 0) FROM messages WHERE session_id IN ({})",
        sesje_miejsca(sesje.len())
    );
    let (max_id, skompaktowane) = conn.query_row(&sql, params_from_iter(parametry_sesji(sesje)), |row| {
        let max_id: i64 = row.get(0)?;
        let skompaktowane: i64 = row.get(1)?;
        Ok((max_id, skompaktowane))
    })?;
    Ok(StanSesji {
        max_id,
        skompaktowane,
    })
}

fn meta_json(raw: &Value) -> Option<Map<String, Value>> {
    let mut m = raw.clone();
    for _ in 0..2 {
        if let Value::String(s) = &m {
            m = serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
        }
    }
    match m {
        Value::Object(mapa) => Some(mapa),
        _ => None,
    }
}

fn bez_kontekstu_tury(tekst: &str) -> &str {
    match tekst.split_once(KONTEKST_TURY) {
        Some((przed, _)) => przed,
        None => tekst,
    }
}

fn tekst_tresci(content: &Value) -> String {
    match content {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut out: Vec<String> = Vec::new();
            for p in items {
                match p {
                    Value::String(s) => out.push(s.clone()),
                    Value::Object(mapa) => {
                        let obraz = matches!(
                            mapa.get("type"),
                            Some(Value::String(s))
                                if s == "image_url" || s == "input_image" || s == "image"
                        );
                        if obraz {
                            out.push("[screenshot]".to_owned());
                        } else if let Some(Value::String(s)) = mapa.get("text") {
                            out.push(s.clone());
                        }
                    }
                    _ => {}
                }
            }
            out.join("\n")
        }
        inne => tekst_pythona(inne),
    }
}

fn tresc_wiersza(raw: &Value, uzytkownik: bool) -> String {
    let dekodowane = if let Value::String(s) = raw
        && let Some(reszta) = s.strip_prefix(PREFIKS_JSON)
    {
        serde_json::from_str::<Value>(reszta).unwrap_or_else(|_| raw.clone())
    } else {
        raw.clone()
    };
    let tekst = tekst_tresci(&dekodowane);
    if uzytkownik {
        bez_kontekstu_tury(&tekst).to_owned()
    } else {
        tekst
    }
}

fn rodzaj_wiersza(rola: &str, display_kind: &Value, meta: Option<&Map<String, Value>>) -> Option<String> {
    let rodzaj = if prawdziwa(display_kind) {
        Some(tekst_pythona(display_kind))
    } else {
        None
    };
    if rola == "user" && rodzaj.as_deref() == Some("internal_notification") {
        let submission = meta
            .and_then(|m| m.get("submission_id"))
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_default();
        if submission.starts_with("run_") {
            return None;
        }
    }
    rodzaj
}

fn json_prawda(raw: &Value) -> bool {
    if let Value::String(s) = raw
        && let Ok(v) = serde_json::from_str::<Value>(s)
    {
        return prawdziwa(&v);
    }
    false
}

fn display_order_klucz(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

fn display_order_sql(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                SqlValue::Integer(i)
            } else if let Some(f) = n.as_f64() {
                SqlValue::Real(f)
            } else {
                SqlValue::Null
            }
        }
        Value::String(s) => SqlValue::Text(s.clone()),
        _ => SqlValue::Null,
    }
}

fn ostatni_uzytkownika_conn(conn: &Connection, sesje: &[String]) -> Result<(String, String), BladObs> {
    if sesje.is_empty() {
        return Ok((String::new(), String::new()));
    }
    let sql = format!(
        "SELECT content, display_kind, display_metadata FROM messages \
         WHERE session_id IN ({}) AND role = 'user' ORDER BY id DESC LIMIT 1",
        sesje_miejsca(sesje.len())
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(parametry_sesji(sesje)))?;
    let Some(row) = rows.next()? else {
        return Ok((String::new(), String::new()));
    };
    let content = wartosc_sql(row.get_ref(0)?)?;
    let display_kind = wartosc_sql(row.get_ref(1)?)?;
    let display_metadata = wartosc_sql(row.get_ref(2)?)?;
    let tresc = tresc_wiersza(&content, true);
    let meta = meta_json(&display_metadata);
    let rodzaj = rodzaj_wiersza("user", &display_kind, meta.as_ref()).unwrap_or_default();
    Ok((tresc, rodzaj))
}

fn wiadomosci_po_conn(conn: &Connection, sesje: &[String], po_id: i64) -> Result<Vec<(String, String)>, BladObs> {
    if sesje.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT session_id, role, content, tool_calls, display_kind, display_metadata, display_order \
         FROM messages WHERE session_id IN ({}) AND id > ? AND role IN ('assistant', 'user') \
         AND (active = 1 OR compacted = 1) ORDER BY id",
        sesje_miejsca(sesje.len())
    );
    let mut parametry = parametry_sesji(sesje);
    parametry.push(SqlValue::Integer(po_id));
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(parametry))?;
    let mut out: Vec<(String, String)> = Vec::new();
    let mut pozycje: HashSet<(String, i64)> = HashSet::new();
    while let Some(row) = rows.next()? {
        let session_val = wartosc_sql(row.get_ref(0)?)?;
        let role_val = wartosc_sql(row.get_ref(1)?)?;
        let session_id = tekst_wartosci(Some(&session_val));
        let role = tekst_wartosci(Some(&role_val));
        let content = wartosc_sql(row.get_ref(2)?)?;
        let tool_calls = wartosc_sql(row.get_ref(3)?)?;
        let display_kind = wartosc_sql(row.get_ref(4)?)?;
        let display_metadata = wartosc_sql(row.get_ref(5)?)?;
        let display_order = wartosc_sql(row.get_ref(6)?)?;
        let meta = meta_json(&display_metadata).unwrap_or_default();
        let rodzaj = rodzaj_wiersza(&role, &display_kind, Some(&meta)).unwrap_or_default();
        if role == "assistant" && (rodzaj != "" && rodzaj != "failed_turn" || json_prawda(&tool_calls)) {
            continue;
        }
        if role == "user" && !rodzaj.is_empty() {
            continue;
        }
        if meta.get("model_only").is_some_and(prawdziwa) {
            continue;
        }
        let tekst = system::py_strip(&tresc_wiersza(&content, role == "user")).to_owned();
        if tekst.is_empty() {
            continue;
        }
        if !display_order.is_null() {
            let klucz = display_order_klucz(&display_order);
            if let Some(k) = &klucz
                && pozycje.contains(&(session_id.clone(), *k))
            {
                continue;
            }
            let parametry_poz = vec![
                SqlValue::Text(session_id.clone()),
                display_order_sql(&display_order),
                SqlValue::Integer(po_id),
            ];
            let istnieje = conn
                .query_row(
                    "SELECT 1 FROM messages WHERE session_id = ? AND display_order = ? AND id <= ? LIMIT 1",
                    params_from_iter(parametry_poz),
                    |_| Ok(1i64),
                )
                .optional()?
                .is_some();
            if istnieje {
                continue;
            }
            if let Some(k) = klucz {
                pozycje.insert((session_id, k));
            }
        }
        out.push((role, tekst));
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------- rejestr i praca

fn transakcja<T>(
    db: &Rozmowy<BazaSqlite>,
    f: impl FnOnce(&mut hq_rozmowy::Kontekst<'_, crate::rozmowy::System>) -> Result<T, BladSqlite>,
) -> Result<T, BladSqlite> {
    crate::rejestr::z_k(|k| {
        let guard = db.tx_wejscie(k)?;
        match f(&mut *k) {
            Ok(v) => {
                db.tx_wyjscie(guard, true, k)?;
                Ok(v)
            }
            Err(e) => {
                let _ = db.tx_wyjscie(guard, false, k);
                Err(e)
            }
        }
    })
}

/// `Rejestr.zlec` bez ogłaszania (ogłasza wołający po zatwierdzeniu transakcji).
#[allow(clippy::too_many_arguments)]
fn zlec_przebieg(
    db: &Rozmowy<BazaSqlite>,
    watek_id: &str,
    wpis_id: Option<&str>,
    agent: &str,
    rola: &str,
    zrodlo: &str,
    lancuch_id: Option<&str>,
    lancuch_zrodlo: &str,
    kursor_budzenia: Option<(String, String, i64)>,
    prosba: &str,
    tekst: Option<&str>,
) -> Result<Map<String, Value>, BladSqlite> {
    let mut payload = Map::new();
    payload.insert("prosba".to_owned(), Value::String(prosba.to_owned()));
    payload.insert("obrazy".to_owned(), Value::Array(Vec::new()));
    let mut pola = Map::new();
    if let Some(t) = tekst {
        payload.insert("tekst".to_owned(), Value::String(t.to_owned()));
        payload.insert("wprost".to_owned(), Value::Bool(false));
        payload.insert("obrazy".to_owned(), Value::Array(Vec::new()));
        pola.insert(
            "payload_sha".to_owned(),
            Value::String(hq_kontekst::payload_sha(t, 0)),
        );
    }
    let zaplecze = db
        .watek(db.polaczenie(), watek_id)
        .ok()
        .flatten()
        .and_then(|w| w.get("zaplecze").cloned())
        .filter(prawdziwa)
        .map(|v| hq_rozmowy::tekst_z_value(&v))
        .unwrap_or_else(|| "hermes".to_owned());
    pola.insert("watek_id".to_owned(), Value::String(watek_id.to_owned()));
    pola.insert(
        "wpis_id".to_owned(),
        wpis_id
            .map(|s| Value::String(s.to_owned()))
            .unwrap_or(Value::Null),
    );
    pola.insert("agent".to_owned(), Value::String(agent.to_owned()));
    pola.insert("rola".to_owned(), Value::String(rola.to_owned()));
    pola.insert("zrodlo".to_owned(), Value::String(zrodlo.to_owned()));
    let lancuch = lancuch_id.map(str::to_owned).or_else(|| wpis_id.map(str::to_owned));
    pola.insert(
        "lancuch_id".to_owned(),
        lancuch.map(Value::String).unwrap_or(Value::Null),
    );
    pola.insert(
        "lancuch_zrodlo".to_owned(),
        Value::String(lancuch_zrodlo.to_owned()),
    );
    pola.insert("autor".to_owned(), Value::Null);
    pola.insert("payload".to_owned(), Value::Object(payload));
    pola.insert("nadzorowany".to_owned(), Value::Bool(false));
    pola.insert("ponowienie_z".to_owned(), Value::Null);
    pola.insert("hop".to_owned(), Value::from(0i64));
    pola.insert("zaplecze".to_owned(), Value::String(zaplecze));
    crate::rejestr::z_k(|k| db.dodaj_przebieg(k, kursor_budzenia, pola))
}

fn stan_pracy_value(s: &hq_prace::StanPracy) -> Value {
    let mut m = Map::new();
    m.insert("aktywne".to_owned(), Value::from(s.aktywne as u64));
    m.insert(
        "opis".to_owned(),
        Value::Array(s.opis.iter().cloned().map(Value::String).collect()),
    );
    m.insert("at".to_owned(), s.at.clone());
    Value::Object(m)
}

// ------------------------------------------------------------------------------------------- stan aktualizacji

fn domyslny_stan_aktualizacji() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("online".to_owned(), Value::Bool(false));
    m.insert("state".to_owned(), Value::String("unknown".to_owned()));
    m.insert("behind".to_owned(), Value::from(0i64));
    m
}

fn int_python(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn praca_z_pliku(jarvo_dir: &Path, now: f64) -> Value {
    let domyslne = || {
        let mut m = Map::new();
        m.insert("aktywne".to_owned(), Value::from(0i64));
        m.insert("opis".to_owned(), Value::Array(Vec::new()));
        Value::Object(m)
    };
    let plik = jarvo_dir.join("state").join("praca.json");
    let Ok(tekst) = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 1) else {
        return domyslne();
    };
    let Ok(Value::Object(d)) = serde_json::from_str::<Value>(&tekst) else {
        return domyslne();
    };
    let at = match d.get("at") {
        Some(v) if prawdziwa(v) => match float_json(v) {
            Ok(f) => f,
            Err(_) => return domyslne(),
        },
        _ => 0.0,
    };
    if !(now - at < PRACA_STALE_S) {
        return domyslne();
    }
    let aktywne = match d.get("aktywne") {
        Some(v) if prawdziwa(v) => match int_python(v) {
            Some(i) => i,
            None => return domyslne(),
        },
        _ => 0,
    };
    let opis: Vec<Value> = match d.get("opis") {
        Some(v) if prawdziwa(v) => match v {
            Value::Array(a) => a
                .iter()
                .take(12)
                .map(|x| Value::String(tekst_pythona(x).chars().take(120).collect()))
                .collect(),
            Value::String(s) => s.chars().take(12).map(|c| Value::String(c.to_string())).collect(),
            Value::Object(m) => m
                .keys()
                .take(12)
                .map(|k| Value::String(k.chars().take(120).collect()))
                .collect(),
            _ => return domyslne(),
        },
        _ => Vec::new(),
    };
    let mut m = Map::new();
    m.insert("aktywne".to_owned(), Value::from(aktywne));
    m.insert("opis".to_owned(), Value::Array(opis));
    Value::Object(m)
}

fn po_pracy_meta(db: &Arc<Rozmowy<BazaSqlite>>) -> Value {
    let Ok(Some(v)) = db.meta(db.polaczenie(), "aktualizacja_po_pracy", None) else {
        return Value::Null;
    };
    if v.is_empty() {
        return Value::Null;
    }
    match parsuj::<f64>(&v) {
        Some(f) if f.is_finite() => serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
        _ => Value::Null,
    }
}

fn zapisz_prosbe(plik: &Path) -> Result<(), BladObs> {
    if let Some(rodzic) = plik.parent() {
        fs::create_dir_all(rodzic).map_err(|e| BladObs::from(Blad::systemu(e, rodzic)))?;
    }
    let tmp = z_nazwa_sufiks(plik, ".tmp");
    fs::write(&tmp, b"update").map_err(|e| BladObs::from(Blad::systemu(e, &tmp)))?;
    przenosne::zamien(&tmp, plik).map_err(|e| BladObs::from(Blad::systemu2(e, &tmp, plik)))?;
    Ok(())
}

// ------------------------------------------------------------------------------------------- podagenci w tle

fn koncowy_stan(stan: &str) -> bool {
    matches!(
        stan,
        "completed" | "failed" | "error" | "interrupted" | "cancelled" | "timeout" | "stopped"
    )
}

fn koniec_z_dziennika(plik: &Path) -> String {
    let Ok(mut f) = File::open(plik) else {
        return String::new();
    };
    let Ok(rozmiar) = f.seek(SeekFrom::End(0)) else {
        return String::new();
    };
    let od = rozmiar.saturating_sub(8192);
    if f.seek(SeekFrom::Start(od)).is_err() {
        return String::new();
    }
    let mut dane = Vec::new();
    if f.read_to_end(&mut dane).is_err() {
        return String::new();
    }
    let tekst = String::from_utf8_lossy(&dane);
    let mut ostatni = String::new();
    for caps in KONIEC_W_DZIENNIKU.captures_iter(tekst.as_ref()) {
        if let Some(m) = caps.get(1) {
            ostatni = m.as_str().to_owned();
        }
    }
    ostatni
}

fn rodzic_n(p: &Path, n: usize) -> Option<&Path> {
    let mut cur = p;
    for _ in 0..n {
        cur = cur.parent()?;
    }
    Some(cur)
}

#[derive(Debug, Clone)]
struct ZadanieDelegacji {
    cel: String,
    stan: String,
}

#[derive(Debug, Clone)]
struct StanDelegacji {
    id: String,
    zadania: Vec<ZadanieDelegacji>,
    gotowe: i64,
    razem: i64,
    koniec: bool,
    przerwana: bool,
    mtime: f64,
    katalog: String,
}

fn stan_delegacji(katalog: &Path, start_bramy: Option<f64>) -> Option<StanDelegacji> {
    let plik = katalog.join("manifest.json");
    let tekst = fs::read_to_string(&plik).ok()?;
    let dane_val: Value = serde_json::from_str(&tekst).ok()?;
    let Value::Object(dane) = dane_val else {
        return None;
    };
    let mut mtime = mtime_f64_meta(&fs::metadata(&plik).ok()?);
    let start_bramy = match start_bramy {
        Some(v) => v,
        None => rodzic_n(katalog, 6)
            .map(|p| p.join("gateway.pid"))
            .and_then(|p| fs::metadata(p).ok())
            .map(|m| mtime_f64_meta(&m))
            .unwrap_or(0.0),
    };
    let mut zadania: Vec<ZadanieDelegacji> = Vec::new();
    if let Some(Value::Array(lista)) = dane.get("tasks").filter(|v| prawdziwa(v)) {
        for (i, t) in lista.iter().enumerate() {
            let Some(t) = t.as_object() else {
                continue;
            };
            let nr = match t.get("index") {
                Some(v) => {
                    let s = tekst_pythona(v);
                    if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) {
                        s.parse::<i64>().unwrap_or(i as i64)
                    } else {
                        i as i64
                    }
                }
                None => i as i64,
            };
            let mut stan = match t.get("status") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => String::new(),
            };
            let dziennik = katalog.join(format!("task-{nr}.log"));
            if let Ok(meta) = fs::metadata(&dziennik) {
                let tm = mtime_f64_meta(&meta);
                if tm > mtime {
                    mtime = tm;
                }
            }
            if !koncowy_stan(&stan) {
                let z_dziennika = koniec_z_dziennika(&dziennik);
                if !z_dziennika.is_empty() {
                    stan = z_dziennika;
                }
            }
            let cel = match t.get("goal") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => String::new(),
            };
            zadania.push(ZadanieDelegacji {
                cel: cel.chars().take(300).collect(),
                stan,
            });
        }
    }
    if zadania.is_empty() {
        return None;
    }
    let mut przerwana = false;
    if start_bramy > mtime && zadania.iter().any(|z| !koncowy_stan(&z.stan)) {
        przerwana = true;
        for z in &mut zadania {
            if !koncowy_stan(&z.stan) {
                z.stan = "interrupted".to_owned();
            }
        }
    }
    przerwana = przerwana || zadania.iter().any(|z| z.stan == "interrupted");
    let gotowe = zadania.iter().filter(|z| koncowy_stan(&z.stan)).count() as i64;
    let razem = zadania.len() as i64;
    let id = match dane.get("delegation_id") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => nazwa_path(katalog),
    };
    Some(StanDelegacji {
        id,
        zadania,
        gotowe,
        razem,
        koniec: gotowe == razem,
        przerwana,
        mtime,
        katalog: tekst_sciezki(katalog),
    })
}

fn tekst_budzenia_podagentow(d: &StanDelegacji) -> String {
    let mut linie = vec![format!(
        "[podagenci] Delegacja {}: {} z {} skończonych.",
        d.id, d.gotowe, d.razem
    )];
    for z in &d.zadania {
        let cel: String = z.cel.chars().take(140).collect();
        linie.push(format!("- {cel} ({})", z.stan));
    }
    linie.push(String::new());
    linie.push(format!(
        "Wyniki i dzienniki podagentów: {}/ (task-<n>.log, ostatnie linie to podsumowanie).",
        d.katalog
    ));
    if d.przerwana {
        linie.push(
            "Restart bramy przerwał podagentów oznaczonych interrupted: z dzienników ustal, co już zrobili, \
             przerwane części daj od nowa podagentom delegate_task i powiedz właścicielowi jednym zdaniem, \
             że praca była przerwana i ruszyła dalej."
                .to_owned(),
        );
    } else {
        linie.push("Sprawdź je i dokończ zadanie właściciela jednym raportem.".to_owned());
    }
    linie.join("\n")
}

// ------------------------------------------------------------------------------------------- obserwator

struct Pliki {
    agenci: PathBuf,
    aktualizacja: PathBuf,
    kanban: PathBuf,
}

struct SygPlikow {
    agenci: Syg,
    aktualizacja: Syg,
}

#[derive(Clone)]
struct GrupaSesji {
    agent: String,
    czlonkowie: Vec<((String, String), Vec<String>)>,
}

struct Stan {
    syg_plikow: SygPlikow,
    syg_profili: HashMap<String, Syg>,
    czlonkowie: HashMap<(String, String, String), StanSesji>,
    karty: Vec<hq_prace::KartaPracy>,
    karty_syg: Option<Syg>,
    dzierzawy: Vec<hq_prace::ObcaTura>,
    dzierzawy_at: f64,
    praca: Option<(usize, Vec<String>)>,
    praca_at: f64,
    zero_od: Option<f64>,
    przypinanie_at: f64,
    podagenci_at: f64,
    obudzone: HashSet<(String, String)>,
    budzenia_syg: Option<Syg>,
    budzenia_ponow_at: f64,
    budzenia_blad_do: f64,
    sesje_wersja: Option<WersjaDanych>,
    sesje_lista: Arc<Vec<Map<String, Value>>>,
    sesje_grupy: Arc<Vec<GrupaSesji>>,
    sesje_nasze: HashSet<(String, String)>,
    petla: Option<JoinHandle<()>>,
    porzadki: Option<JoinHandle<()>>,
}

struct Wewnetrzny {
    rej: Rejestr,
    home: PathBuf,
    jarvo_dir: PathBuf,
    pliki: Pliki,
    praca_json: PathBuf,
    czytnik: Czytnik,
    stan: Mutex<Stan>,
    dziala: AtomicBool,
    cykl_ms: AtomicU64,
    bledy: AtomicU64,
}

/// Uchwyt obserwatora; klonowanie jest tanie (`Arc`), `zamknij` zatrzymuje pętlę i porządki.
#[derive(Clone)]
pub(crate) struct Obserwator {
    wewn: Arc<Wewnetrzny>,
}

impl fmt::Debug for Obserwator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Obserwator")
            .field("home", &self.wewn.home)
            .finish_non_exhaustive()
    }
}

impl Obserwator {
    fn nowy(rej: Rejestr) -> Self {
        let home = rej.home().to_path_buf();
        let jarvo_dir = hq_hq_core::jarvo_dir(&home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
        let pliki = Pliki {
            agenci: jarvo_dir.join("state").join("agenci.json"),
            aktualizacja: jarvo_dir.join("state").join("update.json"),
            kanban: home.join("kanban.db"),
        };
        let praca_json = jarvo_dir.join("state").join("praca.json");
        let syg_plikow = SygPlikow {
            agenci: syg_pliku(&pliki.agenci),
            aktualizacja: syg_pliku(&pliki.aktualizacja),
        };
        let czytnik = Czytnik::nowy(home.clone(), jarvo_dir.clone());
        let stan = Stan {
            syg_plikow,
            syg_profili: HashMap::new(),
            czlonkowie: HashMap::new(),
            karty: Vec::new(),
            karty_syg: None,
            dzierzawy: Vec::new(),
            dzierzawy_at: 0.0,
            praca: None,
            praca_at: 0.0,
            zero_od: None,
            przypinanie_at: 0.0,
            podagenci_at: 0.0,
            obudzone: HashSet::new(),
            budzenia_syg: None,
            budzenia_ponow_at: 0.0,
            budzenia_blad_do: 0.0,
            sesje_wersja: None,
            sesje_lista: Arc::new(Vec::new()),
            sesje_grupy: Arc::new(Vec::new()),
            sesje_nasze: HashSet::new(),
            petla: None,
            porzadki: None,
        };
        Obserwator {
            wewn: Arc::new(Wewnetrzny {
                rej,
                home,
                jarvo_dir,
                pliki,
                praca_json,
                czytnik,
                stan: Mutex::new(stan),
                dziala: AtomicBool::new(true),
                cykl_ms: AtomicU64::new(0),
                bledy: AtomicU64::new(0),
            }),
        }
    }

    fn log(&self, tekst: &str) {
        eprintln!("{tekst}");
    }

    fn dziala(&self) -> bool {
        self.wewn.dziala.load(Ordering::SeqCst)
    }

    fn zablokuj_stan(&self) -> MutexGuard<'_, Stan> {
        zablokuj(&self.wewn.stan)
    }

    fn stan_aktualizacji(&self, db: &Arc<Rozmowy<BazaSqlite>>) -> Result<Value, BladObs> {
        let update_file = self.wewn.jarvo_dir.join("state").join("update.json");
        let request_file = self.wewn.jarvo_dir.join("state").join("update-request");
        let mut stan = match przenosne::czytaj_tekst(&update_file, Kodowanie::Utf8, 1) {
            Ok(tekst) => match serde_json::from_str::<Value>(&tekst) {
                Ok(Value::Object(mapa)) => mapa,
                Ok(_) => return Err(BladObs::new("AttributeError")),
                Err(_) => domyslny_stan_aktualizacji(),
            },
            Err(_) => domyslny_stan_aktualizacji(),
        };
        let now = hq_prace::teraz_epoch();
        let mut last: Option<f64> = None;
        for k in ["checked_at", "started_at", "finished_at", "beat"] {
            let val = match stan.get(k) {
                None | Some(Value::Null) => 0.0,
                Some(Value::Bool(b)) => {
                    if *b {
                        1.0
                    } else {
                        0.0
                    }
                }
                Some(Value::Number(n)) => n.as_f64().ok_or_else(|| BladObs::new("TypeError"))?,
                Some(Value::String(s)) if s.is_empty() => 0.0,
                Some(Value::Array(a)) if a.is_empty() => 0.0,
                Some(Value::Object(m)) if m.is_empty() => 0.0,
                Some(_) => return Err(BladObs::new("TypeError")),
            };
            last = Some(match last {
                None => val,
                Some(cur) => {
                    if val > cur {
                        val
                    } else {
                        cur
                    }
                }
            });
        }
        let last = last.unwrap_or(0.0);
        if last.is_nan() {
            return Err(BladObs::new("ValueError"));
        }
        if last.is_infinite() {
            return Err(BladObs::new("OverflowError"));
        }
        let online = now - last < UPDATER_STALE_S;
        let pending = request_file.exists();
        let silent_for = if last != 0.0 {
            Value::from((now - last) as i64)
        } else {
            Value::Null
        };
        stan.insert("online".to_owned(), Value::Bool(online));
        stan.insert("pending".to_owned(), Value::Bool(pending));
        stan.insert("silent_for".to_owned(), silent_for);
        if !online && (stan.get("state").and_then(Value::as_str) == Some("updating") || pending) {
            stan.insert("state".to_owned(), Value::String("stalled".to_owned()));
        }
        stan.insert("natywnie".to_owned(), Value::Bool(true));
        if !online {
            let mut rada = Map::new();
            rada.insert("komunikat".to_owned(), Value::String(RADA_POMOCNIKA_PL.to_owned()));
            rada.insert(
                "komunikat_en".to_owned(),
                Value::String(RADA_POMOCNIKA_EN.to_owned()),
            );
            rada.insert(
                "polecenie".to_owned(),
                Value::String(RADA_POMOCNIKA_POLECENIE.to_owned()),
            );
            stan.insert("rada".to_owned(), Value::Object(rada));
        }
        stan.insert("praca".to_owned(), praca_z_pliku(&self.wewn.jarvo_dir, now));
        stan.insert("po_pracy".to_owned(), po_pracy_meta(db));
        Ok(Value::Object(stan))
    }

    // ------------------------------------------------------------------------------------------- pętla
    async fn petla(&self) {
        while self.dziala() {
            let t0 = Instant::now();
            if let Err(e) = self.cykl().await {
                self.wewn.bledy.fetch_add(1, Ordering::SeqCst);
                self.log(&format!("jarvo-hq: obserwator: {}", e.nazwa));
            }
            let ms = (t0.elapsed().as_secs_f64() * 1000.0) as u64;
            self.wewn.cykl_ms.store(ms, Ordering::SeqCst);
            if !self.dziala() {
                break;
            }
            let sen = if self.wewn.rej.aktywne_liczba() > 0 {
                0.5
            } else {
                1.0
            };
            tokio::time::sleep(Duration::from_secs_f64(sen)).await;
        }
    }

    async fn cykl(&self) -> Result<(), BladObs> {
        let db = self.wewn.rej.db().map_err(BladObs::from)?;
        let teraz = zegar();
        let zmienione_profile = self.profile(&db).await?;
        for (nazwa, typ) in [("agenci", "agenci.zmiana"), ("aktualizacja", "aktualizacja")] {
            let s = if nazwa == "agenci" {
                syg_pliku(&self.wewn.pliki.agenci)
            } else {
                syg_pliku(&self.wewn.pliki.aktualizacja)
            };
            let zmienione = {
                let mut st = self.zablokuj_stan();
                let stare = if nazwa == "agenci" {
                    &mut st.syg_plikow.agenci
                } else {
                    &mut st.syg_plikow.aktualizacja
                };
                if *stare != s {
                    *stare = s;
                    true
                } else {
                    false
                }
            };
            if zmienione {
                let dane = if nazwa == "aktualizacja" {
                    self.stan_aktualizacji(&db)?
                } else {
                    Value::Object(Map::new())
                };
                self.wewn.rej.hub().nadaj(typ, dane, None);
            }
        }
        self.praca_floty(&db, teraz, !zmienione_profile.is_empty()).await?;
        let blad_do = {
            let st = self.zablokuj_stan();
            st.budzenia_blad_do
        };
        if teraz >= blad_do {
            if let Err(e) = self.budzenia_kanbana(&db, teraz).await {
                if e.catchable_budzenia() {
                    self.wewn.bledy.fetch_add(1, Ordering::SeqCst);
                    {
                        let mut st = self.zablokuj_stan();
                        st.budzenia_blad_do = teraz + BUDZENIA_PO_BLEDZIE_S;
                    }
                    self.log(&format!(
                        "jarvo-hq: budzenia kanbana, ponowię odczyt za {:.0} s: {}",
                        BUDZENIA_PO_BLEDZIE_S, e.nazwa
                    ));
                } else {
                    return Err(e);
                }
            }
        }
        self.podagenci(&db, teraz)?;
        self.moze_porzadki(teraz);
        Ok(())
    }

    fn moze_porzadki(&self, teraz: f64) {
        if !self.dziala() {
            return;
        }
        let nowe = {
            let mut st = self.zablokuj_stan();
            if teraz - st.przypinanie_at >= PRZYPINANIE_S
                && st.porzadki.as_ref().is_none_or(|h| h.is_finished())
            {
                st.przypinanie_at = teraz;
                true
            } else {
                false
            }
        };
        if !nowe {
            return;
        }
        let obs = self.clone();
        let handle = tokio::spawn(async move {
            obs.porzadki_co_minute(teraz).await;
        });
        let mut st = self.zablokuj_stan();
        if self.dziala() {
            st.porzadki = Some(handle);
        } else {
            handle.abort();
        }
    }

    async fn porzadki_co_minute(&self, teraz: f64) {
        if !self.dziala() {
            return;
        }
        let wynik = async {
            self.przypnij().await?;
            self.sprzataj(teraz).await
        }
        .await;
        if let Err(e) = wynik {
            self.wewn.bledy.fetch_add(1, Ordering::SeqCst);
            self.log(&format!(
                "jarvo-hq: obserwator, przypinanie i sprzątanie: {}",
                e.nazwa
            ));
        }
    }

    // ------------------------------------------------------------------------------------------- profile
    fn odswiez_sesje(&self, db: &Arc<Rozmowy<BazaSqlite>>) -> Result<(), BladObs> {
        let wersja = crate::rejestr::z_k(|k| db.wersja_danych(k)).ok().flatten();
        {
            let st = self.zablokuj_stan();
            if wersja.is_some() && wersja == st.sesje_wersja {
                return Ok(());
            }
        }
        let lista = db
            .sesje_czlonkow(db.polaczenie(), None, false)
            .map_err(BladObs::from)?;
        let mut nasze: HashSet<(String, String)> = HashSet::new();
        let mut grupy: Vec<GrupaSesji> = Vec::new();
        for s in &lista {
            let agent = pole_tekst(s, "agent");
            let sesja_id = pole_tekst(s, "sesja_id");
            nasze.insert((agent.clone(), sesja_id.clone()));
            if s.get("watek_id").is_some_and(prawdziwa) {
                let wid = pole_tekst(s, "watek_id");
                let rola = pole_tekst(s, "rola");
                let idx = match grupy.iter().position(|g| g.agent == agent) {
                    Some(i) => i,
                    None => {
                        grupy.push(GrupaSesji {
                            agent: agent.clone(),
                            czlonkowie: Vec::new(),
                        });
                        grupy.len() - 1
                    }
                };
                let grupa = &mut grupy[idx];
                let klucz = (wid, rola);
                match grupa.czlonkowie.iter().position(|(k, _)| k == &klucz) {
                    Some(i) => grupa.czlonkowie[i].1.push(sesja_id),
                    None => grupa.czlonkowie.push((klucz, vec![sesja_id])),
                }
            }
        }
        let mut st = self.zablokuj_stan();
        st.sesje_lista = Arc::new(lista);
        st.sesje_grupy = Arc::new(grupy);
        st.sesje_nasze = nasze;
        st.sesje_wersja = wersja;
        Ok(())
    }

    async fn profile(&self) -> Result<HashSet<String>, BladObs> {
        let db = self.wewn.rej.db().map_err(BladObs::from)?;
        self.odswiez_sesje(&db)?;
        let grupy = {
            let st = self.zablokuj_stan();
            Arc::clone(&st.sesje_grupy)
        };
        let mut zmienione = HashSet::new();
        for grupa in grupy.iter() {
            let agent = grupa.agent.clone();
            let sciezka = match self.wewn.czytnik.state_db(&agent) {
                Ok(p) => p,
                Err(e) if e.czy_value() => continue,
                Err(e) => return Err(e),
            };
            let s = syg_pliku(&sciezka);
            let nowy = {
                let mut st = self.zablokuj_stan();
                if st.syg_profili.get(&agent) == Some(&s) {
                    false
                } else {
                    st.syg_profili.insert(agent.clone(), s);
                    true
                }
            };
            if !nowy {
                continue;
            }
            zmienione.insert(agent.clone());
            let obs = self.clone();
            let db2 = db.clone();
            let agent2 = agent.clone();
            let czlonkowie = grupa.czlonkowie.clone();
            let wynik = tokio::task::spawn_blocking(move || {
                obs.czlonkowie_profilu_blok(&db2, &agent2, &czlonkowie)
            })
            .await;
            match wynik {
                Ok(Ok(())) => {}
                Ok(Err(e)) => return Err(e),
                Err(_) => return Err(BladObs::runtime()),
            }
            self.wewn.rej.zmiana_stanu(Some(agent.as_str()));
        }
        Ok(zmienione)
    }

    fn blad_czlonka(&self, agent: &str, wid: &str, e: &BladObs) {
        self.wewn.bledy.fetch_add(1, Ordering::SeqCst);
        self.log(&format!("jarvo-hq: obserwator {agent}/{wid}: {}", e.nazwa));
    }

    fn czytnik_sonda<T>(
        &self,
        agent: &str,
        conn: Option<&Connection>,
        f: impl FnOnce(&Connection) -> Result<T, BladObs>,
        domyslna: T,
    ) -> T {
        let Some(conn) = conn else {
            return domyslna;
        };
        match f(conn) {
            Ok(v) => v,
            Err(e) => {
                self.log(&format!("jarvo-hq: sonda state.db {agent} ({})", e.nazwa));
                domyslna
            }
        }
    }

    fn czlonkowie_profilu_blok(
        &self,
        db: &Arc<Rozmowy<BazaSqlite>>,
        agent: &str,
        czlonkowie: &[((String, String), Vec<String>)],
    ) -> Result<(), BladObs> {
        if !self.dziala() {
            return Ok(());
        }
        let sciezka = match self.wewn.czytnik.state_db(agent) {
            Ok(p) => Some(p),
            Err(e) if e.czy_value() => None,
            Err(e) => {
                for ((wid, _), _) in czlonkowie {
                    self.blad_czlonka(agent, wid, &e);
                }
                return Ok(());
            }
        };
        let polaczenie = match sciezka {
            Some(p) if p.exists() => match otworz_odczyt(&p) {
                Ok(c) => Some(c),
                Err(e) => {
                    self.log(&format!("jarvo-hq: sonda state.db {agent} ({})", e.nazwa));
                    None
                }
            },
            _ => None,
        };
        for ((wid, rola), rodowod) in czlonkowie {
            if !self.dziala() {
                break;
            }
            let dzieci = self.czytnik_sonda(
                agent,
                polaczenie.as_ref(),
                |c| dzieci_kompresji_conn(c, rodowod),
                Vec::new(),
            );
            let rodowod2 = match self.przedluz(db, agent, wid, rola, rodowod.clone(), dzieci) {
                Ok(r) => r,
                Err(e) => {
                    self.blad_czlonka(agent, wid, &e);
                    continue;
                }
            };
            let st = self.czytnik_sonda(
                agent,
                polaczenie.as_ref(),
                |c| stan_sesji_conn(c, &rodowod2),
                StanSesji::default(),
            );
            if let Err(e) = self.czlonk(db, agent, wid, rola, &rodowod2, st, polaczenie.as_ref()) {
                self.blad_czlonka(agent, wid, &e);
            }
        }
        Ok(())
    }

    fn przedluz(
        &self,
        db: &Arc<Rozmowy<BazaSqlite>>,
        agent: &str,
        wid: &str,
        rola: &str,
        mut rodowod: Vec<String>,
        dzieci: Vec<(String, String)>,
    ) -> Result<Vec<String>, BladObs> {
        let mut znane: HashSet<String> = rodowod.iter().cloned().collect();
        for (dziecko, rodzic) in dzieci {
            if znane.contains(&dziecko) {
                continue;
            }
            let wynik = crate::rejestr::z_k(|k| {
                db.ustaw_sesje(
                    k,
                    wid,
                    agent,
                    &dziecko,
                    rola,
                    "kompresja",
                    Some(rodzic.as_str()),
                    false,
                )
            });
            match wynik {
                Ok(_) => {}
                Err(e) if jest_value_error(&e) => continue,
                Err(e) => return Err(BladObs::from(e)),
            }
            znane.insert(dziecko.clone());
            rodowod.push(dziecko);
            self.log(&format!(
                "jarvo-hq: wątek {wid}: rodowód {agent} przedłużony po kompresji"
            ));
            self.notka_kompresji(db, wid, agent)?;
        }
        Ok(rodowod)
    }

    fn czlonk(
        &self,
        db: &Arc<Rozmowy<BazaSqlite>>,
        agent: &str,
        wid: &str,
        rola: &str,
        rodowod: &[String],
        st: StanSesji,
        conn: Option<&Connection>,
    ) -> Result<(), BladObs> {
        let klucz = (wid.to_owned(), agent.to_owned(), rola.to_owned());
        let poprzedni = {
            let mut stan = self.zablokuj_stan();
            stan.czlonkowie.insert(klucz, st)
        };
        let czl = db
            .czlonek(db.polaczenie(), wid, agent, rola)
            .map_err(BladObs::from)?
            .unwrap_or_default();
        let odczyt = wartosc_i64(czl.get("odczyt_id"));
        if st.max_id > odczyt {
            let (tresc, rodzaj) = self.czytnik_sonda(
                agent,
                conn,
                |c| ostatni_uzytkownika_conn(c, rodowod),
                (String::new(), String::new()),
            );
            if !self.nasza_tura(db, wid, agent, rola, &tresc, &rodzaj)? {
                let nowe = self.czytnik_sonda(
                    agent,
                    conn,
                    |c| wiadomosci_po_conn(c, rodowod, odczyt),
                    Vec::new(),
                );
                let wiadomosci = self.wiadomosci(&nowe);
                self.nowe_wiersze(db, wid, agent, rola, &tresc, wiadomosci)?;
            }
            let _ = crate::rejestr::z_k(|k| {
                db.zmien_czlonek(k, wid, agent, rola, None, Some(st.max_id), 0)
            })
            .map_err(BladObs::from)?;
        }
        if let Some(poprzedni) = poprzedni
            && st.skompaktowane != poprzedni.skompaktowane
        {
            self.wewn.rej.hub().nadaj(
                "watek.os",
                json!({"watek_id": wid, "agent": agent, "pelny": true}),
                Some(wid),
            );
            if st.skompaktowane > poprzedni.skompaktowane {
                self.notka_kompresji(db, wid, agent)?;
            }
        }
        Ok(())
    }

    fn nasza_tura(
        &self,
        db: &Arc<Rozmowy<BazaSqlite>>,
        wid: &str,
        agent: &str,
        rola: &str,
        tresc: &str,
        rodzaj: &str,
    ) -> Result<bool, BladObs> {
        if tresc.is_empty() {
            return Ok(true);
        }
        let przebiegi = db
            .przebiegi_watku(db.polaczenie(), wid, false)
            .map_err(BladObs::from)?;
        let pasujace: Vec<&Map<String, Value>> = przebiegi
            .iter()
            .filter(|p| {
                let rola_p = {
                    let r = pole_tekst(p, "rola");
                    if r.is_empty() { "rozmowa".to_owned() } else { r }
                };
                pole_tekst(p, "agent") == agent && rola_p == rola
            })
            .collect();
        if rodzaj == "steer" {
            for p in &pasujace {
                if !p.get("dopisany_do").is_some_and(prawdziwa) {
                    continue;
                }
                let prosba = p
                    .get("payload")
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("prosba"))
                    .map(|v| if prawdziwa(v) { tekst_pythona(v) } else { String::new() })
                    .unwrap_or_default();
                if crate::czytnik::dopisek_w_steerze(tresc, &prosba) {
                    return Ok(true);
                }
            }
        }
        let sha = sha256_hex(tresc.as_bytes());
        Ok(pasujace
            .iter()
            .any(|p| p.get("payload_sha").and_then(Value::as_str) == Some(sha.as_str())))
    }

    fn wiadomosci(&self, nowe: &[(String, String)]) -> i64 {
        let mut n = 0i64;
        for (rola, tekst) in nowe {
            if rola == "assistant" {
                if !hq_scalanie::bez_ciszy(tekst).is_empty() {
                    n += 1;
                }
            } else if hq_budzenia::rutyna(tekst).is_some() {
                n += 1;
            }
        }
        n
    }

    fn nowe_wiersze(
        &self,
        db: &Arc<Rozmowy<BazaSqlite>>,
        wid: &str,
        agent: &str,
        rola: &str,
        tresc: &str,
        wiadomosci: i64,
    ) -> Result<(), BladObs> {
        self.wewn.rej.hub().nadaj(
            "watek.os",
            json!({"watek_id": wid, "agent": agent}),
            Some(wid),
        );
        if rola == "nadzor" || wiadomosci <= 0 {
            return Ok(());
        }
        let b = hq_budzenia::parsuj(tresc);
        let r = if b.is_none() {
            hq_budzenia::rutyna(tresc)
        } else {
            None
        };
        let nazwy = self.wewn.czytnik.agenci_nazwy_wyswietlane()?;
        let podglad = if let Some(b) = &b {
            let wykonawca = nazwy
                .get(&b.wykonawca)
                .map(tekst_pythona)
                .unwrap_or_else(|| b.wykonawca.clone());
            format!("Karta „{}” · {} · {}", b.tytul, wykonawca, b.status_pl)
        } else if let Some(r) = &r {
            let nazwa = nazwy
                .get(agent)
                .map(tekst_pythona)
                .unwrap_or_else(|| agent.to_owned());
            let tekst = system::py_split(&r.tekst).collect::<Vec<_>>().join(" ");
            format!(
                "{nazwa} · {}: {}",
                r.nazwa,
                tekst.chars().take(120).collect::<String>()
            )
        } else {
            let nazwa = nazwy
                .get(agent)
                .map(tekst_pythona)
                .unwrap_or_else(|| agent.to_owned());
            format!("{nazwa}: wiadomość spoza aplikacji")
        };
        let otwarty = self.wewn.rej.hub().subskrybowane_watki().contains(wid);
        let plus = if otwarty { 0 } else { wiadomosci };
        let at = zegar();
        let w = crate::rejestr::z_k(|k| {
            db.aktywnosc(k, wid, at, Some(podglad), plus, None, None)
        })
        .map_err(BladObs::from)?;
        if let Some(w) = w {
            let mut wybor = Map::new();
            for k in [
                "id",
                "tytul",
                "przypiety",
                "archiwum",
                "usuniety_at",
                "rodzaj",
                "kanal",
                "czlonkowie",
                "ostatni_agenci",
                "aktywnosc_at",
                "nieprzeczytane",
                "status",
                "podglad",
                "koordynator",
            ] {
                wybor.insert(k.to_owned(), w.get(k).cloned().unwrap_or(Value::Null));
            }
            let mut dane = Map::new();
            dane.insert("watek".to_owned(), Value::Object(wybor));
            self.wewn
                .rej
                .hub()
                .nadaj("watek.zmiana", Value::Object(dane), None);
        }
        Ok(())
    }

    fn notka_kompresji(
        &self,
        db: &Arc<Rozmowy<BazaSqlite>>,
        wid: &str,
        agent: &str,
    ) -> Result<(), BladObs> {
        let mut dane = Map::new();
        dane.insert("typ".to_owned(), Value::String("kompresja".to_owned()));
        dane.insert("agent".to_owned(), Value::String(agent.to_owned()));
        let w = crate::rejestr::z_k(|k| {
            db.dodaj_wpis(
                k,
                wid,
                "system",
                "Streszczenie wcześniejszej rozmowy",
                "",
                &[],
                "jarvo",
                &[],
                &[],
                &dane,
                None,
                None,
            )
        })
        .map_err(BladObs::from)?;
        self.wewn
            .rej
            .hub()
            .nadaj("watek.wpis", json!({"watek_id": wid, "wpis": w}), Some(wid));
        Ok(())
    }

    // ------------------------------------------------------------------------------------------- praca floty
    async fn praca_floty(
        &self,
        db: &Arc<Rozmowy<BazaSqlite>>,
        teraz: f64,
        zmiana_profili: bool,
    ) -> Result<(), BladObs> {
        let s = syg_pliku(&self.wewn.pliki.kanban);
        let karty_zmiana = {
            let mut st = self.zablokuj_stan();
            if st.karty_syg != Some(s) {
                st.karty_syg = Some(s);
                true
            } else {
                false
            }
        };
        if karty_zmiana {
            let kanban = self.wewn.pliki.kanban.clone();
            let karty = tokio::task::spawn_blocking(move || {
                let mut przerwanie = || Ok::<(), io::Error>(());
                hq_prace::karty_w_toku(&kanban, &mut przerwanie)
            })
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or_default();
            let karty: Vec<hq_prace::KartaPracy> = karty
                .into_iter()
                .map(|k| hq_prace::KartaPracy {
                    wykonawca: Value::String(k.wykonawca),
                    tytul: Value::String(k.tytul),
                })
                .collect();
            {
                let mut st = self.zablokuj_stan();
                st.karty = karty;
            }
        }
        let odswiez_dzierzawy = {
            let st = self.zablokuj_stan();
            zmiana_profili || teraz - st.dzierzawy_at >= DZIERZAWY_S
        };
        if odswiez_dzierzawy {
            {
                let mut st = self.zablokuj_stan();
                st.dzierzawy_at = teraz;
            }
            self.odswiez_sesje(db)?;
            let nasze = {
                let st = self.zablokuj_stan();
                st.sesje_nasze.clone()
            };
            let agenci = self.wewn.czytnik.agenci_nazwy()?;
            let czytnik = self.wewn.czytnik.clone();
            let obce = tokio::task::spawn_blocking(move || {
                let mut obce = Vec::new();
                for agent in agenci {
                    for d in czytnik.dzierzawy_profilu(&agent, teraz) {
                        if !nasze.contains(&(agent.clone(), d.sesja_id.clone())) {
                            obce.push(hq_prace::ObcaTura {
                                agent: Value::String(agent.clone()),
                                platforma: Value::String(d.platforma),
                            });
                        }
                    }
                }
                obce
            })
            .await
            .map_err(|_| BladObs::runtime())?;
            {
                let mut st = self.zablokuj_stan();
                st.dzierzawy = obce;
            }
        }
        let aktywne = db
            .przebiegi_aktywne(db.polaczenie())
            .map_err(BladObs::from)?;
        let przebiegi: Vec<hq_prace::Przebieg> = aktywne
            .into_iter()
            .filter(|p| {
                matches!(
                    pole_tekst(p, "stan").as_str(),
                    "wysylanie"
                        | "przyjety"
                        | "pracuje"
                        | "czeka_na_ture"
                        | "czeka_na_zgode"
                        | "zatrzymywanie"
                )
            })
            .map(|p| hq_prace::Przebieg {
                agent: p.get("agent").cloned().unwrap_or(Value::Null),
            })
            .collect();
        let nazwy = self.wewn.czytnik.agenci_nazwy_wyswietlane()?;
        let (karty, dzierzawy) = {
            let st = self.zablokuj_stan();
            (st.karty.clone(), st.dzierzawy.clone())
        };
        let stan = hq_prace::praca(
            &przebiegi,
            &karty,
            &dzierzawy,
            &nazwy,
            Some(Value::from(teraz)),
            || Value::Null,
        );
        let dane = stan_pracy_value(&stan);
        let klucz = (stan.aktywne, stan.opis.clone());
        let zapisz = {
            let mut st = self.zablokuj_stan();
            let zmiana = st.praca.as_ref() != Some(&klucz) || teraz - st.praca_at >= PRACA_ODSWIEZ_S;
            if zmiana {
                st.praca = Some(klucz);
                st.praca_at = teraz;
            }
            zmiana
        };
        if zapisz {
            let plik = self.wewn.praca_json.clone();
            let dane2 = dane.clone();
            let wynik = tokio::task::spawn_blocking(move || {
                let mut przerwanie = || Ok::<(), io::Error>(());
                hq_prace::zapisz(&plik, &dane2, 40, &mut przerwanie)
            })
            .await
            .map_err(|_| BladObs::runtime())?;
            if let Err(e) = wynik {
                let b = BladObs::from(e);
                self.log(&format!("jarvo-hq: praca.json: {}", b.nazwa));
            }
        }
        self.aktualizacja_po_pracy(db, teraz, stan.aktywne as i64)
            .await?;
        Ok(())
    }

    async fn aktualizacja_po_pracy(
        &self,
        db: &Arc<Rozmowy<BazaSqlite>>,
        teraz: f64,
        aktywne: i64,
    ) -> Result<(), BladObs> {
        let meta = db
            .meta(db.polaczenie(), "aktualizacja_po_pracy", None)
            .map_err(BladObs::from)?;
        if !meta.is_some_and(|s| !s.is_empty()) {
            {
                let mut st = self.zablokuj_stan();
                st.zero_od = None;
            }
            return Ok(());
        }
        if aktywne != 0 {
            {
                let mut st = self.zablokuj_stan();
                st.zero_od = None;
            }
            return Ok(());
        }
        let zero_od = {
            let mut st = self.zablokuj_stan();
            *st.zero_od.get_or_insert(teraz)
        };
        if teraz - zero_od < PO_PRACY_CISZA_S {
            return Ok(());
        }
        {
            let mut st = self.zablokuj_stan();
            st.zero_od = None;
        }
        let stan = self.stan_aktualizacji(db)?;
        let stan = if stan.is_object() {
            stan
        } else {
            Value::Object(Map::new())
        };
        let jest_updating = stan.get("state").and_then(Value::as_str) == Some("updating");
        if !jest_updating {
            let prosba = self.wewn.jarvo_dir.join("state").join("update-request");
            let wynik = tokio::task::spawn_blocking(move || zapisz_prosbe(&prosba))
                .await
                .map_err(|_| BladObs::runtime())?;
            if let Err(e) = wynik {
                self.log(&format!("jarvo-hq: aktualizacja po pracy: {}", e.nazwa));
                return Ok(());
            }
            self.log("jarvo-hq: aktualizacja po pracy: prośba zapisana (30 s bez pracy)");
        }
        crate::rejestr::z_k(|k| db.usun_meta(k, "aktualizacja_po_pracy")).map_err(BladObs::from)?;
        let stan2 = self.stan_aktualizacji(db)?;
        self.wewn.rej.hub().nadaj("aktualizacja", stan2, None);
        Ok(())
    }

    // ------------------------------------------------------------------------------------------- budzenia kanbana
    fn wczytaj_kursory_kanbana(
        &self,
        db: &Arc<Rozmowy<BazaSqlite>>,
    ) -> Result<HashMap<String, i64>, BladObs> {
        let surowe = db
            .meta(db.polaczenie(), BUDZENIA_KANBANA_META, None)
            .map_err(BladObs::from)?;
        let tekst = match surowe {
            Some(s) if !s.is_empty() => s,
            _ => "{}".to_owned(),
        };
        let wartosc: Value = serde_json::from_str(&tekst).map_err(|_| BladObs::new("JSONDecodeError"))?;
        let Value::Object(mapa) = wartosc else {
            return Err(BladObs::new("ValueError"));
        };
        let mut kursory = HashMap::new();
        for (k, v) in mapa {
            let n = match v {
                Value::Number(num) => {
                    if let Some(i) = num.as_i64() {
                        if i < 0 {
                            return Err(BladObs::new("ValueError"));
                        }
                        i
                    } else if let Some(u) = num.as_u64() {
                        match i64::try_from(u) {
                            Ok(i) => i,
                            Err(_) => return Err(BladObs::new("ValueError")),
                        }
                    } else {
                        return Err(BladObs::new("ValueError"));
                    }
                }
                _ => return Err(BladObs::new("ValueError")),
            };
            kursory.insert(k, n);
        }
        Ok(kursory)
    }

    fn rozstrzygnij_sesje_budzenia(
        &self,
        db: &Arc<Rozmowy<BazaSqlite>>,
        agent: &str,
        chat_id: &str,
    ) -> Result<Option<(String, String, String)>, BladObs> {
        if !agent.is_empty()
            && let Some((watek, rola)) = db
                .watek_sesji(db.polaczenie(), agent, chat_id)
                .map_err(BladObs::from)?
        {
            return Ok(Some((watek, agent.to_owned(), rola)));
        }
        self.odswiez_sesje(db)?;
        let lista = {
            let st = self.zablokuj_stan();
            Arc::clone(&st.sesje_lista)
        };
        for s in lista.iter() {
            if s.get("sesja_id").and_then(Value::as_str) != Some(chat_id) {
                continue;
            }
            let watek_val = s.get("watek_id").unwrap_or(&Value::Null);
            if !prawdziwa(watek_val) {
                continue;
            }
            let wid = hq_rozmowy::tekst_z_value(watek_val);
            let ag = pole_tekst(s, "agent");
            let rola_val = s.get("rola").unwrap_or(&Value::Null);
            let rola = if prawdziwa(rola_val) {
                tekst_pythona(rola_val)
            } else {
                "rozmowa".to_owned()
            };
            return Ok(Some((wid, ag, rola)));
        }
        Ok(None)
    }

    async fn budzenia_kanbana(
        &self,
        db: &Arc<Rozmowy<BazaSqlite>>,
        teraz: f64,
    ) -> Result<(), BladObs> {
        let s = syg_pliku(&self.wewn.pliki.kanban);
        {
            let mut st = self.zablokuj_stan();
            let brak = s.0.is_none() && s.1.is_none();
            if brak || (st.budzenia_syg == Some(s) && teraz < st.budzenia_ponow_at) {
                return Ok(());
            }
            st.budzenia_syg = None;
        }
        let mut kursory = self.wczytaj_kursory_kanbana(db)?;
        let kanban = self.wewn.pliki.kanban.clone();
        let kursory2 = kursory.clone();
        let wynik = tokio::task::spawn_blocking(move || {
            let mut przerwanie = || Ok::<(), io::Error>(());
            hq_budzenia::zbierz_budzenia(&kanban, &kursory2, "default", &mut przerwanie)
        })
        .await
        .map_err(|_| BladObs::runtime())?;
        let do_budzenia = wynik.map_err(BladObs::from)?;
        let mut ponow_at = f64::INFINITY;
        for b in do_budzenia {
            let numer = b.kursor;
            if numer <= *kursory.get(&b.klucz).unwrap_or(&0) {
                continue;
            }
            let cel = self.rozstrzygnij_sesje_budzenia(db, &b.agent, &b.chat_id)?;
            let Some((wid, agent, rola)) = cel else {
                ponow_at = teraz + 30.0;
                continue;
            };
            let watek = db
                .watek(db.polaczenie(), &wid)
                .map_err(BladObs::from)?;
            let kursor = (BUDZENIA_KANBANA_META.to_owned(), b.klucz.clone(), numer);
            kursory.insert(b.klucz.clone(), numer);
            let usuniety = watek
                .as_ref()
                .is_none_or(|w| prawdziwa(w.get("usuniety_at").unwrap_or(&Value::Null)));
            if usuniety {
                crate::rejestr::z_k(|k| {
                    db.pomin_budzenie(k, BUDZENIA_KANBANA_META, &b.klucz, numer)
                })
                .map_err(BladObs::from)?;
                continue;
            }
            let lancuch_id = format!("kanban:default:{}:{}", b.task_id, b.kursor);
            let p = zlec_przebieg(
                &**db,
                &wid,
                None,
                &agent,
                &rola,
                "system",
                Some(lancuch_id.as_str()),
                "budzenie",
                Some(kursor),
                &b.tekst,
                Some(b.tekst.as_str()),
            )
            .map_err(BladObs::from)?;
            self.wewn.rej.oglos_zlecenia(&wid, &[p]);
            self.log(&format!(
                "jarvo-hq: budzenie kanbana {} ({}) → {} w {}",
                b.task_id,
                b.zdarzenia.join(","),
                agent,
                wid
            ));
        }
        let mut st = self.zablokuj_stan();
        st.budzenia_syg = Some(s);
        st.budzenia_ponow_at = ponow_at;
        Ok(())
    }

    // ------------------------------------------------------------------------------------------- podagenci w tle
    fn podagenci(&self, db: &Arc<Rozmowy<BazaSqlite>>, teraz: f64) -> Result<(), BladObs> {
        {
            let mut st = self.zablokuj_stan();
            if teraz - st.podagenci_at < PODAGENCI_S {
                return Ok(());
            }
            st.podagenci_at = teraz;
        }
        let przebiegi = db
            .przebiegi_z_podagentami(db.polaczenie(), teraz - PODAGENCI_OKNO_S)
            .map_err(BladObs::from)?;
        for p in przebiegi {
            if p.get("stop_lokalny").is_some_and(prawdziwa) {
                continue;
            }
            let stan_p = pole_tekst(&p, "stan");
            if stan_p == "zatrzymane" || stan_p == "anulowane" {
                continue;
            }
            let agent = pole_tekst(&p, "agent");
            let wid = pole_tekst(&p, "watek_id");
            let kroki = p
                .get("kroki")
                .filter(|v| prawdziwa(v))
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new()));
            let tekst_krokow = dumps(&kroki, false, false, None);
            let mut didy: Vec<String> = DELEGACJA
                .find_iter(&tekst_krokow)
                .map(|m| m.as_str().to_owned())
                .collect();
            didy.sort();
            didy.dedup();
            for did in didy {
                let cel = (agent.clone(), did.clone());
                if {
                    let st = self.zablokuj_stan();
                    st.obudzone.contains(&cel)
                } {
                    continue;
                }
                let katalog = self
                    .wewn
                    .home
                    .join("profiles")
                    .join(agent.as_str())
                    .join("cache")
                    .join("delegation")
                    .join("live")
                    .join(did.as_str());
                let Some(d) = stan_delegacji(&katalog, None) else {
                    continue;
                };
                if !d.koniec {
                    continue;
                }
                let pozniej = db
                    .przebiegi_watku(db.polaczenie(), &wid, false)
                    .map_err(BladObs::from)?;
                let p_id = pole_tekst(&p, "id");
                let juz = pozniej.iter().any(|q| {
                    pole_tekst(q, "agent").as_str() == agent.as_str()
                        && pole_tekst(q, "id").as_str() != p_id.as_str()
                        && wartosc_f64_or0(q.get("utworzony_at")) >= d.mtime
                        && pole_tekst(q, "zrodlo").as_str() != "system"
                        && !matches!(
                            pole_tekst(q, "stan").as_str(),
                            "blad" | "przerwane" | "zgubione"
                        )
                });
                if juz {
                    {
                        let mut st = self.zablokuj_stan();
                        st.obudzone.insert(cel);
                    }
                    continue;
                }
                let tekst = if d.przerwana {
                    format!(
                        "Podagenci przerwani restartem: {} z {} skończonych",
                        d.gotowe, d.razem
                    )
                } else {
                    format!("Podagenci skończyli: {} z {}", d.gotowe, d.razem)
                };
                let prosba = tekst_budzenia_podagentow(&d);
                let lancuch_id = p
                    .get("lancuch_id")
                    .filter(|v| prawdziwa(v))
                    .map(hq_rozmowy::tekst_z_value);
                let klucz = format!("podagenci:{agent}:{did}");
                let mut dane = Map::new();
                dane.insert("typ".to_owned(), Value::String("podagenci".to_owned()));
                dane.insert("agent".to_owned(), Value::String(agent.clone()));
                dane.insert("delegacja".to_owned(), Value::String(did.clone()));
                let wynik = transakcja(&**db, |k| {
                    let w = db.dodaj_wpis(
                        k,
                        &wid,
                        "system",
                        &tekst,
                        "",
                        &[],
                        "jarvo",
                        &[],
                        &[],
                        &dane,
                        Some(klucz.as_str()),
                        None,
                    )?;
                    let powtorzony = w.get("powtorzony").is_some_and(prawdziwa);
                    let mut nowe = Vec::new();
                    if !powtorzony {
                        let wpis_id = w
                            .get("id")
                            .map(hq_rozmowy::tekst_z_value)
                            .unwrap_or_default();
                        let p = zlec_przebieg(
                            &**db,
                            &wid,
                            Some(wpis_id.as_str()),
                            &agent,
                            "rozmowa",
                            "system",
                            lancuch_id.as_deref(),
                            "wpis",
                            None,
                            &prosba,
                            None,
                        )?;
                        nowe.push(p);
                    }
                    Ok((w, powtorzony, nowe))
                })
                .map_err(BladObs::from)?;
                let (w, powtorzony, nowe) = wynik;
                {
                    let mut st = self.zablokuj_stan();
                    st.obudzone.insert(cel);
                }
                if powtorzony {
                    continue;
                }
                self.wewn.rej.hub().nadaj(
                    "watek.wpis",
                    json!({"watek_id": wid.as_str(), "wpis": w}),
                    Some(wid.as_str()),
                );
                self.wewn.rej.oglos_zlecenia(&wid, &nowe);
                self.log(&format!(
                    "jarvo-hq: podagenci {did} skończyli: budzę {agent} w {wid}"
                ));
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------------------------------- porządki
    async fn przypnij(&self) -> Result<(), BladObs> {
        let db = self.wewn.rej.db().map_err(BladObs::from)?;
        self.odswiez_sesje(&db)?;
        let lista = {
            let st = self.zablokuj_stan();
            Arc::clone(&st.sesje_lista)
        };
        for s in lista.iter() {
            if !s.get("przypieta").is_some_and(prawdziwa) && s.get("watek_id").is_some_and(prawdziwa) {
                let agent = pole_tekst(s, "agent");
                let sid = pole_tekst(s, "sesja_id");
                let _ = self.wewn.rej.przypnij(&agent, &sid).await;
            }
        }
        Ok(())
    }

    async fn sprzataj(&self, teraz: f64) -> Result<(), BladObs> {
        let db = self.wewn.rej.db().map_err(BladObs::from)?;
        let meta = db
            .meta(db.polaczenie(), "sprzatanie_at", Some("0".to_owned()))
            .map_err(BladObs::from)?;
        let ostatnie = match meta {
            Some(s) if !s.is_empty() => s
                .parse::<f64>()
                .map_err(|_| BladObs::new("ValueError"))?,
            _ => 0.0,
        };
        if teraz - ostatnie < SPRZATANIE_S {
            return Ok(());
        }
        let teraz_repr = repr_float(teraz);
        crate::rejestr::z_k(|k| db.ustaw_meta(k, "sprzatanie_at", &teraz_repr))
            .map_err(BladObs::from)?;
        let wynik = crate::rejestr::z_k(|k| db.sprzataj(k)).map_err(BladObs::from)?;
        let do_odpiecia = wynik
            .get("do_odpiecia")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for s in do_odpiecia {
            let agent = tekst_wartosci(s.get("agent"));
            let sid = tekst_wartosci(s.get("sesja_id"));
            let pola = json!({"pinned": false});
            match self
                .wewn
                .rej
                .brama()
                .zmien_sesje(&agent, &sid, &pola)
                .await
            {
                Ok(_) => {
                    if let Err(e) =
                        crate::rejestr::z_k(|k| db.ustaw_przypieta(k, &agent, &sid, false))
                    {
                        self.log(&format!(
                            "jarvo-hq: odpięcie sesji {agent}: {}",
                            BladObs::from(e).nazwa
                        ));
                    }
                }
                Err(_) => self.log(&format!("jarvo-hq: odpięcie sesji {agent}: BladBramy")),
            }
        }
        let usuniete = wynik
            .get("usuniete")
            .and_then(Value::as_array)
            .map_or(0, |a| a.len());
        let zerowane = wynik
            .get("payload_wyzerowane")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if usuniete > 0 || zerowane > 0 {
            self.log(&format!(
                "jarvo-hq: sprzątanie: wątki {usuniete}, treści {zerowane}"
            ));
        }
        Ok(())
    }

    /// Liczby do `/health` (`{"cykl_ms": …, "bledy": …}`).
    pub(crate) fn zdrowie(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert(
            "cykl_ms".to_owned(),
            Value::Number(self.wewn.cykl_ms.load(Ordering::SeqCst).into()),
        );
        m.insert(
            "bledy".to_owned(),
            Value::Number(self.wewn.bledy.load(Ordering::SeqCst).into()),
        );
        m
    }

    /// Zatrzymuje pętlę obserwatora i zadanie porządków (bez czekania na zakończenie).
    pub(crate) fn zamknij(&self) {
        self.wewn.dziala.store(false, Ordering::SeqCst);
        let (petla, porzadki) = {
            let mut st = self.zablokuj_stan();
            (st.petla.take(), st.porzadki.take())
        };
        if let Some(h) = petla {
            h.abort();
        }
        if let Some(h) = porzadki {
            h.abort();
        }
    }
}

/// Uruchamia obserwator w bieżącym runtime Tokio i zwraca jego uchwyt (wywołaj po `Rejestr::start`).
pub(crate) fn uruchom(rej: Rejestr) -> Obserwator {
    let obs = Obserwator::nowy(rej);
    let zadanie = obs.clone();
    let handle = tokio::spawn(async move {
        zadanie.petla().await;
    });
    {
        let mut st = obs.zablokuj_stan();
        st.petla = Some(handle);
    }
    obs
}
