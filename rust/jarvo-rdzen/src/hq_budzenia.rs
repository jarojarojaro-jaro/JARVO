//! Wiersze budzenia kanbana w sesji członka wątku (docs/HQ.md „Rozmowy”): Hermes po zmianie karty utworzonej
//! w sesji api_server zaczyna turę w tej sesji wiadomością użytkownika według szablonu (po angielsku w każdym języku,
//! `<hermes>/locales/en.yaml`):
//!
//! ```text
//! [kanban] Task {task_id} {status}.
//! Title: {title}
//! Assignee: @{assignee}
//! Board: {board}
//!
//! Check the result or decide the next step.
//! ```
//!
//! czasem z `Result: {summary}` (przekazanie) albo `Review feedback: {reason}` (ocena). Oś czasu pokazuje taki wiersz
//! jako kartę systemową; wzmianek w nim nie szukamy. Nieznany status zostaje po angielsku z tonem `info`.
//!
//! Druga obca tura systemu: raport rutyny (cron z `attach_to_session`, Hermes `cron/scheduler_delivery.py`
//! `_cron_mirror_message`) wpisany do sesji tematu jako wiadomość użytkownika `[Cron delivery: <nazwa rutyny>]\\n<tekst>`.
//! `rutyna` rozpoznaje go; oś pokazuje go jako wiadomość agenta z nazwą rutyny (nie dymek właściciela).

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, Error as SqliteError, OpenFlags};
use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest;
use crate::system;

/// Rodzaje zdarzeń kanbana, które budzą sesję (kolejność z szablonu Hermesa).
pub const ZDARZENIA_BUDZENIA: [&str; 8] = [
    "completed",
    "gave_up",
    "crashed",
    "timed_out",
    "blocked",
    "review_requested",
    "changes_requested",
    "block_loop_detected",
];

/// Opisy zdarzeń w wiadomości budzenia (angielskie, jak w szablonie Hermesa).
pub const OPIS_ZDARZENIA: [(&str, &str); 8] = [
    ("completed", "completed"),
    ("gave_up", "gave up (retries exhausted)"),
    ("crashed", "crashed (worker exited); dispatcher will retry"),
    ("timed_out", "timed out; dispatcher will retry"),
    ("blocked", "blocked; needs attention"),
    ("review_requested", "handed off for review; the implementation is done"),
    (
        "changes_requested",
        "review requested changes (BLOCK); implementation is not approved",
    ),
    (
        "block_loop_detected",
        "routed to triage after repeated blocks; orchestration attention needed",
    ),
];

/// Wzór wiadomości budzenia (jak `WZOR` w Pythonie, flaga re.S).
pub const WZOR: &str = r"^\[kanban\] Task (\S+) (.+?)\.\nTitle: (.*)\nAssignee: @(\S+)\nBoard: (\S+)";
/// Wzór wiersza wyniku (jak `WYNIK` w Pythonie, flaga re.M).
pub const WYNIK: &str = r"^Result: (.*)$";
/// Wzór wiersza uwag z oceny (jak `UWAGI` w Pythonie, flaga re.M).
pub const UWAGI: &str = r"^Review feedback: (.*)$";
/// Wzór raportu rutyny (jak `RUTYNA` w Pythonie).
pub const RUTYNA: &str = r"^\[Cron delivery: ([^\]\n]{1,200})\]\n?";

static WZOR_RE: LazyLock<Regex> = LazyLock::new(|| {
    let wzor = WZOR.replace(r"\S", r"[^\s\x{1c}-\x{1f}]");
    Regex::new(&format!("(?s){wzor}")).unwrap()
});
static RUTYNA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(RUTYNA).unwrap());

/// Tłumaczenia statusu i ton karty (jak `STATUSY` w Pythonie).
pub const STATUSY: [(&str, (&str, &str)); 9] = [
    ("completed", ("zakończona", "ok")),
    ("gave up (retries exhausted)", ("porzucona po próbach", "blad")),
    (
        "crashed (worker exited); dispatcher will retry",
        ("pracownik padł, ponowi", "ostrzezenie"),
    ),
    (
        "timed out; dispatcher will retry",
        ("przekroczony czas, ponowi", "ostrzezenie"),
    ),
    ("blocked; needs attention", ("zablokowana, wymaga uwagi", "ostrzezenie")),
    (
        "handed off for review; the implementation is done",
        ("oddana do oceny", "info"),
    ),
    (
        "review requested changes (BLOCK); implementation is not approved",
        ("ocena: do poprawy", "ostrzezenie"),
    ),
    (
        "routed to triage after repeated blocks; orchestration attention needed",
        ("do rozpisania po blokadach", "ostrzezenie"),
    ),
    ("status changed", ("zmiana statusu", "info")),
];

