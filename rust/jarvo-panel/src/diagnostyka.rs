//! Diagnostyka panelu Jarva (`hq/plugin/plugin_api.py`): `GET /reactor`, `POST /chat/{name}/send`,
//! `GET /health` i `GET /diag/profil` bez prefiksu. Rodzic dokłada prefiks, klucz panelu i globalny CSRF zapisu.
//! Klucze profili pochodzą z `crate::brama::Brama` (Rust nie otwiera plików poświadczeń); odpowiedzi i kolejność
//! kluczy jak w Pythonie.

use crate::raporty::MSG_FLOAT;
use jarvo_fundament::wspolne::jako_posix;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::{Local, NaiveDate, NaiveTime, TimeZone};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, zaokraglij};
use jarvo_fundament::przenosne;
use jarvo_fundament::system;
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_sciezki;
use regex::bytes::Regex as BytesRegex;
use serde_json::{Map, Value, json};
use url::form_urlencoded;

const CZAS_FLOTY_S: u64 = 30;
const CIALO_CZATU_MAKS: usize = 64 * 1024 * 1024;
const OBRAZY_MAKS_ZNAKOW: usize = 8_000_000;
const REAKTOR_URL_DOMYSLNY: &str = "http://127.0.0.1:18797/json";
const CZAS_REAKTORA_S: f64 = 1.5;
const PUSTA_WIADOMOSC: &str = "Pusta wiadomość";

type CacheFloty = Arc<Mutex<Option<(Instant, Arc<Vec<Value>>)>>>;

#[derive(Clone)]
struct Stan {
    home: PathBuf,
    jarvo: PathBuf,
    brama: crate::brama::Brama,
    rej: crate::rejestr::Rejestr,
    obserwator: Option<crate::obserwator::Obserwator>,
    flota: CacheFloty,
    reaktor: Arc<Mutex<ReaktorLokalny>>,
    profil_zamek: Arc<tokio::sync::Mutex<()>>,
    http_reactor: reqwest::Client,
}

pub(crate) fn router(rej: crate::rejestr::Rejestr, obserwator: Option<crate::obserwator::Obserwator>) -> Router {
    let home = rej.home().to_owned();
    let env_dir = std::env::var("JARVO_DATA_DIR").ok();
    let jarvo = hq_hq_core::jarvo_dir(&home, env_dir.as_deref());
    let http_reactor = reqwest::Client::builder()
        .use_rustls_tls()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs_f64(CZAS_REAKTORA_S))
        .build()
        .expect("budowa klienta HTTP REACTORA");
    let stan = Stan {
        home: home.clone(),
        jarvo,
        brama: rej.brama().clone(),
        rej,
        obserwator,
        flota: Arc::new(Mutex::new(None)),
        reaktor: Arc::new(Mutex::new(ReaktorLokalny::nowy(&home))),
        profil_zamek: Arc::new(tokio::sync::Mutex::new(())),
        http_reactor,
    };
    Router::new()
        .route("/reactor", get(reactor))
        .route("/chat/{name}/send", post(chat_send))
        .route("/health", get(health))
        .route("/diag/profil", get(diag_profil))
        .with_state(stan)
}

// ------------------------------------------------------------------------------------------- wspólne

fn zablokuj<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn czas_epoch() -> f64 {
    match crate::teraz().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn teraz_mono() -> f64 {
    static POCZATEK: LazyLock<Instant> = LazyLock::new(Instant::now);
    1000.0 + POCZATEK.elapsed().as_secs_f64()
}

fn liczba_f64(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn r1(v: Option<f64>) -> Value {
    match v {
        Some(x) => liczba_f64(zaokraglij(x, 1)),
        None => Value::Null,
    }
}

fn rn(v: Option<f64>, miejsca: usize) -> Value {
    match v {
        Some(x) => liczba_f64(zaokraglij(x, miejsca)),
        None => Value::Null,
    }
}

fn detail(status: u16, tekst: &str) -> Response {
    crate::odpowiedz_json(status, &json!({"detail": tekst}))
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn nie_znaleziono() -> Response {
    crate::odpowiedz_json(404, &json!({"detail": "Not Found"}))
}

/// JSON jak `json.loads`: UTF-8 z BOM, `NaN`, `Infinity` i `-Infinity` poza napisami.
fn parsuj_json_py(bajty: &[u8]) -> Option<Value> {
    let bajty = bajty.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bajty);
    if let Ok(v) = serde_json::from_slice(bajty) {
        return Some(v);
    }
    let tekst = std::str::from_utf8(bajty).ok()?;
    let b = tekst.as_bytes();
    let mut out = String::with_capacity(tekst.len());
    let mut i = 0usize;
    let mut w_napisie = false;
    let mut po_ukosniku = false;
    while i < b.len() {
        let c = tekst[i..].chars().next()?;
        if w_napisie {
            out.push(c);
            if po_ukosniku {
                po_ukosniku = false;
            } else if c == '\\' {
                po_ukosniku = true;
            } else if c == '"' {
                w_napisie = false;
            }
            i += c.len_utf8();
            continue;
        }
        if c == '"' {
            w_napisie = true;
            out.push(c);
            i += 1;
            continue;
        }
        let reszta = &tekst[i..];
        let token = if reszta.starts_with("-Infinity") {
            Some(("-Infinity", "\"-inf\""))
        } else if reszta.starts_with("Infinity") {
            Some(("Infinity", "\"inf\""))
        } else if reszta.starts_with("NaN") {
            Some(("NaN", "\"nan\""))
        } else {
            None
        };
        if let Some((token, zamiana)) = token {
            let przed_ok = i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'\n' | b'\r' | b'[' | b'{' | b',' | b':');
            let koniec = i + token.len();
            let po_ok =
                koniec >= b.len() || matches!(b[koniec], b' ' | b'\t' | b'\n' | b'\r' | b']' | b'}' | b',' | b':');
            if przed_ok && po_ok {
                out.push_str(zamiana);
                i = koniec;
                continue;
            }
        }
        out.push(c);
        i += c.len_utf8();
    }
    serde_json::from_str(&out).ok()
}

fn flota_blokujaco(home: &Path, cache: &CacheFloty) -> Result<Arc<Vec<Value>>, ()> {
    {
        let g = zablokuj(cache);
        if let Some((kiedy, lista)) = g.as_ref()
            && kiedy.elapsed() < Duration::from_secs(CZAS_FLOTY_S)
        {
            return Ok(Arc::clone(lista));
        }
    }
    let plik = home
        .join("plugins")
        .join("jarvo-hq")
        .join("dashboard")
        .join("fleet.json");
    let lista = hq_hq_core::load_fleet(&plik).map_err(|_| ())?;
    let lista = Arc::new(lista);
    *zablokuj(cache) = Some((Instant::now(), Arc::clone(&lista)));
    Ok(lista)
}

async fn flota_async(home: &Path, cache: &CacheFloty) -> Result<Arc<Vec<Value>>, ()> {
    let home = home.to_path_buf();
    let cache = Arc::clone(cache);
    tokio::task::spawn_blocking(move || flota_blokujaco(&home, &cache))
        .await
        .map_err(|_| ())?
}

fn bezpieczna_sciezka(home: &Path, jarvo: &Path, raw: &str) -> Result<Option<PathBuf>, Blad> {
    let mut na_dysk = |r: &str| -> Result<PathBuf, Blad> {
        let os = hq_sciezki::na_dysk(OsStr::new(r), home.as_os_str());
        Ok(system::pathlib(&os))
    };
    let mut allowed = || hq_hq_core::allowed(jarvo);
    let mut poufny = |tekst: &str| -> Result<bool, Blad> { Ok(crate::redakcja::poufny_krok(tekst)) };
    hq_hq_core::safe_path(raw, &mut na_dysk, &mut allowed, &mut poufny)
}

// ------------------------------------------------------------------------------------------- GET /reactor

async fn reactor(State(stan): State<Stan>) -> Response {
    let url = std::env::var_os("JARVO_REACTOR_URL")
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_else(|| REAKTOR_URL_DOMYSLNY.to_owned());
    let mut zdalny = None;
    if let Ok(odp) = stan.http_reactor.get(url.as_str()).send().await {
        let status = odp.status().as_u16();
        if status == 200 {
            if let Ok(bajty) = odp.bytes().await {
                zdalny = Some(bajty);
            }
        } else {
            let _ = odp.bytes().await;
        }
    }
    if let Some(bajty) = zdalny {
        let dlugosc = bajty.len();
        let mut odp = Response::new(Body::from(bajty));
        *odp.status_mut() = StatusCode::OK;
        let naglowki = odp.headers_mut();
        naglowki.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        if let Ok(v) = HeaderValue::from_str(&dlugosc.to_string()) {
            naglowki.insert(header::CONTENT_LENGTH, v);
        }
        naglowki.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return odp;
    }
    let reaktor = Arc::clone(&stan.reaktor);
    let wynik = tokio::task::spawn_blocking(move || {
        let mut r = zablokuj(&reaktor);
        r.odczyt()
    })
    .await;
    let dane = match wynik {
        Ok(v) => v,
        Err(_) => return blad_wewnetrzny(),
    };
    let mut odp = crate::odpowiedz_json(200, &dane);
    odp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    odp
}

// ------------------------------------------------------------------------------------------- GET /health

fn klasa_bledu_http(e: &reqwest::Error) -> &'static str {
    if e.is_timeout() {
        if e.is_connect() {
            "ConnectTimeout"
        } else {
            "ReadTimeout"
        }
    } else if e.is_connect() {
        "ConnectError"
    } else if e.is_decode() {
        "DecodingError"
    } else if e.is_body() {
        "ReadError"
    } else {
        "RemoteProtocolError"
    }
}

fn bazowy_profilu(brama: &crate::brama::Brama, name: &str) -> String {
    let base = brama.api_base();
    if name.is_empty() || name == "default" {
        base.to_owned()
    } else {
        format!("{base}/p/{name}")
    }
}

