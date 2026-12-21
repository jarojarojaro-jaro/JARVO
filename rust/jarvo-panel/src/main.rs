//! Serwer panelu Jarva w Ruście (Axum) na pętli zwrotnej: wspólny styk HTTP wtyczki `jarvo-hq` i ochrona jak w
//! FastAPI (`404`, `405`, kolejność i bajty JSON) oraz `ochrona.py` (CSRF zapisu i odczytu). Trasy grup `karty`,
//! `raporty`, `os_floty`, `rozmowy` i `strumien` są w osobnych plikach.

mod karty;
mod os_floty;
mod raporty;
mod rozmowy;
mod strumien;

use std::borrow::Cow;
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
const CSRF_ODCZYT_PL: &str = "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.";
const CSRF_ODCZYT_EN: &str = "Read refused: the request did not come from the Jarvo dashboard.";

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
    let hub = strumien::Hub::default();
    let aplikacja = aplikacja(home, Arc::new(klucz), hub.clone());
    {
        let mut wyjscie = std::io::stdout().lock();
        writeln!(wyjscie, "{adres}").map_err(|e| format!("stdout: {e}"))?;
        wyjscie.flush().map_err(|e| format!("stdout: {e}"))?;
    }
    axum::serve(nasluch, aplikacja)
        .with_graceful_shutdown(czekaj_na_eof(hub))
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

async fn czekaj_na_eof(hub: strumien::Hub) {
    let mut stdin = tokio::io::stdin();
    let mut bufor = [0u8; 1024];
    while let Ok(n) = stdin.read(&mut bufor).await {
        if n == 0 {
            break;
        }
    }
    hub.zamknij_wszystkie();
}

fn aplikacja(home: PathBuf, klucz: Arc<String>, hub: strumien::Hub) -> Router {
    let hq = karty::router(home.clone())
        .merge(raporty::router(home.clone(), hub.clone()))
        .merge(os_floty::router(home.clone()))
        .merge(rozmowy::router(home, hub.clone()))
        .merge(strumien::router(hub));
    let trasy = Router::new()
        .nest(PREFIX_WTYCZKI, hq)
        .fallback(nie_znaleziono)
        .route_layer(middleware::from_fn(wymagaj_csrf));
    Router::new()
        .fallback_service(trasy)
        .layer(middleware::from_fn_with_state(klucz, brama))
}

async fn brama(State(klucz): State<Arc<String>>, mut req: Request, next: Next) -> Response {
    if let Some(odmowa) = odmowa_autoryzacji(req.headers(), klucz.as_bytes()) {
        return odmowa;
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

fn odmowa_autoryzacji(naglowki: &HeaderMap, klucz: &[u8]) -> Option<Response> {
    let podany = naglowki.get("x-jarvo-panel").map(HeaderValue::as_bytes);
    if podany.is_some_and(|p| rowne(p, klucz)) {
        None
    } else {
        Some(odpowiedz_json(401, &json!({"detail": "Unauthenticated"})))
    }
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
        let host = naglowek(naglowki, "host");
        if !origin_zgadza_sie(origin.as_ref(), host.as_deref().unwrap_or("")) {
            return true;
        }
    } else if !wlasny {
        return true;
    }
    if !wlasny {
        let typ_h = naglowek(naglowki, "content-type");
        let typ = typ_h.as_deref().unwrap_or("");
        let typ = typ.split(';').next().unwrap_or("").trim();
        if !typ.eq_ignore_ascii_case("application/json") {
            return true;
        }
    }
    false
}

fn naglowek<'a>(naglowki: &'a HeaderMap, nazwa: &str) -> Option<Cow<'a, str>> {
    naglowki.get(nazwa).map(|v| match v.to_str() {
        Ok(s) => Cow::Borrowed(s),
        Err(_) => Cow::Owned(v.as_bytes().iter().map(|&b| b as char).collect()),
    })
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

