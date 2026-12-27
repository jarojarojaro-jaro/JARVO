//! Lokalne wejście panelu Jarva (`127.0.0.1:port`): strażnik Host/Origin i sesji Hermesa
//! (`web_server.py` + lokalny token z `siec.py`), trasy `hq` bez zmian, a strony, API i WS
//! Hermesa przekazywane na prywatny `127.0.0.1:hermes_port`; tras pluginów Jarva Hermes nie dostaje (404).
//! Ochrona sesji i normalizacja `HEAD`/404/405 działają przed dispatch całego routera; normalizacja
//! dotyczy tylko ścieżek pluginów Jarva, a bilety plikowe Hermesa trafiają wyłącznie do Hermesa.

use std::borrow::Cow;
use std::convert::Infallible;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use hyper::body::Incoming;
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde_json::json;
use tokio::net::TcpStream;
use url::form_urlencoded;

const PREFIX_HQ: &str = "/api/plugins/jarvo-hq";
const PREFIX_WIEDZA: &str = "/api/plugins/jarvo-wiedza";
const METODA_SONDY: &str = "JARVO-HEAD";
const LIMIT_HTML: usize = 16 * 1024 * 1024;
const ODMOWA_HOSTA: &str = concat!(
    "Invalid Host header. Dashboard requests must use the ",
    "bound hostname or the configured public hostname."
);
const PUBLICZNE_API: [&str; 8] = [
    "/api/health",
    "/api/status",
    "/api/config/defaults",
    "/api/config/schema",
    "/api/model/info",
    "/api/dashboard/themes",
    "/api/dashboard/plugins",
    "/api/cron/fire",
];
const BILETY_HERMESA: [&str; 2] = ["/api/fs/download", "/api/files/stream"];

#[derive(Debug, Clone)]
struct Stan {
    hermes_port: u16,
    port: u16,
    klucz: Arc<String>,
    dist: PathBuf,
}

#[derive(Debug, Clone)]
struct Przelot {
    stan: Arc<Stan>,
}

type Przyszlosc = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

impl tower::Service<Request> for Przelot {
    type Response = Response;
    type Error = Infallible;
    type Future = Przyszlosc;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request) -> Self::Future {
        let stan = self.stan.clone();
        Box::pin(async move { Ok(przelot(stan, req).await) })
    }
}

/// Warstwa lokalnego frontu: `hq` ma już prefiks i CSRF; tu dostaje ochronę sesji/Host i fallback
/// do Hermesa. `dist`: katalog `dist` wtyczki ze wstawką lekkiego startu (`powloka.rs`).
pub(crate) fn router(
    hq: axum::Router,
    hermes_port: u16,
    port: u16,
    klucz: std::sync::Arc<String>,
    dist: PathBuf,
) -> axum::Router {
    let stan = Arc::new(Stan {
        hermes_port,
        port,
        klucz,
        dist,
    });
    Router::new()
        .fallback_service(hq.fallback_service(Przelot { stan: stan.clone() }))
        .layer(middleware::from_fn_with_state(stan, brama))
}