async fn health(State(stan): State<Stan>) -> Response {
    let home = stan.home.clone();
    let cache = Arc::clone(&stan.flota);
    let dane = tokio::task::spawn_blocking(move || -> Result<(Arc<Vec<Value>>, bool), ()> {
        let lista = flota_blokujaco(&home, &cache)?;
        let kanban = home.join("kanban.db").exists();
        Ok((lista, kanban))
    })
    .await;
    let (lista, kanban) = match dane {
        Ok(Ok(v)) => v,
        _ => return blad_wewnetrzny(),
    };
    let mut report = Map::new();
    report.insert("fleet".to_owned(), Value::from(lista.len() as u64));
    report.insert("kanban".to_owned(), Value::Bool(kanban));
    report.insert("api_base".to_owned(), Value::String(stan.brama.api_base().to_owned()));
    let klient = match reqwest::Client::builder()
        .use_rustls_tls()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(5))
        .build()
    {
        Ok(k) => k,
        Err(_) => return blad_wewnetrzny(),
    };
    let mut agenci = Map::new();
    for a in lista.iter() {
        let nazwa_val = a.get("name").cloned().unwrap_or(Value::Null);
        let nazwa = match &nazwa_val {
            Value::String(s) => s.clone(),
            inne => tekst_pythona(inne),
        };
        let mut entry = Map::new();
        let autoryzacja = stan.brama.autoryzacja(&nazwa);
        entry.insert("key".to_owned(), Value::Bool(autoryzacja.is_some()));
        if let Some(autoryzacja) = autoryzacja {
            let base = bazowy_profilu(&stan.brama, &nazwa);
            let url = format!("{base}/v1/capabilities");
            match klient
                .get(url.as_str())
                .header("authorization", autoryzacja.as_str())
                .send()
                .await
            {
                Ok(odp) => {
                    let status = odp.status().as_u16();
                    match odp.bytes().await {
                        Ok(_) => {
                            entry.insert("api".to_owned(), Value::from(u64::from(status)));
                        }
                        Err(e) => {
                            entry.insert(
                                "api".to_owned(),
                                Value::String(format!("błąd: {}", klasa_bledu_http(&e))),
                            );
                        }
                    }
                }
                Err(e) => {
                    entry.insert(
                        "api".to_owned(),
                        Value::String(format!("błąd: {}", klasa_bledu_http(&e))),
                    );
                }
            }
        }
        agenci.insert(nazwa, Value::Object(entry));
    }
    report.insert("agents".to_owned(), Value::Object(agenci));
    let silnik = if stan.rej.dziala() {
        "ok"
    } else if std::env::var("JARVO_HQ_SILNIK").ok().as_deref() == Some("0") {
        "wylaczony"
    } else {
        "awaria"
    };
    report.insert("silnik".to_owned(), Value::String(silnik.to_owned()));
    report.insert("pid".to_owned(), Value::from(u64::from(std::process::id())));
    if silnik == "ok" {
        report.insert("czytnik".into(), Value::from("hermes"));
    }
    report.insert(
        "strumien".into(),
        json!({"polaczenia":stan.rej.hub().liczba_polaczen()}),
    );
    if silnik == "ok" {
        let rej = stan.rej.clone();
        let wynik = tokio::task::spawn_blocking(move || {
            (
                rej.zdrowie(),
                rej.stan_bazy(),
                crate::czytnik::stan_schematu(rej.home(), &lista),
            )
        })
        .await;
        let Ok((zdrowie, Ok(db), schemat)) = wynik else {
            return blad_wewnetrzny();
        };
        let mut rozmowy = Map::new();
        for k in ["db_ok", "wersja", "watki", "przebiegi_aktywne", "kolejka"] {
            rozmowy.insert(k.to_owned(), db.get(k).cloned().unwrap_or(Value::Null));
        }
        rozmowy.insert("limit".into(), zdrowie["limit"].clone());
        if let Some(obs) = &stan.obserwator {
            report.insert("obserwator".into(), Value::Object(obs.zdrowie()));
        }
        report.insert("rejestr".into(), Value::Object(zdrowie));
        report.insert("rozmowy".into(), Value::Object(rozmowy));
        report.insert(
            "sesje_nieprzypiete".into(),
            db.get("sesje_nieprzypiete").cloned().unwrap_or(Value::from(0)),
        );
        report.insert("schemat_hermesa".into(), Value::from(schemat));
    }
    report.insert("csrf_odmowy".into(), Value::from(crate::ODMOWY.load(Ordering::Relaxed)));
    crate::odpowiedz_json(200, &Value::Object(report))
}

// ------------------------------------------------------------------------------------------- POST /chat/{name}/send

enum ZalacznikBlad {
    Brak(String),
    Wewnetrzny,
}

fn elementy_iterowalne(v: Option<&Value>) -> Result<Vec<Value>, ()> {
    match v {
        None => Ok(Vec::new()),
        Some(v) if !prawdziwa(v) => Ok(Vec::new()),
        Some(Value::Array(a)) => Ok(a.clone()),
        Some(Value::String(s)) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Some(Value::Object(o)) => Ok(o.keys().map(|k| Value::String(k.clone())).collect()),
        Some(_) => Err(()),
    }
}

fn obrazy_z(v: Option<&Value>) -> Result<Vec<Value>, ()> {
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    if !prawdziwa(v) {
        return Ok(Vec::new());
    }
    match v {
        Value::Array(a) => Ok(a.iter().take(4).cloned().collect()),
        Value::String(s) => Ok(s.chars().take(4).map(|c| Value::String(c.to_string())).collect()),
        _ => Err(()),
    }
}

fn wczytaj_sesje(plik: &Path) -> Result<Map<String, Value>, ()> {
    let tekst = match przenosne::czytaj_tekst(plik, przenosne::Kodowanie::Utf8, 1) {
        Ok(t) => t,
        Err(_) => return Ok(Map::new()),
    };
    match serde_json::from_str::<Value>(&tekst) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err(()),
        Err(_) => Ok(Map::new()),
    }
}

async fn wczytaj_sesje_async(plik: PathBuf) -> Result<Map<String, Value>, ()> {
    tokio::task::spawn_blocking(move || wczytaj_sesje(&plik))
        .await
        .map_err(|_| ())?
}

fn zapisz_sesje(plik: &Path, dane: &Map<String, Value>) -> Result<(), ()> {
    let tekst = dumps(&Value::Object(dane.clone()), true, false, Some(1));
    let tmp = plik.with_extension("tmp");
    przenosne::zapisz_platformowo(&tmp, &tekst).map_err(|_| ())?;
    for proba in 0..40 {
        match przenosne::zamien(&tmp, plik) {
            Ok(()) => return Ok(()),
            Err(e) if przenosne::WINDOWS && system::odmowa_dostepu(&e) && proba < 39 => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return Err(()),
        }
    }
    Err(())
}

fn session_id_from(body: &Value) -> Option<Value> {
    let obj = body.as_object()?;
    let sess = match obj.get("session") {
        Some(Value::Object(m)) => m,
        _ => obj,
    };
    let id = sess
        .get("id")
        .filter(|v| prawdziwa(v))
        .or_else(|| sess.get("session_id").filter(|v| prawdziwa(v)));
    id.cloned()
}

fn opis_bledu_httpx(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        return "timed out".to_owned();
    }
    let mut zrodlo: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(e);
    while let Some(s) = zrodlo {
        if let Some(io) = s.downcast_ref::<std::io::Error>()
            && let Some(kod) = io.raw_os_error()
        {
            let pelny = io.to_string();
            let opis = pelny.split(" (os error").next().unwrap_or(&pelny);
            return format!("[Errno {kod}] {opis}");
        }
        zrodlo = s.source();
    }
    e.to_string()
}

fn api_error(status: u16, body: &[u8], name: &str) -> String {
    if status == 401 {
        return format!("Gateway odrzucił klucz profilu {name} (API_SERVER_KEY w jego .env). Uruchom deploy ponownie.");
    }
    let parsed = parsuj_json_py(body);
    let detail = match parsed {
        Some(Value::Object(obj)) => match obj.get("error") {
            Some(Value::Object(m)) => m.get("message").cloned().unwrap_or(Value::Null),
            Some(other) => other.clone(),
            None => Value::Null,
        },
        _ => {
            let tekst = String::from_utf8_lossy(body);
            let krotki: String = tekst.chars().take(200).collect();
            return format!("Gateway ({status}): {krotki}");
        }
    };
    format!("Gateway ({status}): {}", tekst_pythona(&detail))
}

async fn zapewnij_sesje(
    stan: &Stan,
    klient: &reqwest::Client,
    name: &str,
    base: &str,
    autoryzacja: &str,
) -> Result<String, Response> {
    let plik = stan.jarvo.join("state").join("hq-sessions.json");
    let dane = wczytaj_sesje_async(plik.clone()).await.map_err(|_| blad_wewnetrzny())?;
    let brak_sesji = Value::String("None".to_owned());
    let sid_val = dane.get(name).cloned().filter(|v| prawdziwa(v) && v != &brak_sesji);
    if let Some(sid_val) = sid_val {
        let sid_tekst = tekst_pythona(&sid_val);
        let url = format!("{base}/api/sessions/{sid_tekst}");
        match klient
            .get(url.as_str())
            .header("authorization", autoryzacja)
            .send()
            .await
        {
            Err(e) => {
                return Err(detail(503, &format!("Gateway niedostępny: {}", opis_bledu_httpx(&e))));
            }
            Ok(odp) => {
                let status = odp.status().as_u16();
                if status == 200 {
                    return Ok(sid_tekst);
                }
                if status != 404 {
                    let cialo = match odp.bytes().await {
                        Ok(b) => b,
                        Err(e) => {
                            return Err(detail(503, &format!("Gateway niedostępny: {}", opis_bledu_httpx(&e))));
                        }
                    };
                    return Err(detail(502, &api_error(status, &cialo, name)));
                }
            }
        }
    }
    let tytul = format!(
        "Jarvo HQ · {name} · {}",
        chrono::DateTime::<Local>::from(crate::teraz()).format("%Y-%m-%d %H:%M:%S")
    );
    let cialo = json!({"title": tytul});
    let url = format!("{base}/api/sessions");
    let odp = match klient
        .post(url.as_str())
        .header("authorization", autoryzacja)
        .json(&cialo)
        .send()
        .await
    {
        Ok(o) => o,
        Err(e) => {
            return Err(detail(503, &format!("Gateway niedostępny: {}", opis_bledu_httpx(&e))));
        }
    };
    let status = odp.status().as_u16();
    let bajty = match odp.bytes().await {
        Ok(b) => b,
        Err(e) => {
            return Err(detail(503, &format!("Gateway niedostępny: {}", opis_bledu_httpx(&e))));
        }
    };
    if status >= 300 {
        return Err(detail(502, &api_error(status, &bajty, name)));
    }
    let body = match parsuj_json_py(&bajty) {
        Some(Value::Object(m)) => Value::Object(m),
        _ => return Err(blad_wewnetrzny()),
    };
    let sid_val = match session_id_from(&body) {
        Some(v) => v,
        None => return Err(detail(502, "Gateway nie zwrócił identyfikatora sesji")),
    };
    let sid = tekst_pythona(&sid_val);
    let plik2 = plik.clone();
    let name2 = name.to_owned();
    let sid2 = sid.clone();
    let zapis = tokio::task::spawn_blocking(move || -> Result<(), ()> {
        let mut dane = wczytaj_sesje(&plik2)?;
        dane.insert(name2, Value::String(sid2));
        zapisz_sesje(&plik2, &dane)
    })
    .await;
    match zapis {
        Ok(Ok(())) => Ok(sid),
        _ => Err(blad_wewnetrzny()),
    }
}

fn ramka_bledu(komunikat: &str) -> Bytes {
    let mut mapa = Map::new();
    mapa.insert("message".to_owned(), Value::String(komunikat.to_owned()));
    let json = dumps(&Value::Object(mapa), false, false, None);
    Bytes::from(format!("event: error\ndata: {json}\n\n").into_bytes())
}

fn wyslij_ramke(tx: &tokio::sync::mpsc::UnboundedSender<Bytes>, nasluchuje: &AtomicBool, dane: Bytes) {
    if nasluchuje.load(Ordering::Relaxed) && tx.send(dane).is_err() {
        nasluchuje.store(false, Ordering::Relaxed);
    }
}

