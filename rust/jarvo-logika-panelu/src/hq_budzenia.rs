//! Wiersze budzenia kanbana w sesji członka wątku (docs/HQ.md „Rozmowy”): Hermes po zmianie karty utworzonej
//! w sesji api_server zaczyna turę wiadomością użytkownika według szablonu (`<hermes>/locales/en.yaml`):
//! `[kanban] Task {task_id} {status}.\nTitle: {title}\nAssignee: @{assignee}\nBoard: {board}`, czasem z `Result:`
//! albo `Review feedback:`. Raport rutyny: `[Cron delivery: <nazwa>]\n<tekst>`. Nieznany status zostaje po
//! angielsku z tonem `info`; oś pokazuje budzenie jako kartę systemową, a rutynę jako wiadomość agenta z nazwą rutyny.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, Error as SqliteError};
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::system;
use jarvo_fundament::wzor_py::wzor_py;
use jarvo_fundament::{sen_z_przerwaniem, sqlite};

pub(crate) const ZDARZENIA: [(&str, &str, &str, &str, &str); 8] = [
    ("completed", "completed", "zakończona", "completed", "ok"),
    (
        "gave_up",
        "gave up (retries exhausted)",
        "porzucona po próbach",
        "gave up after retries",
        "blad",
    ),
    (
        "crashed",
        "crashed (worker exited); dispatcher will retry",
        "pracownik padł, ponowi",
        "worker crashed, will retry",
        "ostrzezenie",
    ),
    (
        "timed_out",
        "timed out; dispatcher will retry",
        "przekroczony czas, ponowi",
        "timed out, will retry",
        "ostrzezenie",
    ),
    (
        "blocked",
        "blocked; needs attention",
        "zablokowana, wymaga uwagi",
        "blocked, needs attention",
        "ostrzezenie",
    ),
    (
        "review_requested",
        "handed off for review; the implementation is done",
        "oddana do oceny",
        "handed off for review",
        "info",
    ),
    (
        "changes_requested",
        "review requested changes (BLOCK); implementation is not approved",
        "ocena: do poprawy",
        "review: changes requested",
        "ostrzezenie",
    ),
    (
        "block_loop_detected",
        "routed to triage after repeated blocks; orchestration attention needed",
        "do rozpisania po blokadach",
        "routed to triage after blocks",
        "ostrzezenie",
    ),
];

pub(crate) const WZOR: &str = r"^\[kanban\] Task (\S+) (.+?)\.\nTitle: (.*)\nAssignee: @(\S+)\nBoard: (\S+)";
pub(crate) const RUTYNA: &str = r"^\[Cron delivery: ([^\]\n]{1,200})\]\n?";

static WZOR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?s){}", wzor_py(WZOR))).unwrap());
static RUTYNA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(RUTYNA).unwrap());

pub(crate) const STATUS_ZMIANA: (&str, (&str, &str), &str) =
    ("status changed", ("zmiana statusu", "info"), "status changed");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Budzenie {
    pub task_id: String,
    pub status: String,
    pub status_pl: String,
    pub status_en: String,
    pub ton: String,
    pub tytul: String,
    pub wykonawca: String,
    pub tablica: String,
    pub wynik: Option<String>,
    pub uwagi: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaportRutyny {
    pub nazwa: String,
    pub tekst: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ZdarzenieBudzenia {
    pub kind: String,
    pub payload: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudzenieKanbana {
    pub klucz: String,
    pub task_id: String,
    pub chat_id: String,
    pub agent: String,
    pub kursor: i64,
    pub tekst: String,
    pub zdarzenia: Vec<String>,
}

#[derive(Debug)]
pub enum BladBudzenia {
    Rdzen(Blad),
    Overflow(String),
}

impl From<SqliteError> for BladBudzenia {
    fn from(blad: SqliteError) -> Self {
        Self::Rdzen(blad.into())
    }
}

fn rdzen(rodzaj: Rodzaj, tekst: impl Into<String>) -> BladBudzenia {
    BladBudzenia::Rdzen(Blad::komunikat(rodzaj, tekst))
}

fn blad_io(e: io::Error) -> BladBudzenia {
    BladBudzenia::Rdzen(Blad::bez_sciezki(e))
}

fn overflow_int() -> BladBudzenia {
    BladBudzenia::Overflow("Python int too large to convert to SQLite INTEGER".to_owned())
}

fn opis_zdarzenia(kind: &str) -> Option<&'static str> {
    ZDARZENIA.iter().find(|(k, ..)| *k == kind).map(|(_, opis, ..)| *opis)
}

fn status_dane(status: &str) -> (&str, &'static str, &str) {
    if status == STATUS_ZMIANA.0 {
        let (pl, ton) = STATUS_ZMIANA.1;
        return (pl, ton, STATUS_ZMIANA.2);
    }
    match ZDARZENIA.iter().find(|(_, en_raw, ..)| *en_raw == status) {
        Some((_, _, pl, en, ton)) => (*pl, *ton, *en),
        None => (status, "info", status),
    }
}

fn znajdz_linie<'a>(tekst: &'a str, od: usize, prefiks: &str) -> Option<&'a str> {
    let mut pozycja = od;
    if pozycja > 0 && tekst.as_bytes().get(pozycja - 1) != Some(&b'\n') {
        pozycja += tekst[pozycja..].find('\n')? + 1;
    }
    loop {
        if tekst[pozycja..].starts_with(prefiks) {
            let reszta = &tekst[pozycja + prefiks.len()..];
            let koniec = reszta.find('\n').unwrap_or(reszta.len());
            return Some(&reszta[..koniec]);
        }
        pozycja += tekst[pozycja..].find('\n')? + 1;
    }
}

pub fn parsuj(tekst: &str) -> Option<Budzenie> {
    let m = WZOR_RE.captures(tekst)?;
    let grupa = |i: usize| m.get(i).map_or("", |g| g.as_str());
    let (task_id, status, tytul, wykonawca, tablica) = (grupa(1), grupa(2), grupa(3), grupa(4), grupa(5));
    let (status_pl, ton, status_en) = status_dane(status);
    let koniec = m.get(0)?.end();
    let wynik = znajdz_linie(tekst, koniec, "Result: ").map(|s| system::py_strip(s).to_owned());
    let uwagi = znajdz_linie(tekst, koniec, "Review feedback: ").map(|s| system::py_strip(s).to_owned());
    Some(Budzenie {
        task_id: task_id.to_owned(),
        status: status.to_owned(),
        status_pl: status_pl.to_owned(),
        status_en: status_en.to_owned(),
        ton: ton.to_owned(),
        tytul: system::py_strip(tytul).to_owned(),
        wykonawca: wykonawca.to_owned(),
        tablica: tablica.to_owned(),
        wynik,
        uwagi,
    })
}