/// Angielskie statusy w wiadomości budzenia (jak `STATUSY_EN` w Pythonie).
pub const STATUSY_EN: [(&str, &str); 9] = [
    ("completed", "completed"),
    ("gave up (retries exhausted)", "gave up after retries"),
    (
        "crashed (worker exited); dispatcher will retry",
        "worker crashed, will retry",
    ),
    ("timed out; dispatcher will retry", "timed out, will retry"),
    ("blocked; needs attention", "blocked, needs attention"),
    (
        "handed off for review; the implementation is done",
        "handed off for review",
    ),
    (
        "review requested changes (BLOCK); implementation is not approved",
        "review: changes requested",
    ),
    (
        "routed to triage after repeated blocks; orchestration attention needed",
        "routed to triage after blocks",
    ),
    ("status changed", "status changed"),
];

/// Rozpoznana wiadomość budzenia.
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

/// Rozpoznany raport rutyny.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaportRutyny {
    pub nazwa: String,
    pub tekst: String,
}

/// Zdarzenie kanbana w postaci potrzebnej do zbudowania wiadomości budzenia.
#[derive(Debug, Clone, PartialEq)]
pub struct ZdarzenieBudzenia {
    pub kind: String,
    pub payload: Map<String, Value>,
}

/// Jedno budzenie zebrane z kanban.db dla subskrypcji api_server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudzenieKanbana {
    pub klucz: String,
    pub board: String,
    pub task_id: String,
    pub chat_id: String,
    pub agent: String,
    pub kursor: i64,
    pub tekst: String,
    pub zdarzenia: Vec<String>,
}

/// Rodzaj błędu SQLite tłumaczony w wiązaniu na klasę wyjątku sqlite3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RodzajSqlite {
    /// sqlite3.OperationalError.
    Operacyjny,
    /// sqlite3.OperationalError przy zajętej bazie (SQLITE_BUSY, ponawiane do 2 s).
    Zajety,
    /// sqlite3.DatabaseError.
    Bazy,
    /// sqlite3.IntegrityError.
    Integralnosci,
    /// sqlite3.DataError.
    Danych,
    /// sqlite3.InternalError.
    Wewnetrzny,
    /// sqlite3.InterfaceError.
    Interfejsu,
    /// sqlite3.ProgrammingError.
    Programowania,
    /// sqlite3.NotSupportedError.
    Nieobslugiwany,
    /// MemoryError.
    Pamiec,
}

/// Błąd zbierania budzeń: błąd SQLite, błąd rdzenia albo zbyt duża liczba.
#[derive(Debug)]
pub enum BladBudzenia {
    Sqlite { rodzaj: RodzajSqlite, tekst: String },
    Rdzen(Blad),
    Overflow(String),
}

impl From<SqliteError> for BladBudzenia {
    fn from(blad: SqliteError) -> Self {
        match blad {
            SqliteError::SqliteFailure(blad_sqlite, komunikat) => {
                let kod = blad_sqlite.extended_code;
                let tekst = komunikat.unwrap_or_else(|| format!("SQLite error code {kod}"));
                BladBudzenia::Sqlite {
                    rodzaj: rodzaj_sqlite(kod & 0xff),
                    tekst,
                }
            }
            inne => BladBudzenia::Sqlite {
                rodzaj: RodzajSqlite::Operacyjny,
                tekst: inne.to_string(),
            },
        }
    }
}

fn rodzaj_sqlite(kod: i32) -> RodzajSqlite {
    match kod {
        1 => RodzajSqlite::Operacyjny,
        2 => RodzajSqlite::Wewnetrzny,
        3 | 4 => RodzajSqlite::Bazy,
        5 => RodzajSqlite::Zajety,
        6 => RodzajSqlite::Bazy,
        7 => RodzajSqlite::Pamiec,
        8..=10 => RodzajSqlite::Operacyjny,
        11 => RodzajSqlite::Bazy,
        12 => RodzajSqlite::Operacyjny,
        13 => RodzajSqlite::Bazy,
        14 => RodzajSqlite::Operacyjny,
        15 | 16 => RodzajSqlite::Bazy,
        17 => RodzajSqlite::Operacyjny,
        18 => RodzajSqlite::Danych,
        19 => RodzajSqlite::Integralnosci,
        20 => RodzajSqlite::Danych,
        21 => RodzajSqlite::Interfejsu,
        22 => RodzajSqlite::Operacyjny,
        23 | 24 => RodzajSqlite::Bazy,
        25 => RodzajSqlite::Interfejsu,
        26 => RodzajSqlite::Bazy,
        _ => RodzajSqlite::Bazy,
    }
}