async fn chat_send(State(stan): State<Stan>, request: Request) -> Response {
    let sciezka = request.uri().path().to_owned();
    let raw = sciezka
        .strip_prefix("/chat/")
        .and_then(|s| s.strip_suffix("/send"))
        .unwrap_or("");
    let name = percent_encoding::percent_decode_str(raw)
        .decode_utf8_lossy()
        .into_owned();
    if name.contains('/') {
        return nie_znaleziono();
    }
    let lista = match flota_async(&stan.home, &stan.flota).await {
        Ok(l) => l,
        Err(_) => return blad_wewnetrzny(),
    };
    let znaleziony = lista
        .iter()
        .any(|a| a.get("name").and_then(Value::as_str) == Some(name.as_str()));
    if !znaleziony {
        return detail(404, &format!("Nie ma agenta {} we flocie", system::repr_napisu(&name)));
    }
    let (_, cialo) = request.into_parts();
    let bajty = match to_bytes(cialo, CIALO_CZATU_MAKS).await {
        Ok(b) => b,
        Err(_) => return blad_wewnetrzny(),
    };
    let body = match parsuj_json_py(&bajty) {
        Some(Value::Object(m)) => m,
        _ => return blad_wewnetrzny(),
    };
    let raw_attachments = match elementy_iterowalne(body.get("attachments")) {
        Ok(v) => v,
        Err(_) => return blad_wewnetrzny(),
    };
    let home = stan.home.clone();
    let jarvo = stan.jarvo.clone();
    let wynik_zal = tokio::task::spawn_blocking(move || -> Result<Vec<String>, ZalacznikBlad> {
        let mut out = Vec::new();
        for raw in raw_attachments {
            let raw_str = tekst_pythona(&raw);
            match bezpieczna_sciezka(&home, &jarvo, &raw_str) {
                Ok(Some(p)) => out.push(jako_posix(&p)),
                Ok(None) => return Err(ZalacznikBlad::Brak(raw_str)),
                Err(_) => return Err(ZalacznikBlad::Wewnetrzny),
            }
        }
        Ok(out)
    })
    .await;
    let attachments = match wynik_zal {
        Ok(Ok(v)) => v,
        Ok(Err(ZalacznikBlad::Brak(raw))) => {
            return detail(
                400,
                &format!("Załącznik poza katalogami floty albo nie istnieje: {raw}"),
            );
        }
        Ok(Err(ZalacznikBlad::Wewnetrzny)) | Err(_) => return blad_wewnetrzny(),
    };
    let tekst_wiad = match body.get("message") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let message = hq_hq_core::compose_message(&tekst_wiad, &attachments);
    if message.is_empty() {
        return detail(400, PUSTA_WIADOMOSC);
    }
    let images_vals = match obrazy_z(body.get("images")) {
        Ok(v) => v,
        Err(_) => return blad_wewnetrzny(),
    };
    let mut images: Vec<String> = Vec::new();
    for u in images_vals {
        if let Value::String(s) = u
            && (s.starts_with("data:image/png;")
                || s.starts_with("data:image/jpeg;")
                || s.starts_with("data:image/webp;")
                || s.starts_with("data:image/gif;"))
        {
            images.push(s);
        }
    }
    let suma: usize = images.iter().map(|u| u.chars().count()).sum();
    if suma > OBRAZY_MAKS_ZNAKOW {
        return detail(413, "Obrazy są za duże (razem ponad ~6 MB). Wyślij mniej naraz.");
    }
    let payload = if images.is_empty() {
        Value::String(message.clone())
    } else {
        let mut lista = Vec::with_capacity(images.len() + 1);
        let mut tekst = Map::new();
        tekst.insert("type".to_owned(), Value::String("text".to_owned()));
        tekst.insert("text".to_owned(), Value::String(message.clone()));
        lista.push(Value::Object(tekst));
        for u in &images {
            let mut img = Map::new();
            img.insert("type".to_owned(), Value::String("image_url".to_owned()));
            let mut url = Map::new();
            url.insert("url".to_owned(), Value::String(u.clone()));
            img.insert("image_url".to_owned(), Value::Object(url));
            lista.push(Value::Object(img));
        }
        Value::Array(lista)
    };
    let cialo_gateway = json!({"message": payload});
    let Some(autoryzacja) = stan.brama.autoryzacja(&name) else {
        return detail(
            503,
            &format!("Profil {name} nie ma API_SERVER_KEY. Uruchom deploy (install-fleet go generuje)."),
        );
    };
    let base = bazowy_profilu(&stan.brama, &name);
    let klient = match reqwest::Client::builder()
        .use_rustls_tls()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .build()
    {
        Ok(k) => k,
        Err(_) => return blad_wewnetrzny(),
    };
    let sid = match zapewnij_sesje(&stan, &klient, &name, &base, &autoryzacja).await {
        Ok(s) => s,
        Err(odp) => return odp,
    };
    let klient_strumienia = klient.clone();
    let url_strumienia = format!("{base}/api/sessions/{sid}/chat/stream");
    let name2 = name.clone();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Bytes>();
    let nasluchuje = AtomicBool::new(true);
    tokio::spawn(async move {
        match klient_strumienia
            .post(url_strumienia.as_str())
            .header("authorization", autoryzacja.as_str())
            .header("accept", "text/event-stream")
            .json(&cialo_gateway)
            .send()
            .await
        {
            Ok(mut odp) => {
                let status = odp.status().as_u16();
                if status >= 300 {
                    match odp.bytes().await {
                        Ok(bajty) => {
                            wyslij_ramke(&tx, &nasluchuje, ramka_bledu(&api_error(status, &bajty, &name2)));
                        }
                        Err(e) => {
                            let msg = format!("Gateway: {}", opis_bledu_httpx(&e));
                            wyslij_ramke(&tx, &nasluchuje, ramka_bledu(&msg));
                        }
                    }
                } else {
                    loop {
                        match odp.chunk().await {
                            Ok(Some(chunk)) => {
                                wyslij_ramke(&tx, &nasluchuje, chunk);
                            }
                            Ok(None) => break,
                            Err(e) => {
                                let msg = format!("Gateway: {}", opis_bledu_httpx(&e));
                                wyslij_ramke(&tx, &nasluchuje, ramka_bledu(&msg));
                                break;
                            }
                        }
                    }
                }
            }
            Err(e) => {
                let msg = format!("Gateway: {}", opis_bledu_httpx(&e));
                wyslij_ramke(&tx, &nasluchuje, ramka_bledu(&msg));
            }
        }
    });
    let strumien = async_stream::stream! {
        while let Some(chunk) = rx.recv().await {
            yield Ok::<Bytes, std::io::Error>(chunk);
        }
    };
    let mut odp = Response::new(Body::from_stream(strumien));
    *odp.status_mut() = StatusCode::OK;
    let naglowki = odp.headers_mut();
    naglowki.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    naglowki.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    naglowki.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    match HeaderValue::from_str(&sid) {
        Ok(v) => {
            naglowki.insert(HeaderName::from_static("x-jarvo-hq-session"), v);
        }
        Err(_) => return blad_wewnetrzny(),
    }
    odp
}

// ------------------------------------------------------------------------------------------- GET /diag/profil