async fn brama(State(stan): State<Arc<Stan>>, mut req: Request, next: Next) -> Response {
    let ws = jest_ws(&req);
    let host = match host_z_naglowkow(req.headers()) {
        Some(host) if host_poprawny(host) => host.to_owned(),
        _ => return odmowa_hosta(ws),
    };
    if !origin_dobry(req.headers(), &host, stan.port) {
        return odmowa_originu(ws);
    }
    let (jest_plugin, sesja_ok, wymaga, bilet) = {
        let sciezka = sciezka_kanoniczna(req.uri().path());
        let sciezka = sciezka.as_ref();
        let surowa = req.uri().path();
        let jest_plugin = jest_sciezka_pluginu_jarva(surowa) || jest_sciezka_pluginu_jarva(sciezka);
        let sesja_ok = if ws {
            token_ws(req.uri().query(), stan.klucz.as_str())
        } else {
            token_http(req.headers(), sciezka, req.uri().query(), stan.klucz.as_str())
        };
        (
            jest_plugin,
            sesja_ok,
            !ws && (jest_plugin || wymaga_sesji(surowa) || wymaga_sesji(sciezka)),
            !ws && if jest_plugin {
                !sesja_ok && crate::pliki::wpuszcza_bilet(req.method(), sciezka, req.uri().query())
            } else {
                jest_bilet_hermesa(&req, sciezka)
            },
        )
    };
    if ws && !sesja_ok {
        return odmowa_ws();
    }
    if !ws && wymaga && !sesja_ok && !bilet {
        return crate::odpowiedz_json(401, &json!({"detail": "Unauthorized"}));
    }
    if jest_plugin && *req.method() == Method::HEAD {
        *req.method_mut() = Method::from_bytes(METODA_SONDY.as_bytes()).expect("metoda sondy");
    }
    let sciezka_odp = req.uri().path().to_owned();
    let mut odp = next.run(req).await;
    if jest_plugin {
        if odp.status() == StatusCode::NOT_FOUND && !jest_json(&odp) {
            zamien_na_json(&mut odp, 404, &json!({"detail": "Not Found"}));
        }
        if odp.status() == StatusCode::METHOD_NOT_ALLOWED {
            popraw_allow(&mut odp, &sciezka_odp);
            if !jest_json(&odp) {
                zamien_na_json(&mut odp, 405, &json!({"detail": "Method Not Allowed"}));
            }
        }
    }
    odp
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

fn popraw_allow(odp: &mut Response, sciezka: &str) {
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
    // FastAPI zwraca Allow z pierwszej zarejestrowanej trasy dla ścieżki; /update ma GET przed POST.
    let nowy = if sciezka == "/api/plugins/jarvo-hq/update" && nowy == "GET, POST" {
        "GET".to_owned()
    } else {
        nowy
    };
    if let Ok(wartosc) = HeaderValue::from_str(&nowy) {
        odp.headers_mut().insert(header::ALLOW, wartosc);
    }
}

fn zamien_na_json(odp: &mut Response, status: u16, wartosc: &serde_json::Value) {
    let allow = odp.headers().get(header::ALLOW).cloned();
    *odp = crate::odpowiedz_json(status, wartosc);
    if let Some(allow) = allow {
        odp.headers_mut().insert(header::ALLOW, allow);
    }
}

fn pusta(status: StatusCode) -> Response {
    let mut odp = Response::new(Body::empty());
    *odp.status_mut() = status;
    odp
}

fn odmowa_hosta(ws: bool) -> Response {
    if ws {
        return pusta(StatusCode::FORBIDDEN);
    }
    crate::odpowiedz_json(400, &json!({"detail": ODMOWA_HOSTA}))
}

fn odmowa_originu(ws: bool) -> Response {
    if ws {
        return pusta(StatusCode::FORBIDDEN);
    }
    crate::odpowiedz_json(403, &json!({"detail": "Origin spoza panelu Jarva"}))
}

fn odmowa_ws() -> Response {
    pusta(StatusCode::FORBIDDEN)
}

fn blad_hermesa() -> Response {
    crate::odpowiedz_json(502, &json!({"detail": "Bad Gateway"}))
}

fn host_z_naglowkow(headers: &HeaderMap) -> Option<&str> {
    let mut wszystkie = headers.get_all(header::HOST).iter();
    let pierwszy = wszystkie.next()?;
    if wszystkie.next().is_some() {
        return None;
    }
    pierwszy.to_str().ok()
}

fn host_poprawny(host: &str) -> bool {
    autorytet(host).is_some_and(|(host, _)| jest_loopback(&host))
}

fn jest_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

fn autorytet(tekst: &str) -> Option<(String, Option<u16>)> {
    let v = tekst.trim();
    if v.is_empty()
        || v.contains("://")
        || v.chars()
            .any(|c| c.is_control() || matches!(c, '"' | '\'' | '<' | '>' | ' ' | '/' | '?' | '#' | '@' | '\\'))
    {
        return None;
    }
    if let Some(rest) = v.strip_prefix('[') {
        let koniec = rest.find(']')?;
        let host = &rest[..koniec];
        if !host.contains(':') {
            return None;
        }
        let reszta = &rest[koniec + 1..];
        let port = if reszta.is_empty() {
            None
        } else {
            let p = reszta.strip_prefix(':')?;
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(p.parse::<u16>().ok()?)
        };
        return Some((host.to_ascii_lowercase(), port));
    }
    if v.matches(':').count() > 1 {
        return None;
    }
    if let Some((host, port)) = v.rsplit_once(':') {
        if host.is_empty() || port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        return Some((host.to_ascii_lowercase(), Some(port.parse::<u16>().ok()?)));
    }
    Some((v.to_ascii_lowercase(), None))
}

fn origin_dobry(headers: &HeaderMap, host: &str, port: u16) -> bool {
    let mut wartosci = headers.get_all(header::ORIGIN).iter();
    let Some(wartosc) = wartosci.next() else {
        return true;
    };
    if wartosci.next().is_some() {
        return false;
    }
    let Ok(origin) = wartosc.to_str() else {
        return false;
    };
    origin_poprawny(origin, host, port)
}

fn origin_poprawny(origin: &str, host: &str, port: u16) -> bool {
    let origin = origin.trim();
    if origin.is_empty() {
        return true;
    }
    let Some((schemat, reszta)) = origin.split_once("://") else {
        return false;
    };
    if !(schemat.eq_ignore_ascii_case("http") || schemat.eq_ignore_ascii_case("https")) {
        return false;
    }
    let Some((host_orig, port_orig)) = autorytet(reszta) else {
        return false;
    };
    if !jest_loopback(&host_orig) {
        return false;
    }
    let host = host.trim();
    if reszta.eq_ignore_ascii_case(host) {
        return true;
    }
    let efektywny = port_orig.unwrap_or(if schemat.eq_ignore_ascii_case("https") { 443 } else { 80 });
    let zaufany = if port != 0 {
        Some(port)
    } else {
        autorytet(host).and_then(|(_, p)| p)
    };
    zaufany == Some(efektywny)
}

fn wymaga_sesji(sciezka: &str) -> bool {
    sciezka.starts_with("/api/")
        && !PUBLICZNE_API.contains(&sciezka)
        && !sciezka.starts_with("/api/mcp/oauth/callback/")
}

fn token_http(headers: &HeaderMap, sciezka: &str, query: Option<&str>, klucz: &str) -> bool {
    if klucz.is_empty() {
        return false;
    }
    if token_z_naglowkow(headers, klucz.as_bytes()) {
        return true;
    }
    sciezka == "/api/files/download"
        && parametr_zapytania(query, "token").is_some_and(|t| rowne(t.as_bytes(), klucz.as_bytes()))
}

fn token_ws(query: Option<&str>, klucz: &str) -> bool {
    !klucz.is_empty() && parametr_zapytania(query, "token").is_some_and(|t| rowne(t.as_bytes(), klucz.as_bytes()))
}

fn jest_bilet_hermesa(req: &Request, sciezka: &str) -> bool {
    *req.method() == Method::GET
        && BILETY_HERMESA.contains(&sciezka)
        && parametr_zapytania(req.uri().query(), "ticket").is_some_and(|t| !t.is_empty())
}

fn token_z_naglowkow(headers: &HeaderMap, klucz: &[u8]) -> bool {
    if klucz.is_empty() {
        return false;
    }
    if headers
        .get("x-hermes-session-token")
        .is_some_and(|v| rowne(v.as_bytes(), klucz))
    {
        return true;
    }
    headers.get(header::AUTHORIZATION).is_some_and(|v| {
        let b = v.as_bytes();
        b.starts_with(b"Bearer ") && rowne(&b[7..], klucz)
    })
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

fn parametr_zapytania(query: Option<&str>, nazwa: &str) -> Option<String> {
    let mut wynik = None;
    if let Some(q) = query {
        for (k, v) in form_urlencoded::parse(q.as_bytes()) {
            if k.as_ref() == nazwa {
                wynik = Some(v.into_owned());
            }
        }
    }
    wynik
}

/// Ścieżka do decyzji o bezpieczeństwie: dekoduje procenty, traktuje `\` jak `/` i rozwiązuje
/// puste segmenty, `.` oraz `..`, żeby walidacja nie dała się ominąć wariantem URI.
fn sciezka_kanoniczna(sciezka: &str) -> Cow<'_, str> {
    if (sciezka.starts_with('/') || sciezka == "*")
        && !sciezka.contains('%')
        && !sciezka.contains('\\')
        && !sciezka.contains("//")
        && !sciezka.contains("/.")
    {
        return Cow::Borrowed(sciezka);
    }
    let dekodowana = percent_encoding::percent_decode_str(sciezka).decode_utf8_lossy();
    let zamienione = dekodowana.replace('\\', "/");
    let zaczyna = zamienione.starts_with('/');
    let gwiazdka = zamienione == "*";
    let mut segmenty: Vec<&str> = Vec::new();
    let mut koncowy_ukosnik = zamienione.ends_with('/');
    for segment in zamienione.split('/') {
        match segment {
            "" | "." => koncowy_ukosnik = true,
            ".." => {
                segmenty.pop();
                koncowy_ukosnik = true;
            }
            _ => {
                segmenty.push(segment);
                koncowy_ukosnik = false;
            }
        }
    }
    let mut wynik = String::with_capacity(zamienione.len() + 1);
    if zaczyna || (!gwiazdka && !zamienione.is_empty()) {
        wynik.push('/');
    }
    for (i, segment) in segmenty.iter().enumerate() {
        if i > 0 {
            wynik.push('/');
        }
        wynik.push_str(segment);
    }
    if koncowy_ukosnik && !wynik.ends_with('/') {
        wynik.push('/');
    }
    if wynik.is_empty() && zaczyna {
        wynik.push('/');
    }
    Cow::Owned(wynik)
}

fn jest_sciezka_pluginu_jarva(sciezka: &str) -> bool {
    [PREFIX_HQ, PREFIX_WIEDZA]
        .iter()
        .any(|p| sciezka == *p || sciezka.strip_prefix(*p).is_some_and(|r| r.starts_with('/')))
}

fn jest_ws(req: &Request) -> bool {
    req.headers()
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("websocket")))
}

