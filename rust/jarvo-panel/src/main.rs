//! Serwer panelu Jarva w Ruście (Axum) na pętli zwrotnej: wspólny styk HTTP wtyczki `jarvo-hq` i ochrona jak w
//! FastAPI (`404`, `405`, kolejność i bajty JSON) oraz `ochrona.py` (CSRF zapisu). Trasy grupy `karty` są w `karty.rs`.

mod karty;

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::Router;
use serde_json::{Map, Value};
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

const PREFIX_WTYCZKI: &str = "/api/plugins/jarvo-hq";
const PORT_DOMYSLNY: u16 = 9121;
const KLUCZ_MIN: usize = 32;
const UKRYTE: &str = "[ukryte]";

#[tokio::main]
async fn main() {
    if let Err(blad) = uruchom().await {
        eprintln!("jarvo-panel: {blad}");
        std::process::exit(1);
    }
}

async fn uruchom() -> Result<(), String> {
    let klucz = klucz_z_otoczenia()?;
    let home = home_z_otoczenia()?;
    let port = port_z_otoczenia()?;
    let nasluch = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| format!("nie można nasłuchiwać na 127.0.0.1:{port}: {e}"))?;
    let adres = nasluch.local_addr().map_err(|e| format!("adres nasłuchu: {e}"))?;
    let aplikacja = aplikacja(home, Arc::new(klucz));
    {
        let mut wyjscie = std::io::stdout().lock();
        writeln!(wyjscie, "{adres}").map_err(|e| format!("stdout: {e}"))?;
        wyjscie.flush().map_err(|e| format!("stdout: {e}"))?;
    }
    axum::serve(nasluch, aplikacja)
        .with_graceful_shutdown(czekaj_na_eof())
        .await
        .map_err(|e| format!("serwer: {e}"))?;
    Ok(())
}

fn klucz_z_otoczenia() -> Result<String, String> {
    let klucz = std::env::var("JARVO_PANEL_KEY")
        .map_err(|_| "JARVO_PANEL_KEY musi być ustawiony (losowy klucz co najmniej 32 bajty)".to_owned())?;
    if klucz.len() < KLUCZ_MIN {
        return Err("JARVO_PANEL_KEY musi mieć co najmniej 32 bajty".to_owned());
    }
    Ok(klucz)
}

fn home_z_otoczenia() -> Result<PathBuf, String> {
    let raw = std::env::var_os("HERMES_HOME")
        .filter(|v| !v.as_os_str().is_empty())
        .ok_or_else(|| "HERMES_HOME musi być ustawiony jawnie".to_owned())?;
    let os_name = if cfg!(windows) { "nt" } else { "posix" };
    jarvo_rdzen::hq_sciezki::korzen_danych(
        Some(raw.as_os_str()),
        &jarvo_rdzen::otoczenie::Proces,
        os_name,
        jarvo_rdzen::system::SYS_PLATFORM,
    )
    .map_err(|e| format!("HERMES_HOME: {e}"))
}

fn port_z_otoczenia() -> Result<u16, String> {
    match std::env::var("JARVO_PANEL_PORT") {
        Ok(tekst) if !tekst.trim().is_empty() => tekst
            .trim()
            .parse::<u16>()
            .map_err(|_| format!("JARVO_PANEL_PORT={tekst:?}: potrzebny numer portu od 0 do 65535")),
        Ok(_) | Err(std::env::VarError::NotPresent) => Ok(PORT_DOMYSLNY),
        Err(std::env::VarError::NotUnicode(_)) => Err("JARVO_PANEL_PORT: nieprawidłowa wartość".to_owned()),
    }
}

