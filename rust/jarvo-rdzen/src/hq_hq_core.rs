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
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, ToSql};
use serde_json::{Map, Number, Value};
use unicode_normalization::UnicodeNormalization;

use crate::blad::{Blad, Rodzaj};
use crate::fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use crate::fundament::sciezka::{nazwa_path as nazwa_pathlib, rodzic_pathlib, tekst_sciezki, zlacz, zlacz_wiele};
use crate::fundament::sqlite;
use crate::fundament::tekst::linie as linie_pythona;
use crate::przenosne::{self, Kodowanie};
use crate::system;

/// Statusy otwartych kart kanbana.
pub const OPEN: [&str; 7] = ["triage", "todo", "ready", "running", "blocked", "review", "scheduled"];
/// Domyślny limit osi aktywności.
pub const ACTIVITY_LIMIT: i64 = 40;
/// Katalogi floty widoczne w podglądzie.
pub const PREVIEW_ROOTS: [&str; 4] = ["workspaces", "missions", "knowledge", "inbox"];
/// Katalogi kanbana widoczne w podglądzie: załączniki i katalogi robocze zadań.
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
/// Opisy narzędzi: (nazwa, ikona, czasownik po polsku, czasownik po angielsku).
pub const NARZEDZIA: [(&str, &str, &str, &str); 42] = [
    ("web_search", "search", "szuka", "searching"),
    ("web_extract", "page", "czyta stronę", "reading page"),
    ("web_crawl", "page", "przegląda stronę", "browsing site"),
    ("terminal", "terminal", "terminal", "terminal"),
    ("execute_code", "terminal", "liczy w Pythonie", "running Python"),
    ("read_file", "file", "czyta", "reading"),
    ("write_file", "write", "pisze", "writing"),
    ("patch", "write", "poprawia", "editing"),
    ("search_files", "search", "przeszukuje pliki", "searching files"),
    ("browser_exec", "browser", "w przeglądarce", "in browser"),
    ("browser_vault", "browser", "sejf przeglądarki", "browser vault"),
    (
        "browser_vault_new_login",
        "browser",
        "zakłada konto w sejfie",
        "saving new login",
    ),
    ("vision_analyze", "eye", "ogląda obraz", "looking at image"),
    ("image_generate", "image", "generuje obraz", "generating image"),
    ("video_generate", "video", "generuje wideo", "generating video"),
    ("text_to_speech", "audio", "nagrywa głos", "recording voice"),
    ("skill_view", "book", "czyta skill", "reading skill"),
    ("skills_list", "book", "przegląda skille", "browsing skills"),
    ("memory", "memory", "zapisuje w pamięci", "saving to memory"),
    ("session_search", "memory", "szuka w historii", "searching history"),
    ("todo", "check", "planuje kroki", "planning steps"),
    ("clarify", "question", "dopytuje", "asking"),
    ("delegate_task", "team", "deleguje podzadanie", "delegating subtask"),
    ("kanban_create", "card", "zakłada kartę", "creating card"),
    ("kanban_comment", "card", "komentuje kartę", "commenting on card"),
    ("kanban_complete", "done", "zamyka kartę", "closing card"),
    ("kanban_block", "block", "blokuje kartę", "blocking card"),
    (
        "kanban_request_review",
        "review",
        "oddaje do oceny",
        "sending for review",
    ),
    (
        "kanban_request_changes",
        "review",
        "odsyła do poprawki",
        "requesting changes",
    ),
    ("kanban_list", "card", "przegląda tablicę", "checking the board"),
    ("kanban_show", "card", "czyta kartę", "reading card"),
    ("cronjob", "clock", "ustawia rutynę", "setting a routine"),
    ("bash", "terminal", "terminal", "terminal"),
    ("read", "file", "czyta", "reading"),
    ("edit", "write", "poprawia plik", "editing a file"),
    ("ast_edit", "write", "poprawia plik", "editing a file"),
    ("write", "write", "pisze plik", "writing a file"),
    ("grep", "search", "szuka w plikach", "searching files"),
    ("glob", "search", "szuka plików", "finding files"),
    ("eval", "terminal", "uruchamia kod", "running code"),
    ("task", "team", "zleca podagentowi", "delegating to a subagent"),
    ("wait", "clock", "czeka na pracę w tle", "waiting for background work"),
];
/// Znacznik załącznika w wiadomości do agenta.
pub const ATTACH_MARK: &str = "📎 ";
/// Największy załącznik czatu w bajtach.
pub const UPLOAD_MAX: i64 = 50 * 1024 * 1024;
/// Nazwy urządzeń Windows, których nie da się zapisać jako plik.
pub const ZAREZERWOWANE: [&str; 30] = [
    "con", "prn", "aux", "nul", "com0", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "com¹",
    "com²", "com³", "lpt0", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9", "lpt¹", "lpt²",
    "lpt³",
];
/// Katalogi, od których liczymy stronę podglądu.
pub const SITE_DIRS: [&str; 7] = ["out", "dist", "build", "public", "site", "_site", "www"];
/// Ważność linku podglądu w sekundach.
pub const LINK_TTL: i64 = 7 * 86400;
/// Najwyżej tyle linków podglądu w pliku.
pub const LINKS_MAX: usize = 500;
/// Typy MIME plików serwera podglądu.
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
/// Typy tekstowe, które dostają `; charset=utf-8`.
pub const TEKSTOWE: [&str; 5] = [
    "application/javascript",
    "application/json",
    "application/xml",
    "image/svg+xml",
    "model/gltf+json",
];

/// Klucz wewnętrznej wartości bajtów (SQLite BLOB) w `serde_json::Value`.
const KLUCZ_BAJTY: &str = "\u{1f}jarvo:bajty";

/// Wartość bajtów przenoszona przez `serde_json::Value` do wiązania (w Pythonie `bytes`).
pub fn wartosc_bajtow(bajty: &[u8]) -> Value {
    let mut mapa = Map::new();
    mapa.insert(
        KLUCZ_BAJTY.to_owned(),
        Value::Array(bajty.iter().map(|b| Value::Number(u64::from(*b).into())).collect()),
    );
    Value::Object(mapa)
}

/// Bajty z wewnętrznej wartości `wartosc_bajtow`.
pub fn bajty_z_wartosci(v: &Value) -> Option<Vec<u8>> {
    let Value::Object(mapa) = v else { return None };
    if mapa.len() != 1 {
        return None;
    }
    let Value::Array(lista) = mapa.get(KLUCZ_BAJTY)? else {
        return None;
    };
    let mut wynik = Vec::with_capacity(lista.len());
    for x in lista {
        wynik.push(u8::try_from(x.as_u64()?).ok()?);
    }
    Some(wynik)
}

fn prawdziwa_hq(v: &Value) -> bool {
    match bajty_z_wartosci(v) {
        Some(b) => !b.is_empty(),
        None => prawdziwa(v),
    }
}

fn repr_bajtow(b: &[u8]) -> String {
    let cudz = if b.contains(&b'\'') && !b.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from("b");
    out.push(cudz);
    for &x in b {
        match x {
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            x if x == cudz as u8 => {
                out.push('\\');
                out.push(x as char);
            }
            0x20..=0x7e => out.push(x as char),
            _ => out.push_str(&format!("\\x{x:02x}")),
        }
    }
    out.push(cudz);
    out
}

fn str_python(v: &Value) -> String {
    match bajty_z_wartosci(v) {
        Some(b) => repr_bajtow(&b),
        None => tekst_pythona(v),
    }
}