fn parsuj_float_pydantic(tekst: &str) -> Option<f64> {
    let t = tekst.trim();
    if t.is_empty() {
        return None;
    }
    let b = t.as_bytes();
    let znak_ujemny = b.first() == Some(&b'-');
    let i = if matches!(b.first().copied(), Some(b'+' | b'-')) {
        1
    } else {
        0
    };
    let reszta = &t[i..];
    if reszta.eq_ignore_ascii_case("inf") || reszta.eq_ignore_ascii_case("infinity") {
        return Some(if znak_ujemny { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    if reszta.eq_ignore_ascii_case("nan") {
        return Some(f64::NAN);
    }
    let mut cyfry = 0usize;
    let mut kropka = false;
    let mut wykladnik = false;
    let mut j = i;
    while j < b.len() {
        match b[j] {
            b'0'..=b'9' => {
                cyfry += 1;
                j += 1;
            }
            b'.' if !kropka && !wykladnik => {
                kropka = true;
                j += 1;
            }
            b'e' | b'E' if !wykladnik && cyfry > 0 => {
                wykladnik = true;
                j += 1;
                if j < b.len() && matches!(b[j], b'+' | b'-') {
                    j += 1;
                }
                if j >= b.len() || !b[j].is_ascii_digit() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    if cyfry == 0 {
        return None;
    }
    let znak = if i == 1 { &t[..1] } else { "" };
    let (mantysa, wykl) = match reszta.find(['e', 'E']) {
        Some(pos) => (&reszta[..pos], Some(&reszta[pos..])),
        None => (reszta, None),
    };
    let mut normal = String::with_capacity(t.len() + 2);
    normal.push_str(znak);
    if let Some(bez) = mantysa.strip_prefix('.') {
        normal.push_str("0.");
        normal.push_str(bez);
    } else if let Some(bez) = mantysa.strip_suffix('.') {
        normal.push_str(bez);
        normal.push_str(".0");
    } else {
        normal.push_str(mantysa);
    }
    if let Some(w) = wykl {
        normal.push_str(w);
    }
    normal.parse::<f64>().ok()
}

fn odpowiedz_walidacji_float(pole: &str, wartosc: &str) -> Response {
    let mut element = Map::new();
    element.insert("type".to_owned(), Value::String("float_parsing".to_owned()));
    element.insert(
        "loc".to_owned(),
        Value::Array(vec![Value::String("query".to_owned()), Value::String(pole.to_owned())]),
    );
    element.insert("msg".to_owned(), Value::String(MSG_FLOAT.to_owned()));
    element.insert("input".to_owned(), Value::String(wartosc.to_owned()));
    let mut cialo = Map::new();
    cialo.insert("detail".to_owned(), Value::Array(vec![Value::Object(element)]));
    crate::odpowiedz_json(422, &Value::Object(cialo))
}

fn py_max(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

fn py_min(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

fn biezacy_tid() -> Option<u32> {
    let link = std::fs::read_link("/proc/thread-self").ok()?;
    let s = link.to_string_lossy();
    s.rsplit('/').next()?.parse().ok()
}

fn stat_ticks(sciezka: &Path) -> Option<i64> {
    let tekst = std::fs::read_to_string(sciezka).ok()?;
    let koniec = tekst.rfind(')')?;
    let reszta = &tekst[koniec + 1..];
    let pola: Vec<&str> = reszta.split_whitespace().collect();
    let utime: i64 = pola.get(11)?.parse().ok()?;
    let stime: i64 = pola.get(12)?.parse().ok()?;
    Some(utime + stime)
}

fn lista_watkow() -> Option<Vec<(u32, String, i64)>> {
    let mut wynik = Vec::new();
    for wpis in std::fs::read_dir("/proc/self/task").ok()? {
        let Ok(wpis) = wpis else { continue };
        let tid: u32 = match wpis.file_name().to_string_lossy().parse() {
            Ok(v) => v,
            Err(_) => continue,
        };
        let stat = wpis.path().join("stat");
        let Some(ticks) = stat_ticks(&stat) else { continue };
        let comm = std::fs::read_to_string(wpis.path().join("comm"))
            .unwrap_or_default()
            .trim_end_matches(['\n', '\r'])
            .to_owned();
        wynik.push((tid, comm, ticks));
    }
    Some(wynik)
}

fn probkuj(sekundy: f64) -> Value {
    let odstep = 0.01f64;
    let ja = biezacy_tid();
    let zegary = cfg!(target_os = "linux") && ja.is_some() && stat_ticks(Path::new("/proc/self/stat")).is_some();
    let mut poprzedni: HashMap<u32, i64> = HashMap::new();
    let mut watki: Vec<(String, f64)> = Vec::new();
    let mut indeks: HashMap<String, usize> = HashMap::new();
    let mut probki: u64 = 0;
    let start_cpu = stat_ticks(Path::new("/proc/self/stat"));
    let start = Instant::now();
    let czas = py_max(0.1, sekundy);
    let koniec = start + Duration::from_secs_f64(if czas.is_finite() && czas > 0.0 { czas } else { 0.1 });
    while Instant::now() < koniec || probki < 2 {
        if zegary
            && let Some(ja) = ja
            && let Some(lista) = lista_watkow()
        {
            for (tid, nazwa, ticks) in lista {
                if tid == ja {
                    continue;
                }
                let wczesniej = poprzedni.get(&tid).copied().unwrap_or(ticks);
                poprzedni.insert(tid, ticks);
                let waga_ticks = ticks - wczesniej;
                if waga_ticks <= 0 {
                    continue;
                }
                let waga = waga_ticks as f64 / 100.0;
                let i = match indeks.get(&nazwa) {
                    Some(&i) => i,
                    None => {
                        let i = watki.len();
                        indeks.insert(nazwa.clone(), i);
                        watki.push((nazwa.clone(), 0.0));
                        i
                    }
                };
                watki[i].1 += waga;
            }
        }
        probki += 1;
        std::thread::sleep(Duration::from_secs_f64(odstep));
    }
    let sciana = (Instant::now() - start).as_secs_f64().max(1e-9);
    let proc = |s: f64| zaokraglij(100.0 * s / sciana, 2);
    let cpu_proc = match (start_cpu, stat_ticks(Path::new("/proc/self/stat"))) {
        (Some(a), Some(b)) => proc(((b - a) as f64) / 100.0),
        _ => 0.0,
    };
    watki.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let watki_val: Vec<Value> = watki
        .into_iter()
        .take(25)
        .map(|(nazwa, s)| {
            let mut m = Map::new();
            m.insert("nazwa".to_owned(), Value::String(nazwa));
            m.insert("cpu_proc".to_owned(), liczba_f64(proc(s)));
            Value::Object(m)
        })
        .collect();
    let mut out = Map::new();
    out.insert("sekundy".to_owned(), liczba_f64(zaokraglij(sciana, 2)));
    out.insert("probki".to_owned(), Value::from(probki));
    out.insert(
        "zrodlo".to_owned(),
        Value::String(if zegary { "zegar-watku" } else { "probki" }.to_owned()),
    );
    out.insert("cpu_procesu_proc".to_owned(), liczba_f64(cpu_proc));
    out.insert("watki".to_owned(), Value::Array(watki_val));
    out.insert("stosy".to_owned(), Value::Array(Vec::new()));
    out.insert("funkcje".to_owned(), Value::Array(Vec::new()));
    Value::Object(out)
}

async fn diag_profil(State(stan): State<Stan>, request: Request) -> Response {
    let mut wartosc: Option<String> = None;
    for (k, v) in form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes()) {
        if k.as_ref() == "sekundy" {
            wartosc = Some(v.into_owned());
        }
    }
    let sekundy = match wartosc {
        None => 10.0,
        Some(s) => match parsuj_float_pydantic(&s) {
            Some(v) => v,
            None => return odpowiedz_walidacji_float("sekundy", &s),
        },
    };
    let sekundy = py_min(py_max(sekundy, 1.0), 60.0);
    let zamek = Arc::clone(&stan.profil_zamek);
    let _guard = zamek.lock().await;
    let wynik = tokio::task::spawn_blocking(move || probkuj(sekundy)).await;
    match wynik {
        Ok(v) => crate::odpowiedz_json(200, &v),
        Err(_) => blad_wewnetrzny(),
    }
}

// ------------------------------------------------------------------------------------------- REAKTOR lokalny

const HIST_MAKS: usize = 120;

static BLAD_BACKENDU_RE: LazyLock<BytesRegex> = LazyLock::new(|| {
    BytesRegex::new(concat!(
        r"(?i)insufficient memory|kiogpucommandbuffercallbackerroroutofmemory|",
        r"command buffer[^\r\n]*failed|backend is in error state|compute error|",
        r"failed to allocate|out of memory|outofdevicememory|",
        r"device memory allocation[^\r\n]*failed|mlx_lm\.server generation thread died|",
        r"metal[^\r\n]*memory|memory limit"
    ))
    .expect("wzorzec błędu backendu")
});
static MLX_PP_RE: LazyLock<BytesRegex> = LazyLock::new(|| {
    BytesRegex::new(r"Prompt processing progress:\s*([0-9]+)\s*/\s*([0-9]+)").expect("wzorzec postępu MLX")
});
static MLX_TS_RE: LazyLock<BytesRegex> = LazyLock::new(|| {
    BytesRegex::new(r"^([0-9]{4})-([0-9]{2})-([0-9]{2})[ T]([0-9]{2}):([0-9]{2}):([0-9]{2})(?:[,.]([0-9]{1,6}))?")
        .expect("wzorzec daty MLX")
});
static MLX_GEN_RE: LazyLock<BytesRegex> = LazyLock::new(|| {
    BytesRegex::new(r"(?i)Generation:\s*([0-9]+)\s*tokens?,\s*([0-9]+(?:\.[0-9]+)?)\s*tokens[- ]per[- ]sec")
        .expect("wzorzec generowania MLX")
});
static MLX_PROMPT_RE: LazyLock<BytesRegex> = LazyLock::new(|| {
    BytesRegex::new(r"(?i)Prompt:\s*([0-9]+)\s*tokens?,\s*([0-9]+(?:\.[0-9]+)?)\s*tokens[- ]per[- ]sec")
        .expect("wzorzec promptu MLX")
});

fn znajdz(tekst: &[u8], wzor: &[u8]) -> Option<usize> {
    if wzor.is_empty() {
        return Some(0);
    }
    tekst.windows(wzor.len()).position(|w| w == wzor)
}

fn ma(ln: &[u8], wzor: &[u8]) -> bool {
    znajdz(ln, wzor).is_some()
}

fn po<'a>(tekst: &'a [u8], pocz: &[u8], kon: &[u8]) -> Option<&'a [u8]> {
    let i = znajdz(tekst, pocz)?;
    let reszta = &tekst[i + pocz.len()..];
    let j = znajdz(reszta, kon)?;
    Some(&reszta[..j])
}

fn po_str<'a>(tekst: &'a str, pocz: &str, kon: &str) -> Option<&'a str> {
    let i = tekst.find(pocz)?;
    let reszta = &tekst[i + pocz.len()..];
    let j = reszta.find(kon)?;
    Some(&reszta[..j])
}

fn czas_z_linii_mlx(ln: &[u8]) -> Option<f64> {
    let start = ln.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(ln.len());
    let przyciete = &ln[start..];
    let caps = MLX_TS_RE.captures(przyciete)?;
    let liczba = |i: usize| -> Option<i64> {
        let m = caps.get(i)?;
        std::str::from_utf8(m.as_bytes()).ok()?.parse().ok()
    };
    let rok = i32::try_from(liczba(1)?).ok()?;
    let mies = u32::try_from(liczba(2)?).ok()?;
    let dzien = u32::try_from(liczba(3)?).ok()?;
    let godz = u32::try_from(liczba(4)?).ok()?;
    let min = u32::try_from(liczba(5)?).ok()?;
    let sek = u32::try_from(liczba(6)?).ok()?;
    let us: u32 = match caps.get(7) {
        Some(m) => {
            let s = std::str::from_utf8(m.as_bytes()).ok()?;
            let mut s = s.to_owned();
            while s.len() < 6 {
                s.push('0');
            }
            s[..6].parse().ok()?
        }
        None => 0,
    };
    let data = NaiveDate::from_ymd_opt(rok, mies, dzien)?;
    let czas = NaiveTime::from_hms_micro_opt(godz, min, sek, us)?;
    let naiwny = data.and_time(czas);
    match Local.from_local_datetime(&naiwny).earliest() {
        Some(dt) => Some(dt.timestamp() as f64 + dt.timestamp_subsec_micros() as f64 / 1_000_000.0),
        None => Some(naiwny.and_utc().timestamp() as f64 + us as f64 / 1_000_000.0),
    }
}

fn tps(ln: &[u8]) -> Option<f64> {
    let i = znajdz(ln, b"(")?;
    let reszta = &ln[i + 1..];
    let j = znajdz(reszta, b",")?;
    let reszta2 = &reszta[j + 1..];
    let k = znajdz(reszta2, b"tokens per second")?;
    let tekst = std::str::from_utf8(&reszta2[..k]).ok()?;
    parsuj::<f64>(tekst)
}

fn zadanie(ln: &[u8]) -> Option<i64> {
    let i = znajdz(ln, b"task ")?;
    let reszta = &ln[i + 5..];
    let j = znajdz(reszta, b"|")?;
    let tekst = std::str::from_utf8(&reszta[..j]).ok()?;
    parsuj::<i64>(tekst)
}

fn nazwa_modelu(sciezka: &str) -> String {
    let zamienione = sciezka.replace('\\', "/");
    let oczyszczona = zamienione.trim_end_matches('/');
    let nazwa = oczyszczona.rsplit('/').next().unwrap_or("");
    if nazwa.to_lowercase().ends_with(".gguf") {
        nazwa[..nazwa.len() - 5].to_owned()
    } else {
        nazwa.to_owned()
    }
}

fn pierwszy_apostrof(ln: &[u8]) -> Option<&[u8]> {
    let i = znajdz(ln, b"'")?;
    let reszta = &ln[i + 1..];
    match znajdz(reszta, b"'") {
        Some(j) => Some(&reszta[..j]),
        None => Some(reszta),
    }
}

fn czytaj_poczatek(sciezka: &Path, bajty: usize) -> Vec<u8> {
    let Ok(mut plik) = std::fs::File::open(sciezka) else {
        return Vec::new();
    };
    let mut dane = Vec::new();
    let _ = Read::by_ref(&mut plik).take(bajty as u64).read_to_end(&mut dane);
    dane
}

#[derive(Clone)]
struct SlotWiersz {
    task: Option<i64>,
    busy: bool,
    n_decoded: i64,
    n_pp: i64,
    n_prompt_total: i64,
}

fn int_z_wartosci(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => parsuj::<i64>(s),
        _ => None,
    }
}

fn parsuj_slots(lista: &[Value]) -> Vec<SlotWiersz> {
    let mut wynik = Vec::new();
    for s in lista {
        let Some(obj) = s.as_object() else {
            continue;
        };
        let nt0 = match obj.get("next_token") {
            Some(Value::Array(a)) if !a.is_empty() => match a.first() {
                Some(Value::Object(m)) => Some(m),
                _ => None,
            },
            _ => None,
        };
        let task = obj.get("id_task").and_then(int_z_wartosci);
        let busy = obj.get("is_processing").is_some_and(prawdziwa);
        let nd = nt0
            .and_then(|m| m.get("n_decoded"))
            .filter(|v| prawdziwa(v))
            .and_then(int_z_wartosci)
            .unwrap_or(0);
        let npp = obj
            .get("n_prompt_tokens_processed")
            .filter(|v| prawdziwa(v))
            .and_then(int_z_wartosci)
            .unwrap_or(0);
        let npt = obj
            .get("n_prompt_tokens")
            .filter(|v| prawdziwa(v))
            .and_then(int_z_wartosci)
            .unwrap_or(0);
        wynik.push(SlotWiersz {
            task,
            busy,
            n_decoded: nd,
            n_pp: npp,
            n_prompt_total: npt,
        });
    }
    wynik
}

struct LlamaLog {
    path: Option<PathBuf>,
    real: Option<PathBuf>,
    pos: u64,
    part: Vec<u8>,
    mtime: f64,
    model: Option<String>,
    stopped: bool,
    backend_error: Option<String>,
    log_phase: &'static str,
    launch_ts: f64,
    n_gen: Option<i64>,
    rate: Option<f64>,
    rate_t: f64,
    last_prompt: Option<f64>,
    last_prompt_n: Option<i64>,
    last_prompt_est: bool,
    last_eval: Option<f64>,
    prefill_rate: Option<f64>,
    prefill_n: Option<i64>,
    prefill_total: Option<i64>,
    prefill_progress: Option<f64>,
    prefill_ts: f64,
    prefill_task: Option<i64>,
    pp_first: Option<(i64, f64, f64)>,
    eta: Option<f64>,
    sl_t: f64,
    sl_phase: Option<&'static str>,
    sl_rate: Option<f64>,
    sl_task: Option<i64>,
    sl_hist: VecDeque<(f64, i64)>,
    sl_n: Option<i64>,
    sl_prefill_n: Option<i64>,
    sl_prefill_total: Option<i64>,
    sl_prefill_progress: Option<f64>,
    sl_zajete: i64,
    mlx_mode: bool,
    mlx_pp_first: Option<(i64, f64)>,
    mlx_total: Option<i64>,
    mlx_last_ev_ts: f64,
    mlx_pp_dt: f64,
    mlx_czas_zdarzenia: Option<f64>,
    mlx_pp_dt_logu: f64,
}

impl LlamaLog {
    fn nowy(path: Option<PathBuf>) -> Self {
        Self {
            path,
            real: None,
            pos: 0,
            part: Vec::new(),
            mtime: 0.0,
            model: None,
            stopped: false,
            backend_error: None,
            log_phase: "idle",
            launch_ts: 0.0,
            n_gen: None,
            rate: None,
            rate_t: 0.0,
            last_prompt: None,
            last_prompt_n: None,
            last_prompt_est: false,
            last_eval: None,
            prefill_rate: None,
            prefill_n: None,
            prefill_total: None,
            prefill_progress: None,
            prefill_ts: 0.0,
            prefill_task: None,
            pp_first: None,
            eta: None,
            sl_t: 0.0,
            sl_phase: None,
            sl_rate: None,
            sl_task: None,
            sl_hist: VecDeque::new(),
            sl_n: None,
            sl_prefill_n: None,
            sl_prefill_total: None,
            sl_prefill_progress: None,
            sl_zajete: 0,
            mlx_mode: false,
            mlx_pp_first: None,
            mlx_total: None,
            mlx_last_ev_ts: 0.0,
            mlx_pp_dt: 0.0,
            mlx_czas_zdarzenia: None,
            mlx_pp_dt_logu: 0.0,
        }
    }

    fn ustaw_sciezke(&mut self, sciezka: Option<PathBuf>) {
        self.path = sciezka;
    }

    fn poll(&mut self) {
        let Some(path) = self.path.clone() else {
            self.real = None;
            return;
        };
        let real = match std::fs::canonicalize(&path) {
            Ok(p) => p,
            Err(_) => {
                self.real = None;
                return;
            }
        };
        let meta = match std::fs::metadata(&real) {
            Ok(m) => m,
            Err(_) => {
                self.real = None;
                return;
            }
        };
        let size = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let mut fresh = true;
        let zmiana_pliku = self.real.as_ref() != Some(&real);
        if zmiana_pliku || size < self.pos {
            self.real = Some(real.clone());
            self.pos = size.saturating_sub(256 * 1024);
            self.part.clear();
            self.backend_error = None;
            if zmiana_pliku {
                self.last_prompt = None;
                self.last_prompt_n = None;
                self.last_prompt_est = false;
                self.last_eval = None;
                self.mlx_mode = false;
                self.mlx_last_ev_ts = 0.0;
                self.mlx_pp_dt = 0.0;
            }
            self.mlx_czas_zdarzenia = None;
            self.mlx_pp_dt_logu = 0.0;
            fresh = false;
            let poczatek = czytaj_poczatek(&real, 16384);
            for ln in poczatek.split(|&b| b == b'\n') {
                if ma(ln, b"loading model") {
                    self.line(ln, false);
                }
            }
        }
        self.mtime = mtime;
        if size <= self.pos {
            return;
        }
        if size - self.pos > 4 * 1024 * 1024 {
            self.pos = size.saturating_sub(256 * 1024);
            self.part.clear();
        }
        let mut plik = match std::fs::File::open(&real) {
            Ok(f) => f,
            Err(_) => return,
        };
        if plik.seek(SeekFrom::Start(self.pos)).is_err() {
            return;
        }
        let limit = size - self.pos;
        let mut dane = Vec::new();
        if Read::by_ref(&mut plik).take(limit).read_to_end(&mut dane).is_err() {
            return;
        }
        self.pos += dane.len() as u64;
        let mut wszystkie = std::mem::take(&mut self.part);
        wszystkie.extend_from_slice(&dane);
        let mut linie: Vec<&[u8]> = wszystkie.split(|&b| b == b'\n').collect();
        let ostatnia = linie.pop().unwrap_or(&[]);
        self.part = ostatnia.to_vec();
        for ln in linie {
            self.line(ln, fresh);
        }
        if !fresh
            && self.mlx_mode
            && (self.log_phase == "prefill" || self.log_phase == "decode")
            && self.mlx_last_ev_ts == 0.0
        {
            let okno = if self.log_phase == "prefill" {
                let a = py_max(10.0, 3.0 * self.mlx_pp_dt_logu);
                let b = py_max(a, 60.0);
                py_min(900.0, b)
            } else {
                10.0
            };
            let wiek = self
                .mlx_czas_zdarzenia
                .filter(|ts| *ts != 0.0)
                .map(|ts| czas_epoch() - ts);
            if wiek.is_none_or(|w| w > okno) {
                self.przejdz_do_spoczynku(false);
            } else if let Some(w) = wiek {
                let w = w.max(0.0);
                self.mlx_last_ev_ts = (teraz_mono() - w).max(1e-6);
                self.mlx_pp_dt = self.mlx_pp_dt_logu;
            }
        }
    }

    fn line(&mut self, ln: &[u8], fresh: bool) {
        let now = if fresh { teraz_mono() } else { 0.0 };
        if ma(ln, b"nadzorca: start llama") {
            self.backend_error = None;
            self.stopped = false;
            return;
        }
        if BLAD_BACKENDU_RE.is_match(ln) {
            let tekst = String::from_utf8_lossy(ln);
            let slowa: Vec<&str> = tekst
                .split(|c: char| system::py_isspace(c))
                .filter(|s| !s.is_empty())
                .collect();
            let oczyszczony = slowa.join(" ");
            let skrocony: String = oczyszczony.chars().take(200).collect();
            self.backend_error = Some(skrocony);
            self.stopped = false;
            self.log_phase = "error";
            return;
        }
        if ma(ln, b"prompt processing") && ma(ln, b"n_tokens =") && ma(ln, b"progress =") {
            self.prefill_line(ln, now);
            return;
        }
        if ma(ln, b"Prompt processing progress:") {
            self.mlx_prefill_line(ln, now);
            return;
        }
        if ma(ln, b"Prompt Cache:") {
            self.mlx_mode = true;
            self.stopped = false;
            self.backend_error = None;
            self.log_phase = "prefill";
            let czas = czas_z_linii_mlx(ln);
            self.launch_ts = czas.filter(|v| *v != 0.0).unwrap_or(now);
            self.mlx_czas_zdarzenia = czas;
            self.prefill_rate = None;
            self.prefill_n = None;
            self.prefill_total = None;
            self.prefill_progress = None;
            self.eta = None;
            self.mlx_pp_first = None;
            self.mlx_total = None;
            if fresh {
                self.prefill_ts = now;
                self.mlx_last_ev_ts = now;
            }
            return;
        }
        if ma(ln, b"Starting httpd at ") {
            self.mlx_mode = true;
            self.backend_error = None;
            self.stopped = false;
            self.przejdz_do_spoczynku(fresh);
            return;
        }
        if ma(ln, b"Starting stream:") || ma(ln, b"Starting completion:") {
            self.mlx_mode = true;
            self.backend_error = None;
            self.stopped = false;
            self.rozpocznij_dekodowanie();
            let czas = czas_z_linii_mlx(ln);
            self.mlx_czas_zdarzenia = czas;
            if fresh {
                self.mlx_last_ev_ts = now;
                self.rate_t = now;
            }
            return;
        }
        if MLX_GEN_RE.is_match(ln) {
            if let Some(caps) = MLX_GEN_RE.captures(ln) {
                let n = caps
                    .get(1)
                    .and_then(|m| std::str::from_utf8(m.as_bytes()).ok())
                    .and_then(|s| s.parse::<i64>().ok());
                let v = caps
                    .get(2)
                    .and_then(|m| std::str::from_utf8(m.as_bytes()).ok())
                    .and_then(|s| s.parse::<f64>().ok());
                if let (Some(n), Some(v)) = (n, v) {
                    self.mlx_mode = true;
                    self.n_gen = Some(n);
                    self.rate = Some(v);
                    self.last_eval = Some(v);
                    self.backend_error = None;
                    self.fresh(fresh);
                    self.mlx_czas_zdarzenia = czas_z_linii_mlx(ln);
                    if fresh {
                        self.mlx_last_ev_ts = now;
                    }
                    self.rozpocznij_dekodowanie();
                }
            }
            return;
        }
        if MLX_PROMPT_RE.is_match(ln) {
            if let Some(caps) = MLX_PROMPT_RE.captures(ln) {
                let n = caps
                    .get(1)
                    .and_then(|m| std::str::from_utf8(m.as_bytes()).ok())
                    .and_then(|s| s.parse::<i64>().ok());
                let v = caps
                    .get(2)
                    .and_then(|m| std::str::from_utf8(m.as_bytes()).ok())
                    .and_then(|s| s.parse::<f64>().ok());
                if let (Some(n), Some(v)) = (n, v) {
                    self.mlx_mode = true;
                    self.last_prompt_n = Some(n);
                    self.last_prompt = Some(v);
                    self.last_prompt_est = false;
                }
            }
            return;
        }
        if ma(ln, b"n_gen =") && ma(ln, b"tg_3s =") {
            let s = String::from_utf8_lossy(ln).into_owned();
            let n = po_str(&s, "n_gen =", ",").and_then(parsuj::<i64>);
            let rate = po_str(&s, "tg_3s =", "t/s").and_then(parsuj::<f64>);
            if let (Some(n), Some(rate)) = (n, rate) {
                self.n_gen = Some(n);
                self.rate = Some(rate);
                self.backend_error = None;
                self.fresh(fresh);
                self.rozpocznij_dekodowanie();
            }
            return;
        }
        if ma(ln, b"prompt eval time") {
            if let Some(v) = tps(ln) {
                self.last_prompt = Some(v);
                self.last_prompt_est = false;
                if let Some(reszta) = po(ln, b"/", b"tokens")
                    && let Some(n) = std::str::from_utf8(reszta).ok().and_then(parsuj::<i64>)
                {
                    self.last_prompt_n = Some(n);
                }
            }
            return;
        }
        if ma(ln, b"eval time") && ma(ln, b"tokens per second") {
            if let Some(v) = tps(ln) {
                self.last_eval = Some(v);
                self.rate = Some(v);
                self.backend_error = None;
                self.fresh(fresh);
                if let Some(reszta) = po(ln, b"/", b"tokens")
                    && let Some(n) = std::str::from_utf8(reszta).ok().and_then(parsuj::<i64>)
                {
                    self.n_gen = Some(n);
                }
            }
            return;
        }
        if ma(ln, b"launch_slot_") {
            self.stopped = false;
            self.log_phase = "prefill";
            self.launch_ts = now;
            self.prefill_rate = None;
            self.prefill_n = None;
            self.prefill_total = None;
            self.prefill_progress = None;
            self.eta = None;
            self.pp_first = None;
            if fresh {
                self.slots_reset();
            }
            return;
        }
        if ma(ln, b"slot      release") || ma(ln, b"stop processing") {
            self.przejdz_do_spoczynku(fresh);
            return;
        }
        if ma(ln, b"loading model") {
            if let Some(reszta) = pierwszy_apostrof(ln) {
                self.model = Some(nazwa_modelu(&String::from_utf8_lossy(reszta)));
            }
            self.last_prompt = None;
            self.last_prompt_n = None;
            self.last_prompt_est = false;
            self.backend_error = None;
            self.stopped = false;
            return;
        }
        if ma(ln, b"cleaning up before exit") {
            self.przejdz_do_spoczynku(fresh);
            self.backend_error = None;
            self.stopped = true;
        }
    }

    fn mlx_prefill_line(&mut self, ln: &[u8], now: f64) {
        let Some(caps) = MLX_PP_RE.captures(ln) else {
            return;
        };
        let Some(a) = caps
            .get(1)
            .and_then(|m| std::str::from_utf8(m.as_bytes()).ok())
            .and_then(|s| s.parse::<i64>().ok())
        else {
            return;
        };
        let Some(b) = caps
            .get(2)
            .and_then(|m| std::str::from_utf8(m.as_bytes()).ok())
            .and_then(|s| s.parse::<i64>().ok())
        else {
            return;
        };
        if b <= 0 {
            return;
        }
        self.mlx_mode = true;
        self.stopped = false;
        self.backend_error = None;
        let t_linii = czas_z_linii_mlx(ln);
        let t_ev = t_linii.filter(|v| *v != 0.0).unwrap_or(now);
        let nowy_prompt = self.mlx_total != Some(b)
            || self.mlx_pp_first.is_none()
            || self.prefill_n.is_some_and(|poprzednie| a < poprzednie);
        if nowy_prompt {
            self.mlx_pp_dt_logu = 0.0;
        } else if let (Some(tl), Some(poprz)) = (t_linii, self.mlx_czas_zdarzenia)
            && tl != 0.0
            && poprz != 0.0
            && now == 0.0
            && tl > poprz
        {
            self.mlx_pp_dt_logu = tl - poprz;
        }
        self.mlx_czas_zdarzenia = t_linii;
        if nowy_prompt {
            self.mlx_total = Some(b);
            self.mlx_pp_first = Some((a, t_ev));
            self.prefill_rate = None;
            if self.launch_ts != 0.0 && t_ev != 0.0 && t_ev > self.launch_ts && a > 0 {
                let r = a as f64 / (t_ev - self.launch_ts);
                if r > 0.0 {
                    self.prefill_rate = Some(r);
                }
            }
        } else if let Some((a0, t0)) = self.mlx_pp_first
            && t_ev != 0.0
            && t0 != 0.0
            && t_ev > t0
            && a > a0
        {
            let r = (a - a0) as f64 / (t_ev - t0);
            if r > 0.0 {
                self.prefill_rate = Some(r);
            }
        }
        self.prefill_n = Some(a);
        self.prefill_total = Some(b);
        self.prefill_progress = Some(((a as f64) / (b as f64)).min(1.0));
        if now != 0.0 {
            self.prefill_ts = now;
            self.mlx_pp_dt = if !nowy_prompt && self.mlx_last_ev_ts != 0.0 {
                now - self.mlx_last_ev_ts
            } else {
                0.0
            };
            self.mlx_last_ev_ts = now;
        }
        if let Some(r) = self.prefill_rate.filter(|r| *r > 0.0) {
            if a < b {
                self.eta = Some(((b - a) as f64 / r).max(0.0));
            } else {
                self.eta = None;
            }
        } else {
            self.eta = None;
        }
        if a >= b {
            self.last_prompt_n = Some(a);
            if let Some(r) = self.prefill_rate.filter(|r| *r > 0.0) {
                self.last_prompt = Some(r);
                self.last_prompt_est = true;
            }
            self.rozpocznij_dekodowanie();
            if now != 0.0 {
                self.rate_t = now;
            }
        } else {
            self.log_phase = "prefill";
        }
    }

    fn prefill_line(&mut self, ln: &[u8], now: f64) {
        let s = String::from_utf8_lossy(ln).into_owned();
        let Some(n) = po_str(&s, "n_tokens =", ",").and_then(parsuj::<i64>) else {
            return;
        };
        let Some(p) = po_str(&s, "progress =", ",").and_then(parsuj::<f64>) else {
            return;
        };
        let Some(t) = po_str(&s, ", t =", "s /").and_then(parsuj::<f64>) else {
            return;
        };
        let Some(r) = po_str(&s, "s /", "tokens per second").and_then(parsuj::<f64>) else {
            return;
        };
        let task = zadanie(ln);
        if task != self.prefill_task || self.pp_first.is_none() {
            self.prefill_task = task;
            self.pp_first = Some((n, p, t));
        }
        self.stopped = false;
        self.log_phase = "prefill";
        self.prefill_n = Some(n);
        self.prefill_progress = Some(p);
        self.prefill_rate = Some(r);
        if now != 0.0 {
            self.prefill_ts = now;
        }
        let (n0, p0, t0) = self.pp_first.unwrap_or((n, p, t));
        self.eta = None;
        if p - p0 >= 0.05 && n > n0 {
            let zostalo = ((1.0 - p) * (n - n0) as f64 / (p - p0)).max(0.0);
            self.prefill_total = Some(n.max((n as f64 + zostalo).round_ties_even() as i64));
            if r > 0.0 && t > t0 {
                let tempo = (n - n0) as f64 / (t - t0);
                if tempo != 0.0 {
                    self.eta = Some(zostalo / tempo);
                }
            }
        } else if p > 0.0 {
            let total = (n as f64 / p).round_ties_even() as i64;
            self.prefill_total = Some(n.max(total));
            if p < 1.0 && r > 0.0 {
                let total = self.prefill_total.unwrap_or(n);
                self.eta = Some(((total - n) as f64 / r).max(0.0));
            }
        } else {
            self.prefill_total = None;
        }
    }

    fn fresh(&mut self, fresh: bool) {
        if fresh {
            self.rate_t = teraz_mono();
        }
    }

    fn rozpocznij_dekodowanie(&mut self) {
        if self.log_phase == "prefill"
            && let Some(r) = self.prefill_rate.filter(|r| *r != 0.0)
        {
            self.last_prompt = Some(r);
            self.last_prompt_n = self.prefill_n;
            self.last_prompt_est = true;
        }
        self.log_phase = "decode";
    }

    fn przejdz_do_spoczynku(&mut self, fresh: bool) {
        self.log_phase = "idle";
        self.mlx_pp_dt_logu = 0.0;
        self.prefill_n = None;
        self.prefill_total = None;
        self.prefill_progress = None;
        self.eta = None;
        if fresh {
            self.rate_t = 0.0;
            self.slots_reset();
        }
    }

    fn slots_reset(&mut self) {
        self.sl_t = teraz_mono();
        self.sl_phase = None;
        self.sl_rate = None;
        self.sl_prefill_n = None;
        self.sl_prefill_total = None;
        self.sl_prefill_progress = None;
    }

    fn slots_fresh(&self) -> bool {
        self.sl_phase.is_some() && teraz_mono() - self.sl_t < 2.0
    }

    fn phase(&self) -> &'static str {
        if self.stopped {
            return "idle";
        }
        if self.backend_error.is_some() {
            return "error";
        }
        if self.slots_fresh()
            && let Some(p) = self.sl_phase
        {
            return p;
        }
        if self.mlx_mode && (self.log_phase == "prefill" || self.log_phase == "decode") && self.mlx_last_ev_ts > 0.0 {
            let wiek = teraz_mono() - self.mlx_last_ev_ts;
            let okno = if self.log_phase == "prefill" {
                let a = py_max(10.0, 3.0 * self.mlx_pp_dt);
                let b = py_max(a, 60.0);
                py_min(900.0, b)
            } else {
                10.0
            };
            if wiek > okno {
                return "idle";
            }
            if let (Some(pn), Some(pt)) = (self.prefill_n, self.prefill_total)
                && self.log_phase == "prefill"
                && pt > 1
                && pn >= pt - 1
                && wiek >= 1.5
            {
                return "decode";
            }
        }
        self.log_phase
    }

    fn live_rate(&self) -> f64 {
        if self.slots_fresh() {
            return if self.sl_phase == Some("decode") {
                self.sl_rate.unwrap_or(0.0)
            } else {
                0.0
            };
        }
        if self.rate.is_none() || self.log_phase != "decode" || teraz_mono() - self.rate_t > 10.0 {
            return 0.0;
        }
        self.rate.unwrap_or(0.0)
    }

    fn live_prefill(&self) -> f64 {
        if self.phase() != "prefill" {
            return 0.0;
        }
        self.prefill_rate.unwrap_or(0.0)
    }

    fn n_generated(&self) -> Option<i64> {
        if self.slots_fresh()
            && self.sl_phase == Some("decode")
            && let Some(n) = self.sl_n
        {
            return Some(n);
        }
        self.n_gen
    }

    fn prefill_stan(&self) -> (Option<i64>, Option<i64>, Option<f64>) {
        if self.phase() != "prefill" {
            return (None, None, None);
        }
        if let Some(n) = self.prefill_n {
            let tot = self.prefill_total;
            let tempo = match self.prefill_rate {
                Some(r) if r != 0.0 => Some(r),
                _ => self.last_prompt.filter(|v| *v != 0.0),
            };
            if self.mlx_mode
                && let (Some(t), Some(tp)) = (tot, tempo)
                && n < t
                && self.mlx_last_ev_ts > 0.0
            {
                let dodane = (tp * (teraz_mono() - self.mlx_last_ev_ts).max(0.0)) as i64;
                let n2 = (n + dodane).min(t - 1);
                return (Some(n2), tot, Some((n2 as f64 / t as f64).min(1.0)));
            }
            return (Some(n), tot, self.prefill_progress);
        }
        if self.slots_fresh()
            && let Some(n) = self.sl_prefill_n
        {
            return (Some(n), self.sl_prefill_total, self.sl_prefill_progress);
        }
        (None, None, None)
    }

    fn eta_left(&self) -> Option<f64> {
        if self.eta.is_none() || self.phase() != "prefill" {
            return None;
        }
        if self.prefill_ts != 0.0 {
            return Some((self.eta.unwrap_or(0.0) - (teraz_mono() - self.prefill_ts)).max(0.0));
        }
        self.eta
    }

    fn aktualizuj_ze_slotow(&mut self, t: f64, rows: &[SlotWiersz]) {
        if t < self.sl_t {
            return;
        }
        self.sl_t = t;
        let busy: Vec<&SlotWiersz> = rows.iter().filter(|r| r.busy).collect();
        self.sl_zajete = busy.len() as i64;
        if busy.is_empty() {
            self.stopped = false;
            self.log_phase = "idle";
            self.sl_phase = Some("idle");
            self.sl_rate = None;
            self.sl_prefill_n = None;
            self.sl_prefill_total = None;
            self.sl_prefill_progress = None;
            self.sl_task = None;
            self.sl_hist.clear();
            return;
        }
        let r0 = busy[0];
        let task = r0.task;
        let nd = r0.n_decoded;
        let npp = r0.n_pp;
        let npt = r0.n_prompt_total;
        self.stopped = false;
        if self.sl_task != task {
            self.sl_task = task;
            self.sl_rate = None;
            self.sl_hist.clear();
        }
        if nd > 0 {
            self.backend_error = None;
            if self.sl_phase != Some("decode") {
                if self.log_phase == "prefill"
                    && self.prefill_task != task
                    && npp != 0
                    && self.launch_ts != 0.0
                    && t > self.launch_ts
                {
                    self.last_prompt = Some(npp as f64 / (t - self.launch_ts));
                    self.last_prompt_n = Some(npp);
                    self.last_prompt_est = true;
                }
                self.rozpocznij_dekodowanie();
            }
            self.sl_phase = Some("decode");
            self.sl_n = Some(nd);
            self.sl_prefill_n = None;
            self.sl_prefill_total = None;
            self.sl_prefill_progress = None;
            self.sl_hist.push_back((t, nd));
            while self.sl_hist.len() > 2 && self.sl_hist.get(1).is_some_and(|x| x.0 <= t - 1.0) {
                self.sl_hist.pop_front();
            }
            if let Some(&(t0, n0)) = self.sl_hist.front()
                && t - t0 >= 0.35
            {
                self.sl_rate = Some((nd - n0) as f64 / (t - t0));
            }
        } else {
            self.sl_phase = Some("prefill");
            if npp > 0 && npt > 0 {
                self.sl_prefill_n = Some(npp);
                self.sl_prefill_total = Some(npt);
                self.sl_prefill_progress = Some(((npp as f64) / (npt as f64)).min(1.0));
            }
        }
    }
}

#[derive(Clone)]
struct KonfReaktora {
    host: String,
    port: i64,
    silnik: String,
    log_plik: Option<PathBuf>,
    dodatkowy_log: Option<PathBuf>,
    model_id: String,
    nazwa: String,
    moze_uruchomic: bool,
}

struct ReaktorLokalny {
    stan_dir: Option<PathBuf>,
    logi_dir: Option<PathBuf>,
    min_odstep: f64,
    log: LlamaLog,
    err_log: LlamaLog,
    h_tok: VecDeque<f64>,
    dec: Option<(f64, i64, Option<f64>)>,
    dec_last: Option<f64>,
    ost_t: f64,
    ost_wynik: Option<Value>,
    bez_slots: HashSet<(String, i64)>,
    modele_pamiec: Option<(String, i64, f64, i64, Option<Value>)>,
}

fn lokalne_ustawienie() -> Map<String, Value> {
    let Some(root) = std::env::var_os("JARVO_ROOT").filter(|v| !v.is_empty()) else {
        return Map::new();
    };
    let Some(app) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) else {
        return Map::new();
    };
    let app = PathBuf::from(app);
    if !crate::jarvo_bin::jest_katalog_jarva(&app) {
        return Map::new();
    }
    let root = PathBuf::from(root);
    let plik = root.join("stan").join("local-ai.json");
    match std::fs::read_to_string(&plik)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn wartosc_tekstowa(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn sciezka_z_wartosci(v: Option<&Value>) -> Option<PathBuf> {
    match v {
        Some(v) if prawdziwa(v) => Some(PathBuf::from(tekst_pythona(v))),
        _ => None,
    }
}

fn mtime_secs(p: &Path) -> f64 {
    std::fs::metadata(p)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .unwrap_or(-1.0)
}

impl ReaktorLokalny {
    fn nowy(home: &Path) -> Self {
        let korzen = match std::env::var_os("JARVO_ROOT").filter(|v| !v.is_empty()) {
            Some(v) => PathBuf::from(v),
            None => match home.parent() {
                Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
                Some(_) => PathBuf::from("."),
                None => home.to_path_buf(),
            },
        };
        let stan_dir = Some(korzen.join("stan"));
        let logi_dir = Some(korzen.join("logi"));
        Self {
            stan_dir,
            logi_dir,
            min_odstep: 0.15,
            log: LlamaLog::nowy(None),
            err_log: LlamaLog::nowy(None),
            h_tok: VecDeque::new(),
            dec: None,
            dec_last: None,
            ost_t: -1.0,
            ost_wynik: None,
            bez_slots: HashSet::new(),
            modele_pamiec: None,
        }
    }

    fn konfiguracja(&self) -> Option<KonfReaktora> {
        let mut stan_usl = Map::new();
        if let Some(dir) = &self.stan_dir
            && let Ok(tekst) = std::fs::read_to_string(dir.join("llama-server.json"))
            && let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&tekst)
        {
            stan_usl = m;
        }
        let ust = lokalne_ustawienie();
        let argv: Vec<Value> = match stan_usl.get("argv") {
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        let mut silnik = wartosc_tekstowa(stan_usl.get("silnik"));
        if silnik.is_empty() {
            let mlx = argv.iter().any(|a| {
                let s = tekst_pythona(a);
                s.contains("mlx_serwer.py") || s.contains("mlx_lm")
            });
            silnik = if mlx { "mlx".to_owned() } else { "llama".to_owned() };
        }
        let model_id = match stan_usl.get("model_id") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => wartosc_tekstowa(ust.get("model")),
        };
        let nazwa = match stan_usl.get("nazwa") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => model_id.clone(),
        };
        let binarka = match stan_usl.get("binarka") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ if !argv.is_empty() => tekst_pythona(&argv[0]),
            _ => String::new(),
        };
        let moze_uruchomic = !argv.is_empty() && !binarka.is_empty() && Path::new(&binarka).is_file();
        let mut host = String::new();
        let mut port: i64 = 0;
        if ust.get("wlaczony").is_some_and(prawdziwa) {
            let adres_raw = wartosc_tekstowa(ust.get("adres"));
            let adres = system::py_strip(&adres_raw).to_owned();
            if !adres.is_empty()
                && let Ok(u) = url::Url::parse(&adres)
            {
                let h_ust = match u.host() {
                    Some(url::Host::Domain(d)) => d.to_lowercase(),
                    Some(url::Host::Ipv4(ip)) => ip.to_string(),
                    Some(url::Host::Ipv6(ip)) => ip.to_string(),
                    None => String::new(),
                };
                let p_ust = u.port().map(|p| p as i64).unwrap_or(0);
                if (h_ust == "127.0.0.1" || h_ust == "localhost" || h_ust == "::1") && p_ust != 0 {
                    host = if h_ust == "localhost" {
                        "127.0.0.1".to_owned()
                    } else {
                        h_ust
                    };
                    port = p_ust;
                }
            }
        }
        if host.is_empty() && !stan_usl.is_empty() {
            let h_usl = {
                let h = wartosc_tekstowa(stan_usl.get("host"));
                if h.is_empty() {
                    "127.0.0.1".to_owned()
                } else {
                    h.to_lowercase()
                }
            };
            let p_usl = match stan_usl.get("port") {
                Some(p) if prawdziwa(p) => int_z_wartosci(p).unwrap_or(8080),
                _ => 8080,
            };
            if (h_usl == "127.0.0.1" || h_usl == "localhost" || h_usl == "::1") && p_usl > 0 {
                host = if h_usl == "localhost" {
                    "127.0.0.1".to_owned()
                } else {
                    h_usl
                };
                port = p_usl;
            }
        }
        if host.is_empty() || port == 0 {
            return None;
        }
        let mut kandydaci: Vec<PathBuf> = Vec::new();
        let ma_log_file = argv.iter().any(|a| matches!(a, Value::String(s) if s == "--log-file"));
        if silnik == "mlx" {
            if let Some(p) = sciezka_z_wartosci(stan_usl.get("log_plik")) {
                kandydaci.push(p);
            }
            if let Some(dir) = &self.logi_dir {
                kandydaci.push(dir.join("llama.log"));
            }
            if let Some(dir) = &self.stan_dir {
                kandydaci.push(dir.join("logs").join("mlx-server.log"));
            }
        } else if ma_log_file {
            if let Some(idx) = argv
                .iter()
                .position(|a| matches!(a, Value::String(s) if s == "--log-file"))
                && idx + 1 < argv.len()
            {
                kandydaci.push(PathBuf::from(tekst_pythona(&argv[idx + 1])));
            }
            if let Some(p) = sciezka_z_wartosci(stan_usl.get("log_plik")) {
                kandydaci.push(p);
            }
            if let Some(dir) = &self.stan_dir {
                kandydaci.push(dir.join("logs").join("llama-server.log"));
            }
            if let Some(dir) = &self.logi_dir {
                kandydaci.push(dir.join("llama.log"));
            }
        } else {
            if let Some(dir) = &self.logi_dir {
                kandydaci.push(dir.join("llama.log"));
            }
            if let Some(p) = sciezka_z_wartosci(stan_usl.get("log_plik")) {
                kandydaci.push(p);
            }
            if let Some(dir) = &self.stan_dir {
                kandydaci.push(dir.join("logs").join("llama-server.log"));
            }
        }
        let mut unikalne: Vec<PathBuf> = Vec::new();
        for p in kandydaci {
            if !unikalne.contains(&p) {
                unikalne.push(p);
            }
        }
        let istniejace: Vec<PathBuf> = unikalne.iter().filter(|p| p.is_file()).cloned().collect();
        let log_plik = if silnik == "mlx" && istniejace.len() > 1 {
            let mut najlepszy: Option<(PathBuf, f64)> = None;
            for p in istniejace {
                let mt = mtime_secs(&p);
                if najlepszy.as_ref().is_none_or(|(_, m)| mt > *m) {
                    najlepszy = Some((p, mt));
                }
            }
            najlepszy.map(|(p, _)| p)
        } else if !istniejace.is_empty() {
            Some(istniejace[0].clone())
        } else {
            unikalne.first().cloned()
        };
        let mut dodatkowe: Vec<PathBuf> = Vec::new();
        if let Some(dir) = &self.logi_dir {
            dodatkowe.push(dir.join("llama.log"));
        }
        if let Some(dir) = &self.stan_dir {
            dodatkowe.push(dir.join("logs").join("llama-server.err.log"));
            if silnik == "mlx" {
                dodatkowe.push(dir.join("logs").join("mlx-server.log"));
            }
        }
        let dodatkowy_log = dodatkowe
            .into_iter()
            .find(|p| Some(p) != log_plik.as_ref() && p.is_file());
        Some(KonfReaktora {
            host,
            port,
            silnik,
            log_plik,
            dodatkowy_log,
            model_id,
            nazwa,
            moze_uruchomic,
        })
    }

    fn modele(&mut self, host: &str, port: i64) -> (i64, Option<Value>) {
        let teraz = teraz_mono();
        if let Some(p) = &self.modele_pamiec
            && p.0.as_str() == host
            && p.1 == port
            && teraz - p.2 < (if p.3 == 200 { 5.0 } else { 1.0 })
        {
            return (p.3, p.4.clone());
        }
        let (kod, dane) = http_json(host, port, "/v1/models", 0.35);
        self.modele_pamiec = Some((host.to_owned(), port, teraz, kod, dane.clone()));
        (kod, dane)
    }

    fn decode_sr(&mut self) -> Option<f64> {
        let n = self.log.n_generated();
        let now = teraz_mono();
        if self.log.phase() != "decode" || n.is_none() {
            if let Some(dec) = &self.dec
                && let Some(rate) = dec.2
                && rate != 0.0
            {
                self.dec_last = Some(rate);
            }
            self.dec = None;
            return None;
        }
        let n = n.unwrap_or(0);
        let nowy = match &self.dec {
            Some(dec) => n < dec.1,
            None => true,
        };
        if nowy {
            self.dec = Some((now, n, None));
        } else if let Some(dec) = self.dec.as_mut()
            && now - dec.0 >= 0.5
        {
            dec.2 = Some((n - dec.1) as f64 / (now - dec.0));
        }
        self.dec.as_ref().and_then(|d| d.2)
    }

    fn tok_peak(&self) -> f64 {
        if self.h_tok.is_empty() {
            0.0
        } else {
            self.h_tok.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        }
    }

    fn odczyt(&mut self) -> Value {
        let now = teraz_mono();
        if let Some(wynik) = &self.ost_wynik
            && self.min_odstep > 0.0
            && now - self.ost_t < self.min_odstep
        {
            return wynik.clone();
        }
        let Some(konf) = self.konfiguracja() else {
            let wynik = json!({"ok": false});
            self.ost_t = now;
            self.ost_wynik = Some(wynik.clone());
            return wynik;
        };
        self.log.ustaw_sciezke(konf.log_plik.clone());
        self.log.poll();
        self.err_log.ustaw_sciezke(konf.dodatkowy_log.clone());
        if konf.dodatkowy_log.is_some() {
            self.err_log.poll();
        } else {
            self.err_log.backend_error = None;
        }
        let host = konf.host.clone();
        let port = konf.port;
        let silnik = konf.silnik.clone();
        self.log.mlx_mode = silnik == "mlx";
        let mut dziala = false;
        let mut laduje = false;
        let mut model_id = konf.model_id.clone();
        let bez_slots = self.bez_slots.contains(&(host.clone(), port));
        if silnik == "mlx" || bez_slots {
            let (kod_m, dane_m) = self.modele(&host, port);
            if kod_m == 200 {
                dziala = true;
                if model_id.is_empty()
                    && let Some(id) = pierwszy_model_id(&dane_m)
                {
                    model_id = id;
                }
            } else if kod_m == 503 {
                dziala = true;
                laduje = true;
            }
        } else {
            let (kod, dane) = http_json(&host, port, "/slots", 0.35);
            if kod == 200 {
                if let Some(Value::Array(lista)) = &dane {
                    dziala = true;
                    let rows = parsuj_slots(lista);
                    let t = teraz_mono();
                    self.log.aktualizuj_ze_slotow(t, &rows);
                }
            } else if kod == 503 {
                dziala = true;
                laduje = true;
            } else if kod == 404 || kod == 405 || kod == 501 {
                self.bez_slots.insert((host.clone(), port));
                let (kod_m, dane_m) = self.modele(&host, port);
                if kod_m == 200 {
                    dziala = true;
                    if model_id.is_empty()
                        && let Some(id) = pierwszy_model_id(&dane_m)
                    {
                        model_id = id;
                    }
                }
            }
        }
        if !dziala {
            let model = if !konf.nazwa.is_empty() {
                konf.nazwa.clone()
            } else {
                model_id.clone()
            };
            let mut m = Map::new();
            m.insert("ok".to_owned(), Value::Bool(false));
            m.insert("lokalny".to_owned(), Value::Bool(true));
            m.insert("moze_uruchomic".to_owned(), Value::Bool(konf.moze_uruchomic));
            m.insert("model".to_owned(), Value::String(model));
            let wynik = Value::Object(m);
            self.ost_t = now;
            self.ost_wynik = Some(wynik.clone());
            return wynik;
        }
        let mut blad_backendu = self.log.backend_error.clone().filter(|e| !e.is_empty());
        if blad_backendu.is_none()
            && let Some(err) = self.err_log.backend_error.as_ref().filter(|e| !e.is_empty())
            && (self.log.mtime == 0.0 || self.err_log.mtime >= self.log.mtime - 2.0)
        {
            blad_backendu = Some(err.clone());
        }
        let tok = self.log.live_rate();
        let pp = self.log.live_prefill();
        self.h_tok.push_back(tok);
        if self.h_tok.len() > HIST_MAKS {
            self.h_tok.pop_front();
        }
        let tok_mean = self.decode_sr();
        let (p_n, p_tot, p_prog) = self.log.prefill_stan();
        let nazwa = if !konf.nazwa.is_empty() {
            konf.nazwa.clone()
        } else if let Some(m) = self.log.model.as_ref().filter(|m| !m.is_empty()) {
            m.clone()
        } else {
            model_id.clone()
        };
        let faza = if laduje {
            "loading".to_owned()
        } else if blad_backendu.is_some() {
            "error".to_owned()
        } else {
            self.log.phase().to_owned()
        };
        let stan_swap = if laduje {
            "starting"
        } else if blad_backendu.is_some() {
            "error"
        } else {
            "ready"
        };
        let swap = if !(model_id.is_empty() && nazwa.is_empty()) {
            let mut s = Map::new();
            s.insert(
                "id".to_owned(),
                Value::String(if model_id.is_empty() {
                    nazwa.clone()
                } else {
                    model_id.clone()
                }),
            );
            s.insert("name".to_owned(), Value::String(nazwa.clone()));
            s.insert("state".to_owned(), Value::String(stan_swap.to_owned()));
            vec![Value::Object(s)]
        } else {
            Vec::new()
        };
        let mut llm = Map::new();
        llm.insert("swap".to_owned(), Value::Array(swap));
        llm.insert(
            "backend".to_owned(),
            Value::String(
                if silnik == "mlx" || self.log.mlx_mode {
                    "mlx-lm"
                } else {
                    "llama-server"
                }
                .to_owned(),
            ),
        );
        llm.insert("server".to_owned(), Value::Bool(true));
        llm.insert(
            "model".to_owned(),
            if nazwa.is_empty() {
                Value::Null
            } else {
                Value::String(nazwa.clone())
            },
        );
        llm.insert(
            "model_id".to_owned(),
            if model_id.is_empty() {
                Value::Null
            } else {
                Value::String(model_id.clone())
            },
        );
        llm.insert("phase".to_owned(), Value::String(faza));
        if let Some(err) = blad_backendu.as_ref().filter(|e| !e.is_empty()) {
            llm.insert("error".to_owned(), Value::String(err.clone()));
        }
        llm.insert("tok".to_owned(), r1(Some(tok)));
        llm.insert("pp".to_owned(), r1(Some(pp)));
        llm.insert("tok_mean".to_owned(), r1(tok_mean));
        llm.insert("tok_mean_last".to_owned(), r1(self.dec_last));
        llm.insert("prefill_n".to_owned(), p_n.map_or(Value::Null, Value::from));
        llm.insert("prefill_total".to_owned(), p_tot.map_or(Value::Null, Value::from));
        llm.insert("prefill_progress".to_owned(), rn(p_prog, 3));
        llm.insert("eta".to_owned(), r1(self.log.eta_left()));
        llm.insert(
            "n_gen".to_owned(),
            self.log.n_generated().map_or(Value::Null, Value::from),
        );
        llm.insert("last_prompt".to_owned(), r1(self.log.last_prompt));
        llm.insert(
            "last_prompt_n".to_owned(),
            self.log.last_prompt_n.map_or(Value::Null, Value::from),
        );
        llm.insert("last_prompt_est".to_owned(), Value::Bool(self.log.last_prompt_est));
        llm.insert("last_eval".to_owned(), r1(self.log.last_eval));
        llm.insert("tok_peak".to_owned(), r1(Some(self.tok_peak())));
        llm.insert(
            "zapytania".to_owned(),
            if self.log.slots_fresh() {
                Value::from(self.log.sl_zajete)
            } else {
                Value::Null
            },
        );
        let mut h = Map::new();
        h.insert(
            "tok".to_owned(),
            Value::Array(self.h_tok.iter().map(|v| r1(Some(*v))).collect()),
        );
        let mut wynik = Map::new();
        wynik.insert("ok".to_owned(), Value::Bool(true));
        wynik.insert("lokalny".to_owned(), Value::Bool(true));
        wynik.insert("moze_uruchomic".to_owned(), Value::Bool(konf.moze_uruchomic));
        wynik.insert("t".to_owned(), liczba_f64(zaokraglij(czas_epoch(), 2)));
        wynik.insert("host".to_owned(), Value::String(hostname()));
        wynik.insert("gpu".to_owned(), Value::Object(Map::new()));
        wynik.insert("cpu".to_owned(), Value::Object(Map::new()));
        wynik.insert("io".to_owned(), Value::Object(Map::new()));
        wynik.insert("llm".to_owned(), Value::Object(llm));
        wynik.insert("h".to_owned(), Value::Object(h));
        let wynik = Value::Object(wynik);
        self.ost_t = now;
        self.ost_wynik = Some(wynik.clone());
        wynik
    }
}

