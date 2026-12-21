//! Oś zadań floty (hq/plugin/os_floty.py): `GET /flota/os`, `GET /flota/os/{id}` i
//! `POST /flota/os/{id}/odwolaj` bez prefiksu. Rodzic dokłada prefiks, uwierzytelnienie i CSRF zapisu.
//! Odczyt tylko z panelu (`crate::odmowa_odczytu`), SQLite poza pętlą HTTP, odwołanie binarką
//! `jarvo flota stop --json` z PATH, bez Pythona.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use chrono::{Duration as ChronoDuration, Local, LocalResult, NaiveDate, TimeZone};
use jarvo_rdzen::fundament::json::{parsuj, prawdziwa, repr_float, tekst_pythona};
use jarvo_rdzen::fundament::{proces, sqlite, tekst};
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::system;
use percent_encoding::percent_decode_str;
use regex::Regex;
use rusqlite::functions::FunctionFlags;
use rusqlite::types::{Type, Value as SqlValue, ValueRef};
use rusqlite::{params_from_iter, Row};
use serde_json::{Map, Number, Value};
use tokio::task::spawn_blocking;
use unicode_normalization::UnicodeNormalization;

const DNI_MAKS: i64 = 60;
const DZIEN_MAKS: i64 = 1000;
const SZUKAJ_MAKS: i64 = 100;
const FRAZA_MAKS: usize = 200;
const SLOWA_MAKS: usize = 8;
const FRAGMENT_PRZED: usize = 50;
const FRAGMENT_PO: usize = 110;
const TYTUL_WIDAC: usize = 40;
const ODWOLAJ_S: f64 = 180.0;
const POWOD_PANELU: &str = "odwołane przyciskiem w panelu";

static DZIEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\d{4}-\d{2}-\d{2}\n?\z").unwrap());
static AGENT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9][A-Za-z0-9_.:-]{0,63}\n?\z").unwrap());
static ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[pkrto]:[A-Za-z0-9_.:@+/-]{1,300}\n?\z").unwrap());
static KARTA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\Ak:(t_[0-9a-f]{4,32})\z").unwrap());

const SKROT: [&str; 16] = [
    "id", "rodzaj", "agent", "zlecil", "kanal", "tytul", "stan", "start_at", "koniec_at", "wynik",
    "wywolania", "zasoby", "rodzic", "watek_id", "klucz", "zmieniono_at",
];
const WPIS: [&str; 18] = [
    "id", "rodzaj", "agent", "zlecil", "kanal", "tytul", "prompt", "stan", "start_at", "koniec_at",
    "wynik", "wynik_pelny", "wywolania", "zasoby", "rodzic", "watek_id", "klucz", "zmieniono_at",
];

#[derive(Debug)]
enum BladOs {
    Dnia,
    Sqlite,
}

impl From<rusqlite::Error> for BladOs {
    fn from(_: rusqlite::Error) -> Self {
        BladOs::Sqlite
    }
}

#[derive(Clone, Debug)]
struct Stan {
    plik: PathBuf,
    w_drodze: Arc<Mutex<HashSet<String>>>,
}

#[derive(Debug)]
struct Zajete {
    zbior: Arc<Mutex<HashSet<String>>>,
    karta: String,
}

impl Drop for Zajete {
    fn drop(&mut self) {
        let mut zbior = self.zbior.lock().unwrap_or_else(|e| e.into_inner());
        zbior.remove(&self.karta);
    }
}

fn korzen(home: PathBuf) -> PathBuf {
    let korzen = if home.parent().and_then(Path::file_name) == Some(OsStr::new("profiles")) {
        home.parent().and_then(Path::parent)
    } else {
        None
    };
    if let Some(korzen) = korzen {
        return if korzen.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            korzen.to_path_buf()
        };
    }
    home
}

pub(crate) fn router(home: PathBuf) -> Router {
    let home = korzen(home);
    let env_dir = std::env::var("JARVO_DATA_DIR").ok();
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, env_dir.as_deref());
    let stan = Stan {
        plik: jarvo_dir.join("state").join("os-floty.db"),
        w_drodze: Arc::new(Mutex::new(HashSet::new())),
    };
    Router::new()
        .route("/flota/os", get(os_lista))
        .route("/flota/os/", get(os_zadanie))
        .route("/flota/os/{*id}", get(os_zadanie).post(os_odwolaj))
        .with_state(stan)
}

