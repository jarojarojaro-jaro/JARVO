//! Karty pracy w wątku (docs/HQ.md „Rozmowy”, „Karty pracy”): stan przekazań Jarva na żywo z tablicy kanbana
//! i z sesji pracowników, żeby właściciel widział, kto pracuje, co robi teraz i co zrobił.
//!
//! Oś wątku ma pozycje `przekazanie` (kanban_create Jarva, scalanie.py) z `task_id`. Aplikacja pyta o nie
//! `GET /karty?id=…` (co kilka sekund, dopóki któraś pracuje) i `GET /karty/{id}` (rozwinięta karta: przebieg pracy).
//!
//! Karta: {task_id, tytul, agent (wykonawca: profil pierwszego przebiegu, bez niego przypisany), etap, od, koniec,
//! ostatnio (ostatni znak życia), notatka (ostatnia notatka heartbeat wykonawcy), teraz (ostatni krok jego sesji, gdy
//! pracuje), podsumowanie (co zrobił: ostatnie podsumowanie wykonawcy), ocena (werdykt sędziego dla starych kart z historii,
//! puste dla nowych kart zamykanych przez wykonawcę), pliki (artefakty), proby (liczba przebiegów pracy), powod (blokada
//! albo uwagi z historii)}. Etapy: `czeka`, `pracuje`, `zablokowana`, `gotowe`, `porzucona`, oraz dla starych kart
//! z historii oceny `do_oceny`, `ocena`, `poprawki`.
//! `przebieg(…)`: kroki i wypowiedzi wykonawcy (a w starych kartach z historii też sędziego) z ich sesji kanbana
//! (hq_core.activity_from_messages), po kolei, z nazwą profilu, do rozwiniętej karty („jak pracuje”). Sesję przebiegu
//! znajdujemy po profilu, źródle `kanban` i czasie startu (Hermes nie zapisuje przy przebiegu identyfikatora sesji).
//! Czysty Rust (SQLite przez rusqlite tylko do odczytu); testy: tests/test_karty.py.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, OpenFlags};
use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{prawdziwa, tekst_pythona, typ_pythona};
use crate::system;

/// Wzór identyfikatora karty z zapytania (`^t_[0-9a-f]{4,32}$`).
pub const WZOR_ID: &str = r"^t_[0-9a-f]{4,32}$";
/// Najwyżej tyle kart w jednym pytaniu.
pub const NAJWIECEJ: usize = 40;
/// Sesja pracownika startuje najwyżej tyle sekund po przebiegu.
pub const OKNO_SESJI: f64 = 120.0;
/// Najwyżej tyle kroków w przebiegu karty razem (najnowsze).
pub const KROKI_PRZEBIEGU: usize = 80;
/// Limit podsumowania wykonawcy.
pub const PODSUMOWANIE_MAKS: usize = 1600;
/// Limit notatki, oceny i powodu.
pub const NOTATKA_MAKS: usize = 400;

const ISTOTNE: [&str; 8] = [
    "review_requested",
    "changes_requested",
    "completed",
    "blocked",
    "gave_up",
    "unblocked",
    "crashed",
    "timed_out",
];

type ZwrotState<'a, E> = &'a mut dyn FnMut(&str) -> Result<Option<PathBuf>, E>;
type ZwrotEtykieta<'a, E> = &'a mut dyn FnMut(&Value, Option<&Value>) -> Result<Map<String, Value>, E>;
type ZwrotUtajnij<'a, E> = &'a mut dyn FnMut(&str) -> Result<String, E>;
type ZwrotWiadomosci<'a, E> = &'a mut dyn FnMut(&Path, &str) -> Result<Vec<Value>, E>;
type ZwrotAktywnosc<'a, E> = &'a mut dyn FnMut(&[Value]) -> Result<Vec<Value>, E>;

/// Połączenie z bazą SQLite otwarte tylko do odczytu (dla wiązania i funkcji prywatnych).
pub struct Baza {
    conn: Option<Connection>,
}

impl fmt::Debug for Baza {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Baza").field("otwarta", &self.conn.is_some()).finish()
    }
}

impl Baza {
    /// Zamyka połączenie (kolejne zapytania kończą się jak błąd SQLite, czyli brakiem wyniku).
    pub fn zamknij(&mut self) {
        self.conn.take();
    }
}

/// Źródła dla `stan_kart`: recenzent, ścieżki sesji, etykiety narzędzi i utajnianie tekstów.
pub struct StanZrodla<'a, E> {
    pub recenzent: Option<&'a str>,
    pub state_db: ZwrotState<'a, E>,
    pub etykieta: ZwrotEtykieta<'a, E>,
    pub utajnij: ZwrotUtajnij<'a, E>,
}

impl<E> fmt::Debug for StanZrodla<'_, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StanZrodla")
            .field("recenzent", &self.recenzent)
            .finish()
    }
}

/// Źródła dla `przebieg`: recenzent, ścieżki sesji, wiadomości, aktywność i utajnianie tekstów.
pub struct PrzebiegZrodla<'a, E> {
    pub recenzent: Option<&'a str>,
    pub state_db: ZwrotState<'a, E>,
    pub wiadomosci: ZwrotWiadomosci<'a, E>,
    pub aktywnosc: ZwrotAktywnosc<'a, E>,
    pub utajnij: ZwrotUtajnij<'a, E>,
}

impl<E> fmt::Debug for PrzebiegZrodla<'_, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PrzebiegZrodla")
            .field("recenzent", &self.recenzent)
            .finish()
    }
}

fn jest_zajete(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

/// Ponawia operację SQLite, gdy baza jest chwilowo zablokowana, najwyżej 2 s (jak `timeout=2` w Pythonie).
/// Każde czekanie jest przerywalne: `przerwanie` wołane co 10 ms i jego błąd kończy czekanie (Ctrl+C w Pythonie).
fn sql_z_ponowieniem<T>(
    mut operacja: impl FnMut() -> rusqlite::Result<T>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<rusqlite::Result<T>, Blad> {
    let poczatek = Instant::now();
    let limit = Duration::from_secs(2);
    loop {
        match operacja() {
            Ok(v) => return Ok(Ok(v)),
            Err(e) if jest_zajete(&e) && poczatek.elapsed() < limit => {
                przerwanie().map_err(Blad::bez_sciezki)?;
                let pozostalo = limit.saturating_sub(poczatek.elapsed());
                thread::sleep(Duration::from_millis(10).min(pozostalo));
                przerwanie().map_err(Blad::bez_sciezki)?;
            }
            Err(e) => return Ok(Err(e)),
        }
    }
}

/// `Path(db)` otwarte tylko do odczytu; brak pliku albo błąd otwarcia to None.
pub fn polacz(path: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Option<Baza>, Blad> {
    if !path.is_file() {
        return Ok(None);
    }
    let flagi = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let wynik = sql_z_ponowieniem(|| Connection::open_with_flags(path, flagi), przerwanie)?;
    let Ok(conn) = wynik else {
        return Ok(None);
    };
    Ok(Some(Baza { conn: Some(conn) }))
}

fn tekst_z_ref(v: ValueRef<'_>) -> Option<String> {
    match v {
        ValueRef::Null => None,
        ValueRef::Integer(i) => Some(i.to_string()),
        ValueRef::Real(f) => Some(tekst_pythona(&Value::Number(
            serde_json::Number::from_f64(f).unwrap_or(serde_json::Number::from(0)),
        ))),
        ValueRef::Text(b) => Some(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Blob(b) => Some(String::from_utf8_lossy(b).into_owned()),
    }
}

fn wartosc_z_ref(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Number(i.into()),
        ValueRef::Real(f) => serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Blob(b) => Value::Array(b.iter().map(|x| Value::Number((*x as u64).into())).collect()),
    }
}

fn float_pythona(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => {
            let t = s.trim();
            match t.to_ascii_lowercase().as_str() {
                "inf" | "+inf" | "infinity" | "+infinity" => Some(f64::INFINITY),
                "-inf" | "-infinity" => Some(f64::NEG_INFINITY),
                "nan" | "+nan" | "-nan" => Some(f64::NAN),
                _ => t.parse::<f64>().ok(),
            }
        }
        _ => None,
    }
}

fn tekst_z_opcji(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => String::new(),
    }
}

fn wartosci_rowne(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Number(x), Value::Number(y)) => match (x.as_i64(), y.as_i64()) {
            (Some(i), Some(j)) => i == j,
            _ => x.as_f64() == y.as_f64(),
        },
        _ => a == b,
    }
}

/// `_json(raw)`: słownik, napis z JSON-em będący obiektem, inaczej pusty słownik.
pub fn json(raw: &Value) -> Map<String, Value> {
    match raw {
        Value::Object(m) => m.clone(),
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        },
        _ => Map::new(),
    }
}

