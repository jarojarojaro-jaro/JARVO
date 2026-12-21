//! Jarvo HQ: logika pluginu bez FastAPI i bez importow Hermesa (da sie ja testowac).
//!
//! Zrodla danych (wszystko tylko do odczytu):
//! - tablica kanban: $HERMES_HOME/kanban.db (SQLite, tryb ro): pytania zespolu dla aplikacji,
//! - transkrypcje pracownikow: $HERMES_HOME/profiles/<agent>/state.db (SQLite, tryb ro),
//! - pliki floty w katalogach z PREVIEW_ROOTS (podglad, „Odpal”, edytor).
//!
//! Zapisow tu nie ma. Rozmowy ida przez API gatewaya (plugin_api.py), decyzje przez Jarva.
//! Logika bez Pythona: wiazanie `jarvo-py` tlumaczy obiekty Pythona, sasiednie moduly wtyczki
//! (sciezki.py, przenosne.py, ochrona.py) sa wolane przez funkcje zwrotne.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, ErrorCode, OpenFlags};
use serde_json::{Map, Number, Value};
use unicode_normalization::UnicodeNormalization;

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{prawdziwa, tekst_pythona, typ_pythona};
use crate::przenosne::{self, Kodowanie};
use crate::system;

/// Statusy otwartych kart kanbana.
pub const OPEN: [&str; 7] = ["triage", "todo", "ready", "running", "blocked", "review", "scheduled"];
/// Domyślny limit osi aktywnosci.
pub const ACTIVITY_LIMIT: i64 = 40;
/// Katalogi floty widoczne w podgladzie.
pub const PREVIEW_ROOTS: [&str; 4] = ["workspaces", "missions", "knowledge", "inbox"];
/// Katalogi kanbana widoczne w podgladzie: zalaczniki i katalogi robocze zadan.
pub const PREVIEW_KANBAN: [(&str, &str); 2] = [("kanban", "attachments"), ("kanban", "workspaces")];
/// Rodzaj pliku po rozszerzeniu.
pub const KIND_BY_EXT: [(&str, &str); 29] = [
    (".png", "image"),
    (".jpg", "image"),
    (".jpeg", "image"),
    (".webp", "image"),
    (".avif", "image"),
    (".gif", "image"),
    (".svg", "image"),
    (".mp4", "video"),
    (".webm", "video"),
    (".mov", "video"),
    (".mp3", "audio"),
    (".wav", "audio"),
    (".m4a", "audio"),
    (".aac", "audio"),
    (".ogg", "audio"),
    (".flac", "audio"),
    (".opus", "audio"),
    (".pdf", "pdf"),
    (".md", "text"),
    (".txt", "text"),
    (".csv", "text"),
    (".json", "text"),
    (".srt", "text"),
    (".html", "html"),
    (".htm", "html"),
    (".zip", "archive"),
    (".docx", "doc"),
    (".xlsx", "doc"),
    (".pptx", "doc"),
];
/// Kolumny zadania czytane z tablicy kanbana.
pub const TASK_COLS: [&str; 17] = [
    "id",
    "title",
    "body",
    "assignee",
    "status",
    "priority",
    "created_at",
    "started_at",
    "completed_at",
    "workspace_path",
    "result",
    "last_heartbeat_at",
    "current_run_id",
    "session_id",
    "block_kind",
    "skills",
    "last_failure_error",
];
/// Czytelne nazwy narzedzi: (ikona, czasownik).
pub const TOOL_LABELS: [(&str, (&str, &str)); 42] = [
    ("web_search", ("search", "szuka")),
    ("web_extract", ("page", "czyta stronę")),
    ("web_crawl", ("page", "przegląda stronę")),
    ("terminal", ("terminal", "terminal")),
    ("execute_code", ("terminal", "liczy w Pythonie")),
    ("read_file", ("file", "czyta")),
    ("write_file", ("write", "pisze")),
    ("patch", ("write", "poprawia")),
    ("search_files", ("search", "przeszukuje pliki")),
    ("browser_exec", ("browser", "w przeglądarce")),
    ("browser_vault", ("browser", "sejf przeglądarki")),
    ("browser_vault_new_login", ("browser", "zakłada konto w sejfie")),
    ("vision_analyze", ("eye", "ogląda obraz")),
    ("image_generate", ("image", "generuje obraz")),
    ("video_generate", ("video", "generuje wideo")),
    ("text_to_speech", ("audio", "nagrywa głos")),
    ("skill_view", ("book", "czyta skill")),
    ("skills_list", ("book", "przegląda skille")),
    ("memory", ("memory", "zapisuje w pamięci")),
    ("session_search", ("memory", "szuka w historii")),
    ("todo", ("check", "planuje kroki")),
    ("clarify", ("question", "dopytuje")),
    ("delegate_task", ("team", "deleguje podzadanie")),
    ("kanban_create", ("card", "zakłada kartę")),
    ("kanban_comment", ("card", "komentuje kartę")),
    ("kanban_complete", ("done", "zamyka kartę")),
    ("kanban_block", ("block", "blokuje kartę")),
    ("kanban_request_review", ("review", "oddaje do oceny")),
    ("kanban_request_changes", ("review", "odsyła do poprawki")),
    ("kanban_list", ("card", "przegląda tablicę")),
    ("kanban_show", ("card", "czyta kartę")),
    ("cronjob", ("clock", "ustawia rutynę")),
    ("bash", ("terminal", "terminal")),
    ("read", ("file", "czyta")),
    ("edit", ("write", "poprawia plik")),
    ("ast_edit", ("write", "poprawia plik")),
    ("write", ("write", "pisze plik")),
    ("grep", ("search", "szuka w plikach")),
    ("glob", ("search", "szuka plików")),
    ("eval", ("terminal", "uruchamia kod")),
    ("task", ("team", "zleca podagentowi")),
    ("wait", ("clock", "czeka na pracę w tle")),
];
/// Te same czasowniki po angielsku.
pub const TOOL_VERBS_EN: [(&str, &str); 42] = [
    ("web_search", "searching"),
    ("web_extract", "reading page"),
    ("web_crawl", "browsing site"),
    ("terminal", "terminal"),
    ("execute_code", "running Python"),
    ("read_file", "reading"),
    ("write_file", "writing"),
    ("patch", "editing"),
    ("search_files", "searching files"),
    ("browser_exec", "in browser"),
    ("browser_vault", "browser vault"),
    ("browser_vault_new_login", "saving new login"),
    ("vision_analyze", "looking at image"),
    ("image_generate", "generating image"),
    ("video_generate", "generating video"),
    ("text_to_speech", "recording voice"),
    ("skill_view", "reading skill"),
    ("skills_list", "browsing skills"),
    ("memory", "saving to memory"),
    ("session_search", "searching history"),
    ("todo", "planning steps"),
    ("clarify", "asking"),
    ("delegate_task", "delegating subtask"),
    ("kanban_create", "creating card"),
    ("kanban_comment", "commenting on card"),
    ("kanban_complete", "closing card"),
    ("kanban_block", "blocking card"),
    ("kanban_request_review", "sending for review"),
    ("kanban_request_changes", "requesting changes"),
    ("kanban_list", "checking the board"),
    ("kanban_show", "reading card"),
    ("cronjob", "setting a routine"),
    ("bash", "terminal"),
    ("read", "reading"),
    ("edit", "editing a file"),
    ("ast_edit", "editing a file"),
    ("write", "writing a file"),
    ("grep", "searching files"),
    ("glob", "finding files"),
    ("eval", "running code"),
    ("task", "delegating to a subagent"),
    ("wait", "waiting for background work"),
];
/// Znacznik zalacznika w wiadomosci do agenta.
pub const ATTACH_MARK: &str = "📎 ";
/// Najwiekszy zalacznik czatu w bajtach.
pub const UPLOAD_MAX: i64 = 50 * 1024 * 1024;
/// Nazwy urzadzen Windows, ktorych nie da sie zapisac jako plik.
pub const ZAREZERWOWANE: [&str; 30] = [
    "con", "prn", "aux", "nul", "com0", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "com¹",
    "com²", "com³", "lpt0", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9", "lpt¹", "lpt²",
    "lpt³",
];
/// Katalogi, od ktorych liczymy strone podgladu.
pub const SITE_DIRS: [&str; 7] = ["out", "dist", "build", "public", "site", "_site", "www"];
/// Waznosc linku podgladu w sekundach.
pub const LINK_TTL: i64 = 7 * 86400;
/// Najwyzej tyle linkow podgladu w pliku.
pub const LINKS_MAX: usize = 500;
/// Typy MIME plikow serwera podgladu.
pub const TYPY_MIME: [(&str, &str); 40] = [
    (".html", "text/html"),
    (".htm", "text/html"),
    (".js", "text/javascript"),
    (".mjs", "text/javascript"),
    (".css", "text/css"),
    (".json", "application/json"),
    (".map", "application/json"),
    (".txt", "text/plain"),
    (".md", "text/markdown"),
    (".csv", "text/csv"),
    (".xml", "application/xml"),
    (".svg", "image/svg+xml"),
    (".png", "image/png"),
    (".jpg", "image/jpeg"),
    (".jpeg", "image/jpeg"),
    (".gif", "image/gif"),
    (".webp", "image/webp"),
    (".avif", "image/avif"),
    (".ico", "image/x-icon"),
    (".bmp", "image/bmp"),
    (".woff", "font/woff"),
    (".woff2", "font/woff2"),
    (".ttf", "font/ttf"),
    (".otf", "font/otf"),
    (".mp4", "video/mp4"),
    (".webm", "video/webm"),
    (".mov", "video/quicktime"),
    (".mp3", "audio/mpeg"),
    (".wav", "audio/wav"),
    (".ogg", "audio/ogg"),
    (".oga", "audio/ogg"),
    (".m4a", "audio/mp4"),
    (".aac", "audio/aac"),
    (".flac", "audio/flac"),
    (".opus", "audio/opus"),
    (".pdf", "application/pdf"),
    (".wasm", "application/wasm"),
    (".glb", "model/gltf-binary"),
    (".gltf", "model/gltf+json"),
    (".zip", "application/zip"),
];
/// Typy tekstowe, ktore dostaja `; charset=utf-8`.
pub const TEKSTOWE: [&str; 5] = [
    "application/javascript",
    "application/json",
    "application/xml",
    "image/svg+xml",
    "model/gltf+json",
];

/// Rodzaj bledu SQLite tlumaczony w wiazaniu na klase wyjatku sqlite3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RodzajSqlite {
    /// sqlite3.OperationalError.
    Operacyjny,
    /// sqlite3.OperationalError przy zajetej bazie (SQLITE_BUSY, ponawiane do 2 s).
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

/// Blad funkcji rdzenia: blad SQLite albo blad z `blad.rs`.
#[derive(Debug)]
pub enum BladHq {
    Sqlite { rodzaj: RodzajSqlite, tekst: String },
    Rdzen(Blad),
}

impl From<Blad> for BladHq {
    fn from(blad: Blad) -> Self {
        BladHq::Rdzen(blad)
    }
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

impl From<rusqlite::Error> for BladHq {
    fn from(blad: rusqlite::Error) -> Self {
        match blad {
            rusqlite::Error::SqliteFailure(blad_sqlite, komunikat) => {
                let kod = blad_sqlite.extended_code.kod();
                let tekst = komunikat.unwrap_or_else(|| format!("SQLite error code {kod}"));
                let rodzaj = rodzaj_sqlite(kod & 0xff);
                BladHq::Sqlite { rodzaj, tekst }
            }
            inne => BladHq::Sqlite {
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
        6 => RodzajSqlite::Operacyjny,
        7 => RodzajSqlite::Pamiec,
        8..=10 => RodzajSqlite::Operacyjny,
        11 => RodzajSqlite::Bazy,
        12 => RodzajSqlite::Operacyjny,
        13 => RodzajSqlite::Operacyjny,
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

fn atrybut(obiekt: &Value, metoda: &str) -> BladHq {
    BladHq::Rdzen(Blad::komunikat(
        Rodzaj::BrakAtrybutu,
        format!("'{}' object has no attribute '{metoda}'", typ_pythona(obiekt)),
    ))
}

fn brak_klucza(klucz: &str) -> BladHq {
    BladHq::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz))
}

fn zly_typ(tekst: impl Into<String>) -> BladHq {
    BladHq::Rdzen(Blad::komunikat(Rodzaj::ZlyTyp, tekst.into()))
}

fn zla_wartosc(tekst: impl Into<String>) -> BladHq {
    BladHq::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, tekst))
}

fn jako_map<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, BladHq> {
    v.as_object().ok_or_else(|| atrybut(v, metoda))
}

fn jako_lista<'a>(v: &'a Value) -> Result<&'a Vec<Value>, BladHq> {
    v.as_array()
        .ok_or_else(|| zly_typ(format!("'{}' object is not iterable", typ_pythona(v))))
}

fn wymagany<'a>(m: &'a Map<String, Value>, klucz: &str) -> Result<&'a Value, BladHq> {
    m.get(klucz).ok_or_else(|| brak_klucza(klucz))
}

fn liczba_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

fn wartosci_rowne(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(u, v)| wartosci_rowne(u, v)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| wartosci_rowne(v, w)))
        }
        _ => match (liczba_f64(a), liczba_f64(b)) {
            (Some(x), Some(y)) => x == y,
            _ => false,
        },
    }
}

fn porownaj_wartosci(a: &Value, b: &Value) -> Result<Ordering, BladHq> {
    if let (Some(x), Some(y)) = (liczba_f64(a), liczba_f64(b)) {
        return Ok(x.partial_cmp(&y).unwrap_or(Ordering::Equal));
    }
    match (a, b) {
        (Value::String(x), Value::String(y)) => Ok(x.cmp(y)),
        _ => Err(zly_typ(format!(
            "'<' not supported between instances of '{}' and '{}'",
            typ_pythona(a),
            typ_pythona(b)
        ))),
    }
}

fn float_pythona(v: &Value) -> Result<f64, BladHq> {
    match v {
        Value::Number(n) => n.as_f64().ok_or_else(|| zly_typ("nie da sie zamienic liczby na float")),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => {
            let t = system::py_strip(s);
            match t.to_ascii_lowercase().as_str() {
                "inf" | "+inf" | "infinity" | "+infinity" => Ok(f64::INFINITY),
                "-inf" | "-infinity" => Ok(f64::NEG_INFINITY),
                "nan" | "+nan" | "-nan" => Ok(f64::NAN),
                _ => t
                    .parse::<f64>()
                    .map_err(|_| zla_wartosc(format!("could not convert string to float: {}", system::repr_napisu(s)))),
            }
        }
        _ => Err(zly_typ(format!(
            "float() argument must be a string or a real number, not '{}'",
            typ_pythona(v)
        ))),
    }
}