async fn os_lista(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let (dzien, agent, q) = parametry_zapytania(request.uri().query());
    if !zapytanie_poprawne(&dzien, &agent, &q) {
        return crate::blad(
            422,
            "zle_dane",
            "Niepoprawny dzień (RRRR-MM-DD), agent albo fraza (≤ 200 znaków).",
            "Invalid day (YYYY-MM-DD), agent or query (≤ 200 characters).",
        );
    }
    let plik = stan.plik.clone();
    let wynik = spawn_blocking(move || {
        let dzien_opt = dzien.as_deref().filter(|s| !s.is_empty());
        let agent_opt = agent.as_deref().filter(|s| !s.is_empty());
        let q_opt = q.as_deref().filter(|s| !s.is_empty());
        lista(&plik, dzien_opt, agent_opt, q_opt, None)
    })
    .await;
    match wynik {
        Ok(Ok(wartosc)) => crate::odpowiedz_json(200, &wartosc),
        Ok(Err(BladOs::Dnia)) => crate::blad(
            422,
            "zle_dane",
            "Niepoprawny dzień (RRRR-MM-DD).",
            "Invalid day (YYYY-MM-DD).",
        ),
        Ok(Err(BladOs::Sqlite)) => blad_os_floty(),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn os_zadanie(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let raw = reszta_sciezki(request.uri().path());
    let id = percent_decode_str(raw).decode_utf8_lossy().into_owned();
    if !ID_RE.is_match(&id) {
        return blad_brak();
    }
    let plik = stan.plik.clone();
    let wynik = spawn_blocking(move || wpis(&plik, &id)).await;
    match wynik {
        Ok(Ok(Some(wartosc))) => {
            let mut mapa = Map::new();
            mapa.insert("zadanie".to_owned(), wartosc);
            crate::odpowiedz_json(200, &Value::Object(mapa))
        }
        Ok(Ok(None)) => blad_brak(),
        Ok(Err(_)) => blad_os_floty(),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn os_odwolaj(State(stan): State<Stan>, request: Request) -> Response {
    let raw = reszta_sciezki(request.uri().path());
    let sciezka_id = percent_decode_str(raw).decode_utf8_lossy();
    let Some(przed) = sciezka_id.strip_suffix("/odwolaj") else {
        return metoda_niedozwolona();
    };
    if przed.is_empty() || przed.contains('/') {
        return metoda_niedozwolona();
    }
    let id = przed.to_owned();
    let karta = match KARTA_RE.captures(&id) {
        Some(c) => match c.get(1) {
            Some(m) => m.as_str().to_owned(),
            None => return blad_brak_listy(),
        },
        None => return blad_brak_listy(),
    };
    let plik = stan.plik.clone();
    let id_do_odczytu = id.clone();
    let w = spawn_blocking(move || wpis(&plik, &id_do_odczytu)).await;
    let w = match w {
        Ok(Ok(Some(w))) => w,
        Ok(Ok(None)) => return blad_brak_listy(),
        Ok(Err(_)) => return blad_os_floty(),
        Err(_) => return blad_wewnetrzny(),
    };
    if !matches!(w.get("rodzaj"), Some(Value::String(s)) if s.as_str() == "karta") {
        return blad_brak_listy();
    }
    let zajete = {
        let mut zbior = stan.w_drodze.lock().unwrap_or_else(|e| e.into_inner());
        if zbior.contains(&karta) {
            true
        } else {
            zbior.insert(karta.clone());
            false
        }
    };
    if zajete {
        return crate::blad(
            409,
            "w_toku",
            "To zadanie jest właśnie odwoływane.",
            "This task is already being cancelled.",
        );
    }
    let _straznik = Zajete {
        zbior: stan.w_drodze.clone(),
        karta: karta.clone(),
    };
    let wynik = spawn_blocking(move || odwolaj_procesem(&karta)).await;
    let wynik = match wynik {
        Ok(Some(wynik)) => wynik,
        Ok(None) | Err(_) => {
            return crate::blad(
                502,
                "odwolanie",
                "Nie udało się odwołać zadania. Spróbuj jeszcze raz.",
                "Could not cancel the task. Try again.",
            );
        }
    };
    let zatrzymane = dlugosc_pythona(wynik.get("zatrzymane"));
    let zywe = lista_zywe(wynik.get("zywe"));
    let ok = match wynik.get("kod") {
        Some(Value::Number(n)) => n.as_f64() == Some(0.0),
        Some(Value::Bool(false)) => true,
        _ => false,
    };
    let lista_ok = wynik.get("lista_ok").cloned().unwrap_or(Value::Null);
    let mut odwolanie = Map::new();
    odwolanie.insert("zadanie".to_owned(), Value::String(id));
    odwolanie.insert("ok".to_owned(), Value::Bool(ok));
    odwolanie.insert("zatrzymane".to_owned(), Value::from(zatrzymane as u64));
    odwolanie.insert(
        "zywe".to_owned(),
        Value::Array(zywe.into_iter().map(Value::String).collect()),
    );
    odwolanie.insert("lista_ok".to_owned(), lista_ok);
    let mut mapa = Map::new();
    mapa.insert("odwolanie".to_owned(), Value::Object(odwolanie));
    crate::odpowiedz_json(200, &Value::Object(mapa))
}

fn parametry_zapytania(query: Option<&str>) -> (Option<String>, Option<String>, Option<String>) {
    let mut dzien = None;
    let mut agent = None;
    let mut q = None;
    if let Some(query) = query {
        for (klucz, wartosc) in url::form_urlencoded::parse(query.as_bytes()) {
            match klucz.as_ref() {
                "dzien" => dzien = Some(wartosc.into_owned()),
                "agent" => agent = Some(wartosc.into_owned()),
                "q" => q = Some(wartosc.into_owned()),
                _ => {}
            }
        }
    }
    (dzien, agent, q)
}

fn zapytanie_poprawne(dzien: &Option<String>, agent: &Option<String>, q: &Option<String>) -> bool {
    if let Some(dzien) = dzien
        && !dzien.is_empty()
        && !DZIEN_RE.is_match(dzien)
    {
        return false;
    }
    if let Some(agent) = agent
        && !agent.is_empty()
        && !agent.split(',').all(|a| AGENT_RE.is_match(a))
    {
        return false;
    }
    if let Some(q) = q
        && !q.is_empty()
        && q.chars().count() > FRAZA_MAKS
    {
        return false;
    }
    true
}

fn reszta_sciezki(sciezka: &str) -> &str {
    sciezka.strip_prefix("/flota/os/").unwrap_or("")
}

fn blad_os_floty() -> Response {
    crate::blad(
        503,
        "os_floty",
        "Oś floty jest niedostępna.",
        "The fleet timeline is unavailable.",
    )
}

fn blad_brak() -> Response {
    crate::blad(404, "brak", "Nie ma takiego zadania.", "No such task.")
}

fn blad_brak_listy() -> Response {
    crate::blad(
        404,
        "brak",
        "Nie ma takiego zadania na liście zadań.",
        "No such task on the task list.",
    )
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn metoda_niedozwolona() -> Response {
    let mut mapa = Map::new();
    mapa.insert(
        "detail".to_owned(),
        Value::String("Method Not Allowed".to_owned()),
    );
    let mut odp = crate::odpowiedz_json(405, &Value::Object(mapa));
    odp.headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("GET"));
    odp
}

// ----------------------------------------------------------------------------------------------- odczyt

fn lista(
    plik: &Path,
    dzien: Option<&str>,
    agent: Option<&str>,
    q: Option<&str>,
    teraz: Option<f64>,
) -> Result<Value, BladOs> {
    if !slowa_frazy(q).is_empty() {
        return szukaj(plik, q, agent, SZUKAJ_MAKS);
    }
    let dzisiaj = dzis(teraz);
    let dzien_ = match dzien {
        Some(d) if !d.is_empty() => d,
        _ => dzisiaj.as_str(),
    };
    if !DZIEN_RE.is_match(dzien_) {
        return Err(BladOs::Dnia);
    }
    if !plik.is_file() {
        let mut mapa = Map::new();
        mapa.insert("dzien".to_owned(), Value::String(dzien_.to_owned()));
        mapa.insert("dni".to_owned(), Value::Array(Vec::new()));
        mapa.insert("zadania".to_owned(), Value::Array(Vec::new()));
        return Ok(Value::Object(mapa));
    }
    let (od, do_) = granice_dnia(dzien_).ok_or(BladOs::Dnia)?;
    let start = "COALESCE(start_at, koniec_at, zmieniono_at)";
    let agenci: Vec<&str> = agent
        .unwrap_or("")
        .split(',')
        .filter(|a| !a.is_empty())
        .collect();
    let warunek = if agenci.is_empty() {
        String::new()
    } else {
        format!("AND agent IN ({})", vec!["?"; agenci.len()].join(", "))
    };
    let conn = sqlite::otworz_ro(plik, Duration::from_secs(2))?;
    let dni = {
        let sql = format!(
            "SELECT DISTINCT date({start}, 'unixepoch', 'localtime') AS d FROM zadania WHERE 1=1 {warunek} \
             ORDER BY d DESC LIMIT ?"
        );
        let mut args: Vec<SqlValue> = agenci
            .iter()
            .map(|a| SqlValue::Text((*a).to_owned()))
            .collect();
        args.push(SqlValue::Integer(DNI_MAKS));
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(args.iter()))?;
        let mut dni = Vec::new();
        while let Some(row) = rows.next()? {
            let wartosc = wartosc_sql(row.get_ref(0)?)?;
            if prawdziwa(&wartosc) {
                dni.push(wartosc);
            }
        }
        dni
    };
    let gora = {
        let mut sql =
            format!("SELECT * FROM zadania WHERE stan IN ('w_toku', 'pytanie') {warunek}");
        let mut args: Vec<SqlValue> = agenci
            .iter()
            .map(|a| SqlValue::Text((*a).to_owned()))
            .collect();
        if dzien_ != dzisiaj.as_str() {
            sql.push_str(&format!(" AND {start} >= ? AND {start} < ?"));
            args.push(SqlValue::Real(od));
            args.push(SqlValue::Real(do_));
        }
        sql.push_str(&format!(" ORDER BY {start}, id"));
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(args.iter()))?;
        let mut gora = Vec::new();
        while let Some(row) = rows.next()? {
            gora.push(Value::Object(wiersz(row, &SKROT)?));
        }
        gora
    };
    let reszta = {
        let sql = format!(
            "SELECT * FROM zadania WHERE NOT stan IN ('w_toku', 'pytanie') {warunek} \
             AND {start} >= ? AND {start} < ? ORDER BY {start} DESC, id DESC LIMIT ?"
        );
        let mut args: Vec<SqlValue> = agenci
            .iter()
            .map(|a| SqlValue::Text((*a).to_owned()))
            .collect();
        args.push(SqlValue::Real(od));
        args.push(SqlValue::Real(do_));
        args.push(SqlValue::Integer(DZIEN_MAKS));
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(args.iter()))?;
        let mut reszta = Vec::new();
        while let Some(row) = rows.next()? {
            reszta.push(Value::Object(wiersz(row, &SKROT)?));
        }
        reszta
    };
    let mut zadania = gora;
    zadania.extend(reszta);
    let mut mapa = Map::new();
    mapa.insert("dzien".to_owned(), Value::String(dzien_.to_owned()));
    mapa.insert("dni".to_owned(), Value::Array(dni));
    mapa.insert("zadania".to_owned(), Value::Array(zadania));
    Ok(Value::Object(mapa))
}

fn szukaj(
    plik: &Path,
    q: Option<&str>,
    agent: Option<&str>,
    limit: i64,
) -> Result<Value, BladOs> {
    let slowa = slowa_frazy(q);
    let q_czyste: String = system::py_strip(q.unwrap_or(""))
        .chars()
        .take(FRAZA_MAKS)
        .collect();
    if slowa.is_empty() || !plik.is_file() {
        return Ok(wartosc_szukaj(q_czyste, 0, Map::new(), Vec::new()));
    }
    let agenci: Vec<&str> = agent
        .unwrap_or("")
        .split(',')
        .filter(|a| !a.is_empty())
        .collect();
    let conn = sqlite::otworz_ro(plik, Duration::from_secs(2))?;
    let ma_szukaj = {
        let mut stmt = conn.prepare("PRAGMA table_info(zadania)")?;
        let mut rows = stmt.query([])?;
        let mut ma = false;
        while let Some(row) = rows.next()? {
            if let ValueRef::Text(b) = row.get_ref(1)? {
                ma = ma || tekst_utf8(b)? == "szukaj";
            }
        }
        ma
    };
    let pole = if ma_szukaj {
        "szukaj".to_owned()
    } else {
        conn.create_scalar_function(
            "normuj",
            3,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| {
                let a: SqlValue = ctx.get(0)?;
                let b: SqlValue = ctx.get(1)?;
                let c: SqlValue = ctx.get(2)?;
                let a = py_tekst_z_wartosci(&a);
                let b = py_tekst_z_wartosci(&b);
                let c = py_tekst_z_wartosci(&c);
                Ok(normuj(&[a.as_str(), b.as_str(), c.as_str()]))
            },
        )?;
        "normuj(tytul, prompt, wynik_pelny)".to_owned()
    };
    let warunek = slowa
        .iter()
        .map(|_| format!("instr({pole}, ?) > 0"))
        .collect::<Vec<_>>()
        .join(" AND ");
    let (agenci_map, trafien) = {
        let sql = format!(
            "SELECT agent, COUNT(*) AS n FROM zadania WHERE {warunek} GROUP BY agent ORDER BY n DESC, agent"
        );
        let mut stmt = conn.prepare(&sql)?;
        let args_agenci: Vec<SqlValue> = slowa
            .iter()
            .map(|s| SqlValue::Text(s.clone()))
            .collect();
        let mut rows = stmt.query(params_from_iter(args_agenci.iter()))?;
        let mut mapa = Map::new();
        let mut suma: i64 = 0;
        while let Some(row) = rows.next()? {
            let agent_w = py_tekst_z_ref(row.get_ref(0)?)?;
            let n: i64 = row.get(1)?;
            if agenci.is_empty() || agenci.iter().any(|a| *a == agent_w.as_str()) {
                suma += n;
            }
            mapa.insert(agent_w, Value::from(n));
        }
        (mapa, suma)
    };
    let warunek_agenci = if agenci.is_empty() {
        warunek.clone()
    } else {
        format!(
            "{warunek} AND agent IN ({})",
            vec!["?"; agenci.len()].join(", ")
        )
    };
    let start = "COALESCE(start_at, koniec_at, zmieniono_at)";
    let skrot_sql = SKROT.join(", ");
    let sql = format!(
        "SELECT {skrot_sql}, prompt, wynik_pelny FROM zadania WHERE {warunek_agenci} \
         ORDER BY {start} DESC, id DESC LIMIT ?"
    );
    let mut args: Vec<SqlValue> = slowa
        .iter()
        .map(|s| SqlValue::Text(s.clone()))
        .collect();
    for a in &agenci {
        args.push(SqlValue::Text((*a).to_owned()));
    }
    args.push(SqlValue::Integer(limit));
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(args.iter()))?;
    let mut zadania = Vec::new();
    while let Some(row) = rows.next()? {
        let mut w = wiersz(row, &SKROT)?;
        w.insert("trafienie".to_owned(), Value::Null);
        let tytul_sql = py_tekst_z_ref(row.get_ref("tytul")?)?;
        let tytul = normuj(&[tytul_sql.as_str()]);
        let reszta: Vec<String> = slowa
            .iter()
            .filter(|s| {
                znajdz_znak(&tytul, s.as_str()).is_none_or(|pos| pos >= TYTUL_WIDAC)
            })
            .cloned()
            .collect();
        if !reszta.is_empty() {
            let prompt = opcjonalny_tekst_z_ref(row.get_ref("prompt")?)?;
            let wynik_pelny = opcjonalny_tekst_z_ref(row.get_ref("wynik_pelny")?)?;
            let wynik = opcjonalny_tekst_z_ref(row.get_ref("wynik")?)?;
            let wynik_tekst = wynik_pelny.or(wynik);
            for (nazwa, tekst) in [("prompt", prompt), ("wynik", wynik_tekst)] {
                let Some(tekst) = tekst else {
                    continue;
                };
                let f = fragment(&tekst, &reszta);
                if !f.is_empty() {
                    let mut traf = Map::new();
                    traf.insert("pole".to_owned(), Value::String(nazwa.to_owned()));
                    traf.insert("tekst".to_owned(), Value::String(f));
                    w.insert("trafienie".to_owned(), Value::Object(traf));
                    break;
                }
            }
        }
        zadania.push(Value::Object(w));
    }
    Ok(wartosc_szukaj(q_czyste, trafien, agenci_map, zadania))
}