/// `_przytnij(tekst, n)`: skraca tekst do n znaków z wielokropkiem; dla n <= NOTATKA_MAKS zwija białe znaki.
pub fn przytnij(tekst: &str, n: i64) -> String {
    let t = if n <= NOTATKA_MAKS as i64 {
        tekst.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        tekst.trim().to_owned()
    };
    let znaki: Vec<char> = t.chars().collect();
    if (znaki.len() as i64) <= n {
        return t;
    }
    let mut koniec = n.saturating_sub(1);
    if koniec < 0 {
        koniec = koniec.saturating_add(znaki.len() as i64);
    }
    let end = if koniec <= 0 {
        0
    } else {
        (koniec as usize).min(znaki.len())
    };
    let przed: String = znaki[..end].iter().collect();
    format!("{}…", przed.trim_end())
}

fn poprawne_id_pojedyncze(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix("t_") else {
        return false;
    };
    if reszta.len() < 4 || reszta.len() > 32 {
        return false;
    }
    reszta.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Identyfikatory kart z zapytania: tylko `t_<hex>`, bez powtórek, najwyżej NAJWIECEJ.
pub fn poprawne_id<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out = Vec::new();
    for i in ids {
        let t = i.trim();
        if poprawne_id_pojedyncze(t) && !out.iter().any(|x| x == t) {
            out.push(t.to_owned());
            if out.len() == NAJWIECEJ {
                break;
            }
        }
    }
    out
}

/// `_pliki(*metadane)`: ścieżki plików z pól `artifacts` w kolejności, bez katalogów i powtórek, najwyżej 12.
pub fn pliki(metadane: &[Map<String, Value>]) -> Result<Vec<String>, Blad> {
    let mut out: Vec<String> = Vec::new();
    for m in metadane {
        let Some(artefakty) = m.get("artifacts") else {
            continue;
        };
        if !prawdziwa(artefakty) {
            continue;
        }
        let elementy: Vec<Value> = match artefakty {
            Value::Array(a) => a.clone(),
            Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
            Value::Object(o) => o.keys().map(|k| Value::String(k.clone())).collect(),
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                ));
            }
        };
        for p in elementy {
            let Value::String(s) = p else {
                continue;
            };
            let t = s.trim();
            if t.is_empty() || t.ends_with('/') || t.ends_with('\\') {
                continue;
            }
            if out.iter().any(|x| x == t) {
                continue;
            }
            if Path::new(t).is_dir() {
                continue;
            }
            out.push(t.to_owned());
        }
    }
    out.truncate(12);
    Ok(out)
}

/// `_etap(status, assignee, wykonawca, recenzent, ostatnie)`.
pub fn etap(
    status: &str,
    assignee: &str,
    wykonawca: &str,
    recenzent: Option<&str>,
    ostatnie: Option<&str>,
) -> &'static str {
    if status == "done" || status == "archived" {
        return "gotowe";
    }
    if status == "review" {
        return "do_oceny";
    }
    if status == "blocked" {
        return if ostatnie == Some("gave_up") {
            "porzucona"
        } else {
            "zablokowana"
        };
    }
    if status == "running" {
        if recenzent.is_some_and(|r| !r.is_empty() && assignee == r && wykonawca != r) {
            return "ocena";
        }
        return if ostatnie == Some("changes_requested") {
            "poprawki"
        } else {
            "pracuje"
        };
    }
    if ostatnie == Some("changes_requested") {
        "poprawki"
    } else {
        "czeka"
    }
}

struct Zadanie {
    id: String,
    tytul: Option<String>,
    assignee: Option<String>,
    status: Option<String>,
    started_at: Value,
    completed_at: Value,
    last_heartbeat_at: Value,
    current_run_id: Value,
}

impl Zadanie {
    fn z_wiersza(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Zadanie {
            id: tekst_z_ref(row.get_ref("id")?).unwrap_or_default(),
            tytul: tekst_z_ref(row.get_ref("title")?),
            assignee: tekst_z_ref(row.get_ref("assignee")?),
            status: tekst_z_ref(row.get_ref("status")?),
            started_at: wartosc_z_ref(row.get_ref("started_at")?),
            completed_at: wartosc_z_ref(row.get_ref("completed_at")?),
            last_heartbeat_at: wartosc_z_ref(row.get_ref("last_heartbeat_at")?),
            current_run_id: wartosc_z_ref(row.get_ref("current_run_id")?),
        })
    }
}

struct Uruch {
    id: Value,
    profile: Option<String>,
    started_at: Value,
    ended_at: Value,
    outcome: Value,
    summary: Option<String>,
    metadata: Value,
}

impl Uruch {
    fn z_wiersza(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Uruch {
            id: wartosc_z_ref(row.get_ref("id")?),
            profile: tekst_z_ref(row.get_ref("profile")?),
            started_at: wartosc_z_ref(row.get_ref("started_at")?),
            ended_at: wartosc_z_ref(row.get_ref("ended_at")?),
            outcome: wartosc_z_ref(row.get_ref("outcome")?),
            summary: tekst_z_ref(row.get_ref("summary")?),
            metadata: wartosc_z_ref(row.get_ref("metadata")?),
        })
    }
}

struct Zdarzenie {
    kind: Option<String>,
    payload: Value,
}

impl Zdarzenie {
    fn z_wiersza(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Zdarzenie {
            kind: tekst_z_ref(row.get_ref("kind")?),
            payload: wartosc_z_ref(row.get_ref("payload")?),
        })
    }
}

