//! Serwer panelu Jarva w Ruście (Axum) na pętli zwrotnej: wspólny styk HTTP wtyczki `jarvo-hq` i ochrona jak w
//! FastAPI (`404`, `405`, kolejność i bajty JSON) oraz `ochrona.py` (CSRF zapisu). Trasy grupy `karty` są w `karty.rs`.

mod karty;

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use serde::Serialize;
use serde_json::json;
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

const PREFIX_WTYCZKI: &str = "/api/plugins/jarvo-hq";
const PORT_DOMYSLNY: u16 = 9121;
const KLUCZ_MIN: usize = 32;
const UKRYTE: &str = "[ukryte]";
const METODY_ZAPISU: [&str; 4] = ["POST", "PUT", "PATCH", "DELETE"];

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
    while let Ok(n) = stdin.read(&mut bufor).await {
        if n == 0 {
            break;
        }
    }
}

fn aplikacja(home: PathBuf, klucz: Arc<String>) -> Router {
    let trasy = Router::new()
        .nest(PREFIX_WTYCZKI, karty::router(home))
        .fallback(nie_znaleziono)
        .route_layer(middleware::from_fn(wymagaj_csrf));
    Router::new()
        .fallback_service(trasy)
        .layer(middleware::from_fn_with_state(klucz, brama))
}

async fn brama(State(klucz): State<Arc<String>>, mut req: Request, next: Next) -> Response {
    let podany = req.headers().get("x-jarvo-panel").map(|v| v.as_bytes());
    if !podany.is_some_and(|p| rowne(p, klucz.as_bytes())) {
        return odpowiedz_json(401, &json!({"detail": "Unauthenticated"}));
    }
    if *req.method() == Method::HEAD {
        *req.method_mut() = Method::from_bytes(b"JARVO-HEAD").expect("metoda sondy");
    }
    let mut odp = next.run(req).await;
    if odp.status() == StatusCode::NOT_FOUND && !jest_json(&odp) {
        ustaw_json(&mut odp, 404, &json!({"detail": "Not Found"}));
    }
    if odp.status() == StatusCode::METHOD_NOT_ALLOWED {
        popraw_allow(&mut odp);
        if !jest_json(&odp) {
            ustaw_json(&mut odp, 405, &json!({"detail": "Method Not Allowed"}));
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
        .is_some_and(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        })
}

fn popraw_allow(odp: &mut Response) {
    let nowy = {
        let Some(allow) = odp.headers().get(header::ALLOW).and_then(|v| v.to_str().ok()) else {
            return;
        };
        let mut nowy = String::new();
        for metoda in allow.split(',').map(str::trim) {
            if metoda.is_empty() || metoda.eq_ignore_ascii_case("HEAD") {
                continue;
            }
            if !nowy.is_empty() {
                nowy.push_str(", ");
            }
            nowy.push_str(metoda);
        }
        nowy
    };
    if let Ok(wartosc) = HeaderValue::from_str(&nowy) {
        odp.headers_mut().insert(header::ALLOW, wartosc);
    }
}

async fn nie_znaleziono() -> Response {
    odpowiedz_json(404, &json!({"detail": "Not Found"}))
}

async fn wymagaj_csrf(req: Request, next: Next) -> Response {
    if powod_odmowy(req.method().as_str(), req.headers()) {
        return odpowiedz_csrf();
    }
    next.run(req).await
}

/// Reguły `ochrona.powod_odmowy` dla zapisu (POST, PUT, PATCH, DELETE): Sec-Fetch-Site, Origin wobec Host,
/// X-Jarvo-Request: 1 i Content-Type JSON. `true` = zapis odrzucony.
fn powod_odmowy(metoda: &str, naglowki: &HeaderMap) -> bool {
    if !METODY_ZAPISU.iter().any(|&m| metoda.eq_ignore_ascii_case(m)) {
        return false;
    }
    let wlasny = naglowek(naglowki, "x-jarvo-request").is_some_and(|v| v.trim() == "1");
    if let Some(skad) = naglowek(naglowki, "sec-fetch-site") {
        if !skad.trim().eq_ignore_ascii_case("same-origin") {
            return true;
        }
    } else if let Some(origin) = naglowek(naglowki, "origin") {
        if !origin_zgadza_sie(origin, naglowek(naglowki, "host").unwrap_or("")) {
            return true;
        }
    } else if !wlasny {
        return true;
    }
    if !wlasny {
        let typ = naglowek(naglowki, "content-type").unwrap_or("");
        let typ = typ.split(';').next().unwrap_or("").trim();
        if !typ.eq_ignore_ascii_case("application/json") {
            return true;
        }
    }
    false
}

fn naglowek<'a>(naglowki: &'a HeaderMap, nazwa: &str) -> Option<&'a str> {
    naglowki.get(nazwa).map(|v| v.to_str().unwrap_or(""))
}

fn origin_zgadza_sie(origin: &str, host: &str) -> bool {
    let Some((schemat, reszta)) = origin.trim().split_once("://") else {
        return false;
    };
    if !(schemat.eq_ignore_ascii_case("http") || schemat.eq_ignore_ascii_case("https")) {
        return false;
    }
    let netloc = reszta.split(['/', '?', '#']).next().unwrap_or("");
    !netloc.is_empty() && netloc.eq_ignore_ascii_case(host.trim())
}

fn odpowiedz_csrf() -> Response {
    blad(
        403,
        "csrf",
        "Odmowa zapisu: żądanie nie przyszło z panelu Jarvo.",
        "Write refused: the request did not come from the Jarvo dashboard.",
    )
}

/// `blad(status, kod, komunikat, komunikat_en)` z `trasy_rozmow.py`: `{"blad": {"kod", "komunikat", "komunikat_en"}}`.
pub(crate) fn blad(status: u16, kod: &str, pl: &str, en: &str) -> Response {
    odpowiedz_json(
        status,
        &json!({
            "blad": {
                "kod": kod,
                "komunikat": pl,
                "komunikat_en": en,
            }
        }),
    )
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

struct FormatterPythona;

impl serde_json::ser::Formatter for FormatterPythona {
    fn write_f64<W>(&mut self, writer: &mut W, value: f64) -> std::io::Result<()>
    where
        W: ?Sized + std::io::Write,
    {
        writer.write_all(jarvo_rdzen::fundament::json::repr_float(value).as_bytes())
    }
}

/// JSON jak `JSONResponse` FastAPI: `ensure_ascii=False`, `separators=(",", ":")`, kolejność kluczy zachowana,
/// liczby zmiennoprzecinkowe jak w Pythonie.
fn cialo_json(wartosc: &serde_json::Value) -> Vec<u8> {
    let mut cialo: Vec<u8> = Vec::new();
    let mut serializator = serde_json::Serializer::with_formatter(&mut cialo, FormatterPythona);
    wartosc
        .serialize(&mut serializator)
        .expect("serializacja JSON do pamięci");
    cialo
}

fn ustaw_json(odp: &mut Response, status: u16, wartosc: &serde_json::Value) {
    *odp.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    *odp.body_mut() = Body::from(cialo_json(wartosc));
    let naglowki = odp.headers_mut();
    let _ = naglowki.remove(header::CONTENT_LENGTH);
    naglowki.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
}

pub(crate) fn odpowiedz_json(status: u16, wartosc: &serde_json::Value) -> Response {
    let mut odp = Response::new(Body::empty());
    ustaw_json(&mut odp, status, wartosc);
    odp
}