fn opis_zdarzenia(kind: &str) -> Option<&'static str> {
    OPIS_ZDARZENIA.iter().find(|(k, _)| *k == kind).map(|(_, v)| *v)
}

fn status_polski(status: &str) -> (&str, &'static str) {
    match STATUSY.iter().find(|(k, _)| *k == status) {
        Some((_, (pl, ton))) => (*pl, *ton),
        None => (status, "info"),
    }
}

fn status_angielski(status: &str) -> &str {
    STATUSY_EN
        .iter()
        .find(|(k, _)| *k == status)
        .map(|(_, v)| *v)
        .unwrap_or(status)
}

/// Pierwsza linia po pozycji `od` zaczynająca się od `prefiks` (wzór `^<prefiks>(.*)$` z re.M).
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

/// `{task_id, status, status_pl, status_en, ton, tytul, wykonawca, tablica, wynik?, uwagi?}` albo None.
pub fn parsuj(tekst: &str) -> Option<Budzenie> {
    let m = WZOR_RE.captures(tekst)?;
    let grupa = |i: usize| m.get(i).map_or("", |g| g.as_str());
    let task_id = grupa(1);
    let status = grupa(2);
    let tytul = grupa(3);
    let wykonawca = grupa(4);
    let tablica = grupa(5);
    let (status_pl, ton) = status_polski(status);
    let koniec = m.get(0)?.end();
    let wynik = znajdz_linie(tekst, koniec, "Result: ").map(|s| system::py_strip(s).to_owned());
    let uwagi = znajdz_linie(tekst, koniec, "Review feedback: ").map(|s| system::py_strip(s).to_owned());
    Some(Budzenie {
        task_id: task_id.to_owned(),
        status: status.to_owned(),
        status_pl: status_pl.to_owned(),
        status_en: status_angielski(status).to_owned(),
        ton: ton.to_owned(),
        tytul: system::py_strip(tytul).to_owned(),
        wykonawca: wykonawca.to_owned(),
        tablica: tablica.to_owned(),
        wynik,
        uwagi,
    })
}

/// Raport rutyny w sesji (lustro dostarczenia crona): `{nazwa, tekst}` albo None.
pub fn rutyna(tekst: &str) -> Option<RaportRutyny> {
    let m = RUTYNA_RE.captures(tekst)?;
    let calosc = m.get(0)?;
    let nazwa = m.get(1)?;
    Some(RaportRutyny {
        nazwa: system::py_strip(nazwa.as_str()).to_owned(),
        tekst: system::py_strip(&tekst[calosc.end()..]).to_owned(),
    })
}