fn wartosc_szukaj(
    q: String,
    trafien: i64,
    agenci: Map<String, Value>,
    zadania: Vec<Value>,
) -> Value {
    let mut mapa = Map::new();
    mapa.insert("q".to_owned(), Value::String(q));
    mapa.insert("trafien".to_owned(), Value::from(trafien));
    mapa.insert("agenci".to_owned(), Value::Object(agenci));
    mapa.insert("zadania".to_owned(), Value::Array(zadania));
    Value::Object(mapa)
}

fn wpis(plik: &Path, id_: &str) -> Result<Option<Value>, BladOs> {
    if !plik.is_file() {
        return Ok(None);
    }
    let conn = sqlite::otworz_ro(plik, Duration::from_secs(2))?;
    let mut stmt = conn.prepare("SELECT * FROM zadania WHERE id = ?")?;
    let mut rows = stmt.query([id_])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    Ok(Some(Value::Object(wiersz(row, &WPIS)?)))
}

fn wiersz(row: &Row<'_>, pola: &[&str]) -> rusqlite::Result<Map<String, Value>> {
    sprawdz_teksty(row)?;
    let mut mapa = Map::new();
    for &kolumna in pola {
        let wartosc = if kolumna == "zasoby" {
            zasoby_json(row.get_ref(kolumna)?)?
        } else {
            wartosc_sql(row.get_ref(kolumna)?)?
        };
        mapa.insert(kolumna.to_owned(), wartosc);
    }
    Ok(mapa)
}

