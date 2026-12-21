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

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::types::ValueRef;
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZdarzenieBudzenia {
    pub kind: String,
    pub podsumowanie: Option<String>,
    pub powod: Option<String>,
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

/// Błąd zbierania budzeń: błąd SQLite, błąd kursora z wiązania, błąd rdzenia albo zbyt duża liczba.
#[derive(Debug)]
pub enum BladBudzenia<E> {
    Sqlite { rodzaj: RodzajSqlite, tekst: String },
    Kursor(E),
    Rdzen(Blad),
    Overflow(String),
}

trait KodSqlite {
    fn kod(self) -> i32;
}

impl KodSqlite for i32 {
    fn kod(self) -> i32 {
        self
    }
}

impl KodSqlite for std::num::NonZero<i32> {
    fn kod(self) -> i32 {
        self.get()
    }
}

impl<E> From<SqliteError> for BladBudzenia<E> {
    fn from(blad: SqliteError) -> Self {
        match blad {
            SqliteError::SqliteFailure(blad_sqlite, komunikat) => {
                let kod = blad_sqlite.extended_code.kod();
                let tekst = komunikat.unwrap_or_else(|| format!("SQLite error code {kod}"));
                let rodzaj = rodzaj_sqlite(kod & 0xff);
                BladBudzenia::Sqlite { rodzaj, tekst }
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

struct DopasowanieWzoru {
    task_id: String,
    status: String,
    tytul: String,
    wykonawca: String,
    tablica: String,
    koniec: usize,
}

fn koniec_niespacjow(tekst: &str, start: usize) -> usize {
    for (wzgledny, znak) in tekst[start..].char_indices() {
        if system::py_isspace(znak) {
            return start + wzgledny;
        }
    }
    tekst.len()
}

/// Dopasowanie `WZOR` z `re.S` od początku tekstu: grupę tytułu bierzemy zachłannie (ostatni ważny
/// `\nAssignee: @...\nBoard: ...`), grupę statusu leniwie (pierwszy `.` z kontynuacją `\nTitle: `).
fn dopasuj_wzor(tekst: &str) -> Option<DopasowanieWzoru> {
    const PREFIKS: &str = "[kanban] Task ";
    const PO_TYTULE: &str = "\nTitle: ";
    const PRZED_WYKONAWCA: &str = "\nAssignee: @";
    const PRZED_TABLICA: &str = "\nBoard: ";

    if !tekst.starts_with(PREFIKS) {
        return None;
    }
    let po_task = PREFIKS.len();
    let koniec_id = koniec_niespacjow(tekst, po_task);
    if koniec_id == po_task {
        return None;
    }
    let task_id = tekst[po_task..koniec_id].to_owned();
    if tekst.as_bytes().get(koniec_id) != Some(&b' ') {
        return None;
    }
    let poczatek_statusu = koniec_id + 1;

    let mut pozycja_kropki = None;
    for (wzgledny, znak) in tekst[poczatek_statusu..].char_indices() {
        let pozycja = poczatek_statusu + wzgledny;
        if znak == '.' && pozycja > poczatek_statusu && tekst[pozycja + 1..].starts_with(PO_TYTULE) {
            pozycja_kropki = Some(pozycja);
            break;
        }
    }
    let kropka = pozycja_kropki?;
    let status = tekst[poczatek_statusu..kropka].to_owned();
    let po_tytule = kropka + 1 + PO_TYTULE.len();

    let mut szukaj_do = tekst.len();
    let mut dopasowanie_ogona = None;
    while let Some(pozycja) = tekst[..szukaj_do].rfind(PRZED_WYKONAWCA) {
        if pozycja < po_tytule {
            break;
        }
        let poczatek_wykonawcy = pozycja + PRZED_WYKONAWCA.len();
        let koniec_wykonawcy = koniec_niespacjow(tekst, poczatek_wykonawcy);
        if koniec_wykonawcy > poczatek_wykonawcy && tekst[koniec_wykonawcy..].starts_with(PRZED_TABLICA) {
            let poczatek_tablicy = koniec_wykonawcy + PRZED_TABLICA.len();
            let koniec_tablicy = koniec_niespacjow(tekst, poczatek_tablicy);
            if koniec_tablicy > poczatek_tablicy {
                dopasowanie_ogona = Some((
                    pozycja,
                    poczatek_wykonawcy,
                    koniec_wykonawcy,
                    poczatek_tablicy,
                    koniec_tablicy,
                ));
                break;
            }
        }
        if pozycja == 0 {
            break;
        }
        szukaj_do = pozycja;
    }
    let (pozycja_tytulu, poczatek_wykonawcy, koniec_wykonawcy, poczatek_tablicy, koniec_tablicy) = dopasowanie_ogona?;
    Some(DopasowanieWzoru {
        task_id,
        status,
        tytul: tekst[po_tytule..pozycja_tytulu].to_owned(),
        wykonawca: tekst[poczatek_wykonawcy..koniec_wykonawcy].to_owned(),
        tablica: tekst[poczatek_tablicy..koniec_tablicy].to_owned(),
        koniec: koniec_tablicy,
    })
}

/// Pierwsza linia po pozycji `od` zaczynająca się od `prefiks` (wzór `^<prefiks>(.*)$` z re.M).
fn znajdz_linie<'a>(tekst: &'a str, od: usize, prefiks: &str) -> Option<&'a str> {
    let mut pozycja = od;
    if pozycja > 0 && tekst.as_bytes().get(pozycja - 1) != Some(&b'\n') {
        let wzgledna = tekst[pozycja..].find('\n')?;
        pozycja += wzgledna + 1;
    }
    loop {
        if tekst[pozycja..].starts_with(prefiks) {
            let reszta = &tekst[pozycja + prefiks.len()..];
            let koniec = reszta.find('\n').unwrap_or(reszta.len());
            return Some(&reszta[..koniec]);
        }
        let wzgledna = tekst[pozycja..].find('\n')?;
        pozycja += wzgledna + 1;
    }
}

/// `{task_id, status, status_pl, status_en, ton, tytul, wykonawca, tablica, wynik?, uwagi?}` albo None.
pub fn parsuj(tekst: &str) -> Option<Budzenie> {
    let wzor = dopasuj_wzor(tekst)?;
    let (status_pl, ton) = status_polski(&wzor.status);
    let status_en = status_angielski(&wzor.status).to_owned();
    let status_pl = status_pl.to_owned();
    let wynik = znajdz_linie(tekst, wzor.koniec, "Result: ").map(|s| system::py_strip(s).to_owned());
    let uwagi = znajdz_linie(tekst, wzor.koniec, "Review feedback: ").map(|s| system::py_strip(s).to_owned());
    Some(Budzenie {
        task_id: wzor.task_id,
        status: wzor.status,
        status_pl,
        status_en,
        ton: ton.to_owned(),
        tytul: system::py_strip(&wzor.tytul).to_owned(),
        wykonawca: wzor.wykonawca,
        tablica: wzor.tablica,
        wynik,
        uwagi,
    })
}

/// Raport rutyny w sesji (lustro dostarczenia crona): `{nazwa, tekst}` albo None.
pub fn rutyna(tekst: &str) -> Option<RaportRutyny> {
    const PREFIKS: &str = "[Cron delivery: ";
    if !tekst.starts_with(PREFIKS) {
        return None;
    }
    let poczatek = PREFIKS.len();
    let reszta = &tekst[poczatek..];
    let mut liczba = 0usize;
    let mut koniec_grupy = 0usize;
    let mut za_duzo = false;
    for (wzgledny, znak) in reszta.char_indices() {
        if znak == ']' || znak == '\n' {
            break;
        }
        liczba += 1;
        if liczba > 200 {
            za_duzo = true;
            break;
        }
        koniec_grupy = wzgledny + znak.len_utf8();
    }
    if za_duzo || liczba == 0 || !reszta[koniec_grupy..].starts_with(']') {
        return None;
    }
    let mut koniec = poczatek + koniec_grupy + 1;
    if tekst.as_bytes().get(koniec) == Some(&b'\n') {
        koniec += 1;
    }
    Some(RaportRutyny {
        nazwa: system::py_strip(&tekst[poczatek..poczatek + koniec_grupy]).to_owned(),
        tekst: system::py_strip(&tekst[koniec..]).to_owned(),
    })
}

fn czy_koniec_linii(znak: char) -> bool {
    matches!(
        znak,
        '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

fn pierwsza_linia_splitlines(tekst: &str) -> &str {
    for (pozycja, znak) in tekst.char_indices() {
        if czy_koniec_linii(znak) {
            return &tekst[..pozycja];
        }
    }
    tekst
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
    title: Option<&str>,
    assignee: Option<&str>,
    board: Option<&str>,
    task_result: Option<&str>,
) -> String {
    let rodzaje: HashSet<&str> = zdarzenia
        .iter()
        .map(|z| z.kind.as_str())
        .filter(|kind| opis_zdarzenia(kind).is_some())
        .collect();
    let opisy: Vec<&str> = ZDARZENIA_BUDZENIA
        .iter()
        .filter(|kind| rodzaje.contains(**kind))
        .filter_map(|kind| opis_zdarzenia(kind))
        .collect();
    let status = if opisy.is_empty() {
        "status changed".to_owned()
    } else {
        opisy.join("; ")
    };

    let mut wynik = String::new();
    let mut uwagi = String::new();
    for zdarzenie in zdarzenia {
        if (zdarzenie.kind == "completed" || zdarzenie.kind == "review_requested")
            && let Some(podsumowanie) = &zdarzenie.podsumowanie
        {
            wynik = pierwsza_linia(podsumowanie, Some(200));
        }
        if zdarzenie.kind == "completed"
            && zdarzenie.podsumowanie.is_none()
            && let Some(wynik_zadania) = task_result
        {
            wynik = pierwsza_linia(wynik_zadania, Some(160));
        }
        if zdarzenie.kind == "changes_requested"
            && let Some(powod) = &zdarzenie.powod
        {
            let slowa: Vec<&str> = system::py_split(powod).collect();
            uwagi = przytnij(&slowa.join(" "), Some(160));
        }
    }

    let tytul_baza = title.unwrap_or(task_id);
    let tytul_obciety = system::py_strip(tytul_baza);
    let tytul_zrodlo = if tytul_obciety.is_empty() {
        task_id
    } else {
        tytul_obciety
    };
    let tytul = przytnij(tytul_zrodlo, Some(120));
    let wykonawca_obciety = system::py_strip(assignee.unwrap_or(""));
    let wykonawca = if wykonawca_obciety.is_empty() {
        "unassigned"
    } else {
        wykonawca_obciety
    };
    let board_tekst = board.unwrap_or("default");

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

fn jest_zajety<E>(blad: &BladBudzenia<E>) -> bool {
    matches!(
        blad,
        BladBudzenia::Sqlite {
            rodzaj: RodzajSqlite::Zajety,
            ..
        }
    )
}

/// Ponawia operację przy SQLITE_BUSY przez 2 s (jak timeout=2.0 sqlite3), z przerwaniem sygnałem.
fn ponawiaj<E, T>(
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    mut proba: impl FnMut() -> Result<T, BladBudzenia<E>>,
) -> Result<T, BladBudzenia<E>> {
    let limit = Duration::from_secs(2);
    let krok = Duration::from_millis(10);
    let start = Instant::now();
    loop {
        match proba() {
            Ok(wynik) => return Ok(wynik),
            Err(blad) if jest_zajety(&blad) => {
                let uplynelo = start.elapsed();
                if uplynelo >= limit {
                    return Err(blad);
                }
                przerwanie().map_err(|e| BladBudzenia::Rdzen(Blad::bez_sciezki(e)))?;
                std::thread::sleep(std::cmp::min(krok, limit.saturating_sub(uplynelo)));
                przerwanie().map_err(|e| BladBudzenia::Rdzen(Blad::bez_sciezki(e)))?;
            }
            Err(blad) => return Err(blad),
        }
    }
}

#[derive(Debug, Clone)]
enum SqlWartosc {
    Null,
    Integer(i64),
    Real(f64),
    Tekst(Vec<u8>),
    Blob(Vec<u8>),
}

impl SqlWartosc {
    fn z_ref(wartosc: ValueRef<'_>) -> Self {
        match wartosc {
            ValueRef::Null => SqlWartosc::Null,
            ValueRef::Integer(i) => SqlWartosc::Integer(i),
            ValueRef::Real(f) => SqlWartosc::Real(f),
            ValueRef::Text(b) => SqlWartosc::Tekst(b.to_vec()),
            ValueRef::Blob(b) => SqlWartosc::Blob(b.to_vec()),
        }
    }

    fn sprawdz_tekst<E>(&self, kolumna: &str) -> Result<(), BladBudzenia<E>> {
        if let SqlWartosc::Tekst(bajty) = self {
            std::str::from_utf8(bajty).map_err(|_| blad_tekstu(kolumna, bajty))?;
        }
        Ok(())
    }

    fn prawdziwa(&self) -> bool {
        match self {
            SqlWartosc::Null => false,
            SqlWartosc::Integer(i) => *i != 0,
            SqlWartosc::Real(f) => *f != 0.0,
            SqlWartosc::Tekst(b) | SqlWartosc::Blob(b) => !b.is_empty(),
        }
    }

    fn na_napis<E>(&self, kolumna: &str) -> Result<String, BladBudzenia<E>> {
        match self {
            SqlWartosc::Null => Ok(String::new()),
            SqlWartosc::Integer(i) => Ok(if *i == 0 { String::new() } else { i.to_string() }),
            SqlWartosc::Real(f) => Ok(if *f == 0.0 { String::new() } else { napis_float(*f) }),
            SqlWartosc::Tekst(bajty) => {
                let tekst = std::str::from_utf8(bajty).map_err(|_| blad_tekstu(kolumna, bajty))?;
                Ok(tekst.to_owned())
            }
            SqlWartosc::Blob(bajty) => Ok(if bajty.is_empty() {
                String::new()
            } else {
                napis_bytes(bajty)
            }),
        }
    }

    fn na_int<E>(&self, kolumna: &str) -> Result<i64, BladBudzenia<E>> {
        match self {
            SqlWartosc::Null => Ok(0),
            SqlWartosc::Integer(i) => Ok(*i),
            SqlWartosc::Real(f) => {
                if f.is_nan() {
                    return Err(BladBudzenia::Rdzen(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "cannot convert float NaN to integer",
                    )));
                }
                if f.is_infinite() {
                    return Err(BladBudzenia::Overflow(
                        "cannot convert float infinity to integer".to_owned(),
                    ));
                }
                let obcieta = f.trunc();
                if !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&obcieta) {
                    return Err(BladBudzenia::Overflow(
                        "Python int too large to convert to SQLite INTEGER".to_owned(),
                    ));
                }
                Ok(obcieta as i64)
            }
            SqlWartosc::Tekst(bajty) => {
                let tekst = std::str::from_utf8(bajty).map_err(|_| blad_tekstu(kolumna, bajty))?;
                if tekst.is_empty() {
                    return Ok(0);
                }
                parsuj_int(tekst).map_err(|blad| blad_int(blad, system::repr_napisu(tekst)))
            }
            SqlWartosc::Blob(bajty) => {
                if bajty.is_empty() {
                    return Ok(0);
                }
                parsuj_int_bytes(bajty).map_err(|blad| blad_int(blad, napis_bytes(bajty)))
            }
        }
    }
}

fn blad_tekstu<E>(kolumna: &str, bajty: &[u8]) -> BladBudzenia<E> {
    BladBudzenia::Sqlite {
        rodzaj: RodzajSqlite::Operacyjny,
        tekst: format!(
            "Could not decode to UTF-8 column '{kolumna}' with text '{}'",
            String::from_utf8_lossy(bajty)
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

enum BladInt {
    Zly,
    ZaDuzy,
}

fn blad_int<E>(blad: BladInt, zapis: String) -> BladBudzenia<E> {
    match blad {
        BladInt::Zly => BladBudzenia::Rdzen(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("invalid literal for int() with base 10: {zapis}"),
        )),
        BladInt::ZaDuzy => BladBudzenia::Overflow("Python int too large to convert to SQLite INTEGER".to_owned()),
    }
}

fn parsuj_int(tekst: &str) -> Result<i64, BladInt> {
    let obciety = system::py_strip(tekst);
    parsuj_int_znaki(obciety.chars())
}

fn parsuj_int_bytes(bajty: &[u8]) -> Result<i64, BladInt> {
    let odstep = |b: &u8| matches!(*b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    let start = bajty.iter().position(|b| !odstep(b)).unwrap_or(bajty.len());
    let koniec = bajty.iter().rposition(|b| !odstep(b)).map_or(start, |i| i + 1);
    let kawalek = &bajty[start..koniec];
    if kawalek.is_empty() {
        return Err(BladInt::Zly);
    }
    let mut znaki = Vec::with_capacity(kawalek.len());
    for &bajt in kawalek {
        if bajt.is_ascii() {
            znaki.push(bajt as char);
        } else {
            return Err(BladInt::Zly);
        }
    }
    parsuj_int_znaki(znaki.into_iter())
}

fn parsuj_int_znaki<I: Iterator<Item = char>>(znaki: I) -> Result<i64, BladInt> {
    let mut iter = znaki.peekable();
    let mut ujemny = false;
    match iter.peek().copied() {
        Some('+') => {
            iter.next();
        }
        Some('-') => {
            ujemny = true;
            iter.next();
        }
        _ => {}
    }
    let mut cyfry = String::new();
    let mut poprzedni_digit = false;
    let mut jakakolwiek = false;
    for znak in iter {
        if znak == '_' {
            if !poprzedni_digit {
                return Err(BladInt::Zly);
            }
            poprzedni_digit = false;
            continue;
        }
        if znak.is_ascii_digit() {
            cyfry.push(znak);
            jakakolwiek = true;
            poprzedni_digit = true;
        } else {
            return Err(BladInt::Zly);
        }
    }
    if !jakakolwiek || !poprzedni_digit {
        return Err(BladInt::Zly);
    }
    let mut wartosc: i128 = 0;
    for znak in cyfry.chars() {
        let cyfra = i128::from(znak as u8 - b'0');
        wartosc = wartosc
            .checked_mul(10)
            .and_then(|w| w.checked_add(cyfra))
            .ok_or(BladInt::ZaDuzy)?;
    }
    if ujemny {
        wartosc = -wartosc;
    }
    if wartosc < i128::from(i64::MIN) || wartosc > i128::from(i64::MAX) {
        return Err(BladInt::ZaDuzy);
    }
    Ok(wartosc as i64)
}

fn payload_z_bazy<E>(wartosc: &SqlWartosc) -> Result<Option<Map<String, Value>>, BladBudzenia<E>> {
    if !wartosc.prawdziwa() {
        return Ok(None);
    }
    if let SqlWartosc::Tekst(bajty) = wartosc {
        let tekst = std::str::from_utf8(bajty).map_err(|_| blad_tekstu("payload", bajty))?;
        return Ok(match serde_json::from_str::<Value>(tekst) {
            Ok(Value::Object(mapa)) => Some(mapa),
            _ => None,
        });
    }
    Ok(None)
}

#[derive(Debug)]
struct Subskrypcja {
    task_id: SqlWartosc,
    chat_id: SqlWartosc,
    thread_id: SqlWartosc,
    notifier_profile: SqlWartosc,
    delivery_mode: SqlWartosc,
    last_event_id: SqlWartosc,
}

#[derive(Debug)]
struct WierszZdarzenia {
    id: SqlWartosc,
    kind: SqlWartosc,
    payload: SqlWartosc,
}

#[derive(Debug)]
struct WierszZadania {
    title: SqlWartosc,
    assignee: SqlWartosc,
    result: SqlWartosc,
}

/// Nowe zdarzenia budzenia kanbana dla subskrypcji `api_server` (tylko odczyt `kanban.db`).
pub fn zbierz_budzenia<E>(
    kanban_db: &Path,
    kursory: &mut dyn FnMut(&str) -> Result<i64, E>,
    board: &str,
    board_format: Option<&str>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<BudzenieKanbana>, BladBudzenia<E>> {
    let p = system::pathlib(kanban_db.as_os_str());
    if !p.is_file() {
        return Ok(Vec::new());
    }
    let prawdziwa: PathBuf = system::realpath(p.as_os_str()).map_err(|e| BladBudzenia::Rdzen(Blad::bez_sciezki(e)))?;
    let conn = ponawiaj(przerwanie, || {
        Connection::open_with_flags(&prawdziwa, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(BladBudzenia::from)
    })?;
    conn.busy_timeout(Duration::ZERO).map_err(BladBudzenia::from)?;
    ponawiaj(przerwanie, || conn.execute_batch("BEGIN").map_err(BladBudzenia::from))?;

    let istnieje = ponawiaj(przerwanie, || -> Result<bool, BladBudzenia<E>> {
        let mut stmt = conn.prepare("SELECT 1 FROM sqlite_master WHERE name='kanban_notify_subs'")?;
        let mut rows = stmt.query([])?;
        Ok(rows.next()?.is_some())
    })?;
    if !istnieje {
        return Ok(Vec::new());
    }

    let subs = ponawiaj(przerwanie, || -> Result<Vec<Subskrypcja>, BladBudzenia<E>> {
        let mut stmt = conn.prepare(
            "SELECT task_id, chat_id, thread_id, notifier_profile, delivery_mode, last_event_id \
             FROM kanban_notify_subs \
             WHERE LOWER(platform) = 'api_server' AND delivery_mode IN ('notify+wake', 'wake') \
             ORDER BY created_at ASC, task_id ASC",
        )?;
        let mut rows = stmt.query([])?;
        let mut wynik = Vec::new();
        while let Some(row) = rows.next()? {
            wynik.push(Subskrypcja {
                task_id: SqlWartosc::z_ref(row.get_ref(0)?),
                chat_id: SqlWartosc::z_ref(row.get_ref(1)?),
                thread_id: SqlWartosc::z_ref(row.get_ref(2)?),
                notifier_profile: SqlWartosc::z_ref(row.get_ref(3)?),
                delivery_mode: SqlWartosc::z_ref(row.get_ref(4)?),
                last_event_id: SqlWartosc::z_ref(row.get_ref(5)?),
            });
        }
        Ok(wynik)
    })?;
    if subs.is_empty() {
        return Ok(Vec::new());
    }
    for sub in &subs {
        sub.task_id.sprawdz_tekst("task_id")?;
        sub.chat_id.sprawdz_tekst("chat_id")?;
        sub.thread_id.sprawdz_tekst("thread_id")?;
        sub.notifier_profile.sprawdz_tekst("notifier_profile")?;
        sub.delivery_mode.sprawdz_tekst("delivery_mode")?;
        sub.last_event_id.sprawdz_tekst("last_event_id")?;
    }

    let mut out = Vec::new();
    for sub in subs {
        let task_id = sub.task_id.na_napis("task_id")?;
        let chat_id = sub.chat_id.na_napis("chat_id")?;
        if task_id.is_empty() || chat_id.is_empty() {
            continue;
        }
        let klucz = format!("{board}:{task_id}:{chat_id}");
        let z_bazy = sub.last_event_id.na_int("last_event_id")?;
        let z_kursorow = kursory(&klucz).map_err(BladBudzenia::Kursor)?;
        let kursor_od = z_bazy.max(z_kursorow);

        let wiersze = ponawiaj(przerwanie, || -> Result<Vec<WierszZdarzenia>, BladBudzenia<E>> {
            let mut stmt = conn.prepare(
                "SELECT id, kind, payload FROM task_events \
                 WHERE task_id = ? AND id > ? AND kind IN (?,?,?,?,?,?,?,?) ORDER BY id ASC",
            )?;
            let mut rows = stmt.query(rusqlite::params![
                task_id,
                kursor_od,
                ZDARZENIA_BUDZENIA[0],
                ZDARZENIA_BUDZENIA[1],
                ZDARZENIA_BUDZENIA[2],
                ZDARZENIA_BUDZENIA[3],
                ZDARZENIA_BUDZENIA[4],
                ZDARZENIA_BUDZENIA[5],
                ZDARZENIA_BUDZENIA[6],
                ZDARZENIA_BUDZENIA[7],
            ])?;
            let mut wynik = Vec::new();
            while let Some(row) = rows.next()? {
                wynik.push(WierszZdarzenia {
                    id: SqlWartosc::z_ref(row.get_ref(0)?),
                    kind: SqlWartosc::z_ref(row.get_ref(1)?),
                    payload: SqlWartosc::z_ref(row.get_ref(2)?),
                });
            }
            Ok(wynik)
        })?;
        if wiersze.is_empty() {
            continue;
        }
        for wiersz in &wiersze {
            wiersz.id.sprawdz_tekst("id")?;
            wiersz.kind.sprawdz_tekst("kind")?;
            wiersz.payload.sprawdz_tekst("payload")?;
        }

        let mut zdarzenia_formatu = Vec::with_capacity(wiersze.len());
        let mut rodzaje = Vec::with_capacity(wiersze.len());
        let mut max_id = kursor_od;
        for wiersz in wiersze {
            let eid = wiersz.id.na_int("id")?;
            if eid > max_id {
                max_id = eid;
            }
            let payload = payload_z_bazy(&wiersz.payload)?;
            let kind = wiersz.kind.na_napis("kind")?;
            let podsumowanie = payload
                .as_ref()
                .and_then(|mapa| mapa.get("summary"))
                .filter(|v| manifest::prawdziwa(v))
                .filter(|_| kind == "completed" || kind == "review_requested")
                .map(manifest::tekst_pythona);
            let powod = payload
                .as_ref()
                .and_then(|mapa| mapa.get("reason"))
                .filter(|v| manifest::prawdziwa(v))
                .filter(|_| kind == "changes_requested")
                .map(manifest::tekst_pythona);
            rodzaje.push(kind.clone());
            zdarzenia_formatu.push(ZdarzenieBudzenia {
                kind,
                podsumowanie,
                powod,
            });
        }

        let zadanie = ponawiaj(przerwanie, || -> Result<Option<WierszZadania>, BladBudzenia<E>> {
            let mut stmt = conn.prepare("SELECT title, assignee, result FROM tasks WHERE id = ?")?;
            let mut rows = stmt.query(rusqlite::params![task_id])?;
            if let Some(row) = rows.next()? {
                Ok(Some(WierszZadania {
                    title: SqlWartosc::z_ref(row.get_ref(0)?),
                    assignee: SqlWartosc::z_ref(row.get_ref(1)?),
                    result: SqlWartosc::z_ref(row.get_ref(2)?),
                }))
            } else {
                Ok(None)
            }
        })?;
        let (title, assignee, task_result) = match zadanie {
            Some(zadanie) => {
                zadanie.title.sprawdz_tekst("title")?;
                zadanie.assignee.sprawdz_tekst("assignee")?;
                zadanie.result.sprawdz_tekst("result")?;
                (
                    zadanie.title.na_napis("title")?,
                    zadanie.assignee.na_napis("assignee")?,
                    zadanie.result.na_napis("result")?,
                )
            }
            None => (String::new(), String::new(), String::new()),
        };
        let title_opt = if title.is_empty() { None } else { Some(title.as_str()) };
        let assignee_opt = if assignee.is_empty() {
            None
        } else {
            Some(assignee.as_str())
        };
        let task_result_opt = if task_result.is_empty() {
            None
        } else {
            Some(task_result.as_str())
        };
        let tekst = formatuj_budzenie(
            &task_id,
            &zdarzenia_formatu,
            title_opt,
            assignee_opt,
            board_format,
            task_result_opt,
        );
        let agent = system::py_strip(&sub.notifier_profile.na_napis("notifier_profile")?).to_owned();
        out.push(BudzenieKanbana {
            klucz,
            board: board.to_owned(),
            task_id,
            chat_id,
            agent,
            kursor: max_id,
            tekst,
            zdarzenia: rodzaje,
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

    fn katalog_testowy(nazwa: &str) -> PathBuf {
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
        let zdarzenia = vec![ZdarzenieBudzenia {
            kind: "completed".to_owned(),
            podsumowanie: None,
            powod: None,
        }];
        let tekst = formatuj_budzenie(
            "t_ab12",
            &zdarzenia,
            Some("Stopka. Wersja 2"),
            Some("jarvo-web"),
            Some("default"),
            None,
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
            ZdarzenieBudzenia {
                kind: "blocked".to_owned(),
                podsumowanie: None,
                powod: None,
            },
            ZdarzenieBudzenia {
                kind: "completed".to_owned(),
                podsumowanie: Some("pierwsza linia\ndruga".to_owned()),
                powod: None,
            },
            ZdarzenieBudzenia {
                kind: "nieznany".to_owned(),
                podsumowanie: None,
                powod: None,
            },
        ];
        let tekst = formatuj_budzenie("t_1", &zdarzenia, None, None, None, Some("wynik zadania"));
        assert!(tekst.starts_with(
            "[kanban] Task t_1 completed; blocked; needs attention.\nTitle: t_1\nAssignee: @unassigned\n\
                 Board: default\n"
        ));
        assert!(tekst.contains("\nResult: pierwsza linia\n"));
        assert!(tekst.ends_with("\n\nCheck the result or decide the next step."));

        let zdarzenia = vec![ZdarzenieBudzenia {
            kind: "completed".to_owned(),
            podsumowanie: None,
            powod: None,
        }];
        let tekst = formatuj_budzenie("t_2", &zdarzenia, None, None, None, Some("krótki wynik"));
        assert!(tekst.contains("\nResult: krótki wynik\n"));

        let zdarzenia = vec![ZdarzenieBudzenia {
            kind: "review_requested".to_owned(),
            podsumowanie: None,
            powod: None,
        }];
        let tekst = formatuj_budzenie("t_3", &zdarzenia, None, None, None, Some("nie używaj"));
        assert!(!tekst.contains("Result:"));

        let zdarzenia = vec![ZdarzenieBudzenia {
            kind: "changes_requested".to_owned(),
            podsumowanie: None,
            powod: Some("  brak   testów\nproszę  ".to_owned()),
        }];
        let tekst = formatuj_budzenie("t_4", &zdarzenia, Some("  "), Some("  "), Some("plansza"), None);
        assert!(tekst.contains("\nReview feedback: brak testów proszę\n"));
        assert!(tekst.contains("\nTitle: t_4\n"));
        assert!(tekst.contains("\nAssignee: @unassigned\n"));
        assert!(tekst.contains("\nBoard: plansza\n"));
    }

    #[test]
    fn formatuj_budzenie_pusty_status_i_limity() {
        let tekst = formatuj_budzenie("t_1", &[], None, None, None, None);
        assert!(tekst.starts_with("[kanban] Task t_1 status changed.\n"));
        let dlugi_tytul = "a".repeat(130);
        let zdarzenia = vec![ZdarzenieBudzenia {
            kind: "changes_requested".to_owned(),
            podsumowanie: None,
            powod: Some("b".repeat(170)),
        }];
        let tekst = formatuj_budzenie("t_2", &zdarzenia, Some(&dlugi_tytul), None, None, None);
        assert!(tekst.contains(&format!("\nTitle: {}\n", "a".repeat(120))));
        assert!(tekst.contains(&format!("\nReview feedback: {}\n", "b".repeat(160))));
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

        let mut zero = |_klucz: &str| Ok::<i64, ()>(0);
        let mut przerwanie = || Ok::<(), io::Error>(());
        let lista = zbierz_budzenia(&sciezka, &mut zero, "default", Some("default"), &mut przerwanie).unwrap();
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

        let mut kursor = |klucz: &str| Ok::<i64, ()>(if klucz == "default:t_blk:jarvo_w1_jarvo" { 2 } else { 0 });
        assert!(
            zbierz_budzenia(&sciezka, &mut kursor, "default", Some("default"), &mut przerwanie)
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

        let mut zero = |_klucz: &str| Ok::<i64, ()>(0);
        let mut przerwanie = || Ok::<(), io::Error>(());
        let lista = zbierz_budzenia(&sciezka, &mut zero, "plansza", Some("plansza"), &mut przerwanie).unwrap();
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
        let mut zero = |_klucz: &str| Ok::<i64, ()>(0);
        let mut przerwanie = || Ok::<(), io::Error>(());
        assert!(
            zbierz_budzenia(&sciezka, &mut zero, "default", Some("default"), &mut przerwanie)
                .unwrap()
                .is_empty()
        );

        let conn = Connection::open(&sciezka).unwrap();
        conn.execute_batch("CREATE TABLE inne (x INT)").unwrap();
        drop(conn);
        assert!(
            zbierz_budzenia(&sciezka, &mut zero, "default", Some("default"), &mut przerwanie)
                .unwrap()
                .is_empty()
        );

        let zly = katalog.join("zly.db");
        std::fs::write(&zly, b"to nie jest baza sqlite").unwrap();
        let wynik = zbierz_budzenia(&zly, &mut zero, "default", Some("default"), &mut przerwanie);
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
        let mut zero = |_klucz: &str| Ok::<i64, ()>(0);
        let mut licznik = 0usize;
        let mut przerwanie = || {
            licznik += 1;
            Err(io::Error::from(io::ErrorKind::Interrupted))
        };
        let wynik = zbierz_budzenia(&sciezka, &mut zero, "default", Some("default"), &mut przerwanie);
        assert!(matches!(wynik, Err(BladBudzenia::Rdzen(_))), "wynik: {wynik:?}");
        assert!(licznik >= 1);
        drop(blokada);
        let _ = std::fs::remove_dir_all(katalog);
    }

    #[test]
    fn ponawiaj_przerywa_przy_zajetej_bazie() {
        let mut proba = || {
            Err::<(), _>(BladBudzenia::<()>::Sqlite {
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
}