async fn przelot(stan: Arc<Stan>, req: Request) -> Response {
    let jest_plugin = {
        let sciezka = sciezka_kanoniczna(req.uri().path());
        jest_sciezka_pluginu_jarva(req.uri().path()) || jest_sciezka_pluginu_jarva(sciezka.as_ref())
    };
    if jest_plugin {
        return crate::odpowiedz_json(404, &json!({"detail": "Not Found"}));
    }
    if jest_ws(&req) {
        przelot_ws(stan, req).await
    } else {
        przelot_http(stan, req).await
    }
}

async fn przelot_http(stan: Arc<Stan>, req: Request) -> Response {
    let (czesci, cialo) = req.into_parts();
    let Some(uri) = uri_do_hermesa(&czesci.uri) else {
        return crate::odpowiedz_json(400, &json!({"detail": "Bad Request"}));
    };
    let metoda = czesci.method;
    let wstawka = if crate::powloka::dotyczy(&metoda, &czesci.uri) {
        crate::powloka::wstawka(&stan.dist)
    } else {
        None
    };
    let mut naglowki = naglowki_do_hermesa(&czesci.headers, stan.hermes_port, false);
    if wstawka.is_some() {
        // Wersja strony zawiera też wersję wtyczki. Nawet przy niezmienionym Hermesie potrzebujemy
        // całego HTML do wstawienia nowych adresów, a nie 304 ani skompresowanego dokumentu.
        naglowki.remove(header::IF_NONE_MATCH);
        naglowki.remove(header::IF_MODIFIED_SINCE);
        naglowki.remove(header::ACCEPT_ENCODING);
    }
    let (res, _sender) = match wyslij_do_hermesa(&stan, metoda.clone(), uri, naglowki, cialo).await {
        Ok(pary) => pary,
        Err(odp) => return odp,
    };
    odpowiedz_http(res, &metoda, stan.klucz.as_str(), wstawka.as_deref()).await
}