fn sprawdz_teksty(row: &Row<'_>) -> rusqlite::Result<()> {
    for i in 0..row.as_ref().column_count() {
        let ValueRef::Text(b) = row.get_ref(i)? else {
            continue;
        };
        if let Err(e) = std::str::from_utf8(b) {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                i,
                Type::Text,
                Box::new(e),
            ));
        }
    }
    Ok(())
}

fn wartosc_sql(v: ValueRef<'_>) -> rusqlite::Result<Value> {
    Ok(match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(b) => Value::String(tekst_utf8(b)?),
        ValueRef::Blob(b) => Value::Array(b.iter().map(|x| Value::from(*x)).collect()),
    })
}

fn zasoby_json(v: ValueRef<'_>) -> rusqlite::Result<Value> {
    let ValueRef::Text(b) = v else {
        return Ok(Value::Array(Vec::new()));
    };
    if b.is_empty() {
        return Ok(Value::Array(Vec::new()));
    }
    let s = tekst_utf8(b)?;
    Ok(serde_json::from_str::<Value>(&s).unwrap_or_else(|_| Value::Array(Vec::new())))
}

fn tekst_utf8(b: &[u8]) -> rusqlite::Result<String> {
    std::str::from_utf8(b)
        .map(str::to_owned)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(e)))
}

