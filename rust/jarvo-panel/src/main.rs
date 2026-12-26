//! Serwer panelu Jarva w Ruście (Axum) na pętli zwrotnej: trasy wtyczki `jarvo-hq` pod prefiksem, wspólna
//! ochrona CSRF zapisu i odczytu (`ochrona.py`), a `wejscie` dokłada strażnika Host/Origin i sesji Hermesa,
//! normalizację `404`/`405` oraz proxy do Hermesa. Trasy grup `karty`, `raporty`, `os_floty`, `rozmowy`,
//! `os_rozmowy`, `zapisy` i `strumien` są w osobnych plikach; `czytnik` czyta sesje Hermesa, a `zbieracz`
//! (tylko przy `JARVO_PANEL_OBSERWATOR=1`) zbiera oś floty.

// Dziennik wtyczki jak tekstowy sys.stderr, niezależnie od binarnego protokołu startu panelu.
macro_rules! log_hq {
    ($($arg:tt)*) => {{
        #[cfg(windows)]
        eprint!("{}\r\n", format_args!($($arg)*));
        #[cfg(not(windows))]
        eprintln!($($arg)*);
    }};
}

mod aplikacja;
mod aplikacje;
mod brama;
mod czytnik;
mod diagnostyka;
mod dostep;
mod eksport;
mod flota_teraz;
mod hermes;
mod jarvo_bin;
mod karty;
mod klucze_omp;
mod kolor;
mod komendy;
mod lekka;
mod limity;
mod linki;
mod lokalne;
mod media;
mod mozg;
mod mozg_zrodla;
mod obserwator;
mod os_floty;
mod os_rozmowy;
mod pamiec;
mod platnosci;
mod pliki;
mod podglad_zywo;
#[cfg(test)]
mod porownanie;
mod przebiegi;
mod przypomnienia;
mod raporty;
mod redakcja;
mod rejestr;
mod rozmowy;
mod slady_proby;
mod strumien;
mod ustawienia;
mod wejscie;
mod wiedza;
mod wklejki;
mod zapisy;
mod zbieracz;
#[cfg(all(test, target_os = "linux"))]
mod zgodnosc_filmu;

#[cfg(all(debug_assertions, feature = "zegar-porownania"))]
mod zegar {
    pub fn teraz() -> std::time::SystemTime {
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(1795856400)
    }

    pub fn http(router: axum::Router) -> axum::Router {
        router.layer(axum::middleware::map_response(
            |mut odp: axum::response::Response| async move {
                let data = chrono::DateTime::<chrono::Utc>::from(teraz());
                odp.headers_mut()
                    .entry(axum::http::header::DATE)
                    .or_insert_with(|| data.format("%a, %d %b %Y %T GMT").to_string().parse().unwrap());
                odp
            },
        ))
    }
}

#[inline]
fn teraz() -> std::time::SystemTime {
    #[cfg(all(debug_assertions, feature = "zegar-porownania"))]
    return zegar::teraz();
    #[cfg(not(all(debug_assertions, feature = "zegar-porownania")))]
    std::time::SystemTime::now()
}

use std::borrow::Cow;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, HttpBody};
use axum::extract::{OriginalUri, Request};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use serde::Serialize;
use serde_json::json;
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

static ODMOWY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const PREFIX_WTYCZKI: &str = "/api/plugins/jarvo-hq";
const PREFIX_WIEDZA: &str = "/api/plugins/jarvo-wiedza";
const PORT_DOMYSLNY: u16 = 9119;
const PORT_HERMESA_DOMYSLNY: u16 = 9121;
const KLUCZ_MIN: usize = 32;
pub(crate) use redakcja::utajnij;
const METODY_ZAPISU: [&str; 4] = ["POST", "PUT", "PATCH", "DELETE"];
const CSRF_ODCZYT_PL: &str = "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.";
const CSRF_ODCZYT_EN: &str = "Read refused: the request did not come from the Jarvo dashboard.";

fn main() {
    pamiec::uruchom();
    serwuj();
}

#[tokio::main]
async fn serwuj() {
    if let Err(blad) = uruchom().await {
        eprintln!("jarvo-panel: {blad}");
        std::process::exit(1);
    }
}

/// Połączenia z `TCP_NODELAY`: bez tego odpowiedź w dwóch zapisach (nagłówki, potem treść z dashboardu Hermesa)
/// czeka 40 ms na opóźnione potwierdzenie przeglądarki.
pub(crate) fn bez_zwloki(nasluch: TcpListener) -> axum::serve::TapIo<TcpListener, fn(&mut tokio::net::TcpStream)> {
    axum::serve::ListenerExt::tap_io(nasluch, |s| {
        let _ = s.set_nodelay(true);
    })
}