fn czy_koniec_linii(znak: char) -> bool {
    matches!(
        znak,
        '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

fn pierwsza_linia_splitlines(tekst: &str) -> &str {
    match tekst.char_indices().find(|&(_, znak)| czy_koniec_linii(znak)) {
        Some((pozycja, _)) => &tekst[..pozycja],
        None => tekst,
    }
}

/// `tekst[:limit]` z Pythona (limit None: cały napis, ujemny liczy od końca).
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

/// Pierwsza linia `str(tekst or "").strip().splitlines()` albo `str(tekst or "")[:limit]`, gdy po strip pusto.
pub fn pierwsza_linia(tekst: &str, limit: Option<i64>) -> String {
    let obcieta = system::py_strip(tekst);
    if obcieta.is_empty() {
        return przytnij(tekst, limit);
    }
    przytnij(pierwsza_linia_splitlines(obcieta), limit)
}

/// Tekst budzenia zgodny z szablonem Hermesa (`gateway.kanban.wake.message`), rozpoznawany przez `parsuj()`.
pub fn formatuj_budzenie(
    task_id: &str,
    zdarzenia: &[ZdarzenieBudzenia],
    title: &str,
    assignee: &str,
    board: &str,
    task_result: &str,
) -> String {
    let rodzaje: HashSet<&str> = zdarzenia
        .iter()
        .map(|z| z.kind.as_str())
        .filter(|kind| opis_zdarzenia(kind).is_some())
        .collect();
    let status = ZDARZENIA_BUDZENIA
        .iter()
        .filter(|kind| rodzaje.contains(**kind))
        .filter_map(|kind| opis_zdarzenia(kind))
        .collect::<Vec<_>>()
        .join("; ");
    let status = if status.is_empty() {
        "status changed".to_owned()
    } else {
        status
    };

    let mut wynik = String::new();
    let mut uwagi = String::new();
    for zdarzenie in zdarzenia {
        match zdarzenie.kind.as_str() {
            "completed" | "review_requested" => {
                if let Some(podsumowanie) = zdarzenie.payload.get("summary").filter(|v| manifest::prawdziwa(v)) {
                    wynik = pierwsza_linia(&manifest::tekst_pythona(podsumowanie), Some(200));
                } else if zdarzenie.kind == "completed" && !task_result.is_empty() {
                    wynik = pierwsza_linia(task_result, Some(160));
                }
            }
            "changes_requested" => {
                if let Some(powod) = zdarzenie.payload.get("reason").filter(|v| manifest::prawdziwa(v)) {
                    let powod = manifest::tekst_pythona(powod);
                    let slowa: Vec<&str> = system::py_split(&powod).collect();
                    uwagi = przytnij(&slowa.join(" "), Some(160));
                }
            }
            _ => {}
        }
    }

    let tytul_zrodlo = if title.is_empty() { task_id } else { title };
    let tytul_obciety = system::py_strip(tytul_zrodlo);
    let tytul_baza = if tytul_obciety.is_empty() {
        task_id
    } else {
        tytul_obciety
    };
    let tytul = przytnij(tytul_baza, Some(120));
    let wykonawca_obciety = system::py_strip(assignee);
    let wykonawca = if wykonawca_obciety.is_empty() {
        "unassigned"
    } else {
        wykonawca_obciety
    };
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
        BladBudzenia::Sqlite {
            rodzaj: RodzajSqlite::Zajety,
            ..
        }
    )
}

/// Kolejne odstępy (ms) domyślnego busy handlera SQLite: 0, 1, 2, 5, 10, 15, 20, 25, 25, 25, 50, 50, 100,
/// a potem 100 ms aż do limitu 2 s (jak `timeout=2.0` w Pythonie).
fn opoznienie_busy(numer: usize) -> u64 {
    const OPOZNIENIA: [u64; 13] = [0, 1, 2, 5, 10, 15, 20, 25, 25, 25, 50, 50, 100];
    OPOZNIENIA.get(numer).copied().unwrap_or(100)
}

/// Ponawia operację przy SQLITE_BUSY przez 2 s (jak timeout=2.0 sqlite3), z przerwaniem sygnałem.
pub fn ponawiaj<T>(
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
                przerwanie().map_err(|e| BladBudzenia::Rdzen(Blad::bez_sciezki(e)))?;
                if opoznienie > 0 {
                    std::thread::sleep(Duration::from_millis(opoznienie));
                    suma_ms += opoznienie;
                }
                przerwanie().map_err(|e| BladBudzenia::Rdzen(Blad::bez_sciezki(e)))?;
                numer += 1;
            }
            Err(blad) => return Err(blad),
        }
    }
}

fn sprawdz_tekst(wartosc: ValueRef<'_>, kolumna: &str) -> Result<(), BladBudzenia> {
    if let ValueRef::Text(bajty) = wartosc {
        if std::str::from_utf8(bajty).is_err() {
            return Err(blad_tekstu(kolumna, bajty));
        }
    }
    Ok(())
}

/// Tekst błędu CPython dla niepoprawnego UTF-8 w kolumnie SQLite: C-string kończy się na pierwszym zerze,
/// a każdy bajt od 0x80 w górę zastępuje U+FFFD.
fn tekst_nieutf8(bajty: &[u8]) -> String {
    let koniec = bajty.iter().position(|&b| b == 0).unwrap_or(bajty.len());
    let mut wynik = String::new();
    for &bajt in &bajty[..koniec] {
        if bajt < 0x80 {
            wynik.push(bajt as char);
        } else {
            wynik.push('\u{FFFD}');
        }
    }
    wynik
}