fn py_tekst_z_ref(v: ValueRef<'_>) -> rusqlite::Result<String> {
    Ok(match v {
        ValueRef::Null => String::new(),
        ValueRef::Integer(0) => String::new(),
        ValueRef::Integer(i) => i.to_string(),
        ValueRef::Real(f) if f == 0.0 => String::new(),
        ValueRef::Real(f) => py_float(f),
        ValueRef::Text(b) if b.is_empty() => String::new(),
        ValueRef::Text(b) => tekst_utf8(b)?,
        ValueRef::Blob(b) if b.is_empty() => String::new(),
        ValueRef::Blob(b) => repr_bajtow(b),
    })
}

fn py_tekst_z_wartosci(v: &SqlValue) -> String {
    match v {
        SqlValue::Null => String::new(),
        SqlValue::Integer(0) => String::new(),
        SqlValue::Integer(i) => i.to_string(),
        SqlValue::Real(f) if *f == 0.0 => String::new(),
        SqlValue::Real(f) => py_float(*f),
        SqlValue::Text(s) if s.is_empty() => String::new(),
        SqlValue::Text(s) => s.clone(),
        SqlValue::Blob(b) if b.is_empty() => String::new(),
        SqlValue::Blob(b) => repr_bajtow(b),
    }
}

fn opcjonalny_tekst_z_ref(v: ValueRef<'_>) -> rusqlite::Result<Option<String>> {
    let s = py_tekst_z_ref(v)?;
    Ok(if s.is_empty() { None } else { Some(s) })
}