async fn uruchom() -> Result<(), String> {
    let wejscie_panelu = przejmij_wejscie().map_err(|e| format!("stdin: {e}"))?;
    let klucz = klucz_z_otoczenia()?;
    let home = home_z_otoczenia()?;
    let port = port_z_otoczenia()?;
    let hermes_port = port_hermesa_z_otoczenia()?;
    let proba = std::env::var("JARVO_PANEL_PROBA").as_deref() == Ok("1");
    let bez_stdin = std::env::var("JARVO_PANEL_BEZ_STDIN").as_deref() == Ok("1");
    let nasluch = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| format!("nie można nasłuchiwać na 127.0.0.1:{port}: {e}"))?;
    let adres = nasluch.local_addr().map_err(|e| format!("adres nasłuchu: {e}"))?;
    if adres.port() == hermes_port {
        return Err(format!(
            "panel i Hermes na tym samym porcie {} (zapętlenie)",
            adres.port()
        ));
    }
    let hub = strumien::Hub::default();
    let klucz = Arc::new(klucz);
    let (aplikacja, rejestr, obserwator) =
        aplikacja(home, klucz.clone(), hub.clone(), hermes_port, adres.port(), proba)?;
    let siec = dostep::uruchom(rejestr.home(), adres.port(), aplikacja.clone(), klucz).await?;
    {
        let mut wyjscie = std::io::stdout().lock();
        writeln!(wyjscie, "{adres}").map_err(|e| format!("stdout: {e}"))?;
        wyjscie.flush().map_err(|e| format!("stdout: {e}"))?;
    }
    #[cfg(all(debug_assertions, feature = "zegar-porownania"))]
    let aplikacja = zegar::http(aplikacja);
    axum::serve(bez_zwloki(nasluch), aplikacja)
        .with_graceful_shutdown(async move {
            if bez_stdin {
                std::future::pending::<()>().await;
            } else {
                czekaj_na_eof(wejscie_panelu, hub, rejestr, obserwator).await;
                if let Some(siec) = siec {
                    siec.abort();
                }
            }
        })
        .await
        .map_err(|e| format!("serwer: {e}"))?;
    if proba {
        let przekazane = wejscie::przekazane();
        if przekazane > 0 {
            eprintln!("{przekazane}");
        }
    }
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
    jarvo_logika_panelu::hq_sciezki::korzen_danych(
        Some(raw.as_os_str()),
        &jarvo_fundament::otoczenie::Proces,
        os_name,
        jarvo_fundament::system::SYS_PLATFORM,
    )
    .map_err(|e| format!("HERMES_HOME: {e}"))
}

fn port_z_otoczenia() -> Result<u16, String> {
    port_z_zmiennej("JARVO_PANEL_PORT", PORT_DOMYSLNY)
}

fn port_hermesa_z_otoczenia() -> Result<u16, String> {
    port_z_zmiennej("JARVO_HERMES_PORT", PORT_HERMESA_DOMYSLNY)
}

fn port_z_zmiennej(nazwa: &str, domyslny: u16) -> Result<u16, String> {
    match std::env::var(nazwa) {
        Ok(tekst) if !tekst.trim().is_empty() => tekst
            .trim()
            .parse::<u16>()
            .map_err(|_| format!("{nazwa}={tekst:?}: potrzebny numer portu od 0 do 65535")),
        Ok(_) | Err(std::env::VarError::NotPresent) => Ok(domyslny),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!("{nazwa}: nieprawidłowa wartość")),
    }
}

/// Wejście panelu tylko dla panelu: w jego miejsce wchodzi puste, więc żaden uruchamiany program nie dziedziczy rury,
/// na której panel czeka (na Windows blokowała start Pythona do końca panelu). `None`, gdy panel nie ma wejścia.
fn przejmij_wejscie() -> std::io::Result<Option<std::fs::File>> {
    #[cfg(unix)]
    {
        use std::os::fd::{AsRawFd, FromRawFd};
        let puste = std::fs::File::open("/dev/null")?;
        // SAFETY: deskryptor z F_DUPFD_CLOEXEC jest nowy i ma jednego właściciela.
        let wlasne = unsafe {
            let fd = libc::fcntl(libc::STDIN_FILENO, libc::F_DUPFD_CLOEXEC, 3);
            (fd >= 0).then(|| std::fs::File::from_raw_fd(fd))
        };
        // SAFETY: oba deskryptory są otwarte; dup2 podmienia tylko wejście tego procesu.
        if unsafe { libc::dup2(puste.as_raw_fd(), libc::STDIN_FILENO) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(wlasne)
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::{FromRawHandle, IntoRawHandle};
        use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation};
        use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE, SetStdHandle};
        let puste = std::fs::File::open("NUL")?;
        // SAFETY: po SetStdHandle uchwyt wejścia ma jednego właściciela (zwracany plik), a uchwyt NUL zostaje do końca procesu.
        unsafe {
            let uchwyt = GetStdHandle(STD_INPUT_HANDLE);
            if SetStdHandle(STD_INPUT_HANDLE, puste.into_raw_handle()) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            if uchwyt.is_null() || uchwyt == INVALID_HANDLE_VALUE {
                return Ok(None);
            }
            SetHandleInformation(uchwyt, HANDLE_FLAG_INHERIT, 0);
            Ok(Some(std::fs::File::from_raw_handle(uchwyt)))
        }
    }
}