fn pierwszy_model_id(dane: &Option<Value>) -> Option<String> {
    let obj = dane.as_ref()?.as_object()?;
    let lista = obj.get("data")?.as_array()?;
    let pierwszy = lista.first()?.as_object()?;
    let id = pierwszy.get("id")?;
    if prawdziwa(id) { Some(tekst_pythona(id)) } else { None }
}

fn hostname() -> String {
    if let Ok(tekst) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
        return tekst.trim_end_matches(['\n', '\r']).to_owned();
    }
    std::env::var("HOSTNAME").unwrap_or_default()
}

fn znajdz_koniec_naglowkow(dane: &[u8]) -> Option<(&[u8], usize)> {
    if let Some(i) = znajdz(dane, b"\r\n\r\n") {
        return Some((&dane[..i], i + 4));
    }
    if let Some(i) = znajdz(dane, b"\n\n") {
        return Some((&dane[..i], i + 2));
    }
    None
}

fn dekoduj_chunked(dane: &[u8]) -> Option<Vec<u8>> {
    let mut wynik = Vec::new();
    let mut i = 0usize;
    loop {
        let koniec_linii = znajdz(&dane[i..], b"\r\n")?;
        let linia = &dane[i..i + koniec_linii];
        let rozmiar_tekst = std::str::from_utf8(linia).ok()?.split(';').next()?.trim();
        let rozmiar = usize::from_str_radix(rozmiar_tekst, 16).ok()?;
        i += koniec_linii + 2;
        if rozmiar == 0 {
            if dane.len() >= i + 2 && &dane[i..i + 2] == b"\r\n" {
                return Some(wynik);
            }
            if znajdz(&dane[i..], b"\r\n\r\n").is_some() {
                return Some(wynik);
            }
            return None;
        }
        if dane.len() < i + rozmiar + 2 {
            return None;
        }
        if &dane[i + rozmiar..i + rozmiar + 2] != b"\r\n" {
            return None;
        }
        wynik.extend_from_slice(&dane[i..i + rozmiar]);
        if wynik.len() > 256 * 1024 {
            wynik.truncate(256 * 1024);
        }
        i += rozmiar + 2;
    }
}