/// Rodzaj błędu SQLite tłumaczony w wiązaniu na klasę wyjątku sqlite3.
impl From<rusqlite::Error> for Blad {
    fn from(blad: rusqlite::Error) -> Self {
        match blad {
            rusqlite::Error::SqliteFailure(blad_sqlite, komunikat) => {
                let kod = blad_sqlite.extended_code;
                let tekst = komunikat.unwrap_or_else(|| format!("SQLite error code {kod}"));
                Blad::komunikat(rodzaj_sqlite(kod & 0xff), tekst)
            }
            inne => Blad::komunikat(Rodzaj::SqliteOperational, inne.to_string()),
        }
    }
}

fn rodzaj_sqlite(kod: i32) -> Rodzaj {
    match kod {
        1 => Rodzaj::SqliteOperational,
        2 => Rodzaj::SqliteInternal,
        3 | 4 => Rodzaj::SqliteDatabase,
        5 => Rodzaj::SqliteZajety,
        6 => Rodzaj::SqliteOperational,
        7 => Rodzaj::SqliteMemory,
        8..=10 => Rodzaj::SqliteOperational,
        11 => Rodzaj::SqliteDatabase,
        12 => Rodzaj::SqliteOperational,
        13 => Rodzaj::SqliteOperational,
        14 => Rodzaj::SqliteOperational,
        15 | 16 => Rodzaj::SqliteDatabase,
        17 => Rodzaj::SqliteOperational,
        18 => Rodzaj::SqliteData,
        19 => Rodzaj::SqliteIntegrity,
        20 => Rodzaj::SqliteData,
        21 => Rodzaj::SqliteInterface,
        22 => Rodzaj::SqliteOperational,
        23 | 24 => Rodzaj::SqliteDatabase,
        25 => Rodzaj::SqliteInterface,
        26 => Rodzaj::SqliteDatabase,
        _ => Rodzaj::SqliteDatabase,
    }
}

fn sqlite_rodzaj(rodzaj: Rodzaj) -> bool {
    matches!(
        rodzaj,
        Rodzaj::SqliteOperational
            | Rodzaj::SqliteZajety
            | Rodzaj::SqliteDatabase
            | Rodzaj::SqliteIntegrity
            | Rodzaj::SqliteData
            | Rodzaj::SqliteInternal
            | Rodzaj::SqliteInterface
            | Rodzaj::SqliteProgramming
            | Rodzaj::SqliteNotSupported
            | Rodzaj::SqliteMemory
    )
}

fn atrybut(obiekt: &Value, metoda: &str) -> Blad {
    Blad::komunikat(
        Rodzaj::BrakAtrybutu,
        format!("'{}' object has no attribute '{metoda}'", typ_pythona(obiekt)),
    )
}

fn brak_klucza(klucz: &str) -> Blad {
    Blad::komunikat(Rodzaj::BrakKlucza, klucz)
}

fn zly_typ(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::ZlyTyp, tekst.into())
}

fn zla_wartosc(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, tekst)
}

fn jako_map<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, Blad> {
    v.as_object().ok_or_else(|| atrybut(v, metoda))
}

fn jako_lista(v: &Value) -> Result<&Vec<Value>, Blad> {
    v.as_array()
        .ok_or_else(|| zly_typ(format!("'{}' object is not iterable", typ_pythona(v))))
}

fn wymagany<'a>(m: &'a Map<String, Value>, klucz: &str) -> Result<&'a Value, Blad> {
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