fn dumps_napis(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\x7f' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c as u32) < 0x7f => out.push(c),
            c => {
                let k = c as u32;
                if k <= 0xffff {
                    out.push_str(&format!("\\u{k:04x}"));
                } else {
                    let k = k - 0x10000;
                    let wysoka = 0xd800 + (k >> 10);
                    let niska = 0xdc00 + (k & 0x3ff);
                    out.push_str(&format!("\\u{wysoka:04x}\\u{niska:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

/// `json.dumps(wartosc)` z Pythona (domyslne separatory, ensure_ascii=True).
fn dumps_python(v: &Value) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        Value::Number(_) => tekst_pythona(v),
        Value::String(s) => dumps_napis(s),
        Value::Array(a) => format!("[{}]", a.iter().map(dumps_python).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, x)| format!("{}: {}", dumps_napis(k), dumps_python(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn repr_python(v: &Value) -> String {
    match v {
        Value::Null => "None".to_owned(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        Value::Number(_) => tekst_pythona(v),
        Value::String(s) => system::repr_napisu(s),
        Value::Array(a) => format!("[{}]", a.iter().map(repr_python).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, x)| format!("{}: {}", repr_python(&Value::String(k.clone())), repr_python(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn str_python(v: &Value) -> String {
    match v {
        Value::Null => "None".to_owned(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        Value::Number(_) => tekst_pythona(v),
        Value::String(s) => s.clone(),
        _ => repr_python(v),
    }
}

fn splitlines_python(s: &str) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut biezaca = String::new();
    let mut mial_znaki = false;
    let mut znaki = s.chars().peekable();
    while let Some(c) = znaki.next() {
        let granica = matches!(
            c,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if granica {
            wynik.push(std::mem::take(&mut biezaca));
            mial_znaki = false;
            if c == '\r' && znaki.peek() == Some(&'\n') {
                znaki.next();
            }
        } else {
            biezaca.push(c);
            mial_znaki = true;
        }
    }
    if mial_znaki {
        wynik.push(biezaca);
    }
    wynik
}

fn wartosc_sql(v: &Value) -> Result<SqlValue, BladHq> {
    match v {
        Value::Null => Ok(SqlValue::Null),
        Value::Bool(b) => Ok(SqlValue::Integer(i64::from(*b))),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(SqlValue::Integer(i))
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u)
                    .map(SqlValue::Integer)
                    .map_err(|_| zly_typ("Python int too large to convert to SQLite INTEGER"))
            } else if let Some(f) = n.as_f64() {
                Ok(SqlValue::Real(f))
            } else {
                Err(zly_typ("nie da sie zamienic liczby na wartosc SQLite"))
            }
        }
        Value::String(s) => Ok(SqlValue::Text(s.clone())),
        _ => Err(zly_typ(format!(
            "Error binding parameter: type '{}' is not supported",
            typ_pythona(v)
        ))),
    }
}

fn tekst_utf8(bajty: &[u8], kolumna: &str) -> Result<String, BladHq> {
    std::str::from_utf8(bajty)
        .map(str::to_owned)
        .map_err(|_| BladHq::Sqlite {
            rodzaj: RodzajSqlite::Operacyjny,
            tekst: format!(
                "Could not decode to UTF-8 column '{kolumna}' with text '{}'",
                String::from_utf8_lossy(bajty)
            ),
        })
}

fn wartosc_tekst(v: ValueRef<'_>, kolumna: &str) -> Result<String, BladHq> {
    match v {
        ValueRef::Null => Ok(String::new()),
        ValueRef::Integer(i) => Ok(i.to_string()),
        ValueRef::Real(f) => Ok(tekst_pythona(&Value::Number(
            Number::from_f64(f).unwrap_or_else(|| Number::from(0)),
        ))),
        ValueRef::Text(b) | ValueRef::Blob(b) => tekst_utf8(b, kolumna),
    }
}

fn wartosc_ref(v: ValueRef<'_>, kolumna: &str) -> Result<Value, BladHq> {
    Ok(match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Number(i.into()),
        ValueRef::Real(f) => Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(b) => Value::String(tekst_utf8(b, kolumna)?),
        ValueRef::Blob(b) => Value::Array(b.iter().map(|x| Value::Number((*x as u64).into())).collect()),
    })
}

fn jest_zajete(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

/// Ponawia operacje SQLite, gdy baza jest chwilowo zablokowana, najwyzej 2 s (jak timeout=2 w Pythonie).
/// Kazde czekanie jest przerywalne: `przerwanie` wolane co 10 ms i jego blad konczy czekanie (Ctrl+C w Pythonie).
fn sql_z_ponowieniem<T>(
    mut operacja: impl FnMut() -> Result<T, BladHq>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<T, BladHq> {
    let poczatek = Instant::now();
    let limit = Duration::from_secs(2);
    loop {
        match operacja() {
            Ok(v) => return Ok(v),
            Err(BladHq::Sqlite {
                rodzaj: RodzajSqlite::Zajety,
                ..
            }) if poczatek.elapsed() < limit => {
                przerwanie().map_err(|e| BladHq::Rdzen(Blad::bez_sciezki(e)))?;
                let pozostalo = limit.saturating_sub(poczatek.elapsed());
                thread::sleep(Duration::from_millis(10).min(pozostalo));
                przerwanie().map_err(|e| BladHq::Rdzen(Blad::bez_sciezki(e)))?;
            }
            Err(e) => return Err(e),
        }
    }
}

fn otworz_ro(path: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Connection, BladHq> {
    let flagi = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = sql_z_ponowieniem(
        || Connection::open_with_flags(path, flagi).map_err(BladHq::from),
        przerwanie,
    )?;
    conn.busy_timeout(Duration::ZERO).map_err(BladHq::from)?;
    Ok(conn)
}

fn sql_kolumny(
    conn: &Connection,
    tabela: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<HashSet<String>, BladHq> {
    sql_z_ponowieniem(
        || {
            let sql = format!("PRAGMA table_info({tabela})");
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            let mut wynik = HashSet::new();
            while let Some(row) = rows.next()? {
                let v = row.get_ref(1)?;
                wynik.insert(wartosc_tekst(v, "name")?);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

fn sql_tabele(conn: &Connection, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<HashSet<String>, BladHq> {
    sql_z_ponowieniem(
        || {
            let mut stmt = conn.prepare("SELECT name FROM sqlite_master WHERE type='table'")?;
            let mut rows = stmt.query([])?;
            let mut wynik = HashSet::new();
            while let Some(row) = rows.next()? {
                let v = row.get_ref(0)?;
                wynik.insert(wartosc_tekst(v, "name")?);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

fn sql_zapytanie(
    conn: &Connection,
    sql: &str,
    parametry: &[SqlValue],
    kolumny: &[String],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Map<String, Value>>, BladHq> {
    sql_z_ponowieniem(
        || {
            let mut stmt = conn.prepare(sql)?;
            let mut rows = stmt.query(rusqlite::params_from_iter(parametry.iter()))?;
            let mut wynik = Vec::new();
            while let Some(row) = rows.next()? {
                let mut mapa = Map::new();
                for (i, kol) in kolumny.iter().enumerate() {
                    let v = row.get_ref(i)?;
                    mapa.insert(kol.clone(), wartosc_ref(v, kol)?);
                }
                wynik.push(mapa);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

fn istnieje(p: &Path) -> bool {
    fs::metadata(p).is_ok()
}

fn czy_plik(p: &Path) -> bool {
    fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

fn czy_katalog(p: &Path) -> bool {
    fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

fn zlacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn zlacz_wiele(p: &Path, elementy: &[&str]) -> PathBuf {
    let mut wynik = system::pathlib(p.as_os_str());
    for element in elementy {
        wynik = zlacz(&wynik, element);
    }
    wynik
}

fn nazwa_pathlib(p: &Path) -> String {
    let n = system::pathlib(p.as_os_str());
    let s = n.to_string_lossy();
    let sep = if cfg!(windows) { '\\' } else { '/' };
    if s.is_empty() || s == "." || s.ends_with(sep) {
        return String::new();
    }
    let start = s.rfind(sep).map_or(0, |i| i + 1);
    let czesc = &s[start..];
    if cfg!(windows) {
        let b = czesc.as_bytes();
        if b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return String::new();
        }
    }
    czesc.to_owned()
}

fn rodzic_pathlib(p: &Path) -> PathBuf {
    let n = system::pathlib(p.as_os_str());
    let s = n.to_string_lossy();
    let sep = if cfg!(windows) { '\\' } else { '/' };
    if s == "." || s.ends_with(sep) {
        return n;
    }
    match n.parent() {
        Some(par) if par.as_os_str().is_empty() => PathBuf::from("."),
        Some(par) => system::pathlib(par.as_os_str()),
        None => n,
    }
}

fn przodkowie(p: &Path) -> Vec<PathBuf> {
    let mut wynik = Vec::new();
    let mut biezacy = system::pathlib(p.as_os_str());
    loop {
        let rodzic = rodzic_pathlib(&biezacy);
        if rodzic == biezacy {
            break;
        }
        wynik.push(rodzic.clone());
        biezacy = rodzic;
    }
    wynik
}

fn tekst_sciezki(p: &Path) -> String {
    system::pathlib(p.as_os_str()).to_string_lossy().into_owned()
}

fn as_posix(p: &Path) -> String {
    let s = tekst_sciezki(p);
    if cfg!(windows) { s.replace('\\', "/") } else { s }
}

fn normcase_str(s: &str) -> String {
    if cfg!(windows) {
        system::normcase(OsStr::new(s)).to_string_lossy().into_owned()
    } else {
        s.to_owned()
    }
}

fn wzgledna(p: &Path, przodek: &Path) -> Result<PathBuf, BladHq> {
    let pn = system::pathlib(p.as_os_str());
    let bn = system::pathlib(przodek.as_os_str());
    let ps = pn.to_string_lossy().into_owned();
    let bs = bn.to_string_lossy().into_owned();
    let pc = normcase_str(&ps);
    let bc = normcase_str(&bs);
    if bc == "." {
        let absolutna = pn.is_absolute() || ps.starts_with('/');
        if absolutna {
            return Err(zla_wartosc(format!(
                "{} is not in the subpath of {}",
                system::repr_napisu(&ps),
                system::repr_napisu(&bs)
            )));
        }
        return Ok(pn);
    }
    if pc == bc {
        return Ok(PathBuf::from("."));
    }
    let sep = if cfg!(windows) { '\\' } else { '/' };
    let prefiks = if bc.ends_with(sep) {
        bc.clone()
    } else {
        format!("{bc}{sep}")
    };
    if pc.starts_with(&prefiks) {
        let reszta = &ps[prefiks.len()..];
        if reszta.is_empty() {
            return Ok(PathBuf::from("."));
        }
        return Ok(system::pathlib(OsStr::new(reszta)));
    }
    Err(zla_wartosc(format!(
        "{} is not in the subpath of {}",
        system::repr_napisu(&ps),
        system::repr_napisu(&bs)
    )))
}

fn sciezki_rowne(a: &Path, b: &Path) -> bool {
    let an = system::pathlib(a.as_os_str());
    let bn = system::pathlib(b.as_os_str());
    normcase_str(&an.to_string_lossy()) == normcase_str(&bn.to_string_lossy())
}

/// `p.relative_to(root)` jako warunek: czy `p` lezy leksykalnie pod `root`.
pub fn within(p: &Path, root: &Path) -> bool {
    wzgledna(p, root).is_ok()
}

fn rozwiaz(p: &Path) -> Result<PathBuf, BladHq> {
    let n = system::pathlib(p.as_os_str());
    system::realpath(n.as_os_str())
        .map(|r| system::pathlib(r.as_os_str()))
        .map_err(|e| BladHq::Rdzen(Blad::systemu(e, &n)))
}

fn rozwiaz_strict(p: &Path) -> Option<PathBuf> {
    let n = system::pathlib(p.as_os_str());
    let r = system::realpath(n.as_os_str()).ok()?;
    let r = system::pathlib(r.as_os_str());
    if fs::metadata(&r).is_ok() { Some(r) } else { None }
}

fn suffix_pythona(p: &Path) -> String {
    let name = nazwa_pathlib(p);
    let znaki: Vec<char> = name.chars().collect();
    let Some(i) = name.rfind('.') else {
        return String::new();
    };
    let i_znakow = name[..i].chars().count();
    if i_znakow > 0 && i_znakow + 1 < znaki.len() {
        znaki[i_znakow..].iter().collect()
    } else {
        String::new()
    }
}

/// `Path(p).with_suffix(sufiks)` z pathlib.
pub fn with_suffix(p: &Path, sufiks: &str) -> Result<PathBuf, BladHq> {
    let p = system::pathlib(p.as_os_str());
    if !sufiks.is_empty()
        && (!sufiks.starts_with('.') || sufiks.contains('/') || (cfg!(windows) && sufiks.contains('\\')))
    {
        return Err(zla_wartosc(format!("Invalid suffix '{}'", sufiks)));
    }
    let name = nazwa_pathlib(&p);
    if name.is_empty() {
        let klasa = if cfg!(windows) { "WindowsPath" } else { "PosixPath" };
        return Err(zla_wartosc(format!(
            "{klasa}({}) has an empty name",
            system::repr_napisu(&p.to_string_lossy())
        )));
    }
    let stary = suffix_pythona(&p);
    let nowa = if stary.is_empty() {
        format!("{name}{sufiks}")
    } else if sufiks.is_empty() {
        let dl = stary.chars().count();
        let znaki: Vec<char> = name.chars().collect();
        znaki[..znaki.len() - dl].iter().collect()
    } else {
        let dl = stary.chars().count();
        let znaki: Vec<char> = name.chars().collect();
        let mut s: String = znaki[..znaki.len() - dl].iter().collect();
        s.push_str(sufiks);
        s
    };
    Ok(zlacz(&rodzic_pathlib(&p), &nowa))
}

fn utworz_katalogi(p: &Path) -> Result<(), Blad> {
    match fs::create_dir(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let wyzej = rodzic_pathlib(p);
            if wyzej == p {
                return Err(Blad::systemu(e, p));
            }
            utworz_katalogi(&wyzej)?;
            match fs::create_dir(p) {
                Err(e) if !p.is_dir() => Err(Blad::systemu(e, p)),
                _ => Ok(()),
            }
        }
        Err(_) if p.is_dir() => Ok(()),
        Err(e) => Err(Blad::systemu(e, p)),
    }
}

/// `path.parent.mkdir(parents=True, exist_ok=True)` dla pliku `path`.
pub fn przygotuj_katalog_dla_pliku(path: &Path) -> Result<(), BladHq> {
    let p = system::pathlib(path.as_os_str());
    let rodzic = rodzic_pathlib(&p);
    utworz_katalogi(&rodzic).map_err(BladHq::Rdzen)
}

/// `Path(os.environ.get("JARVO_DATA_DIR", str(HOME / "jarvo")))`.
pub fn jarvo_dir(home: &Path, env: Option<&str>) -> PathBuf {
    match env {
        Some(v) => system::pathlib(OsStr::new(v)),
        None => system::pathlib(home.join("jarvo").as_os_str()),
    }
}

/// `Path(os.environ.get("JARVO_NARZEDZIA", str(JARVO_DIR / "narzedzia"))) / "node" / "node_modules"`.
pub fn lib_root(jarvo_dir: &Path, env: Option<&str>) -> PathBuf {
    let baza = match env {
        Some(v) => system::pathlib(OsStr::new(v)),
        None => system::pathlib(jarvo_dir.join("narzedzia").as_os_str()),
    };
    zlacz_wiele(&baza, &["node", "node_modules"])
}

/// `LIB_ROOT.parent.parent / "jarvo-js"`.
pub fn jarvo_js_root(lib_root: &Path) -> PathBuf {
    let baza = rodzic_pathlib(&rodzic_pathlib(lib_root));
    zlacz(&baza, "jarvo-js")
}

/// `LIB_ROOT.parent.parent / "huashu-art-motion" / "scripts" / "engine"`.
pub fn huashu_root(lib_root: &Path) -> PathBuf {
    let baza = rodzic_pathlib(&rodzic_pathlib(lib_root));
    zlacz_wiele(&baza, &["huashu-art-motion", "scripts", "engine"])
}

/// `LIB_ROOT.parent.parent / "silnikjava"`.
pub fn silnikjava_root(lib_root: &Path) -> PathBuf {
    let baza = rodzic_pathlib(&rodzic_pathlib(lib_root));
    zlacz(&baza, "silnikjava")
}

/// `SILNIKJAVA_ROOT / ".claude" / "skills" / "malarz"`.
pub fn malarz_root(silnikjava: &Path) -> PathBuf {
    zlacz_wiele(silnikjava, &[".claude", "skills", "malarz"])
}

/// `JARVO_DIR / "state" / "preview-links.json"`.
pub fn links_file(jarvo_dir: &Path) -> PathBuf {
    zlacz_wiele(jarvo_dir, &["state", "preview-links.json"])
}

/// `Path(__file__).resolve().parent` (`_TU`).
pub fn tu_wtyczki(plik_wtyczki: &Path) -> Result<PathBuf, BladHq> {
    let p = system::pathlib(plik_wtyczki.as_os_str());
    let r = system::realpath(p.as_os_str()).map_err(|e| BladHq::Rdzen(Blad::systemu(e, &p)))?;
    Ok(rodzic_pathlib(&system::pathlib(r.as_os_str())))
}

/// `KROJE_ROOT`: `dist/fonts/kroje` albo `../web/fonts/kroje` obok wtyczki, gdy maja `kroje.css`.
pub fn kroje_root(plik_wtyczki: &Path) -> Result<PathBuf, BladHq> {
    let tu = tu_wtyczki(plik_wtyczki)?;
    let pierwszy = zlacz_wiele(&tu, &["dist", "fonts", "kroje"]);
    let drugi = zlacz_wiele(&rodzic_pathlib(&tu), &["web", "fonts", "kroje"]);
    for d in [&pierwszy, &drugi] {
        if czy_plik(&zlacz(d, "kroje.css")) {
            return Ok(d.clone());
        }
    }
    Ok(pierwszy)
}

/// `Roots.allowed()`: katalogi podgladu floty i kanbana (rozwiniete dowiazania, strict=False).
pub fn allowed(jarvo_dir: &Path) -> Result<Vec<PathBuf>, BladHq> {
    let jarvo = system::pathlib(jarvo_dir.as_os_str());
    let mut wynik = Vec::new();
    for r in PREVIEW_ROOTS {
        wynik.push(rozwiaz(&zlacz(&jarvo, r))?);
    }
    let rodzic = rodzic_pathlib(&jarvo);
    for (a, b) in PREVIEW_KANBAN {
        wynik.push(rozwiaz(&zlacz_wiele(&rodzic, &[a, b]))?);
    }
    Ok(wynik)
}

/// `_payload(raw)`: slownik JSON z wartosci SQLite albo opakowanie `{"value": ...}` / `{"text": ...}`.
pub fn payload(raw: &Value) -> Value {
    if raw.is_object() {
        return raw.clone();
    }
    let val = if !prawdziwa(raw) {
        Value::Object(Map::new())
    } else if let Value::String(s) = raw {
        match serde_json::from_str::<Value>(s) {
            Ok(v) => v,
            Err(_) => return serde_json::json!({"text": s}),
        }
    } else {
        return serde_json::json!({"text": str_python(raw)});
    };
    if val.is_object() {
        val
    } else {
        serde_json::json!({"value": val})
    }
}

/// `_clip(text, n)`: tekst bez bialych znakow na brzegach, przyciety do n znakow z wielokropkiem.
pub fn clip(text: &str, n: i64) -> String {
    let t = system::py_strip(text);
    let znaki: Vec<char> = t.chars().collect();
    if znaki.len() as i64 <= n {
        return t.to_owned();
    }
    let koniec = if n - 1 < 0 {
        (znaki.len() as i64 + (n - 1)).max(0) as usize
    } else {
        (n - 1) as usize
    };
    let przed: String = znaki[..koniec.min(znaki.len())].iter().collect();
    format!("{przed}…")
}

/// `load_fleet(path)`: agenci z fleet.json z niepustym `name`; brak pliku albo zly JSON = [].
pub fn load_fleet(path: &Path) -> Result<Vec<Value>, BladHq> {
    let tekst = match przenosne::czytaj_tekst(path, Kodowanie::Utf8, 1) {
        Ok(t) => t,
        Err(_) => return Ok(Vec::new()),
    };
    let dane: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => return Ok(Vec::new()),
    };
    let mapa = match dane {
        Value::Object(m) => m,
        inne => return Err(atrybut(&inne, "get")),
    };
    let pusta = Value::Array(Vec::new());
    let agenci = mapa.get("agents").unwrap_or(&pusta);
    let lista = match agenci {
        Value::Array(a) => a,
        Value::Null => return Err(zly_typ("'NoneType' object is not iterable")),
        inne => return Err(zly_typ(format!("'{}' object is not iterable", typ_pythona(inne)))),
    };
    let mut wynik = Vec::new();
    for a in lista {
        let m = jako_map(a, "get")?;
        if m.get("name").is_some_and(prawdziwa) {
            wynik.push(a.clone());
        }
    }
    Ok(wynik)
}

/// `tool_label(name, args)`: czytelny opis wywolania narzedzia.
pub fn tool_label(name: &str, args: &Value) -> Result<Value, BladHq> {
    let args = if args.is_object() { args.clone() } else { payload(args) };
    let mapa_args = args.as_object().ok_or_else(|| atrybut(&args, "get"))?;
    let znany = TOOL_LABELS.iter().find(|(k, _)| *k == name);
    let (mut icon, mut verb) = match znany {
        Some((_, (i, v))) => ((*i).to_owned(), (*v).to_owned()),
        None => ("tool".to_owned(), name.replace('_', " ")),
    };
    let mut verb_en = TOOL_VERBS_EN
        .iter()
        .find(|(k, _)| *k == name)
        .map_or_else(|| name.replace('_', " "), |(_, v)| (*v).to_owned());
    let jest_znany = znany.is_some();
    if name.starts_with("kanban_") && !jest_znany {
        icon = "card".to_owned();
        verb = format!("kanban: {}", name[7..].replace('_', " "));
        verb_en = verb.clone();
    }
    if name.starts_with("browser_") && !jest_znany {
        icon = "browser".to_owned();
    }
    let mut detail = String::new();
    if name == "browser_exec"
        && let Some(Value::String(code)) = mapa_args.get("code")
    {
        let stripped = system::py_strip(code);
        let first = if !stripped.is_empty() {
            let lstripped = code.trim_start_matches(system::py_isspace);
            let pierwsza = splitlines_python(lstripped).into_iter().next().unwrap_or_default();
            system::py_strip(&pierwsza).to_owned()
        } else {
            String::new()
        };
        if first.starts_with('#') {
            detail = system::py_strip(first.trim_start_matches('#')).to_owned();
        }
    }
    if detail.is_empty() {
        const KLUCZE: [&str; 12] = [
            "query", "url", "path", "command", "code", "prompt", "title", "name", "summary", "reason", "goal", "text",
        ];
        for key in KLUCZE {
            if let Some(Value::String(s)) = mapa_args.get(key)
                && !system::py_strip(s).is_empty()
            {
                detail = system::py_split(s).collect::<Vec<_>>().join(" ");
                break;
            }
        }
    }
    let znaki: Vec<char> = detail.chars().collect();
    if znaki.len() > 140 {
        detail = znaki[..137].iter().collect::<String>() + "…";
    }
    let mut wynik = Map::new();
    wynik.insert("tool".to_owned(), Value::String(name.to_owned()));
    wynik.insert("icon".to_owned(), Value::String(icon));
    wynik.insert("verb".to_owned(), Value::String(verb));
    wynik.insert("verb_en".to_owned(), Value::String(verb_en));
    wynik.insert("detail".to_owned(), Value::String(detail));
    Ok(Value::Object(wynik))
}

fn nazwa_narzedzia(v: Option<&Value>) -> Result<String, BladHq> {
    match v {
        Some(x) if prawdziwa(x) => match x {
            Value::String(s) => Ok(s.clone()),
            inne => Err(atrybut(inne, "replace")),
        },
        _ => Ok("?".to_owned()),
    }
}

fn wyglada_na_blad(content: &str) -> bool {
    let reszta = content.trim_start_matches(system::py_isspace).to_lowercase();
    reszta.starts_with("{\"error\"") || reszta.starts_with("error:") || reszta.starts_with("blocked:")
}

/// `activity_from_messages(messages, limit)`: os zdarzen „co agent robi”.
pub fn activity_from_messages(messages: &[Value], limit: i64) -> Result<Vec<Value>, BladHq> {
    let mut items: Vec<Value> = Vec::new();
    let mut pending: Vec<(Value, usize)> = Vec::new();
    for m_val in messages {
        let m = jako_map(m_val, "get")?;
        let role = m.get("role");
        let ts = m.get("timestamp").cloned().unwrap_or(Value::Null);
        if matches!(role, Some(Value::String(s)) if s == "assistant") {
            let mut calls_val = m.get("tool_calls").cloned().unwrap_or(Value::Null);
            if let Value::String(s) = &calls_val {
                calls_val = match serde_json::from_str::<Value>(s) {
                    Ok(v) => v,
                    Err(_) => Value::Array(Vec::new()),
                };
            }
            let text = match m.get("content") {
                Some(Value::String(s)) => system::py_strip(s).to_owned(),
                _ => String::new(),
            };
            if !text.is_empty() {
                let mut item = Map::new();
                item.insert("ts".to_owned(), ts.clone());
                item.insert("kind".to_owned(), Value::String("say".to_owned()));
                item.insert("text".to_owned(), Value::String(clip(&text, 600)));
                items.push(Value::Object(item));
            }
            if prawdziwa(&calls_val) {
                let calls = match &calls_val {
                    Value::Array(a) => a,
                    inne => return Err(zly_typ(format!("'{}' object is not iterable", typ_pythona(inne)))),
                };
                for c_val in calls {
                    let c = jako_map(c_val, "get")?;
                    let fn_val = c.get("function").cloned().unwrap_or(Value::Null);
                    let fn_map = if prawdziwa(&fn_val) {
                        Some(jako_map(&fn_val, "get")?)
                    } else {
                        None
                    };
                    let fn_name = fn_map.and_then(|f| f.get("name")).filter(|v| prawdziwa(v));
                    let c_name = c.get("name").filter(|v| prawdziwa(v));
                    let name = nazwa_narzedzia(fn_name.or(c_name))?;
                    let args = fn_map.and_then(|f| f.get("arguments")).cloned().unwrap_or(Value::Null);
                    let label = tool_label(&name, &args)?;
                    let mut item = Map::new();
                    item.insert("ts".to_owned(), ts.clone());
                    item.insert("kind".to_owned(), Value::String("tool".to_owned()));
                    if let Value::Object(l) = label {
                        for (k, v) in l {
                            item.insert(k, v);
                        }
                    }
                    item.insert("status".to_owned(), Value::String("running".to_owned()));
                    items.push(Value::Object(item));
                    let idx = items.len() - 1;
                    if let Some(id) = c.get("id").filter(|v| prawdziwa(v)) {
                        if let Some(entry) = pending.iter_mut().find(|(k, _)| wartosci_rowne(k, id)) {
                            entry.1 = idx;
                        } else {
                            pending.push((id.clone(), idx));
                        }
                    }
                }
            }
        } else if matches!(role, Some(Value::String(s)) if s == "tool") {
            let klucz = m
                .get("tool_call_id")
                .filter(|v| prawdziwa(v))
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            let pozycja = pending.iter().find(|(k, _)| wartosci_rowne(k, &klucz)).map(|(_, i)| *i);
            let raw_content = m.get("content").cloned().unwrap_or(Value::Null);
            let content = match &raw_content {
                Value::String(s) => s.clone(),
                inne => dumps_python(inne),
            };
            let failed = wyglada_na_blad(&content);
            let status = if failed { "error" } else { "done" };
            let result = clip(&content, 240);
            if let Some(idx) = pozycja {
                if let Some(Value::Object(item)) = items.get_mut(idx) {
                    item.insert("status".to_owned(), Value::String(status.to_owned()));
                    item.insert("result".to_owned(), Value::String(result));
                }
            } else {
                let name = nazwa_narzedzia(m.get("tool_name"))?;
                let label = tool_label(&name, &Value::Null)?;
                let mut item = Map::new();
                item.insert("ts".to_owned(), ts.clone());
                item.insert("kind".to_owned(), Value::String("tool".to_owned()));
                if let Value::Object(l) = label {
                    for (k, v) in l {
                        item.insert(k, v);
                    }
                }
                item.insert("status".to_owned(), Value::String(status.to_owned()));
                item.insert("result".to_owned(), Value::String(result));
                items.push(Value::Object(item));
            }
        } else if matches!(role, Some(Value::String(s)) if s == "user")
            && let Some(Value::String(content)) = m.get("content")
            && !matches!(m.get("display_kind"), Some(Value::String(s)) if s == "hidden")
        {
            let mut item = Map::new();
            item.insert("ts".to_owned(), ts.clone());
            item.insert("kind".to_owned(), Value::String("brief".to_owned()));
            item.insert("text".to_owned(), Value::String(clip(content, 400)));
            items.push(Value::Object(item));
        }
    }
    let wynik = if limit > 0 {
        let take = (limit as usize).min(items.len());
        items[items.len() - take..].to_vec()
    } else if limit == 0 {
        items
    } else {
        let skip = limit.unsigned_abs().min(items.len() as u64) as usize;
        items[skip..].to_vec()
    };
    Ok(wynik)
}

fn last_event_ref<'a>(events: &'a [Value], task_id: &Value, kind: &str) -> Result<Option<&'a Value>, BladHq> {
    for e in events {
        let m = jako_map(e, "__getitem__")?;
        let tid = wymagany(m, "task_id")?;
        if !wartosci_rowne(tid, task_id) {
            continue;
        }
        let k = wymagany(m, "kind")?;
        if matches!(k, Value::String(s) if s == kind) {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// `_last_event(events, task_id, kind)`: indeks pierwszego pasujacego zdarzenia.
pub fn last_event_index(events: &[Value], task_id: &Value, kind: &Value) -> Result<Option<usize>, BladHq> {
    for (i, e) in events.iter().enumerate() {
        let m = jako_map(e, "__getitem__")?;
        let tid = wymagany(m, "task_id")?;
        if !wartosci_rowne(tid, task_id) {
            continue;
        }
        let k = wymagany(m, "kind")?;
        if wartosci_rowne(k, kind) {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

fn wartosc_lub_zero(v: Option<&Value>) -> Value {
    match v {
        Some(x) if prawdziwa(x) => x.clone(),
        _ => Value::Number(0i64.into()),
    }
}

fn w_trojkacie(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.is_empty() || s == "needs_input",
        _ => false,
    }
}

fn czy_none_lub_needs_input(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s == "needs_input",
        _ => false,
    }
}

/// `decisions(board)`: zablokowane karty czekajace na wlasciciela i karty porzucone po bledach, od najstarszej.
pub fn decisions(board: &Value) -> Result<Vec<Value>, BladHq> {
    let b = jako_map(board, "get")?;
    let pusta = Value::Array(Vec::new());
    let tasks_val = b.get("tasks").unwrap_or(&pusta);
    let events_val = b.get("events").unwrap_or(&pusta);
    let tasks = jako_lista(tasks_val)?;
    let events = jako_lista(events_val)?;
    let mut decyzje: Vec<Value> = Vec::new();
    for t_val in tasks {
        let t = jako_map(t_val, "get")?;
        if !matches!(t.get("status"), Some(Value::String(s)) if s == "blocked") {
            continue;
        }
        let id = wymagany(t, "id")?.clone();
        let gave = last_event_ref(events, &id, "gave_up")?;
        let blk = last_event_ref(events, &id, "blocked")?;
        if let Some(g) = gave {
            let gm = jako_map(g, "get")?;
            let warunek = match blk {
                None => true,
                Some(b_val) => {
                    let bm = jako_map(b_val, "get")?;
                    let gave_c = wartosc_lub_zero(gm.get("created_at"));
                    let blk_c = wartosc_lub_zero(bm.get("created_at"));
                    porownaj_wartosci(&gave_c, &blk_c)? != Ordering::Less
                }
            };
            if warunek {
                let puste = Map::new();
                let gp = match gm.get("payload") {
                    Some(v) => jako_map(v, "get")?,
                    None => &puste,
                };
                let err_val = gp.get("error").filter(|v| prawdziwa(v));
                let err_str = err_val.map(str_python).unwrap_or_default();
                let err_trim = system::py_strip(&err_str);
                let linie = splitlines_python(err_trim);
                let ostatnia = linie.last().cloned().unwrap_or_default();
                let reason: String = ostatnia.chars().take(300).collect();
                let failures = gp.get("failures").cloned().unwrap_or(Value::Null);
                let since = gm
                    .get("created_at")
                    .filter(|v| prawdziwa(v))
                    .cloned()
                    .or_else(|| t.get("created_at").cloned())
                    .unwrap_or(Value::Null);
                let mut d = Map::new();
                d.insert("task_id".to_owned(), id.clone());
                d.insert("title".to_owned(), t.get("title").cloned().unwrap_or(Value::Null));
                d.insert("assignee".to_owned(), t.get("assignee").cloned().unwrap_or(Value::Null));
                d.insert("kind".to_owned(), Value::String("failed".to_owned()));
                d.insert("failures".to_owned(), failures);
                d.insert("reason".to_owned(), Value::String(reason));
                d.insert("since".to_owned(), since);
                decyzje.push(Value::Object(d));
                continue;
            }
        }
        if w_trojkacie(t.get("block_kind")) {
            let puste = Map::new();
            let (ev, p) = match blk {
                Some(b_val) if prawdziwa(b_val) => {
                    let bm = jako_map(b_val, "get")?;
                    let p = match bm.get("payload") {
                        Some(v) => jako_map(v, "get")?,
                        None => &puste,
                    };
                    (bm, p)
                }
                _ => (&puste, &puste),
            };
            if !czy_none_lub_needs_input(p.get("kind")) {
                continue;
            }
            let reason = p
                .get("reason")
                .filter(|v| prawdziwa(v))
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            let since = ev
                .get("created_at")
                .filter(|v| prawdziwa(v))
                .cloned()
                .or_else(|| t.get("created_at").cloned())
                .unwrap_or(Value::Null);
            let mut d = Map::new();
            d.insert("task_id".to_owned(), id.clone());
            d.insert("title".to_owned(), t.get("title").cloned().unwrap_or(Value::Null));
            d.insert("assignee".to_owned(), t.get("assignee").cloned().unwrap_or(Value::Null));
            d.insert("reason".to_owned(), reason);
            d.insert("since".to_owned(), since);
            decyzje.push(Value::Object(d));
        }
    }
    let klucze: Vec<Value> = decyzje
        .iter()
        .map(|d| {
            let m = d.as_object().expect("decyzja to slownik");
            wartosc_lub_zero(m.get("since"))
        })
        .collect();
    let wszystkie_liczby = klucze.iter().all(|v| matches!(v, Value::Number(_) | Value::Bool(_)));
    let wszystkie_napisy = klucze.iter().all(|v| matches!(v, Value::String(_)));
    if wszystkie_liczby {
        let mut pary: Vec<(f64, Value)> = klucze
            .into_iter()
            .zip(decyzje)
            .map(|(k, d)| (liczba_f64(&k).unwrap_or(0.0), d))
            .collect();
        pary.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
        decyzje = pary.into_iter().map(|(_, d)| d).collect();
    } else if wszystkie_napisy {
        let mut pary: Vec<(String, Value)> = klucze
            .into_iter()
            .zip(decyzje)
            .map(|(k, d)| (str_python(&k), d))
            .collect();
        pary.sort_by(|a, b| a.0.cmp(&b.0));
        decyzje = pary.into_iter().map(|(_, d)| d).collect();
    } else {
        return Err(zly_typ("'<' not supported between instances"));
    }
    Ok(decyzje)
}

/// `read_board(db_path, now, window_s)`: karty otwarte i zakonczone w oknie, zdarzenia, profil i start runu.
pub fn read_board(
    db_path: &Path,
    now: f64,
    window_s: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladHq> {
    let p = system::pathlib(db_path.as_os_str());
    if !istnieje(&p) {
        let mut wynik = Map::new();
        wynik.insert("tasks".to_owned(), Value::Array(Vec::new()));
        wynik.insert("events".to_owned(), Value::Array(Vec::new()));
        wynik.insert("ok".to_owned(), Value::Bool(false));
        return Ok(Value::Object(wynik));
    }
    let roznica = now - window_s as f64;
    if roznica.is_nan() {
        return Err(zla_wartosc("cannot convert float NaN to integer"));
    }
    if roznica.is_infinite() {
        return Err(zla_wartosc("cannot convert float infinity to integer"));
    }
    let since = roznica.trunc() as i64;
    let conn = otworz_ro(&p, przerwanie)?;
    let cols = sql_kolumny(&conn, "tasks", przerwanie)?;
    let kolumny: Vec<String> = TASK_COLS
        .iter()
        .filter(|c| cols.contains(**c))
        .map(|c| (*c).to_owned())
        .collect();
    let sel = kolumny.join(", ");
    let sql_tasks =
        format!("SELECT {sel} FROM tasks WHERE status IN (?,?,?,?,?,?,?) OR COALESCE(completed_at, created_at) >= ?");
    let mut parametry: Vec<SqlValue> = OPEN.iter().map(|s| SqlValue::Text((*s).to_owned())).collect();
    parametry.push(SqlValue::Integer(since));
    let mut zadania = sql_zapytanie(&conn, &sql_tasks, &parametry, &kolumny, przerwanie)?;
    let run_ids: Vec<Value> = zadania
        .iter()
        .filter_map(|t| t.get("current_run_id").filter(|v| prawdziwa(v)).cloned())
        .collect();
    let mut uruchomienia: Vec<(Value, Map<String, Value>)> = Vec::new();
    if !run_ids.is_empty() {
        let tabele = sql_tabele(&conn, przerwanie)?;
        if tabele.contains("task_runs") {
            let znaki = vec!["?"; run_ids.len()].join(",");
            let sql_runs = format!("SELECT id, profile, started_at FROM task_runs WHERE id IN ({znaki})");
            let params: Vec<SqlValue> = run_ids.iter().map(wartosc_sql).collect::<Result<Vec<_>, _>>()?;
            let kolumny_runs = ["id".to_owned(), "profile".to_owned(), "started_at".to_owned()];
            let wiersze = sql_zapytanie(&conn, &sql_runs, &params, &kolumny_runs, przerwanie)?;
            for row in wiersze {
                let id = row.get("id").cloned().unwrap_or(Value::Null);
                if let Some(entry) = uruchomienia.iter_mut().find(|(k, _)| wartosci_rowne(k, &id)) {
                    entry.1 = row;
                } else {
                    uruchomienia.push((id, row));
                }
            }
        }
    }
    for t in &mut zadania {
        let klucz = t.get("current_run_id").cloned();
        let run = klucz.as_ref().and_then(|k| {
            uruchomienia
                .iter()
                .find(|(id, _)| wartosci_rowne(id, k))
                .map(|(_, r)| r)
        });
        let worker = run
            .and_then(|r| r.get("profile"))
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or(Value::Null);
        t.insert("worker".to_owned(), worker);
        let started = run.and_then(|r| r.get("started_at")).cloned().unwrap_or(Value::Null);
        t.insert("run_started_at".to_owned(), started);
    }
    let kolumny_ev = [
        "task_id".to_owned(),
        "kind".to_owned(),
        "payload".to_owned(),
        "created_at".to_owned(),
    ];
    let mut zdarzenia = sql_zapytanie(
        &conn,
        "SELECT task_id, kind, payload, created_at FROM task_events WHERE created_at >= ? \
         ORDER BY created_at DESC, id DESC LIMIT 400",
        &[SqlValue::Integer(since)],
        &kolumny_ev,
        przerwanie,
    )?;
    let blocked: Vec<Value> = zadania
        .iter()
        .filter(|t| matches!(t.get("status"), Some(Value::String(s)) if s == "blocked"))
        .map(|t| t.get("id").cloned().ok_or_else(|| brak_klucza("id")))
        .collect::<Result<Vec<_>, _>>()?;
    if !blocked.is_empty() {
        let mut seen: Vec<Value> = Vec::new();
        for e in &zdarzenia {
            if matches!(e.get("kind"), Some(Value::String(s)) if s == "blocked") {
                let tid = e.get("task_id").cloned().ok_or_else(|| brak_klucza("task_id"))?;
                seen.push(tid);
            }
        }
        let missing: Vec<Value> = blocked
            .into_iter()
            .filter(|b| !seen.iter().any(|s| wartosci_rowne(s, b)))
            .collect();
        if !missing.is_empty() {
            let znaki = vec!["?"; missing.len()].join(",");
            let sql = format!(
                "SELECT id, task_id, kind, payload, created_at FROM task_events \
                 WHERE kind = 'blocked' AND task_id IN ({znaki})"
            );
            let params: Vec<SqlValue> = missing.iter().map(wartosc_sql).collect::<Result<Vec<_>, _>>()?;
            let kolumny_b = [
                "id".to_owned(),
                "task_id".to_owned(),
                "kind".to_owned(),
                "payload".to_owned(),
                "created_at".to_owned(),
            ];
            let wiersze = sql_zapytanie(&conn, &sql, &params, &kolumny_b, przerwanie)?;
            let mut latest: Vec<(Value, Map<String, Value>)> = Vec::new();
            for row in wiersze {
                let tid = row.get("task_id").cloned().ok_or_else(|| brak_klucza("task_id"))?;
                let pozycja = latest.iter().position(|(k, _)| wartosci_rowne(k, &tid));
                let nowszy = match pozycja {
                    Some(i) => porownaj_krotke(&row, &latest[i].1)? == Ordering::Greater,
                    None => true,
                };
                if nowszy {
                    if let Some(i) = pozycja {
                        latest[i].1 = row;
                    } else {
                        latest.push((tid, row));
                    }
                }
            }
            for tid in missing {
                if let Some((_, row)) = latest.iter().find(|(k, _)| wartosci_rowne(k, &tid)) {
                    let mut row = row.clone();
                    row.remove("id");
                    zdarzenia.push(row);
                }
            }
        }
    }
    for e in &mut zdarzenia {
        let raw = e.get("payload").cloned().unwrap_or(Value::Null);
        let p = payload(&raw);
        e.insert("payload".to_owned(), p);
    }
    let mut wynik = Map::new();
    wynik.insert(
        "tasks".to_owned(),
        Value::Array(zadania.into_iter().map(Value::Object).collect()),
    );
    wynik.insert(
        "events".to_owned(),
        Value::Array(zdarzenia.into_iter().map(Value::Object).collect()),
    );
    wynik.insert("ok".to_owned(), Value::Bool(true));
    Ok(Value::Object(wynik))
}

fn porownaj_krotke(nowy: &Map<String, Value>, stary: &Map<String, Value>) -> Result<Ordering, BladHq> {
    let nc = wymagany(nowy, "created_at")?;
    let sc = wymagany(stary, "created_at")?;
    let ord = porownaj_wartosci(nc, sc)?;
    if ord != Ordering::Equal {
        return Ok(ord);
    }
    let ni = wymagany(nowy, "id")?;
    let si = wymagany(stary, "id")?;
    porownaj_wartosci(ni, si)
}

/// `read_session_messages(state_db, session_id, since, limit)`: ostatnie wiadomosci sesji pracownika.
pub fn read_session_messages(
    state_db: &Path,
    session_id: Option<&str>,
    since: Option<f64>,
    limit: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Option<String>, Vec<Value>), BladHq> {
    let p = system::pathlib(state_db.as_os_str());
    if !istnieje(&p) {
        return Ok((None, Vec::new()));
    }
    let conn = otworz_ro(&p, przerwanie)?;
    let mut sid: Option<String> = session_id.map(str::to_owned);
    let wynik = (|| -> Result<(Option<String>, Vec<Value>), BladHq> {
        let tabele = sql_tabele(&conn, przerwanie)?;
        if !tabele.contains("messages") {
            return Ok((None, Vec::new()));
        }
        let pusty = sid.as_deref().is_none_or(|s| s.is_empty());
        let since_prawda = since.is_some_and(|s| s != 0.0);
        if pusty && tabele.contains("sessions") && since_prawda {
            let kolumny = sql_kolumny(&conn, "sessions", przerwanie)?;
            if kolumny.contains("started_at") {
                let zrodlo = if kolumny.contains("source") {
                    " AND COALESCE(source, '') NOT IN ('api_server', 'jarvo-hq', 'telegram', 'cron')"
                } else {
                    ""
                };
                let sql =
                    format!("SELECT id FROM sessions WHERE started_at >= ?{zrodlo} ORDER BY started_at DESC LIMIT 1");
                let params = vec![SqlValue::Real(since.unwrap_or(0.0) - 5.0)];
                let wiersze = sql_zapytanie(&conn, &sql, &params, &["id".to_owned()], przerwanie)?;
                sid = wiersze.first().and_then(|w| w.get("id")).and_then(|v| match v {
                    Value::String(s) => Some(s.clone()),
                    Value::Null => None,
                    inne => Some(str_python(inne)),
                });
            }
        }
        if sid.as_deref().is_none_or(|s| s.is_empty()) {
            return Ok((None, Vec::new()));
        }
        let mkolumny = sql_kolumny(&conn, "messages", przerwanie)?;
        let kandydaci = [
            "role",
            "content",
            "tool_calls",
            "tool_call_id",
            "tool_name",
            "timestamp",
            "display_kind",
        ];
        let want: Vec<String> = kandydaci
            .iter()
            .filter(|c| mkolumny.contains(**c))
            .map(|c| (*c).to_owned())
            .collect();
        let where_sql = if mkolumny.contains("active") {
            "session_id = ? AND active = 1"
        } else {
            "session_id = ?"
        };
        let sql = format!(
            "SELECT {} FROM messages WHERE {where_sql} ORDER BY id DESC LIMIT ?",
            want.join(", ")
        );
        let params = vec![
            SqlValue::Text(sid.clone().unwrap_or_default()),
            SqlValue::Integer(limit),
        ];
        let mut wiersze = sql_zapytanie(&conn, &sql, &params, &want, przerwanie)?;
        wiersze.reverse();
        let lista = wiersze.into_iter().map(Value::Object).collect();
        Ok((sid.clone(), lista))
    })();
    match wynik {
        Ok(w) => Ok(w),
        Err(BladHq::Sqlite { .. }) => Ok((sid, Vec::new())),
        Err(e) => Err(e),
    }
}

fn sufiks_maly(p: &Path) -> String {
    suffix_pythona(p).to_lowercase()
}

/// `safe_upload_name(raw)`: bezpieczna nazwa pliku w inbox (NFC, bez katalogow, z „_” przed nazwa urzadzenia).
pub fn safe_upload_name(raw: &str) -> String {
    let nfc: String = raw.nfc().collect();
    let zamieniony = nfc.replace('\\', "/");
    let p = system::pathlib(OsStr::new(&zamieniony));
    let name = nazwa_pathlib(&p);
    let (mut stem, ext) = match name.rfind('.') {
        Some(i) => (name[..i].to_owned(), name[i + 1..].to_owned()),
        None => (name.clone(), String::new()),
    };
    let mut oczyszczony = String::new();
    let mut w_serii = false;
    for c in stem.chars() {
        let dozwolony = c == '_' || c == '.' || c == '-' || c.is_alphanumeric();
        if dozwolony {
            w_serii = false;
            oczyszczony.push(c);
        } else if !w_serii {
            w_serii = true;
            oczyszczony.push('_');
        }
    }
    let przyciety = oczyszczony.trim_matches(|c| matches!(c, '.' | '_' | '-'));
    stem = przyciety.chars().take(80).collect();
    if stem.is_empty() {
        stem = "plik".to_owned();
    }
    let pierwsza = stem.split('.').next().unwrap_or("").to_lowercase();
    if ZAREZERWOWANE.contains(&pierwsza.as_str()) {
        stem = format!("_{stem}");
    }
    let ext_oczyszczony: String = ext.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect();
    let ext = ext_oczyszczony.to_ascii_lowercase();
    if ext.is_empty() { stem } else { format!("{stem}.{ext}") }
}

/// `upload_target(inbox, raw_name, now)`: wolna sciezka w inbox/<dzien>/ (plik.png, plik-2.png…).
pub fn upload_target(inbox: &Path, raw_name: &str, dzien: &str) -> PathBuf {
    let day = zlacz(&system::pathlib(inbox.as_os_str()), dzien);
    let name = safe_upload_name(raw_name);
    let (stem, ext) = match name.rfind('.') {
        Some(i) => (name[..i].to_owned(), name[i + 1..].to_owned()),
        None => (name.clone(), String::new()),
    };
    let mut p = zlacz(&day, &name);
    let mut n = 1i64;
    while fs::symlink_metadata(&p).is_ok() {
        n += 1;
        let nowa = if ext.is_empty() {
            format!("{stem}-{n}")
        } else {
            format!("{stem}-{n}.{ext}")
        };
        p = zlacz(&day, &nowa);
    }
    p
}

/// `file_entry(p, base)`: wpis pliku (zalacznik, plik w rozmowie).
pub fn file_entry(p: &Path, base: Option<&Path>) -> Result<Value, BladHq> {
    let pn = system::pathlib(p.as_os_str());
    let meta = fs::metadata(&pn).map_err(|e| BladHq::Rdzen(Blad::systemu(e, &pn)))?;
    let mtime = match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs_f64(),
            Err(e) => -e.duration().as_secs_f64(),
        },
        Err(_) => 0.0,
    };
    let name = nazwa_pathlib(&pn);
    let rel = match base {
        Some(b) => as_posix(&wzgledna(&pn, b)?),
        None => name.clone(),
    };
    let kind = KIND_BY_EXT
        .iter()
        .find(|(e, _)| *e == sufiks_maly(&pn))
        .map_or("other", |(_, k)| *k);
    let mut wynik = Map::new();
    wynik.insert("path".to_owned(), Value::String(as_posix(&pn)));
    wynik.insert("name".to_owned(), Value::String(name));
    wynik.insert("rel".to_owned(), Value::String(rel));
    wynik.insert("size".to_owned(), Value::Number(meta.len().into()));
    wynik.insert(
        "mtime".to_owned(),
        Number::from_f64(mtime).map_or(Value::Null, Value::Number),
    );
    wynik.insert("kind".to_owned(), Value::String(kind.to_owned()));
    Ok(Value::Object(wynik))
}

/// `lib_file(rel, ...)`: plik biblioteki spod node_modules narzedzi, modulow Wideografa, krojow, huashu, silnikjava.
pub fn lib_file(
    rel: &str,
    root: &Path,
    jarvo_root: &Path,
    kroje_root: &Path,
    huashu_root: &Path,
    silnikjava_root: &Path,
    malarz_root: &Path,
) -> Option<PathBuf> {
    let mut parts: Vec<&str> = rel.split('/').filter(|x| !x.is_empty()).collect();
    if parts.is_empty()
        || parts
            .iter()
            .any(|x| x.starts_with('.') || x.contains('\0') || x.contains('\\'))
    {
        return None;
    }
    let mut baza = root;
    if matches!(parts[0], "jarvo" | "kroje" | "huashu" | "silnikjava" | "malarz") {
        baza = match parts[0] {
            "jarvo" => jarvo_root,
            "kroje" => kroje_root,
            "huashu" => huashu_root,
            "silnikjava" => silnikjava_root,
            _ => malarz_root,
        };
        parts = parts[1..].to_vec();
        if parts.is_empty() {
            return None;
        }
    }
    let base = rozwiaz_strict(baza)?;
    let p = rozwiaz_strict(&zlacz_wiele(&base, &parts))?;
    if czy_plik(&p) && within(&p, &base) {
        Some(p)
    } else {
        None
    }
}

/// `compose_message(text, attachments)`: wiadomosc do agenta z lista zalacznikow.
pub fn compose_message(text: &str, attachments: &[String]) -> String {
    let text = system::py_strip(text);
    if attachments.is_empty() {
        return text.to_owned();
    }
    let lines = attachments
        .iter()
        .map(|a| format!("{ATTACH_MARK}{a}"))
        .collect::<Vec<_>>()
        .join("\n");
    let head = if text.is_empty() { "(bez komentarza)" } else { text };
    format!("{head}\n\nZałączniki (pliki na dysku floty):\n{lines}")
}

/// `site_root(file, roots)`: katalog serwowany jako strona dla pliku.
pub fn site_root(file: &Path, allowed: &[PathBuf]) -> PathBuf {
    let f = system::pathlib(file.as_os_str());
    for d in przodkowie(&f).iter().take(4) {
        let w_allowed = allowed.iter().any(|r| within(d, r) && !sciezki_rowne(d, r));
        if !w_allowed {
            break;
        }
        let name = nazwa_pathlib(d).to_lowercase();
        if SITE_DIRS.contains(&name.as_str()) {
            return d.clone();
        }
    }
    rodzic_pathlib(&f)
}

/// `links_load(path)`: slownik linkow podgladu; brak pliku albo zly JSON = {}.
pub fn links_load(path: &Path) -> Value {
    let p = system::pathlib(path.as_os_str());
    let tekst = match przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1) {
        Ok(t) => t,
        Err(_) => return Value::Object(Map::new()),
    };
    match serde_json::from_str::<Value>(&tekst) {
        Ok(v @ Value::Object(_)) => v,
        _ => Value::Object(Map::new()),
    }
}

/// `link_for(path, root, now, ttl)` w zamku: zwraca token i zapisuje plik przez `zapisz`.
pub fn link_for_w_zamku(
    path: &Path,
    root: &Path,
    now: f64,
    ttl: f64,
    token: &mut dyn FnMut() -> Result<String, BladHq>,
    zapisz: &mut dyn FnMut(&Path, &Path) -> Result<(), BladHq>,
) -> Result<String, BladHq> {
    let p = system::pathlib(path.as_os_str());
    let zaladowane = links_load(&p);
    let mapa = jako_map(&zaladowane, "get")?;
    let mut data = Map::new();
    for (tok, v) in mapa.iter() {
        let vm = match v {
            Value::Object(m) => m,
            _ => continue,
        };
        let exp = match vm.get("exp") {
            Some(x) => float_pythona(x)?,
            None => 0.0,
        };
        if exp > now {
            data.insert(tok.clone(), v.clone());
        }
    }
    let root_posix = as_posix(root);
    for (tok, v) in data.iter() {
        let vm = v.as_object().expect("wpis linku to slownik");
        let pasuje = matches!(vm.get("root"), Some(Value::String(s)) if *s == root_posix);
        if pasuje {
            let exp = match vm.get("exp") {
                Some(x) => float_pythona(x)?,
                None => return Err(brak_klucza("exp")),
            };
            if exp - now > ttl / 2.0 {
                return Ok(tok.clone());
            }
        }
    }
    let nowy = token()?;
    let mut wpis = Map::new();
    wpis.insert("root".to_owned(), Value::String(root_posix));
    wpis.insert(
        "exp".to_owned(),
        Number::from_f64(now + ttl).map_or(Value::Null, Value::Number),
    );
    data.insert(nowy.clone(), Value::Object(wpis));
    if data.len() > LINKS_MAX {
        let mut pary: Vec<(f64, String, Value)> = Vec::new();
        for (k, v) in data.into_iter() {
            let vm = v.as_object().ok_or_else(|| zly_typ("wpis linku to nie slownik"))?;
            let exp_val = wymagany(vm, "exp")?;
            let exp = float_pythona(exp_val)?;
            pary.push((exp, k, v));
        }
        pary.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
        let start = pary.len() - LINKS_MAX;
        let mut nowa = Map::new();
        for (_, k, v) in pary.into_iter().skip(start) {
            nowa.insert(k, v);
        }
        data = nowa;
    }
    let tmp = with_suffix(&p, ".tmp")?;
    let tekst = dumps_python(&Value::Object(data));
    fs::write(&tmp, tekst.as_bytes()).map_err(|e| BladHq::Rdzen(Blad::systemu(e, &tmp)))?;
    zapisz(&tmp, &p)?;
    Ok(nowy)
}

/// `link_root(path, token, now)`: katalog strony z waznego linku podgladu.
pub fn link_root(path: &Path, token: Option<&str>, now: f64) -> Result<Option<PathBuf>, BladHq> {
    let dane = links_load(path);
    let Some(token) = token.filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let mapa = jako_map(&dane, "get")?;
    let Some(v) = mapa.get(token) else {
        return Ok(None);
    };
    let Some(vm) = v.as_object() else {
        return Ok(None);
    };
    let exp = match vm.get("exp") {
        Some(x) => float_pythona(x)?,
        None => 0.0,
    };
    if exp <= now {
        return Ok(None);
    }
    let root = wymagany(vm, "root")?;
    let Value::String(s) = root else {
        return Err(zly_typ(format!(
            "expected str, bytes or os.PathLike object, not {}",
            typ_pythona(root)
        )));
    };
    Ok(Some(system::pathlib(OsStr::new(s))))
}

/// `site_file(root, rel, roots)`: plik strony pod `root` dla sciezki z adresu.
pub fn site_file(
    root: &Path,
    rel: &str,
    na_dysk: &mut dyn FnMut(&str) -> Result<PathBuf, BladHq>,
    allowed: &mut dyn FnMut() -> Result<Vec<PathBuf>, BladHq>,
    poufny: &mut dyn FnMut(&str) -> Result<bool, BladHq>,
) -> Result<Option<PathBuf>, BladHq> {
    let root_n = system::pathlib(root.as_os_str());
    let parts: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
    if parts
        .iter()
        .any(|p| p.starts_with('.') || p.contains('\0') || p.contains('\\'))
    {
        return Ok(None);
    }
    let mut p = match rozwiaz_strict(&zlacz_wiele(&root_n, &parts)) {
        Some(p) => p,
        None => return Ok(None),
    };
    if czy_katalog(&p) {
        p = match rozwiaz_strict(&zlacz(&p, "index.html")) {
            Some(x) => x,
            None => return Ok(None),
        };
    }
    let root_res = rozwiaz(&root_n)?;
    if !within(&p, &root_res) || !czy_plik(&p) {
        return Ok(None);
    }
    let raw = tekst_sciezki(&p);
    safe_path(&raw, na_dysk, allowed, poufny)
}

/// `safe_path(raw, roots)`: sciezka pliku do podgladu tylko wewnatrz dozwolonych katalogow.
pub fn safe_path(
    raw: &str,
    na_dysk: &mut dyn FnMut(&str) -> Result<PathBuf, BladHq>,
    allowed: &mut dyn FnMut() -> Result<Vec<PathBuf>, BladHq>,
    poufny: &mut dyn FnMut(&str) -> Result<bool, BladHq>,
) -> Result<Option<PathBuf>, BladHq> {
    if raw.is_empty() || raw.contains('\0') {
        return Ok(None);
    }
    let dysk = na_dysk(raw)?;
    let p = match rozwiaz_strict(&dysk) {
        Some(p) => p,
        None => return Ok(None),
    };
    for root in allowed()? {
        if !within(&p, &root) {
            continue;
        }
        if !czy_plik(&p) {
            return Ok(None);
        }
        let posix = as_posix(&p);
        if poufny(&posix)? {
            return Ok(None);
        }
        return Ok(Some(p));
    }
    Ok(None)
}

/// `typ_pliku(nazwa)`: Content-Type pliku strony.
pub fn typ_pliku(
    nazwa: &str,
    guess_type: &mut dyn FnMut(&str) -> Result<Option<String>, BladHq>,
) -> Result<String, BladHq> {
    let p = system::pathlib(OsStr::new(nazwa));
    let suf = sufiks_maly(&p);
    let mut typ = TYPY_MIME.iter().find(|(e, _)| *e == suf).map(|(_, t)| (*t).to_owned());
    if typ.is_none() {
        typ = guess_type(nazwa)?;
    }
    let typ = typ
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "application/octet-stream".to_owned());
    if typ.starts_with("text/") || TEKSTOWE.contains(&typ.as_str()) {
        Ok(format!("{typ}; charset=utf-8"))
    } else {
        Ok(typ)
    }
}

/// Wynik `polecenie_folderu`: napis linii polecen Windows albo lista argumentow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Polecenie {
    Tekst(String),
    Lista(Vec<String>),
}

/// `polecenie_folderu(plik, system, env, which)`: „Pokaz w folderze” natywnie.
pub fn polecenie_folderu(
    s: &str,
    system_name: &str,
    env_get: &mut dyn FnMut(&str) -> Result<Option<String>, BladHq>,
    which: &mut dyn FnMut(&str) -> Result<Option<String>, BladHq>,
) -> Result<Option<Polecenie>, BladHq> {
    if s.is_empty() || s.chars().any(|c| matches!(c, '"' | '\r' | '\n' | '\0')) {
        return Ok(None);
    }
    if system_name.starts_with("win") {
        let root = match env_get("SystemRoot")? {
            Some(v) => v,
            None => match env_get("SYSTEMROOT")? {
                Some(v) => v,
                None => r"C:\Windows".to_owned(),
            },
        };
        let explorer = format!("{}\\explorer.exe", root.trim_end_matches(|c| c == '\\' || c == '/'));
        let sciezka = s.replace('/', "\\");
        return Ok(Some(Polecenie::Tekst(format!("\"{explorer}\" /select,\"{sciezka}\""))));
    }
    if system_name == "darwin" {
        return Ok(Some(Polecenie::Lista(vec![
            "/usr/bin/open".to_owned(),
            "-R".to_owned(),
            s.to_owned(),
        ])));
    }
    let ma_display = env_get("DISPLAY")?.is_some() || env_get("WAYLAND_DISPLAY")?.is_some();
    if !ma_display {
        return Ok(None);
    }
    match which("xdg-open")? {
        Some(xdg) => {
            let p = system::pathlib(OsStr::new(s));
            let rodzic = rodzic_pathlib(&p);
            Ok(Some(Polecenie::Lista(vec![xdg, rodzic.to_string_lossy().into_owned()])))
        }
        None => Ok(None),
    }
}

#[cfg(test)]
mod testy {
    use std::collections::HashSet;
    use std::fs;

    use rusqlite::params;
    use serde_json::json;

    use super::*;
    use crate::testowe::Katalog;

    const NOW: f64 = 1_800_000_000.0;

    #[cfg(unix)]
    fn symlink(zrodlo: &Path, cel: &Path) {
        std::os::unix::fs::symlink(zrodlo, cel).unwrap();
    }

    #[cfg(windows)]
    fn symlink(zrodlo: &Path, cel: &Path) {
        std::os::windows::fs::symlink_file(zrodlo, cel).unwrap();
    }

    fn kanban(t: &Katalog) -> PathBuf {
        let db = t.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, body TEXT, assignee TEXT,
              status TEXT NOT NULL, priority INTEGER DEFAULT 0, created_by TEXT, created_at INTEGER NOT NULL,
              started_at INTEGER, completed_at INTEGER, workspace_kind TEXT NOT NULL DEFAULT 'scratch',
              workspace_path TEXT, result TEXT, last_heartbeat_at INTEGER, current_run_id INTEGER,
              session_id TEXT, block_kind TEXT, skills TEXT, last_failure_error TEXT);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT NOT NULL, profile TEXT,
              status TEXT NOT NULL, started_at INTEGER NOT NULL);
            CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT NOT NULL, run_id INTEGER,
              kind TEXT NOT NULL, payload TEXT, created_at INTEGER NOT NULL);",
        )
        .unwrap();
        let n = NOW as i64;
        let zadania: [(
            &str,
            &str,
            &str,
            &str,
            i64,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<&str>,
            Option<&str>,
        ); 8] = [
            (
                "t_a1",
                "Research konkurencji",
                "jarvo-sherlock",
                "running",
                n - 3600,
                Some(n - 600),
                None,
                Some(n - 20),
                Some(1),
                Some("sess-sher"),
                None,
            ),
            (
                "t_a2",
                "Landing Ziarno",
                "jarvo-web",
                "review",
                n - 3600,
                Some(n - 1200),
                None,
                Some(n - 400),
                Some(2),
                None,
                None,
            ),
            (
                "t_a3",
                "Grafiki IG",
                "jarvo-studio",
                "blocked",
                n - 3600,
                None,
                None,
                None,
                None,
                None,
                Some("needs_input"),
            ),
            (
                "t_a4",
                "Film Reels",
                "jarvo-studio",
                "ready",
                n - 3600,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            (
                "t_a5",
                "Rolka na otwarcie",
                "jarvo-wideo",
                "todo",
                n - 3600,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            (
                "t_a6",
                "Film z cennikiem",
                "jarvo-wideo",
                "done",
                n - 9000,
                Some(n - 8000),
                Some(n - 7000),
                None,
                None,
                None,
                None,
            ),
            (
                "t_a7",
                "Stara karta",
                "jarvo-wideo",
                "done",
                n - 30 * 86400,
                None,
                Some(n - 29 * 86400),
                None,
                None,
                None,
                None,
            ),
            (
                "t_a8",
                "Dostep do Cloudflare",
                "jarvo-web",
                "blocked",
                n - 3600,
                None,
                None,
                None,
                None,
                None,
                Some("capability"),
            ),
        ];
        for (id, title, assignee, status, created, started, completed, heartbeat, run, session, block) in zadania {
            conn.execute(
                "INSERT INTO tasks (id, title, assignee, status, created_at, started_at, completed_at,
                 last_heartbeat_at, current_run_id, session_id, block_kind) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
                params![
                    id, title, assignee, status, created, started, completed, heartbeat, run, session, block
                ],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO task_runs (id, task_id, profile, status, started_at) VALUES (?,?,?,?,?)",
            params![1, "t_a1", "jarvo-sherlock", "running", n - 600],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs (id, task_id, profile, status, started_at) VALUES (?,?,?,?,?)",
            params![2, "t_a2", "jarvo", "running", n - 60],
        )
        .unwrap();
        let zdarzenia = [
            ("t_a1", "created", json!({}).to_string(), n - 3600),
            ("t_a1", "spawned", json!({}).to_string(), n - 600),
            (
                "t_a2",
                "review_requested",
                json!({"implementer": "jarvo-web"}).to_string(),
                n - 400,
            ),
            (
                "t_a3",
                "blocked",
                json!({"kind": "needs_input", "reason": "Która data otwarcia: 12 czy 19?"}).to_string(),
                n - 900,
            ),
            (
                "t_a8",
                "blocked",
                json!({"kind": "capability", "reason": "brak tokenu Cloudflare"}).to_string(),
                n - 800,
            ),
            ("t_a6", "completed", json!({}).to_string(), n - 7000),
            ("t_a6", "changes_requested", json!({}).to_string(), n - 7500),
            ("t_a1", "commented", json!({}).to_string(), n - 100),
        ];
        for (tid, kind, payload, created) in zdarzenia {
            conn.execute(
                "INSERT INTO task_events (task_id, kind, payload, created_at) VALUES (?,?,?,?)",
                params![tid, kind, payload, created],
            )
            .unwrap();
        }
        db
    }

    fn state_db(t: &Katalog) -> PathBuf {
        let db = t.sciezka().join("state.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, started_at REAL);
            CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, role TEXT NOT NULL,
              content TEXT, tool_call_id TEXT, tool_calls TEXT, tool_name TEXT, timestamp REAL NOT NULL,
              active INTEGER NOT NULL DEFAULT 1, display_kind TEXT);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions VALUES ('sess-sher', 'cli', ?)",
            params![NOW - 600.0],
        )
        .unwrap();
        let rows: Vec<(&str, &str, Option<&str>, Option<String>, Option<&str>, Option<&str>, f64)> = vec![
            ("user", "Karta t_a1: research konkurencji kawiarni", None, None, None, None, NOW - 600.0),
            (
                "assistant",
                "",
                None,
                Some(
                    json!([{"id": "c1", "function": {"name": "web_search", "arguments": json!({"query": "kawiarnie specialty Kraków"}).to_string()}}])
                        .to_string(),
                ),
                None,
                None,
                NOW - 590.0,
            ),
            ("tool", "{\"results\": []}", None, None, Some("c1"), Some("web_search"), NOW - 580.0),
            (
                "assistant",
                "Mam 3 źródła, sprawdzam ceny.",
                None,
                Some(
                    json!([{"id": "c2", "function": {"name": "web_extract", "arguments": {"url": "https://example.com/ceny"}}}])
                        .to_string(),
                ),
                None,
                None,
                NOW - 500.0,
            ),
            ("tool", "Error: timeout", None, None, Some("c2"), Some("web_extract"), NOW - 490.0),
            (
                "assistant",
                "",
                None,
                Some(
                    json!([{"id": "c3", "function": {"name": "write_file", "arguments": json!({"path": "out/RAPORT.md", "content": "..."}).to_string()}}])
                        .to_string(),
                ),
                None,
                None,
                NOW - 30.0,
            ),
        ];
        for (role, content, display, calls, call_id, tool_name, ts) in rows {
            conn.execute(
                "INSERT INTO messages (session_id, role, content, tool_calls, tool_call_id, tool_name, timestamp, display_kind)
                 VALUES ('sess-sher',?,?,?,?,?,?,?)",
                params![role, content, calls, call_id, tool_name, ts, display],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO messages (session_id, role, content, timestamp, active) VALUES ('sess-sher','assistant','stare',?,0)",
            params![NOW - 700.0],
        )
        .unwrap();
        db
    }

    fn pobierz_id(board: &Value) -> HashSet<String> {
        board["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["id"].as_str().map(str::to_owned))
            .collect()
    }

    fn pracownik(board: &Value, id: &str) -> Value {
        board["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"].as_str() == Some(id))
            .unwrap()["worker"]
            .clone()
    }

    #[test]
    fn read_board_okno_i_pracownicy() {
        let t = Katalog::nowy();
        let db = kanban(&t);
        let mut bez = || Ok(());
        let board = read_board(&db, NOW, 7 * 86400, &mut bez).unwrap();
        let ids = pobierz_id(&board);
        assert!(!ids.contains("t_a7"));
        for id in ["t_a1", "t_a2", "t_a3", "t_a6"] {
            assert!(ids.contains(id), "{id}");
        }
        assert_eq!(pracownik(&board, "t_a1"), Value::String("jarvo-sherlock".to_owned()));
        assert_eq!(pracownik(&board, "t_a2"), Value::String("jarvo".to_owned()));
        assert!(board["events"][0]["payload"].is_object());
        assert_eq!(board["ok"], Value::Bool(true));
    }

    #[test]
    fn read_board_brak_pliku() {
        let t = Katalog::nowy();
        let mut bez = || Ok(());
        let board = read_board(&t.sciezka().join("brak.db"), NOW, 7 * 86400, &mut bez).unwrap();
        assert_eq!(board, json!({"tasks": [], "events": [], "ok": false}));
    }

    #[test]
    fn decisions_tylko_needs_input() {
        let t = Katalog::nowy();
        let db = kanban(&t);
        let mut bez = || Ok(());
        let board = read_board(&db, NOW, 7 * 86400, &mut bez).unwrap();
        let decyzje = decisions(&board).unwrap();
        let ids: Vec<&str> = decyzje.iter().filter_map(|d| d["task_id"].as_str()).collect();
        assert_eq!(ids, vec!["t_a3"]);
        assert!(decyzje[0]["reason"].as_str().unwrap().starts_with("Która data"));
    }

    #[test]
    fn decisions_gave_up_i_stary_blok() {
        let t = Katalog::nowy();
        let db = kanban(&t);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "UPDATE tasks SET status = 'blocked', block_kind = NULL WHERE id = 't_a2'",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO task_events (task_id, kind, payload, created_at) VALUES (?,?,?,?)",
                params![
                    "t_a2",
                    "gave_up",
                    json!({"failures": 2, "error": "Traceback…\nError: Unknown skill(s): x"}).to_string(),
                    NOW - 5.0
                ],
            )
            .unwrap();
        }
        let mut bez = || Ok(());
        let board = read_board(&db, NOW, 7 * 86400, &mut bez).unwrap();
        let decyzje = decisions(&board).unwrap();
        let failed: Vec<&Value> = decyzje
            .iter()
            .filter(|d| d.get("kind").and_then(Value::as_str) == Some("failed"))
            .collect();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0]["task_id"], Value::String("t_a2".to_owned()));
        assert_eq!(
            failed[0]["reason"],
            Value::String("Error: Unknown skill(s): x".to_owned())
        );
        assert_eq!(failed[0]["failures"], json!(2));
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "UPDATE task_events SET created_at = ? WHERE task_id = 't_a3'",
                params![(NOW as i64) - 30 * 86400],
            )
            .unwrap();
        }
        let board = read_board(&db, NOW, 7 * 86400, &mut bez).unwrap();
        let decyzje = decisions(&board).unwrap();
        assert!(decyzje[0]["reason"].as_str().unwrap().starts_with("Która data"));
    }

    #[test]
    fn read_session_messages_i_aktywnosc() {
        let t = Katalog::nowy();
        let db = state_db(&t);
        let mut bez = || Ok(());
        let (sid, msgs) = read_session_messages(&db, Some("sess-sher"), None, 120, &mut bez).unwrap();
        assert_eq!(sid.as_deref(), Some("sess-sher"));
        assert!(
            msgs.iter()
                .all(|m| m.get("content").and_then(Value::as_str) != Some("stare"))
        );
        let items = activity_from_messages(&msgs, 40).unwrap();
        assert_eq!(items[0]["kind"], Value::String("brief".to_owned()));
        let ma_tool = |name: &str, status: &str| {
            items.iter().any(|i| {
                i.get("tool").and_then(Value::as_str) == Some(name)
                    && i.get("status").and_then(Value::as_str) == Some(status)
            })
        };
        assert!(ma_tool("web_search", "done"));
        assert!(ma_tool("web_extract", "error"));
        let ostatni = items.last().unwrap();
        assert_eq!(ostatni["tool"], Value::String("write_file".to_owned()));
        assert_eq!(ostatni["status"], Value::String("running".to_owned()));
        let szukanie = items
            .iter()
            .find(|i| i.get("tool").and_then(Value::as_str) == Some("web_search"))
            .unwrap();
        assert_eq!(szukanie["verb"], Value::String("szuka".to_owned()));
        assert_eq!(
            szukanie["detail"],
            Value::String("kawiarnie specialty Kraków".to_owned())
        );
        assert!(items.iter().any(|i| {
            i["kind"] == Value::String("say".to_owned()) && i["text"].as_str().unwrap().contains("3 źródła")
        }));
    }

    #[test]
    fn read_session_messages_szukanie_po_starcie() {
        let t = Katalog::nowy();
        let db = state_db(&t);
        let mut bez = || Ok(());
        let (sid, msgs) = read_session_messages(&db, None, Some(NOW - 601.0), 120, &mut bez).unwrap();
        assert_eq!(sid.as_deref(), Some("sess-sher"));
        assert!(!msgs.is_empty());
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "INSERT INTO sessions VALUES ('chat-hq', 'api_server', ?)",
                params![NOW - 10.0],
            )
            .unwrap();
        }
        let (sid, _) = read_session_messages(&db, None, Some(NOW - 601.0), 120, &mut bez).unwrap();
        assert_eq!(sid.as_deref(), Some("sess-sher"));
    }

    #[test]
    fn tool_label_wartosci_zastepcze() {
        assert_eq!(
            tool_label("kanban_foo_bar", &Value::Null).unwrap()["verb"],
            "kanban: foo bar"
        );
        let b = tool_label(
            "browser_exec",
            &json!({"code": "# Szukam ceny produktu\nnew_tab('https://a.pl')"}),
        )
        .unwrap();
        assert_eq!(b["icon"], "browser");
        assert_eq!(b["verb"], "w przeglądarce");
        assert_eq!(b["detail"], "Szukam ceny produktu");
        assert_eq!(
            tool_label("browser_vault", &Value::Null).unwrap()["verb"],
            "sejf przeglądarki"
        );
        assert_eq!(
            tool_label("browser_vault_new_login", &Value::Null).unwrap()["verb"],
            "zakłada konto w sejfie"
        );
        assert_eq!(tool_label("browser_cdp", &Value::Null).unwrap()["icon"], "browser");
        let dlugi = tool_label("terminal", &json!({"command": "x".repeat(500)})).unwrap();
        let detail = dlugi["detail"].as_str().unwrap();
        assert!(detail.chars().count() <= 140 && detail.ends_with('…'));
        assert_eq!(
            tool_label("web_search", &json!("nie-json")).unwrap()["detail"],
            "nie-json"
        );
        let z = tool_label("web_search", &Value::Null).unwrap();
        assert_eq!(z["tool"], "web_search");
        assert_eq!(z["verb"], "szuka");
        assert_eq!(z["verb_en"], "searching");
        assert_eq!(z["detail"], "");
    }

    #[test]
    fn safe_path_zalacznik_i_zakazy() {
        let t = Katalog::nowy();
        let baza = t.sciezka();
        let dane = baza.join("dane");
        let jarvo = dane.join("jarvo");
        fs::create_dir_all(jarvo.join("workspaces").join("web")).unwrap();
        let zal = dane
            .join("kanban")
            .join("attachments")
            .join("t_962c5ccc")
            .join("wynik_paczka_3.md");
        fs::create_dir_all(zal.parent().unwrap()).unwrap();
        fs::write(&zal, "# wynik").unwrap();
        let baza_kanbana = dane.join("kanban").join("kanban.db");
        fs::write(&baza_kanbana, b"").unwrap();
        let katalogi = allowed(&jarvo).unwrap();
        let dane_kopia = dane.clone();
        let mut na_dysk = |raw: &str| -> Result<PathBuf, BladHq> {
            if let Some(reszta) = raw.strip_prefix("/opt/data/") {
                Ok(dane_kopia.join(reszta))
            } else {
                Ok(PathBuf::from(raw))
            }
        };
        let mut allowed_cb = || Ok(katalogi.clone());
        let mut poufny = |p: &str| Ok(p.ends_with(".env"));
        let ok = safe_path(&zal.to_string_lossy(), &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap();
        assert_eq!(ok, Some(zal.canonicalize().unwrap()));
        assert_eq_none(safe_path(
            &baza_kanbana.to_string_lossy(),
            &mut na_dysk,
            &mut allowed_cb,
            &mut poufny,
        ));
        let plik = jarvo.join("workspaces").join("web").join("a.png");
        fs::write(&plik, b"png").unwrap();
        let alias = "/opt/data/jarvo/workspaces/web/a.png";
        assert_eq!(
            safe_path(alias, &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(),
            Some(plik.canonicalize().unwrap())
        );
        assert_eq!(
            safe_path("/opt/data/profiles/.env", &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(),
            None
        );
        assert_eq!(
            safe_path(
                "/opt/data/jarvo/workspaces/../../profiles/.env",
                &mut na_dysk,
                &mut allowed_cb,
                &mut poufny,
            )
            .unwrap(),
            None
        );
        let sekret = jarvo.join("workspaces").join(".env");
        fs::write(&sekret, "K=1").unwrap();
        assert_eq!(
            safe_path(&sekret.to_string_lossy(), &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(),
            None
        );
        let zewnatrz = baza.join("profiles").join(".env");
        fs::create_dir_all(zewnatrz.parent().unwrap()).unwrap();
        fs::write(&zewnatrz, "K=1").unwrap();
        let link = jarvo.join("workspaces").join("link.env");
        symlink(&zewnatrz, &link);
        assert_eq!(
            safe_path(&link.to_string_lossy(), &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(),
            None
        );
        assert_eq!(safe_path("", &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(), None);
    }

    fn assert_eq_none(wynik: Result<Option<PathBuf>, BladHq>) {
        assert_eq!(wynik.unwrap(), None);
    }

    #[test]
    fn safe_upload_name_przypadki() {
        assert_eq!(
            safe_upload_name("zdjęcie z telefonu (1).JPG"),
            "zdjęcie_z_telefonu_1.jpg"
        );
        assert_eq!(safe_upload_name("../../profiles/.env"), "plik.env");
        assert_eq!(safe_upload_name("C:\\Users\\ja\\Pulpit\\foto.png"), "foto.png");
        assert_eq!(safe_upload_name(""), "plik");
        assert_eq!(safe_upload_name("CON"), "_CON");
        assert_eq!(safe_upload_name("nul.txt"), "_nul.txt");
        assert_eq!(safe_upload_name("com1.tar.gz"), "_com1.tar.gz");
        assert_eq!(safe_upload_name("LPT9.PDF"), "_LPT9.pdf");
        assert_eq!(safe_upload_name("Aux"), "_Aux");
        for zwykla in ["console.txt", "conan.png", "nule.txt", "com10.txt", "raport-con.txt"] {
            assert_eq!(safe_upload_name(zwykla), zwykla);
        }
        assert_eq!(safe_upload_name("Z\u{0307}o\u{0301}\u{0142}c\u{0301}.png"), "Żółć.png");
        assert_eq!(safe_upload_name("../../CON.json"), "_CON.json");
    }

    #[test]
    fn upload_target_wolne_nazwy() {
        let t = Katalog::nowy();
        let inbox = t.sciezka().join("inbox");
        let dzien = "2027-01-15";
        let t1 = upload_target(&inbox, "foto.png", dzien);
        assert_eq!(t1.parent().unwrap().parent().unwrap(), inbox.as_path());
        assert_eq!(t1.file_name().unwrap(), "foto.png");
        fs::create_dir_all(t1.parent().unwrap()).unwrap();
        fs::write(&t1, b"x").unwrap();
        let t2 = upload_target(&inbox, "foto.png", dzien);
        assert_eq!(t2.file_name().unwrap(), "foto-2.png");
        symlink(
            &t1.parent().unwrap().join("nie-ma"),
            &t1.parent().unwrap().join("foto-2.png"),
        );
        let t3 = upload_target(&inbox, "foto.png", dzien);
        assert_eq!(t3.file_name().unwrap(), "foto-3.png");
    }

    #[test]
    fn compose_message_wiadomosci() {
        let msg = compose_message("Co tu jest?", &["/opt/data/jarvo/inbox/2026-09-28/foto.png".to_owned()]);
        assert!(msg.starts_with("Co tu jest?\n\nZałączniki"));
        assert!(msg.ends_with("📎 /opt/data/jarvo/inbox/2026-09-28/foto.png"));
        assert!(compose_message("  ", &["/a.png".to_owned()]).starts_with("(bez komentarza)"));
        assert_eq!(compose_message("sam tekst", &[]), "sam tekst");
    }

    #[test]
    fn link_for_i_link_root_wspolny_plik() {
        let t = Katalog::nowy();
        let links = t.sciezka().join("state").join("preview-links.json");
        let site = t
            .sciezka()
            .join("jarvo")
            .join("missions")
            .join("M-1")
            .join("web")
            .join("out");
        przygotuj_katalog_dla_pliku(&links).unwrap();
        let mut licznik = 0;
        let mut token = || {
            licznik += 1;
            Ok(format!("t{licznik}"))
        };
        let mut zapisz =
            |tmp: &Path, cel: &Path| fs::rename(tmp, cel).map_err(|e| BladHq::Rdzen(Blad::systemu2(e, tmp, cel)));
        let t1 = link_for_w_zamku(&links, &site, NOW, LINK_TTL as f64, &mut token, &mut zapisz).unwrap();
        assert_eq!(t1, "t1");
        let t1b = link_for_w_zamku(&links, &site, NOW + 3600.0, LINK_TTL as f64, &mut token, &mut zapisz).unwrap();
        assert_eq!(t1b, t1);
        assert_eq!(link_root(&links, Some(&t1), NOW + 60.0).unwrap(), Some(site.clone()));
        assert_eq!(link_root(&links, Some(&t1), NOW + LINK_TTL as f64 + 1.0).unwrap(), None);
        assert_eq!(link_root(&links, Some("zly-token"), NOW).unwrap(), None);
        assert_eq!(link_root(&links, None, NOW).unwrap(), None);
        let t2 = link_for_w_zamku(
            &links,
            &site,
            NOW + LINK_TTL as f64 * 0.6,
            LINK_TTL as f64,
            &mut token,
            &mut zapisz,
        )
        .unwrap();
        assert_eq!(t2, "t2");
        assert_ne!(t2, t1);
        let dane = links_load(&links);
        assert_eq!(dane.get(t1.as_str()).unwrap()["root"], Value::String(as_posix(&site)));
    }

    #[test]
    fn links_load_zly_plik() {
        let t = Katalog::nowy();
        assert_eq!(links_load(&t.sciezka().join("brak.json")), json!({}));
        let zly = t.sciezka().join("zly.json");
        fs::write(&zly, "[1, 2]").unwrap();
        assert_eq!(links_load(&zly), json!({}));
        let ok = t.sciezka().join("ok.json");
        fs::write(&ok, "{\"a\": 1}").unwrap();
        assert_eq!(links_load(&ok), json!({"a": 1}));
    }

    #[test]
    fn site_root_i_site_file() {
        let t = Katalog::nowy();
        let baza = t.sciezka();
        let jarvo = baza.join("jarvo");
        let ws = jarvo.join("missions").join("M-1").join("web");
        fs::create_dir_all(ws.join("out").join("img")).unwrap();
        fs::write(ws.join("out").join("index.html"), "<h1>x</h1>").unwrap();
        fs::write(ws.join("out").join("img").join("logo.png"), b"png").unwrap();
        fs::write(ws.join("out").join(".env"), "SECRET=1").unwrap();
        fs::create_dir_all(ws.join("site").join("dist").join("blog")).unwrap();
        fs::write(ws.join("site").join("dist").join("blog").join("index.html"), "post").unwrap();
        fs::write(ws.join("notes.html"), "n").unwrap();
        let sekret = baza.join("secret.txt");
        fs::write(&sekret, "s").unwrap();
        let katalogi = allowed(&jarvo).unwrap();
        let root = site_root(&ws.join("out").join("index.html").canonicalize().unwrap(), &katalogi);
        assert_eq!(root, ws.join("out").canonicalize().unwrap());
        assert_eq!(
            site_root(
                &ws.join("site")
                    .join("dist")
                    .join("blog")
                    .join("index.html")
                    .canonicalize()
                    .unwrap(),
                &katalogi
            ),
            ws.join("site").join("dist").canonicalize().unwrap()
        );
        assert_eq!(
            site_root(&ws.join("notes.html").canonicalize().unwrap(), &katalogi),
            ws.canonicalize().unwrap()
        );
        let mut na_dysk = |raw: &str| Ok(PathBuf::from(raw));
        let mut allowed_cb = || Ok(katalogi.clone());
        let mut poufny = |p: &str| Ok(p.ends_with(".env"));
        assert_eq!(
            site_file(&root, "index.html", &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(),
            Some(ws.join("out").join("index.html").canonicalize().unwrap())
        );
        assert_eq!(
            site_file(&root, "", &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(),
            Some(ws.join("out").join("index.html").canonicalize().unwrap())
        );
        assert_eq!(
            site_file(&root, "img/logo.png", &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(),
            Some(ws.join("out").join("img").join("logo.png").canonicalize().unwrap())
        );
        assert_eq!(
            site_file(&root, "../notes.html", &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(),
            None
        );
        assert_eq!(
            site_file(&root, ".env", &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(),
            None
        );
        assert_eq!(
            site_file(
                &root,
                "img/..%2f..%2fnotes.html",
                &mut na_dysk,
                &mut allowed_cb,
                &mut poufny
            )
            .unwrap(),
            None
        );
        let leak = ws.join("out").join("leak");
        symlink(&sekret, &leak);
        assert_eq!(
            site_file(&root, "leak", &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(),
            None
        );
    }

    #[test]
    fn typy_plikow_z_jawnej_mapy() {
        let mut guess = |_n: &str| Ok(Some("text/plain".to_owned()));
        assert_eq!(
            typ_pliku("app.js", &mut guess).unwrap(),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(
            typ_pliku("modul.MJS", &mut guess).unwrap(),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(
            typ_pliku("logo.svg", &mut guess).unwrap(),
            "image/svg+xml; charset=utf-8"
        );
        assert_eq!(
            typ_pliku("dane.json", &mut guess).unwrap(),
            "application/json; charset=utf-8"
        );
        assert_eq!(typ_pliku("zdjecie.PNG", &mut guess).unwrap(), "image/png");
        assert_eq!(typ_pliku("film.mov", &mut guess).unwrap(), "video/quicktime");
        assert_eq!(typ_pliku("silnik.wasm", &mut guess).unwrap(), "application/wasm");
        assert_eq!(typ_pliku("kroj.woff2", &mut guess).unwrap(), "font/woff2");
        assert_eq!(typ_pliku("raport.pdf", &mut guess).unwrap(), "application/pdf");
        let mut brak = |_n: &str| Ok(None);
        assert_eq!(
            typ_pliku("plik.nieznane", &mut brak).unwrap(),
            "application/octet-stream"
        );
        let mut tekst = |_n: &str| Ok(Some("text/plain".to_owned()));
        assert_eq!(
            typ_pliku("plik.nieznane", &mut tekst).unwrap(),
            "text/plain; charset=utf-8"
        );
    }

    #[test]
    fn polecenie_folderu_na_systemach() {
        let plik = "D:/Dane/Michał Żółć/raport strony.pdf";
        let mut win = |nazwa: &str| Ok((nazwa == "SystemRoot").then(|| "C:\\Windows".to_owned()));
        let mut which_none = |_n: &str| Ok(None);
        assert_eq!(
            polecenie_folderu(plik, "win32", &mut win, &mut which_none).unwrap(),
            Some(Polecenie::Tekst(
                "\"C:\\Windows\\explorer.exe\" /select,\"D:\\Dane\\Michał Żółć\\raport strony.pdf\"".to_owned()
            ))
        );
        let mut pusty = |_n: &str| Ok(None);
        assert_eq!(
            polecenie_folderu(plik, "win32", &mut pusty, &mut which_none).unwrap(),
            Some(Polecenie::Tekst(
                "\"C:\\Windows\\explorer.exe\" /select,\"D:\\Dane\\Michał Żółć\\raport strony.pdf\"".to_owned()
            ))
        );
        let mut darwin = |_n: &str| Ok(None);
        assert_eq!(
            polecenie_folderu(plik, "darwin", &mut darwin, &mut which_none).unwrap(),
            Some(Polecenie::Lista(vec![
                "/usr/bin/open".to_owned(),
                "-R".to_owned(),
                plik.to_owned()
            ]))
        );
        let mut display = |nazwa: &str| Ok((nazwa == "DISPLAY").then(|| ":0".to_owned()));
        let mut which_xdg = |_n: &str| Ok(Some("/usr/bin/xdg-open".to_owned()));
        let rodzic = rodzic_pathlib(&system::pathlib(OsStr::new(plik)))
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            polecenie_folderu(plik, "linux", &mut display, &mut which_xdg).unwrap(),
            Some(Polecenie::Lista(vec!["/usr/bin/xdg-open".to_owned(), rodzic.clone()]))
        );
        let mut wayland = |nazwa: &str| Ok((nazwa == "WAYLAND_DISPLAY").then(|| "wayland-0".to_owned()));
        assert_eq!(
            polecenie_folderu(plik, "linux", &mut wayland, &mut which_xdg).unwrap(),
            Some(Polecenie::Lista(vec!["/usr/bin/xdg-open".to_owned(), rodzic]))
        );
        let mut bez_pulpitu = |_n: &str| Ok(None);
        assert_eq!(
            polecenie_folderu(plik, "linux", &mut bez_pulpitu, &mut which_xdg).unwrap(),
            None
        );
        let mut display2 = |nazwa: &str| Ok((nazwa == "DISPLAY").then(|| ":0".to_owned()));
        assert_eq!(
            polecenie_folderu(plik, "linux", &mut display2, &mut which_none).unwrap(),
            None
        );
        for zla in ["D:/a\"b.txt", "D:/a\nb.txt", ""] {
            let mut win2 = |_n: &str| Ok(None);
            assert_eq!(
                polecenie_folderu(zla, "win32", &mut win2, &mut which_none).unwrap(),
                None
            );
        }
    }

    #[test]
    fn load_fleet_z_pliku() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("fleet.json");
        fs::write(
            &p,
            json!({"agents": [{"name": "jarvo"}, {"title": "bez nazwy"}]}).to_string(),
        )
        .unwrap();
        assert_eq!(load_fleet(&p).unwrap(), vec![json!({"name": "jarvo"})]);
        assert_eq!(load_fleet(&t.sciezka().join("brak.json")).unwrap(), Vec::<Value>::new());
        let zly = t.sciezka().join("zly.json");
        fs::write(&zly, "nie-json").unwrap();
        assert_eq!(load_fleet(&zly).unwrap(), Vec::<Value>::new());
    }

    #[test]
    fn lib_file_biblioteki_i_zakazy() {
        let t = Katalog::nowy();
        let baza = t.sciezka();
        let nm = baza.join("node_modules");
        fs::create_dir_all(nm.join("gsap").join("dist")).unwrap();
        fs::write(nm.join("gsap").join("dist").join("gsap.min.js"), "gsap").unwrap();
        fs::create_dir_all(nm.join(".bin")).unwrap();
        fs::write(nm.join(".bin").join("x"), "x").unwrap();
        let sekret = baza.join("sekret.txt");
        fs::write(&sekret, "tajne").unwrap();
        symlink(&sekret, &nm.join("link"));
        let js = baza.join("jarvo-js");
        fs::create_dir_all(&js).unwrap();
        fs::write(js.join("ruch.js"), "export const x = 1;").unwrap();
        let kr = baza.join("kroje");
        fs::create_dir_all(&kr).unwrap();
        fs::write(kr.join("kroje.css"), "@font-face {}").unwrap();
        let hs = baza.join("engine");
        fs::create_dir_all(hs.join("lib")).unwrap();
        fs::write(hs.join("lib").join("paint.js"), "// paint").unwrap();
        let sj = baza.join("silnikjava");
        fs::create_dir_all(sj.join("src")).unwrap();
        fs::write(sj.join("src").join("index.js"), "x").unwrap();
        let mal = sj.join(".claude").join("skills").join("malarz");
        fs::create_dir_all(mal.join("lib")).unwrap();
        fs::write(mal.join("lib").join("pedzel.js"), "x").unwrap();
        let pusty = PathBuf::from("/nie-ma");
        assert_eq!(
            lib_file("gsap/dist/gsap.min.js", &nm, &js, &kr, &hs, &sj, &mal),
            Some(nm.join("gsap").join("dist").join("gsap.min.js").canonicalize().unwrap())
        );
        for zle in ["../sekret.txt", ".bin/x", "link", "gsap", "", "gsap/dist/brak.js"] {
            assert_eq!(lib_file(zle, &nm, &js, &kr, &hs, &sj, &mal), None, "{zle}");
        }
        assert_eq!(
            lib_file("jarvo/ruch.js", &nm, &js, &kr, &hs, &sj, &mal),
            Some(js.join("ruch.js").canonicalize().unwrap())
        );
        for zle in ["jarvo", "jarvo/", "jarvo/../sekret.txt", "jarvo/brak.js"] {
            assert_eq!(lib_file(zle, &nm, &js, &kr, &hs, &sj, &mal), None, "{zle}");
        }
        assert_eq!(
            lib_file("kroje/kroje.css", &nm, &js, &kr, &hs, &sj, &mal),
            Some(kr.join("kroje.css").canonicalize().unwrap())
        );
        assert_eq!(
            lib_file("huashu/lib/paint.js", &nm, &js, &kr, &hs, &sj, &mal),
            Some(hs.join("lib").join("paint.js").canonicalize().unwrap())
        );
        assert_eq!(
            lib_file("silnikjava/src/index.js", &pusty, &pusty, &pusty, &pusty, &sj, &mal),
            Some(sj.join("src").join("index.js").canonicalize().unwrap())
        );
        assert_eq!(
            lib_file("malarz/lib/pedzel.js", &pusty, &pusty, &pusty, &pusty, &pusty, &mal),
            Some(mal.join("lib").join("pedzel.js").canonicalize().unwrap())
        );
        assert_eq!(
            lib_file(
                "silnikjava/.claude/skills/malarz/lib/pedzel.js",
                &pusty,
                &pusty,
                &pusty,
                &pusty,
                &sj,
                &mal
            ),
            None
        );
    }

    #[test]
    fn file_entry_wpis_pliku() {
        let t = Katalog::nowy();
        let dir = t.sciezka();
        let p = dir.join("plik.txt");
        fs::write(&p, "abc").unwrap();
        let wpis = file_entry(&p, Some(dir)).unwrap();
        assert_eq!(wpis["name"], "plik.txt");
        assert_eq!(wpis["rel"], "plik.txt");
        assert_eq!(wpis["size"], json!(3));
        assert_eq!(wpis["kind"], "text");
        assert_eq!(wpis["path"], Value::String(as_posix(&p)));
        assert!(wpis["mtime"].as_f64().unwrap() > 0.0);
        let bez_bazy = file_entry(&p, None).unwrap();
        assert_eq!(bez_bazy["rel"], "plik.txt");
        assert!(file_entry(&dir.join("brak.txt"), None).is_err());
    }

    #[test]
    fn sciezki_domyslne_i_pochodne() {
        let dom = PathBuf::from("/home/ola/.jarvo/dane");
        assert_eq!(jarvo_dir(&dom, None), PathBuf::from("/home/ola/.jarvo/dane/jarvo"));
        assert_eq!(jarvo_dir(&dom, Some("/tmp/j")), PathBuf::from("/tmp/j"));
        let jd = PathBuf::from("/a/jarvo");
        assert_eq!(
            lib_root(&jd, None),
            PathBuf::from("/a/jarvo/narzedzia/node/node_modules")
        );
        assert_eq!(lib_root(&jd, Some("/n")), PathBuf::from("/n/node/node_modules"));
        let lib = PathBuf::from("/a/narzedzia/node/node_modules");
        assert_eq!(jarvo_js_root(&lib), PathBuf::from("/a/narzedzia/jarvo-js"));
        assert_eq!(
            huashu_root(&lib),
            PathBuf::from("/a/narzedzia/huashu-art-motion/scripts/engine")
        );
        let sj = silnikjava_root(&lib);
        assert_eq!(sj, PathBuf::from("/a/narzedzia/silnikjava"));
        assert_eq!(
            malarz_root(&sj),
            PathBuf::from("/a/narzedzia/silnikjava/.claude/skills/malarz")
        );
        assert_eq!(links_file(&jd), PathBuf::from("/a/jarvo/state/preview-links.json"));
    }

    #[test]
    fn kroje_root_i_tu_wtyczki() {
        let t = Katalog::nowy();
        let plugin = t.sciezka().join("hq").join("plugin");
        fs::create_dir_all(&plugin).unwrap();
        let plik = plugin.join("hq_core.py");
        fs::write(&plik, "").unwrap();
        assert_eq!(tu_wtyczki(&plik).unwrap(), plugin.canonicalize().unwrap());
        let web_kroje = t.sciezka().join("hq").join("web").join("fonts").join("kroje");
        fs::create_dir_all(&web_kroje).unwrap();
        fs::write(web_kroje.join("kroje.css"), "x").unwrap();
        assert_eq!(kroje_root(&plik).unwrap(), web_kroje.canonicalize().unwrap());
        let dist = plugin.join("dist").join("fonts").join("kroje");
        fs::create_dir_all(&dist).unwrap();
        fs::write(dist.join("kroje.css"), "x").unwrap();
        assert_eq!(kroje_root(&plik).unwrap(), dist.canonicalize().unwrap());
    }

    #[test]
    fn allowed_zwraca_katalogi_podgladu() {
        let t = Katalog::nowy();
        let jarvo = t.sciezka().join("jarvo");
        for r in PREVIEW_ROOTS {
            fs::create_dir_all(jarvo.join(r)).unwrap();
        }
        for (a, b) in PREVIEW_KANBAN {
            fs::create_dir_all(t.sciezka().join(a).join(b)).unwrap();
        }
        let lista = allowed(&jarvo).unwrap();
        assert_eq!(lista.len(), 6);
        for r in PREVIEW_ROOTS {
            assert!(lista.contains(&jarvo.join(r).canonicalize().unwrap()));
        }
        for (a, b) in PREVIEW_KANBAN {
            assert!(lista.contains(&t.sciezka().join(a).join(b).canonicalize().unwrap()));
        }
    }

    #[test]
    fn przygotuj_katalog_i_with_suffix() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("a").join("b").join("plik.json");
        przygotuj_katalog_dla_pliku(&plik).unwrap();
        assert!(plik.parent().unwrap().is_dir());
        assert_eq!(
            with_suffix(Path::new("preview-links.json"), ".lock").unwrap(),
            PathBuf::from("preview-links.lock")
        );
        assert_eq!(
            with_suffix(Path::new(".env"), ".lock").unwrap(),
            PathBuf::from(".env.lock")
        );
        assert_eq!(
            with_suffix(Path::new("plik"), ".tmp").unwrap(),
            PathBuf::from("plik.tmp")
        );
        assert!(with_suffix(Path::new("plik.json"), "x").is_err());
    }

    #[test]
    fn payload_i_clip() {
        assert_eq!(payload(&json!({"a": 1})), json!({"a": 1}));
        assert_eq!(payload(&json!("{\"a\": 1}")), json!({"a": 1}));
        assert_eq!(payload(&json!("[1, 2]")), json!({"value": [1, 2]}));
        assert_eq!(payload(&json!("nie-json")), json!({"text": "nie-json"}));
        assert_eq!(payload(&Value::Null), json!({}));
        assert_eq!(payload(&json!(true)), json!({"text": "True"}));
        assert_eq!(clip("  abc  ", 3), "abc");
        assert_eq!(clip("abcdef", 4), "abc…");
        assert_eq!(clip("  abcdef  ", 3), "ab…");
    }

    #[test]
    fn last_event_index_pierwsze_pasujace() {
        let zdarzenia = vec![
            json!({"task_id": "t1", "kind": "blocked", "created_at": 1}),
            json!({"task_id": "t2", "kind": "gave_up", "created_at": 2}),
            json!({"task_id": "t1", "kind": "blocked", "created_at": 3}),
        ];
        assert_eq!(
            last_event_index(&zdarzenia, &json!("t1"), &json!("blocked")).unwrap(),
            Some(0)
        );
        assert_eq!(
            last_event_index(&zdarzenia, &json!("t2"), &json!("blocked")).unwrap(),
            None
        );
        assert!(last_event_index(&vec![json!({"kind": "blocked"})], &json!("t1"), &json!("blocked")).is_err());
    }

    #[test]
    fn within_sciezki() {
        assert!(within(Path::new("/a/b"), Path::new("/a")));
        assert!(within(Path::new("/a"), Path::new("/a")));
        assert!(!within(Path::new("/ab"), Path::new("/a")));
        assert!(!within(Path::new("/a/b"), Path::new("/a/b/c")));
        assert!(within(Path::new("a/b"), Path::new(".")));
        assert!(!within(Path::new("/a/b"), Path::new(".")));
    }
}