fn py_float(f: f64) -> String {
    if f.is_nan() {
        "nan".to_owned()
    } else if f.is_infinite() && f > 0.0 {
        "inf".to_owned()
    } else if f.is_infinite() {
        "-inf".to_owned()
    } else {
        repr_float(f)
    }
}

fn repr_bajtow(b: &[u8]) -> String {
    let mut s = String::from("b'");
    for &x in b {
        match x {
            b'\'' => s.push_str("\\'"),
            b'\\' => s.push_str("\\\\"),
            b'\n' => s.push_str("\\n"),
            b'\r' => s.push_str("\\r"),
            b'\t' => s.push_str("\\t"),
            0x20..=0x7e => s.push(x as char),
            _ => s.push_str(&format!("\\x{x:02x}")),
        }
    }
    s.push('\'');
    s
}

// ----------------------------------------------------------------------------------------------- tekst

pub(crate) fn normuj(teksty: &[&str]) -> String {
    let mut tekst = String::new();
    for (i, t) in teksty.iter().enumerate() {
        if i > 0 {
            tekst.push('\n');
        }
        tekst.push_str(t);
    }
    let male = tekst.to_lowercase();
    let bez: String = male
        .chars()
        .map(|c| match c {
            'ł' => 'l',
            'đ' => 'd',
            'ø' => 'o',
            'ı' => 'i',
            c => c,
        })
        .collect();
    let mut wynik = String::new();
    for c in bez.as_str().nfd() {
        if !('\u{0300}'..='\u{036f}').contains(&c) {
            wynik.push(c);
        }
    }
    wynik
}