fn sparsuj_http_odpowiedz(dane: &[u8], eof: bool) -> Option<(i64, Vec<u8>)> {
    let (naglowki, start) = znajdz_koniec_naglowkow(dane)?;
    let tekst = String::from_utf8_lossy(naglowki);
    let mut linie = tekst.split('\n').map(|l| l.trim_end_matches('\r'));
    let status_linia = linie.next()?;
    let mut czesci = status_linia.split_whitespace();
    let _proto = czesci.next()?;
    let status: i64 = czesci.next()?.parse().ok()?;
    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    for linia in linie {
        let Some((k, v)) = linia.split_once(':') else {
            continue;
        };
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim();
        if k == "content-length" {
            content_length = v.parse::<usize>().ok();
        } else if k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        }
    }
    let cialo = &dane[start..];
    if chunked {
        return dekoduj_chunked(cialo).map(|c| (status, c));
    }
    if let Some(dl) = content_length {
        if cialo.len() < dl {
            return None;
        }
        let dl = dl.min(256 * 1024);
        return Some((status, cialo[..dl].to_vec()));
    }
    if eof {
        let dl = cialo.len().min(256 * 1024);
        return Some((status, cialo[..dl].to_vec()));
    }
    None
}

fn parsuj_json_cialo(cialo: &[u8]) -> Option<Value> {
    if cialo.is_empty() {
        return None;
    }
    let tekst = String::from_utf8_lossy(cialo);
    match serde_json::from_str::<Value>(&tekst) {
        Ok(Value::Null) => None,
        Ok(v) => Some(v),
        Err(_) => None,
    }
}