/// `tylko_ta_strona` z `trasy_rozmow.py`: odczyt tylko z karty panelu albo wpisany adres (`Sec-Fetch-Site` inne niż
/// `same-origin`/`none` = 403 `csrf`; brak i pusta wartość przechodzą).
pub(crate) fn odmowa_odczytu(naglowki: &HeaderMap) -> Option<Response> {
    let skad_h = naglowek(naglowki, "sec-fetch-site");
    let skad = jarvo_rdzen::system::py_strip(skad_h.as_deref().unwrap_or(""));
    if !skad.is_empty()
        && !skad.eq_ignore_ascii_case("same-origin")
        && !skad.eq_ignore_ascii_case("none")
    {
        return Some(blad(403, "csrf", CSRF_ODCZYT_PL, CSRF_ODCZYT_EN));
    }
    None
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

#[cfg(test)]
mod testy {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::HeaderName;

    fn naglowki(pary: &[(&str, &str)]) -> HeaderMap {
        let mut mapa = HeaderMap::new();
        for (nazwa, wartosc) in pary {
            mapa.insert(
                HeaderName::from_bytes(nazwa.as_bytes()).unwrap(),
                HeaderValue::from_bytes(wartosc.as_bytes()).unwrap(),
            );
        }
        mapa
    }

    #[test]
    fn autoryzacja_klucz_panelu() {
        let klucz = b"0123456789abcdef0123456789abcdef";
        let ok = naglowki(&[("x-jarvo-panel", "0123456789abcdef0123456789abcdef")]);
        assert!(odmowa_autoryzacji(&ok, klucz).is_none());
        for zly in [
            "",
            "0123456789abcdef0123456789abcdee",
            "0123456789abcdef0123456789abcde",
            "0123456789abcdef0123456789abcdef0",
            " 0123456789abcdef0123456789abcdef",
            "0123456789abcdef0123456789abcdef ",
        ] {
            let nag = naglowki(&[("x-jarvo-panel", zly)]);
            let odp = odmowa_autoryzacji(&nag, klucz).expect("zły klucz ma dać 401");
            assert_eq!(odp.status(), StatusCode::UNAUTHORIZED, "{zly:?}");
        }
        let brak = naglowki(&[]);
        assert_eq!(
            odmowa_autoryzacji(&brak, klucz).unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn autoryzacja_nieutf8_odrzucona() {
        let mut nag = HeaderMap::new();
        nag.insert(
            HeaderName::from_static("x-jarvo-panel"),
            HeaderValue::from_bytes(&[0xff]).unwrap(),
        );
        let odp = odmowa_autoryzacji(&nag, b"0123456789abcdef0123456789abcdef").unwrap();
        assert_eq!(odp.status(), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn rowne_porownuje_bajty() {
        assert!(rowne(b"abc", b"abc"));
        assert!(rowne(b"", b""));
        assert!(!rowne(b"abc", b"abd"));
        assert!(!rowne(b"abc", b"ab"));
        assert!(!rowne(b"\xff", b"\xfe"));
    }

    #[tokio::test]
    async fn odmowa_autoryzacji_ma_401_json() {
        let brak = naglowki(&[]);
        let odp = odmowa_autoryzacji(&brak, b"klucz").unwrap();
        assert_eq!(odp.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            odp.headers()
                .get(axum::http::header::CONTENT_TYPE)
                .unwrap()
                .as_bytes(),
            b"application/json"
        );
        let cialo = to_bytes(odp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&cialo[..], r#"{"detail":"Unauthenticated"}"#.as_bytes());
    }

    #[test]
    fn csrf_macierz_regul() {
        let przypadki: &[(&str, &[(&str, &str)], bool)] = &[
            (
                "POST",
                &[
                    ("sec-fetch-site", "cross-site"),
                    ("origin", "https://zla.example"),
                    ("content-type", "text/plain"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("sec-fetch-site", "same-site"),
                    ("origin", "http://localhost:9120"),
                    ("host", "localhost:9119"),
                    ("content-type", "text/plain"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("sec-fetch-site", "same-site"),
                    ("origin", "http://localhost:9120"),
                    ("host", "localhost:9119"),
                    ("content-type", "application/json"),
                    ("x-jarvo-request", "1"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("sec-fetch-site", "cross-site"),
                    ("origin", "null"),
                    ("content-type", "text/plain"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("origin", "null"),
                    ("host", "localhost:9119"),
                    ("content-type", "application/json"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("origin", "http://localhost:9120"),
                    ("host", "localhost:9119"),
                    ("content-type", "application/json"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("origin", "http://localhost:9119"),
                    ("host", "localhost:9119"),
                    ("content-type", "text/plain"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("origin", "http://LOCALHOST:9119"),
                    ("host", "localhost:9119"),
                    ("content-type", "application/json"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("origin", "https://jarvo.example"),
                    ("host", "jarvo.example"),
                    ("content-type", "application/json"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("origin", "ftp://localhost:9119"),
                    ("host", "localhost:9119"),
                    ("content-type", "application/json"),
                ],
                true,
            ),
            ("POST", &[], true),
            ("POST", &[("content-type", "application/json")], true),
            ("POST", &[("x-jarvo-request", "1")], false),
            (
                "POST",
                &[
                    ("x-jarvo-request", "0"),
                    ("content-type", "application/json"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("sec-fetch-site", "same-origin"),
                    ("content-type", "application/json; charset=utf-8"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("sec-fetch-site", "same-origin"),
                    ("content-type", "multipart/form-data; boundary=x"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("sec-fetch-site", "same-origin"),
                    ("content-type", "application/octet-stream"),
                    ("x-jarvo-request", "1"),
                ],
                false,
            ),
            (
                "PUT",
                &[
                    ("sec-fetch-site", "same-site"),
                    ("content-type", "application/json"),
                ],
                true,
            ),
            ("DELETE", &[], true),
            ("PATCH", &[("x-jarvo-request", "1")], false),
            ("GET", &[("sec-fetch-site", "cross-site")], false),
            ("HEAD", &[], false),
            ("OPTIONS", &[("origin", "http://localhost:9120")], false),
            ("POST", &[("sec-fetch-site", "")], true),
            (
                "POST",
                &[
                    ("sec-fetch-site", "  same-origin  "),
                    ("content-type", "application/json"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("sec-fetch-site", "SAME-ORIGIN"),
                    ("content-type", "application/json"),
                ],
                false,
            ),
            ("POST", &[("x-jarvo-request", " 1 ")], false),
            (
                "POST",
                &[
                    ("origin", "http://localhost:9119/panel?x=1#frag"),
                    ("host", "localhost:9119"),
                    ("content-type", "application/json"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("origin", "http://localhost:9119.evil"),
                    ("host", "localhost:9119"),
                    ("content-type", "application/json"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("origin", "http://localhost:9119"),
                    ("host", " localhost:9119 "),
                    ("content-type", "application/json"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("origin", "http://localhost:9119"),
                    ("content-type", "application/json"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("sec-fetch-site", "same-origin"),
                    ("origin", "http://evil"),
                    ("content-type", "application/json"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("origin", "HTTP://LOCALHOST:9119"),
                    ("host", "localhost:9119"),
                    ("content-type", "application/json"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("origin", "http://"),
                    ("host", ""),
                    ("content-type", "application/json"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("origin", "http://localhost:9119"),
                    ("host", "localhost:9119"),
                    ("content-type", "APPLICATION/JSON"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("origin", "http://localhost:9119"),
                    ("host", "localhost:9119"),
                    ("x-jarvo-request", "1"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("origin", "http://evil"),
                    ("host", "localhost:9119"),
                    ("x-jarvo-request", "1"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("origin", "null"),
                    ("host", "localhost:9119"),
                    ("x-jarvo-request", "1"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("sec-fetch-site", "same-site"),
                    ("origin", "http://localhost:9119"),
                    ("host", "localhost:9119"),
                    ("content-type", "application/json"),
                    ("x-jarvo-request", "1"),
                ],
                true,
            ),
            (
                "post",
                &[
                    ("sec-fetch-site", "cross-site"),
                    ("content-type", "application/json"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("x-jarvo-request", "1"),
                    ("content-type", "text/plain"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("sec-fetch-site", "same-origin"),
                    ("content-type", "application/json;charset=utf-8"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("sec-fetch-site", "cross-site"),
                    ("content-type", "application/json"),
                    ("x-jarvo-request", "1"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("origin", "https://jarvo.example"),
                    ("host", "JARVO.EXAMPLE"),
                    ("content-type", "application/json"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("origin", "http://localhost:9119/"),
                    ("host", "localhost:9119"),
                    ("content-type", "application/json"),
                ],
                false,
            ),
            (
                "POST",
                &[
                    ("origin", "http://user@localhost:9119"),
                    ("host", "localhost:9119"),
                    ("content-type", "application/json"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("origin", "http://localhost:9119"),
                    ("host", "localhost:9119/evil"),
                    ("content-type", "application/json"),
                ],
                true,
            ),
            (
                "POST",
                &[
                    ("origin", "http://localhost:9119"),
                    ("host", ""),
                    ("content-type", "application/json"),
                ],
                true,
            ),
        ];
        for &(metoda, pary, odrzucone) in przypadki {
            let nag = naglowki(pary);
            assert_eq!(powod_odmowy(metoda, &nag), odrzucone, "{metoda} {pary:?}");
        }
    }

    #[test]
    fn csrf_nieutf8_sec_fetch_site_odrzucone() {
        let mut nag = HeaderMap::new();
        nag.insert(
            HeaderName::from_static("sec-fetch-site"),
            HeaderValue::from_bytes(&[0xff]).unwrap(),
        );
        assert!(powod_odmowy("POST", &nag));
    }

    #[test]
    fn odczyt_tylko_z_tej_strony() {
        for (wartosc, dozwolony) in [
            (None, true),
            (Some(""), true),
            (Some("   "), true),
            (Some("same-origin"), true),
            (Some(" SAME-ORIGIN "), true),
            (Some("none"), true),
            (Some(" NONE "), true),
            (Some("same-site"), false),
            (Some("cross-site"), false),
            (Some("cross-site "), false),
            (Some("none-extra"), false),
        ] {
            let nag = match wartosc {
                Some(v) => naglowki(&[("sec-fetch-site", v)]),
                None => HeaderMap::new(),
            };
            let odp = odmowa_odczytu(&nag);
            assert_eq!(odp.is_none(), dozwolony, "{wartosc:?}");
            if let Some(odp) = odp {
                assert_eq!(odp.status(), StatusCode::FORBIDDEN);
            }
        }
    }

    #[test]
    fn odczyt_nieutf8_to_obce_pochodzenie() {
        let mut nag = HeaderMap::new();
        nag.insert(
            HeaderName::from_static("sec-fetch-site"),
            HeaderValue::from_bytes(&[0xff]).unwrap(),
        );
        assert_eq!(odmowa_odczytu(&nag).unwrap().status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn csrf_odpowiedz_403_json() {
        let odp = odpowiedz_csrf();
        assert_eq!(odp.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            odp.headers()
                .get(axum::http::header::CONTENT_TYPE)
                .unwrap()
                .as_bytes(),
            b"application/json"
        );
        let cialo = to_bytes(odp.into_body(), usize::MAX).await.unwrap();
        let oczekiwane = concat!(
            "{\"blad\":{\"kod\":\"csrf\",\"komunikat\":",
            "\"Odmowa zapisu: żądanie nie przyszło z panelu Jarvo.\",",
            "\"komunikat_en\":\"Write refused: the request did not come from the Jarvo dashboard.\"}}"
        );
        assert_eq!(&cialo[..], oczekiwane.as_bytes());
    }

    #[tokio::test]
    async fn odczyt_csrf_ma_403_json() {
        let nag = naglowki(&[("sec-fetch-site", "cross-site")]);
        let odp = odmowa_odczytu(&nag).unwrap();
        assert_eq!(odp.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            odp.headers()
                .get(axum::http::header::CONTENT_TYPE)
                .unwrap()
                .as_bytes(),
            b"application/json"
        );
        let cialo = to_bytes(odp.into_body(), usize::MAX).await.unwrap();
        let oczekiwane = concat!(
            "{\"blad\":{\"kod\":\"csrf\",\"komunikat\":",
            "\"Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.\",",
            "\"komunikat_en\":\"Read refused: the request did not come from the Jarvo dashboard.\"}}"
        );
        assert_eq!(&cialo[..], oczekiwane.as_bytes());
    }
}