fn pobierz_zadania(
    conn: &Connection,
    ids: &[String],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<rusqlite::Result<Vec<Zadanie>>, Blad> {
    let znak = vec!["?"; ids.len()].join(",");
    let sql = format!("SELECT * FROM tasks WHERE id IN ({znak})");
    sql_z_ponowieniem(
        || {
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query(rusqlite::params_from_iter(ids.iter().map(String::as_str)))?;
            let mut wynik = Vec::new();
            while let Some(row) = rows.next()? {
                wynik.push(Zadanie::z_wiersza(row)?);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

fn pobierz_uruchomienia(
    conn: &Connection,
    tid: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<rusqlite::Result<Vec<Uruch>>, Blad> {
    sql_z_ponowieniem(
        || {
            let mut stmt = conn.prepare("SELECT * FROM task_runs WHERE task_id = ? ORDER BY id")?;
            let mut rows = stmt.query(rusqlite::params![tid])?;
            let mut wynik = Vec::new();
            while let Some(row) = rows.next()? {
                wynik.push(Uruch::z_wiersza(row)?);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

fn pobierz_zdarzenia(
    conn: &Connection,
    tid: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<rusqlite::Result<Vec<Zdarzenie>>, Blad> {
    sql_z_ponowieniem(
        || {
            let mut stmt = conn
                .prepare("SELECT kind, payload, run_id, created_at FROM task_events WHERE task_id = ? ORDER BY id")?;
            let mut rows = stmt.query(rusqlite::params![tid])?;
            let mut wynik = Vec::new();
            while let Some(row) = rows.next()? {
                wynik.push(Zdarzenie::z_wiersza(row)?);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

/// Sesja kanbana profilu, która ruszyła razem z przebiegiem (najbliższa po starcie; tytuł karty wygrywa).
pub fn sesja_przebiegu(
    state_db: &Path,
    started_at: &Value,
    tytul: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Option<String>, Option<Baza>), Blad> {
    let baza = polacz(state_db, przerwanie)?;
    let Some(baza) = baza else {
        return Ok((None, None));
    };
    if !prawdziwa(started_at) {
        return Ok((None, Some(baza)));
    }
    let Some(started) = float_pythona(started_at) else {
        return Err(match started_at {
            Value::String(s) => Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("could not convert string to float: {}", system::repr_napisu(s)),
            ),
            inne => Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "float() argument must be a string or a real number, not '{}'",
                    typ_pythona(inne)
                ),
            ),
        });
    };
    let zapytanie = {
        let Some(conn) = baza.conn.as_ref() else {
            return Ok((None, Some(baza)));
        };
        sql_z_ponowieniem(
            || {
                let mut stmt = conn.prepare(
                    "SELECT id, title, started_at FROM sessions WHERE source = 'kanban' AND started_at >= ? AND started_at <= ? ORDER BY started_at",
                )?;
                let mut rows = stmt.query(rusqlite::params![started - 5.0, started + OKNO_SESJI])?;
                let mut wynik = Vec::new();
                while let Some(row) = rows.next()? {
                    let id = tekst_z_ref(row.get_ref("id")?);
                    let tytul_wiersza = tekst_z_ref(row.get_ref("title")?);
                    wynik.push((id, tytul_wiersza));
                }
                Ok(wynik)
            },
            przerwanie,
        )?
    };
    let Ok(rows) = zapytanie else {
        return Ok((None, Some(baza)));
    };
    if rows.is_empty() {
        return Ok((None, Some(baza)));
    }
    let po_tytule = rows
        .iter()
        .find(|(_, t)| t.as_deref().unwrap_or("").trim() == tytul.trim());
    let wybrany = po_tytule.or(rows.first()).expect("rows niepuste");
    Ok((wybrany.0.clone(), Some(baza)))
}

/// Ostatni krok z wiersza wiadomości asystenta: wywołanie narzędzia przez `etykieta` albo tekst.
pub fn ostatni_krok_z_wiersza<E: From<Blad>>(
    content: &Value,
    tool_calls: &Value,
    timestamp: &Value,
    etykieta: ZwrotEtykieta<'_, E>,
) -> Result<Option<Value>, E> {
    let wywolania = if prawdziwa(tool_calls) {
        match tool_calls {
            Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or(Value::Array(Vec::new())),
            inne => {
                return Err(E::from(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!(
                        "the JSON object must be str, bytes or bytearray, not {}",
                        typ_pythona(inne)
                    ),
                )));
            }
        }
    } else {
        Value::Array(Vec::new())
    };
    ostatni_krok_z_wartosci(content, &wywolania, timestamp, etykieta)
}

/// Ostatni krok z wiersza wiadomości asystenta na już rozpakowanych `tool_calls` (jak `json.loads` w Pythonie).
pub fn ostatni_krok_z_wartosci<E: From<Blad>>(
    content: &Value,
    wywolania: &Value,
    timestamp: &Value,
    etykieta: ZwrotEtykieta<'_, E>,
) -> Result<Option<Value>, E> {
    if let Value::Array(lista) = wywolania {
        for tc in lista.iter().rev() {
            let mapa = if prawdziwa(tc) {
                match tc {
                    Value::Object(m) => m,
                    inne => {
                        return Err(E::from(Blad::komunikat(
                            Rodzaj::BrakAtrybutu,
                            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                        )));
                    }
                }
            } else {
                continue;
            };
            let fn_map = match mapa.get("function").filter(|v| prawdziwa(v)) {
                Some(Value::Object(m)) => m,
                Some(inne) => {
                    return Err(E::from(Blad::komunikat(
                        Rodzaj::BrakAtrybutu,
                        format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                    )));
                }
                None => continue,
            };
            let Some(name) = fn_map.get("name").filter(|v| prawdziwa(v)) else {
                continue;
            };
            let e = etykieta(name, fn_map.get("arguments"))?;
            let mut wynik = Map::new();
            wynik.insert("ts".into(), timestamp.clone());
            wynik.insert("verb".into(), e.get("verb").cloned().unwrap_or(Value::Null));
            wynik.insert("verb_en".into(), e.get("verb_en").cloned().unwrap_or(Value::Null));
            wynik.insert(
                "detail".into(),
                e.get("detail").cloned().unwrap_or(Value::String(String::new())),
            );
            wynik.insert("ikona".into(), e.get("icon").cloned().unwrap_or(Value::Null));
            return Ok(Some(Value::Object(wynik)));
        }
    }
    let tekst = match content {
        Value::String(s) => s.as_str(),
        _ => "",
    };
    if tekst.trim().is_empty() {
        return Ok(None);
    }
    let mut wynik = Map::new();
    wynik.insert("ts".into(), timestamp.clone());
    wynik.insert("tekst".into(), Value::String(przytnij(tekst, 200)));
    Ok(Some(Value::Object(wynik)))
}

/// `_ostatni_krok(conn, sesja, etykieta)`: ostatnia wiadomość asystenta z wywołaniem narzędzia albo tekstem.
pub fn ostatni_krok<E: From<Blad>>(
    baza: &Baza,
    sesja: &str,
    etykieta: ZwrotEtykieta<'_, E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<Value>, E> {
    let Some(conn) = baza.conn.as_ref() else {
        return Ok(None);
    };
    let zapytanie = sql_z_ponowieniem(
        || {
            let mut stmt = conn.prepare(
                "SELECT content, tool_calls, timestamp FROM messages WHERE session_id = ? AND role = 'assistant' ORDER BY id DESC LIMIT 1",
            )?;
            let mut rows = stmt.query(rusqlite::params![sesja])?;
            match rows.next()? {
                Some(row) => {
                    let content = wartosc_z_ref(row.get_ref("content")?);
                    let tool_calls = match row.get_ref("tool_calls")? {
                        ValueRef::Blob(b) => match std::str::from_utf8(b) {
                            Ok(s) => Value::String(s.strip_prefix('\u{feff}').unwrap_or(s).to_owned()),
                            Err(_) => Value::Array(Vec::new()),
                        },
                        v => wartosc_z_ref(v),
                    };
                    let timestamp = wartosc_z_ref(row.get_ref("timestamp")?);
                    Ok(Some((content, tool_calls, timestamp)))
                }
                None => Ok(None),
            }
        },
        przerwanie,
    )
    .map_err(E::from)?;
    let Ok(wiersz) = zapytanie else {
        return Ok(None);
    };
    let Some((content, tool_calls, timestamp)) = wiersz else {
        return Ok(None);
    };
    ostatni_krok_z_wiersza(&content, &tool_calls, &timestamp, etykieta)
}

/// `stan_kart(kanban_db, ids, *, recenzent, state_db, etykieta, utajnij)`: {task_id: karta} dla kart na tablicy.
pub fn stan_kart<E: From<Blad>>(
    kanban_db: &Path,
    ids: &[String],
    zrodla: &mut StanZrodla<'_, E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Map<String, Value>, E> {
    let ids = poprawne_id(ids.iter().map(String::as_str));
    let baza = if ids.is_empty() {
        None
    } else {
        polacz(kanban_db, przerwanie).map_err(E::from)?
    };
    let Some(baza) = baza else {
        return Ok(Map::new());
    };
    let Some(conn) = baza.conn.as_ref() else {
        return Ok(Map::new());
    };
    let recenzent = zrodla.recenzent;
    let mut out = Map::new();
    let Ok(zadania) = pobierz_zadania(conn, &ids, przerwanie).map_err(E::from)? else {
        return Ok(out);
    };
    for t in zadania {
        let tid = t.id.clone();
        let Ok(runs) = pobierz_uruchomienia(conn, &tid, przerwanie).map_err(E::from)? else {
            return Ok(out);
        };
        let Ok(zdarzenia) = pobierz_zdarzenia(conn, &tid, przerwanie).map_err(E::from)? else {
            return Ok(out);
        };
        let assignee = t.assignee.clone().unwrap_or_default();
        let status = t.status.clone().unwrap_or_default();
        let tytul = t.tytul.clone().unwrap_or_default();
        let wykonawca = runs
            .iter()
            .find_map(|r| {
                r.profile
                    .as_deref()
                    .filter(|p| !p.is_empty() && recenzent != Some(*p))
                    .map(str::to_owned)
            })
            .or_else(|| {
                runs.first()
                    .and_then(|r| r.profile.as_deref().filter(|p| !p.is_empty()).map(str::to_owned))
            })
            .unwrap_or_else(|| assignee.clone());
        let prace: Vec<&Uruch> = runs
            .iter()
            .filter(|r| r.profile.as_deref() == Some(wykonawca.as_str()))
            .collect();
        let sedzia: Vec<&Uruch> = match recenzent.filter(|r| !r.is_empty()) {
            Some(rec) => runs
                .iter()
                .filter(|r| r.profile.as_deref() == Some(rec) && wykonawca.as_str() != rec)
                .collect(),
            None => Vec::new(),
        };
        let ostatnie = zdarzenia
            .iter()
            .rev()
            .find_map(|z| z.kind.as_deref().filter(|k| ISTOTNE.contains(k)).map(str::to_owned));
        let mut notatka = Value::Null;
        let mut powod = Value::Null;
        for z in &zdarzenia {
            let p = json(&z.payload);
            if z.kind.as_deref() == Some("heartbeat")
                && let Some(n) = p.get("note").filter(|v| prawdziwa(v))
            {
                notatka = n.clone();
            }
            if matches!(z.kind.as_deref(), Some("blocked" | "changes_requested" | "gave_up")) {
                let reason = p.get("reason").filter(|v| prawdziwa(v));
                let summary = p.get("summary").filter(|v| prawdziwa(v));
                if reason.is_some() || summary.is_some() {
                    powod = reason.or(summary).expect("co najmniej jedno").clone();
                }
            }
        }
        let podsumowanie = prace
            .iter()
            .rev()
            .find_map(|r| r.summary.as_deref().filter(|s| !s.is_empty()).map(str::to_owned))
            .unwrap_or_default();
        let ocena = sedzia
            .iter()
            .rev()
            .find_map(|r| r.summary.as_deref().filter(|s| !s.is_empty()).map(str::to_owned))
            .unwrap_or_default();
        let metadane: Vec<Map<String, Value>> = runs.iter().rev().map(|r| json(&r.metadata)).collect();
        let lista_plikow = pliki(&metadane).map_err(E::from)?;
        let etap_karty = etap(&status, &assignee, &wykonawca, recenzent, ostatnie.as_deref());
        let notatka_tekst = przytnij(&tekst_z_opcji(Some(&notatka)), NOTATKA_MAKS as i64);
        let notatka_out = (*zrodla.utajnij)(&notatka_tekst)?;
        let podsumowanie_tekst = przytnij(&podsumowanie, PODSUMOWANIE_MAKS as i64);
        let podsumowanie_out = (*zrodla.utajnij)(&podsumowanie_tekst)?;
        let ocena_out = if etap_karty == "gotowe" {
            let ocena_tekst = przytnij(&ocena, NOTATKA_MAKS as i64);
            (*zrodla.utajnij)(&ocena_tekst)?
        } else {
            String::new()
        };
        let powod_tekst = przytnij(&tekst_z_opcji(Some(&powod)), NOTATKA_MAKS as i64);
        let powod_out = (*zrodla.utajnij)(&powod_tekst)?;
        let mut karta = Map::new();
        karta.insert("task_id".into(), Value::String(tid.clone()));
        karta.insert("tytul".into(), Value::String(tytul.clone()));
        karta.insert(
            "agent".into(),
            Value::String(if wykonawca.is_empty() {
                assignee.clone()
            } else {
                wykonawca.clone()
            }),
        );
        karta.insert("przypisany".into(), Value::String(assignee.clone()));
        karta.insert("etap".into(), Value::String(etap_karty.to_owned()));
        karta.insert("od".into(), t.started_at.clone());
        karta.insert(
            "koniec".into(),
            if etap_karty == "gotowe" {
                t.completed_at.clone()
            } else {
                Value::Null
            },
        );
        karta.insert("ostatnio".into(), t.last_heartbeat_at.clone());
        karta.insert("notatka".into(), Value::String(notatka_out));
        karta.insert("podsumowanie".into(), Value::String(podsumowanie_out));
        karta.insert("ocena".into(), Value::String(ocena_out));
        karta.insert(
            "pliki".into(),
            Value::Array(lista_plikow.into_iter().map(Value::String).collect()),
        );
        karta.insert("proby".into(), Value::Number((prace.len() as u64).into()));
        karta.insert("powod".into(), Value::String(powod_out));
        karta.insert("teraz".into(), Value::Null);
        if status == "running" && !runs.is_empty() {
            let ostatni_uruch = runs.last().expect("runs niepuste");
            let biezacy = runs
                .iter()
                .find(|r| wartosci_rowne(&r.id, &t.current_run_id))
                .unwrap_or(ostatni_uruch);
            let profil = biezacy
                .profile
                .as_deref()
                .filter(|p| !p.is_empty())
                .unwrap_or(assignee.as_str());
            if let Some(sciezka) = (*zrodla.state_db)(profil)? {
                let (sesja, sconn) =
                    sesja_przebiegu(&sciezka, &biezacy.started_at, &tytul, przerwanie).map_err(E::from)?;
                if let Some(sesja) = sesja.as_deref().filter(|s| !s.is_empty())
                    && let Some(sconn) = sconn.as_ref()
                    && let Some(Value::Object(krok)) = ostatni_krok(sconn, sesja, zrodla.etykieta, przerwanie)?
                {
                    let mut nowy = Map::new();
                    for (k, v) in krok {
                        let v = match v {
                            Value::String(s) => Value::String((*zrodla.utajnij)(&s)?),
                            inne => inne,
                        };
                        nowy.insert(k, v);
                    }
                    karta.insert("teraz".into(), Value::Object(nowy));
                }
            }
        }
        out.insert(tid, Value::Object(karta));
    }
    Ok(out)
}

/// `przebieg(kanban_db, tid, *, recenzent, state_db, wiadomosci, aktywnosc, utajnij)`: przebieg pracy karty.
pub fn przebieg<E: From<Blad>>(
    kanban_db: &Path,
    tid: &str,
    zrodla: &mut PrzebiegZrodla<'_, E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Value>, E> {
    if poprawne_id([tid]).is_empty() {
        return Ok(Vec::new());
    }
    let Some(baza) = polacz(kanban_db, przerwanie).map_err(E::from)? else {
        return Ok(Vec::new());
    };
    let (tytul, runs) = {
        let Some(conn) = baza.conn.as_ref() else {
            return Ok(Vec::new());
        };
        let zadanie = sql_z_ponowieniem(
            || {
                let mut stmt = conn.prepare("SELECT title FROM tasks WHERE id = ?")?;
                let mut rows = stmt.query(rusqlite::params![tid])?;
                match rows.next()? {
                    Some(row) => Ok(Some(tekst_z_ref(row.get_ref("title")?))),
                    None => Ok(None),
                }
            },
            przerwanie,
        )
        .map_err(E::from)?;
        let Ok(zadanie) = zadanie else {
            return Ok(Vec::new());
        };
        let Some(tytul) = zadanie else {
            return Ok(Vec::new());
        };
        let Ok(runs) = pobierz_uruchomienia(conn, tid, przerwanie).map_err(E::from)? else {
            return Ok(Vec::new());
        };
        (tytul.unwrap_or_default(), runs)
    };
    drop(baza);
    let recenzent = zrodla.recenzent;
    let wykonawca = runs.iter().find_map(|r| {
        r.profile
            .as_deref()
            .filter(|p| !p.is_empty() && recenzent != Some(*p))
            .map(str::to_owned)
    });
    let mut out = Vec::new();
    for r in &runs {
        let sciezka = if let Some(profil) = r.profile.as_deref().filter(|p| !p.is_empty()) {
            (*zrodla.state_db)(profil)?
        } else {
            None
        };
        let mut kroki = Vec::new();
        if let Some(sciezka) = sciezka {
            let (sesja, sconn) = sesja_przebiegu(&sciezka, &r.started_at, &tytul, przerwanie).map_err(E::from)?;
            drop(sconn);
            if let Some(sesja) = sesja.as_deref().filter(|s| !s.is_empty()) {
                let wiadomosci = (*zrodla.wiadomosci)(&sciezka, sesja)?;
                let aktywnosc = (*zrodla.aktywnosc)(&wiadomosci)?;
                for k in aktywnosc {
                    let Value::Object(mapa) = k else {
                        let typ = typ_pythona(&k);
                        return Err(E::from(Blad::komunikat(
                            Rodzaj::BrakAtrybutu,
                            format!("'{typ}' object has no attribute 'get'"),
                        )));
                    };
                    if mapa.get("kind").and_then(Value::as_str) == Some("brief") {
                        continue;
                    }
                    let mut nowy = Map::new();
                    for (klucz, wartosc) in mapa {
                        let wartosc = match wartosc {
                            Value::String(s) => Value::String((*zrodla.utajnij)(&s)?),
                            inne => inne,
                        };
                        nowy.insert(klucz, wartosc);
                    }
                    kroki.push(Value::Object(nowy));
                }
            }
        }
        let rola = match recenzent.filter(|r| !r.is_empty()) {
            Some(rec)
                if r.profile.as_deref() == Some(rec)
                    && wykonawca.as_deref().is_some_and(|w| !w.is_empty())
                    && wykonawca.as_deref() != Some(rec) =>
            {
                "ocena"
            }
            _ => "praca",
        };
        let mut wpis = Map::new();
        wpis.insert(
            "profil".into(),
            match &r.profile {
                Some(p) => Value::String(p.clone()),
                None => Value::Null,
            },
        );
        wpis.insert("rola".into(), Value::String(rola.to_owned()));
        wpis.insert("od".into(), r.started_at.clone());
        wpis.insert("koniec".into(), r.ended_at.clone());
        wpis.insert("wynik".into(), r.outcome.clone());
        wpis.insert("kroki".into(), Value::Array(kroki));
        out.push(Value::Object(wpis));
    }
    let mut zostalo: i64 = KROKI_PRZEBIEGU as i64;
    for wpis in out.iter_mut().rev() {
        if let Some(Value::Array(kroki)) = wpis.get_mut("kroki") {
            let nowe: Vec<Value> = if zostalo > 0 {
                let n = kroki.len();
                let brac = (zostalo as usize).min(n);
                kroki[n - brac..].to_vec()
            } else {
                Vec::new()
            };
            zostalo -= nowe.len() as i64;
            *kroki = nowe;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::fs;

    use rusqlite::params;
    use serde_json::json;

    use super::*;
    use crate::testowe::Katalog;

    const T0: i64 = 1_792_975_800;
    const AUDYT: &str = "[Z-1] Szybki audyt strony";
    const KONK: &str = "[Z-1] 3 konkurentów";
    const LEADY: &str = "[Z-1] 10 firm";

    fn wywolanie(nazwa: &str, args: Value, cid: &str) -> Value {
        json!({
            "id": cid,
            "type": "function",
            "function": {"name": nazwa, "arguments": args.to_string()}
        })
    }

    fn etykieta_test(nazwa: &str, args: Option<&Value>) -> Map<String, Value> {
        let (verb, verb_en, icon) = match nazwa {
            "read_file" => ("czyta", "reading", "file"),
            "skill_view" => ("czyta skill", "reading skill", "book"),
            "terminal" => ("terminal", "terminal", "terminal"),
            "web_search" => ("szuka", "searching", "search"),
            _ => (nazwa, nazwa, "tool"),
        };
        let mut mapa = Map::new();
        mapa.insert("verb".into(), Value::String(verb.to_owned()));
        mapa.insert("verb_en".into(), Value::String(verb_en.to_owned()));
        let detail = match args {
            Some(Value::String(s)) => match serde_json::from_str::<Value>(s) {
                Ok(Value::Object(m)) => m
                    .get("path")
                    .or_else(|| m.get("command"))
                    .or_else(|| m.get("query"))
                    .or_else(|| m.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                _ => String::new(),
            },
            Some(Value::Object(m)) => m
                .get("path")
                .or_else(|| m.get("command"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            _ => String::new(),
        };
        mapa.insert("detail".into(), Value::String(detail));
        mapa.insert("icon".into(), Value::String(icon.to_owned()));
        mapa
    }

    fn kanban_swiat(t: &Katalog) -> PathBuf {
        let db = t.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, assignee TEXT, status TEXT NOT NULL, created_at INTEGER,
              started_at INTEGER, completed_at INTEGER, last_heartbeat_at INTEGER, current_run_id INTEGER, result TEXT);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, status TEXT, started_at INTEGER,
              ended_at INTEGER, outcome TEXT, summary TEXT, metadata TEXT);
            CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, run_id INTEGER, kind TEXT,
              payload TEXT, created_at INTEGER);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES (?,?,?,?,?,?,?,?,?,?)",
            params![
                "t_e4911a62",
                AUDYT,
                "jarvo",
                "running",
                T0,
                T0 + 10,
                Option::<i64>::None,
                T0 + 200,
                20,
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES (?,?,?,?,?,?,?,?,?,?)",
            params![
                "t_2d67cf6c",
                KONK,
                "jarvo",
                "done",
                T0,
                T0 + 10,
                T0 + 500,
                T0 + 480,
                Option::<i64>::None,
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES (?,?,?,?,?,?,?,?,?,?)",
            params![
                "t_06f3c3fc",
                LEADY,
                "jarvo-lowca",
                "running",
                T0,
                T0 + 10,
                Option::<i64>::None,
                T0 + 900,
                19,
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES (?,?,?,?,?,?,?,?,?,?)",
            params![
                "t_00000aaa",
                "[Z-1] Grafiki",
                "jarvo-studio",
                "blocked",
                T0,
                Option::<i64>::None,
                Option::<i64>::None,
                Option::<i64>::None,
                Option::<i64>::None,
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES (?,?,?,?,?,?,?,?,?,?)",
            params![
                "t_00000bbb",
                "[Z-1] Stopka",
                "jarvo-web",
                "ready",
                T0,
                Option::<i64>::None,
                Option::<i64>::None,
                Option::<i64>::None,
                Option::<i64>::None,
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                17,
                "t_e4911a62",
                "jarvo-web",
                "review",
                T0 + 10,
                T0 + 180,
                "review_requested",
                "Audyt gotowy: 5 problemów.",
                json!({"artifacts": ["D:/Jarvo/dane/jarvo/missions/Z-1/audyt/out/audyt.md"]}).to_string()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                20,
                "t_e4911a62",
                "jarvo",
                "running",
                T0 + 190,
                Option::<i64>::None,
                Option::<String>::None,
                Option::<String>::None,
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                18,
                "t_2d67cf6c",
                "jarvo-sherlock",
                "review",
                T0 + 10,
                T0 + 300,
                "review_requested",
                "3 konkurentów ze źródłami.",
                json!({"artifacts": ["D:/x/konkurencja.md"]}).to_string()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                21,
                "t_2d67cf6c",
                "jarvo",
                "done",
                T0 + 310,
                T0 + 500,
                "completed",
                "Recenzja: zatwierdzam, 3 źródła sprawdzone.",
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                19,
                "t_06f3c3fc",
                "jarvo-lowca",
                "running",
                T0 + 10,
                Option::<i64>::None,
                Option::<String>::None,
                Option::<String>::None,
                Option::<String>::None
            ],
        )
        .unwrap();
        let zdarzenia = [
            (
                "t_06f3c3fc",
                Some(19i64),
                "heartbeat",
                Some(json!({"note": "Rozumiem zlecenie: 10 firm z sygnałem zakupu."}).to_string()),
                T0 + 20,
            ),
            ("t_06f3c3fc", Some(19i64), "heartbeat", None, T0 + 900),
            (
                "t_e4911a62",
                Some(17i64),
                "review_requested",
                Some(json!({"summary": "Audyt gotowy", "reviewer": "jarvo"}).to_string()),
                T0 + 180,
            ),
            (
                "t_2d67cf6c",
                Some(21i64),
                "completed",
                Some(json!({"summary": "Recenzja: zatwierdzam"}).to_string()),
                T0 + 500,
            ),
            (
                "t_00000aaa",
                None,
                "blocked",
                Some(json!({"reason": "Potrzebne logo w SVG"}).to_string()),
                T0 + 50,
            ),
        ];
        for (tid, run, kind, payload, created) in zdarzenia {
            conn.execute(
                "INSERT INTO task_events (task_id, run_id, kind, payload, created_at) VALUES (?,?,?,?,?)",
                params![tid, run, kind, payload, created],
            )
            .unwrap();
        }
        db
    }

    fn stan_swiat(t: &Katalog) -> PathBuf {
        let profile = t.sciezka().join("profiles");
        fs::create_dir_all(profile.join("jarvo-lowca")).unwrap();
        fs::create_dir_all(profile.join("jarvo")).unwrap();
        sesje_db(
            &profile.join("jarvo-lowca").join("state.db"),
            &[
                (
                    "s-stara",
                    "[Z-0] inna karta",
                    (T0 - 4000) as f64,
                    vec![
                        json!({"role": "assistant", "tool_calls": [wywolanie("web_search", json!({"query": "stare"}), "c1")], "ts": (T0 - 3995) as f64}),
                    ],
                ),
                (
                    "s-lowca",
                    LEADY,
                    (T0 + 15) as f64,
                    vec![
                        json!({"role": "assistant", "tool_calls": [wywolanie("skill_view", json!({"name": "lista-leadow"}), "c1")], "ts": (T0 + 20) as f64}),
                        json!({"role": "tool", "tool_call_id": "c1", "content": "{}", "ts": (T0 + 21) as f64}),
                        json!({"role": "assistant", "content": "Zaczynam od przetargów.", "tool_calls": [wywolanie("terminal", json!({"command": "python przetargi.py bzp --od 2026-10-12 --szukaj AI"}), "c2")], "ts": (T0 + 22) as f64}),
                    ],
                ),
            ],
        );
        sesje_db(
            &profile.join("jarvo").join("state.db"),
            &[(
                "s-sedzia",
                AUDYT,
                (T0 + 192) as f64,
                vec![
                    json!({"role": "assistant", "content": "Sprawdzam raport na zimno.", "tool_calls": [wywolanie("read_file", json!({"path": "out/audyt.md"}), "c1")], "ts": (T0 + 197) as f64}),
                ],
            )],
        );
        profile
    }

    fn sesje_db(path: &Path, wiersze: &[(&str, &str, f64, Vec<Value>)]) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, title TEXT, started_at REAL);
            CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT, role TEXT, content TEXT,
              tool_calls TEXT, tool_call_id TEXT, tool_name TEXT, timestamp REAL, display_kind TEXT);",
        )
        .unwrap();
        for (sid, tytul, start, wiadomosci) in wiersze {
            conn.execute(
                "INSERT INTO sessions VALUES (?, 'kanban', ?, ?)",
                params![sid, tytul, start],
            )
            .unwrap();
            for m in wiadomosci {
                let tool_calls = m.get("tool_calls").map(Value::to_string);
                conn.execute(
                    "INSERT INTO messages (session_id, role, content, tool_calls, tool_call_id, tool_name, timestamp) VALUES (?,?,?,?,?,?,?)",
                    params![
                        sid,
                        m.get("role").and_then(Value::as_str),
                        m.get("content").and_then(Value::as_str),
                        tool_calls,
                        m.get("tool_call_id").and_then(Value::as_str),
                        m.get("tool_name").and_then(Value::as_str),
                        m.get("ts").and_then(Value::as_f64)
                    ],
                )
                .unwrap();
            }
        }
    }

    fn state_db_z(profile: &Path) -> impl FnMut(&str) -> Result<Option<PathBuf>, Blad> + '_ {
        move |profil: &str| {
            let p = profile.join(profil).join("state.db");
            Ok(if p.is_file() { Some(p) } else { None })
        }
    }

    fn wiadomosci_test(sciezka: &Path, sesja: &str) -> Result<Vec<Value>, Blad> {
        let conn = Connection::open(sciezka).unwrap();
        let mut stmt = conn
            .prepare("SELECT role, content, tool_calls, tool_call_id, tool_name, timestamp, display_kind FROM messages WHERE session_id = ? ORDER BY id")
            .unwrap();
        let wiersze = stmt
            .query_map(rusqlite::params![sesja], |row| {
                let mut m = Map::new();
                m.insert("role".into(), wartosc_z_ref(row.get_ref("role")?));
                m.insert("content".into(), wartosc_z_ref(row.get_ref("content")?));
                m.insert("tool_calls".into(), wartosc_z_ref(row.get_ref("tool_calls")?));
                m.insert("tool_call_id".into(), wartosc_z_ref(row.get_ref("tool_call_id")?));
                m.insert("tool_name".into(), wartosc_z_ref(row.get_ref("tool_name")?));
                m.insert("timestamp".into(), wartosc_z_ref(row.get_ref("timestamp")?));
                m.insert("display_kind".into(), wartosc_z_ref(row.get_ref("display_kind")?));
                Ok(Value::Object(m))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        Ok(wiersze)
    }

    fn aktywnosc_test(wiadomosci: &[Value]) -> Result<Vec<Value>, Blad> {
        let mut items: Vec<Value> = Vec::new();
        let mut pending: HashMap<String, usize> = HashMap::new();
        for m in wiadomosci {
            let role = m.get("role").and_then(Value::as_str).unwrap_or("");
            let ts = m.get("timestamp").cloned().unwrap_or(Value::Null);
            if role == "assistant" {
                if let Some(content) = m.get("content").and_then(Value::as_str)
                    && !content.trim().is_empty()
                {
                    items.push(json!({"ts": ts, "kind": "say", "text": content.trim()}));
                }
                let calls = match m.get("tool_calls") {
                    Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or(Value::Array(Vec::new())),
                    Some(v) => v.clone(),
                    None => Value::Array(Vec::new()),
                };
                if let Value::Array(lista) = calls {
                    for c in lista {
                        let Value::Object(mapa) = c else { continue };
                        let Some(fn_map) = mapa.get("function").and_then(Value::as_object) else {
                            continue;
                        };
                        let nazwa = fn_map.get("name").and_then(Value::as_str).unwrap_or("?");
                        let args = fn_map.get("arguments");
                        let mut item = etykieta_test(nazwa, args);
                        item.insert("ts".into(), ts.clone());
                        item.insert("kind".into(), Value::String("tool".into()));
                        item.insert("status".into(), Value::String("running".into()));
                        let idx = items.len();
                        items.push(Value::Object(item));
                        if let Some(id) = mapa.get("id").and_then(Value::as_str) {
                            pending.insert(id.to_owned(), idx);
                        }
                    }
                }
            } else if role == "tool"
                && let Some(id) = m.get("tool_call_id").and_then(Value::as_str)
                && let Some(&idx) = pending.get(id)
                && let Value::Object(item) = &mut items[idx]
            {
                item.insert("status".into(), Value::String("done".into()));
                item.insert("result".into(), Value::String("{}".into()));
            }
        }
        Ok(items)
    }

    fn zrodla_stan<'a>(
        recenzent: Option<&'a str>,
        state_db: ZwrotState<'a, Blad>,
        etykieta: ZwrotEtykieta<'a, Blad>,
        utajnij: ZwrotUtajnij<'a, Blad>,
    ) -> StanZrodla<'a, Blad> {
        StanZrodla {
            recenzent,
            state_db,
            etykieta,
            utajnij,
        }
    }

    fn zrodla_przebieg<'a>(
        recenzent: Option<&'a str>,
        state_db: ZwrotState<'a, Blad>,
        wiadomosci: ZwrotWiadomosci<'a, Blad>,
        aktywnosc: ZwrotAktywnosc<'a, Blad>,
        utajnij: ZwrotUtajnij<'a, Blad>,
    ) -> PrzebiegZrodla<'a, Blad> {
        PrzebiegZrodla {
            recenzent,
            state_db,
            wiadomosci,
            aktywnosc,
            utajnij,
        }
    }

    #[test]
    fn poprawne_id_filtruje_i_skraca() {
        let ids = [
            " t_abcd ",
            "t_ABCD",
            "t_abc",
            "t_abcd",
            "zle id",
            "t_abcd\n",
            "t_0123456789abcdef",
        ];
        assert_eq!(
            poprawne_id(ids),
            vec!["t_abcd".to_string(), "t_0123456789abcdef".to_string()]
        );
        let wiele: Vec<String> = (0..60).map(|i| format!("t_{i:08x}")).collect();
        let wynik = poprawne_id(wiele.iter().map(String::as_str));
        assert_eq!(wynik.len(), NAJWIECEJ);
        assert_eq!(wynik[0], "t_00000000");
        assert_eq!(wynik[39], "t_00000027");
    }

    #[test]
    fn etapy_kart() {
        assert_eq!(
            etap("review", "jarvo", "jarvo-web", Some("jarvo"), Some("review_requested")),
            "do_oceny"
        );
        assert_eq!(
            etap(
                "running",
                "jarvo-web",
                "jarvo-web",
                Some("jarvo"),
                Some("changes_requested")
            ),
            "poprawki"
        );
        assert_eq!(
            etap(
                "ready",
                "jarvo-web",
                "jarvo-web",
                Some("jarvo"),
                Some("changes_requested")
            ),
            "poprawki"
        );
        assert_eq!(
            etap("blocked", "jarvo-web", "jarvo-web", Some("jarvo"), Some("gave_up")),
            "porzucona"
        );
        assert_eq!(
            etap("blocked", "jarvo-web", "jarvo-web", Some("jarvo"), Some("blocked")),
            "zablokowana"
        );
        assert_eq!(
            etap("archived", "jarvo-web", "jarvo-web", Some("jarvo"), None),
            "gotowe"
        );
        assert_eq!(etap("running", "jarvo", "jarvo", Some("jarvo"), None), "pracuje");
        assert_eq!(etap("running", "jarvo", "jarvo-web", Some("jarvo"), None), "ocena");
        assert_eq!(etap("running", "jarvo-web", "jarvo-web", Some(""), None), "pracuje");
        assert_eq!(etap("ready", "jarvo-web", "jarvo-web", Some("jarvo"), None), "czeka");
    }

    #[test]
    fn pliki_wyniku_bez_katalogow() {
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("fonts");
        fs::create_dir(&katalog).unwrap();
        let obraz = t.sciezka().join("post.png");
        let mut meta = Map::new();
        meta.insert(
            "artifacts".into(),
            json!([
                obraz.to_string_lossy(),
                format!("{}/", t.sciezka().join("fonts-spec").display()),
                katalog.to_string_lossy(),
                obraz.to_string_lossy()
            ]),
        );
        assert_eq!(pliki(&[meta]).unwrap(), vec![obraz.to_string_lossy().into_owned()]);
        let mut puste = Map::new();
        puste.insert("artifacts".into(), Value::Null);
        assert!(pliki(&[puste]).unwrap().is_empty());
        let mut zle = Map::new();
        zle.insert("artifacts".into(), json!(5));
        let blad = pliki(&[zle]).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));
    }

    #[test]
    fn przytnij_zwija_i_skraca() {
        assert_eq!(przytnij("  a\n b\t c  ", 400), "a b c");
        assert_eq!(przytnij("  a\n b  ", 500), "a\n b");
        assert_eq!(przytnij("abcdef", 4), "abc…");
        assert_eq!(przytnij("abc", 0), "ab…");
        assert_eq!(przytnij("", 10), "");
        let dlugi = "x".repeat(500);
        let wynik = przytnij(&dlugi, 400);
        assert_eq!(wynik.chars().count(), 400);
        assert!(wynik.ends_with('…'));
    }

    #[test]
    fn json_tylko_slownik() {
        let mapa = json(&json!({"a": 1}));
        assert_eq!(mapa.get("a"), Some(&json!(1)));
        let mapa = json(&Value::String("{\"b\": [1, 2]}".into()));
        assert_eq!(mapa.get("b"), Some(&json!([1, 2])));
        assert!(json(&Value::String("[]".into())).is_empty());
        assert!(json(&Value::String("zle".into())).is_empty());
        assert!(json(&Value::Null).is_empty());
    }

    #[test]
    fn polacz_brak_i_istniejaca() {
        let t = Katalog::nowy();
        let brak = t.sciezka().join("nie-ma.db");
        assert!(polacz(&brak, &mut || Ok(())).unwrap().is_none());
        let db = t.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE tasks (id TEXT);").unwrap();
        drop(conn);
        let baza = polacz(&db, &mut || Ok(()));
        assert!(baza.unwrap().is_some());
    }

    #[test]
    fn stan_kart_pierwszej_sesji() {
        let t = Katalog::nowy();
        let db = kanban_swiat(&t);
        let profile = stan_swiat(&t);
        let mut state_db = state_db_z(&profile);
        let mut etykieta = |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, Blad> {
            Ok(etykieta_test(name.as_str().unwrap_or("?"), args))
        };
        let mut utajnij = |tekst: &str| -> Result<String, Blad> { Ok(tekst.to_owned()) };
        let ids: Vec<String> = [
            "t_e4911a62",
            "t_2d67cf6c",
            "t_06f3c3fc",
            "t_00000aaa",
            "t_00000bbb",
            "t_nieznana1",
            "zle id",
            "t_e4911a62",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let wynik = {
            let mut zrodla = zrodla_stan(Some("jarvo"), &mut state_db, &mut etykieta, &mut utajnij);
            stan_kart::<Blad>(&db, &ids, &mut zrodla, &mut || Ok(())).unwrap()
        };
        assert_eq!(wynik.len(), 5);
        for id in ["t_e4911a62", "t_2d67cf6c", "t_06f3c3fc", "t_00000aaa", "t_00000bbb"] {
            assert!(wynik.contains_key(id));
        }
        let audyt = wynik.get("t_e4911a62").unwrap();
        assert_eq!(audyt["agent"], "jarvo-web");
        assert_eq!(audyt["przypisany"], "jarvo");
        assert_eq!(audyt["etap"], "ocena");
        assert_eq!(audyt["podsumowanie"], "Audyt gotowy: 5 problemów.");
        assert_eq!(audyt["proby"], 1);
        assert_eq!(audyt["koniec"], Value::Null);
        assert_eq!(
            audyt["pliki"],
            json!(["D:/Jarvo/dane/jarvo/missions/Z-1/audyt/out/audyt.md"])
        );
        assert_eq!(audyt["ocena"], "");
        assert_eq!(audyt["teraz"]["verb"], "czyta");
        assert_eq!(audyt["teraz"]["detail"], "out/audyt.md");
        let konk = wynik.get("t_2d67cf6c").unwrap();
        assert_eq!(konk["etap"], "gotowe");
        assert_eq!(konk["agent"], "jarvo-sherlock");
        assert_eq!(konk["koniec"], T0 + 500);
        assert_eq!(konk["podsumowanie"], "3 konkurentów ze źródłami.");
        assert!(konk["ocena"].as_str().unwrap().starts_with("Recenzja: zatwierdzam"));
        assert_eq!(konk["teraz"], Value::Null);
        assert_eq!(konk["pliki"], json!(["D:/x/konkurencja.md"]));
        let leady = wynik.get("t_06f3c3fc").unwrap();
        assert_eq!(leady["etap"], "pracuje");
        assert_eq!(leady["notatka"], "Rozumiem zlecenie: 10 firm z sygnałem zakupu.");
        assert_eq!(leady["teraz"]["verb"], "terminal");
        assert!(leady["teraz"]["detail"].as_str().unwrap().contains("przetargi.py bzp"));
        assert_eq!(leady["ostatnio"], T0 + 900);
        assert_eq!(wynik["t_00000aaa"]["etap"], "zablokowana");
        assert_eq!(wynik["t_00000aaa"]["powod"], "Potrzebne logo w SVG");
        assert_eq!(wynik["t_00000bbb"]["etap"], "czeka");
        assert_eq!(wynik["t_00000bbb"]["agent"], "jarvo-web");
    }

    #[test]
    fn stan_kart_utajnia_i_brak_tablicy() {
        let t = Katalog::nowy();
        let db = kanban_swiat(&t);
        let profile = stan_swiat(&t);
        let mut state_db = state_db_z(&profile);
        let mut etykieta = |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, Blad> {
            Ok(etykieta_test(name.as_str().unwrap_or("?"), args))
        };
        let mut utajnij = |tekst: &str| -> Result<String, Blad> { Ok(tekst.replace("10 firm", "[ukryte]")) };
        let ids = vec!["t_06f3c3fc".to_owned()];
        let wynik = {
            let mut zrodla = zrodla_stan(Some("jarvo"), &mut state_db, &mut etykieta, &mut utajnij);
            stan_kart::<Blad>(&db, &ids, &mut zrodla, &mut || Ok(())).unwrap()
        };
        assert_eq!(
            wynik["t_06f3c3fc"]["notatka"],
            "Rozumiem zlecenie: [ukryte] z sygnałem zakupu."
        );
        let mut state_db = state_db_z(&profile);
        let mut etykieta = |_: &Value, _: Option<&Value>| -> Result<Map<String, Value>, Blad> { Ok(Map::new()) };
        let mut utajnij = |t: &str| -> Result<String, Blad> { Ok(t.to_owned()) };
        let puste = {
            let mut zrodla = zrodla_stan(Some("jarvo"), &mut state_db, &mut etykieta, &mut utajnij);
            stan_kart::<Blad>(
                &t.sciezka().join("nie-ma.db"),
                &["t_e4911a62".to_owned()],
                &mut zrodla,
                &mut || Ok(()),
            )
            .unwrap()
        };
        assert!(puste.is_empty());
    }

    #[test]
    fn karta_zamknieta_przez_wykonawce_bez_oceny() {
        let t = Katalog::nowy();
        let db = t.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, assignee TEXT, status TEXT, started_at INTEGER,
                completed_at INTEGER, last_heartbeat_at INTEGER, current_run_id INTEGER);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, status TEXT, started_at INTEGER,
                ended_at INTEGER, outcome TEXT, summary TEXT, metadata TEXT);
            CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, run_id INTEGER, kind TEXT,
                payload TEXT, created_at INTEGER);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                "t_beef1234",
                "[Z-2] Strona salonu",
                "jarvo-web",
                "done",
                T0 + 10,
                T0 + 250,
                T0 + 240,
                1
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                1,
                "t_beef1234",
                "jarvo-web",
                "done",
                T0 + 10,
                T0 + 250,
                "completed",
                "Strona gotowa, Lighthouse mobile 96.",
                json!({"artifacts": ["out/index.html"], "dod_check": ["1: spełniony"]}).to_string()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (task_id, run_id, kind, payload, created_at) VALUES (?, ?, ?, ?, ?)",
            params![
                "t_beef1234",
                1,
                "completed",
                json!({"summary": "Strona gotowa, Lighthouse mobile 96."}).to_string(),
                T0 + 250
            ],
        )
        .unwrap();
        drop(conn);
        let mut state_db = |_: &str| -> Result<Option<PathBuf>, Blad> { Ok(None) };
        let mut etykieta = |_: &Value, _: Option<&Value>| -> Result<Map<String, Value>, Blad> { Ok(Map::new()) };
        let mut utajnij = |t: &str| -> Result<String, Blad> { Ok(t.to_owned()) };
        let wynik = {
            let mut zrodla = zrodla_stan(Some("jarvo"), &mut state_db, &mut etykieta, &mut utajnij);
            stan_kart::<Blad>(&db, &["t_beef1234".to_owned()], &mut zrodla, &mut || Ok(())).unwrap()
        };
        let karta = &wynik["t_beef1234"];
        assert_eq!(karta["agent"], "jarvo-web");
        assert_eq!(karta["etap"], "gotowe");
        assert_eq!(karta["koniec"], T0 + 250);
        assert_eq!(karta["podsumowanie"], "Strona gotowa, Lighthouse mobile 96.");
        assert_eq!(karta["ocena"], "");
        assert_eq!(karta["pliki"], json!(["out/index.html"]));
        assert_eq!(karta["proby"], 1);
        let mut state_db = |_: &str| -> Result<Option<PathBuf>, Blad> { Ok(None) };
        let mut wiadomosci = |_: &Path, _: &str| -> Result<Vec<Value>, Blad> { Ok(Vec::new()) };
        let mut aktywnosc = |_: &[Value]| -> Result<Vec<Value>, Blad> { Ok(Vec::new()) };
        let mut utajnij = |t: &str| -> Result<String, Blad> { Ok(t.to_owned()) };
        let p = {
            let mut zrodla = zrodla_przebieg(
                Some("jarvo"),
                &mut state_db,
                &mut wiadomosci,
                &mut aktywnosc,
                &mut utajnij,
            );
            przebieg::<Blad>(&db, "t_beef1234", &mut zrodla, &mut || Ok(())).unwrap()
        };
        assert_eq!(p.len(), 1);
        assert_eq!(p[0]["profil"], "jarvo-web");
        assert_eq!(p[0]["rola"], "praca");
        assert_eq!(p[0]["wynik"], "completed");
    }

    #[test]
    fn przebieg_karty_wykonawca_i_sedzia() {
        let t = Katalog::nowy();
        let db = kanban_swiat(&t);
        let profile = stan_swiat(&t);
        let mut state_db = state_db_z(&profile);
        let mut wiadomosci =
            |sciezka: &Path, sesja: &str| -> Result<Vec<Value>, Blad> { wiadomosci_test(sciezka, sesja) };
        let mut aktywnosc = |lista: &[Value]| -> Result<Vec<Value>, Blad> { aktywnosc_test(lista) };
        let mut utajnij = |tekst: &str| -> Result<String, Blad> { Ok(tekst.to_owned()) };
        let p = {
            let mut zrodla = zrodla_przebieg(
                Some("jarvo"),
                &mut state_db,
                &mut wiadomosci,
                &mut aktywnosc,
                &mut utajnij,
            );
            przebieg::<Blad>(&db, "t_e4911a62", &mut zrodla, &mut || Ok(())).unwrap()
        };
        assert_eq!(p.len(), 2);
        assert_eq!(p[0]["profil"], "jarvo-web");
        assert_eq!(p[0]["rola"], "praca");
        assert_eq!(p[0]["kroki"], json!([]));
        assert_eq!(p[1]["profil"], "jarvo");
        assert_eq!(p[1]["rola"], "ocena");
        assert_eq!(p[1]["kroki"].as_array().unwrap().len(), 2);
        assert_eq!(p[1]["kroki"][0]["kind"], "say");
        assert_eq!(p[1]["kroki"][1]["kind"], "tool");
        assert_eq!(p[1]["kroki"][1]["verb"], "czyta");
        let mut state_db = state_db_z(&profile);
        let mut wiadomosci =
            |sciezka: &Path, sesja: &str| -> Result<Vec<Value>, Blad> { wiadomosci_test(sciezka, sesja) };
        let mut aktywnosc = |lista: &[Value]| -> Result<Vec<Value>, Blad> { aktywnosc_test(lista) };
        let mut utajnij = |tekst: &str| -> Result<String, Blad> { Ok(tekst.to_owned()) };
        let p = {
            let mut zrodla = zrodla_przebieg(
                Some("jarvo"),
                &mut state_db,
                &mut wiadomosci,
                &mut aktywnosc,
                &mut utajnij,
            );
            przebieg::<Blad>(&db, "t_06f3c3fc", &mut zrodla, &mut || Ok(())).unwrap()
        };
        let kroki = p[0]["kroki"].as_array().unwrap();
        assert_eq!(kroki.len(), 3);
        assert_eq!(kroki[0]["verb"], "czyta skill");
        assert_eq!(kroki[1]["kind"], "say");
        assert_eq!(kroki[2]["verb"], "terminal");
        assert_eq!(kroki[0]["status"], "done");
        assert_eq!(kroki[2]["status"], "running");
        let mut state_db = state_db_z(&profile);
        let mut wiadomosci =
            |sciezka: &Path, sesja: &str| -> Result<Vec<Value>, Blad> { wiadomosci_test(sciezka, sesja) };
        let mut aktywnosc = |lista: &[Value]| -> Result<Vec<Value>, Blad> { aktywnosc_test(lista) };
        let mut utajnij = |tekst: &str| -> Result<String, Blad> { Ok(tekst.to_owned()) };
        let zle = {
            let mut zrodla = zrodla_przebieg(
                Some("jarvo"),
                &mut state_db,
                &mut wiadomosci,
                &mut aktywnosc,
                &mut utajnij,
            );
            przebieg::<Blad>(&db, "zle", &mut zrodla, &mut || Ok(())).unwrap()
        };
        assert!(zle.is_empty());
    }

    #[test]
    fn przebieg_limituje_kroki_do_najnowszych() {
        let t = Katalog::nowy();
        let db = t.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, started_at INTEGER,
                ended_at INTEGER, outcome TEXT, summary TEXT, metadata TEXT);",
        )
        .unwrap();
        conn.execute("INSERT INTO tasks VALUES ('t_abcd', 'Tytuł')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (1, 't_abcd', 'jarvo-web', 10, 20, 'completed', 'ok', NULL)",
            [],
        )
        .unwrap();
        drop(conn);
        let state = t.sciezka().join("state.db");
        sesje_db(
            &state,
            &[("s1", "Tytuł", 15.0, vec![json!({"role": "assistant", "content": "x"})])],
        );
        let mut state_db = |profil: &str| -> Result<Option<PathBuf>, Blad> {
            if profil == "jarvo-web" {
                Ok(Some(state.clone()))
            } else {
                Ok(None)
            }
        };
        let mut wiadomosci = |_: &Path, _: &str| -> Result<Vec<Value>, Blad> { Ok(vec![json!({"role": "assistant"})]) };
        let mut aktywnosc = |_: &[Value]| -> Result<Vec<Value>, Blad> {
            Ok((0..100)
                .map(|i| json!({"kind": "say", "text": format!("krok {i}")}))
                .collect())
        };
        let mut utajnij = |tekst: &str| -> Result<String, Blad> { Ok(tekst.to_owned()) };
        let p = {
            let mut zrodla = zrodla_przebieg(
                Some("jarvo"),
                &mut state_db,
                &mut wiadomosci,
                &mut aktywnosc,
                &mut utajnij,
            );
            przebieg::<Blad>(&db, "t_abcd", &mut zrodla, &mut || Ok(())).unwrap()
        };
        let kroki = p[0]["kroki"].as_array().unwrap();
        assert_eq!(kroki.len(), KROKI_PRZEBIEGU);
        assert_eq!(kroki[0]["text"], "krok 20");
        assert_eq!(kroki[79]["text"], "krok 99");
    }

    #[test]
    fn sesja_przebiegu_po_tytule_i_oknie() {
        let t = Katalog::nowy();
        let profile = stan_swiat(&t);
        let db = profile.join("jarvo-lowca").join("state.db");
        let (sesja, baza) = sesja_przebiegu(&db, &json!(T0 + 10), LEADY, &mut || Ok(())).unwrap();
        assert_eq!(sesja.as_deref(), Some("s-lowca"));
        assert!(baza.is_some());
        let (sesja, _) = sesja_przebiegu(&db, &json!(T0 + 10), "inny tytuł", &mut || Ok(())).unwrap();
        assert_eq!(sesja.as_deref(), Some("s-lowca"));
        let (sesja, baza) = sesja_przebiegu(&db, &json!(0), LEADY, &mut || Ok(())).unwrap();
        assert!(sesja.is_none() && baza.is_some());
        let blad = sesja_przebiegu(&db, &json!("abc"), LEADY, &mut || Ok(())).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
    }

    #[test]
    fn ostatni_krok_narzedzie_tekst_i_zly_json() {
        let t = Katalog::nowy();
        let db = t.sciezka().join("state.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT, role TEXT, content TEXT,
                tool_calls TEXT, timestamp REAL);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (session_id, role, content, tool_calls, timestamp) VALUES (?,?,?,?,?)",
            params!["s1", "assistant", "  tekst   z  sesji ", Option::<String>::None, 10.5],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (session_id, role, content, tool_calls, timestamp) VALUES (?,?,?,?,?)",
            params!["s1", "assistant", "  tekst   z  sesji ", Some("zly json"), 11.5],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (session_id, role, content, tool_calls, timestamp) VALUES (?,?,?,?,?)",
            params![
                "s1",
                "assistant",
                Option::<String>::None,
                json!([{"id": "c1", "function": {"name": "read_file", "arguments": "{\"path\": \"out/a.md\"}"}}])
                    .to_string(),
                12.5
            ],
        )
        .unwrap();
        drop(conn);
        let baza = polacz(&db, &mut || Ok(())).unwrap().unwrap();
        let mut etykieta = |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, Blad> {
            Ok(etykieta_test(name.as_str().unwrap_or("?"), args))
        };
        let krok = ostatni_krok::<Blad>(&baza, "s1", &mut etykieta, &mut || Ok(()))
            .unwrap()
            .unwrap();
        assert_eq!(krok["verb"], "czyta");
        assert_eq!(krok["detail"], "out/a.md");
        assert_eq!(krok["ts"], 12.5);
        let mut etykieta = |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, Blad> {
            Ok(etykieta_test(name.as_str().unwrap_or("?"), args))
        };
        let krok = ostatni_krok_z_wiersza(
            &json!(Option::<String>::None),
            &Value::String(
                json!([{"function": {"name": "read_file", "arguments": "{\"path\": \"out/a.md\"}"}}]).to_string(),
            ),
            &json!(10.5),
            &mut etykieta,
        )
        .unwrap()
        .unwrap();
        assert_eq!(krok["verb"], "czyta");
        let tekst = ostatni_krok_z_wiersza(
            &json!("  tekst   z  sesji "),
            &json!(Option::<String>::None),
            &json!(11.5),
            &mut etykieta,
        )
        .unwrap()
        .unwrap();
        assert_eq!(tekst["tekst"], "tekst z sesji");
        let blad = ostatni_krok_z_wiersza::<Blad>(&json!(""), &json!("[5]"), &json!(1.0), &mut etykieta).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakAtrybutu,
                ..
            }
        ));
        let blad = ostatni_krok_z_wiersza::<Blad>(&json!(""), &json!(5), &json!(1.0), &mut etykieta).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));
    }

    #[test]
    fn czekanie_jest_przerywalne() {
        let mut licznik = 0;
        let wynik = sql_z_ponowieniem(
            || -> rusqlite::Result<()> { Err(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(5), None)) },
            &mut || -> io::Result<()> {
                licznik += 1;
                Err(io::Error::from(io::ErrorKind::Interrupted))
            },
        );
        assert!(wynik.is_err());
        assert!(licznik > 0);
    }
}