fn http_json(host: &str, port: i64, sciezka: &str, timeout_s: f64) -> (i64, Option<Value>) {
    let Ok(port_u) = u16::try_from(port) else {
        return (0, None);
    };
    let adresy: Vec<SocketAddr> = match (host, port_u).to_socket_addrs() {
        Ok(it) => it.collect(),
        Err(_) => return (0, None),
    };
    let limit = Duration::from_secs_f64(if timeout_s > 0.0 { timeout_s } else { 0.001 });
    let mut strumien = None;
    for adres in adresy {
        if let Ok(s) = TcpStream::connect_timeout(&adres, limit) {
            strumien = Some(s);
            break;
        }
    }
    let Some(mut s) = strumien else {
        return (0, None);
    };
    let _ = s.set_read_timeout(Some(limit));
    let _ = s.set_write_timeout(Some(limit));
    let zadanie = format!(
        "GET {sciezka} HTTP/1.1\r\nHost: {host}:{port}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n"
    );
    if s.write_all(zadanie.as_bytes()).is_err() {
        return (0, None);
    }
    let mut dane: Vec<u8> = Vec::new();
    let mut bufor = [0u8; 8192];
    let mut eof = false;
    loop {
        if let Some((status, cialo)) = sparsuj_http_odpowiedz(&dane, false) {
            return (status, parsuj_json_cialo(&cialo));
        }
        match s.read(&mut bufor) {
            Ok(0) => {
                eof = true;
                break;
            }
            Ok(n) => {
                dane.extend_from_slice(&bufor[..n]);
                if dane.len() > 1024 * 1024 {
                    break;
                }
            }
            Err(_) => return (0, None),
        }
    }
    match sparsuj_http_odpowiedz(&dane, eof) {
        Some((status, cialo)) => (status, parsuj_json_cialo(&cialo)),
        None => (0, None),
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use tower::ServiceExt;

    /// Brama odpowiada na wiadomość błędem w JSON, który nie jest obiektem.
    #[tokio::test]
    async fn kazdy_blad_bramy_konczy_rozmowe_komunikatem() {
        let brama = Router::new()
            .route("/p/jarvo/api/sessions", post(|| async { r#"{"id": "s1"}"# }))
            .route(
                "/p/jarvo/api/sessions/s1/chat/stream",
                post(|| async { (StatusCode::INTERNAL_SERVER_ERROR, "[1]") }),
            );
        let nasluch = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = nasluch.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(nasluch, brama).await });
        let dom = tempfile::tempdir().unwrap();
        let home = dom.path().to_path_buf();
        for (plik, tresc) in [
            (".env", format!("API_SERVER_PORT={port}\n")),
            ("profiles/jarvo/.env", "API_SERVER_KEY=k\n".to_owned()),
            (
                "plugins/jarvo-hq/dashboard/fleet.json",
                json!({"agents": [{"name": "jarvo"}]}).to_string(),
            ),
            ("jarvo/state/hq-sessions.json", "{}".to_owned()),
        ] {
            let plik = home.join(plik);
            std::fs::create_dir_all(plik.parent().unwrap()).unwrap();
            std::fs::write(plik, tresc).unwrap();
        }
        let hub = crate::strumien::Hub::default();
        let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
        let brama = crate::brama::Brama::z_profilami(home.clone());
        let rej = crate::rejestr::Rejestr::nowy(home, hub, brama, lokalne);
        let zadanie = Request::post("/chat/jarvo/send")
            .body(Body::from(r#"{"message": "cześć"}"#))
            .unwrap();
        let odp = router(rej, None).oneshot(zadanie).await.unwrap();
        let cialo = to_bytes(odp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(
            String::from_utf8(cialo.to_vec()).unwrap(),
            "event: error\ndata: {\"message\": \"Gateway (500): [1]\"}\n\n"
        );
    }
}