fn slowa_frazy(fraza: Option<&str>) -> Vec<String> {
    let przycieta: String = fraza
        .unwrap_or("")
        .chars()
        .take(FRAZA_MAKS)
        .collect();
    let norm = normuj(&[przycieta.as_str()]);
    let mut wynik = Vec::new();
    for slowo in system::py_split(&norm) {
        if !wynik.iter().any(|x: &String| x.as_str() == slowo) {
            wynik.push(slowo.to_owned());
            if wynik.len() == SLOWA_MAKS {
                break;
            }
        }
    }
    wynik
}

fn znajdz_znak(hay: &str, needle: &str) -> Option<usize> {
    let idx = hay.find(needle)?;
    Some(hay[..idx].chars().count())
}

fn fragment(tekst: &str, slowa: &[String]) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut n = normuj(&[tekst]);
    let mut mapa: Option<Vec<usize>> = None;
    if n.chars().count() != znaki.len() {
        let czesci: Vec<String> = znaki
            .iter()
            .map(|c| {
                let s = c.to_string();
                normuj(&[s.as_str()])
            })
            .collect();
        let mut polaczone = String::new();
        for czesc in &czesci {
            polaczone.push_str(czesc);
        }
        let mut m = Vec::new();
        for (i, czesc) in czesci.iter().enumerate() {
            for _ in czesc.chars() {
                m.push(i);
            }
        }
        n = polaczone;
        mapa = Some(m);
    }
    let pozycje: Vec<usize> = slowa
        .iter()
        .filter_map(|s| znajdz_znak(&n, s.as_str()))
        .collect();
    if pozycje.is_empty() {
        return String::new();
    }
    let min_pos = *pozycje.iter().min().unwrap();
    let i = match &mapa {
        Some(m) if !m.is_empty() => m[min_pos],
        _ => min_pos,
    };
    let len = znaki.len();
    let mut od = i.saturating_sub(FRAGMENT_PRZED);
    let mut do_ = (i + FRAGMENT_PO).min(len);
    if od > 0 {
        let nowe = (od..i)
            .find(|&j| system::py_isspace(znaki[j]))
            .map(|j| j + 1);
        if let Some(j) = nowe {
            od = j;
        }
    }
    if do_ < len {
        let stop = i.max(do_.saturating_sub(30));
        let mut znaleziono = do_;
        let mut j = do_;
        loop {
            if system::py_isspace(znaki[j]) {
                znaleziono = j;
                break;
            }
            if j <= stop + 1 {
                break;
            }
            j -= 1;
        }
        do_ = znaleziono;
    }
    let kawalek: String = znaki[od..do_].iter().collect();
    let w = system::py_split(&kawalek).collect::<Vec<_>>().join(" ");
    let mut wynik = String::new();
    if od > 0 {
        wynik.push('…');
    }
    wynik.push_str(&w);
    if do_ < len {
        wynik.push('…');
    }
    wynik
}