pub fn rutyna(tekst: &str) -> Option<RaportRutyny> {
    let m = RUTYNA_RE.captures(tekst)?;
    let calosc = m.get(0)?;
    Some(RaportRutyny {
        nazwa: system::py_strip(m.get(1)?.as_str()).to_owned(),
        tekst: system::py_strip(&tekst[calosc.end()..]).to_owned(),
    })
}

fn czy_koniec_linii(znak: char) -> bool {
    matches!(
        znak,
        '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

fn przytnij(tekst: &str, limit: Option<i64>) -> String {
    let Some(limit) = limit else {
        return tekst.to_owned();
    };
    let dlugosc = tekst.chars().count() as i64;
    let brac = if limit >= 0 {
        limit.min(dlugosc)
    } else {
        dlugosc.saturating_add(limit).max(0)
    };
    tekst.chars().take(brac as usize).collect()
}

pub(crate) fn pierwsza_linia(tekst: &str, limit: Option<i64>) -> String {
    let obcieta = system::py_strip(tekst);
    if obcieta.is_empty() {
        return przytnij(tekst, limit);
    }
    let pierwsza = match obcieta.char_indices().find(|&(_, znak)| czy_koniec_linii(znak)) {
        Some((pozycja, _)) => &obcieta[..pozycja],
        None => obcieta,
    };
    przytnij(pierwsza, limit)
}

pub(crate) fn formatuj_budzenie(
    task_id: &str,
    zdarzenia: &[ZdarzenieBudzenia],
    title: &str,
    assignee: &str,
    board: &str,
    task_result: &str,
) -> String {
    let mut rodzaje: HashSet<&str> = HashSet::new();
    for z in zdarzenia {
        if opis_zdarzenia(&z.kind).is_some() {
            rodzaje.insert(z.kind.as_str());
        }
    }
    let mut opisy = Vec::new();
    for (kind, opis, ..) in ZDARZENIA {
        if rodzaje.contains(kind) {
            opisy.push(opis);
        }
    }
    let status = if opisy.is_empty() {
        "status changed".to_owned()
    } else {
        opisy.join("; ")
    };

    let mut wynik = String::new();
    let mut uwagi = String::new();
    for zdarzenie in zdarzenia {
        match zdarzenie.kind.as_str() {
            "completed" | "review_requested" => {
                if let Some(podsumowanie) = zdarzenie.payload.get("summary").filter(|v| prawdziwa(v)) {
                    wynik = pierwsza_linia(&tekst_pythona(podsumowanie), Some(200));
                } else if zdarzenie.kind == "completed" && !task_result.is_empty() {
                    wynik = pierwsza_linia(task_result, Some(160));
                }
            }
            "changes_requested" => {
                if let Some(powod) = zdarzenie.payload.get("reason").filter(|v| prawdziwa(v)) {
                    let powod = tekst_pythona(powod);
                    let slowa: Vec<&str> = system::py_split(&powod).collect();
                    uwagi = przytnij(&slowa.join(" "), Some(160));
                }
            }
            _ => {}
        }
    }

    let tytul_baza = system::py_strip(if title.is_empty() { task_id } else { title });
    let tytul = przytnij(if tytul_baza.is_empty() { task_id } else { tytul_baza }, Some(120));
    let wykonawca = system::py_strip(assignee);
    let wykonawca = if wykonawca.is_empty() { "unassigned" } else { wykonawca };
    let board_tekst = if board.is_empty() { "default" } else { board };

    let mut linie = vec![
        format!("[kanban] Task {task_id} {status}."),
        format!("Title: {tytul}"),
        format!("Assignee: @{wykonawca}"),
        format!("Board: {board_tekst}"),
    ];
    if !wynik.is_empty() {
        linie.push(format!("Result: {wynik}"));
    }
    if !uwagi.is_empty() {
        linie.push(format!("Review feedback: {uwagi}"));
    }
    linie.push(String::new());
    linie.push("Check the result or decide the next step.".to_owned());
    linie.join("\n")
}

fn jest_zajety(blad: &BladBudzenia) -> bool {
    matches!(
        blad,
        BladBudzenia::Rdzen(Blad::Komunikat {
            rodzaj: Rodzaj::SqliteZajety,
            ..
        })
    )
}

fn opoznienie_busy(numer: usize) -> u64 {
    const OPOZNIENIA: [u64; 13] = [0, 1, 2, 5, 10, 15, 20, 25, 25, 25, 50, 50, 100];
    OPOZNIENIA.get(numer).copied().unwrap_or(100)
}

pub(crate) fn ponawiaj<T>(
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    mut proba: impl FnMut() -> Result<T, BladBudzenia>,
) -> Result<T, BladBudzenia> {
    const LIMIT_MS: u64 = 2000;
    let mut suma_ms: u64 = 0;
    let mut numer: usize = 0;
    loop {
        match proba() {
            Ok(wynik) => return Ok(wynik),
            Err(blad) if jest_zajety(&blad) => {
                if suma_ms >= LIMIT_MS {
                    return Err(blad);
                }
                let opoznienie = opoznienie_busy(numer).min(LIMIT_MS - suma_ms);
                sen_z_przerwaniem(opoznienie as f64 / 1000.0, przerwanie).map_err(BladBudzenia::Rdzen)?;
                suma_ms += opoznienie;
                numer += 1;
            }
            Err(blad) => return Err(blad),
        }
    }
}

fn sprawdz_tekst(wartosc: ValueRef<'_>, kolumna: &str) -> Result<(), BladBudzenia> {
    if let ValueRef::Text(bajty) = wartosc {
        std::str::from_utf8(bajty).map_err(|_| blad_tekstu(kolumna, bajty))?;
    }
    Ok(())
}

fn tekst_nieutf8(bajty: &[u8]) -> String {
    let koniec = bajty.iter().position(|&b| b == 0).unwrap_or(bajty.len());
    bajty[..koniec]
        .iter()
        .map(|&b| if b < 0x80 { b as char } else { '\u{FFFD}' })
        .collect()
}

fn blad_tekstu(kolumna: &str, bajty: &[u8]) -> BladBudzenia {
    rdzen(
        Rodzaj::Sqlite,
        format!(
            "Could not decode to UTF-8 column '{kolumna}' with text '{}'",
            tekst_nieutf8(bajty)
        ),
    )
}

fn napis_z_sql(wartosc: ValueRef<'_>, kolumna: &str) -> Result<String, BladBudzenia> {
    match wartosc {
        ValueRef::Null | ValueRef::Integer(0) => Ok(String::new()),
        ValueRef::Integer(i) => Ok(i.to_string()),
        ValueRef::Real(0.0) => Ok(String::new()),
        ValueRef::Real(f) => Ok(format!("{f:?}")),
        ValueRef::Text(bajty) => std::str::from_utf8(bajty)
            .map(str::to_owned)
            .map_err(|_| blad_tekstu(kolumna, bajty)),
        ValueRef::Blob(bajty) => Ok(String::from_utf8_lossy(bajty).into_owned()),
    }
}

fn zla_wartosc_int(zapis: &str) -> BladBudzenia {
    rdzen(
        Rodzaj::ZlaWartosc,
        format!("invalid literal for int() with base 10: {zapis}"),
    )
}

fn parsuj_int(tekst: &str, zapis: &str) -> Result<i64, BladBudzenia> {
    let tekst = system::py_strip(tekst).replace('_', "");
    let wartosc = tekst.parse::<i128>().map_err(|_| zla_wartosc_int(zapis))?;
    i64::try_from(wartosc).map_err(|_| overflow_int())
}

fn int_z_sql(wartosc: ValueRef<'_>, kolumna: &str, domyslne_zero: bool) -> Result<i64, BladBudzenia> {
    let prawdziwa = match &wartosc {
        ValueRef::Null => false,
        ValueRef::Integer(i) => *i != 0,
        ValueRef::Real(f) => *f != 0.0,
        ValueRef::Text(bajty) | ValueRef::Blob(bajty) => !bajty.is_empty(),
    };
    if domyslne_zero && !prawdziwa {
        return Ok(0);
    }
    match wartosc {
        ValueRef::Null => Err(rdzen(
            Rodzaj::ZlyTyp,
            "int() argument must be a string, a bytes-like object or a real number, not 'NoneType'",
        )),
        ValueRef::Integer(i) => Ok(i),
        ValueRef::Real(f) if f.is_nan() => Err(rdzen(Rodzaj::ZlaWartosc, "cannot convert float NaN to integer")),
        ValueRef::Real(f) if f.is_infinite() => Err(BladBudzenia::Overflow(
            "cannot convert float infinity to integer".to_owned(),
        )),
        ValueRef::Real(f) => {
            let obcieta = f.trunc();
            if !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&obcieta) {
                return Err(overflow_int());
            }
            Ok(obcieta as i64)
        }
        ValueRef::Text(bajty) => {
            let tekst = std::str::from_utf8(bajty).map_err(|_| blad_tekstu(kolumna, bajty))?;
            parsuj_int(tekst, &system::repr_napisu(tekst))
        }
        ValueRef::Blob(bajty) => match std::str::from_utf8(bajty) {
            Ok(tekst) => parsuj_int(tekst, tekst),
            Err(_) => Err(zla_wartosc_int(&String::from_utf8_lossy(bajty))),
        },
    }
}

fn parsuj_payload(tekst: &str) -> Map<String, Value> {
    match jarvo_fundament::json::loads(tekst) {
        Ok(Value::Object(mapa)) => mapa,
        _ => Map::new(),
    }
}

fn nazwy_kolumn(stmt: &rusqlite::Statement<'_>) -> rusqlite::Result<Vec<String>> {
    let mut wynik = Vec::with_capacity(stmt.column_count());
    for i in 0..stmt.column_count() {
        wynik.push(stmt.column_name(i)?.to_owned());
    }
    Ok(wynik)
}

fn zadanie_z_bazy(
    conn: &Connection,
    task_id: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(String, String, String), BladBudzenia> {
    ponawiaj(przerwanie, || -> Result<(String, String, String), BladBudzenia> {
        let mut stmt = conn.prepare("SELECT title, assignee, result FROM tasks WHERE id = ?")?;
        let nazwy = nazwy_kolumn(&stmt)?;
        let mut rows = stmt.query(rusqlite::params![task_id])?;
        let Some(row) = rows.next()? else {
            return Ok((String::new(), String::new(), String::new()));
        };
        Ok((
            napis_z_sql(row.get_ref(0)?, &nazwy[0])?,
            napis_z_sql(row.get_ref(1)?, &nazwy[1])?,
            napis_z_sql(row.get_ref(2)?, &nazwy[2])?,
        ))
    })
}

/// Czy plik bazy kanbana istnieje (jak `Path(kanban_db).is_file()`).
pub(crate) fn baza_istnieje(kanban_db: &Path) -> bool {
    system::pathlib(kanban_db.as_os_str()).is_file()
}

/// Po zakończeniu próby Hermes czyści current_run_id. Ostatni numer pozostaje w task_runs.
/// Sam stan nie wystarcza: po wznowieniu ta sama karta może znowu być zablokowana.
const AKTUALNE_ZDARZENIE: &str = "SELECT 1 FROM task_events e JOIN tasks t ON t.id=e.task_id
           WHERE e.task_id=?1 AND e.id=?2 AND (
             e.kind NOT IN ('blocked','block_loop_detected','gave_up','crashed','timed_out') OR (
               CASE e.kind WHEN 'block_loop_detected' THEN t.status='triage'
                 WHEN 'blocked' THEN t.status='blocked' WHEN 'gave_up' THEN t.status='blocked'
                 ELSE t.status IN ('ready','todo','review','blocked') END
               AND (e.run_id IS NULL OR e.run_id=COALESCE(t.current_run_id,
                    (SELECT MAX(r.id) FROM task_runs r WHERE r.task_id=t.id)))
               AND NOT EXISTS (SELECT 1 FROM task_events n WHERE n.task_id=t.id AND n.id>e.id
                    AND n.kind IN ('claimed','unblocked','blocked','block_loop_detected','gave_up','completed'))
             )
           )";

pub fn aktualne_zdarzenie(conn: &Connection, task_id: &str, id: i64) -> rusqlite::Result<bool> {
    conn.prepare(AKTUALNE_ZDARZENIE)?.exists(rusqlite::params![task_id, id])
}

/// Hermes otwiera własną transakcję. Wyzwalacz tylko na jego połączeniu sprawdza pytanie podczas zapisu,
/// przed zmianą wiersza. SQLite nie przyjmuje parametrów w CREATE TRIGGER, więc wstawiamy tylko liczbę i stałe.
pub fn warunek_odpowiedzi(id: i64, komentarz: bool) -> String {
    let (zapis, karta) = if komentarz {
        ("INSERT ON task_comments", "NEW.task_id")
    } else {
        ("UPDATE OF status ON tasks", "OLD.id")
    };
    let aktualne = AKTUALNE_ZDARZENIE.replace("?1", karta).replace("?2", &id.to_string());
    format!(
        "CREATE TEMP TRIGGER pytanie_hq BEFORE {zapis}
         WHEN NOT EXISTS ({aktualne} AND t.block_kind='needs_input' AND e.kind='blocked'
             AND json_extract(e.payload,'$.kind')='needs_input')
         BEGIN SELECT RAISE(ABORT, 'nieaktualne'); END"
    )
}

pub fn zbierz_budzenia(
    kanban_db: &Path,
    kursory: &HashMap<String, i64>,
    board: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<BudzenieKanbana>, BladBudzenia> {
    if !baza_istnieje(kanban_db) {
        return Ok(Vec::new());
    }
    let p = system::pathlib(kanban_db.as_os_str());
    let prawdziwa = system::realpath(p.as_os_str()).map_err(blad_io)?;
    let conn = ponawiaj(przerwanie, || {
        sqlite::otworz_ro(&prawdziwa, Duration::ZERO).map_err(BladBudzenia::from)
    })?;
    ponawiaj(przerwanie, || conn.execute_batch("BEGIN").map_err(BladBudzenia::from))?;

    let istnieje = ponawiaj(przerwanie, || -> Result<bool, BladBudzenia> {
        let mut stmt = conn.prepare("SELECT 1 FROM sqlite_master WHERE name='kanban_notify_subs'")?;
        let mut rows = stmt.query([])?;
        Ok(rows.next()?.is_some())
    })?;
    if !istnieje {
        return Ok(Vec::new());
    }

    let subs = ponawiaj(
        przerwanie,
        || -> Result<Vec<(String, String, String, i64)>, BladBudzenia> {
            let mut stmt = conn.prepare(
                "SELECT task_id, chat_id, thread_id, notifier_profile, delivery_mode, last_event_id \
             FROM kanban_notify_subs \
             WHERE LOWER(platform) = 'api_server' AND delivery_mode IN ('notify+wake', 'wake') \
             ORDER BY created_at ASC, task_id ASC",
            )?;
            let nazwy = nazwy_kolumn(&stmt)?;
            let mut rows = stmt.query([])?;
            let mut wynik = Vec::new();
            while let Some(row) = rows.next()? {
                sprawdz_tekst(row.get_ref(2)?, &nazwy[2])?;
                sprawdz_tekst(row.get_ref(4)?, &nazwy[4])?;
                wynik.push((
                    napis_z_sql(row.get_ref(0)?, &nazwy[0])?,
                    napis_z_sql(row.get_ref(1)?, &nazwy[1])?,
                    napis_z_sql(row.get_ref(3)?, &nazwy[3])?,
                    int_z_sql(row.get_ref(5)?, &nazwy[5], true)?,
                ));
            }
            Ok(wynik)
        },
    )?;
    let miejsca = vec!["?"; ZDARZENIA.len()].join(",");
    let mut out = Vec::new();
    for (task_id, chat_id, notifier_profile, last_event_id) in subs {
        if task_id.is_empty() || chat_id.is_empty() {
            continue;
        }
        let klucz = format!("{board}:{task_id}:{chat_id}");
        let kursor_od = last_event_id.max(*kursory.get(&klucz).unwrap_or(&0));
        let sql = format!(
            "SELECT id, kind, payload FROM task_events \
             WHERE task_id = ? AND id > ? AND kind IN ({miejsca}) ORDER BY id ASC"
        );
        let (zdarzenia, max_id) = ponawiaj(przerwanie, || -> Result<(Vec<ZdarzenieBudzenia>, i64), BladBudzenia> {
            let mut stmt = conn.prepare(&sql)?;
            let nazwy = nazwy_kolumn(&stmt)?;
            let mut wartosci = vec![SqlValue::Text(task_id.clone()), SqlValue::Integer(kursor_od)];
            for (kind, ..) in ZDARZENIA {
                wartosci.push(SqlValue::Text(kind.to_owned()));
            }
            let mut rows = stmt.query(rusqlite::params_from_iter(wartosci.iter()))?;
            let mut zdarzenia = Vec::new();
            let mut max_id = kursor_od;
            while let Some(row) = rows.next()? {
                let eid = int_z_sql(row.get_ref(0)?, &nazwy[0], false)?;
                if eid > max_id {
                    max_id = eid;
                }
                let payload = match row.get_ref(2)? {
                    ValueRef::Text(bajty) if !bajty.is_empty() => {
                        let tekst = std::str::from_utf8(bajty).map_err(|_| blad_tekstu(&nazwy[2], bajty))?;
                        parsuj_payload(tekst)
                    }
                    _ => Map::new(),
                };
                let kind = napis_z_sql(row.get_ref(1)?, &nazwy[1])?;
                if matches!(
                    kind.as_str(),
                    "blocked" | "block_loop_detected" | "gave_up" | "crashed" | "timed_out"
                ) && !aktualne_zdarzenie(&conn, &task_id, eid)?
                {
                    continue;
                }
                zdarzenia.push(ZdarzenieBudzenia { kind, payload });
            }
            Ok((zdarzenia, max_id))
        })?;
        if zdarzenia.is_empty() {
            continue;
        }
        let (title, assignee, task_result) = zadanie_z_bazy(&conn, &task_id, przerwanie)?;
        out.push(BudzenieKanbana {
            klucz,
            tekst: formatuj_budzenie(&task_id, &zdarzenia, &title, &assignee, board, &task_result),
            task_id,
            chat_id,
            agent: system::py_strip(&notifier_profile).to_owned(),
            kursor: max_id,
            zdarzenia: zdarzenia.iter().map(|z| z.kind.clone()).collect(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod testy {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn szablon(task_id: &str, status: &str, title: &str, assignee: &str, board: &str) -> String {
        format!(
            "[kanban] Task {task_id} {status}.\nTitle: {title}\nAssignee: @{assignee}\nBoard: {board}\n\n\
             Check the result or decide the next step."
        )
    }

    fn mapa(pary: &[(&str, Value)]) -> Map<String, Value> {
        pary.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect()
    }

    fn zdarzenie(kind: &str, payload: Map<String, Value>) -> ZdarzenieBudzenia {
        ZdarzenieBudzenia {
            kind: kind.to_owned(),
            payload,
        }
    }

    fn katalog_testowy(nazwa: &str) -> std::path::PathBuf {
        static NUMER: AtomicU64 = AtomicU64::new(0);
        let numer = NUMER.fetch_add(1, Ordering::Relaxed);
        let katalog = std::env::temp_dir().join(format!("jarvo-hq-budzenia-{}-{nazwa}-{numer}", std::process::id()));
        let _ = std::fs::remove_dir_all(&katalog);
        std::fs::create_dir_all(&katalog).unwrap();
        katalog
    }

    #[test]
    fn parsuj_zakonczona_z_wynikiem() {
        let tekst = format!(
            "{}\nResult: Stopka gotowa",
            szablon("t_ab12", "completed", "Stopka. Wersja 2", "jarvo-web", "default")
        );
        let b = parsuj(&tekst).unwrap();
        assert_eq!(
            b,
            Budzenie {
                task_id: "t_ab12".to_owned(),
                status: "completed".to_owned(),
                status_pl: "zakończona".to_owned(),
                status_en: "completed".to_owned(),
                ton: "ok".to_owned(),
                tytul: "Stopka. Wersja 2".to_owned(),
                wykonawca: "jarvo-web".to_owned(),
                tablica: "default".to_owned(),
                wynik: Some("Stopka gotowa".to_owned()),
                uwagi: None,
            }
        );
    }

    #[test]
    fn parsuj_statusy_i_nieznany() {
        for (_, status, pl, en, ton) in ZDARZENIA {
            let tekst = szablon("t_1", status, "X", "a", "b");
            let b = parsuj(&tekst).unwrap();
            assert_eq!(b.status_pl, pl);
            assert_eq!(b.ton, ton);
            assert_eq!(b.status_en, en);
        }
        let (status, (pl, ton), en) = STATUS_ZMIANA;
        let b = parsuj(&szablon("t_1", status, "X", "a", "b")).unwrap();
        assert_eq!(
            (b.status_pl.as_str(), b.ton.as_str(), b.status_en.as_str()),
            (pl, ton, en)
        );
        let b = parsuj(&szablon("t_1", "exploded", "X", "a", "b")).unwrap();
        assert_eq!(b.status_pl, "exploded");
        assert_eq!(b.ton, "info");
        assert_eq!(b.status_en, "exploded");
        let uwagi = format!(
            "{}\nReview feedback: brak testów",
            szablon(
                "t_2",
                "review requested changes (BLOCK); implementation is not approved",
                "Y",
                "a",
                "b"
            )
        );
        assert_eq!(parsuj(&uwagi).unwrap().uwagi.as_deref(), Some("brak testów"));
    }

    #[test]
    fn parsuj_zwykly_tekst_to_nie_budzenie() {
        for tekst in [
            "[kanban] coś",
            "Task t_1 completed.",
            "",
            "  [kanban] Task t_1 completed.\nTitle: x",
        ] {
            assert!(parsuj(tekst).is_none());
        }
    }

    #[test]
    fn parsuj_wielolinijkowy_tytul_i_puste_pola() {
        let tekst = "[kanban] Task t_1 blocked; needs attention.\nTitle: pierwsza\nAssignee: @fałszywy\n\
                     druga linia\nAssignee: @a\nBoard: b extra\nResult: \nReview feedback:  uwaga  ";
        let b = parsuj(tekst).unwrap();
        assert_eq!(b.tytul, "pierwsza\nAssignee: @fałszywy\ndruga linia");
        assert_eq!(b.wykonawca, "a");
        assert_eq!(b.tablica, "b");
        assert_eq!(b.wynik.as_deref(), Some(""));
        assert_eq!(b.uwagi.as_deref(), Some("uwaga"));
    }

    #[test]
    fn rutyna_raport_rutyny() {
        assert_eq!(
            rutyna("[Cron delivery: Patrol floty]\n✅ Misja zamknięta\n").unwrap(),
            RaportRutyny {
                nazwa: "Patrol floty".to_owned(),
                tekst: "✅ Misja zamknięta".to_owned(),
            }
        );
        for tekst in [
            "Cron delivery: x",
            "[kanban] Task t_1 completed.",
            "",
            " [Cron delivery: x]\ny",
        ] {
            assert!(rutyna(tekst).is_none());
        }
        assert!(rutyna(&format!("[Cron delivery: {}]\nx", "a".repeat(200))).is_some());
        assert!(rutyna(&format!("[Cron delivery: {}]\nx", "a".repeat(201))).is_none());
        assert!(rutyna("[Cron delivery: ]\nx").is_none());
        assert!(rutyna("[Cron delivery: a\nb]\nx").is_none());
    }

    #[test]
    fn pierwsza_linia_obcina_i_radzi_sobie_z_bialymi_znakami() {
        assert_eq!(pierwsza_linia("  ala\nma kota", Some(200)), "ala");
        assert_eq!(pierwsza_linia("ala\nma", Some(2)), "al");
        assert_eq!(pierwsza_linia("   ", Some(2)), "  ");
        assert_eq!(pierwsza_linia("abcdef", None), "abcdef");
        assert_eq!(pierwsza_linia("abcdef", Some(-2)), "abcd");
        assert_eq!(pierwsza_linia("abc\r\ndef", Some(200)), "abc");
        assert_eq!(pierwsza_linia("", Some(200)), "");
    }

    #[test]
    fn formatuj_budzenie_zgodne_z_parsuj() {
        let zdarzenia = vec![zdarzenie("completed", Map::new())];
        let tekst = formatuj_budzenie("t_ab12", &zdarzenia, "Stopka. Wersja 2", "jarvo-web", "default", "");
        let b = parsuj(&tekst).unwrap();
        assert_eq!(b.task_id, "t_ab12");
        assert_eq!(b.status, "completed");
        assert_eq!(b.tytul, "Stopka. Wersja 2");
        assert_eq!(b.wykonawca, "jarvo-web");
        assert_eq!(b.tablica, "default");
        assert_eq!(b.wynik, None);
    }

    #[test]
    fn formatuj_budzenie_statusy_wynik_uwagi_i_domyslne() {
        let zdarzenia = vec![
            zdarzenie("blocked", Map::new()),
            zdarzenie(
                "completed",
                mapa(&[("summary", Value::String("pierwsza linia\ndruga".to_owned()))]),
            ),
            zdarzenie("nieznany", Map::new()),
        ];
        let tekst = formatuj_budzenie("t_1", &zdarzenia, "", "", "", "wynik zadania");
        assert!(tekst.starts_with(
            "[kanban] Task t_1 completed; blocked; needs attention.\nTitle: t_1\nAssignee: @unassigned\n\
                 Board: default\n"
        ));
        assert!(tekst.contains("\nResult: pierwsza linia\n"));
        assert!(tekst.ends_with("\n\nCheck the result or decide the next step."));

        let zdarzenia = vec![zdarzenie("completed", Map::new())];
        let tekst = formatuj_budzenie("t_2", &zdarzenia, "", "", "", "krótki wynik");
        assert!(tekst.contains("\nResult: krótki wynik\n"));

        let zdarzenia = vec![zdarzenie("review_requested", Map::new())];
        let tekst = formatuj_budzenie("t_3", &zdarzenia, "", "", "", "nie używaj");
        assert!(!tekst.contains("Result:"));

        let zdarzenia = vec![zdarzenie(
            "changes_requested",
            mapa(&[("reason", Value::String("  brak   testów\nproszę  ".to_owned()))]),
        )];
        let tekst = formatuj_budzenie("t_4", &zdarzenia, "  ", "  ", "plansza", "");
        assert!(tekst.contains("\nReview feedback: brak testów proszę\n"));
        assert!(tekst.contains("\nTitle: t_4\n"));
        assert!(tekst.contains("\nAssignee: @unassigned\n"));
        assert!(tekst.contains("\nBoard: plansza\n"));
    }

    #[test]
    fn formatuj_budzenie_pusty_status_i_limity() {
        let tekst = formatuj_budzenie("t_1", &[], "", "", "", "");
        assert!(tekst.starts_with("[kanban] Task t_1 status changed.\n"));
        let dlugi_tytul = "a".repeat(130);
        let zdarzenia = vec![zdarzenie(
            "changes_requested",
            mapa(&[("reason", Value::String("b".repeat(170)))]),
        )];
        let tekst = formatuj_budzenie("t_2", &zdarzenia, &dlugi_tytul, "", "", "");
        assert!(tekst.contains(&format!("\nTitle: {}\n", "a".repeat(120))));
        assert!(tekst.contains(&format!("\nReview feedback: {}\n", "b".repeat(160))));
    }

    #[test]
    fn formatuj_budzenie_payload_z_json() {
        let payload = parsuj_payload(r#"{"summary": "  pierwsza\n druga", "reason": [1, "x"]}"#);
        let zdarzenia = vec![zdarzenie("changes_requested", payload)];
        let tekst = formatuj_budzenie("t_1", &zdarzenia, "", "", "", "");
        assert!(tekst.contains("\nReview feedback: [1, 'x']\n"));
        let payload = parsuj_payload(r#"{"summary": "  pierwsza\n druga"}"#);
        let zdarzenia = vec![zdarzenie("completed", payload)];
        let tekst = formatuj_budzenie("t_1", &zdarzenia, "", "", "", "");
        assert!(tekst.contains("\nResult: pierwsza\n"));
    }

    fn otworz_baze(sciezka: &Path) -> Connection {
        let conn = Connection::open(sciezka).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, assignee TEXT, status TEXT, result TEXT, created_at INT);\n\
             CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, kind TEXT, payload TEXT, created_at INT);\n\
             CREATE TABLE kanban_notify_subs (task_id TEXT, platform TEXT, chat_id TEXT, thread_id TEXT DEFAULT '', \
             notifier_profile TEXT, delivery_mode TEXT, created_at INT, last_event_id INT DEFAULT 0);\n",
        )
        .unwrap();
        conn
    }

    fn tablica_blokad(katalog: &Path) -> Connection {
        let conn = otworz_baze(&katalog.join("kanban.db"));
        conn.execute_batch(
            "ALTER TABLE tasks ADD COLUMN current_run_id INTEGER;
             ALTER TABLE task_events ADD COLUMN run_id INTEGER;
             CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT);
             INSERT INTO tasks VALUES ('t_aaaa','Projekt','web','blocked','',1,NULL);
             INSERT INTO kanban_notify_subs VALUES ('t_aaaa','api_server','chat','','jarvo','wake',1,0);
             INSERT INTO task_runs VALUES (10,'t_aaaa');
             INSERT INTO task_events VALUES (1,'t_aaaa','blocked','{}',1,10);",
        )
        .unwrap();
        conn
    }

    #[test]
    fn blokada_321_pracuje_juz_nowa_proba() {
        let katalog = katalog_testowy("wznowienie");
        let conn = tablica_blokad(&katalog);
        conn.execute_batch(
            "INSERT INTO task_runs VALUES (11,'t_aaaa');
             UPDATE tasks SET status='running',current_run_id=11;",
        )
        .unwrap();
        let db = katalog.join("kanban.db");
        let zbierz = || zbierz_budzenia(&db, &HashMap::new(), "default", &mut || Ok(())).unwrap();
        assert!(zbierz().is_empty());
        conn.execute_batch("UPDATE tasks SET status='blocked',current_run_id=NULL;")
            .unwrap();
        assert!(zbierz().is_empty(), "ten sam stan, ale inna próba");
        drop(conn);
        let _ = std::fs::remove_dir_all(katalog);
    }

    #[test]
    fn blokada_321_po_zakonczeniu_tylko_wynik() {
        let katalog = katalog_testowy("zakonczenie");
        let conn = tablica_blokad(&katalog);
        conn.execute_batch("UPDATE tasks SET status='done';").unwrap();
        let db = katalog.join("kanban.db");
        let zbierz = || zbierz_budzenia(&db, &HashMap::new(), "default", &mut || Ok(())).unwrap();
        assert!(zbierz().is_empty());
        conn.execute_batch("INSERT INTO task_events VALUES (2,'t_aaaa','completed','{}',2,10);")
            .unwrap();
        assert_eq!(zbierz()[0].zdarzenia, ["completed"]);
        drop(conn);
        let _ = std::fs::remove_dir_all(katalog);
    }

    #[test]
    fn blokada_321_swieza_po_wznowieniu_i_druga_podobna_budza_raz() {
        let katalog = katalog_testowy("ponowna");
        let conn = tablica_blokad(&katalog);
        conn.execute_batch(
            "INSERT INTO tasks VALUES ('t_bbbb','Projekt','web','triage','',2,NULL);
             INSERT INTO kanban_notify_subs VALUES ('t_bbbb','api_server','chat','','jarvo','wake',2,0);
             INSERT INTO task_runs VALUES (11,'t_aaaa'),(12,'t_bbbb');
             INSERT INTO task_events VALUES (2,'t_aaaa','unblocked','{}',2,NULL),
                 (3,'t_aaaa','blocked','{}',3,11),(4,'t_bbbb','block_loop_detected','{}',4,12);",
        )
        .unwrap();
        drop(conn);
        let db = katalog.join("kanban.db");
        let zbierz = |kursory: &HashMap<_, _>| zbierz_budzenia(&db, kursory, "default", &mut || Ok(())).unwrap();
        let wynik = zbierz(&HashMap::new());
        assert_eq!(wynik.len(), 2);
        assert_eq!(wynik[0].zdarzenia, ["blocked"]);
        assert_eq!(wynik[0].kursor, 3);
        assert_eq!(wynik[1].zdarzenia, ["block_loop_detected"]);
        let kursory = wynik.into_iter().map(|b| (b.klucz, b.kursor)).collect();
        assert!(zbierz(&kursory).is_empty());
        let _ = std::fs::remove_dir_all(katalog);
    }

    #[test]
    fn zbierz_budzenia_api_server_i_kursory() {
        let katalog = katalog_testowy("api");
        let sciezka = katalog.join("kanban.db");
        let conn = otworz_baze(&sciezka);
        conn.execute(
            "INSERT INTO tasks VALUES ('t_blk', 'Test blokady', 'jarvo-web', 'blocked', '', 100)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES ('t_tg', 'Karta Telegrama', 'jarvo-web', 'done', 'ok', 101)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO kanban_notify_subs VALUES ('t_blk', 'api_server', 'jarvo_w1_jarvo', '', 'jarvo', 'notify+wake', 100, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO kanban_notify_subs VALUES ('t_tg', 'telegram', '999', '', 'jarvo', 'notify+wake', 101, 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (id, task_id, kind, payload, created_at) VALUES (1, 't_blk', 'status', '{}', 101)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (id, task_id, kind, payload, created_at) VALUES (2, 't_blk', 'blocked', ?, 102)",
            rusqlite::params![r#"{"reason": "brak dostępu"}"#],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (id, task_id, kind, payload, created_at) VALUES (3, 't_tg', 'completed', '{}', 103)",
            [],
        )
        .unwrap();
        conn.execute_batch(
            "ALTER TABLE tasks ADD COLUMN current_run_id INTEGER;
             ALTER TABLE task_events ADD COLUMN run_id INTEGER;
             CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT);",
        )
        .unwrap();
        drop(conn);

        let mut przerwanie = || Ok::<(), io::Error>(());
        let lista = zbierz_budzenia(&sciezka, &HashMap::new(), "default", &mut przerwanie).unwrap();
        assert_eq!(lista.len(), 1);
        let b = &lista[0];
        assert_eq!(b.task_id, "t_blk");
        assert_eq!(b.chat_id, "jarvo_w1_jarvo");
        assert_eq!(b.agent, "jarvo");
        assert_eq!(b.kursor, 2);
        assert_eq!(b.klucz, "default:t_blk:jarvo_w1_jarvo");
        assert_eq!(b.zdarzenia, vec!["blocked".to_owned()]);
        let p = parsuj(&b.tekst).unwrap();
        assert_eq!(p.task_id, "t_blk");
        assert_eq!(p.status, "blocked; needs attention");
        assert_eq!(p.tytul, "Test blokady");
        assert_eq!(p.wykonawca, "jarvo-web");

        let kursory = HashMap::from([("default:t_blk:jarvo_w1_jarvo".to_owned(), 2i64)]);
        assert!(
            zbierz_budzenia(&sciezka, &kursory, "default", &mut przerwanie)
                .unwrap()
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(katalog);
    }

    #[test]
    fn zbierz_budzenia_filtr_payload_kolejnosc_i_brak_zadania() {
        let katalog = katalog_testowy("filtry");
        let sciezka = katalog.join("kanban.db");
        let conn = otworz_baze(&sciezka);
        conn.execute(
            "INSERT INTO kanban_notify_subs VALUES ('t_a', 'API_SERVER', 'chat_a', '', ' agent ', 'wake', 1, 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO kanban_notify_subs VALUES ('t_b', 'api_server', 'chat_b', '', 'jarvo', 'notify', 2, 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO kanban_notify_subs VALUES ('t_c', 'api_server', '', '', 'jarvo', 'notify+wake', 3, 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (id, task_id, kind, payload, created_at) VALUES (1, 't_a', 'completed', '{\"summary\": \"gotowe\"}', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (id, task_id, kind, payload, created_at) VALUES (2, 't_a', 'review_requested', 'nie json', 2)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (id, task_id, kind, payload, created_at) VALUES (3, 't_a', 'status', '{\"x\": 1}', 3)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (id, task_id, kind, payload, created_at) VALUES (4, 't_a', 'changes_requested', '{\"reason\": [1, \"x\"]}', 4)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (id, task_id, kind, payload, created_at) VALUES (5, 't_a', 'completed', '[]', 5)",
            [],
        )
        .unwrap();
        drop(conn);

        let mut przerwanie = || Ok::<(), io::Error>(());
        let lista = zbierz_budzenia(&sciezka, &HashMap::new(), "plansza", &mut przerwanie).unwrap();
        assert_eq!(lista.len(), 1);
        let b = &lista[0];
        assert_eq!(b.klucz, "plansza:t_a:chat_a");
        assert_eq!(b.agent, "agent");
        assert_eq!(b.kursor, 5);
        assert_eq!(
            b.zdarzenia,
            vec![
                "completed".to_owned(),
                "review_requested".to_owned(),
                "changes_requested".to_owned(),
                "completed".to_owned()
            ]
        );
        let p = parsuj(&b.tekst).unwrap();
        assert_eq!(
            p.status,
            "completed; handed off for review; the implementation is done; \
             review requested changes (BLOCK); implementation is not approved"
        );
        assert_eq!(p.wynik.as_deref(), Some("gotowe"));
        assert_eq!(p.uwagi.as_deref(), Some("[1, 'x']"));
        assert_eq!(p.tytul, "t_a");
        assert_eq!(p.wykonawca, "unassigned");
        assert_eq!(p.tablica, "plansza");
        let _ = std::fs::remove_dir_all(katalog);
    }

    #[test]
    fn zbierz_budzenia_brak_pliku_tabeli_i_zly_plik() {
        let katalog = katalog_testowy("brak");
        let sciezka = katalog.join("brak.db");
        let mut przerwanie = || Ok::<(), io::Error>(());
        assert!(
            zbierz_budzenia(&sciezka, &HashMap::new(), "default", &mut przerwanie)
                .unwrap()
                .is_empty()
        );

        let conn = Connection::open(&sciezka).unwrap();
        conn.execute_batch("CREATE TABLE inne (x INT)").unwrap();
        drop(conn);
        assert!(
            zbierz_budzenia(&sciezka, &HashMap::new(), "default", &mut przerwanie)
                .unwrap()
                .is_empty()
        );

        let zly = katalog.join("zly.db");
        std::fs::write(&zly, b"to nie jest baza sqlite").unwrap();
        let wynik = zbierz_budzenia(&zly, &HashMap::new(), "default", &mut przerwanie);
        assert!(matches!(
            wynik,
            Err(BladBudzenia::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::SqliteBaza,
                ..
            }))
        ));
        let _ = std::fs::remove_dir_all(katalog);
    }

    #[test]
    fn zbierz_budzenia_przerywane_podczas_czekania() {
        let katalog = katalog_testowy("zamek");
        let sciezka = katalog.join("kanban.db");
        let conn = otworz_baze(&sciezka);
        conn.execute(
            "INSERT INTO kanban_notify_subs VALUES ('t_a', 'api_server', 'chat_a', '', 'jarvo', 'wake', 1, 0)",
            [],
        )
        .unwrap();
        drop(conn);
        let blokada = Connection::open(&sciezka).unwrap();
        blokada.execute_batch("PRAGMA journal_mode=DELETE").unwrap();
        blokada.execute_batch("BEGIN EXCLUSIVE").unwrap();
        blokada
            .execute("INSERT INTO tasks VALUES ('t_lock', '', '', '', '', 0)", [])
            .unwrap();
        let mut licznik = 0usize;
        let mut przerwanie = || {
            licznik += 1;
            Err(io::Error::from(io::ErrorKind::Interrupted))
        };
        let wynik = zbierz_budzenia(&sciezka, &HashMap::new(), "default", &mut przerwanie);
        assert!(matches!(wynik, Err(BladBudzenia::Rdzen(_))), "wynik: {wynik:?}");
        assert!(licznik >= 1);
        drop(blokada);
        let _ = std::fs::remove_dir_all(katalog);
    }

    #[test]
    fn ponawiaj_przerywa_przy_zajetej_bazie() {
        let mut proba = || {
            Err::<(), _>(BladBudzenia::Rdzen(Blad::komunikat(
                Rodzaj::SqliteZajety,
                "database is locked",
            )))
        };
        let mut licznik = 0usize;
        let mut przerwanie = || {
            licznik += 1;
            Err(io::Error::from(io::ErrorKind::Interrupted))
        };
        let wynik = ponawiaj(&mut przerwanie, &mut proba);
        assert!(matches!(wynik, Err(BladBudzenia::Rdzen(_))));
        assert_eq!(licznik, 1);
    }

    #[test]
    fn opoznienie_busy_jak_sqlite() {
        assert_eq!(opoznienie_busy(0), 0);
        assert_eq!(opoznienie_busy(1), 1);
        assert_eq!(opoznienie_busy(2), 2);
        assert_eq!(opoznienie_busy(3), 5);
        assert_eq!(opoznienie_busy(12), 100);
        assert_eq!(opoznienie_busy(13), 100);
        let mut suma = 0u64;
        let mut numer = 0usize;
        while suma < 2000 {
            suma += opoznienie_busy(numer).min(2000 - suma);
            numer += 1;
        }
        assert_eq!(suma, 2000);
        assert_eq!(numer, 30);
    }

    #[test]
    fn blad_tekstu_sqlite_jak_python() {
        let BladBudzenia::Rdzen(Blad::Komunikat { tekst, .. }) = blad_tekstu("payload", b"\xe2\x82") else {
            panic!("oczekiwano bledu SQLite");
        };
        assert_eq!(
            tekst,
            "Could not decode to UTF-8 column 'payload' with text '\u{FFFD}\u{FFFD}'"
        );
        let BladBudzenia::Rdzen(Blad::Komunikat { tekst, .. }) = blad_tekstu("payload", b"\xff\x00abc") else {
            panic!("oczekiwano bledu SQLite");
        };
        assert_eq!(tekst, "Could not decode to UTF-8 column 'payload' with text '\u{FFFD}'");
        let BladBudzenia::Rdzen(Blad::Komunikat { tekst, .. }) = blad_tekstu("payload", b"ok \xc3\xa9 \xff") else {
            panic!("oczekiwano bledu SQLite");
        };
        assert_eq!(
            tekst,
            "Could not decode to UTF-8 column 'payload' with text 'ok \u{FFFD}\u{FFFD} \u{FFFD}'"
        );
    }

    #[test]
    fn zbierz_budzenia_blad_utf8_ma_nazwe_kolumny_z_bazy() {
        let katalog = katalog_testowy("utf8");
        let sciezka = katalog.join("kanban.db");
        let conn = Connection::open(&sciezka).unwrap();
        conn.execute_batch(
            "CREATE TABLE kanban_notify_subs (TASK_ID TEXT, platform TEXT, CHAT_ID TEXT, thread_id TEXT, \
             notifier_profile TEXT, delivery_mode TEXT, created_at INT, last_event_id INT);\n\
             CREATE TABLE task_events (id INTEGER PRIMARY KEY, task_id TEXT, kind TEXT, PAYLOAD TEXT);\n\
             CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, assignee TEXT, result TEXT);\n",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO kanban_notify_subs VALUES ('t', 'api_server', 'c', '', 'a', 'wake', 1, 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events VALUES (1, 't', 'blocked', CAST(? AS TEXT))",
            rusqlite::params![b"\xe2\x82".as_slice()],
        )
        .unwrap();
        drop(conn);
        let mut przerwanie = || Ok::<(), io::Error>(());
        let wynik = zbierz_budzenia(&sciezka, &HashMap::new(), "default", &mut przerwanie);
        let Err(BladBudzenia::Rdzen(Blad::Komunikat {
            rodzaj: Rodzaj::Sqlite,
            tekst,
        })) = wynik
        else {
            panic!("oczekiwano OperationalError");
        };
        assert_eq!(
            tekst,
            "Could not decode to UTF-8 column 'PAYLOAD' with text '\u{FFFD}\u{FFFD}'"
        );
        let _ = std::fs::remove_dir_all(katalog);
    }
}