fn blad_tekstu(kolumna: &str, bajty: &[u8]) -> BladBudzenia {
    BladBudzenia::Sqlite {
        rodzaj: RodzajSqlite::Operacyjny,
        tekst: format!(
            "Could not decode to UTF-8 column '{kolumna}' with text '{}'",
            tekst_nieutf8(bajty)
        ),
    }
}

fn napis_float(f: f64) -> String {
    if f.is_nan() {
        return "nan".to_owned();
    }
    if f.is_infinite() {
        return if f < 0.0 { "-inf".to_owned() } else { "inf".to_owned() };
    }
    match serde_json::Number::from_f64(f) {
        Some(liczba) => manifest::tekst_pythona(&Value::Number(liczba)),
        None => f.to_string(),
    }
}

/// `str(bytes)` z Pythona, czyli `repr(bytes)` z literą `b`.
fn napis_bytes(bajty: &[u8]) -> String {
    let apostrof = bajty.contains(&b'\'') && !bajty.contains(&b'"');
    let cudzyslow = if apostrof { b'"' } else { b'\'' };
    let mut wynik = String::from("b");
    wynik.push(cudzyslow as char);
    for &bajt in bajty {
        match bajt {
            b'\\' => wynik.push_str("\\\\"),
            b'\t' => wynik.push_str("\\t"),
            b'\n' => wynik.push_str("\\n"),
            b'\r' => wynik.push_str("\\r"),
            x if x == cudzyslow => {
                wynik.push('\\');
                wynik.push(x as char);
            }
            x if (0x20..0x7f).contains(&x) => wynik.push(x as char),
            x => wynik.push_str(&format!("\\x{x:02x}")),
        }
    }
    wynik.push(cudzyslow as char);
    wynik
}

fn napis_z_sql(wartosc: ValueRef<'_>, kolumna: &str) -> Result<String, BladBudzenia> {
    Ok(match wartosc {
        ValueRef::Null => String::new(),
        ValueRef::Integer(i) => {
            if i == 0 {
                String::new()
            } else {
                i.to_string()
            }
        }
        ValueRef::Real(f) => {
            if f == 0.0 {
                String::new()
            } else {
                napis_float(f)
            }
        }
        ValueRef::Text(bajty) => std::str::from_utf8(bajty)
            .map_err(|_| blad_tekstu(kolumna, bajty))?
            .to_owned(),
        ValueRef::Blob(bajty) => {
            if bajty.is_empty() {
                String::new()
            } else {
                napis_bytes(bajty)
            }
        }
    })
}

fn zla_wartosc_int(zapis: &str) -> BladBudzenia {
    BladBudzenia::Rdzen(Blad::komunikat(
        Rodzaj::ZlaWartosc,
        format!("invalid literal for int() with base 10: {zapis}"),
    ))
}

fn parsuj_int(tekst: &str, zapis: &str) -> Result<i64, BladBudzenia> {
    let tekst = system::py_strip(tekst);
    let (ujemny, reszta) = match tekst.strip_prefix('-') {
        Some(reszta) => (true, reszta),
        None => (false, tekst.strip_prefix('+').unwrap_or(tekst)),
    };
    if reszta.is_empty() {
        return Err(zla_wartosc_int(zapis));
    }
    let mut wartosc: i128 = 0;
    let mut cyfra_przed = false;
    for znak in reszta.chars() {
        if znak == '_' {
            if !cyfra_przed {
                return Err(zla_wartosc_int(zapis));
            }
            cyfra_przed = false;
            continue;
        }
        if !znak.is_ascii_digit() {
            return Err(zla_wartosc_int(zapis));
        }
        wartosc = wartosc
            .checked_mul(10)
            .and_then(|w| w.checked_add(i128::from(znak as u8 - b'0')))
            .ok_or_else(|| BladBudzenia::Overflow("Python int too large to convert to SQLite INTEGER".to_owned()))?;
        cyfra_przed = true;
    }
    if !cyfra_przed {
        return Err(zla_wartosc_int(zapis));
    }
    if ujemny {
        wartosc = -wartosc;
    }
    if wartosc < i128::from(i64::MIN) || wartosc > i128::from(i64::MAX) {
        return Err(BladBudzenia::Overflow(
            "Python int too large to convert to SQLite INTEGER".to_owned(),
        ));
    }
    Ok(wartosc as i64)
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
        ValueRef::Null => Err(BladBudzenia::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "int() argument must be a string, a bytes-like object or a real number, not 'NoneType'",
        ))),
        ValueRef::Integer(i) => Ok(i),
        ValueRef::Real(f) => {
            if f.is_nan() {
                return Err(BladBudzenia::Rdzen(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "cannot convert float NaN to integer",
                )));
            }
            if f.is_infinite() {
                return Err(BladBudzenia::Overflow("cannot convert float infinity to integer".to_owned()));
            }
            let obcieta = f.trunc();
            if !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&obcieta) {
                return Err(BladBudzenia::Overflow(
                    "Python int too large to convert to SQLite INTEGER".to_owned(),
                ));
            }
            Ok(obcieta as i64)
        }
        ValueRef::Text(bajty) => {
            let tekst = std::str::from_utf8(bajty).map_err(|_| blad_tekstu(kolumna, bajty))?;
            parsuj_int(tekst, &system::repr_napisu(tekst))
        }
        ValueRef::Blob(bajty) => match std::str::from_utf8(bajty) {
            Ok(tekst) => parsuj_int(tekst, &napis_bytes(bajty)),
            Err(_) => Err(zla_wartosc_int(&napis_bytes(bajty))),
        },
    }
}

