//! Karty pracy w wątku (docs/HQ.md „Rozmowy”, „Karty pracy”): stan przekazań Jarva na żywo z tablicy kanbana
//! i z sesji pracowników. Czysty Rust (SQLite przez rusqlite tylko do odczytu); testy: tests/test_karty.py.
use crate::hq_omp_sesje::Przerwanie;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{float_json, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::sqlite::otworz_ro;
use jarvo_fundament::system;
use rusqlite::types::{Type, ValueRef};
use rusqlite::{Connection, ErrorCode, Row, ToSql};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};
type Etykieta<'a, E> = &'a mut dyn FnMut(&Value, Option<&Value>) -> Result<Map<String, Value>, E>;
type Sql<T> = Result<rusqlite::Result<T>, Blad>;
pub(crate) const NAJWIECEJ: usize = 40;
pub(crate) const OKNO_SESJI: f64 = 120.0;
pub(crate) const KROKI_PRZEBIEGU: usize = 80;
pub(crate) const PODSUMOWANIE_MAKS: usize = 1600;
pub(crate) const NOTATKA_MAKS: usize = 400;
const SQL_SESJI: &str = "SELECT id, title, started_at FROM sessions WHERE source = 'kanban' AND started_at >= ? AND started_at <= ? ORDER BY started_at";
const SQL_KROKU: &str = "SELECT content, tool_calls, timestamp FROM messages WHERE session_id = ? AND role = 'assistant' ORDER BY id DESC LIMIT 1";
const SQL_TYTUL: &str = "SELECT title FROM tasks WHERE id = ?";
const ISTOTNE: [&str; 9] = [
    "block_loop_detected",
    "review_requested",
    "changes_requested",
    "completed",
    "blocked",
    "gave_up",
    "unblocked",
    "crashed",
    "timed_out",
];
pub(crate) fn json(raw: &str) -> Map<String, Value> {
    if raw.is_empty() {
        return Map::new();
    }
    match jarvo_fundament::json::loads(raw) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}