async fn czekaj_na_eof(
    wejscie_panelu: Option<std::fs::File>,
    hub: strumien::Hub,
    rejestr: rejestr::Rejestr,
    obserwator: Option<obserwator::Obserwator>,
) {
    if let Some(plik) = wejscie_panelu {
        let mut plik = tokio::fs::File::from_std(plik);
        let mut bufor = [0u8; 1024];
        while let Ok(n) = plik.read(&mut bufor).await {
            if n == 0 {
                break;
            }
        }
    }
    if let Some(obs) = obserwator {
        obs.zamknij();
    }
    rejestr.zamknij();
    rejestr.brama().zamknij().await;
    hub.zamknij_wszystkie();
}

fn aplikacja(
    home: PathBuf,
    klucz: Arc<String>,
    hub: strumien::Hub,
    hermes_port: u16,
    port: u16,
    proba: bool,
) -> Result<(Router, rejestr::Rejestr, Option<obserwator::Obserwator>), String> {
    let brama = brama::Brama::z_profilami(home.clone());
    let (lokalne_router, lokalne) = lokalne::router(home.clone(), hub.clone());
    rejestr::rozgrzej();
    redakcja::rozgrzej();
    media::rozgrzej();
    czytnik::rozgrzej();
    let rej = rejestr::Rejestr::nowy(home.clone(), hub.clone(), brama, lokalne.clone());
    if let Ok(db) = rej.db() {
        let home = home.clone();
        std::thread::spawn(move || wklejki::rozgrzej(&home, &db));
    }
    let obserwator = if std::env::var("JARVO_PANEL_OBSERWATOR").as_deref() == Ok("1") {
        hub.ustaw_log(|wpis| log_hq!("{wpis}"));
        platnosci::odzyskaj_zgody(&rej)?;
        rej.start();
        hermes::rozgrzej();
        zbieracz::uruchom(home.clone(), hub.clone(), rej.clone());
        Some(obserwator::uruchom(rej.clone()))
    } else {
        None
    };
    let wiedza = wiedza::router(home.clone());
    let zapisy = zapisy::Stan::nowy(rej.clone());
    let hq = karty::router(home.clone())
        .merge(raporty::router(home.clone(), hub.clone(), zapisy.clone()))
        .merge(os_floty::router(home.clone()))
        .merge(flota_teraz::router(&home))
        .merge(rozmowy::router(rej.clone()))
        .merge(przebiegi::router(rej.clone()))
        .merge(komendy::router(rej.clone(), lokalne))
        .merge(platnosci::router(rej.clone()))
        .merge(mozg::router(home.clone(), hub.clone()))
        .merge(lokalne_router)
        .merge(limity::router(home.clone()))
        .merge(klucze_omp::router(home.clone(), hub.clone()))
        .merge(diagnostyka::router(rej.clone(), obserwator.clone()))
        .merge(ustawienia::router(home.clone(), hub.clone()))
        .merge(os_rozmowy::router(home.clone(), rej.clone()))
        .merge(zapisy::router(zapisy))
        .merge(aplikacje::router(home.clone()))
        .merge(aplikacja::router(rej.clone()))
        .merge(pliki::router(home.clone()))
        .merge(podglad_zywo::router(home.clone()))
        .merge(media::router(home.clone()))
        .merge(kolor::router(home.clone()))
        .merge(eksport::router(home.clone()))
        .merge(linki::router(home.clone()))
        .merge(mozg_zrodla::router(home))
        .merge(strumien::router(hub));
    let trasy = Router::new()
        .nest(PREFIX_WTYCZKI, hq)
        .nest(PREFIX_WIEDZA, wiedza)
        .route_layer(middleware::from_fn(wymagaj_csrf));
    Ok((wejscie::router(trasy, hermes_port, port, klucz, proba), rej, obserwator))
}