fn porownaj_wartosci(a: &Value, b: &Value) -> Result<Ordering, Blad> {
    if let (Some(x), Some(y)) = (liczba_f64(a), liczba_f64(b)) {
        return Ok(x.partial_cmp(&y).unwrap_or(Ordering::Equal));
    }
    if let (Some(x), Some(y)) = (bajty_z_wartosci(a), bajty_z_wartosci(b)) {
        return Ok(x.cmp(&y));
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

fn sortuj_wg_klucza<T>(elementy: &mut [(Value, T)]) -> Result<(), Blad> {
    for i in 1..elementy.len() {
        let mut j = i;
        while j > 0 && porownaj_wartosci(&elementy[j - 1].0, &elementy[j].0)? == Ordering::Greater {
            elementy.swap(j - 1, j);
            j -= 1;
        }
    }
    Ok(())
}

fn float_pythona(v: &Value) -> Result<f64, Blad> {
    if let Some(b) = bajty_z_wartosci(v) {
        let tekst = std::str::from_utf8(&b).map_err(|_| zla_wartosc("could not convert bytes to float"))?;
        return float_pythona(&Value::String(tekst.to_owned()));
    }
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

fn wartosc_sql(v: &Value) -> Result<SqlValue, Blad> {
    if let Some(b) = bajty_z_wartosci(v) {
        return Ok(SqlValue::Blob(b));
    }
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

fn tekst_utf8(bajty: &[u8], kolumna: &str) -> Result<String, Blad> {
    std::str::from_utf8(bajty).map(str::to_owned).map_err(|_| {
        Blad::komunikat(
            Rodzaj::SqliteOperational,
            format!(
                "Could not decode to UTF-8 column '{kolumna}' with text '{}'",
                String::from_utf8_lossy(bajty)
            ),
        )
    })
}

fn wartosc_tekst(v: ValueRef<'_>, kolumna: &str) -> Result<String, Blad> {
    match v {
        ValueRef::Null => Ok(String::new()),
        ValueRef::Integer(i) => Ok(i.to_string()),
        ValueRef::Real(f) => Ok(tekst_pythona(&Value::Number(
            Number::from_f64(f).unwrap_or_else(|| Number::from(0)),
        ))),
        ValueRef::Text(b) | ValueRef::Blob(b) => tekst_utf8(b, kolumna),
    }
}

fn wartosc_ref(v: ValueRef<'_>, kolumna: &str) -> Result<Value, Blad> {
    Ok(match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Number(i.into()),
        ValueRef::Real(f) => Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(b) => Value::String(tekst_utf8(b, kolumna)?),
        ValueRef::Blob(b) => wartosc_bajtow(b),
    })
}

/// Ponawia operacje SQLite, gdy baza jest chwilowo zablokowana, najwyżej 2 s (jak timeout=2 w Pythonie).
/// Każde czekanie jest przerywalne: `przerwanie` wołane co 10 ms i jego błąd kończy czekanie (Ctrl+C w Pythonie).
fn sql_z_ponowieniem<T>(
    mut operacja: impl FnMut() -> Result<T, Blad>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<T, Blad> {
    let poczatek = Instant::now();
    let limit = Duration::from_secs(2);
    loop {
        match operacja() {
            Ok(v) => return Ok(v),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::SqliteZajety,
                ..
            }) if poczatek.elapsed() < limit => {
                przerwanie().map_err(Blad::bez_sciezki)?;
                let pozostalo = limit.saturating_sub(poczatek.elapsed());
                thread::sleep(Duration::from_millis(10).min(pozostalo));
                przerwanie().map_err(Blad::bez_sciezki)?;
            }
            Err(e) => return Err(e),
        }
    }
}

fn otworz_ro(path: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Connection, Blad> {
    sql_z_ponowieniem(
        || sqlite::otworz_ro(path, Duration::ZERO).map_err(Blad::from),
        przerwanie,
    )
}

fn sql_nazwy(
    conn: &Connection,
    sql: &str,
    kolumna: usize,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<HashSet<String>, Blad> {
    sql_z_ponowieniem(
        || {
            let mut stmt = conn.prepare(sql)?;
            let mut rows = stmt.query([])?;
            let mut wynik = HashSet::new();
            while let Some(row) = rows.next()? {
                wynik.insert(wartosc_tekst(row.get_ref(kolumna)?, "name")?);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

fn sql_kolumny(
    conn: &Connection,
    tabela: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<HashSet<String>, Blad> {
    sql_nazwy(conn, &format!("PRAGMA table_info({tabela})"), 1, przerwanie)
}

fn sql_tabele(conn: &Connection, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<HashSet<String>, Blad> {
    sql_nazwy(conn, "SELECT name FROM sqlite_master WHERE type='table'", 0, przerwanie)
}

fn sql_zapytanie(
    conn: &Connection,
    sql: &str,
    parametry: &[SqlValue],
    kolumny: &[String],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Map<String, Value>>, Blad> {
    sql_z_ponowieniem(
        || {
            let mut stmt = conn.prepare(sql)?;
            let mut rows = stmt.query(rusqlite::params_from_iter(parametry.iter()))?;
            let mut wynik = Vec::new();
            while let Some(row) = rows.next()? {
                wynik.push(wiersz_do_map(row, kolumny)?);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

fn wiersz_do_map(row: &rusqlite::Row<'_>, kolumny: &[String]) -> Result<Map<String, Value>, Blad> {
    let mut mapa = Map::new();
    for (i, kol) in kolumny.iter().enumerate() {
        let v = row.get_ref(i)?;
        mapa.insert(kol.clone(), wartosc_ref(v, kol)?);
    }
    Ok(mapa)
}

fn parametry_sql(v: &Value) -> Result<(Vec<SqlValue>, Option<Vec<(String, SqlValue)>>), Blad> {
    match v {
        Value::Array(lista) => Ok((
            lista.iter().map(wartosc_sql).collect::<Result<Vec<_>, _>>()?,
            None,
        )),
        Value::Object(mapa) => {
            let pary = mapa
                .iter()
                .map(|(k, v)| {
                    let klucz = if k.starts_with(':') || k.starts_with('@') || k.starts_with('$') {
                        k.clone()
                    } else {
                        format!(":{k}")
                    };
                    Ok((klucz, wartosc_sql(v)?))
                })
                .collect::<Result<Vec<_>, Blad>>()?;
            Ok((Vec::new(), Some(pary)))
        }
        _ => Err(zly_typ("parameters are of unsupported type")),
    }
}

/// Połączenie SQLite tylko do odczytu (dla `_connect_ro` w wtyczce).
pub struct PolaczenieRo {
    conn: Mutex<Option<Connection>>,
}

impl fmt::Debug for PolaczenieRo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PolaczenieRo")
    }
}

impl PolaczenieRo {
    /// Otwiera bazę tylko do odczytu; brak pliku to `None`.
    pub fn otworz(
        path: &Path,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<Self>, Blad> {
        let p = system::pathlib(path.as_os_str());
        if !istnieje(&p) {
            return Ok(None);
        }
        let conn = sql_z_ponowieniem(
            || sqlite::otworz_ro(&p, Duration::ZERO).map_err(Blad::from),
            przerwanie,
        )?;
        Ok(Some(Self {
            conn: Mutex::new(Some(conn)),
        }))
    }

    /// Wykonuje zapytanie z parametrami (lista pozycyjnych albo słownik nazwanych) i zwraca wiersze.
    pub fn zapytanie(
        &self,
        sql: &str,
        parametry: &Value,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Vec<Map<String, Value>>, Blad> {
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let Some(conn) = guard.as_mut() else {
            return Err(Blad::komunikat(
                Rodzaj::SqliteProgramming,
                "Cannot operate on a closed database.",
            ));
        };
        let (pozycyjne, nazwane) = parametry_sql(parametry)?;
        sql_z_ponowieniem(
            || {
                let mut stmt = conn.prepare(sql)?;
                let kolumny: Vec<String> = stmt.column_names().into_iter().map(str::to_owned).collect();
                let mut wynik = Vec::new();
                match &nazwane {
                    Some(pary) => {
                        let refs: Vec<(&str, &dyn ToSql)> =
                            pary.iter().map(|(k, v)| (k.as_str(), v as &dyn ToSql)).collect();
                        let mut rows = stmt.query(refs.as_slice())?;
                        while let Some(row) = rows.next()? {
                            wynik.push(wiersz_do_map(row, &kolumny)?);
                        }
                    }
                    None => {
                        let mut rows = stmt.query(rusqlite::params_from_iter(pozycyjne.iter()))?;
                        while let Some(row) = rows.next()? {
                            wynik.push(wiersz_do_map(row, &kolumny)?);
                        }
                    }
                }
                Ok(wynik)
            },
            przerwanie,
        )
    }

    /// Zamyka połączenie (kolejne wywołanie nic nie robi).
    pub fn zamknij(&self) {
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let _ = guard.take();
    }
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

fn wzgledna(p: &Path, przodek: &Path) -> Result<PathBuf, Blad> {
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

/// `p.relative_to(root)` jako warunek: czy `p` leży leksykalnie pod `root`.
pub fn within(p: &Path, root: &Path) -> bool {
    wzgledna(p, root).is_ok()
}

fn rozwiaz(p: &Path) -> Result<PathBuf, Blad> {
    let n = system::pathlib(p.as_os_str());
    system::realpath(n.as_os_str())
        .map(|r| system::pathlib(r.as_os_str()))
        .map_err(|e| Blad::systemu(e, &n))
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
pub fn with_suffix(p: &Path, sufiks: &str) -> Result<PathBuf, Blad> {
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
    } else {
        let dl = stary.chars().count();
        let znaki: Vec<char> = name.chars().collect();
        let mut s: String = znaki[..znaki.len() - dl].iter().collect();
        s.push_str(sufiks);
        s
    };
    Ok(zlacz(&rodzic_pathlib(&p), &nowa))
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
    zlacz(&rodzic_pathlib(&rodzic_pathlib(lib_root)), "jarvo-js")
}

/// `LIB_ROOT.parent.parent / "huashu-art-motion" / "scripts" / "engine"`.
pub fn huashu_root(lib_root: &Path) -> PathBuf {
    zlacz_wiele(
        &rodzic_pathlib(&rodzic_pathlib(lib_root)),
        &["huashu-art-motion", "scripts", "engine"],
    )
}

/// `LIB_ROOT.parent.parent / "silnikjava"`.
pub fn silnikjava_root(lib_root: &Path) -> PathBuf {
    zlacz(&rodzic_pathlib(&rodzic_pathlib(lib_root)), "silnikjava")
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
pub fn tu_wtyczki(plik_wtyczki: &Path) -> Result<PathBuf, Blad> {
    let p = system::pathlib(plik_wtyczki.as_os_str());
    let r = system::realpath(p.as_os_str()).map_err(|e| Blad::systemu(e, &p))?;
    Ok(rodzic_pathlib(&system::pathlib(r.as_os_str())))
}

/// `KROJE_ROOT`: `dist/fonts/kroje` albo `../web/fonts/kroje` obok wtyczki, gdy mają `kroje.css`.
pub fn kroje_root(plik_wtyczki: &Path) -> Result<PathBuf, Blad> {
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

/// `Roots.allowed()`: katalogi podglądu floty i kanbana (rozwiązane dowiązania, strict=False).
pub fn allowed(jarvo_dir: &Path) -> Result<Vec<PathBuf>, Blad> {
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

/// `_payload(raw)`: słownik JSON z wartości SQLite albo opakowanie `{"value": ...}` / `{"text": ...}`.
pub fn payload(raw: &Value) -> Value {
    if let Some(b) = bajty_z_wartosci(raw) {
        if b.is_empty() {
            return Value::Object(Map::new());
        }
        let Ok(tekst) = std::str::from_utf8(&b) else {
            return serde_json::json!({"text": repr_bajtow(&b)});
        };
        return match serde_json::from_str::<Value>(tekst) {
            Ok(v) if v.is_object() => v,
            Ok(v) => serde_json::json!({"value": v}),
            Err(_) => serde_json::json!({"text": repr_bajtow(&b)}),
        };
    }
    if raw.is_object() {
        return raw.clone();
    }
    let val = if !prawdziwa_hq(raw) {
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

/// `_clip(text, n)`: tekst bez białych znaków na brzegach, przycięty do n znaków z wielokropkiem.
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

/// `load_fleet(path)`: agenci z fleet.json z niepustym `name`; brak pliku albo zły JSON = [].
pub fn load_fleet(path: &Path) -> Result<Vec<Value>, Blad> {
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
        if m.get("name").is_some_and(prawdziwa_hq) {
            wynik.push(a.clone());
        }
    }
    Ok(wynik)
}

/// `tool_label(name, args)`: czytelny opis wywołania narzędzia.
pub fn tool_label(name: &str, args: &Value) -> Result<Value, Blad> {
    let args = if args.is_object() { args.clone() } else { payload(args) };
    let mapa_args = args.as_object().ok_or_else(|| atrybut(&args, "get"))?;
    let znany = NARZEDZIA.iter().find(|(k, ..)| *k == name);
    let (mut icon, mut verb, mut verb_en) = match znany {
        Some((_, i, pl, en)) => ((*i).to_owned(), (*pl).to_owned(), (*en).to_owned()),
        None => {
            let domyslny = name.replace('_', " ");
            ("tool".to_owned(), domyslny.clone(), domyslny)
        }
    };
    if znany.is_none() && name.starts_with("kanban_") {
        icon = "card".to_owned();
        verb = format!("kanban: {}", name[7..].replace('_', " "));
        verb_en = verb.clone();
    }
    if znany.is_none() && name.starts_with("browser_") {
        icon = "browser".to_owned();
    }
    let mut detail = String::new();
    if name == "browser_exec"
        && let Some(Value::String(code)) = mapa_args.get("code")
    {
        let stripped = system::py_strip(code);
        let first = if !stripped.is_empty() {
            let lstripped = code.trim_start_matches(system::py_isspace);
            let pierwsza = linie_pythona(lstripped).first().copied().unwrap_or("");
            system::py_strip(pierwsza).to_owned()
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

/// `tool_label(name, args)` z argumentami Pythona jako wartości JSON.
pub fn tool_label_z(name: &Value, args: &Value) -> Result<Value, Blad> {
    let nazwa = if prawdziwa_hq(name) {
        match name {
            Value::String(s) => s.clone(),
            inne => return Err(atrybut(inne, "replace")),
        }
    } else {
        "?".to_owned()
    };
    tool_label(&nazwa, args)
}

fn nazwa_narzedzia(v: Option<&Value>) -> Result<String, Blad> {
    match v {
        Some(x) if prawdziwa_hq(x) => match x {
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

/// `activity_from_messages(messages, limit)`: oś zdarzeń „co agent robi”.
pub fn activity_from_messages(messages: &[Value], limit: i64) -> Result<Vec<Value>, Blad> {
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
            if prawdziwa_hq(&calls_val) {
                let calls = match &calls_val {
                    Value::Array(a) => a,
                    inne => return Err(zly_typ(format!("'{}' object is not iterable", typ_pythona(inne)))),
                };
                for c_val in calls {
                    let c = jako_map(c_val, "get")?;
                    let fn_val = c.get("function").cloned().unwrap_or(Value::Null);
                    let fn_map = if prawdziwa_hq(&fn_val) {
                        Some(jako_map(&fn_val, "get")?)
                    } else {
                        None
                    };
                    let fn_name = fn_map.and_then(|f| f.get("name")).filter(|v| prawdziwa_hq(v));
                    let c_name = c.get("name").filter(|v| prawdziwa_hq(v));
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
                    if let Some(id) = c.get("id").filter(|v| prawdziwa_hq(v)) {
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
                .filter(|v| prawdziwa_hq(v))
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            let pozycja = pending.iter().find(|(k, _)| wartosci_rowne(k, &klucz)).map(|(_, i)| *i);
            let raw_content = m.get("content").cloned().unwrap_or(Value::Null);
            let content = match &raw_content {
                Value::String(s) => s.clone(),
                inne if bajty_z_wartosci(inne).is_some() => {
                    return Err(zly_typ("Object of type bytes is not JSON serializable"));
                }
                inne => dumps(inne, true, false, None),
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

fn last_event_ref<'a>(events: &'a [Value], task_id: &Value, kind: &str) -> Result<Option<&'a Value>, Blad> {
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

fn wartosc_lub_zero(v: Option<&Value>) -> Value {
    match v {
        Some(x) if prawdziwa_hq(x) => x.clone(),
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

/// `decisions(board)`: zablokowane karty czekające na właściciela i karty porzucone po błędach, od najstarszej.
pub fn decisions(board: &Value) -> Result<Vec<Value>, Blad> {
    let b = jako_map(board, "get")?;
    let pusta = Value::Array(Vec::new());
    let tasks = jako_lista(b.get("tasks").unwrap_or(&pusta))?;
    let events = jako_lista(b.get("events").unwrap_or(&pusta))?;
    let mut decyzje: Vec<(Value, Value)> = Vec::new();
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
                    porownaj_wartosci(
                        &wartosc_lub_zero(gm.get("created_at")),
                        &wartosc_lub_zero(bm.get("created_at")),
                    )? != Ordering::Less
                }
            };
            if warunek {
                let puste = Map::new();
                let gp = match gm.get("payload") {
                    Some(v) => jako_map(v, "get")?,
                    None => &puste,
                };
                let err_str = gp
                    .get("error")
                    .filter(|v| prawdziwa_hq(v))
                    .map(str_python)
                    .unwrap_or_default();
                let err_trim = system::py_strip(&err_str);
                let linie = linie_pythona(err_trim);
                let ostatnia = linie.last().copied().unwrap_or("");
                let reason: String = ostatnia.chars().take(300).collect();
                let since = gm
                    .get("created_at")
                    .filter(|v| prawdziwa_hq(v))
                    .cloned()
                    .or_else(|| t.get("created_at").cloned())
                    .unwrap_or(Value::Null);
                let mut d = Map::new();
                d.insert("task_id".to_owned(), id.clone());
                d.insert("title".to_owned(), t.get("title").cloned().unwrap_or(Value::Null));
                d.insert("assignee".to_owned(), t.get("assignee").cloned().unwrap_or(Value::Null));
                d.insert("kind".to_owned(), Value::String("failed".to_owned()));
                d.insert(
                    "failures".to_owned(),
                    gp.get("failures").cloned().unwrap_or(Value::Null),
                );
                d.insert("reason".to_owned(), Value::String(reason));
                d.insert("since".to_owned(), since.clone());
                decyzje.push((wartosc_lub_zero(Some(&since)), Value::Object(d)));
                continue;
            }
        }
        if w_trojkacie(t.get("block_kind")) {
            let puste = Map::new();
            let (ev, p) = match blk {
                Some(b_val) if prawdziwa_hq(b_val) => {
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
                .filter(|v| prawdziwa_hq(v))
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            let since = ev
                .get("created_at")
                .filter(|v| prawdziwa_hq(v))
                .cloned()
                .or_else(|| t.get("created_at").cloned())
                .unwrap_or(Value::Null);
            let mut d = Map::new();
            d.insert("task_id".to_owned(), id);
            d.insert("title".to_owned(), t.get("title").cloned().unwrap_or(Value::Null));
            d.insert("assignee".to_owned(), t.get("assignee").cloned().unwrap_or(Value::Null));
            d.insert("reason".to_owned(), reason);
            d.insert("since".to_owned(), since.clone());
            decyzje.push((wartosc_lub_zero(Some(&since)), Value::Object(d)));
        }
    }
    sortuj_wg_klucza(&mut decyzje)?;
    Ok(decyzje.into_iter().map(|(_, d)| d).collect())
}

/// `read_board(db_path, now, window_s)`: karty otwarte i zakończone w oknie, zdarzenia, profil i start runu.
pub fn read_board(
    db_path: &Path,
    now: f64,
    window_s: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let p = system::pathlib(db_path.as_os_str());
    if !istnieje(&p) {
        return Ok(serde_json::json!({"tasks": [], "events": [], "ok": false}));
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
    let sql_tasks = format!(
        "SELECT {} FROM tasks WHERE status IN ({}) OR COALESCE(completed_at, created_at) >= ?",
        kolumny.join(", "),
        vec!["?"; OPEN.len()].join(",")
    );
    let mut parametry: Vec<SqlValue> = OPEN.iter().map(|s| SqlValue::Text((*s).to_owned())).collect();
    parametry.push(SqlValue::Integer(since));
    let mut zadania = sql_zapytanie(&conn, &sql_tasks, &parametry, &kolumny, przerwanie)?;
    let run_ids: Vec<Value> = zadania
        .iter()
        .filter_map(|t| t.get("current_run_id").filter(|v| prawdziwa_hq(v)).cloned())
        .collect();
    let mut uruchomienia: Vec<(Value, Map<String, Value>)> = Vec::new();
    if !run_ids.is_empty() && sql_tabele(&conn, przerwanie)?.contains("task_runs") {
        let sql_runs = format!(
            "SELECT id, profile, started_at FROM task_runs WHERE id IN ({})",
            vec!["?"; run_ids.len()].join(",")
        );
        let params: Vec<SqlValue> = run_ids.iter().map(wartosc_sql).collect::<Result<Vec<_>, _>>()?;
        let kol_runs = ["id".to_owned(), "profile".to_owned(), "started_at".to_owned()];
        for row in sql_zapytanie(&conn, &sql_runs, &params, &kol_runs, przerwanie)? {
            let id = row.get("id").cloned().unwrap_or(Value::Null);
            if let Some(pos) = uruchomienia.iter().position(|(k, _)| wartosci_rowne(k, &id)) {
                uruchomienia[pos].1 = row;
            } else {
                uruchomienia.push((id, row));
            }
        }
    }
    for t in &mut zadania {
        let run = t.get("current_run_id").and_then(|k| {
            uruchomienia
                .iter()
                .find(|(id, _)| wartosci_rowne(id, k))
                .map(|(_, r)| r)
        });
        let worker = run
            .and_then(|r| r.get("profile"))
            .filter(|v| prawdziwa_hq(v))
            .cloned()
            .unwrap_or(Value::Null);
        t.insert("worker".to_owned(), worker);
        let started = run.and_then(|r| r.get("started_at")).cloned().unwrap_or(Value::Null);
        t.insert("run_started_at".to_owned(), started);
    }
    let kol_ev = [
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
        &kol_ev,
        przerwanie,
    )?;
    let blocked: Vec<Value> = zadania
        .iter()
        .filter(|t| matches!(t.get("status"), Some(Value::String(s)) if s == "blocked"))
        .map(|t| t.get("id").cloned().ok_or_else(|| brak_klucza("id")))
        .collect::<Result<Vec<_>, _>>()?;
    if !blocked.is_empty() {
        let seen: Vec<Value> = zdarzenia
            .iter()
            .filter(|e| matches!(e.get("kind"), Some(Value::String(s)) if s == "blocked"))
            .map(|e| e.get("task_id").cloned().ok_or_else(|| brak_klucza("task_id")))
            .collect::<Result<Vec<_>, _>>()?;
        let missing: Vec<Value> = blocked
            .into_iter()
            .filter(|b| !seen.iter().any(|s| wartosci_rowne(s, b)))
            .collect();
        if !missing.is_empty() {
            let sql = format!(
                "SELECT id, task_id, kind, payload, created_at FROM task_events \
                 WHERE kind = 'blocked' AND task_id IN ({})",
                vec!["?"; missing.len()].join(",")
            );
            let params: Vec<SqlValue> = missing.iter().map(wartosc_sql).collect::<Result<Vec<_>, _>>()?;
            let kol_b = [
                "id".to_owned(),
                "task_id".to_owned(),
                "kind".to_owned(),
                "payload".to_owned(),
                "created_at".to_owned(),
            ];
            let mut latest: Vec<(Value, Map<String, Value>)> = Vec::new();
            for row in sql_zapytanie(&conn, &sql, &params, &kol_b, przerwanie)? {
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

fn porownaj_krotke(nowy: &Map<String, Value>, stary: &Map<String, Value>) -> Result<Ordering, Blad> {
    let nc = wymagany(nowy, "created_at")?;
    let sc = wymagany(stary, "created_at")?;
    let ord = porownaj_wartosci(nc, sc)?;
    if ord != Ordering::Equal {
        return Ok(ord);
    }
    porownaj_wartosci(wymagany(nowy, "id")?, wymagany(stary, "id")?)
}

/// `read_session_messages(state_db, session_id, since, limit)`: ostatnie wiadomości sesji pracownika.
pub fn read_session_messages(
    state_db: &Path,
    session_id: Option<&str>,
    since: Option<f64>,
    limit: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Option<String>, Vec<Value>), Blad> {
    let p = system::pathlib(state_db.as_os_str());
    if !istnieje(&p) {
        return Ok((None, Vec::new()));
    }
    let conn = otworz_ro(&p, przerwanie)?;
    let mut sid: Option<String> = session_id.map(str::to_owned);
    let wynik = (|| -> Result<(Option<String>, Vec<Value>), Blad> {
        let tabele = sql_tabele(&conn, przerwanie)?;
        if !tabele.contains("messages") {
            return Ok((None, Vec::new()));
        }
        let pusty = sid.as_deref().is_none_or(str::is_empty);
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
        if sid.as_deref().is_none_or(str::is_empty) {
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
        Err(Blad::Komunikat { rodzaj, .. }) if sqlite_rodzaj(rodzaj) => Ok((sid, Vec::new())),
        Err(e) => Err(e),
    }
}

fn sufiks_maly(p: &Path) -> String {
    suffix_pythona(p).to_lowercase()
}

/// `safe_upload_name(raw)`: bezpieczna nazwa pliku w inbox (NFC, bez katalogów, z „_” przed nazwą urządzenia).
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

/// `safe_upload_name(raw)` dla wartości Pythona jako JSON.
pub fn safe_upload_name_z(raw: &Value) -> String {
    let s = if prawdziwa_hq(raw) {
        str_python(raw)
    } else {
        String::new()
    };
    safe_upload_name(&s)
}

/// `upload_target(inbox, raw_name, dzien)`: wolna ścieżka w inbox/<dzień>/ (plik.png, plik-2.png…).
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

/// `upload_target` z nazwą jako wartością JSON.
pub fn upload_target_z(inbox: &Path, raw_name: &Value, dzien: &str) -> PathBuf {
    upload_target(inbox, &safe_upload_name_z(raw_name), dzien)
}

/// `file_entry(p, base)`: wpis pliku (załącznik, plik w rozmowie).
pub fn file_entry(p: &Path, base: Option<&Path>) -> Result<Value, Blad> {
    let pn = system::pathlib(p.as_os_str());
    let meta = fs::metadata(&pn).map_err(|e| Blad::systemu(e, &pn))?;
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

/// `lib_file(rel, ...)`: plik biblioteki spod node_modules narzędzi, modułów Wideografa, krojów, huashu, silnikjava.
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

/// `compose_message(text, attachments)`: wiadomość do agenta z listą załączników.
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

/// `compose_message` z argumentami Pythona jako wartości JSON.
pub fn compose_message_z(text: &Value, attachments: &[Value]) -> Result<String, Blad> {
    let tekst = if prawdziwa_hq(text) {
        match text {
            Value::String(s) => s.clone(),
            inne => return Err(atrybut(inne, "strip")),
        }
    } else {
        String::new()
    };
    let mut lista = Vec::with_capacity(attachments.len());
    for a in attachments {
        match a {
            Value::String(s) => lista.push(s.clone()),
            inne => {
                return Err(zly_typ(format!(
                    "can only concatenate str (not \"{}\") to str",
                    typ_pythona(inne)
                )));
            }
        }
    }
    Ok(compose_message(&tekst, &lista))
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

/// `links_load(path)`: słownik linków podglądu; brak pliku albo zły JSON = {}.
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

/// `link_for(path, root, now, ttl)`: token linku podglądu, zapis pod blokadą i atomową podmianą.
pub fn link_for(
    path: &Path,
    root: &Path,
    now: f64,
    ttl: f64,
    token: &mut dyn FnMut() -> Result<String, Blad>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, Blad> {
    let p = system::pathlib(path.as_os_str());
    let zamek = with_suffix(&p, ".lock")?;
    let _blokada = przenosne::Zamek::new(&zamek, true).zajmij(przerwanie)?;
    let zaladowane = links_load(&p);
    let mapa = jako_map(&zaladowane, "get")?;
    let mut data = Map::new();
    for (tok, v) in mapa.iter() {
        let Some(vm) = v.as_object() else {
            continue;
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
        let vm = v.as_object().expect("wpis linku to słownik");
        if matches!(vm.get("root"), Some(Value::String(s)) if *s == root_posix) {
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
        let mut pary: Vec<(Value, String, Value)> = Vec::new();
        for (k, v) in data.into_iter() {
            let vm = v.as_object().ok_or_else(|| zly_typ("wpis linku to nie słownik"))?;
            let exp_val = wymagany(vm, "exp")?;
            pary.push((exp_val.clone(), k, v));
        }
        let mut do_sortowania: Vec<(Value, (String, Value))> = pary.into_iter().map(|(e, k, v)| (e, (k, v))).collect();
        sortuj_wg_klucza(&mut do_sortowania)?;
        let start = do_sortowania.len() - LINKS_MAX;
        let mut nowa = Map::new();
        for (_, (k, v)) in do_sortowania.into_iter().skip(start) {
            nowa.insert(k, v);
        }
        data = nowa;
    }
    let tekst = dumps(&Value::Object(data), true, false, None);
    let tmp = with_suffix(&p, ".tmp")?;
    let mut plik = fs::File::create(&tmp).map_err(|e| Blad::systemu(e, &tmp))?;
    plik.write_all(tekst.as_bytes())
        .map_err(|e| Blad::systemu(e, &tmp))?;
    drop(plik);
    let mut proba = 0;
    loop {
        match przenosne::zamien(&tmp, &p) {
            Ok(()) => return Ok(nowy),
            Err(e)
                if cfg!(windows)
                    && (e.kind() == io::ErrorKind::PermissionDenied
                        || matches!(e.raw_os_error(), Some(5 | 32)))
                    && proba + 1 < 40 =>
            {
                proba += 1;
                crate::fundament::sen_z_przerwaniem(0.05, przerwanie)?;
            }
            Err(e) => return Err(Blad::systemu2(e, &tmp, &p)),
        }
    }
}

/// `link_root(path, token, now)`: katalog strony z ważnego linku podglądu.
pub fn link_root(path: &Path, token: Option<&str>, now: f64) -> Result<Option<PathBuf>, Blad> {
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

/// `site_file(root, rel, roots)`: plik strony pod `root` dla ścieżki z adresu.
pub fn site_file(
    root: &Path,
    rel: &str,
    na_dysk: &mut dyn FnMut(&str) -> Result<PathBuf, Blad>,
    allowed: &mut dyn FnMut() -> Result<Vec<PathBuf>, Blad>,
    poufny: &mut dyn FnMut(&str) -> Result<bool, Blad>,
) -> Result<Option<PathBuf>, Blad> {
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

/// `safe_path(raw, roots)`: ścieżka pliku do podglądu tylko wewnątrz dozwolonych katalogów.
pub fn safe_path(
    raw: &str,
    na_dysk: &mut dyn FnMut(&str) -> Result<PathBuf, Blad>,
    allowed: &mut dyn FnMut() -> Result<Vec<PathBuf>, Blad>,
    poufny: &mut dyn FnMut(&str) -> Result<bool, Blad>,
) -> Result<Option<PathBuf>, Blad> {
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
    guess_type: &mut dyn FnMut(&str) -> Result<Option<String>, Blad>,
) -> Result<String, Blad> {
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

/// Wynik `polecenie_folderu`: napis linii poleceń Windows albo lista argumentów.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Polecenie {
    Tekst(String),
    Lista(Vec<String>),
}

/// `polecenie_folderu(plik, system, env, which)`: „Pokaż w folderze” natywnie.
pub fn polecenie_folderu(
    s: &str,
    system_name: &str,
    env_get: &mut dyn FnMut(&str) -> Result<Option<String>, Blad>,
    which: &mut dyn FnMut(&str) -> Result<Option<String>, Blad>,
) -> Result<Option<Polecenie>, Blad> {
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
        let explorer = format!("{}\\explorer.exe", root.trim_end_matches(['\\', '/']));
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
    use std::fs;

    use rusqlite::{Connection, params};
    use serde_json::json;

    use super::*;
    use crate::testowe::Katalog;

    const NOW: f64 = 1_800_000_000.0;

    fn kanban(t: &Katalog) -> PathBuf {
        let db = t.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, assignee TEXT, status TEXT, created_at INTEGER,
              completed_at INTEGER, current_run_id INTEGER, block_kind TEXT, result BLOB);
             CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, started_at INTEGER);
             CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, kind TEXT, payload BLOB,
              created_at INTEGER);",
        )
        .unwrap();
        let n = NOW as i64;
        conn.execute(
            "INSERT INTO tasks VALUES ('t_a1', 'Research', 'jarvo-sherlock', 'running', ?, NULL, 1, NULL, ?)",
            params![n - 3600, vec![0u8, 255]],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES ('t_a3', 'Grafiki', 'jarvo-studio', 'blocked', ?, NULL, NULL, 'needs_input', NULL)",
            params![n - 3600],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (1, 't_a1', 'jarvo-sherlock', ?)",
            params![n - 600],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (task_id, kind, payload, created_at) VALUES (?,?,?,?)",
            params![
                "t_a3",
                "blocked",
                "{\"kind\":\"needs_input\",\"reason\":\"Która data?\"}"
                    .as_bytes()
                    .to_vec(),
                n - 900
            ],
        )
        .unwrap();
        db
    }

    fn state_db(t: &Katalog) -> PathBuf {
        let db = t.sciezka().join("state.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, started_at REAL);
             CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT, role TEXT, content BLOB,
              tool_calls TEXT, tool_call_id TEXT, tool_name TEXT, timestamp REAL, active INTEGER DEFAULT 1);",
        )
        .unwrap();
        conn.execute("INSERT INTO sessions VALUES ('s1', 'cli', ?)", params![NOW - 600.0])
            .unwrap();
        conn.execute(
            "INSERT INTO messages (session_id, role, content, timestamp) VALUES ('s1', 'user', ?, ?)",
            params![b"{\"tekst\":\"hej\"}".to_vec(), NOW - 600.0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (session_id, role, content, timestamp, active) VALUES ('s1', 'assistant', 'stare', ?, 0)",
            params![NOW - 700.0],
        )
        .unwrap();
        db
    }

    #[test]
    fn read_board_z_blobem_i_kolejnoscia() {
        let t = Katalog::nowy();
        let db = kanban(&t);
        let mut bez = || Ok(());
        let board = read_board(&db, NOW, 7 * 86400, &mut bez).unwrap();
        let zadania = board["tasks"].as_array().unwrap();
        let pierwsze = zadania.iter().find(|z| z["id"] == "t_a1").unwrap();
        assert_eq!(pierwsze["worker"], "jarvo-sherlock");
        assert_eq!(pierwsze["run_started_at"], json!(NOW as i64 - 600));
        assert_eq!(bajty_z_wartosci(&pierwsze["result"]), Some(vec![0, 255]));
        let zdarzenie = &board["events"][0];
        assert_eq!(zdarzenie["payload"]["reason"], "Która data?");
        let klucze: Vec<&String> = board.as_object().unwrap().keys().collect();
        assert_eq!(klucze, ["tasks", "events", "ok"]);
        assert_eq!(
            read_board(&t.sciezka().join("brak.db"), NOW, 7 * 86400, &mut bez).unwrap(),
            json!({"tasks": [], "events": [], "ok": false})
        );
    }

    #[test]
    fn decisions_i_szukanie_sesji() {
        let t = Katalog::nowy();
        let db = kanban(&t);
        let mut bez = || Ok(());
        let decyzje = decisions(&read_board(&db, NOW, 7 * 86400, &mut bez).unwrap()).unwrap();
        assert_eq!(decyzje.len(), 1);
        assert_eq!(decyzje[0]["task_id"], "t_a3");
        assert_eq!(decyzje[0]["reason"], "Która data?");
        let stan = state_db(&t);
        let (sid, wiadomosci) = read_session_messages(&stan, Some("s1"), None, 120, &mut bez).unwrap();
        assert_eq!(sid.as_deref(), Some("s1"));
        assert_eq!(wiadomosci.len(), 1);
        assert_eq!(
            bajty_z_wartosci(&wiadomosci[0]["content"]),
            Some(b"{\"tekst\":\"hej\"}".to_vec())
        );
        let (sid, _) = read_session_messages(&stan, None, Some(NOW - 601.0), 120, &mut bez).unwrap();
        assert_eq!(sid.as_deref(), Some("s1"));
        let bez_tabeli = t.sciezka().join("pusta.db");
        let conn = Connection::open(&bez_tabeli).unwrap();
        conn.execute_batch("CREATE TABLE inne (id INTEGER)").unwrap();
        assert_eq!(
            read_session_messages(&bez_tabeli, Some("s1"), None, 10, &mut bez).unwrap(),
            (None, Vec::new())
        );
    }

    #[test]
    fn payload_i_activity_z_bajtami() {
        assert_eq!(payload(&wartosc_bajtow(b"{\"a\": 1}")), json!({"a": 1}));
        assert_eq!(payload(&wartosc_bajtow(b"[1, 2]")), json!({"value": [1, 2]}));
        assert_eq!(payload(&wartosc_bajtow(b"")), json!({}));
        assert_eq!(payload(&wartosc_bajtow(b"zle")), json!({"text": "b'zle'"}));
        assert_eq!(payload(&json!("nie-json")), json!({"text": "nie-json"}));
        let wiadomosci = vec![
            json!({"role": "assistant", "timestamp": 1, "content": "  hej  ", "tool_calls": [{"id": "c1",
                "function": {"name": "web_search", "arguments": {"query": "kawa"}}}]}),
            json!({"role": "tool", "tool_call_id": "c1", "content": "Error: timeout", "timestamp": 2}),
        ];
        let os = activity_from_messages(&wiadomosci, 40).unwrap();
        assert_eq!(os.len(), 2);
        assert_eq!(os[0]["kind"], "say");
        assert_eq!(os[1]["status"], "error");
        assert_eq!(os[1]["result"], "Error: timeout");
        assert_eq!(os[1]["verb"], "szuka");
        assert_eq!(os[1]["detail"], "kawa");
        assert_eq!(activity_from_messages(&wiadomosci, 0).unwrap().len(), 2);
        assert_eq!(activity_from_messages(&wiadomosci, 1).unwrap().len(), 1);
        assert_eq!(activity_from_messages(&wiadomosci, -1).unwrap().len(), 1);
    }

    #[test]
    fn przerwanie_czekania_na_baze() {
        let mut prob = 0;
        let wynik = sql_z_ponowieniem(
            || Err::<(), _>(Blad::komunikat(Rodzaj::SqliteZajety, "busy")),
            &mut || {
                prob += 1;
                Err(io::Error::other("ctrl-c"))
            },
        );
        assert!(matches!(wynik, Err(Blad::System { .. })));
        assert_eq!(prob, 1);
    }

    #[cfg(unix)]
    #[test]
    fn linki_podgladu_i_wygasanie() {
        let t = Katalog::nowy();
        let links = t.sciezka().join("state").join("preview-links.json");
        let site = t.sciezka().join("jarvo").join("missions").join("M").join("out");
        let mut licznik = 0;
        let mut token = || {
            licznik += 1;
            Ok(format!("t{licznik}"))
        };
        let mut bez = || Ok(());
        let t1 = link_for(&links, &site, NOW, LINK_TTL as f64, &mut token, &mut bez).unwrap();
        assert_eq!(t1, "t1");
        assert_eq!(
            link_for(&links, &site, NOW + 3600.0, LINK_TTL as f64, &mut token, &mut bez).unwrap(),
            t1
        );
        assert_eq!(link_root(&links, Some(&t1), NOW + 60.0).unwrap(), Some(site.clone()));
        assert_eq!(link_root(&links, Some(&t1), NOW + LINK_TTL as f64 + 1.0).unwrap(), None);
        let tekst = fs::read_to_string(&links).unwrap();
        assert!(tekst.starts_with("{\"t1\": {\"root\":"), "{tekst}");
    }

    #[cfg(unix)]
    #[test]
    fn linki_podgladu_prawa_wedlug_umask() {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(maska) = std::env::var("JARVO_HQ_CORE_UMASK") {
            let maska = u32::from_str_radix(&maska, 8).unwrap();
            // SAFETY: umask procesu potomnego ustawiamy przed zapisem pliku testowego.
            unsafe {
                libc::umask(maska as libc::mode_t);
            }
            let t = Katalog::nowy();
            let links = t.sciezka().join("state").join("preview-links.json");
            let site = t.sciezka().join("jarvo").join("missions").join("M").join("out");
            let mut token = || Ok("t".to_owned());
            let mut bez = || Ok(());
            link_for(&links, &site, NOW, LINK_TTL as f64, &mut token, &mut bez).unwrap();
            let tryb = fs::metadata(&links).unwrap().permissions().mode() & 0o777;
            assert_eq!(tryb, 0o666 & !maska, "umask {maska:o}");
            return;
        }
        let exe = std::env::current_exe().unwrap();
        for maska in ["077", "022"] {
            let wynik = std::process::Command::new(&exe)
                .arg("--exact")
                .arg("testy::linki_podgladu_prawa_wedlug_umask")
                .arg("--nocapture")
                .env("JARVO_HQ_CORE_UMASK", maska)
                .output()
                .unwrap();
            assert!(
                wynik.status.success(),
                "umask {maska}: {}{}",
                String::from_utf8_lossy(&wynik.stdout),
                String::from_utf8_lossy(&wynik.stderr)
            );
        }
    }

    #[test]
    fn safe_path_symlink_i_nazwa_uploadu() {
        let t = Katalog::nowy();
        let baza = t.sciezka();
        let jarvo = baza.join("jarvo");
        fs::create_dir_all(jarvo.join("workspaces")).unwrap();
        let plik = jarvo.join("workspaces").join("a.txt");
        fs::write(&plik, "x").unwrap();
        let sekret = baza.join("sekret.txt");
        fs::write(&sekret, "s").unwrap();
        let katalogi = allowed(&jarvo).unwrap();
        let mut na_dysk = |raw: &str| Ok(PathBuf::from(raw));
        let mut allowed_cb = || Ok(katalogi.clone());
        let mut poufny = |p: &str| Ok(p.ends_with(".env"));
        assert_eq!(
            safe_path(&plik.to_string_lossy(), &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(),
            Some(plik.canonicalize().unwrap())
        );
        assert_eq!(
            safe_path(&sekret.to_string_lossy(), &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(),
            None
        );
        let link = jarvo.join("workspaces").join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&sekret, &link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(&sekret, &link).unwrap();
        assert_eq!(
            safe_path(&link.to_string_lossy(), &mut na_dysk, &mut allowed_cb, &mut poufny).unwrap(),
            None
        );
        assert_eq!(safe_upload_name("Z\u{0307}o\u{0301}\u{0142}c\u{0301}.png"), "Żółć.png");
        assert_eq!(safe_upload_name("../../CON.json"), "_CON.json");
        assert_eq!(safe_upload_name(""), "plik");
        assert_eq!(safe_upload_name_z(&Value::Null), "plik");
    }

    #[test]
    fn lib_file_zakazy_i_polecenia() {
        let t = Katalog::nowy();
        let nm = t.sciezka().join("node_modules");
        fs::create_dir_all(nm.join("pkg")).unwrap();
        fs::write(nm.join("pkg").join("a.js"), "x").unwrap();
        let sekret = t.sciezka().join("sekret.txt");
        fs::write(&sekret, "s").unwrap();
        let lib = PathBuf::from("/nie-ma");
        let kroje = PathBuf::from("/nie-ma");
        assert_eq!(
            lib_file("pkg/a.js", &nm, &lib, &kroje, &lib, &lib, &lib),
            Some(nm.join("pkg").join("a.js").canonicalize().unwrap())
        );
        for zle in ["../sekret.txt", ".bin/x", "", "pkg/brak.js"] {
            assert_eq!(lib_file(zle, &nm, &lib, &kroje, &lib, &lib, &lib), None);
        }
        let mut win = |n: &str| Ok((n == "SystemRoot").then(|| "C:\\Windows".to_owned()));
        let mut which = |_: &str| Ok(None);
        assert_eq!(
            polecenie_folderu("D:/a/b.pdf", "win32", &mut win, &mut which).unwrap(),
            Some(Polecenie::Tekst(
                "\"C:\\Windows\\explorer.exe\" /select,\"D:\\a\\b.pdf\"".to_owned()
            ))
        );
        let mut darwin = |_: &str| Ok(None);
        assert_eq!(
            polecenie_folderu("a.pdf", "darwin", &mut darwin, &mut which).unwrap(),
            Some(Polecenie::Lista(vec![
                "/usr/bin/open".to_owned(),
                "-R".to_owned(),
                "a.pdf".to_owned()
            ]))
        );
        let mut display = |n: &str| Ok((n == "DISPLAY").then(|| ":0".to_owned()));
        let mut xdg = |_: &str| Ok(Some("/usr/bin/xdg-open".to_owned()));
        assert_eq!(
            polecenie_folderu("D:/a/b.pdf", "linux", &mut display, &mut xdg).unwrap(),
            Some(Polecenie::Lista(vec![
                "/usr/bin/xdg-open".to_owned(),
                rodzic_pathlib(Path::new("D:/a/b.pdf")).to_string_lossy().into_owned()
            ]))
        );
        assert_eq!(
            polecenie_folderu("D:/a\"b", "win32", &mut win, &mut which).unwrap(),
            None
        );
        let mut guess = |_: &str| Ok(Some("text/plain".to_owned()));
        assert_eq!(
            typ_pliku("app.js", &mut guess).unwrap(),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(typ_pliku("a.png", &mut guess).unwrap(), "image/png");
        assert_eq!(
            typ_pliku("a.nieznane", &mut guess).unwrap(),
            "text/plain; charset=utf-8"
        );
    }

    #[test]
    fn tool_label_pliki() {
        let b = tool_label("browser_exec", &json!({"code": "# Szukam ceny\nx()"})).unwrap();
        assert_eq!(b["icon"], "browser");
        assert_eq!(b["detail"], "Szukam ceny");
        assert_eq!(
            tool_label("kanban_foo_bar", &Value::Null).unwrap()["verb"],
            "kanban: foo bar"
        );
        assert_eq!(
            tool_label("web_search", &json!("nie-json")).unwrap()["detail"],
            "nie-json"
        );
        let blad = tool_label_z(&json!(5), &Value::Null).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat { tekst, .. } if tekst == "'int' object has no attribute 'replace'"
        ));
        let t = Katalog::nowy();
        let plik = t.sciezka().join("plik.txt");
        fs::write(&plik, "abc").unwrap();
        let wpis = file_entry(&plik, Some(t.sciezka())).unwrap();
        let klucze: Vec<&String> = wpis.as_object().unwrap().keys().collect();
        assert_eq!(klucze, ["path", "name", "rel", "size", "mtime", "kind"]);
        assert_eq!(wpis["kind"], "text");
    }

    #[test]
    fn polaczenie_ro_zapytanie_i_brak_pliku() {
        let t = Katalog::nowy();
        let mut bez = || Ok(());
        assert!(
            PolaczenieRo::otworz(&t.sciezka().join("brak.db"), &mut bez)
                .unwrap()
                .is_none()
        );
        let db = t.sciezka().join("dane.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE t (id TEXT, n INTEGER, b BLOB);
             INSERT INTO t VALUES ('a', 7, x'00ff');",
        )
        .unwrap();
        drop(conn);
        let pol = PolaczenieRo::otworz(&db, &mut bez).unwrap().unwrap();
        let wiersze = pol
            .zapytanie("SELECT id, n, b FROM t WHERE id = ?", &json!(["a"]), &mut bez)
            .unwrap();
        assert_eq!(wiersze.len(), 1);
        assert_eq!(wiersze[0]["id"], "a");
        assert_eq!(wiersze[0]["n"], 7);
        assert_eq!(bajty_z_wartosci(&wiersze[0]["b"]), Some(vec![0, 255]));
        let nazwane = pol
            .zapytanie("SELECT n FROM t WHERE id = :id", &json!({"id": "a"}), &mut bez)
            .unwrap();
        assert_eq!(nazwane[0]["n"], 7);
        let blad = pol
            .zapytanie("INSERT INTO t VALUES ('b', 1, NULL)", &json!([]), &mut bez)
            .unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::SqliteOperational,
                ..
            }
        ));
        pol.zamknij();
        let blad = pol
            .zapytanie("SELECT 1", &json!([]), &mut bez)
            .unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::SqliteProgramming,
                ..
            }
        ));
    }
}