pub(crate) fn przytnij(tekst: &str, n: i64) -> String {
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
pub(crate) fn pliki<'a>(metadane: impl IntoIterator<Item = &'a Map<String, Value>>) -> Result<Vec<String>, Blad> {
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
pub(crate) fn etap(
    status: &str,
    assignee: &str,
    wykonawca: &str,
    rec: Option<&str>,
    ost: Option<&str>,
    ukonczona: bool,
    wynik: Option<&str>,
) -> &'static str {
    let zmiana = ost == Some("changes_requested");
    match status {
        "done" => "gotowe",
        // Archiwum zawiera też zadania odłożone przed ukończeniem. Tak samo rozróżnia je Oś floty.
        "archived" if ukonczona => "gotowe",
        "archived"
            if matches!(
                wynik,
                Some("crashed" | "timed_out" | "spawn_failed" | "gave_up" | "failed")
            ) =>
        {
            "porzucona"
        }
        "archived" => "przerwana",
        "failed" => "porzucona",
        "review" => "do_oceny",
        "blocked" if ost == Some("gave_up") => "porzucona",
        "blocked" => "zablokowana",
        "triage" if ost == Some("block_loop_detected") => "zablokowana",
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
pub(crate) struct Baza {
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
pub(crate) fn polacz(path: &Path, p: Przerwanie<'_>) -> Result<Option<Baza>, Blad> {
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
    id: i64,
    created_at: Value,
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
fn uruch_z(row: &Row<'_>) -> rusqlite::Result<Uruch> {
    Ok(Uruch {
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
    })
}
fn zdarzenie_z(row: &Row<'_>) -> rusqlite::Result<Zdarzenie> {
    Ok(Zdarzenie {
        id: row.get("id")?,
        created_at: wartosc_sql(row, "created_at")?,
        kind: row.get("kind")?,
        payload: row.get("payload")?,
    })
}
fn zapytanie_in(kolumny: &str, tabela: &str, ile: usize) -> String {
    let znaki = vec!["?"; ile].join(",");
    format!("SELECT {kolumny} FROM {tabela} WHERE task_id IN ({znaki}) ORDER BY id")
}
type Grupy<T> = HashMap<String, Vec<rusqlite::Result<T>>>;
fn grupa_wierszy<T>(
    conn: &Connection,
    sql: &str,
    par: &[&dyn ToSql],
    mapuj: fn(&Row<'_>) -> rusqlite::Result<T>,
    p: Przerwanie<'_>,
) -> Sql<Grupy<T>> {
    sql_z_ponowieniem(
        || {
            let mut stmt = conn.prepare(sql)?;
            let mut rows = stmt.query(par)?;
            let mut grupy: Grupy<T> = HashMap::new();
            while let Some(row) = rows.next()? {
                let task_id: String = row.get("task_id")?;
                let wartosc = sprawdz_teksty(row).and_then(|()| mapuj(row));
                grupy.entry(task_id).or_default().push(wartosc);
            }
            Ok(grupy)
        },
        p,
    )
}
fn odczytaj_grupe<T>(grupa: Vec<rusqlite::Result<T>>) -> rusqlite::Result<Vec<T>> {
    grupa.into_iter().collect()
}
fn zadania(conn: &Connection, ids: &[String], p: Przerwanie<'_>) -> Sql<Vec<Zadanie>> {
    let sql = format!("SELECT * FROM tasks WHERE id IN ({})", vec!["?"; ids.len()].join(","));
    let par: Vec<&dyn ToSql> = ids.iter().map(|s| s as &dyn ToSql).collect();
    wiersze!(conn, &sql, par.as_slice(), zadanie_z, p)
}
fn uruchomienia(conn: &Connection, ids: &[String], p: Przerwanie<'_>) -> Sql<Grupy<Uruch>> {
    let sql = zapytanie_in("*", "task_runs", ids.len());
    let par: Vec<&dyn ToSql> = ids.iter().map(|s| s as &dyn ToSql).collect();
    grupa_wierszy(conn, &sql, par.as_slice(), uruch_z, p)
}
fn zdarzenia(conn: &Connection, ids: &[String], p: Przerwanie<'_>) -> Sql<Grupy<Zdarzenie>> {
    let sql = zapytanie_in("id, task_id, kind, payload, created_at", "task_events", ids.len());
    let par: Vec<&dyn ToSql> = ids.iter().map(|s| s as &dyn ToSql).collect();
    grupa_wierszy(conn, &sql, par.as_slice(), zdarzenie_z, p)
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
pub(crate) fn sesja_przebiegu(db: &Path, start: &Value, tytul: &str, p: Przerwanie<'_>) -> Result<Sesja, Blad> {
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
pub(crate) fn ostatni_krok_z_wiersza<E: From<Blad>>(
    content: Option<&str>,
    tool_calls: Option<&str>,
    timestamp: &Value,
    etykieta: Etykieta<'_, E>,
) -> Result<Option<Value>, E> {
    let wywolania: Vec<Value> = tool_calls
        .filter(|s| !s.is_empty())
        .and_then(|s| jarvo_fundament::json::loads(s).ok())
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
pub(crate) fn ostatni_krok<E: From<Blad>>(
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
        let runs = match odczytaj_grupe(wszystkie_uruchomienia.remove(&tid).unwrap_or_default()) {
            Ok(v) => v,
            Err(_) => return Ok(out),
        };
        let zdarzenia = match odczytaj_grupe(wszystkie_zdarzenia.remove(&tid).unwrap_or_default()) {
            Ok(v) => v,
            Err(_) => return Ok(out),
        };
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
        let mut blokada = None;
        for z in &zdarzenia {
            let p = z.payload.as_deref().map(json).unwrap_or_default();
            if z.kind.as_deref() == Some("heartbeat")
                && let Some(n) = prawdziwe(&p, "note")
            {
                notatka = tekst_pythona(n);
            }
            if matches!(z.kind.as_deref(), Some("blocked" | "block_loop_detected" | "gave_up")) {
                blokada = Some((z, p));
            }
        }
        let ukonczona = prawdziwa(&t.completed_at);
        let przerwane_archiwum = status == "archived" && !ukonczona;
        let etap_karty = etap(
            &status,
            &assignee,
            &wykonawca,
            recenzent,
            ostatnie,
            ukonczona,
            runs.last().and_then(|r| r.outcome.as_deref()),
        );
        // Techniczna notatka o zamknięciu uruchomienia nie jest wynikiem pracy.
        let podsumowanie = if przerwane_archiwum {
            ""
        } else {
            ostatni_summary(&prace).unwrap_or("")
        };
        let ocena = ostatni_summary(&sedzia).unwrap_or("");
        let lista_plikow = pliki(runs.iter().rev().map(|r| &r.metadata)).map_err(E::from)?;
        let notatka_out = albo_out!((zrodla.utajnij)(&przytnij(&notatka, NOTATKA_MAKS as i64)));
        let podsumowanie_out = albo_out!((zrodla.utajnij)(&przytnij(podsumowanie, PODSUMOWANIE_MAKS as i64)));
        let mut ocena_out = Value::String(String::new());
        if etap_karty == "gotowe" {
            ocena_out = albo_out!((zrodla.utajnij)(&przytnij(ocena, NOTATKA_MAKS as i64)));
        }
        let mut pytanie = None;
        let mut czeka_od = None;
        let mut powod = String::new();
        if przerwane_archiwum {
            powod = "Zadanie przeniesiono do archiwum przed ukończeniem.".to_owned();
        } else if matches!(etap_karty, "zablokowana" | "porzucona")
            && let Some((z, dane)) = blokada
            && sql_albo_out!(sql_z_ponowieniem(
                || crate::hq_budzenia::aktualne_zdarzenie(conn, &tid, z.id),
                p
            ))
        {
            czeka_od = Some(&z.created_at);
            if dane.get("kind").and_then(Value::as_str) == Some("needs_input") {
                let d = sql_albo_out!(sql_z_ponowieniem(|| crate::hq_hq_core::pytanie_karty(conn, &tid), p));
                if let Some(d) = d.filter(|d| d["pytanie"] == z.id) {
                    pytanie = Some(z.id);
                    powod = d["reason"].as_str().unwrap_or_default().to_owned();
                }
            }
            if pytanie.is_none() {
                powod = ["reason", "summary", "error"]
                    .iter()
                    .find_map(|k| prawdziwe(&dane, k))
                    .map(tekst_pythona)
                    .unwrap_or_default();
                powod = przytnij(&powod, NOTATKA_MAKS as i64);
            }
        }
        let powod_out = albo_out!((zrodla.utajnij)(&powod));
        let agent = [assignee.as_str(), wykonawca.as_str()][usize::from(!wykonawca.is_empty())];
        let koniec = if etap_karty == "gotowe" {
            &t.completed_at
        } else if przerwane_archiwum {
            runs.last().map_or(&Value::Null, |r| &r.ended_at)
        } else {
            &Value::Null
        };
        let Value::Object(mut karta) = serde_json::json!({
            "task_id": &tid, "tytul": &tytul, "agent": agent, "przypisany": &assignee,
            "etap": etap_karty, "od": &t.started_at, "koniec": koniec, "ostatnio": &t.last_heartbeat_at,
            "notatka": notatka_out, "podsumowanie": podsumowanie_out, "ocena": ocena_out,
            "pliki": lista_plikow, "proby": prace.len(), "powod": powod_out, "teraz": Value::Null,
        }) else {
            unreachable!()
        };
        if przerwane_archiwum {
            karta.insert(
                "powod_en".to_owned(),
                Value::from("The task was archived before it was finished."),
            );
        }
        if let Some(od) = czeka_od {
            let sekundy: f64 = runs
                .iter()
                .filter_map(|r| Some((r.ended_at.as_f64()? - r.started_at.as_f64()?).max(0.0)))
                .sum();
            karta.insert("czeka_od".to_owned(), od.clone());
            karta.insert("czas_pracy".to_owned(), Value::from(sekundy));
        }
        if let Some(id) = pytanie {
            karta.insert("pytanie".to_owned(), Value::from(id));
        }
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
        let runs = odczytaj_grupe(mapa.remove(tid).unwrap_or_default()).unwrap_or_default();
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
    use std::io;
    use std::path::{Path, PathBuf};

    use rusqlite::params;
    use serde_json::{Map, Value, json};

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    const T0: i64 = 1_792_975_800;
    const LEADY: &str = "[Z-1] 10 firm";

    fn pole<'a>(v: &'a Value, k: &str) -> &'a Value {
        v.as_object()
            .and_then(|m| m.get(k))
            .unwrap_or_else(|| panic!("brak klucza {k} w {v}"))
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
            Some(Value::String(s)) => jarvo_fundament::json::loads(s).ok(),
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
        assert!(float_json(&json("{\"a\": NaN}")["a"]).unwrap().is_nan());
    }

    #[test]
    fn stan_kart_grupuje_uruchomienia_i_zdarzenia_po_karcie() {
        let tk = Katalog::nowy();
        let db = tk.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, assignee TEXT, status TEXT NOT NULL,
                created_at INTEGER, started_at INTEGER, completed_at INTEGER, last_heartbeat_at INTEGER,
                current_run_id INTEGER, result TEXT);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, status TEXT, started_at INTEGER,
                ended_at INTEGER, outcome TEXT, summary TEXT, metadata TEXT);
            CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, run_id INTEGER, kind TEXT,
                payload TEXT, created_at INTEGER);",
        )
        .unwrap();
        for (id, tytul, assignee, status) in [
            ("t_aaaa", "A", "w", "running"),
            ("t_bbbb", "B", "b", "blocked"),
            ("t_cccc", "C", "c", "ready"),
        ] {
            conn.execute(
                "INSERT INTO tasks VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)",
                params![
                    id,
                    tytul,
                    assignee,
                    status,
                    T0,
                    T0,
                    None::<i64>,
                    None::<i64>,
                    None::<i64>
                ],
            )
            .unwrap();
        }
        for (id, task_id, profile, summary) in [
            (1, "t_aaaa", "w", "A-pierwszy"),
            (2, "t_bbbb", "b", "B-jeden"),
            (3, "t_aaaa", "w", "A-drugi"),
        ] {
            conn.execute(
                "INSERT INTO task_runs VALUES (?, ?, ?, 'running', ?, NULL, NULL, ?, NULL)",
                params![id, task_id, profile, T0, summary],
            )
            .unwrap();
        }
        for (id, task_id, kind, payload) in [
            (1, "t_aaaa", "heartbeat", json!({"note": "A1"}).to_string()),
            (2, "t_bbbb", "blocked", json!({"reason": "B-powod"}).to_string()),
            (3, "t_aaaa", "heartbeat", json!({"note": "A2"}).to_string()),
            (4, "t_bbbb", "heartbeat", json!({"note": "B-notatka"}).to_string()),
        ] {
            conn.execute(
                "INSERT INTO task_events VALUES (?, ?, NULL, ?, ?, ?)",
                params![id, task_id, kind, payload, T0 + id],
            )
            .unwrap();
        }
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
        let ids = vec![
            "t_aaaa".to_owned(),
            "t_bbbb".to_owned(),
            "t_cccc".to_owned(),
            "t_dddd".to_owned(),
        ];
        let wynik = stan_kart::<Blad>(&db, &ids, &mut zrodla, &mut || Ok(())).unwrap();
        assert_eq!(
            wynik.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["t_aaaa", "t_bbbb", "t_cccc"]
        );
        let a = wynik.get("t_aaaa").unwrap();
        assert_eq!(pole(a, "proby"), &json!(2));
        assert_eq!(pole(a, "podsumowanie"), &json!("A-drugi"));
        assert_eq!(pole(a, "notatka"), &json!("A2"));
        assert_eq!(pole(a, "powod"), &json!(""));
        let b = wynik.get("t_bbbb").unwrap();
        assert_eq!(pole(b, "proby"), &json!(1));
        assert_eq!(pole(b, "podsumowanie"), &json!("B-jeden"));
        assert_eq!(pole(b, "notatka"), &json!("B-notatka"));
        assert_eq!(pole(b, "powod"), &json!("B-powod"));
        let c = wynik.get("t_cccc").unwrap();
        assert_eq!(pole(c, "etap"), &json!("czeka"));
        assert_eq!(pole(c, "proby"), &json!(0));
        assert_eq!(pole(c, "podsumowanie"), &json!(""));
        assert_eq!(pole(c, "notatka"), &json!(""));
        assert_eq!(pole(c, "powod"), &json!(""));
        assert_eq!(pole(c, "pliki"), &json!([]));
        assert_eq!(pole(c, "teraz"), &Value::Null);
    }

    #[test]
    fn archiwum_rozroznia_wynik_przerwanie_i_blad_w_obu_jezykach() {
        let tk = Katalog::nowy();
        let db = tk.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, assignee TEXT, status TEXT, started_at INTEGER,
                completed_at INTEGER, last_heartbeat_at INTEGER, current_run_id INTEGER);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, started_at INTEGER,
                ended_at INTEGER, outcome TEXT, summary TEXT, metadata TEXT);
            CREATE TABLE task_events (id INTEGER PRIMARY KEY, task_id TEXT, kind TEXT, payload TEXT, created_at INTEGER);
            INSERT INTO tasks VALUES ('t_aaaa','A','web','archived',10,NULL,19,NULL),
                                     ('t_bbbb','B','web','archived',10,21,19,NULL),
                                     ('t_cccc','C','web','archived',10,NULL,19,NULL);
            INSERT INTO task_runs VALUES (1,'t_aaaa','web',10,20,'cancelled','task archived with run still active',NULL),
                                         (2,'t_bbbb','web',10,21,'completed','Raport gotowy',NULL),
                                         (3,'t_cccc','web',10,18,'crashed','worker exited',NULL);
            INSERT INTO task_events VALUES (1,'t_aaaa','blocked','{\"reason\":\"Stara blokada\"}',12);",
        )
        .unwrap();
        let mut zrodla = StanZrodla {
            recenzent: None,
            state_db: &mut |_| Ok(None),
            etykieta: &mut |_, _| Ok(Map::new()),
            utajnij: &mut |t| Ok(json!(t)),
        };
        let ids = ["t_aaaa", "t_bbbb", "t_cccc"].map(str::to_owned);
        let karty = stan_kart::<Blad>(&db, &ids, &mut zrodla, &mut || Ok(())).unwrap();
        assert_eq!(karty["t_aaaa"]["etap"], "przerwana");
        assert_eq!(karty["t_aaaa"]["koniec"], 20);
        assert!(karty["t_aaaa"].get("czeka_od").is_none());
        assert_eq!(karty["t_bbbb"]["etap"], "gotowe");
        assert_eq!(karty["t_bbbb"]["podsumowanie"], "Raport gotowy");
        assert_eq!(karty["t_cccc"]["etap"], "porzucona");
        for id in ["t_aaaa", "t_cccc"] {
            assert_eq!(karty[id]["podsumowanie"], "");
            assert_eq!(
                karty[id]["powod"],
                "Zadanie przeniesiono do archiwum przed ukończeniem."
            );
            assert_eq!(karty[id]["powod_en"], "The task was archived before it was finished.");
        }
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
        let db = tk.sciezka().join("state.db");
        sesje_db(
            &db,
            &[
                ("s-stara", LEADY, (T0 - 4000) as f64, vec![]),
                ("s-inny", "inny", (T0 + 15) as f64, vec![]),
                ("s-lowca", LEADY, (T0 + 20) as f64, vec![]),
            ],
        );
        let (sesja, baza) = sesja_przebiegu(&db, &json!(T0 + 10), LEADY, &mut || Ok(())).unwrap();
        assert_eq!(sesja.as_deref(), Some("s-lowca"));
        assert!(baza.is_some());
        let (sesja, _) = sesja_przebiegu(&db, &json!(T0 + 10), "inny tytuł", &mut || Ok(())).unwrap();
        assert_eq!(sesja.as_deref(), Some("s-inny"));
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
        let db = tk.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, assignee TEXT, status TEXT NOT NULL,
                created_at INTEGER, started_at INTEGER, completed_at INTEGER, last_heartbeat_at INTEGER,
                current_run_id INTEGER, result TEXT);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, status TEXT, started_at INTEGER,
                ended_at INTEGER, outcome TEXT, summary TEXT, metadata TEXT);
            CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, run_id INTEGER, kind TEXT,
                payload TEXT, created_at INTEGER);",
        )
        .unwrap();
        for (id, status) in [("t_00000aaa", "blocked"), ("t_00000bbb", "ready")] {
            conn.execute(
                "INSERT INTO tasks VALUES (?, ?, 'jarvo', ?, ?, NULL, NULL, NULL, NULL, NULL)",
                params![id, id, status, T0],
            )
            .unwrap();
        }
        drop(conn);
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
    fn blad_danych_pozniejszego_zadania_zachowuje_prefiks() {
        let tk = Katalog::nowy();
        let db = tk.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, assignee TEXT, status TEXT NOT NULL,
                created_at INTEGER, started_at INTEGER, completed_at INTEGER, last_heartbeat_at INTEGER,
                current_run_id INTEGER, result TEXT);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, status TEXT, started_at INTEGER,
                ended_at INTEGER, outcome TEXT, summary TEXT, metadata TEXT);
            CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, run_id INTEGER, kind TEXT,
                payload TEXT, created_at INTEGER);",
        )
        .unwrap();
        for (id, status) in [
            ("t_00000aaa", "blocked"),
            ("t_00000bbb", "ready"),
            ("t_00000ccc", "ready"),
        ] {
            conn.execute(
                "INSERT INTO tasks VALUES (?, ?, 'jarvo', ?, ?, NULL, NULL, NULL, NULL, NULL)",
                params![id, id, status, T0],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO task_runs VALUES (1, 't_00000aaa', 'jarvo', 'running', ?, NULL, NULL, 'ok', NULL)",
            params![T0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (task_id, run_id, kind, payload, created_at) VALUES ('t_00000bbb', NULL, 'heartbeat', CAST(x'80' AS TEXT), 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (2, 't_00000ccc', 'jarvo', 'running', ?, NULL, NULL, 'ok', CAST(x'80' AS TEXT))",
            params![T0],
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
        let przez_zdarzenie = stan_kart::<Blad>(
            &db,
            &["t_00000aaa".to_owned(), "t_00000bbb".to_owned()],
            &mut zrodla,
            &mut || Ok(()),
        )
        .unwrap();
        assert_eq!(
            przez_zdarzenie.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["t_00000aaa"]
        );
        let przez_uruchomienie = stan_kart::<Blad>(
            &db,
            &["t_00000aaa".to_owned(), "t_00000ccc".to_owned()],
            &mut zrodla,
            &mut || Ok(()),
        )
        .unwrap();
        assert_eq!(
            przez_uruchomienie.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["t_00000aaa"]
        );
    }

    #[test]
    fn przebieg_nie_lapie_bledu_callbacku() {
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
        let mut state_db = |_: &str| -> Result<Option<PathBuf>, BladSqlite> { Err(BladSqlite) };
        let mut wiadomosci = |_: &Path, _: &str| -> Result<Value, BladSqlite> { Ok(Value::Array(Vec::new())) };
        let mut aktywnosc = |_: &Value| -> Result<Value, BladSqlite> { Ok(Value::Array(Vec::new())) };
        let mut utajnij = |t: &str| -> Result<Value, BladSqlite> { Ok(json!(t)) };
        let mut zrodla = PrzebiegZrodla {
            recenzent: None,
            state_db: &mut state_db,
            wiadomosci: &mut wiadomosci,
            aktywnosc: &mut aktywnosc,
            utajnij: &mut utajnij,
        };
        assert!(matches!(
            przebieg::<BladSqlite>(&db, "t_abcd", &mut zrodla, &mut || Ok(())),
            Err(BladSqlite)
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