async fn wymagaj_csrf(OriginalUri(uri): OriginalUri, req: Request, next: Next) -> Response {
    let odmowa = powod_odmowy(req.method().as_str(), req.headers());
    // Niektóre trasy kończą się przed odczytem JSON (np. brak przebiegu). Jeżeli treść
    // nadejdzie w drugim pakiecie, porzucenie jej przez hyper zamknie połączenie HTTP/1.
    // Małe ciała o znanej długości odbieramy raz. Upload i strumienie pozostają strumieniami.
    const MALE_CIALO: usize = 64 * 1024;
    let req = if req
        .body()
        .size_hint()
        .exact()
        .is_some_and(|n| n > 0 && n <= MALE_CIALO as u64)
        && !req.headers().contains_key(header::EXPECT)
    {
        let (czesci, cialo) = req.into_parts();
        let odbior = axum::body::to_bytes(cialo, MALE_CIALO);
        let dane = match tokio::time::timeout(std::time::Duration::from_secs(5), odbior).await {
            Ok(Ok(dane)) => dane,
            _ if odmowa.is_some() => return odpowiedz_csrf(),
            Ok(Err(_)) => {
                return Response::builder()
                    .status(StatusCode::BAD_REQUEST)
                    .body(Body::empty())
                    .unwrap();
            }
            Err(_) => {
                return Response::builder()
                    .status(StatusCode::REQUEST_TIMEOUT)
                    .body(Body::empty())
                    .unwrap();
            }
        };
        Request::from_parts(czesci, Body::from(dane))
    } else {
        req
    };
    if let Some(powod) = odmowa {
        ODMOWY.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let skad = naglowek(req.headers(), "sec-fetch-site")
            .map(Cow::into_owned)
            .unwrap_or_else(|| "-".to_owned());
        log_hq!(
            "{}",
            linia_odmowy_csrf(req.method().as_str(), uri.path(), &powod, &skad)
        );
        return odpowiedz_csrf();
    }
    next.run(req).await
}

fn linia_odmowy_csrf(metoda: &str, sciezka: &str, powod: &str, sec_fetch_site: &str) -> String {
    format!("jarvo: odrzucony zapis (csrf) {metoda} {sciezka}: {powod} (sec-fetch-site={sec_fetch_site})")
}