async fn przelot_ws(stan: Arc<Stan>, mut req: Request) -> Response {
    let klient_upgrade = hyper::upgrade::on(&mut req);
    let (czesci, cialo) = req.into_parts();
    let Some(uri) = uri_do_hermesa(&czesci.uri) else {
        return crate::odpowiedz_json(400, &json!({"detail": "Bad Request"}));
    };
    let metoda = czesci.method;
    let naglowki = naglowki_do_hermesa(&czesci.headers, stan.hermes_port, true);
    let (mut res, sender) = match wyslij_do_hermesa(&stan, metoda.clone(), uri, naglowki, cialo).await {
        Ok(pary) => pary,
        Err(odp) => return odp,
    };
    if res.status() != StatusCode::SWITCHING_PROTOCOLS {
        return odpowiedz_http(res, &metoda, stan.klucz.as_str(), None).await;
    }
    let hermes_upgrade = hyper::upgrade::on(&mut res);
    let (czesci, _cialo) = res.into_parts();
    let odp = Response::from_parts(czesci, Body::empty());
    tokio::spawn(async move {
        let _sender = sender;
        if let Ok((klient, hermes)) = tokio::try_join!(klient_upgrade, hermes_upgrade) {
            let mut klient = TokioIo::new(klient);
            let mut hermes = TokioIo::new(hermes);
            let _ = tokio::io::copy_bidirectional(&mut klient, &mut hermes).await;
        }
    });
    odp
}