// ----------------------------------------------------------------------------------------------- czas

fn dzis(teraz: Option<f64>) -> String {
    match teraz {
        None => Local::now().format("%Y-%m-%d").to_string(),
        Some(t) => {
            let sekundy = t.floor() as i64;
            match Local.timestamp_opt(sekundy, 0).single() {
                Some(dt) => dt.format("%Y-%m-%d").to_string(),
                None => String::new(),
            }
        }
    }
}

fn lokalny_epoch(naive: chrono::NaiveDateTime) -> f64 {
    match Local.from_local_datetime(&naive) {
        LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => dt.timestamp() as f64,
        LocalResult::None => {
            let utc = naive.and_utc();
            for godz in 1..=48 {
                let wczesniej = naive - ChronoDuration::hours(godz);
                let offset = match Local.offset_from_local_datetime(&wczesniej) {
                    LocalResult::Single(offset) | LocalResult::Ambiguous(offset, _) => Some(offset),
                    LocalResult::None => None,
                };
                if let Some(offset) = offset {
                    let sek = utc.timestamp() as i128 - offset.local_minus_utc() as i128;
                    return sek as f64;
                }
            }
            utc.timestamp() as f64
        }
    }
}

fn epoch_dnia(r: i32, m: i32, d: i32) -> Option<f64> {
    let total = (r as i64) * 12 + (m as i64 - 1);
    let rok = total.div_euclid(12);
    let miesiac = total.rem_euclid(12) + 1;
    if !(i32::MIN as i64..=i32::MAX as i64).contains(&rok) {
        return None;
    }
    let baza = NaiveDate::from_ymd_opt(rok as i32, miesiac as u32, 1)?;
    let data = baza.checked_add_signed(ChronoDuration::days(d as i64 - 1))?;
    let naive = data.and_hms_opt(0, 0, 0)?;
    Some(lokalny_epoch(naive))
}

fn granice_dnia(dzien: &str) -> Option<(f64, f64)> {
    let czesci: Vec<&str> = dzien.split('-').collect();
    if czesci.len() != 3 {
        return None;
    }
    let r: i32 = parsuj(czesci[0])?;
    let m: i32 = parsuj(czesci[1])?;
    let d: i32 = parsuj(czesci[2])?;
    Some((
        epoch_dnia(r, m, d)?,
        epoch_dnia(r, m, d.checked_add(1)?)?,
    ))
}

// ----------------------------------------------------------------------------------------------- odwołanie

fn odwolaj_procesem(karta: &str) -> Option<Value> {
    let mut cmd = Command::new("jarvo");
    cmd.args(["flota", "stop", "--json", karta, POWOD_PANELU]);
    cmd.stdin(Stdio::null());
    let out = proces::proba(&mut cmd, Duration::from_secs_f64(ODWOLAJ_S)).ok()??;
    let kod = proces::kod(out.status);
    if kod != 0 && kod != 1 {
        return None;
    }
    let stdout = proces::tekst(&out.stdout);
    let oczyszczony = system::py_strip(&stdout);
    let linie = tekst::linie(oczyszczony);
    let ostatnia = linie.last().copied()?;
    let wartosc: Value = serde_json::from_str(ostatnia).ok()?;
    if !wartosc.is_object() {
        return None;
    }
    Some(wartosc)
}

fn dlugosc_pythona(wartosc: Option<&Value>) -> usize {
    match wartosc {
        Some(Value::String(s)) => s.chars().count(),
        Some(Value::Array(a)) => a.len(),
        Some(Value::Object(o)) => o.len(),
        _ => 0,
    }
}

fn lista_zywe(wartosc: Option<&Value>) -> Vec<String> {
    let mut wynik = Vec::new();
    match wartosc {
        Some(Value::Array(a)) => {
            for n in a.iter().take(50) {
                wynik.push(tekst_pythona(n).chars().take(200).collect());
            }
        }
        Some(Value::Object(o)) => {
            for klucz in o.keys().take(50) {
                wynik.push(klucz.chars().take(200).collect());
            }
        }
        Some(Value::String(s)) => {
            for c in s.chars().take(50) {
                wynik.push(c.to_string());
            }
        }
        _ => {}
    }
    wynik
}
