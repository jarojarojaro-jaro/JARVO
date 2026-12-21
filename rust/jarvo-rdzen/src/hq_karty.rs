//! Karty pracy w wątku (docs/HQ.md „Rozmowy”, „Karty pracy”): stan przekazań Jarva na żywo z tablicy kanbana
//! i z sesji pracowników. Czysty Rust (SQLite przez rusqlite tylko do odczytu); testy: tests/test_karty.py.
use crate::blad::{Blad, Rodzaj};
use crate::fundament::json::{float_json, prawdziwa, tekst_pythona, typ_pythona};
use crate::fundament::sqlite::otworz_ro;
use crate::system;
use rusqlite::types::{Type, ValueRef};
use rusqlite::{Connection, ErrorCode, Row, ToSql};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};
type Przerwanie<'a> = &'a mut dyn FnMut() -> io::Result<()>;
type Etykieta<'a, E> = &'a mut dyn FnMut(&Value, Option<&Value>) -> Result<Map<String, Value>, E>;
type Sql<T> = Result<rusqlite::Result<T>, Blad>;
pub const WZOR_ID: &str = r"^t_[0-9a-f]{4,32}$";
pub const NAJWIECEJ: usize = 40;
pub const OKNO_SESJI: f64 = 120.0;
pub const KROKI_PRZEBIEGU: usize = 80;
pub const PODSUMOWANIE_MAKS: usize = 1600;
pub const NOTATKA_MAKS: usize = 400;
const SQL_SESJI: &str = "SELECT id, title, started_at FROM sessions WHERE source = 'kanban' AND started_at >= ? AND started_at <= ? ORDER BY started_at";
const SQL_KROKU: &str = "SELECT content, tool_calls, timestamp FROM messages WHERE session_id = ? AND role = 'assistant' ORDER BY id DESC LIMIT 1";
const SQL_TYTUL: &str = "SELECT title FROM tasks WHERE id = ?";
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
pub fn json(raw: &str) -> Map<String, Value> {
    if raw.is_empty() {
        return Map::new();
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}
pub fn przytnij(tekst: &str, n: i64) -> String {
    let mut t = system::py_split(tekst).collect::<Vec<_>>().join(" ");
    if n > NOTATKA_MAKS as i64 {
        t = system::py_strip(tekst).to_owned();
    }
    let znaki: Vec<char> = t.chars().collect();
    if znaki.len() as i64 <= n {
        return t;
    }
    let mut stop = n - 1;
    if stop < 0 {
        stop += znaki.len() as i64;
    }
    let end = if stop <= 0 { 0 } else { (stop as usize).min(znaki.len()) };
    let przed: String = znaki[..end].iter().collect();
    format!("{}…", przed.trim_end_matches(system::py_isspace))
}
pub fn poprawne_id<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in ids {
        let t = system::py_strip(i);
        let ok = t.strip_prefix("t_").is_some_and(|r| {
            (4..=32).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        });
        if ok && !out.iter().any(|x| x == t) {
            out.push(t.to_owned());
        }
    }
    out.truncate(NAJWIECEJ);
    out
}
fn dodaj_plik(out: &mut Vec<String>, p: &str) {
    let s = system::py_strip(p);
    if s.is_empty() || s.ends_with('/') || s.ends_with('\\') || out.iter().any(|x| x == s) || Path::new(s).is_dir() {
        return;
    }
    out.push(s.to_owned());
}
fn artefakty(m: &Map<String, Value>) -> Option<&Value> {
    m.get("artifacts").filter(|v| prawdziwa(v))
}
fn nieiterowalne(v: &Value) -> Blad {
    let tekst = format!("'{}' object is not iterable", typ_pythona(v));
    Blad::komunikat(Rodzaj::ZlyTyp, tekst)
}
pub fn pliki<'a>(metadane: impl IntoIterator<Item = &'a Map<String, Value>>) -> Result<Vec<String>, Blad> {
    let mut out: Vec<String> = Vec::new();
    for artefakty in metadane.into_iter().filter_map(artefakty) {
        match artefakty {
            Value::Array(lista) => {
                for s in lista.iter().filter_map(Value::as_str) {
                    dodaj_plik(&mut out, s);
                }
            }
            Value::String(s) => s.chars().for_each(|c| {
                let mut b = [0u8; 4];
                dodaj_plik(&mut out, c.encode_utf8(&mut b));
            }),
            Value::Object(mapa) => mapa.keys().for_each(|k| dodaj_plik(&mut out, k)),
            inne => return Err(nieiterowalne(inne)),
        }
    }
    Ok(out.into_iter().take(12).collect())
}
pub fn etap(status: &str, assignee: &str, wykonawca: &str, rec: Option<&str>, ost: Option<&str>) -> &'static str {
    let zmiana = ost == Some("changes_requested");
    match status {
        "done" | "archived" => "gotowe",
        "review" => "do_oceny",
        "blocked" if ost == Some("gave_up") => "porzucona",
        "blocked" => "zablokowana",
        "running" if rec.is_some_and(|r| !r.is_empty() && assignee == r && wykonawca != r) => "ocena",
        "running" if zmiana => "poprawki",
        "running" => "pracuje",
        _ if zmiana => "poprawki",
        _ => "czeka",
    }
}
pub trait BladKarty: From<Blad> {
    fn jest_sqlite(&self) -> bool {
        false
    }
}
impl BladKarty for Blad {}
pub struct Baza {
    conn: Connection,
}
impl fmt::Debug for Baza {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Baza").finish()
    }
}
#[allow(missing_debug_implementations)]
pub struct StanZrodla<'a, E> {
    pub recenzent: Option<&'a str>,
    pub state_db: &'a mut dyn FnMut(&str) -> Result<Option<PathBuf>, E>,
    pub etykieta: Etykieta<'a, E>,
    pub utajnij: &'a mut dyn FnMut(&str) -> Result<Value, E>,
}
#[allow(missing_debug_implementations)]
pub struct PrzebiegZrodla<'a, E> {
    pub recenzent: Option<&'a str>,
    pub state_db: &'a mut dyn FnMut(&str) -> Result<Option<PathBuf>, E>,
    pub wiadomosci: &'a mut dyn FnMut(&Path, &str) -> Result<Value, E>,
    pub aktywnosc: &'a mut dyn FnMut(&Value) -> Result<Value, E>,
    pub utajnij: &'a mut dyn FnMut(&str) -> Result<Value, E>,
}
fn wywolaj<T, E: BladKarty>(wynik: Result<T, E>) -> Result<Option<T>, E> {
    match wynik {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.jest_sqlite() => Ok(None),
        Err(e) => Err(e),
    }
}
fn jest_zajete(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}
fn sql_z_ponowieniem<T>(mut operacja: impl FnMut() -> rusqlite::Result<T>, p: Przerwanie<'_>) -> Sql<T> {
    let poczatek = Instant::now();
    let limit = Duration::from_secs(2);
    loop {
        match operacja() {
            Ok(v) => return Ok(Ok(v)),
            Err(e) if jest_zajete(&e) && poczatek.elapsed() < limit => {
                p().map_err(Blad::bez_sciezki)?;
                let pozostalo = limit.saturating_sub(poczatek.elapsed());
                thread::sleep(Duration::from_millis(10).min(pozostalo));
                p().map_err(Blad::bez_sciezki)?;
            }
            Err(e) => return Ok(Err(e)),
        }
    }
}
pub fn polacz(path: &Path, p: Przerwanie<'_>) -> Result<Option<Baza>, Blad> {
    if !path.is_file() {
        return Ok(None);
    }
    let wynik = sql_z_ponowieniem(|| otworz_ro(path, Duration::ZERO), p)?;
    Ok(wynik.ok().map(|conn| Baza { conn }))
}
fn tekst_utf8(b: &[u8], i: usize) -> rusqlite::Result<String> {
    std::str::from_utf8(b)
        .map(str::to_owned)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(i, Type::Text, Box::new(e)))
}
fn sprawdz_teksty(row: &Row<'_>) -> rusqlite::Result<()> {
    (0..row.as_ref().column_count()).try_for_each(|i| match row.get_ref(i)? {
        ValueRef::Text(b) => tekst_utf8(b, i).map(|_| ()),
        _ => Ok(()),
    })
}
fn wartosc_sql(row: &Row<'_>, k: &str) -> rusqlite::Result<Value> {
    Ok(match row.get_ref(k)? {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(b) => Value::String(tekst_utf8(b, 0)?),
        ValueRef::Blob(b) => Value::Array(b.iter().map(|x| Value::from(*x)).collect()),
    })
}
macro_rules! wiersze {
    ($conn:expr, $sql:expr, $par:expr, $mapuj:expr, $p:expr) => {
        sql_z_ponowieniem(
            || {
                let mut stmt = $conn.prepare($sql)?;
                let mut rows = stmt.query($par)?;
                let mut wynik = Vec::new();
                while let Some(row) = rows.next()? {
                    sprawdz_teksty(row)?;
                    wynik.push($mapuj(row)?);
                }
                Ok(wynik)
            },
            $p,
        )
    };
}
struct Zadanie {
    id: String,
    tytul: Option<String>,
    assignee: Option<String>,
    status: Option<String>,
    started_at: Value,
    completed_at: Value,
    last_heartbeat_at: Value,
    current_run_id: Option<i64>,
}
struct Uruch {
    id: i64,
    profile: Option<String>,
    started_at: Value,
    ended_at: Value,
    outcome: Option<String>,
    summary: Option<String>,
    metadata: Map<String, Value>,
}
struct Zdarzenie {
    kind: Option<String>,
    payload: Option<String>,
}
fn zadanie_z(row: &Row<'_>) -> rusqlite::Result<Zadanie> {
    Ok(Zadanie {
        id: row.get("id")?,
        tytul: row.get("title")?,
        assignee: row.get("assignee")?,
        status: row.get("status")?,
        started_at: wartosc_sql(row, "started_at")?,
        completed_at: wartosc_sql(row, "completed_at")?,
        last_heartbeat_at: wartosc_sql(row, "last_heartbeat_at")?,
        current_run_id: row.get("current_run_id")?,
    })
}
fn uruch_z(row: &Row<'_>) -> rusqlite::Result<(String, Uruch)> {
    let task_id = row.get("task_id")?;
    let uruch = Uruch {
        id: row.get("id")?,
        profile: row.get("profile")?,
        started_at: wartosc_sql(row, "started_at")?,
        ended_at: wartosc_sql(row, "ended_at")?,
        outcome: row.get("outcome")?,
        summary: row.get("summary")?,
        metadata: row
            .get::<_, Option<String>>("metadata")?
            .as_deref()
            .map(json)
            .unwrap_or_default(),
    };
    Ok((task_id, uruch))
}
fn zdarzenie_z(row: &Row<'_>) -> rusqlite::Result<(String, Zdarzenie)> {
    let task_id = row.get("task_id")?;
    let zdarzenie = Zdarzenie {
        kind: row.get("kind")?,
        payload: row.get("payload")?,
    };
    Ok((task_id, zdarzenie))
}
fn zapytanie_in(kolumny: &str, tabela: &str, ile: usize) -> String {
    let znaki = vec!["?"; ile].join(",");
    format!("SELECT {kolumny} FROM {tabela} WHERE task_id IN ({znaki}) ORDER BY id")
}
fn pogrupuj<T>(lista: Vec<(String, T)>) -> HashMap<String, Vec<T>> {
    let mut mapa: HashMap<String, Vec<T>> = HashMap::new();
    for (task_id, element) in lista {
        mapa.entry(task_id).or_default().push(element);
    }
    mapa
}
fn zadania(conn: &Connection, ids: &[String], p: Przerwanie<'_>) -> Sql<Vec<Zadanie>> {
    let sql = format!("SELECT * FROM tasks WHERE id IN ({})", vec!["?"; ids.len()].join(","));
    let par: Vec<&dyn ToSql> = ids.iter().map(|s| s as &dyn ToSql).collect();
    wiersze!(conn, &sql, par.as_slice(), zadanie_z, p)
}
fn uruchomienia(conn: &Connection, ids: &[String], p: Przerwanie<'_>) -> Sql<HashMap<String, Vec<Uruch>>> {
    let sql = zapytanie_in("*", "task_runs", ids.len());
    let par: Vec<&dyn ToSql> = ids.iter().map(|s| s as &dyn ToSql).collect();
    let rows = wiersze!(conn, &sql, par.as_slice(), uruch_z, p)?;
    Ok(rows.map(pogrupuj))
}
fn zdarzenia(conn: &Connection, ids: &[String], p: Przerwanie<'_>) -> Sql<HashMap<String, Vec<Zdarzenie>>> {
    let sql = zapytanie_in("task_id, kind, payload, run_id, created_at", "task_events", ids.len());
    let par: Vec<&dyn ToSql> = ids.iter().map(|s| s as &dyn ToSql).collect();
    let rows = wiersze!(conn, &sql, par.as_slice(), zdarzenie_z, p)?;
    Ok(rows.map(pogrupuj))
}
fn blad_atrybutu(v: &Value) -> Blad {
    let tekst = format!("'{}' object has no attribute 'get'", typ_pythona(v));
    Blad::komunikat(Rodzaj::BrakAtrybutu, tekst)
}
fn profil_wykonawcy(runs: &[Uruch], recenzent: Option<&str>) -> Option<String> {
    runs.iter().find_map(|r| {
        let p = r.profile.as_deref()?;
        (!p.is_empty() && Some(p) != recenzent).then(|| p.to_owned())
    })
}
fn wykonawca_z(runs: &[Uruch], recenzent: Option<&str>, assignee: &str) -> String {
    if let Some(w) = profil_wykonawcy(runs, recenzent) {
        return w;
    }
    runs.first()
        .and_then(|r| r.profile.as_deref())
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| assignee.to_owned())
}
fn ostatni_summary<'a>(runs: &[&'a Uruch]) -> Option<&'a str> {
    runs.iter()
        .rev()
        .find_map(|r| r.summary.as_deref().filter(|s| !s.is_empty()))
}
fn prawdziwe<'a>(p: &'a Map<String, Value>, klucz: &str) -> Option<&'a Value> {
    p.get(klucz).filter(|v| prawdziwa(v))
}
fn utajnij_mape<E: From<Blad>>(
    mapa: &Map<String, Value>,
    utajnij: &mut dyn FnMut(&str) -> Result<Value, E>,
) -> Result<Map<String, Value>, E> {
    let mut nowy = Map::new();
    for (k, v) in mapa {
        let v = match v {
            Value::String(s) => utajnij(s)?,
            inne => inne.clone(),
        };
        nowy.insert(k.clone(), v);
    }
    Ok(nowy)
}
type Sesja = (Option<String>, Option<Baza>);
fn sesja_z(row: &Row<'_>) -> rusqlite::Result<(String, Option<String>)> {
    Ok((row.get("id")?, row.get::<_, Option<String>>("title")?))
}
fn krok_z(row: &Row<'_>) -> rusqlite::Result<(Option<String>, Option<String>, Value)> {
    Ok((
        row.get::<_, Option<String>>("content")?,
        row.get::<_, Option<String>>("tool_calls")?,
        wartosc_sql(row, "timestamp")?,
    ))
}
fn tytul_z(row: &Row<'_>) -> rusqlite::Result<Option<String>> {
    row.get("title")
}
pub fn sesja_przebiegu(db: &Path, start: &Value, tytul: &str, p: Przerwanie<'_>) -> Result<Sesja, Blad> {
    let Some(baza) = polacz(db, p)? else {
        return Ok((None, None));
    };
    if !prawdziwa(start) {
        return Ok((None, Some(baza)));
    }
    let start = float_json(start)?;
    let par: [&dyn ToSql; 2] = [&(start - 5.0), &(start + OKNO_SESJI)];
    let rows = wiersze!(&baza.conn, SQL_SESJI, par.as_slice(), sesja_z, p)?.unwrap_or_default();
    let tytul_strip = system::py_strip(tytul);
    let wybrany = rows
        .iter()
        .find(|(_, t)| system::py_strip(t.as_deref().unwrap_or("")) == tytul_strip)
        .or_else(|| rows.first())
        .map(|(id, _)| id.clone());
    Ok((wybrany, Some(baza)))
}
pub fn ostatni_krok_z_wiersza<E: From<Blad>>(
    content: Option<&str>,
    tool_calls: Option<&str>,
    timestamp: &Value,
    etykieta: Etykieta<'_, E>,
) -> Result<Option<Value>, E> {
    let wywolania: Vec<Value> = tool_calls
        .filter(|s| !s.is_empty())
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .and_then(|v| match v {
            Value::Array(lista) => Some(lista),
            _ => None,
        })
        .unwrap_or_default();
    for tc in wywolania.iter().rev().filter(|tc| prawdziwa(tc)) {
        let mapa = tc.as_object().ok_or_else(|| blad_atrybutu(tc))?;
        let funkcja = match mapa.get("function") {
            Some(v) if prawdziwa(v) => v.as_object().ok_or_else(|| blad_atrybutu(v))?,
            _ => continue,
        };
        let Some(name) = funkcja.get("name").filter(|v| prawdziwa(v)) else {
            continue;
        };
        let e = etykieta(name, funkcja.get("arguments"))?;
        return Ok(Some(serde_json::json!({
            "ts": timestamp, "verb": e.get("verb"), "verb_en": e.get("verb_en"),
            "detail": e.get("detail").cloned().unwrap_or_else(|| Value::String(String::new())),
            "ikona": e.get("icon"),
        })));
    }
    let tekst = content.unwrap_or("");
    Ok((!system::py_strip(tekst).is_empty())
        .then(|| serde_json::json!({"ts": timestamp, "tekst": przytnij(tekst, 200)})))
}
pub fn ostatni_krok<E: From<Blad>>(
    baza: &Baza,
    sesja: &str,
    etykieta: Etykieta<'_, E>,
    p: Przerwanie<'_>,
) -> Result<Option<Value>, E> {
    let par: [&dyn ToSql; 1] = [&sesja];
    let rows = wiersze!(&baza.conn, SQL_KROKU, par.as_slice(), krok_z, p)
        .map_err(E::from)?
        .unwrap_or_default();
    let Some((content, tool_calls, timestamp)) = rows.into_iter().next() else {
        return Ok(None);
    };
    ostatni_krok_z_wiersza(content.as_deref(), tool_calls.as_deref(), &timestamp, etykieta)
}
pub fn stan_kart<E: BladKarty>(
    kanban_db: &Path,
    ids: &[String],
    zrodla: &mut StanZrodla<'_, E>,
    p: Przerwanie<'_>,
) -> Result<Map<String, Value>, E> {
    let ids = poprawne_id(ids.iter().map(String::as_str));
    let baza = if ids.is_empty() {
        None
    } else {
        polacz(kanban_db, p).map_err(E::from)?
    };
    let Some(baza) = baza else { return Ok(Map::new()) };
    let conn = &baza.conn;
    let mut out = Map::new();
    macro_rules! albo_out {
        ($e:expr) => {
            match wywolaj($e)? {
                Some(v) => v,
                None => return Ok(out),
            }
        };
    }
    macro_rules! sql_albo_out {
        ($e:expr) => {
            match $e {
                Ok(Ok(v)) => v,
                Ok(Err(_)) => return Ok(out),
                Err(e) => return Err(E::from(e)),
            }
        };
    }
    let lista_zadan = sql_albo_out!(zadania(conn, &ids, p));
    if lista_zadan.is_empty() {
        return Ok(out);
    }
    let mut wszystkie_uruchomienia = sql_albo_out!(uruchomienia(conn, &ids, p));
    let mut wszystkie_zdarzenia = sql_albo_out!(zdarzenia(conn, &ids, p));
    for t in lista_zadan {
        let tid = t.id.clone();
        let runs = wszystkie_uruchomienia.remove(&tid).unwrap_or_default();
        let zdarzenia = wszystkie_zdarzenia.remove(&tid).unwrap_or_default();
        let assignee = t.assignee.unwrap_or_default();
        let status = t.status.unwrap_or_default();
        let tytul = t.tytul.unwrap_or_default();
        let recenzent = zrodla.recenzent;
        let wykonawca = wykonawca_z(&runs, recenzent, &assignee);
        let w = wykonawca.as_str();
        let prace: Vec<&Uruch> = runs.iter().filter(|r| r.profile.as_deref() == Some(w)).collect();
        let sedzia: Vec<&Uruch> = match recenzent.filter(|r| !r.is_empty()) {
            Some(rec) => runs
                .iter()
                .filter(|r| r.profile.as_deref() == Some(rec) && w != rec)
                .collect(),
            None => Vec::new(),
        };
        let ostatnie = zdarzenia
            .iter()
            .rev()
            .find_map(|z| z.kind.as_deref().filter(|k| ISTOTNE.contains(k)));
        let mut notatka = String::new();
        let mut powod = String::new();
        for z in &zdarzenia {
            let p = z.payload.as_deref().map(json).unwrap_or_default();
            if z.kind.as_deref() == Some("heartbeat")
                && let Some(n) = prawdziwe(&p, "note")
            {
                notatka = tekst_pythona(n);
            }
            if matches!(z.kind.as_deref(), Some("blocked" | "changes_requested" | "gave_up"))
                && let Some(w) = prawdziwe(&p, "reason").or_else(|| prawdziwe(&p, "summary"))
            {
                powod = tekst_pythona(w);
            }
        }
        let podsumowanie = ostatni_summary(&prace).unwrap_or("");
        let ocena = ostatni_summary(&sedzia).unwrap_or("");
        let lista_plikow = pliki(runs.iter().rev().map(|r| &r.metadata)).map_err(E::from)?;
        let etap_karty = etap(&status, &assignee, &wykonawca, recenzent, ostatnie);
        let notatka_out = albo_out!((zrodla.utajnij)(&przytnij(&notatka, NOTATKA_MAKS as i64)));
        let podsumowanie_out = albo_out!((zrodla.utajnij)(&przytnij(podsumowanie, PODSUMOWANIE_MAKS as i64)));
        let mut ocena_out = Value::String(String::new());
        if etap_karty == "gotowe" {
            ocena_out = albo_out!((zrodla.utajnij)(&przytnij(ocena, NOTATKA_MAKS as i64)));
        }
        let powod_out = albo_out!((zrodla.utajnij)(&przytnij(&powod, NOTATKA_MAKS as i64)));
        let agent = [assignee.as_str(), wykonawca.as_str()][usize::from(!wykonawca.is_empty())];
        let koniec = if etap_karty == "gotowe" {
            t.completed_at.clone()
        } else {
            Value::Null
        };
        let Value::Object(mut karta) = serde_json::json!({
            "task_id": &tid, "tytul": &tytul, "agent": agent, "przypisany": &assignee,
            "etap": etap_karty, "od": &t.started_at, "koniec": koniec, "ostatnio": &t.last_heartbeat_at,
            "notatka": notatka_out, "podsumowanie": podsumowanie_out, "ocena": ocena_out,
            "pliki": lista_plikow, "proby": prace.len(), "powod": powod_out, "teraz": Value::Null,
        }) else {
            unreachable!()
        };
        if status == "running" && !runs.is_empty() {
            let biezacy = runs
                .iter()
                .find(|r| Some(r.id) == t.current_run_id)
                .or_else(|| runs.last())
                .expect("runs niepuste");
            let profil = biezacy
                .profile
                .clone()
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| assignee.clone());
            if let Some(sciezka) = albo_out!((zrodla.state_db)(&profil)) {
                let (sesja, sconn) = sesja_przebiegu(&sciezka, &biezacy.started_at, &tytul, p).map_err(E::from)?;
                if let Some(sesja) = sesja.filter(|s| !s.is_empty())
                    && let Some(sconn) = sconn.as_ref()
                {
                    let krok = albo_out!(ostatni_krok(sconn, &sesja, zrodla.etykieta, p));
                    if let Some(Value::Object(krok)) = krok
                        && !krok.is_empty()
                    {
                        let nowy = albo_out!(utajnij_mape(&krok, zrodla.utajnij));
                        karta.insert("teraz".to_owned(), Value::Object(nowy));
                    }
                }
            }
        }
        out.insert(tid, Value::Object(karta));
    }
    Ok(out)
}
pub fn przebieg<E: From<Blad>>(
    kanban_db: &Path,
    tid: &str,
    zrodla: &mut PrzebiegZrodla<'_, E>,
    p: Przerwanie<'_>,
) -> Result<Vec<Value>, E> {
    if poprawne_id([tid]).is_empty() {
        return Ok(Vec::new());
    }
    let Some(baza) = polacz(kanban_db, p).map_err(E::from)? else {
        return Ok(Vec::new());
    };
    let par: [&dyn ToSql; 1] = [&tid];
    let (tytul, runs) = {
        let rows = wiersze!(&baza.conn, SQL_TYTUL, par.as_slice(), tytul_z, p)
            .map_err(E::from)?
            .unwrap_or_default();
        let Some(tytul) = rows.into_iter().next() else {
            return Ok(Vec::new());
        };
        let ids = [tid.to_owned()];
        let mut mapa = uruchomienia(&baza.conn, &ids, p).map_err(E::from)?.unwrap_or_default();
        let runs = mapa.remove(tid).unwrap_or_default();
        (tytul.unwrap_or_default(), runs)
    };
    drop(baza);
    let recenzent = zrodla.recenzent;
    let wykonawca = profil_wykonawcy(&runs, recenzent);
    let mut out: Vec<Value> = Vec::new();
    for r in &runs {
        let sciezka = match r.profile.as_deref().filter(|p| !p.is_empty()) {
            Some(profil) => (zrodla.state_db)(profil)?,
            None => None,
        };
        let mut kroki: Vec<Value> = Vec::new();
        if let Some(sciezka) = sciezka {
            let (sesja, sconn) = sesja_przebiegu(&sciezka, &r.started_at, &tytul, p).map_err(E::from)?;
            drop(sconn);
            if let Some(sesja) = sesja.filter(|s| !s.is_empty()) {
                let wiadomosci = (zrodla.wiadomosci)(&sciezka, &sesja)?;
                let aktywnosc = (zrodla.aktywnosc)(&wiadomosci)?;
                let lista = aktywnosc.as_array().cloned().ok_or_else(|| nieiterowalne(&aktywnosc))?;
                for k in lista {
                    let mapa = k.as_object().ok_or_else(|| blad_atrybutu(&k))?;
                    if mapa.get("kind").and_then(Value::as_str) == Some("brief") {
                        continue;
                    }
                    let nowy = utajnij_mape(mapa, zrodla.utajnij)?;
                    kroki.push(Value::Object(nowy));
                }
            }
        }
        let ocena = recenzent.filter(|r| !r.is_empty()).is_some_and(|rec| {
            r.profile.as_deref() == Some(rec) && wykonawca.as_deref().is_some_and(|w| !w.is_empty() && w != rec)
        });
        let rola = if ocena { "ocena" } else { "praca" };
        out.push(serde_json::json!({
            "profil": &r.profile, "rola": rola, "od": &r.started_at, "koniec": &r.ended_at,
            "wynik": &r.outcome, "kroki": kroki,
        }));
    }
    let mut zostalo = KROKI_PRZEBIEGU;
    for wpis in out.iter_mut().rev() {
        let Some(mapa) = wpis.as_object_mut() else {
            continue;
        };
        let Some(kroki) = mapa.get_mut("kroki").and_then(Value::as_array_mut) else {
            continue;
        };
        if kroki.len() > zostalo {
            kroki.drain(..kroki.len() - zostalo);
        }
        zostalo = zostalo.saturating_sub(kroki.len());
    }
    Ok(out)
}
#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};

    use rusqlite::params;
    use serde_json::{Map, Value, json};

    use super::*;
    use crate::testowe::Katalog;

    const T0: i64 = 1_792_975_800;
    const AUDYT: &str = "[Z-1] Szybki audyt strony";
    const KONK: &str = "[Z-1] 3 konkurentów";
    const LEADY: &str = "[Z-1] 10 firm";

    fn pole<'a>(v: &'a Value, k: &str) -> &'a Value {
        v.as_object()
            .and_then(|m| m.get(k))
            .unwrap_or_else(|| panic!("brak klucza {k} w {v}"))
    }

    fn tekst(v: &Value) -> &str {
        v.as_str().unwrap_or_else(|| panic!("nie tekst: {v}"))
    }

    fn wywolanie(nazwa: &str, args: Value, cid: &str) -> Value {
        json!({"id": cid, "type": "function", "function": {"name": nazwa, "arguments": args.to_string()}})
    }

    fn etykieta_test(nazwa: &Value, args: Option<&Value>) -> Map<String, Value> {
        let nazwa = nazwa.as_str().unwrap_or("?");
        let (verb, verb_en, icon) = match nazwa {
            "read_file" => ("czyta", "reading", "file"),
            "skill_view" => ("czyta skill", "reading skill", "book"),
            "terminal" => ("terminal", "terminal", "terminal"),
            "web_search" => ("szuka", "searching", "search"),
            _ => (nazwa, nazwa, "tool"),
        };
        let mut mapa = Map::new();
        mapa.insert("verb".into(), json!(verb));
        mapa.insert("verb_en".into(), json!(verb_en));
        let mut detail = String::new();
        let mapa_args = match args {
            Some(Value::String(s)) => serde_json::from_str::<Value>(s).ok(),
            Some(v) => Some(v.clone()),
            None => None,
        };
        if let Some(Value::Object(m)) = mapa_args {
            for klucz in ["path", "command", "query", "name"] {
                if let Some(Value::String(v)) = m.get(klucz) {
                    detail = v.clone();
                    break;
                }
            }
        }
        mapa.insert("detail".into(), json!(detail));
        mapa.insert("icon".into(), json!(icon));
        mapa
    }

    fn kanban_swiat(tk: &Katalog) -> PathBuf {
        let db = tk.sciezka().join("kanban.db");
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
        let zadania = [
            (
                "t_e4911a62",
                AUDYT,
                "jarvo",
                "running",
                T0,
                Some(T0 + 10),
                None,
                Some(T0 + 200),
                Some(20),
                Option::<String>::None,
            ),
            (
                "t_2d67cf6c",
                KONK,
                "jarvo",
                "done",
                T0,
                Some(T0 + 10),
                Some(T0 + 500),
                Some(T0 + 480),
                None,
                None,
            ),
            (
                "t_06f3c3fc",
                LEADY,
                "jarvo-lowca",
                "running",
                T0,
                Some(T0 + 10),
                None,
                Some(T0 + 900),
                Some(19),
                None,
            ),
            (
                "t_00000aaa",
                "[Z-1] Grafiki",
                "jarvo-studio",
                "blocked",
                T0,
                None,
                None,
                None,
                None,
                None,
            ),
            (
                "t_00000bbb",
                "[Z-1] Stopka",
                "jarvo-web",
                "ready",
                T0,
                None,
                None,
                None,
                None,
                None,
            ),
        ];
        for z in zadania {
            conn.execute(
                "INSERT INTO tasks VALUES (?,?,?,?,?,?,?,?,?,?)",
                params![z.0, z.1, z.2, z.3, z.4, z.5, z.6, z.7, z.8, z.9],
            )
            .unwrap();
        }
        let uruchomienia = [
            (
                17,
                "t_e4911a62",
                "jarvo-web",
                "review",
                T0 + 10,
                Some(T0 + 180),
                Some("review_requested"),
                Some("Audyt gotowy: 5 problemów."),
                Some(json!({"artifacts": ["D:/Jarvo/dane/jarvo/missions/Z-1/audyt/out/audyt.md"]}).to_string()),
            ),
            (20, "t_e4911a62", "jarvo", "running", T0 + 190, None, None, None, None),
            (
                18,
                "t_2d67cf6c",
                "jarvo-sherlock",
                "review",
                T0 + 10,
                Some(T0 + 300),
                Some("review_requested"),
                Some("3 konkurentów ze źródłami."),
                Some(json!({"artifacts": ["D:/x/konkurencja.md"]}).to_string()),
            ),
            (
                21,
                "t_2d67cf6c",
                "jarvo",
                "done",
                T0 + 310,
                Some(T0 + 500),
                Some("completed"),
                Some("Recenzja: zatwierdzam, 3 źródła sprawdzone."),
                None,
            ),
            (
                19,
                "t_06f3c3fc",
                "jarvo-lowca",
                "running",
                T0 + 10,
                None,
                None,
                None,
                None,
            ),
        ];
        for z in uruchomienia {
            conn.execute(
                "INSERT INTO task_runs VALUES (?,?,?,?,?,?,?,?,?)",
                params![z.0, z.1, z.2, z.3, z.4, z.5, z.6, z.7, z.8],
            )
            .unwrap();
        }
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
                let tool_calls = m.get("tool_calls").map(|v| v.to_string());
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

    fn stan_swiat(tk: &Katalog) -> PathBuf {
        let profile = tk.sciezka().join("profiles");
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

    fn state_db_z(profile: PathBuf) -> impl FnMut(&str) -> Result<Option<PathBuf>, Blad> {
        move |profil: &str| {
            let p = profile.join(profil).join("state.db");
            Ok(p.is_file().then_some(p))
        }
    }

    fn wiadomosci_test(sciezka: &Path, sesja: &str) -> Result<Value, Blad> {
        let conn = Connection::open(sciezka).unwrap();
        let mut stmt = conn
            .prepare("SELECT role, content, tool_calls, tool_call_id, tool_name, timestamp, display_kind FROM messages WHERE session_id = ? ORDER BY id")
            .unwrap();
        let wiersze = stmt
            .query_map(params![sesja], |row| {
                Ok(json!({
                    "role": row.get::<_, Option<String>>("role")?,
                    "content": row.get::<_, Option<String>>("content")?,
                    "tool_calls": row.get::<_, Option<String>>("tool_calls")?,
                    "tool_call_id": row.get::<_, Option<String>>("tool_call_id")?,
                    "tool_name": row.get::<_, Option<String>>("tool_name")?,
                    "timestamp": wartosc_sql(row, "timestamp")?,
                    "display_kind": row.get::<_, Option<String>>("display_kind")?,
                }))
            })
            .unwrap();
        Ok(Value::Array(wiersze.map(Result::unwrap).collect()))
    }

    fn aktywnosc_test(wiadomosci: &Value) -> Result<Value, Blad> {
        let mut items: Vec<Value> = Vec::new();
        let mut pending: HashMap<String, usize> = HashMap::new();
        for m in wiadomosci.as_array().into_iter().flatten() {
            let Some(mapa) = m.as_object() else { continue };
            let rola = mapa.get("role").and_then(Value::as_str).unwrap_or("");
            let ts = mapa.get("timestamp").cloned().unwrap_or(Value::Null);
            if rola == "assistant" {
                if let Some(content) = mapa
                    .get("content")
                    .and_then(Value::as_str)
                    .filter(|s| !system::py_strip(s).is_empty())
                {
                    items.push(json!({"ts": ts.clone(), "kind": "say", "text": system::py_strip(content)}));
                }
                let calls = match mapa.get("tool_calls") {
                    Some(Value::String(s)) => serde_json::from_str::<Value>(s).ok(),
                    Some(v) => Some(v.clone()),
                    None => None,
                };
                if let Some(Value::Array(calls)) = calls {
                    for c in calls {
                        let Some(cmapa) = c.as_object() else { continue };
                        let Some(fn_map) = cmapa.get("function").and_then(Value::as_object) else {
                            continue;
                        };
                        let nazwa = fn_map.get("name").and_then(Value::as_str).unwrap_or("?");
                        let args = fn_map.get("arguments");
                        let mut item = Value::Object(etykieta_test(&Value::String(nazwa.to_owned()), args));
                        let obj = item.as_object_mut().unwrap();
                        obj.insert("ts".into(), ts.clone());
                        obj.insert("kind".into(), json!("tool"));
                        obj.insert("status".into(), json!("running"));
                        let idx = items.len();
                        items.push(item);
                        if let Some(Value::String(id)) = cmapa.get("id") {
                            pending.insert(id.clone(), idx);
                        }
                    }
                }
            } else if rola == "tool"
                && let Some(Value::String(id)) = mapa.get("tool_call_id")
                && let Some(&idx) = pending.get(id)
                && let Some(obj) = items[idx].as_object_mut()
            {
                obj.insert("status".into(), json!("done"));
                obj.insert("result".into(), json!("{}"));
            }
        }
        Ok(Value::Array(items))
    }

    fn stan_swiat_test(tk: &Katalog, utajnij: &mut dyn FnMut(&str) -> Result<Value, Blad>) -> Map<String, Value> {
        let db = kanban_swiat(tk);
        let profile = stan_swiat(tk);
        let mut state_db = state_db_z(profile);
        let mut etykieta =
            |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, Blad> { Ok(etykieta_test(name, args)) };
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
        let mut zrodla = StanZrodla {
            recenzent: Some("jarvo"),
            state_db: &mut state_db,
            etykieta: &mut etykieta,
            utajnij,
        };
        stan_kart::<Blad>(&db, &ids, &mut zrodla, &mut || Ok(())).unwrap()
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
        assert_eq!(etap("running", "jarvo", "jarvo-web", None, None), "pracuje");
    }

    #[test]
    fn pliki_wyniku_bez_katalogow() {
        let tk = Katalog::nowy();
        let katalog = tk.sciezka().join("fonts");
        fs::create_dir(&katalog).unwrap();
        let obraz = tk.sciezka().join("post.png");
        let meta = json!({"artifacts": [obraz.to_string_lossy(), format!("{}/", tk.sciezka().join("fonts-spec").display()), katalog.to_string_lossy(), obraz.to_string_lossy()]});
        assert_eq!(
            pliki(&[meta.as_object().unwrap().clone()]).unwrap(),
            vec![obraz.to_string_lossy().into_owned()]
        );
        let puste = json!({"artifacts": null});
        assert!(pliki(&[puste.as_object().unwrap().clone()]).unwrap().is_empty());
        let zle = json!({"artifacts": 5});
        assert!(matches!(
            pliki(&[zle.as_object().unwrap().clone()]),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            })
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
        let mapa = json("{\"b\": 1, \"a\": [1, 2]}");
        assert_eq!(mapa.get("b"), Some(&json!(1)));
        assert_eq!(mapa.get("a"), Some(&json!([1, 2])));
        assert_eq!(mapa.keys().collect::<Vec<_>>(), vec!["b", "a"]);
        assert!(json("[]").is_empty());
        assert!(json("zle").is_empty());
        assert!(json("").is_empty());
        assert!(json("{\"a\": NaN}").is_empty());
    }

    #[test]
    fn polacz_brak_i_istniejaca() {
        let tk = Katalog::nowy();
        let brak = tk.sciezka().join("nie-ma.db");
        assert!(polacz(&brak, &mut || Ok(())).unwrap().is_none());
        let db = tk.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE tasks (id TEXT);").unwrap();
        drop(conn);
        assert!(polacz(&db, &mut || Ok(())).unwrap().is_some());
    }

    #[test]
    fn stan_kart_pierwszej_sesji() {
        let tk = Katalog::nowy();
        let mut utajnij = |t: &str| -> Result<Value, Blad> { Ok(json!(t)) };
        let wynik = stan_swiat_test(&tk, &mut utajnij);
        assert_eq!(wynik.len(), 5);
        for id in ["t_e4911a62", "t_2d67cf6c", "t_06f3c3fc", "t_00000aaa", "t_00000bbb"] {
            assert!(wynik.contains_key(id));
        }
        let audyt = wynik.get("t_e4911a62").unwrap();
        assert_eq!(pole(audyt, "agent"), &json!("jarvo-web"));
        assert_eq!(pole(audyt, "przypisany"), &json!("jarvo"));
        assert_eq!(pole(audyt, "etap"), &json!("ocena"));
        assert_eq!(pole(audyt, "podsumowanie"), &json!("Audyt gotowy: 5 problemów."));
        assert_eq!(pole(audyt, "proby"), &json!(1));
        assert_eq!(pole(audyt, "koniec"), &Value::Null);
        assert_eq!(
            pole(audyt, "pliki"),
            &json!(["D:/Jarvo/dane/jarvo/missions/Z-1/audyt/out/audyt.md"])
        );
        assert_eq!(pole(audyt, "ocena"), &json!(""));
        assert_eq!(pole(pole(audyt, "teraz"), "verb"), &json!("czyta"));
        assert_eq!(pole(pole(audyt, "teraz"), "detail"), &json!("out/audyt.md"));
        let konk = wynik.get("t_2d67cf6c").unwrap();
        assert_eq!(pole(konk, "etap"), &json!("gotowe"));
        assert_eq!(pole(konk, "agent"), &json!("jarvo-sherlock"));
        assert_eq!(pole(konk, "koniec"), &json!(T0 + 500));
        assert_eq!(pole(konk, "podsumowanie"), &json!("3 konkurentów ze źródłami."));
        assert!(tekst(pole(konk, "ocena")).starts_with("Recenzja: zatwierdzam"));
        assert_eq!(pole(konk, "teraz"), &Value::Null);
        assert_eq!(pole(konk, "pliki"), &json!(["D:/x/konkurencja.md"]));
        let leady = wynik.get("t_06f3c3fc").unwrap();
        assert_eq!(pole(leady, "etap"), &json!("pracuje"));
        assert_eq!(
            pole(leady, "notatka"),
            &json!("Rozumiem zlecenie: 10 firm z sygnałem zakupu.")
        );
        assert_eq!(pole(pole(leady, "teraz"), "verb"), &json!("terminal"));
        assert!(tekst(pole(pole(leady, "teraz"), "detail")).contains("przetargi.py bzp"));
        assert_eq!(pole(leady, "ostatnio"), &json!(T0 + 900));
        assert_eq!(pole(wynik.get("t_00000aaa").unwrap(), "etap"), &json!("zablokowana"));
        assert_eq!(
            pole(wynik.get("t_00000aaa").unwrap(), "powod"),
            &json!("Potrzebne logo w SVG")
        );
        assert_eq!(pole(wynik.get("t_00000bbb").unwrap(), "etap"), &json!("czeka"));
        assert_eq!(pole(wynik.get("t_00000bbb").unwrap(), "agent"), &json!("jarvo-web"));
    }

    #[test]
    fn stan_kart_utajnia_i_brak_tablicy() {
        let tk = Katalog::nowy();
        let mut utajnij = |t: &str| -> Result<Value, Blad> { Ok(json!(t.replace("10 firm", "[ukryte]"))) };
        let wynik = stan_swiat_test(&tk, &mut utajnij);
        assert_eq!(
            pole(wynik.get("t_06f3c3fc").unwrap(), "notatka"),
            &json!("Rozumiem zlecenie: [ukryte] z sygnałem zakupu.")
        );
        let db = kanban_brak(&tk);
        let mut state_db = |_: &str| -> Result<Option<PathBuf>, Blad> { Ok(None) };
        let mut etykieta = |_: &Value, _: Option<&Value>| -> Result<Map<String, Value>, Blad> { Ok(Map::new()) };
        let mut utajnij = |t: &str| -> Result<Value, Blad> { Ok(json!(t)) };
        let mut zrodla = StanZrodla {
            recenzent: Some("jarvo"),
            state_db: &mut state_db,
            etykieta: &mut etykieta,
            utajnij: &mut utajnij,
        };
        assert!(
            stan_kart::<Blad>(&db, &["t_e4911a62".to_owned()], &mut zrodla, &mut || Ok(()))
                .unwrap()
                .is_empty()
        );
    }

    fn kanban_brak(tk: &Katalog) -> PathBuf {
        tk.sciezka().join("nie-ma.db")
    }

    #[test]
    fn karta_zamknieta_przez_wykonawce_bez_oceny() {
        let tk = Katalog::nowy();
        let db = tk.sciezka().join("kanban.db");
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
        let mut utajnij = |t: &str| -> Result<Value, Blad> { Ok(json!(t)) };
        let mut zrodla = StanZrodla {
            recenzent: Some("jarvo"),
            state_db: &mut state_db,
            etykieta: &mut etykieta,
            utajnij: &mut utajnij,
        };
        let wynik = stan_kart::<Blad>(&db, &["t_beef1234".to_owned()], &mut zrodla, &mut || Ok(())).unwrap();
        let karta = wynik.get("t_beef1234").unwrap();
        assert_eq!(pole(karta, "agent"), &json!("jarvo-web"));
        assert_eq!(pole(karta, "etap"), &json!("gotowe"));
        assert_eq!(pole(karta, "koniec"), &json!(T0 + 250));
        assert_eq!(
            pole(karta, "podsumowanie"),
            &json!("Strona gotowa, Lighthouse mobile 96.")
        );
        assert_eq!(pole(karta, "ocena"), &json!(""));
        assert_eq!(pole(karta, "pliki"), &json!(["out/index.html"]));
        assert_eq!(pole(karta, "proby"), &json!(1));
        let mut state_db = |_: &str| -> Result<Option<PathBuf>, Blad> { Ok(None) };
        let mut wiadomosci = |_: &Path, _: &str| -> Result<Value, Blad> { Ok(Value::Array(Vec::new())) };
        let mut aktywnosc = |_: &Value| -> Result<Value, Blad> { Ok(Value::Array(Vec::new())) };
        let mut utajnij = |t: &str| -> Result<Value, Blad> { Ok(json!(t)) };
        let mut zrodla = PrzebiegZrodla {
            recenzent: Some("jarvo"),
            state_db: &mut state_db,
            wiadomosci: &mut wiadomosci,
            aktywnosc: &mut aktywnosc,
            utajnij: &mut utajnij,
        };
        let p = przebieg::<Blad>(&db, "t_beef1234", &mut zrodla, &mut || Ok(())).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(pole(&p[0], "profil"), &json!("jarvo-web"));
        assert_eq!(pole(&p[0], "rola"), &json!("praca"));
        assert_eq!(pole(&p[0], "wynik"), &json!("completed"));
    }

    #[test]
    fn przebieg_karty_wykonawca_i_sedzia() {
        let tk = Katalog::nowy();
        let db = kanban_swiat(&tk);
        let profile = stan_swiat(&tk);
        let mut state_db = state_db_z(profile.clone());
        let mut wiadomosci = |sciezka: &Path, sesja: &str| -> Result<Value, Blad> { wiadomosci_test(sciezka, sesja) };
        let mut aktywnosc = |lista: &Value| -> Result<Value, Blad> { aktywnosc_test(lista) };
        let mut utajnij = |t: &str| -> Result<Value, Blad> { Ok(json!(t)) };
        let p = {
            let mut zrodla = PrzebiegZrodla {
                recenzent: Some("jarvo"),
                state_db: &mut state_db,
                wiadomosci: &mut wiadomosci,
                aktywnosc: &mut aktywnosc,
                utajnij: &mut utajnij,
            };
            przebieg::<Blad>(&db, "t_e4911a62", &mut zrodla, &mut || Ok(())).unwrap()
        };
        assert_eq!(p.len(), 2);
        assert_eq!(pole(&p[0], "profil"), &json!("jarvo-web"));
        assert_eq!(pole(&p[0], "rola"), &json!("praca"));
        assert_eq!(pole(&p[0], "kroki"), &json!([]));
        assert_eq!(pole(&p[1], "profil"), &json!("jarvo"));
        assert_eq!(pole(&p[1], "rola"), &json!("ocena"));
        let kroki = pole(&p[1], "kroki").as_array().unwrap();
        assert_eq!(kroki.len(), 2);
        assert_eq!(pole(&kroki[0], "kind"), &json!("say"));
        assert_eq!(pole(&kroki[1], "verb"), &json!("czyta"));
        let mut state_db = state_db_z(profile);
        let mut wiadomosci = |sciezka: &Path, sesja: &str| -> Result<Value, Blad> { wiadomosci_test(sciezka, sesja) };
        let mut aktywnosc = |lista: &Value| -> Result<Value, Blad> { aktywnosc_test(lista) };
        let mut utajnij = |t: &str| -> Result<Value, Blad> { Ok(json!(t)) };
        let p = {
            let mut zrodla = PrzebiegZrodla {
                recenzent: Some("jarvo"),
                state_db: &mut state_db,
                wiadomosci: &mut wiadomosci,
                aktywnosc: &mut aktywnosc,
                utajnij: &mut utajnij,
            };
            przebieg::<Blad>(&db, "t_06f3c3fc", &mut zrodla, &mut || Ok(())).unwrap()
        };
        let kroki = pole(&p[0], "kroki").as_array().unwrap();
        assert_eq!(kroki.len(), 3);
        assert_eq!(pole(&kroki[0], "verb"), &json!("czyta skill"));
        assert_eq!(pole(&kroki[1], "kind"), &json!("say"));
        assert_eq!(pole(&kroki[2], "verb"), &json!("terminal"));
        assert_eq!(pole(&kroki[0], "status"), &json!("done"));
        assert_eq!(pole(&kroki[2], "status"), &json!("running"));
        let mut state_db = |_: &str| -> Result<Option<PathBuf>, Blad> { Ok(None) };
        let mut wiadomosci = |_: &Path, _: &str| -> Result<Value, Blad> { Ok(Value::Array(Vec::new())) };
        let mut aktywnosc = |_: &Value| -> Result<Value, Blad> { Ok(Value::Array(Vec::new())) };
        let mut utajnij = |t: &str| -> Result<Value, Blad> { Ok(json!(t)) };
        let mut zrodla = PrzebiegZrodla {
            recenzent: Some("jarvo"),
            state_db: &mut state_db,
            wiadomosci: &mut wiadomosci,
            aktywnosc: &mut aktywnosc,
            utajnij: &mut utajnij,
        };
        assert!(
            przebieg::<Blad>(&db, "zle", &mut zrodla, &mut || Ok(()))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn przebieg_limituje_kroki_do_najnowszych() {
        let tk = Katalog::nowy();
        let db = tk.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, status TEXT, started_at INTEGER,
                ended_at INTEGER, outcome TEXT, summary TEXT, metadata TEXT);",
        )
        .unwrap();
        conn.execute("INSERT INTO tasks VALUES ('t_abcd', 'Tytuł')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (1, 't_abcd', 'jarvo-web', 'done', 10, 20, 'completed', 'ok', NULL)",
            [],
        )
        .unwrap();
        drop(conn);
        let state = tk.sciezka().join("state.db");
        sesje_db(
            &state,
            &[("s1", "Tytuł", 15.0, vec![json!({"role": "assistant", "content": "x"})])],
        );
        let mut state_db =
            move |profil: &str| -> Result<Option<PathBuf>, Blad> { Ok((profil == "jarvo-web").then(|| state.clone())) };
        let mut wiadomosci =
            |_: &Path, _: &str| -> Result<Value, Blad> { Ok(Value::Array(vec![json!({"role": "assistant"})])) };
        let mut aktywnosc = |_: &Value| -> Result<Value, Blad> {
            Ok(Value::Array(
                (0..100)
                    .map(|i| json!({"kind": "say", "text": format!("krok {i}")}))
                    .collect(),
            ))
        };
        let mut utajnij = |t: &str| -> Result<Value, Blad> { Ok(json!(t)) };
        let mut zrodla = PrzebiegZrodla {
            recenzent: Some("jarvo"),
            state_db: &mut state_db,
            wiadomosci: &mut wiadomosci,
            aktywnosc: &mut aktywnosc,
            utajnij: &mut utajnij,
        };
        let p = przebieg::<Blad>(&db, "t_abcd", &mut zrodla, &mut || Ok(())).unwrap();
        let kroki = pole(&p[0], "kroki").as_array().unwrap();
        assert_eq!(kroki.len(), KROKI_PRZEBIEGU);
        assert_eq!(pole(&kroki[0], "text"), &json!("krok 20"));
        assert_eq!(pole(&kroki[79], "text"), &json!("krok 99"));
    }

    #[test]
    fn sesja_przebiegu_po_tytule_i_oknie() {
        let tk = Katalog::nowy();
        let profile = stan_swiat(&tk);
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
        let brak = sesja_przebiegu(&tk.sciezka().join("nie-ma.db"), &json!(T0), LEADY, &mut || Ok(())).unwrap();
        assert!(brak.0.is_none() && brak.1.is_none());
    }

    #[test]
    fn ostatni_krok_narzedzie_tekst_i_zly_json() {
        let tk = Katalog::nowy();
        let db = tk.sciezka().join("state.db");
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
        let mut etykieta =
            |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, Blad> { Ok(etykieta_test(name, args)) };
        let krok = ostatni_krok_helper(&baza, "s1", &mut etykieta);
        assert_eq!(pole(&krok, "verb"), &json!("czyta"));
        assert_eq!(pole(&krok, "detail"), &json!("out/a.md"));
        assert_eq!(pole(&krok, "ts"), &json!(12.5));
        let mut etykieta =
            |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, Blad> { Ok(etykieta_test(name, args)) };
        let wywolanie_json =
            json!([{"function": {"name": "read_file", "arguments": "{\"path\": \"out/a.md\"}"}}]).to_string();
        let krok = ostatni_krok_z_wiersza(None, Some(wywolanie_json.as_str()), &json!(10.5), &mut etykieta)
            .unwrap()
            .unwrap();
        assert_eq!(pole(&krok, "verb"), &json!("czyta"));
        let tekst = ostatni_krok_z_wiersza(Some("  tekst   z  sesji "), None, &json!(11.5), &mut etykieta)
            .unwrap()
            .unwrap();
        assert_eq!(pole(&tekst, "tekst"), &json!("tekst z sesji"));
        assert!(
            ostatni_krok_z_wiersza(Some("  "), None, &json!(1), &mut etykieta)
                .unwrap()
                .is_none()
        );
        let blad = ostatni_krok_z_wiersza::<Blad>(Some(""), Some("[5]"), &json!(1), &mut etykieta).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakAtrybutu,
                ..
            }
        ));
        let tekst = ostatni_krok_z_wiersza(Some("x"), Some("zly json"), &json!(1), &mut etykieta)
            .unwrap()
            .unwrap();
        assert_eq!(pole(&tekst, "tekst"), &json!("x"));
    }

    fn ostatni_krok_helper(baza: &Baza, sesja: &str, etykieta: Etykieta<'_, Blad>) -> Value {
        ostatni_krok::<Blad>(baza, sesja, etykieta, &mut || Ok(()))
            .unwrap()
            .unwrap()
    }

    #[test]
    fn sqlite_zly_utf8_jest_bledem_sqlite() {
        let tk = Katalog::nowy();
        let db = tk.sciezka().join("kanban.db");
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
            "INSERT INTO tasks VALUES ('t_aaaa', 'Tytuł', 'jarvo', 'done', 1, 2, 3, NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (task_id, run_id, kind, payload, created_at) VALUES ('t_aaaa', NULL, 'heartbeat', CAST(x'80' AS TEXT), 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES ('t_bbbb', CAST(x'80' AS TEXT), 'jarvo', 'done', 1, 2, 3, NULL)",
            [],
        )
        .unwrap();
        drop(conn);
        let mut state_db = |_: &str| -> Result<Option<PathBuf>, Blad> { Ok(None) };
        let mut etykieta = |_: &Value, _: Option<&Value>| -> Result<Map<String, Value>, Blad> { Ok(Map::new()) };
        let mut utajnij = |t: &str| -> Result<Value, Blad> { Ok(json!(t)) };
        let mut zrodla = StanZrodla {
            recenzent: Some("jarvo"),
            state_db: &mut state_db,
            etykieta: &mut etykieta,
            utajnij: &mut utajnij,
        };
        let wynik = stan_kart::<Blad>(&db, &["t_aaaa".to_owned()], &mut zrodla, &mut || Ok(())).unwrap();
        assert!(wynik.is_empty());
        let mut state_db = |_: &str| -> Result<Option<PathBuf>, Blad> { Ok(None) };
        let mut wiadomosci = |_: &Path, _: &str| -> Result<Value, Blad> { Ok(Value::Array(Vec::new())) };
        let mut aktywnosc = |_: &Value| -> Result<Value, Blad> { Ok(Value::Array(Vec::new())) };
        let mut utajnij = |t: &str| -> Result<Value, Blad> { Ok(json!(t)) };
        let mut zrodla = PrzebiegZrodla {
            recenzent: Some("jarvo"),
            state_db: &mut state_db,
            wiadomosci: &mut wiadomosci,
            aktywnosc: &mut aktywnosc,
            utajnij: &mut utajnij,
        };
        assert!(
            przebieg::<Blad>(&db, "t_bbbb", &mut zrodla, &mut || Ok(()))
                .unwrap()
                .is_empty()
        );
    }

    #[derive(Debug)]
    struct BladSqlite;
    impl From<Blad> for BladSqlite {
        fn from(_: Blad) -> Self {
            BladSqlite
        }
    }
    impl BladKarty for BladSqlite {
        fn jest_sqlite(&self) -> bool {
            true
        }
    }

    #[test]
    fn blad_sqlite_w_callbacku_zwraca_dotychczasowe() {
        let tk = Katalog::nowy();
        let db = kanban_swiat(&tk);
        let mut state_db = |_: &str| -> Result<Option<PathBuf>, BladSqlite> { Ok(None) };
        let mut etykieta = |_: &Value, _: Option<&Value>| -> Result<Map<String, Value>, BladSqlite> { Ok(Map::new()) };
        let mut licznik = 0;
        let mut utajnij = |_: &str| -> Result<Value, BladSqlite> {
            licznik += 1;
            if licznik > 3 { Err(BladSqlite) } else { Ok(json!("")) }
        };
        let ids = vec!["t_00000aaa".to_owned(), "t_00000bbb".to_owned()];
        let mut zrodla = StanZrodla {
            recenzent: Some("jarvo"),
            state_db: &mut state_db,
            etykieta: &mut etykieta,
            utajnij: &mut utajnij,
        };
        let wynik = stan_kart::<BladSqlite>(&db, &ids, &mut zrodla, &mut || Ok(())).unwrap();
        assert_eq!(wynik.len(), 1);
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