async fn czekaj_na_eof() {
    let mut stdin = tokio::io::stdin();
    let mut bufor = [0u8; 1024];
    loop {
        match stdin.read(&mut bufor).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

fn aplikacja(home: PathBuf, klucz: Arc<String>) -> Router {
    Router::new()
        .nest(PREFIX_WTYCZKI, karty::router(home))
        .fallback(nie_znaleziono)
        .route_layer(middleware::from_fn(wymagaj_csrf))
        .layer(middleware::from_fn_with_state(klucz, brama))
}

async fn brama(State(klucz): State<Arc<String>>, req: Request, next: Next) -> Response {
    let podany = req.headers().get("x-jarvo-panel").map(|v| v.as_bytes());
    if !podany.is_some_and(|p| rowne(p, klucz.as_bytes())) {
        return odpowiedz_json(401, &json_detail("Unauthenticated"));
    }
    let mut odp = next.run(req).await;
    if odp.status() == StatusCode::NOT_FOUND && !jest_json(&odp) {
        return odpowiedz_json(404, &json_detail("Not Found"));
    }
    if odp.status() == StatusCode::METHOD_NOT_ALLOWED {
        popraw_allow(&mut odp);
        if !jest_json(&odp) {
            let allow = odp.headers().get(header::ALLOW).cloned();
            let mut nowa = odpowiedz_json(405, &json_detail("Method Not Allowed"));
            if let Some(allow) = allow {
                nowa.headers_mut().insert(header::ALLOW, allow);
            }
            return nowa;
        }
    }
    odp
}

fn rowne(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut roznica = 0u8;
    for (x, y) in a.iter().zip(b) {
        roznica |= x ^ y;
    }
    roznica == 0
}

fn jest_json(odp: &Response) -> bool {
    odp.headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/json"))
}

fn popraw_allow(odp: &mut Response) {
    let Some(wartosc) = odp
        .headers()
        .get(header::ALLOW)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.to_owned())
    else {
        return;
    };
    let metody: Vec<&str> = wartosc.split(',').map(str::trim).filter(|m| !m.is_empty()).collect();
    if metody.is_empty() {
        return;
    }
    if let Ok(wartosc) = HeaderValue::from_str(&metody.join(", ")) {
        odp.headers_mut().insert(header::ALLOW, wartosc);
    }
}

async fn nie_znaleziono() -> Response {
    odpowiedz_json(404, &json_detail("Not Found"))
}

async fn wymagaj_csrf(req: Request, next: Next) -> Response {
    if powod_odmowy(req.method().as_str(), req.headers()).is_some() {
        return odpowiedz_csrf();
    }
    next.run(req).await
}

/// Reguły `ochrona.powod_odmowy` dla zapisu (POST, PUT, PATCH, DELETE): Sec-Fetch-Site, Origin wobec Host,
/// X-Jarvo-Request: 1 i Content-Type JSON. `None` = zapis dozwolony.
fn powod_odmowy(metoda: &str, naglowki: &HeaderMap) -> Option<String> {
    let metoda = metoda.to_ascii_uppercase();
    if !matches!(metoda.as_str(), "POST" | "PUT" | "PATCH" | "DELETE") {
        return None;
    }
    let naglowek = |nazwa: &str| naglowki.get(nazwa).map(|v| v.to_str().unwrap_or("").to_owned());
    let wlasny = naglowek("x-jarvo-request").is_some_and(|v| v.trim() == "1");
    let skad = naglowek("sec-fetch-site");
    let origin = naglowek("origin");
    if let Some(skad) = skad {
        if skad.trim().to_lowercase() != "same-origin" {
            return Some(format!("sec-fetch-site={skad}"));
        }
    } else if let Some(origin) = origin {
        let host = naglowek("host").unwrap_or_default();
        if !origin_zgadza_sie(origin.trim(), host.trim()) {
            let skrocony: String = origin.chars().take(80).collect();
            return Some(format!("origin={skrocony}"));
        }
    } else if !wlasny {
        return Some("brak Origin i Sec-Fetch-Site".to_owned());
    }
    if !wlasny {
        let typ = naglowek("content-type").unwrap_or_default();
        let typ = typ.split(';').next().unwrap_or("").trim().to_lowercase();
        if typ != "application/json" {
            let opis = if typ.is_empty() { "brak".to_owned() } else { typ };
            return Some(format!("content-type={opis}"));
        }
    }
    None
}

fn origin_zgadza_sie(origin: &str, host: &str) -> bool {
    let Some((schemat, reszta)) = origin.split_once(':') else {
        return false;
    };
    let mut znaki = schemat.chars();
    let Some(pierwszy) = znaki.next() else {
        return false;
    };
    if !pierwszy.is_ascii_alphabetic()
        || !znaki.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        || !matches!(schemat.to_ascii_lowercase().as_str(), "http" | "https")
    {
        return false;
    }
    let Some(reszta) = reszta.strip_prefix("//") else {
        return false;
    };
    let koniec = reszta.find(|c| c == '/' || c == '?' || c == '#').unwrap_or(reszta.len());
    let netloc = &reszta[..koniec];
    !netloc.is_empty() && netloc.to_lowercase() == host.trim().to_lowercase()
}

fn odpowiedz_csrf() -> Response {
    let mut blad = Map::new();
    blad.insert("kod".to_owned(), Value::String("csrf".to_owned()));
    blad.insert(
        "komunikat".to_owned(),
        Value::String("Odmowa zapisu: żądanie nie przyszło z panelu Jarvo.".to_owned()),
    );
    blad.insert(
        "komunikat_en".to_owned(),
        Value::String("Write refused: the request did not come from the Jarvo dashboard.".to_owned()),
    );
    let mut mapa = Map::new();
    mapa.insert("blad".to_owned(), Value::Object(blad));
    odpowiedz_json(403, &Value::Object(mapa))
}

fn json_detail(tekst: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert("detail".to_owned(), Value::String(tekst.to_owned()));
    Value::Object(mapa)
}

/// `blad(status, kod, komunikat, komunikat_en)` z `trasy_rozmow.py`: `{"blad": {"kod", "komunikat", "komunikat_en"}}`.
pub(crate) fn blad(status: u16, kod: &str, pl: &str, en: &str) -> Response {
    let mut wewnatrz = Map::new();
    wewnatrz.insert("kod".to_owned(), Value::String(kod.to_owned()));
    wewnatrz.insert("komunikat".to_owned(), Value::String(pl.to_owned()));
    wewnatrz.insert("komunikat_en".to_owned(), Value::String(en.to_owned()));
    let mut mapa = Map::new();
    mapa.insert("blad".to_owned(), Value::Object(wewnatrz));
    odpowiedz_json(status, &Value::Object(mapa))
}

/// `ochrona.utajnij`: wzorce `infra_zasady::ukryj_sekrety` z tym samym znacznikiem co Python (`[ukryte]`).
pub(crate) fn utajnij(tekst: &str) -> String {
    let znacznik = jarvo_rdzen::infra_zasady::ZNACZNIK;
    if !tekst.contains(znacznik) {
        let (wynik, n) = jarvo_rdzen::infra_zasady::ukryj_sekrety(tekst);
        return if n == 0 { wynik } else { wynik.replace(znacznik, UKRYTE) };
    }
    let mut oslona = String::from("\u{1}jarvo-znacznik");
    while tekst.contains(&oslona) {
        oslona.push('_');
    }
    let wejscie = tekst.replace(znacznik, &oslona);
    let (wynik, n) = jarvo_rdzen::infra_zasady::ukryj_sekrety(&wejscie);
    let wynik = if n == 0 { wynik } else { wynik.replace(znacznik, UKRYTE) };
    wynik.replace(&oslona, znacznik)
}

fn odpowiedz_json(status: u16, wartosc: &Value) -> Response {
    let cialo = json_kompakt(wartosc);
    let mut odp = Response::new(Body::from(cialo));
    *odp.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    odp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    odp
}

/// JSON jak `JSONResponse` FastAPI: `ensure_ascii=False`, `separators=(",", ":")`, kolejność kluczy zachowana.
fn json_kompakt(wartosc: &Value) -> String {
    let mut out = String::new();
    pisz_json(wartosc, &mut out);
    out
}

fn pisz_json(wartosc: &Value, out: &mut String) {
    match wartosc {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&i.to_string());
            } else if let Some(u) = n.as_u64() {
                out.push_str(&u.to_string());
            } else if let Some(f) = n.as_f64() {
                out.push_str(&jarvo_rdzen::fundament::json::repr_float(f));
            } else {
                out.push_str(&n.to_string());
            }
        }
        Value::String(s) => pisz_json_napis(s, out),
        Value::Array(lista) => {
            out.push('[');
            for (i, x) in lista.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pisz_json(x, out);
            }
            out.push(']');
        }
        Value::Object(mapa) => {
            out.push('{');
            for (i, (k, v)) in mapa.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pisz_json_napis(k, out);
                out.push(':');
                pisz_json(v, out);
            }
            out.push('}');
        }
    }
}

fn pisz_json_napis(s: &str, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => {
                let kod = c as u32;
                out.push_str("\\u00");
                out.push(HEX[((kod >> 4) & 0xf) as usize] as char);
                out.push(HEX[(kod & 0xf) as usize] as char);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