/// Reguły `ochrona.powod_odmowy` dla zapisu (POST, PUT, PATCH, DELETE): Sec-Fetch-Site, Origin wobec Host,
/// X-Jarvo-Request: 1 i Content-Type JSON. `None` = zapis dozwolony, `Some(powod)` = krótki powód do dziennika.
fn powod_odmowy(metoda: &str, naglowki: &HeaderMap) -> Option<String> {
    if !METODY_ZAPISU.iter().any(|&m| metoda.eq_ignore_ascii_case(m)) {
        return None;
    }
    let wlasny = naglowek(naglowki, "x-jarvo-request").is_some_and(|v| v.trim() == "1");
    if let Some(skad) = naglowek(naglowki, "sec-fetch-site") {
        if !skad.trim().eq_ignore_ascii_case("same-origin") {
            return Some(format!("sec-fetch-site={skad}"));
        }
    } else if let Some(origin) = naglowek(naglowki, "origin") {
        let host = naglowek(naglowki, "host");
        if !origin_zgadza_sie(origin.as_ref(), host.as_deref().unwrap_or("")) {
            let przyciete: String = origin.chars().take(80).collect();
            return Some(format!("origin={przyciete}"));
        }
    } else if !wlasny {
        return Some("brak Origin i Sec-Fetch-Site".to_owned());
    }
    if !wlasny {
        let typ_h = naglowek(naglowki, "content-type");
        let typ = typ_h.as_deref().unwrap_or("");
        let typ = typ.split(';').next().unwrap_or("").trim().to_lowercase();
        if typ != "application/json" {
            let pokaz = if typ.is_empty() { "brak" } else { typ.as_str() };
            return Some(format!("content-type={pokaz}"));
        }
    }
    None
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
    let skad = jarvo_fundament::system::py_strip(skad_h.as_deref().unwrap_or(""));
    if !skad.is_empty() && !skad.eq_ignore_ascii_case("same-origin") && !skad.eq_ignore_ascii_case("none") {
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

struct FormatterPythona;

impl serde_json::ser::Formatter for FormatterPythona {
    fn write_f64<W>(&mut self, writer: &mut W, value: f64) -> std::io::Result<()>
    where
        W: ?Sized + std::io::Write,
    {
        writer.write_all(jarvo_fundament::json::repr_float(value).as_bytes())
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

/// Wynik parsowania liczby całkowitej z zapytania w regułach pydantic-core 2.50.4 (`str_as_int`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BladInt {
    Parsing,
    Size,
}

impl BladInt {
    pub(crate) fn typ(self) -> &'static str {
        match self {
            Self::Parsing => "int_parsing",
            Self::Size => "int_parsing_size",
        }
    }

    pub(crate) fn komunikat(self) -> &'static str {
        match self {
            Self::Parsing => "Input should be a valid integer, unable to parse string as an integer",
            Self::Size => "Unable to parse input string as an integer, exceeded maximum size",
        }
    }
}

enum BladNumberInt {
    Invalid,
    OutOfRange,
}

fn strip_underscores(s: &str) -> Option<String> {
    if s.starts_with('_') || s.ends_with('_') || !s.contains('_') || s.contains("__") {
        None
    } else {
        Some(s.replace('_', ""))
    }
}

fn strip_leading_zeros(s: &str) -> Option<&str> {
    let mut char_iter = s.char_indices();
    match char_iter.next() {
        Some((_, '0')) => {}
        Some((_, c)) if ('1'..='9').contains(&c) || c == '-' => return Some(s),
        _ => return None,
    }
    for (i, c) in char_iter {
        match c {
            '0' | '_' => {}
            '1'..='9' | '-' => return Some(&s[i..]),
            '.' => return Some(&s[(i - 1)..]),
            _ => return None,
        }
    }
    Some(&s[s.len() - 1..])
}

fn clean_int_str(mut s: &str) -> Option<String> {
    let len_before = s.len();
    s = s.trim();
    if let Some(suffix) = s.strip_prefix('+') {
        if suffix.starts_with('-') {
            return None;
        }
        s = suffix;
    }
    let mut is_negative = false;
    if let Some(suffix) = s.strip_prefix('-') {
        if suffix.starts_with('-') || suffix.starts_with('+') {
            return None;
        }
        is_negative = true;
        s = suffix;
    }
    s = strip_leading_zeros(s)?;
    if let Some(i) = s.find('.') {
        let decimal_part = &s[i + 1..];
        if !decimal_part.is_empty() && decimal_part.chars().all(|c| c == '0') {
            s = &s[..i];
        }
    }
    if let Some(str_stripped) = strip_underscores(s) {
        return Some(if is_negative {
            format!("-{str_stripped}")
        } else {
            str_stripped
        });
    }
    if len_before == s.len() {
        return None;
    }
    Some(if is_negative { format!("-{s}") } else { s.to_owned() })
}

/// `NumberInt::try_from` z jiter 0.18: ścisły JSON-owy int (opcjonalny `-`, cyfry ASCII, bez wiodących
/// zer), ponad 4300 cyfr daje `OutOfRange`; wynik nasycony do i64.
fn parsuj_number_int(b: &[u8]) -> Result<i64, BladNumberInt> {
    let pierwszy = *b.first().ok_or(BladNumberInt::Invalid)?;
    let (neg, start) = if pierwszy == b'-' {
        (true, 1usize)
    } else {
        (false, 0usize)
    };
    let cyfra = *b.get(start).ok_or(BladNumberInt::Invalid)?;
    if cyfra == b'0' {
        return if start + 1 == b.len() {
            Ok(0)
        } else {
            Err(BladNumberInt::Invalid)
        };
    }
    if !(b'1'..=b'9').contains(&cyfra) {
        return Err(BladNumberInt::Invalid);
    }
    let mut koniec = start;
    while koniec < b.len() && b[koniec].is_ascii_digit() {
        koniec += 1;
    }
    if koniec - start > 4300 {
        return Err(BladNumberInt::OutOfRange);
    }
    if koniec != b.len() {
        return Err(BladNumberInt::Invalid);
    }
    let mut wartosc: i64 = 0;
    for &c in &b[start..koniec] {
        let d = i64::from(c - b'0');
        let Some(nowa) = wartosc.checked_mul(10).and_then(|v| v.checked_add(d)) else {
            return Ok(if neg { i64::MIN } else { i64::MAX });
        };
        wartosc = nowa;
    }
    Ok(if neg { -wartosc } else { wartosc })
}

/// `str_as_int` z pydantic-core 2.50.4 (jiter 0.18) 1:1: najpierw ścisły JSON-owy int (błąd za długiej
/// liczby to `Size`), potem `clean_int_str` (białe znaki, `+`, wiodące zera, `.0+`, podkreślenia) z
/// każdym błędem jako `Parsing`. Wynik nasycony do i64 (trasy przycinają do zakresu).
pub(crate) fn parsuj_int_pydantic(tekst: &str) -> Result<i64, BladInt> {
    match parsuj_number_int(tekst.as_bytes()) {
        Ok(v) => return Ok(v),
        Err(BladNumberInt::OutOfRange) => return Err(BladInt::Size),
        Err(BladNumberInt::Invalid) => {}
    }
    if let Some(cleaned) = clean_int_str(tekst) {
        parsuj_number_int(cleaned.as_bytes()).map_err(|_| BladInt::Parsing)
    } else {
        Err(BladInt::Parsing)
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::HeaderName;
    use tower::ServiceExt;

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

    fn aplikacja_testowa(klucz: &str) -> Router {
        static LICZNIK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = LICZNIK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let home = std::env::temp_dir().join(format!("jarvo-panel-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("katalog testowy");
        aplikacja(
            home,
            Arc::new(klucz.to_owned()),
            strumien::Hub::default(),
            9121,
            9119,
            false,
        )
        .expect("uruchomienie panelu")
        .0
    }

    async fn zapytaj(app: &Router, pary: &[(&str, &str)]) -> Response {
        let mut budowniczy = Request::builder()
            .uri("/api/plugins/jarvo-hq/karty")
            .header("host", "localhost:9119");
        for (nazwa, wartosc) in pary {
            budowniczy = budowniczy.header(*nazwa, *wartosc);
        }
        let req = budowniczy.body(Body::empty()).expect("żądanie");
        app.clone().oneshot(req).await.expect("odpowiedź")
    }

    #[tokio::test]
    async fn autoryzacja_klucz_panelu() {
        let klucz = "0123456789abcdef0123456789abcdef";
        let app = aplikacja_testowa(klucz);
        let bearer = format!("Bearer {klucz}");
        let odp = zapytaj(&app, &[("x-hermes-session-token", klucz)]).await;
        assert_ne!(odp.status(), StatusCode::UNAUTHORIZED);
        let odp = zapytaj(&app, &[("authorization", bearer.as_str())]).await;
        assert_ne!(odp.status(), StatusCode::UNAUTHORIZED);
        for zly in [
            "",
            "0123456789abcdef0123456789abcdee",
            "0123456789abcdef0123456789abcde",
            "0123456789abcdef0123456789abcdef0",
            " 0123456789abcdef0123456789abcdef",
            "0123456789abcdef0123456789abcdef ",
        ] {
            let odp = zapytaj(&app, &[("x-hermes-session-token", zly)]).await;
            assert_eq!(odp.status(), StatusCode::UNAUTHORIZED, "{zly:?}");
            let zly_bearer = format!("Bearer {zly}");
            let odp = zapytaj(&app, &[("authorization", zly_bearer.as_str())]).await;
            assert_eq!(odp.status(), StatusCode::UNAUTHORIZED, "{zly_bearer:?}");
        }
        for zly in [
            klucz.to_owned(),
            format!("bearer {klucz}"),
            format!("Bearer {klucz} "),
            format!("Bearer  {klucz}"),
        ] {
            let odp = zapytaj(&app, &[("authorization", zly.as_str())]).await;
            assert_eq!(odp.status(), StatusCode::UNAUTHORIZED, "{zly:?}");
        }
        let odp = zapytaj(&app, &[]).await;
        assert_eq!(odp.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn bilet_otwiera_bez_sesji_tylko_swoj_plik() {
        let klucz = "0123456789abcdef0123456789abcdef";
        let home = std::env::temp_dir().join(format!("jarvo-panel-test-{}-bilet", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let katalog = home.join("jarvo/workspaces/jarvo");
        std::fs::create_dir_all(&katalog).unwrap();
        std::fs::write(katalog.join("film.mp4"), b"0123456789").unwrap();
        std::fs::write(katalog.join("inny.mp4"), b"x").unwrap();
        let hub = strumien::Hub::default();
        let app = aplikacja(home.clone(), Arc::new(klucz.to_owned()), hub, 9121, 9119, false)
            .unwrap()
            .0;
        let film = katalog.join("film.mp4").to_string_lossy().into_owned();
        let trasa = "/api/plugins/jarvo-hq/file";
        let zapytaj = |metoda: &str, uri: String, naglowki: Vec<(&'static str, String)>, cialo: String| {
            let mut b = Request::builder()
                .method(metoda)
                .uri(uri)
                .header("host", "localhost:9119");
            for (n, w) in naglowki {
                b = b.header(n, w);
            }
            app.clone().oneshot(b.body(Body::from(cialo)).unwrap())
        };
        let z_kluczem = || {
            vec![
                ("x-hermes-session-token", klucz.to_owned()),
                ("x-jarvo-request", "1".to_owned()),
                ("content-type", "application/json".to_owned()),
            ]
        };
        let wydaj = |sciezka: &str, naglowki| {
            zapytaj(
                "POST",
                format!("{trasa}/bilet"),
                naglowki,
                json!({"path": sciezka}).to_string(),
            )
        };
        assert_eq!(wydaj(&film, vec![]).await.unwrap().status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            wydaj("/etc/passwd", z_kluczem()).await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
        let odp = wydaj(&film, z_kluczem()).await.unwrap();
        let cialo = to_bytes(odp.into_body(), usize::MAX).await.unwrap();
        let bilet = serde_json::from_slice::<serde_json::Value>(&cialo).unwrap()["bilet"]
            .as_str()
            .unwrap()
            .to_owned();

        // kawałki filmu i pobranie bez sesji, kilka razy
        for zakres in ["bytes=0-3", "bytes=4-9"] {
            let odp = zapytaj(
                "GET",
                format!("{trasa}?bilet={bilet}"),
                vec![("range", zakres.to_owned())],
                String::new(),
            );
            assert_eq!(odp.await.unwrap().status(), StatusCode::PARTIAL_CONTENT);
        }
        let odp = zapytaj(
            "GET",
            format!("{trasa}?bilet={bilet}&download=1"),
            vec![],
            String::new(),
        )
        .await
        .unwrap();
        assert_eq!(
            odp.headers()["content-disposition"],
            "attachment; filename=\"film.mp4\""
        );
        // bilet nie otwiera innego pliku, innej trasy ani zapisu, a zmyślony niczego
        let inny = katalog.join("inny.mp4");
        let odp = zapytaj(
            "GET",
            format!("{trasa}?bilet={bilet}&path={}", inny.display()),
            vec![],
            String::new(),
        );
        assert_eq!(
            to_bytes(odp.await.unwrap().into_body(), 99).await.unwrap(),
            "0123456789"
        );
        for (metoda, uri) in [
            ("GET", format!("{trasa}?bilet=0123")),
            ("GET", format!("{trasa}?path={film}")),
            ("GET", format!("/api/plugins/jarvo-hq/karty?bilet={bilet}")),
            ("POST", format!("{trasa}/bilet?bilet={bilet}")),
        ] {
            let odp = zapytaj(metoda, uri.clone(), vec![], String::new()).await.unwrap();
            assert_eq!(odp.status(), StatusCode::UNAUTHORIZED, "{uri}");
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[tokio::test]
    async fn autoryzacja_nieutf8_odrzucona() {
        let app = aplikacja_testowa("0123456789abcdef0123456789abcdef");
        for (nazwa, bajty) in [
            ("x-hermes-session-token", vec![0xffu8]),
            ("authorization", b"Bearer \xff".to_vec()),
        ] {
            let req = Request::builder()
                .uri("/api/plugins/jarvo-hq/karty")
                .header("host", "localhost:9119")
                .header(
                    HeaderName::from_bytes(nazwa.as_bytes()).unwrap(),
                    HeaderValue::from_bytes(bajty.as_slice()).unwrap(),
                )
                .body(Body::empty())
                .unwrap();
            let odp = app.clone().oneshot(req).await.unwrap();
            assert_eq!(odp.status(), StatusCode::UNAUTHORIZED, "{nazwa}");
        }
    }

    #[tokio::test]
    async fn autoryzacja_401_json() {
        let app = aplikacja_testowa("0123456789abcdef0123456789abcdef");
        let odp = zapytaj(&app, &[]).await;
        assert_eq!(odp.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            odp.headers().get(axum::http::header::CONTENT_TYPE).unwrap().as_bytes(),
            b"application/json"
        );
        let cialo = to_bytes(odp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&cialo[..], r#"{"detail":"Unauthorized"}"#.as_bytes());
    }

    #[test]
    fn csrf_macierz_regul() {
        type Para<'a> = (&'a str, &'a str);
        type Przypadek<'a> = (&'a str, &'a [Para<'a>], bool);
        let przypadki: &[Przypadek<'_>] = &[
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
                &[("x-jarvo-request", "0"), ("content-type", "application/json")],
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
                &[("sec-fetch-site", "same-site"), ("content-type", "application/json")],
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
                &[("sec-fetch-site", "SAME-ORIGIN"), ("content-type", "application/json")],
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
                &[("origin", "null"), ("host", "localhost:9119"), ("x-jarvo-request", "1")],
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
                &[("sec-fetch-site", "cross-site"), ("content-type", "application/json")],
                true,
            ),
            (
                "POST",
                &[("x-jarvo-request", "1"), ("content-type", "text/plain")],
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
            assert_eq!(powod_odmowy(metoda, &nag).is_some(), odrzucone, "{metoda} {pary:?}");
        }
    }

    #[test]
    fn csrf_nieutf8_sec_fetch_site_odrzucone() {
        let mut nag = HeaderMap::new();
        nag.insert(
            HeaderName::from_static("sec-fetch-site"),
            HeaderValue::from_bytes(&[0xff]).unwrap(),
        );
        assert!(powod_odmowy("POST", &nag).is_some());
    }

    #[test]
    fn csrf_powody_odmowy() {
        assert_eq!(
            powod_odmowy("GET", &naglowki(&[("sec-fetch-site", "cross-site")])),
            None
        );
        assert_eq!(
            powod_odmowy(
                "POST",
                &naglowki(&[("sec-fetch-site", "cross-site"), ("content-type", "application/json"),])
            ),
            Some("sec-fetch-site=cross-site".to_owned())
        );
        assert_eq!(
            powod_odmowy("POST", &naglowki(&[])),
            Some("brak Origin i Sec-Fetch-Site".to_owned())
        );
        assert_eq!(
            powod_odmowy(
                "POST",
                &naglowki(&[
                    ("origin", "http://localhost:9120"),
                    ("host", "localhost:9119"),
                    ("content-type", "application/json"),
                ])
            ),
            Some("origin=http://localhost:9120".to_owned())
        );
        assert_eq!(
            powod_odmowy(
                "POST",
                &naglowki(&[
                    ("sec-fetch-site", "same-origin"),
                    ("content-type", "Text/Plain; charset=utf-8"),
                ])
            ),
            Some("content-type=text/plain".to_owned())
        );
        assert_eq!(
            powod_odmowy("POST", &naglowki(&[("sec-fetch-site", "same-origin")])),
            Some("content-type=brak".to_owned())
        );
        let dlugi = format!("http://{}.example.test:9119", "a".repeat(100));
        assert_eq!(
            powod_odmowy(
                "POST",
                &naglowki(&[
                    ("origin", dlugi.as_str()),
                    ("host", "localhost:9119"),
                    ("content-type", "application/json"),
                ])
            ),
            Some(format!("origin={}", dlugi.chars().take(80).collect::<String>()))
        );
    }

    #[test]
    fn linia_odmowy_csrf_jak_w_ochronie() {
        assert_eq!(
            linia_odmowy_csrf(
                "POST",
                "/api/plugins/jarvo-hq/flota/os/k:t_5b554892/odwolaj",
                "sec-fetch-site=cross-site",
                "cross-site"
            ),
            concat!(
                "jarvo: odrzucony zapis (csrf) POST ",
                "/api/plugins/jarvo-hq/flota/os/k:t_5b554892/odwolaj: ",
                "sec-fetch-site=cross-site (sec-fetch-site=cross-site)"
            )
        );
        assert_eq!(
            linia_odmowy_csrf(
                "POST",
                "/api/plugins/jarvo-hq/flota/os/k:t_5b554892/odwolaj",
                "brak Origin i Sec-Fetch-Site",
                "-"
            ),
            concat!(
                "jarvo: odrzucony zapis (csrf) POST ",
                "/api/plugins/jarvo-hq/flota/os/k:t_5b554892/odwolaj: ",
                "brak Origin i Sec-Fetch-Site (sec-fetch-site=-)"
            )
        );
    }

    #[test]
    fn parsuj_int_pydantic_jak_pydantic() {
        for (tekst, oczekiwane) in [
            ("1", 1),
            ("1.0", 1),
            ("1_0", 10),
            ("1_000_000", 1_000_000),
            ("0.000", 0),
            ("000.000", 0),
            ("0_000", 0),
            ("  +04_2.0 ", 42),
            ("-00042_000", -42_000),
            ("9223372036854775807", i64::MAX),
            ("-9223372036854775808", i64::MIN),
        ] {
            assert_eq!(parsuj_int_pydantic(tekst), Ok(oczekiwane), "{tekst:?}");
        }
        let olbrzymi = "9".repeat(4300);
        assert_eq!(parsuj_int_pydantic(&olbrzymi), Ok(i64::MAX));
        assert_eq!(parsuj_int_pydantic(&format!("-{olbrzymi}")), Ok(i64::MIN));
        for zly in [
            "",
            " ",
            ".000",
            "1.",
            "1.0001",
            "42_",
            "_1",
            "1__0",
            "+-1",
            "++1",
            "-0-001",
            "0e0",
            "nan",
            "  _042.0 ",
        ] {
            assert_eq!(parsuj_int_pydantic(zly), Err(BladInt::Parsing), "{zly:?}");
        }
        let za_dlugi = "1".repeat(4301);
        assert_eq!(parsuj_int_pydantic(&za_dlugi), Err(BladInt::Size));
        assert_eq!(parsuj_int_pydantic(&format!("-{za_dlugi}")), Err(BladInt::Size));
        assert_eq!(parsuj_int_pydantic(&format!("{za_dlugi}.0")), Err(BladInt::Size));
        assert_eq!(parsuj_int_pydantic(&format!(" {za_dlugi}")), Err(BladInt::Parsing));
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
            odp.headers().get(axum::http::header::CONTENT_TYPE).unwrap().as_bytes(),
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
            odp.headers().get(axum::http::header::CONTENT_TYPE).unwrap().as_bytes(),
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