async fn wyslij_do_hermesa(
    stan: &Stan,
    metoda: Method,
    uri: Uri,
    naglowki: HeaderMap,
    cialo: Body,
) -> Result<(axum::http::Response<Incoming>, http1::SendRequest<Body>), Response> {
    let adres = std::net::SocketAddr::from(([127, 0, 0, 1], stan.hermes_port));
    let strumien = TcpStream::connect(adres).await.map_err(|_| blad_hermesa())?;
    let _ = strumien.set_nodelay(true);
    let (mut sender, conn) = http1::handshake::<_, Body>(TokioIo::new(strumien))
        .await
        .map_err(|_| blad_hermesa())?;
    tokio::spawn(async move {
        let _ = conn.with_upgrades().await;
    });
    let mut out = Request::new(cialo);
    *out.method_mut() = metoda;
    *out.uri_mut() = uri;
    *out.version_mut() = axum::http::Version::HTTP_11;
    *out.headers_mut() = naglowki;
    let res = sender.send_request(out).await.map_err(|_| blad_hermesa())?;
    Ok((res, sender))
}

fn uri_do_hermesa(uri: &Uri) -> Option<Uri> {
    let tekst = uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
    tekst.parse::<Uri>().ok()
}

fn naglowki_do_hermesa(zrodlo: &HeaderMap, hermes_port: u16, ws: bool) -> HeaderMap {
    let mut cel = HeaderMap::with_capacity(zrodlo.len() + 2);
    let nazwane = nazwy_connection(zrodlo);
    for nazwa in zrodlo.keys() {
        if nazwa.as_str() == "host" || nazwa.as_str() == "origin" {
            continue;
        }
        if jest_forwardowany(nazwa) {
            continue;
        }
        let zachowaj_hop = ws && matches!(nazwa.as_str(), "connection" | "upgrade");
        if !zachowaj_hop && (jest_hop_by_hop(nazwa) || nazwane.contains(nazwa)) {
            continue;
        }
        for wartosc in zrodlo.get_all(nazwa.as_str()).iter() {
            cel.append(HeaderName::clone(nazwa), HeaderValue::clone(wartosc));
        }
    }
    if let Ok(wartosc) = HeaderValue::from_str(&format!("127.0.0.1:{hermes_port}")) {
        cel.insert(header::HOST, wartosc);
    }
    if zrodlo.contains_key(header::ORIGIN)
        && let Ok(wartosc) = HeaderValue::from_str(&format!("http://127.0.0.1:{hermes_port}"))
    {
        cel.insert(header::ORIGIN, wartosc);
    }
    cel
}

fn jest_forwardowany(nazwa: &HeaderName) -> bool {
    matches!(
        nazwa.as_str(),
        "forwarded"
            | "x-forwarded-for"
            | "x-forwarded-host"
            | "x-forwarded-proto"
            | "x-forwarded-port"
            | "x-forwarded-prefix"
            | "x-forwarded-server"
            | "x-real-ip"
            | "cf-connecting-ip"
            | "cf-ray"
            | "true-client-ip"
            | "via"
    )
}

fn jest_hop_by_hop(nazwa: &HeaderName) -> bool {
    matches!(
        nazwa.as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    )
}

fn nazwy_connection(naglowki: &HeaderMap) -> Vec<HeaderName> {
    let mut wynik: Vec<HeaderName> = Vec::new();
    for wartosc in naglowki.get_all(header::CONNECTION).iter() {
        let Ok(tekst) = wartosc.to_str() else {
            continue;
        };
        for token in tekst.split(',').map(str::trim) {
            if token.is_empty() {
                continue;
            }
            let Ok(nazwa) = HeaderName::from_bytes(token.as_bytes()) else {
                continue;
            };
            if !wynik.contains(&nazwa) {
                wynik.push(nazwa);
            }
        }
    }
    wynik
}