fn parsuj_payload(tekst: &str) -> Map<String, Value> {
    match serde_json::from_str::<Value>(tekst) {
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

struct Subskrypcja {
    task_id: String,
    chat_id: String,
    notifier_profile: String,
    last_event_id: i64,
}

/// Nowe zdarzenia budzenia kanbana dla subskrypcji `api_server` (tylko odczyt `kanban.db`).
pub fn zbierz_budzenia(
    kanban_db: &Path,
    kursory: &HashMap<String, i64>,
    board: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<BudzenieKanbana>, BladBudzenia> {
    let p = system::pathlib(kanban_db.as_os_str());
    if !p.is_file() {
        return Ok(Vec::new());
    }
    let prawdziwa = system::realpath(p.as_os_str()).map_err(|e| BladBudzenia::Rdzen(Blad::bez_sciezki(e)))?;
    let conn = ponawiaj(przerwanie, || {
        Connection::open_with_flags(&prawdziwa, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(BladBudzenia::from)
    })?;
    conn.busy_timeout(Duration::ZERO).map_err(BladBudzenia::from)?;
    ponawiaj(przerwanie, || conn.execute_batch("BEGIN").map_err(BladBudzenia::from))?;

    let istnieje = ponawiaj(przerwanie, || -> Result<bool, BladBudzenia> {
        let mut stmt = conn.prepare("SELECT 1 FROM sqlite_master WHERE name='kanban_notify_subs'")?;
        let mut rows = stmt.query([])?;
        Ok(rows.next()?.is_some())
    })?;
    if !istnieje {
        return Ok(Vec::new());
    }

    let subs = ponawiaj(przerwanie, || -> Result<Vec<Subskrypcja>, BladBudzenia> {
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
            for i in 0..5 {
                sprawdz_tekst(row.get_ref(i)?, &nazwy[i])?;
            }
            wynik.push(Subskrypcja {
                task_id: napis_z_sql(row.get_ref(0)?, &nazwy[0])?,
                chat_id: napis_z_sql(row.get_ref(1)?, &nazwy[1])?,
                notifier_profile: napis_z_sql(row.get_ref(3)?, &nazwy[3])?,
                last_event_id: int_z_sql(row.get_ref(5)?, &nazwy[5], true)?,
            });
        }
        Ok(wynik)
    })?;
    if subs.is_empty() {
        return Ok(Vec::new());
    }

    let miejsca = vec!["?"; ZDARZENIA_BUDZENIA.len()].join(",");
    let mut out = Vec::new();
    for sub in subs {
        if sub.task_id.is_empty() || sub.chat_id.is_empty() {
            continue;
        }
        let klucz = format!("{board}:{}:{}", sub.task_id, sub.chat_id);
        let kursor_od = sub.last_event_id.max(*kursory.get(&klucz).unwrap_or(&0));
        let sql = format!(
            "SELECT id, kind, payload FROM task_events \
             WHERE task_id = ? AND id > ? AND kind IN ({miejsca}) ORDER BY id ASC"
        );
        let (zdarzenia, max_id) = ponawiaj(przerwanie, || -> Result<(Vec<ZdarzenieBudzenia>, i64), BladBudzenia> {
            let mut stmt = conn.prepare(&sql)?;
            let nazwy = nazwy_kolumn(&stmt)?;
            let mut wartosci: Vec<SqlValue> = Vec::with_capacity(ZDARZENIA_BUDZENIA.len() + 2);
            wartosci.push(SqlValue::Text(sub.task_id.clone()));
            wartosci.push(SqlValue::Integer(kursor_od));
            for kind in ZDARZENIA_BUDZENIA {
                wartosci.push(SqlValue::Text(kind.to_owned()));
            }
            let mut rows = stmt.query(rusqlite::params_from_iter(wartosci.iter()))?;
            let mut zdarzenia = Vec::new();
            let mut max_id = kursor_od;
            while let Some(row) = rows.next()? {
                for i in 0..3 {
                    sprawdz_tekst(row.get_ref(i)?, &nazwy[i])?;
                }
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
                zdarzenia.push(ZdarzenieBudzenia { kind, payload });
            }
            Ok((zdarzenia, max_id))
        })?;
        if zdarzenia.is_empty() {
            continue;
        }

        let (title, assignee, task_result) = ponawiaj(przerwanie, || -> Result<(String, String, String), BladBudzenia> {
            let mut stmt = conn.prepare("SELECT title, assignee, result FROM tasks WHERE id = ?")?;
            let nazwy = nazwy_kolumn(&stmt)?;
            let mut rows = stmt.query(rusqlite::params![sub.task_id])?;
            let Some(row) = rows.next()? else {
                return Ok((String::new(), String::new(), String::new()));
            };
            for i in 0..3 {
                sprawdz_tekst(row.get_ref(i)?, &nazwy[i])?;
            }
            Ok((
                napis_z_sql(row.get_ref(0)?, &nazwy[0])?,
                napis_z_sql(row.get_ref(1)?, &nazwy[1])?,
                napis_z_sql(row.get_ref(2)?, &nazwy[2])?,
            ))
        })?;
        let tekst = formatuj_budzenie(&sub.task_id, &zdarzenia, &title, &assignee, board, &task_result);
        let agent = system::py_strip(&sub.notifier_profile).to_owned();
        out.push(BudzenieKanbana {
            klucz,
            board: board.to_owned(),
            task_id: sub.task_id,
            chat_id: sub.chat_id,
            agent,
            kursor: max_id,
            tekst,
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
        for (status, (pl, ton)) in STATUSY {
            let tekst = szablon("t_1", status, "X", "a", "b");
            let b = parsuj(&tekst).unwrap();
            assert_eq!(b.status_pl, pl);
            assert_eq!(b.ton, ton);
            let oczekiwany_en = STATUSY_EN.iter().find(|(k, _)| *k == status).unwrap().1;
            assert_eq!(b.status_en, oczekiwany_en);
        }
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
        let tekst = formatuj_budzenie(
            "t_ab12",
            &zdarzenia,
            "Stopka. Wersja 2",
            "jarvo-web",
            "default",
            "",
        );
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
        assert!(zbierz_budzenia(&sciezka, &kursory, "default", &mut przerwanie).unwrap().is_empty());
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
            Err(BladBudzenia::Sqlite {
                rodzaj: RodzajSqlite::Bazy,
                ..
            })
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
            Err::<(), _>(BladBudzenia::Sqlite {
                rodzaj: RodzajSqlite::Zajety,
                tekst: "database is locked".to_owned(),
            })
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
        let BladBudzenia::Sqlite { tekst, .. } = blad_tekstu("payload", b"\xe2\x82") else {
            panic!("oczekiwano bledu SQLite");
        };
        assert_eq!(
            tekst,
            "Could not decode to UTF-8 column 'payload' with text '\u{FFFD}\u{FFFD}'"
        );
        let BladBudzenia::Sqlite { tekst, .. } = blad_tekstu("payload", b"\xff\x00abc") else {
            panic!("oczekiwano bledu SQLite");
        };
        assert_eq!(tekst, "Could not decode to UTF-8 column 'payload' with text '\u{FFFD}'");
        let BladBudzenia::Sqlite { tekst, .. } = blad_tekstu("payload", b"ok \xc3\xa9 \xff") else {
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
        let Err(BladBudzenia::Sqlite {
            rodzaj: RodzajSqlite::Operacyjny,
            tekst,
        }) = wynik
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