fn usun_hop_by_hop(naglowki: &mut HeaderMap) {
    let nazwane = nazwy_connection(naglowki);
    for nazwa in nazwane {
        naglowki.remove(nazwa);
    }
    for nazwa in [
        header::CONNECTION,
        HeaderName::from_static("keep-alive"),
        header::PROXY_AUTHENTICATE,
        header::PROXY_AUTHORIZATION,
        header::TE,
        header::TRAILER,
        header::TRANSFER_ENCODING,
        header::UPGRADE,
    ] {
        naglowki.remove(nazwa);
    }
}

async fn odpowiedz_http(
    res: axum::http::Response<Incoming>,
    metoda: &Method,
    klucz: &str,
    wstawka: Option<&str>,
) -> Response {
    let html = *metoda == Method::GET
        && res.status() == StatusCode::OK
        && res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim_start().to_ascii_lowercase().starts_with("text/html"))
        && !res.headers().contains_key(header::CONTENT_ENCODING);
    let (mut czesci, cialo) = res.into_parts();
    if html {
        let bajty = match to_bytes(Body::new(cialo), LIMIT_HTML).await {
            Ok(bajty) => bajty,
            Err(_) => return blad_hermesa(),
        };
        let nowe = wstaw_token(bajty.as_ref(), klucz);
        let lekka = wstawka.and_then(|w| {
            let html = std::str::from_utf8(nowe.as_deref().unwrap_or(&bajty)).ok()?;
            Some(crate::powloka::lekka(html, w)?.into_bytes())
        });
        if lekka.is_some() {
            czesci.headers.remove(header::ETAG);
            czesci.headers.remove(header::LAST_MODIFIED);
            czesci
                .headers
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        }
        let nowe = lekka.or(nowe);
        usun_hop_by_hop(&mut czesci.headers);
        czesci.headers.remove(header::CONTENT_LENGTH);
        let (cialo, dlugosc) = match nowe {
            Some(nowe) => {
                let dlugosc = nowe.len();
                (Body::from(nowe), dlugosc)
            }
            None => {
                let dlugosc = bajty.len();
                (Body::from(bajty), dlugosc)
            }
        };
        if let Ok(wartosc) = HeaderValue::from_str(&dlugosc.to_string()) {
            czesci.headers.insert(header::CONTENT_LENGTH, wartosc);
        }
        return Response::from_parts(czesci, cialo);
    }
    usun_hop_by_hop(&mut czesci.headers);
    Response::from_parts(czesci, Body::new(cialo))
}

fn wstaw_token(html: &[u8], klucz: &str) -> Option<Vec<u8>> {
    if klucz.is_empty() || znajdz(html, b"__HERMES_SESSION_TOKEN__").is_some() {
        return None;
    }
    let marker: &[u8] = b"window.__HERMES_BASE_PATH__=";
    let pozycja_markera = znajdz(html, marker)?;
    let script: &[u8] = b"<script>";
    let mut szukaj = 0usize;
    let mut wstaw_po = None;
    while szukaj <= pozycja_markera {
        let Some(wzgled) = znajdz(&html[szukaj..], script) else {
            break;
        };
        let po = szukaj + wzgled + script.len();
        if po > pozycja_markera {
            break;
        }
        if !html[po..pozycja_markera].contains(&b'<') {
            wstaw_po = Some(po);
            break;
        }
        szukaj = po;
    }
    let po = wstaw_po?;
    let tekst_klucza = serde_json::to_string(klucz).ok()?.replace("</", "<\\/");
    let wstawka = format!("window.__HERMES_SESSION_TOKEN__={tekst_klucza};");
    let mut wynik = Vec::with_capacity(html.len() + wstawka.len());
    wynik.extend_from_slice(&html[..po]);
    wynik.extend_from_slice(wstawka.as_bytes());
    wynik.extend_from_slice(&html[po..]);
    Some(wynik)
}

fn znajdz(stog: &[u8], igla: &[u8]) -> Option<usize> {
    if igla.is_empty() {
        return Some(0);
    }
    stog.windows(igla.len()).position(|okno| okno == igla)
}
