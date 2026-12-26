//! IndexNow: klucz strony i zgłoszenie adresów z sitemapy po wdrożeniu (jarvo skrypt indexnow).
//!
//! `klucz` tworzy w katalogu (public/ projektu Astro, trafia do dist/) plik `<klucz>.txt` z kluczem (32 znaki hex).
//! Katalog ma już ważny plik klucza: zwraca go bez zmian. Klucz jest jawny z założenia (leży na stronie).
//! `zglos` bierze klucz z --klucz albo z pliku klucza w --katalog, adresy z --url albo z sitemapy produkcyjnej
//! (robots.txt, /sitemap-index.xml, /sitemap.xml; indeks rozwijany, .xml.gz też), tylko z hosta strony, sprawdza
//! `https://<host>/<klucz>.txt` i wysyła POST do api.indexnow.org po 10 000 adresów. Podglądy (localhost, adres IP,
//! *.trycloudflare.com) są odrzucane. Kod wyjścia 0 przy odpowiedzi 200 albo 202, inaczej 1.

use jarvo_fundament::wspolne::{UstawieniaProxy, dostawca_ring};
use std::collections::{HashMap, HashSet, VecDeque};
use std::error::Error as StdError;
use std::fmt;
use std::io::{self, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::mpsc;
use std::time::Duration;

use flate2::read::MultiGzDecoder;
use markup5ever::data::{C1_REPLACEMENTS, NAMED_ENTITIES};
use regex::Regex;
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;
use url::Url;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, tekst_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{nazwa_path, zlacz};
use jarvo_fundament::system;
use jarvo_fundament::{KROK_PRZERWANIA, skrot};

/// Nagłówek User-Agent zgłoszeń i pobrań.
pub(crate) const UA: &str = "Mozilla/5.0 jarvo-web-indexnow/1.0";
/// Adres API IndexNow.
pub(crate) const API: &str = "https://api.indexnow.org/indexnow";
/// Limit adresów w jednym POST (protokół IndexNow).
pub(crate) const PACZKA: usize = 10_000;
/// Sitemap może mieć do 50 MB po rozpakowaniu.
pub(crate) const LIMIT_MAPY: usize = 50 * 1024 * 1024;
/// Rozwinięte sitemapy z indeksu.
pub(crate) const MAKS_MAP: usize = 50;
/// Wzór klucza IndexNow (jak `re.compile` w Pythonie).
pub(crate) const KLUCZ_WZOR: &str = r"^[A-Za-z0-9-]{8,128}$";
/// Odpowiedzi API z opisem po polsku (kolejność jak w słowniku Pythona).
pub(crate) const ODPOWIEDZI: [(u16, &str); 6] = [
    (200, "przyjęte"),
    (
        202,
        "przyjęte, klucz jeszcze sprawdzany (zgłoś ponownie przy następnej zmianie)",
    ),
    (400, "zły format zgłoszenia"),
    (403, "klucz nieważny (brak pliku klucza albo inna treść)"),
    (422, "adresy spoza hosta albo klucz niezgodny ze schematem"),
    (429, "za dużo zgłoszeń (spam); zgłaszaj tylko po zmianach"),
];
/// Hosty podglądów i adresów lokalnych, których nie zgłaszamy.
pub(crate) const PODGLADY: [&str; 4] = ["localhost", ".localhost", ".local", ".trycloudflare.com"];

static SITEMAP_INDEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<sitemapindex\b").unwrap());
static LOC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<loc>\s*(.*?)\s*</loc>").unwrap());
static ROBOTS_SITEMAP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)^\s*sitemap:\s*(\S+)").unwrap());
static TLS: LazyLock<Result<std::sync::Arc<rustls::ClientConfig>, String>> = LazyLock::new(konfiguracja_tls);

/// Przerwanie pracy sygnałem (w wiązaniu `py.check_signals()`: Ctrl+C daje `KeyboardInterrupt`).
pub(crate) type Przerwanie<'a, E> = dyn FnMut() -> Result<(), E> + 'a;

/// Argumenty polecenia `klucz`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArgumentyKlucz {
    pub katalog: PathBuf,
    pub json: bool,
}

/// Argumenty polecenia `zglos` (także obiekt `argparse.Namespace` w wiązaniu).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArgumentyZglos {
    pub strona: String,
    pub katalog: Option<PathBuf>,
    pub klucz: Option<String>,
    pub url: Option<Vec<String>>,
    pub na_sucho: bool,
    pub json: bool,
}

/// Wynik parsowania poleceń CLI.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Parsowanie {
    Klucz(ArgumentyKlucz),
    Zglos(ArgumentyZglos),
    Pomoc(String),
    Blad(String),
}

/// Wynik `main`: kod wyjścia z wyjściem na stdout albo pomoc/błąd argparse (SystemExit).
#[derive(Debug, Clone, PartialEq)]
pub enum WynikMain {
    Kod { kod: i32, wyjscie: String },
    Pomoc(String),
    Blad(String),
}

/// Wynik jednej porcji `wyslij`: status, opis i słownik oddawany wołającemu.
#[derive(Debug, Clone, PartialEq)]
pub struct WynikWysylki {
    pub status: i64,
    pub opis: String,
    pub wartosc: Value,
}

/// Operacje sieciowe używane przez `zglos` i sitemapy; wiązanie PyO3 oddaje wywołania Pythona, a `Siec`
/// prawdziwe HTTP z przerwaniem.
pub trait Operacje<E> {
    fn pobierz(&mut self, url: &str, limit: Option<usize>) -> Result<(i64, Vec<u8>), E>;
    fn wyslij(&mut self, host: &str, klucz: &str, adresy: &[String], api: &str) -> Result<Vec<WynikWysylki>, E>;
    fn przerwanie(&mut self) -> Result<(), E>;
}

/// Prawdziwa sieć: `pobierz` i `wyslij` z timeoutami jak w Pythonie i czekaniem przerywalnym sygnałem.
pub struct Siec<'a, 'b, E> {
    przerwanie: &'a mut Przerwanie<'b, E>,
}

impl<E> fmt::Debug for Siec<'_, '_, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Siec")
    }
}

impl<'a, 'b, E> Siec<'a, 'b, E> {
    pub fn nowa(przerwanie: &'a mut Przerwanie<'b, E>) -> Self {
        Self { przerwanie }
    }
}

impl<E: From<Blad>> Operacje<E> for Siec<'_, '_, E> {
    fn pobierz(&mut self, url: &str, limit: Option<usize>) -> Result<(i64, Vec<u8>), E> {
        let przerwanie = &mut *self.przerwanie;
        pobierz(url, limit.unwrap_or(LIMIT_MAPY), przerwanie)
    }

    fn wyslij(&mut self, host: &str, klucz: &str, adresy: &[String], api: &str) -> Result<Vec<WynikWysylki>, E> {
        let przerwanie = &mut *self.przerwanie;
        wyslij(host, klucz, adresy, api, przerwanie)
    }

    fn przerwanie(&mut self) -> Result<(), E> {
        let przerwanie = &mut *self.przerwanie;
        przerwanie()
    }
}

fn konfiguracja_tls() -> Result<std::sync::Arc<rustls::ClientConfig>, String> {
    let mut korzenie = rustls::RootCertStore::empty();
    let wynik = rustls_native_certs::load_native_certs();
    let _ = korzenie.add_parsable_certificates(wynik.certs);
    korzenie.roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let budowniczy = rustls::ClientConfig::builder_with_provider(dostawca_ring().into())
        .with_protocol_versions(&[&rustls::version::TLS12, &rustls::version::TLS13])
        .map_err(|e| format!("nie udało się ustawić TLS: {e}"))?;
    Ok(std::sync::Arc::new(
        budowniczy.with_root_certificates(korzenie).with_no_client_auth(),
    ))
}

fn proxy_z_listy(zmienne: impl Iterator<Item = (String, String)>, cgi: bool) -> UstawieniaProxy {
    let mut wpisy: Vec<(String, String, bool)> = Vec::new();
    for (nazwa, wartosc) in zmienne {
        let dolna = nazwa.to_ascii_lowercase();
        if dolna.len() > 5 && dolna.ends_with("_proxy") {
            let klucz = dolna[..dolna.len() - 6].to_owned();
            let mala = nazwa.ends_with("_proxy");
            wpisy.push((klucz, wartosc, mala));
        }
    }
    let mut mapa: HashMap<String, String> = HashMap::new();
    for (klucz, wartosc, _) in &wpisy {
        if !wartosc.is_empty() {
            mapa.insert(klucz.clone(), wartosc.clone());
        }
    }
    // CVE-2016-1000110: w CGI (REQUEST_METHOD) HTTP_PROXY może pochodzić z nagłówka Proxy klienta.
    if cgi {
        mapa.remove("http");
    }
    for (klucz, wartosc, mala) in &wpisy {
        if *mala {
            if wartosc.is_empty() {
                mapa.remove(klucz);
            } else {
                mapa.insert(klucz.clone(), wartosc.clone());
            }
        }
    }
    let wez = |klucz: &str| mapa.get(klucz).cloned();
    UstawieniaProxy {
        http: wez("http"),
        https: wez("https"),
        all: wez("all"),
        no: wez("no"),
    }
}

fn proxy_z_otoczenia() -> UstawieniaProxy {
    let zmienne = std::env::vars_os().filter_map(|(nazwa, wartosc)| {
        let nazwa = nazwa.into_string().ok()?;
        let wartosc = wartosc.into_string().ok()?;
        Some((nazwa, wartosc))
    });
    proxy_z_listy(zmienne, std::env::var_os("REQUEST_METHOD").is_some())
}

fn podziel_host_port(host: &str) -> (&str, Option<&str>) {
    if let Some(po) = host.strip_prefix('[')
        && let Some((wewnatrz, reszta)) = po.split_once(']')
    {
        let port = reszta
            .strip_prefix(':')
            .filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        return (wewnatrz, port);
    }
    if let Some((przed, po)) = host.rsplit_once(':')
        && !po.is_empty()
        && po.bytes().all(|b| b.is_ascii_digit())
    {
        return (przed, Some(po));
    }
    (host, None)
}

fn proxy_bypass(host: &str, no_proxy: Option<&str>) -> bool {
    let Some(no_proxy) = no_proxy else {
        return false;
    };
    if no_proxy == "*" {
        return true;
    }
    let host = host.to_lowercase();
    let (hostonly, _) = podziel_host_port(&host);
    for nazwa in no_proxy.split(',') {
        let nazwa = system::py_strip(nazwa);
        if nazwa.is_empty() {
            continue;
        }
        let nazwa = nazwa.trim_start_matches('.').to_lowercase();
        if hostonly == nazwa || host == nazwa {
            return true;
        }
        let z_kropka = format!(".{nazwa}");
        if hostonly.ends_with(&z_kropka) || host.ends_with(&z_kropka) {
            return true;
        }
    }
    false
}

fn proxy_dla_adresu(url: &str, ustawienia: &UstawieniaProxy) -> Option<String> {
    let Ok(parsed) = Url::parse(url) else {
        return None;
    };
    if let Some(host) = parsed.host_str() {
        let host = host.to_lowercase();
        let host = match parsed.port() {
            Some(port) => format!("{host}:{port}"),
            None => host,
        };
        if proxy_bypass(&host, ustawienia.no.as_deref()) {
            return None;
        }
    }
    let wlasny = match parsed.scheme() {
        "https" => ustawienia.https.as_ref(),
        "http" => ustawienia.http.as_ref(),
        _ => None,
    };
    wlasny.or(ustawienia.all.as_ref()).cloned()
}

fn agent(czas: Duration, url: &str) -> Result<ureq::Agent, String> {
    let tls = match TLS.as_ref() {
        Ok(tls) => tls.clone(),
        Err(e) => return Err(e.clone()),
    };
    let mut budowniczy = ureq::AgentBuilder::new()
        .timeout_connect(czas)
        .timeout_read(czas)
        .timeout_write(czas)
        .redirects(10)
        .tls_config(tls);
    let proxy = proxy_z_otoczenia();
    if let Some(proxy) = proxy_dla_adresu(url, &proxy) {
        let proxy = if proxy.contains("://") {
            proxy
        } else {
            format!("http://{proxy}")
        };
        let proxy = ureq::Proxy::new(proxy).map_err(|e| format!("błędny proxy: {e}"))?;
        budowniczy = budowniczy.proxy(proxy);
    }
    Ok(budowniczy.build())
}

fn pobierz_http(url: &str, limit: usize) -> (i64, Vec<u8>) {
    let Ok(agent) = agent(Duration::from_secs(30), url) else {
        return (0, Vec::new());
    };
    match agent.get(url).set("User-Agent", UA).call() {
        Ok(odp) => {
            let status = i64::from(odp.status());
            if !(200..300).contains(&status) {
                return (status, Vec::new());
            }
            let mut dane = Vec::new();
            let mut czytnik = odp.into_reader().take(limit as u64);
            if czytnik.read_to_end(&mut dane).is_err() {
                return (0, Vec::new());
            }
            (status, dane)
        }
        Err(ureq::Error::Status(kod, _)) => (i64::from(kod), Vec::new()),
        Err(_) => (0, Vec::new()),
    }
}

fn tekst_bledu_io(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "timed out".to_owned(),
        io::ErrorKind::UnexpectedEof => "Remote end closed connection without response".to_owned(),
        _ => match e.raw_os_error() {
            Some(kod) => Blad::bez_sciezki(io::Error::from_raw_os_error(kod)).to_string(),
            None => e.to_string(),
        },
    }
}

fn tekst_bledu_io_tekstu(tekst: &str) -> String {
    let dolny = tekst.to_ascii_lowercase();
    if dolny.contains("timed out") || dolny.contains("timeout") {
        return "timed out".to_owned();
    }
    if dolny.contains("unexpected end")
        || dolny.contains("eof")
        || dolny.contains("closed connection")
        || dolny.contains("connection closed")
    {
        return "Remote end closed connection without response".to_owned();
    }
    if let Some((_, reszta)) = tekst.rsplit_once("(os error ")
        && let Some(kod) = reszta.strip_suffix(')')
        && let Ok(kod) = kod.parse::<i32>()
    {
        return Blad::bez_sciezki(io::Error::from_raw_os_error(kod)).to_string();
    }
    tekst.to_owned()
}

fn tekst_bledu_dns(e: &io::Error) -> String {
    tekst_bledu_dns_tekstu(&e.to_string())
}

fn tekst_bledu_dns_tekstu(tekst: &str) -> String {
    let opis = tekst
        .strip_prefix("failed to lookup address information: ")
        .unwrap_or(tekst);
    let kod = match opis {
        "Name or service not known" => Some("-2"),
        "Temporary failure in name resolution" => Some("-3"),
        "No address associated with hostname" => Some("-5"),
        "Servname not supported for ai_socktype" => Some("-8"),
        _ => None,
    };
    match kod {
        Some(kod) => format!("[Errno {kod}] {opis}"),
        None => opis.to_owned(),
    }
}

fn blad_po_polaczeniu(blad: &io::Error) -> bool {
    use io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, TimedOut, UnexpectedEof, WouldBlock};
    matches!(
        blad.kind(),
        TimedOut | WouldBlock | UnexpectedEof | ConnectionReset | ConnectionAborted | BrokenPipe
    )
}

fn zrodlo_io(e: &ureq::Transport) -> Option<&io::Error> {
    let mut zrodlo = StdError::source(e);
    while let Some(blad) = zrodlo {
        if let Some(io_err) = blad.downcast_ref::<io::Error>() {
            return Some(io_err);
        }
        zrodlo = blad.source();
    }
    None
}

fn tekst_bledu_transportu(e: &ureq::Transport) -> String {
    let io_err = zrodlo_io(e);
    match e.kind() {
        ureq::ErrorKind::ConnectionFailed => {
            let powod = io_err
                .map(tekst_bledu_io)
                .or_else(|| e.message().map(tekst_bledu_io_tekstu))
                .unwrap_or_else(|| e.to_string());
            format!("<urlopen error {powod}>")
        }
        ureq::ErrorKind::Dns => {
            let powod = io_err
                .map(tekst_bledu_dns)
                .or_else(|| e.message().map(tekst_bledu_dns_tekstu))
                .unwrap_or_else(|| e.to_string());
            format!("<urlopen error {powod}>")
        }
        _ => {
            let powod = io_err
                .map(tekst_bledu_io)
                .or_else(|| e.message().map(tekst_bledu_io_tekstu))
                .unwrap_or_else(|| e.to_string());
            let bez_wrappera = match io_err {
                Some(blad) => blad_po_polaczeniu(blad),
                None => {
                    let dolny = e.message().unwrap_or("").to_ascii_lowercase();
                    dolny.contains("timed out")
                        || dolny.contains("timeout")
                        || dolny.contains("unexpected end")
                        || dolny.contains("eof")
                        || dolny.contains("closed connection")
                        || dolny.contains("connection closed")
                }
            };
            let polaczenie = e
                .message()
                .is_some_and(|tekst| tekst.to_ascii_lowercase().contains("tcp connect"));
            if bez_wrappera && !polaczenie {
                powod
            } else {
                format!("<urlopen error {powod}>")
            }
        }
    }
}

fn wyslij_http(api: &str, cialo: Vec<u8>) -> Result<i64, String> {
    let bez_frag = bez_fragmentu(api);
    let typ = typ_z_url(bez_frag).unwrap_or_default();
    if !matches!(typ.as_str(), "http" | "https") {
        return Err(format!("brak połączenia: <urlopen error unknown url type: {typ}>"));
    }
    if host_request(bez_frag).is_none_or(|host| host.is_empty()) {
        return Err("brak połączenia: <urlopen error no host given>".to_owned());
    }
    let agent = agent(Duration::from_secs(60), api).map_err(|e| format!("brak połączenia: {e}"))?;
    match agent
        .post(api)
        .set("Content-Type", "application/json; charset=utf-8")
        .set("User-Agent", UA)
        .send_bytes(&cialo)
    {
        Ok(odp) => Ok(i64::from(odp.status())),
        Err(ureq::Error::Status(kod, _)) => Ok(i64::from(kod)),
        Err(ureq::Error::Transport(e)) => Err(format!("brak połączenia: {}", tekst_bledu_transportu(&e))),
    }
}

/// Czekanie na pracę wątku z przerwaniem: sygnał sprawdzany przed startem i co `KROK_PRZERWANIA`.
fn z_przerwaniem<T: Send + 'static, E>(
    praca: impl FnOnce() -> T + Send + 'static,
    przerwanie: &mut Przerwanie<'_, E>,
) -> Result<T, E> {
    przerwanie()?;
    let (nadawca, odbiorca) = mpsc::channel();
    let _ = std::thread::spawn(move || {
        let _ = nadawca.send(praca());
    });
    loop {
        match odbiorca.recv_timeout(KROK_PRZERWANIA) {
            Ok(wynik) => return Ok(wynik),
            Err(mpsc::RecvTimeoutError::Timeout) => przerwanie()?,
            Err(mpsc::RecvTimeoutError::Disconnected) => panic!("wątek sieci zakończył się bez wyniku"),
        }
    }
}

/// Pobiera URL (GET, timeout 30 s): (status, pierwsze `limit` bajtów). Błąd HTTP oddaje kod z pustymi danymi,
/// brak połączenia i błąd odczytu zero.
pub(crate) fn pobierz<E: From<Blad>>(
    url: &str,
    limit: usize,
    przerwanie: &mut Przerwanie<'_, E>,
) -> Result<(i64, Vec<u8>), E> {
    let url = sprawdz_request(url).map_err(E::from)?;
    z_przerwaniem(move || pobierz_http(&url, limit), &mut *przerwanie)
}

/// Opis odpowiedzi API (albo "nieznana odpowiedź").
pub(crate) fn opis_odpowiedzi(status: i64) -> &'static str {
    ODPOWIEDZI
        .iter()
        .find(|(kod, _)| i64::from(*kod) == status)
        .map_or("nieznana odpowiedź", |(_, opis)| *opis)
}

fn wartosc_wyslanego(adresy: i64, status: i64, opis: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert("adresy".to_owned(), Value::Number(adresy.into()));
    mapa.insert("status".to_owned(), Value::Number(status.into()));
    mapa.insert("opis".to_owned(), Value::String(opis.to_owned()));
    Value::Object(mapa)
}

fn cialo_zgloszenia(host: &str, klucz: &str, paczka: &[String]) -> Vec<u8> {
    let mut mapa = Map::new();
    mapa.insert("host".to_owned(), Value::String(host.to_owned()));
    mapa.insert("key".to_owned(), Value::String(klucz.to_owned()));
    mapa.insert(
        "keyLocation".to_owned(),
        Value::String(format!("https://{host}/{klucz}.txt")),
    );
    mapa.insert(
        "urlList".to_owned(),
        Value::Array(paczka.iter().map(|u| Value::String(u.clone())).collect()),
    );
    dumps(&Value::Object(mapa), true, false, None).into_bytes()
}

/// Wysyła adresy do API IndexNow po `PACZKA` (POST, timeout 60 s); zwraca wynik dla każdej porcji.
pub(crate) fn wyslij<E: From<Blad>>(
    host: &str,
    klucz: &str,
    adresy: &[String],
    api: &str,
    przerwanie: &mut Przerwanie<'_, E>,
) -> Result<Vec<WynikWysylki>, E> {
    let mut wyniki = Vec::new();
    for paczka in adresy.chunks(PACZKA) {
        przerwanie()?;
        let api = sprawdz_request(api).map_err(E::from)?;
        let cialo = cialo_zgloszenia(host, klucz, paczka);
        let wynik = z_przerwaniem(move || wyslij_http(&api, cialo), &mut *przerwanie)?;
        let ile = paczka.len() as i64;
        let (status, opis) = match wynik {
            Ok(status) => (status, opis_odpowiedzi(status).to_owned()),
            Err(opis) => (0, opis),
        };
        let wartosc = wartosc_wyslanego(ile, status, &opis);
        wyniki.push(WynikWysylki { status, opis, wartosc });
    }
    Ok(wyniki)
}

fn nazwa_rozszerzenie(plik: &Path) -> (String, String) {
    let nazwa = nazwa_path(plik);
    let bez_kropek = nazwa.trim_start_matches('.');
    let suffix = match bez_kropek.rfind('.') {
        Some(i) => bez_kropek[i..].to_owned(),
        None => String::new(),
    };
    let stem = match nazwa.rfind('.') {
        Some(i) if !nazwa[..i].trim_start_matches('.').is_empty() => nazwa[..i].to_owned(),
        _ => nazwa,
    };
    (stem, suffix)
}

fn klucz_poprawny(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    (8..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Plik klucza IndexNow: nazwa `<klucz>.txt`, treść = ten sam klucz.
pub(crate) fn klucz_z_pliku(plik: &Path) -> Option<String> {
    let plik = system::pathlib(plik.as_os_str());
    let (stem, suffix) = nazwa_rozszerzenie(&plik);
    if suffix != ".txt" || !klucz_poprawny(&stem) {
        return None;
    }
    let tresc = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10).ok()?;
    let tresc = system::py_strip(&tresc);
    (tresc == stem).then(|| tresc.to_owned())
}

/// Najmniejszy poprawny klucz z plików `*.txt` w katalogu.
pub(crate) fn znajdz_klucz(katalog: &Path) -> Option<String> {
    let katalog = system::pathlib(katalog.as_os_str());
    let wpisy = std::fs::read_dir(&katalog).ok()?;
    let mut klucze = Vec::new();
    for wpis in wpisy.flatten() {
        if let Some(klucz) = klucz_z_pliku(&wpis.path()) {
            klucze.push(klucz);
        }
    }
    klucze.sort();
    klucze.into_iter().next()
}

/// Tworzy katalog i nowy klucz (`<klucz>.txt` z kluczem i nową linią) albo zwraca istniejący.
pub(crate) fn utworz_klucz(katalog: &Path) -> Result<(String, PathBuf, bool), Blad> {
    let katalog = system::pathlib(katalog.as_os_str());
    std::fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
    if let Some(istniejacy) = znajdz_klucz(&katalog) {
        let plik = zlacz(&katalog, &format!("{istniejacy}.txt"));
        return Ok((istniejacy, plik, false));
    }
    let mut bajty = [0u8; 16];
    getrandom::getrandom(&mut bajty).map_err(|e| Blad::bez_sciezki(io::Error::other(e.to_string())))?;
    let klucz = skrot::hex(&bajty);
    let plik = zlacz(&katalog, &format!("{klucz}.txt"));
    przenosne::zapisz_platformowo(&plik, &format!("{klucz}\n"))?;
    Ok((klucz, plik, true))
}

fn zla_wartosc(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, tekst)
}

fn normalizuj_url(url: &str) -> String {
    let bez = url.trim_start_matches(|c: char| (c as u32) <= 0x20);
    bez.replace(['\t', '\r', '\n'], "")
}

fn unquote_url(tekst: &str) -> String {
    let bajty = tekst.as_bytes();
    let mut wynik = Vec::with_capacity(bajty.len());
    let mut i = 0;
    let hex = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    while i < bajty.len() {
        if bajty[i] == b'%'
            && i + 2 < bajty.len()
            && let (Some(a), Some(b)) = (hex(bajty[i + 1]), hex(bajty[i + 2]))
        {
            wynik.push((a << 4) | b);
            i += 3;
            continue;
        }
        wynik.push(bajty[i]);
        i += 1;
    }
    String::from_utf8_lossy(&wynik).into_owned()
}

fn typ_z_url(url: &str) -> Option<String> {
    let i = url.find(':')?;
    let typ = &url[..i];
    if typ.is_empty() || typ.contains('/') {
        return None;
    }
    Some(typ.to_lowercase())
}

fn bez_fragmentu(url: &str) -> &str {
    match url.rfind('#') {
        Some(i) => &url[..i],
        None => url,
    }
}

fn unwrap_request(url: &str) -> String {
    let tekst = system::py_strip(url);
    let tekst = if tekst.starts_with('<') && tekst.ends_with('>') {
        system::py_strip(&tekst[1..tekst.len() - 1])
    } else {
        tekst
    };
    let tekst = match tekst.strip_prefix("URL:") {
        Some(reszta) => system::py_strip(reszta),
        None => tekst,
    };
    tekst.to_owned()
}

fn host_request(url_bez_fragmentu: &str) -> Option<String> {
    let reszta = &url_bez_fragmentu[url_bez_fragmentu.find(':')? + 1..];
    let po = reszta.strip_prefix("//")?;
    let koniec = po.find(['/', '#', '?']).unwrap_or(po.len());
    let host = &po[..koniec];
    if host.is_empty() {
        return Some(String::new());
    }
    Some(unquote_url(host))
}

fn sprawdz_znaki_kontrolne(tekst: &str) -> Result<(), Blad> {
    if let Some(znak) = tekst.chars().find(|c| (*c as u32) <= 0x20 || *c == '\x7f') {
        return Err(zla_wartosc(format!(
            "URL can't contain control characters. {} (found at least {})",
            system::repr_napisu(tekst),
            system::repr_napisu(&znak.to_string())
        )));
    }
    Ok(())
}

fn sprawdz_host_http(host: &str) -> Result<(), Blad> {
    let i = host.rfind(':');
    let j = host.rfind(']');
    let (host_czesc, port) = match i {
        Some(i) if j.is_none_or(|j| i > j) => (&host[..i], Some(&host[i + 1..])),
        _ => (host, None),
    };
    if let Some(port) = port
        && !port.is_empty()
        && port.trim().parse::<i64>().is_err()
    {
        return Err(zla_wartosc(format!("nonnumeric port: '{port}'")));
    }
    let host_czesc = host_czesc
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host_czesc);
    sprawdz_znaki_kontrolne(host_czesc)
}

fn selector_request(url_bez_fragmentu: &str) -> Option<String> {
    let reszta = &url_bez_fragmentu[url_bez_fragmentu.find(':')? + 1..];
    let po = reszta.strip_prefix("//")?;
    let koniec = po.find(['/', '#', '?']).unwrap_or(po.len());
    let selektor = &po[koniec..];
    if !selektor.is_empty() && !selektor.starts_with('/') {
        return Some(format!("/{selektor}"));
    }
    Some(selektor.to_owned())
}

fn poprawny_ipvfuture(hostname: &str) -> bool {
    let Some(reszta) = hostname.strip_prefix('v') else {
        return false;
    };
    let Some((hex, ogon)) = reszta.split_once('.') else {
        return false;
    };
    !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) && !ogon.is_empty() && !ogon.contains('\n')
}

fn sprawdz_bracketed_host(hostname: &str) -> Result<(), Blad> {
    if hostname.starts_with('v') {
        if !poprawny_ipvfuture(hostname) {
            return Err(zla_wartosc("IPvFuture address is invalid"));
        }
        return Ok(());
    }
    if hostname.parse::<Ipv4Addr>().is_ok() {
        return Err(zla_wartosc("An IPv4 address cannot be in brackets"));
    }
    let bez_strefy = match hostname.split_once('%') {
        Some((adres, strefa)) => {
            if strefa.is_empty() || strefa.contains('%') {
                return Err(zla_wartosc(format!(
                    "{} does not appear to be an IPv4 or IPv6 address",
                    system::repr_napisu(hostname)
                )));
            }
            adres
        }
        None => hostname,
    };
    if bez_strefy.parse::<Ipv6Addr>().is_err() {
        return Err(zla_wartosc(format!(
            "{} does not appear to be an IPv4 or IPv6 address",
            system::repr_napisu(hostname)
        )));
    }
    Ok(())
}

fn sprawdz_bracketed_netloc(netloc: &str) -> Result<(), Blad> {
    let hostinfo = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let (przed, po_otw) = match hostinfo.split_once('[') {
        Some((p, r)) => (p, Some(r)),
        None => (hostinfo, None),
    };
    let hostname = if let Some(po_otw) = po_otw {
        if !przed.is_empty() {
            return Err(zla_wartosc("Invalid IPv6 URL"));
        }
        let (hostname, port) = po_otw.split_once(']').unwrap_or((po_otw, ""));
        if !port.is_empty() && !port.starts_with(':') {
            return Err(zla_wartosc("Invalid IPv6 URL"));
        }
        hostname
    } else {
        hostinfo.split_once(':').map_or(hostinfo, |(h, _)| h)
    };
    sprawdz_bracketed_host(hostname)
}

fn sprawdz_netloc(netloc: &str) -> Result<(), Blad> {
    let ma_otw = netloc.contains('[');
    let ma_zam = netloc.contains(']');
    if ma_otw != ma_zam {
        return Err(zla_wartosc("Invalid IPv6 URL"));
    }
    if ma_otw && ma_zam {
        sprawdz_bracketed_netloc(netloc)?;
    }
    if netloc.is_empty() || netloc.is_ascii() {
        return Ok(());
    }
    let n = netloc.replace(['@', ':', '#', '?'], "");
    let n2: String = n.nfkc().collect();
    if n != n2 && n2.contains(['/', '?', '#', '@', ':']) {
        return Err(zla_wartosc(format!(
            "netloc '{netloc}' contains invalid characters under NFKC normalization"
        )));
    }
    Ok(())
}

fn podziel_url_netloc(url: &str) -> Result<(String, Option<String>), Blad> {
    let url = normalizuj_url(url);
    let mut scheme = String::new();
    let mut reszta = url.as_str();
    if let Some(i) = url.find(':')
        && i > 0
    {
        let prefiks = &url[..i];
        let mut znaki = prefiks.chars();
        let pierwszy = znaki.next().unwrap_or(' ');
        if pierwszy.is_ascii_alphabetic() && znaki.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
            scheme = prefiks.to_ascii_lowercase();
            reszta = &url[i + 1..];
        }
    }
    let netloc = reszta.strip_prefix("//").map(|po| {
        let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
        po[..koniec].to_owned()
    });
    if let Some(netloc) = &netloc {
        sprawdz_netloc(netloc)?;
    }
    Ok((scheme, netloc))
}

fn host_z_netloc(netloc: &str) -> Option<String> {
    let hostinfo = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let hostname = if let Some((_, po)) = hostinfo.split_once('[') {
        let (h, _) = po.split_once(']').unwrap_or((po, ""));
        h
    } else {
        hostinfo.split_once(':').map_or(hostinfo, |(h, _)| h)
    };
    if hostname.is_empty() {
        return None;
    }
    let (host, strefa) = match hostname.split_once('%') {
        Some((h, z)) => (h, Some(z)),
        None => (hostname, None),
    };
    let mut wynik = host.to_lowercase();
    if let Some(z) = strefa {
        wynik.push('%');
        wynik.push_str(z);
    }
    Some(wynik)
}

fn podziel_url(url: &str) -> Result<(String, Option<String>), Blad> {
    let (scheme, netloc) = podziel_url_netloc(url)?;
    Ok((scheme, netloc.as_deref().and_then(host_z_netloc)))
}

fn urljoin(baza: &str, sciezka: &str) -> Result<String, Blad> {
    let baza = normalizuj_url(baza);
    let (scheme, netloc) = podziel_url_netloc(&baza)?;
    podziel_url_netloc(sciezka)?;
    if !scheme.is_empty()
        && let Some(netloc) = netloc
    {
        return Ok(format!("{scheme}://{netloc}{sciezka}"));
    }
    if let Some(reszta) = baza.strip_prefix("//") {
        let koniec = reszta.find(['/', '?', '#']).unwrap_or(reszta.len());
        return Ok(format!("//{}{}", &reszta[..koniec], sciezka));
    }
    Ok(sciezka.to_owned())
}

fn sprawdz_request(url: &str) -> Result<String, Blad> {
    let tekst = unwrap_request(url);
    let (bez_frag, fragment) = match tekst.rfind('#') {
        Some(i) => (&tekst[..i], Some(&tekst[i + 1..])),
        None => (tekst.as_str(), None),
    };
    let Some(typ) = typ_z_url(bez_frag) else {
        let pelny = match fragment {
            Some(f) if !f.is_empty() => format!("{bez_frag}#{f}"),
            _ => bez_frag.to_owned(),
        };
        return Err(zla_wartosc(format!(
            "unknown url type: {}",
            system::repr_napisu(&pelny)
        )));
    };
    let pelny = match fragment {
        Some(f) if !f.is_empty() => format!("{bez_frag}#{f}"),
        _ => bez_frag.to_owned(),
    };
    podziel_url_netloc(&pelny)?;
    if matches!(typ.as_str(), "http" | "https")
        && let Some(host) = host_request(bez_frag)
        && !host.is_empty()
    {
        sprawdz_host_http(&host)?;
        sprawdz_znaki_kontrolne(&selector_request(bez_frag).unwrap_or_default())?;
    }
    Ok(pelny)
}

fn jest_ip(s: &str) -> bool {
    if s.parse::<IpAddr>().is_ok() {
        return true;
    }
    if let Some((bez, strefa)) = s.split_once('%') {
        return !bez.is_empty() && !strefa.is_empty() && !strefa.contains('%') && bez.parse::<Ipv6Addr>().is_ok();
    }
    false
}

/// Czy host to podgląd albo adres lokalny (nie zgłaszamy).
pub(crate) fn adres_podgladu(host: &str) -> bool {
    let host = host.to_lowercase();
    let host = host.trim_end_matches('.');
    if host == "localhost" || PODGLADY.iter().any(|p| host.ends_with(p)) {
        return true;
    }
    let host = host.trim_matches(|c| c == '[' || c == ']');
    jest_ip(host)
}

/// Encja HTML5 z tabeli `markup5ever` (nazwa z opcjonalnym średnikiem).
fn encja(nazwa: &str) -> Option<(char, Option<char>)> {
    let &(pierwszy, drugi) = NAMED_ENTITIES.get(nazwa)?;
    if pierwszy == 0 {
        return None;
    }
    let pierwszy = char::from_u32(pierwszy)?;
    let drugi = if drugi == 0 { None } else { char::from_u32(drugi) };
    Some((pierwszy, drugi))
}

/// Zamienia encje HTML na znaki (pełna tabela nazwanych encji HTML5 i encje numeryczne, jak `html.unescape`).
fn html_unescape(tekst: &str) -> String {
    if !tekst.contains('&') {
        return tekst.to_owned();
    }
    let bajty = tekst.as_bytes();
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0;
    while i < tekst.len() {
        let znak = tekst[i..].chars().next().unwrap_or('\0');
        if znak != '&' {
            wynik.push(znak);
            i += znak.len_utf8();
            continue;
        }
        let start = i + 1;
        if start < tekst.len() && bajty[start] == b'#' {
            let hex = start + 1 < tekst.len() && matches!(bajty[start + 1], b'x' | b'X');
            let poczatek_cyfr = if hex { start + 2 } else { start + 1 };
            let mut koniec = poczatek_cyfr;
            while koniec < tekst.len()
                && (if hex {
                    bajty[koniec].is_ascii_hexdigit()
                } else {
                    bajty[koniec].is_ascii_digit()
                })
            {
                koniec += 1;
            }
            if koniec > poczatek_cyfr {
                let cyfry = &tekst[poczatek_cyfr..koniec];
                let kod = parsuj_kod(cyfry, if hex { 16 } else { 10 });
                zamien_kod(kod, &mut wynik);
                i = if koniec < tekst.len() && bajty[koniec] == b';' {
                    koniec + 1
                } else {
                    koniec
                };
                continue;
            }
        }
        let mut koniec = start;
        let mut liczba_znakow = 0usize;
        while koniec < tekst.len() && liczba_znakow < 32 {
            let c = tekst[koniec..].chars().next().unwrap_or('\0');
            if matches!(c, '\t' | '\n' | '\x0c' | ' ' | '<' | '&' | '#' | ';') {
                break;
            }
            koniec += c.len_utf8();
            liczba_znakow += 1;
        }
        if liczba_znakow > 0 {
            let ze_srednikiem = tekst[koniec..].starts_with(';');
            let koniec_wpisu = if ze_srednikiem { koniec + 1 } else { koniec };
            let wpis = &tekst[start..koniec_wpisu];
            if let Some((pierwszy, drugi)) = encja(wpis) {
                wynik.push(pierwszy);
                if let Some(drugi) = drugi {
                    wynik.push(drugi);
                }
                i = koniec_wpisu;
                continue;
            }
            let granice: Vec<usize> = wpis
                .char_indices()
                .map(|(pozycja, _)| pozycja)
                .chain(std::iter::once(wpis.len()))
                .collect();
            let liczba = granice.len() - 1;
            let mut dopasowanie = None;
            for dlugosc in (2..liczba).rev() {
                let prefiks = &wpis[..granice[dlugosc]];
                if let Some((pierwszy, drugi)) = encja(prefiks) {
                    dopasowanie = Some((granice[dlugosc], pierwszy, drugi));
                    break;
                }
            }
            if let Some((dlugosc, pierwszy, drugi)) = dopasowanie {
                wynik.push(pierwszy);
                if let Some(drugi) = drugi {
                    wynik.push(drugi);
                }
                wynik.push_str(&wpis[dlugosc..]);
                i = koniec_wpisu;
                continue;
            }
            wynik.push('&');
            wynik.push_str(wpis);
            i = koniec_wpisu;
            continue;
        }
        wynik.push('&');
        i = start;
    }
    wynik
}

fn parsuj_kod(cyfry: &str, podstawa: u32) -> u32 {
    let mut wartosc: u64 = 0;
    for bajt in cyfry.bytes() {
        let cyfra = match bajt {
            b'0'..=b'9' => u32::from(bajt - b'0'),
            b'a'..=b'f' => u32::from(bajt - b'a') + 10,
            b'A'..=b'F' => u32::from(bajt - b'A') + 10,
            _ => return 0x11_0000,
        };
        wartosc = wartosc
            .saturating_mul(u64::from(podstawa))
            .saturating_add(u64::from(cyfra));
        if wartosc > 0x10_ffff {
            return 0x11_0000;
        }
    }
    wartosc as u32
}

fn zamien_kod(kod: u32, wynik: &mut String) {
    match kod {
        0 => wynik.push('\u{fffd}'),
        0x0d => wynik.push('\r'),
        0x80..=0x9f => match C1_REPLACEMENTS[(kod - 0x80) as usize] {
            Some(znak) => wynik.push(znak),
            None => wynik.push(char::from_u32(kod).unwrap_or('\u{fffd}')),
        },
        0xd800..=0xdfff => wynik.push('\u{fffd}'),
        _ if kod > 0x10_ffff => wynik.push('\u{fffd}'),
        _ if niepoprawny_kod(kod) => {}
        _ => wynik.push(char::from_u32(kod).unwrap_or('\u{fffd}')),
    }
}

fn niepoprawny_kod(kod: u32) -> bool {
    matches!(kod, 0x1..=0x8 | 0x0b | 0x0e..=0x1f | 0x7f | 0xfdd0..=0xfdef) || matches!(kod & 0xffff, 0xfffe | 0xffff)
}

/// (czy indeks sitemap, adresy z <loc>).
pub(crate) fn lokacje(dane: &[u8]) -> (bool, Vec<String>) {
    let tekst = String::from_utf8_lossy(dane);
    let indeks = SITEMAP_INDEX.is_match(&tekst);
    let locs = LOC_RE
        .captures_iter(&tekst)
        .filter_map(|c| c.get(1).map(|m| html_unescape(system::py_strip(m.as_str()))))
        .collect();
    (indeks, locs)
}

/// Rozpakowuje gzip (z limitem `LIMIT_MAPY`); zły gzip daje puste dane, inne dane wracają bez zmian.
pub(crate) fn rozpakuj(dane: &[u8]) -> Vec<u8> {
    if !dane.starts_with(&[0x1f, 0x8b]) {
        return dane.to_vec();
    }
    rozpakuj_z_limitem(dane, LIMIT_MAPY)
}

/// Czyta cały strumień gzip (sprawdza zakończenie i sumę kontrolną), zachowując pierwsze `limit` bajtów;
/// uszkodzony albo urwany strumień daje puste dane.
fn rozpakuj_z_limitem(dane: &[u8], limit: usize) -> Vec<u8> {
    let mut dekoder = MultiGzDecoder::new(dane);
    let mut wynik = Vec::new();
    let mut bufor = [0u8; 8192];
    loop {
        match dekoder.read(&mut bufor) {
            Ok(0) => return wynik,
            Ok(ile) => {
                if wynik.len() < limit {
                    let wolne = limit - wynik.len();
                    wynik.extend_from_slice(&bufor[..ile.min(wolne)]);
                }
            }
            Err(_) => return Vec::new(),
        }
    }
}

fn dedup(lista: Vec<String>) -> Vec<String> {
    let mut widziane = HashSet::new();
    let mut wynik = Vec::new();
    for element in lista {
        if widziane.insert(element.clone()) {
            wynik.push(element);
        }
    }
    wynik
}

/// Adresy sitemap startowych: wpisy `Sitemap:` z robots.txt (gdy 200) i standardowe /sitemap-index.xml,
/// /sitemap.xml, bez powtórzeń.
pub(crate) fn mapy_startowe<E: From<Blad>>(baza: &str, op: &mut dyn Operacje<E>) -> Result<Vec<String>, E> {
    op.przerwanie()?;
    let adres_robots = urljoin(baza, "/robots.txt")?;
    let (status, robots) = op.pobierz(&adres_robots, None)?;
    let mut wyniki = Vec::new();
    if status == 200 {
        let tekst = String::from_utf8_lossy(&robots);
        for c in ROBOTS_SITEMAP.captures_iter(&tekst) {
            if let Some(m) = c.get(1) {
                wyniki.push(m.as_str().to_owned());
            }
        }
    }
    wyniki.push(urljoin(baza, "/sitemap-index.xml")?);
    wyniki.push(urljoin(baza, "/sitemap.xml")?);
    Ok(dedup(wyniki))
}

/// Adresy stron z sitemap hosta: (adresy, przeczytane sitemapy).
pub(crate) fn adresy_z_sitemap<E: From<Blad>>(baza: &str, op: &mut dyn Operacje<E>) -> Result<(Vec<String>, Vec<String>), E> {
    let host = podziel_url(baza)?.1;
    let startowe = mapy_startowe(baza, op)?;
    let mut kolejka: VecDeque<String> = startowe.into();
    let mut widziane = HashSet::new();
    let mut adresy = Vec::new();
    let mut przeczytane = Vec::new();
    while !kolejka.is_empty() && widziane.len() < MAKS_MAP {
        op.przerwanie()?;
        let mapa = kolejka.pop_front().unwrap_or_default();
        if widziane.contains(&mapa) || !podziel_url(&mapa).is_ok_and(|(_, h)| h == host) {
            continue;
        }
        widziane.insert(mapa.clone());
        let (status, dane) = op.pobierz(&mapa, None)?;
        if status != 200 || dane.is_empty() {
            continue;
        }
        let dane = rozpakuj(&dane);
        let (indeks, locs) = lokacje(&dane);
        if !indeks && !dane.windows(7).any(|w| w == b"<urlset".as_slice()) {
            continue;
        }
        przeczytane.push(mapa);
        if indeks {
            for l in locs {
                if !widziane.contains(&l) {
                    kolejka.push_back(l);
                }
            }
        } else {
            adresy.extend(locs);
        }
    }
    Ok((dedup(adresy), przeczytane))
}

/// Dzieli adresy na te z hosta (http/https) i obce, zachowując kolejność. Adres, którego nie da się rozebrać, jest obcy.
pub(crate) fn tylko_host(adresy: &[String], host: &str) -> (Vec<String>, Vec<String>) {
    adresy.iter().cloned().partition(|a| {
        podziel_url(a)
            .is_ok_and(|(scheme, h)| matches!(scheme.as_str(), "http" | "https") && h.as_deref() == Some(host))
    })
}

fn lista_pythona(lista: &[String]) -> String {
    let elementy: Vec<String> = lista.iter().map(|s| system::repr_napisu(s)).collect();
    format!("[{}]", elementy.join(", "))
}

fn push_tekst(mapa: &mut Map<String, Value>, klucz: &str, tekst: String) {
    if let Some(Value::Array(lista)) = mapa.get_mut(klucz) {
        lista.push(Value::String(tekst));
    }
}

/// Zgłoszenie adresów strony do IndexNow: słownik z kluczami w kolejności jak w Pythonie.
pub(crate) fn zglos<E: From<Blad>>(a: &ArgumentyZglos, op: &mut dyn Operacje<E>) -> Result<Value, E> {
    let baza = if a.strona.contains("://") {
        a.strona.clone()
    } else {
        format!("https://{}", a.strona)
    };
    let (scheme, host_opt) = podziel_url(&baza)?;
    let host = host_opt.unwrap_or_default();
    let mut w = Map::new();
    w.insert("strona".to_owned(), Value::String(baza.clone()));
    w.insert("host".to_owned(), Value::String(host.clone()));
    w.insert("errors".to_owned(), Value::Array(Vec::new()));
    w.insert("warnings".to_owned(), Value::Array(Vec::new()));
    w.insert("info".to_owned(), Value::Array(Vec::new()));
    if scheme != "https" || host.is_empty() {
        push_tekst(&mut w, "errors", "podaj produkcyjny adres https://domena".to_owned());
        return Ok(Value::Object(w));
    }
    if adres_podgladu(&host) {
        push_tekst(
            &mut w,
            "errors",
            format!("{host} to podgląd albo adres lokalny: IndexNow tylko dla strony produkcyjnej"),
        );
        return Ok(Value::Object(w));
    }
    let klucz = match &a.klucz {
        Some(k) if !k.is_empty() => Some(k.clone()),
        _ => a
            .katalog
            .as_deref()
            .filter(|k| !k.as_os_str().is_empty())
            .and_then(znajdz_klucz),
    };
    let Some(klucz) = klucz.filter(|k| klucz_poprawny(k)) else {
        push_tekst(
            &mut w,
            "errors",
            "brak klucza: `jarvo skrypt indexnow klucz <projekt>/public`, wdrożenie, potem --katalog <projekt>/public"
                .to_owned(),
        );
        return Ok(Value::Object(w));
    };
    w.insert("klucz".to_owned(), Value::String(klucz.clone()));
    let (adresy, sitemapy) = match &a.url {
        Some(url) if !url.is_empty() => (dedup(url.clone()), Vec::new()),
        _ => adresy_z_sitemap(&baza, op)?,
    };
    w.insert(
        "sitemapy".to_owned(),
        Value::Array(sitemapy.iter().map(|s| Value::String(s.clone())).collect()),
    );
    if sitemapy.is_empty() && !matches!(&a.url, Some(url) if !url.is_empty()) {
        push_tekst(
            &mut w,
            "errors",
            "brak sitemapy na stronie (robots.txt `Sitemap:`, /sitemap-index.xml, /sitemap.xml)".to_owned(),
        );
        return Ok(Value::Object(w));
    }
    let (adresy, obce) = tylko_host(&adresy, &host);
    if !obce.is_empty() {
        let ile = obce.len();
        let przyklad = lista_pythona(&obce[..obce.len().min(3)]);
        push_tekst(
            &mut w,
            "warnings",
            format!("{ile} adresów spoza {host} pominiętych, np. {przyklad}"),
        );
    }
    if adresy.is_empty() {
        push_tekst(&mut w, "errors", "brak adresów do zgłoszenia".to_owned());
        return Ok(Value::Object(w));
    }
    w.insert("adresy".to_owned(), Value::Number((adresy.len() as i64).into()));
    let plik = format!("https://{host}/{klucz}.txt");
    op.przerwanie()?;
    let (status, dane) = op.pobierz(&plik, Some(1024))?;
    let tresc = String::from_utf8_lossy(&dane);
    if status != 200 || system::py_strip(&tresc) != klucz {
        push_tekst(
            &mut w,
            "errors",
            format!("{plik} nie zwraca klucza (HTTP {status}): wdróż stronę z plikiem klucza i spróbuj ponownie"),
        );
        return Ok(Value::Object(w));
    }
    push_tekst(&mut w, "info", format!("plik klucza: {plik}"));
    if a.na_sucho {
        push_tekst(&mut w, "info", "na sucho: nic nie wysłano".to_owned());
        let przyklady: Vec<Value> = adresy.iter().take(10).map(|a| Value::String(a.clone())).collect();
        w.insert("przyklady".to_owned(), Value::Array(przyklady));
        return Ok(Value::Object(w));
    }
    op.przerwanie()?;
    let wyniki = op.wyslij(&host, &klucz, &adresy, API)?;
    let mut wyslane = Vec::new();
    for wynik in &wyniki {
        if wynik.status != 200 && wynik.status != 202 {
            push_tekst(
                &mut w,
                "errors",
                format!("IndexNow HTTP {}: {}", wynik.status, wynik.opis),
            );
        }
        wyslane.push(wynik.wartosc.clone());
    }
    w.insert("wyslane".to_owned(), Value::Array(wyslane));
    Ok(Value::Object(w))
}

fn zawin_tekst(tekst: &str, szerokosc: usize) -> String {
    let mut linie = Vec::new();
    let mut linia = String::new();
    for slowo in tekst.split_whitespace() {
        if !linia.is_empty() && linia.chars().count() + 1 + slowo.chars().count() > szerokosc {
            linie.push(linia.clone());
            linia.clear();
        }
        if !linia.is_empty() {
            linia.push(' ');
        }
        linia.push_str(slowo);
    }
    if !linia.is_empty() {
        linie.push(linia);
    }
    linie.join("\n")
}

fn zawin_uzycie(prog: &str, opcje: &[&str], pozycyjne: &[&str], prefix: &str) -> String {
    let szerokosc = 78usize;
    let opt_parts: Vec<String> = opcje.iter().map(|s| (*s).to_owned()).collect();
    let pos_parts: Vec<String> = pozycyjne.iter().map(|s| (*s).to_owned()).collect();
    let mut wszystkie = vec![prog.to_owned()];
    wszystkie.extend(opt_parts.iter().cloned());
    wszystkie.extend(pos_parts.iter().cloned());
    let pelne = wszystkie.join(" ");
    if prefix.chars().count() + pelne.chars().count() <= szerokosc {
        return format!("{prefix}{pelne}");
    }
    fn linie_czesci(parts: &[String], indent: &str, prefix: Option<&str>, szerokosc: usize) -> Vec<String> {
        let mut linie = Vec::new();
        let mut linia: Vec<String> = Vec::new();
        let indent_dlugosc = indent.chars().count();
        let mut linia_dlugosc = match prefix {
            Some(p) => p.chars().count().saturating_sub(1),
            None => indent_dlugosc.saturating_sub(1),
        };
        for part in parts {
            let dlugosc = part.chars().count();
            if linia_dlugosc + 1 + dlugosc > szerokosc && !linia.is_empty() {
                linie.push(format!("{indent}{}", linia.join(" ")));
                linia.clear();
                linia_dlugosc = indent_dlugosc.saturating_sub(1);
            }
            linia.push(part.clone());
            linia_dlugosc += dlugosc + 1;
        }
        if !linia.is_empty() {
            linie.push(format!("{indent}{}", linia.join(" ")));
        }
        if prefix.is_some() && !linie.is_empty() {
            let pierwsza = linie.remove(0);
            let skrocona: String = pierwsza.chars().skip(indent_dlugosc).collect();
            linie.insert(0, skrocona);
        }
        linie
    }
    let prog_dlugosc = prog.chars().count();
    let krotki = prefix.chars().count() + prog_dlugosc <= (0.75 * szerokosc as f64) as usize;
    let indent = if krotki {
        " ".repeat(prefix.chars().count() + prog_dlugosc + 1)
    } else {
        " ".repeat(prefix.chars().count())
    };
    let linie = if krotki {
        if !opt_parts.is_empty() {
            let mut czesci = vec![prog.to_owned()];
            czesci.extend(opt_parts.clone());
            let mut wynik = linie_czesci(&czesci, &indent, Some(prefix), szerokosc);
            wynik.extend(linie_czesci(&pos_parts, &indent, None, szerokosc));
            wynik
        } else if !pos_parts.is_empty() {
            let mut czesci = vec![prog.to_owned()];
            czesci.extend(pos_parts.clone());
            linie_czesci(&czesci, &indent, Some(prefix), szerokosc)
        } else {
            vec![prog.to_owned()]
        }
    } else {
        let mut czesci = opt_parts.clone();
        czesci.extend(pos_parts.clone());
        let mut wynik = linie_czesci(&czesci, &indent, None, szerokosc);
        if wynik.len() > 1 {
            wynik = Vec::new();
            wynik.extend(linie_czesci(&opt_parts, &indent, None, szerokosc));
            wynik.extend(linie_czesci(&pos_parts, &indent, None, szerokosc));
        }
        wynik.insert(0, prog.to_owned());
        wynik
    };
    format!("{prefix}{}", linie.join("\n"))
}

fn uzycie_top(prog: &str) -> String {
    zawin_uzycie(prog, &["[-h]"], &["{klucz,zglos} ..."], "usage: ")
}

fn uzycie_klucz(prog: &str) -> String {
    zawin_uzycie(&format!("{prog} klucz"), &["[-h]", "[--json]"], &["katalog"], "usage: ")
}

fn uzycie_zglos(prog: &str) -> String {
    zawin_uzycie(
        &format!("{prog} zglos"),
        &[
            "[-h]",
            "[--katalog KATALOG]",
            "[--klucz KLUCZ]",
            "[--url URL]",
            "[--na-sucho]",
            "[--json]",
        ],
        &["strona"],
        "usage: ",
    )
}

fn pomoc_glowna(prog: &str) -> String {
    let opis = zawin_tekst(
        "IndexNow: klucz strony i zgłoszenie adresów z sitemapy po wdrożeniu (tylko biblioteka standardowa).",
        78,
    );
    format!(
        "{}\n\n{opis}\n\npositional arguments:\n  {{klucz,zglos}}\n    klucz        plik klucza IndexNow w public/ projektu\n    zglos        zgłoś adresy z sitemapy wdrożonej strony\n\noptions:\n  -h, --help     show this help message and exit\n",
        uzycie_top(prog)
    )
}

fn pomoc_klucz(prog: &str) -> String {
    format!(
        "{}\n\npositional arguments:\n  katalog\n\noptions:\n  -h, --help  show this help message and exit\n  --json\n",
        uzycie_klucz(prog)
    )
}

fn pomoc_zglos(prog: &str) -> String {
    format!(
        "{}\n\npositional arguments:\n  strona\n\noptions:\n  -h, --help         show this help message and exit\n  --katalog KATALOG  public/ albo dist/ z plikiem klucza\n  --klucz KLUCZ\n  --url URL          tylko te adresy (można powtórzyć)\n  --na-sucho\n  --json\n",
        uzycie_zglos(prog)
    )
}

fn parsuj_klucz(prog: &str, argv: &[String]) -> Result<(ArgumentyKlucz, Vec<String>), Parsowanie> {
    let uzycie = uzycie_klucz(prog);
    let blad = |komunikat: String| Parsowanie::Blad(format!("{uzycie}\n{prog} klucz: error: {komunikat}\n"));
    let mut katalog: Option<PathBuf> = None;
    let mut json = false;
    let mut leftovers = Vec::new();
    let mut po_kresce = false;
    for token in argv {
        if !po_kresce && (token == "-h" || token == "--help") {
            return Err(Parsowanie::Pomoc(pomoc_klucz(prog)));
        }
        if !po_kresce && token == "--" {
            po_kresce = true;
            continue;
        }
        if !po_kresce && token.starts_with('-') && token != "-" {
            if token == "--json" {
                json = true;
            } else if let Some(wartosc) = token.strip_prefix("--json=") {
                return Err(blad(format!(
                    "argument --json: ignored explicit argument {}",
                    system::repr_napisu(wartosc)
                )));
            } else {
                leftovers.push(token.clone());
            }
            continue;
        }
        if katalog.is_none() {
            katalog = Some(PathBuf::from(token));
        } else {
            leftovers.push(token.clone());
        }
    }
    let Some(katalog) = katalog else {
        return Err(blad("the following arguments are required: katalog".to_owned()));
    };
    Ok((ArgumentyKlucz { katalog, json }, leftovers))
}

fn wyglada_na_opcje(s: &str) -> bool {
    if !s.starts_with('-') || s == "-" {
        return false;
    }
    let reszta = &s[1..];
    if reszta.is_empty() || reszta.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    if let Some((a, b)) = reszta.split_once('.')
        && !b.is_empty()
        && a.chars().all(|c| c.is_ascii_digit())
        && b.chars().all(|c| c.is_ascii_digit())
    {
        return false;
    }
    true
}

fn parsuj_zglos(prog: &str, argv: &[String]) -> Result<(ArgumentyZglos, Vec<String>), Parsowanie> {
    let uzycie = uzycie_zglos(prog);
    let blad = |komunikat: String| Parsowanie::Blad(format!("{uzycie}\n{prog} zglos: error: {komunikat}\n"));
    let mut strona: Option<String> = None;
    let mut katalog: Option<String> = None;
    let mut klucz: Option<String> = None;
    let mut url: Option<Vec<String>> = None;
    let mut na_sucho = false;
    let mut json = false;
    let mut leftovers = Vec::new();
    let mut po_kresce = false;
    let mut i = 0;
    while i < argv.len() {
        let token = &argv[i];
        if !po_kresce && (token == "-h" || token == "--help") {
            return Err(Parsowanie::Pomoc(pomoc_zglos(prog)));
        }
        if !po_kresce && token == "--" {
            po_kresce = true;
            i += 1;
            continue;
        }
        if !po_kresce && token.starts_with('-') && token != "-" {
            if token == "--na-sucho" {
                na_sucho = true;
                i += 1;
                continue;
            }
            if let Some(wartosc) = token.strip_prefix("--na-sucho=") {
                return Err(blad(format!(
                    "argument --na-sucho: ignored explicit argument {}",
                    system::repr_napisu(wartosc)
                )));
            }
            if token == "--json" {
                json = true;
                i += 1;
                continue;
            }
            if let Some(wartosc) = token.strip_prefix("--json=") {
                return Err(blad(format!(
                    "argument --json: ignored explicit argument {}",
                    system::repr_napisu(wartosc)
                )));
            }
            let (nazwa, wbudowana) = match token.split_once('=') {
                Some((n, v)) => (n, Some(v.to_owned())),
                None => (token.as_str(), None),
            };
            if matches!(nazwa, "--katalog" | "--klucz" | "--url") {
                let wartosc = match wbudowana {
                    Some(v) => v,
                    None => {
                        if i + 1 < argv.len() && !wyglada_na_opcje(&argv[i + 1]) {
                            i += 1;
                            argv[i].clone()
                        } else {
                            return Err(blad(format!("argument {nazwa}: expected one argument")));
                        }
                    }
                };
                match nazwa {
                    "--katalog" => katalog = (!wartosc.is_empty()).then_some(wartosc),
                    "--klucz" => klucz = (!wartosc.is_empty()).then_some(wartosc),
                    "--url" => url.get_or_insert_with(Vec::new).push(wartosc),
                    _ => {}
                }
                i += 1;
                continue;
            }
            leftovers.push(token.clone());
            i += 1;
            continue;
        }
        if strona.is_none() {
            strona = Some(token.clone());
        } else {
            leftovers.push(token.clone());
        }
        i += 1;
    }
    let Some(strona) = strona else {
        return Err(blad("the following arguments are required: strona".to_owned()));
    };
    Ok((
        ArgumentyZglos {
            strona,
            katalog: katalog.map(PathBuf::from),
            klucz,
            url,
            na_sucho,
            json,
        },
        leftovers,
    ))
}

/// Parsuje argumenty CLI jak `argparse` z oryginału (pomoc i błędy znak w znak).
pub(crate) fn parsuj(prog: &str, argv: &[String]) -> Parsowanie {
    let uzycie = uzycie_top(prog);
    let mut top_leftover = Vec::new();
    let mut cmd = None;
    let mut reszta = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let token = &argv[i];
        if token == "-h" || token == "--help" {
            return Parsowanie::Pomoc(pomoc_glowna(prog));
        }
        if token == "--" {
            if i + 1 < argv.len() {
                cmd = Some(argv[i + 1].clone());
                reszta = argv[i + 2..].to_vec();
            }
            break;
        }
        if token.starts_with('-') && token != "-" {
            top_leftover.push(token.clone());
            i += 1;
            continue;
        }
        cmd = Some(token.clone());
        reszta = argv[i + 1..].to_vec();
        break;
    }
    let Some(cmd) = cmd else {
        return Parsowanie::Blad(format!(
            "{uzycie}\n{prog}: error: the following arguments are required: cmd\n"
        ));
    };
    if cmd != "klucz" && cmd != "zglos" {
        let repr = system::repr_napisu(&cmd);
        return Parsowanie::Blad(format!(
            "{uzycie}\n{prog}: error: argument cmd: invalid choice: {repr} (choose from 'klucz', 'zglos')\n"
        ));
    }
    let wynik = if cmd == "klucz" {
        parsuj_klucz(prog, &reszta).map(|(a, leftovers)| {
            let mut wszystkie = top_leftover;
            wszystkie.extend(leftovers);
            (Parsowanie::Klucz(a), wszystkie)
        })
    } else {
        parsuj_zglos(prog, &reszta).map(|(a, leftovers)| {
            let mut wszystkie = top_leftover;
            wszystkie.extend(leftovers);
            (Parsowanie::Zglos(a), wszystkie)
        })
    };
    match wynik {
        Err(wynik) => wynik,
        Ok((wynik, leftovers)) => {
            if leftovers.is_empty() {
                wynik
            } else {
                Parsowanie::Blad(format!(
                    "{uzycie}\n{prog}: error: unrecognized arguments: {}\n",
                    leftovers.join(" ")
                ))
            }
        }
    }
}

fn as_posix(p: &Path) -> String {
    let tekst = p.to_string_lossy();
    if cfg!(windows) {
        tekst.replace('\\', "/")
    } else {
        tekst.into_owned()
    }
}

fn format_zglos(w: &Value) -> String {
    let host = w.get("host").and_then(Value::as_str).unwrap_or("");
    let adresy = w.get("adresy").and_then(Value::as_i64).unwrap_or(0);
    let mut wyjscie = format!("IndexNow {host}: {adresy} adresów\n");
    for (poziom, etykieta) in [("errors", "ERROR"), ("warnings", "WARNING"), ("info", "INF")] {
        if let Some(Value::Array(lista)) = w.get(poziom) {
            for t in lista {
                if let Some(tekst) = t.as_str() {
                    wyjscie.push_str(&format!("  {etykieta}: {tekst}\n"));
                }
            }
        }
    }
    if let Some(Value::Array(lista)) = w.get("wyslane") {
        for p in lista {
            let status = p.get("status").map(tekst_pythona).unwrap_or_default();
            let ile = p.get("adresy").map(tekst_pythona).unwrap_or_default();
            let opis = p.get("opis").map(tekst_pythona).unwrap_or_default();
            wyjscie.push_str(&format!("  HTTP {status} ({ile} adresów): {opis}\n"));
        }
    }
    wyjscie
}

/// Polecenie `main`: `klucz` tworzy plik klucza, `zglos` zgłasza adresy; kod 1, gdy są błędy.
pub fn main_z<E: From<Blad>>(prog: &str, argv: &[String], op: &mut dyn Operacje<E>) -> Result<WynikMain, E> {
    match parsuj(prog, argv) {
        Parsowanie::Pomoc(tekst) => Ok(WynikMain::Pomoc(tekst)),
        Parsowanie::Blad(tekst) => Ok(WynikMain::Blad(tekst)),
        Parsowanie::Klucz(a) => {
            let (klucz, plik, nowy) = utworz_klucz(&a.katalog)?;
            let mut wynik = Map::new();
            wynik.insert("klucz".to_owned(), Value::String(klucz.clone()));
            wynik.insert("plik".to_owned(), Value::String(as_posix(&plik)));
            wynik.insert("nowy".to_owned(), Value::Bool(nowy));
            let wyjscie = if a.json {
                format!("{}\n", dumps(&Value::Object(wynik), false, false, None))
            } else {
                let plik_tekst = as_posix(&plik);
                let status = if nowy { "utworzony" } else { "już jest" };
                format!("{status}: {plik_tekst} (po wdrożeniu: https://<domena>/{klucz}.txt)\n")
            };
            Ok(WynikMain::Kod { kod: 0, wyjscie })
        }
        Parsowanie::Zglos(a) => {
            let w = zglos(&a, op)?;
            let wyjscie = if a.json {
                format!("{}\n", dumps(&w, false, false, Some(2)))
            } else {
                format_zglos(&w)
            };
            let bledy = w.get("errors").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
            let kod = i32::from(bledy);
            Ok(WynikMain::Kod { kod, wyjscie })
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use std::collections::HashMap;
    use std::time::Instant;

    #[derive(Debug)]
    struct Atrapa {
        pliki: HashMap<String, (i64, Vec<u8>)>,
        wyslane: Vec<(String, String, Vec<String>, String)>,
        wynik_wysylki: Vec<WynikWysylki>,
        blad_pobierania: Option<BladTest>,
        blad_wysylania: Option<BladTest>,
        przerwij_po: Option<usize>,
        wywolania_przerwania: usize,
    }

    impl Atrapa {
        fn nowa() -> Self {
            Self {
                pliki: HashMap::new(),
                wyslane: Vec::new(),
                wynik_wysylki: Vec::new(),
                blad_pobierania: None,
                blad_wysylania: None,
                przerwij_po: None,
                wywolania_przerwania: 0,
            }
        }

        fn plik(mut self, url: &str, status: i64, dane: &[u8]) -> Self {
            self.pliki.insert(url.to_owned(), (status, dane.to_vec()));
            self
        }
    }

    impl Operacje<BladTest> for Atrapa {
        fn pobierz(&mut self, url: &str, limit: Option<usize>) -> Result<(i64, Vec<u8>), BladTest> {
            if let Some(blad) = &self.blad_pobierania {
                return Err(blad.clone());
            }
            let Some((status, dane)) = self.pliki.get(url) else {
                return Ok((404, Vec::new()));
            };
            let dane = match limit {
                Some(limit) => dane[..dane.len().min(limit)].to_vec(),
                None => dane.clone(),
            };
            Ok((*status, dane))
        }

        fn wyslij(
            &mut self,
            host: &str,
            klucz: &str,
            adresy: &[String],
            api: &str,
        ) -> Result<Vec<WynikWysylki>, BladTest> {
            self.wyslane
                .push((host.to_owned(), klucz.to_owned(), adresy.to_vec(), api.to_owned()));
            if let Some(blad) = &self.blad_wysylania {
                return Err(blad.clone());
            }
            Ok(self.wynik_wysylki.clone())
        }

        fn przerwanie(&mut self) -> Result<(), BladTest> {
            self.wywolania_przerwania += 1;
            if self.przerwij_po.is_some_and(|po| self.wywolania_przerwania >= po) {
                return Err(BladTest::Tekst("przerwano".to_owned()));
            }
            Ok(())
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum BladTest {
        Rdzen,
        Tekst(String),
    }

    impl From<Blad> for BladTest {
        fn from(_blad: Blad) -> Self {
            BladTest::Rdzen
        }
    }

    struct Pusta;

    impl Operacje<BladTest> for Pusta {
        fn pobierz(&mut self, _url: &str, _limit: Option<usize>) -> Result<(i64, Vec<u8>), BladTest> {
            Ok((0, Vec::new()))
        }

        fn wyslij(
            &mut self,
            _host: &str,
            _klucz: &str,
            _adresy: &[String],
            _api: &str,
        ) -> Result<Vec<WynikWysylki>, BladTest> {
            Ok(Vec::new())
        }

        fn przerwanie(&mut self) -> Result<(), BladTest> {
            Ok(())
        }
    }

    fn wynik(status: i64, opis: &str) -> WynikWysylki {
        WynikWysylki {
            status,
            opis: opis.to_owned(),
            wartosc: wartosc_wyslanego(1, status, opis),
        }
    }

    fn gzip(dane: &[u8]) -> Vec<u8> {
        use flate2::Compression;
        use flate2::write::GzEncoder;
        use std::io::Write;
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(dane).unwrap();
        enc.finish().unwrap()
    }

    #[test]
    fn klucz_pliku_tworzenie_i_znajdowanie() {
        let t = Katalog::nowy();
        let public = t.sciezka().join("public");
        let (klucz, plik, nowy) = utworz_klucz(&public).unwrap();
        assert!(nowy);
        assert_eq!(klucz.len(), 32);
        assert!(klucz.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert_eq!(plik, public.join(format!("{klucz}.txt")));
        let nl = if cfg!(windows) { "\r\n" } else { "\n" };
        assert_eq!(std::fs::read_to_string(&plik).unwrap(), format!("{klucz}{nl}"));
        std::fs::write(public.join("robots.txt"), "User-agent: *\n").unwrap();
        assert_eq!(utworz_klucz(&public).unwrap(), (klucz.clone(), plik.clone(), false));

        let inne = t.sciezka().join("inne");
        std::fs::create_dir_all(&inne).unwrap();
        std::fs::write(inne.join("0123456789abcdef0123456789abcdef.txt"), "cos innego").unwrap();
        assert_eq!(znajdz_klucz(&inne), None);
        std::fs::write(inne.join("abc.txt"), "abc").unwrap();
        assert_eq!(klucz_z_pliku(&inne.join("abc.txt")), None);
        assert_eq!(klucz_z_pliku(&inne.join("cos.txt")), None);
        std::fs::write(inne.join("zzzzzzzz.txt"), "zzzzzzzz\n").unwrap();
        std::fs::write(inne.join("aaaaaaaa.txt"), "  aaaaaaaa \r\n").unwrap();
        assert_eq!(znajdz_klucz(&inne).as_deref(), Some("aaaaaaaa"));
        assert_eq!(klucz_z_pliku(&inne.join("zzzzzzzz.txt")).as_deref(), Some("zzzzzzzz"));
        assert_eq!(klucz_z_pliku(&inne.join("brak.txt")), None);
        std::fs::create_dir_all(inne.join("bbbbbbbb.txt")).unwrap();
        assert_eq!(klucz_z_pliku(&inne.join("bbbbbbbb.txt")), None);
    }

    #[test]
    fn podglady_i_tylko_host() {
        for host in [
            "localhost",
            "LOCALHOST.",
            "abc.localhost",
            "app.local",
            "abc-def.trycloudflare.com",
            "127.0.0.1",
            "192.0.2.10",
            "[::1]",
            "::ffff:127.0.0.1",
            "fe80::1%eth0",
            "notlocalhost",
        ] {
            assert!(adres_podgladu(host), "{host}");
        }
        for host in ["nova.pl", "www.nova.pl", "example.com"] {
            assert!(!adres_podgladu(host), "{host}");
        }
        let adresy = vec![
            "https://nova.pl/".to_owned(),
            "http://nova.pl/a".to_owned(),
            "https://www.nova.pl/x".to_owned(),
            "ftp://nova.pl/y".to_owned(),
            "/wzgledny".to_owned(),
            "https://[::1".to_owned(),
            ":::".to_owned(),
            "https://nova.pl/b".to_owned(),
        ];
        let (dobre, obce) = tylko_host(&adresy, "nova.pl");
        assert_eq!(dobre, vec!["https://nova.pl/", "http://nova.pl/a", "https://nova.pl/b"]);
        assert_eq!(
            obce,
            vec![
                "https://www.nova.pl/x",
                "ftp://nova.pl/y",
                "/wzgledny",
                "https://[::1",
                ":::"
            ]
        );
    }

    #[test]
    fn lokacje_encje_gzip_i_sitemapy() {
        let (indeks, locs) = lokacje(
            b"<sitemapindex><sitemap><loc>\n https://nova.pl/s.xml?a=1&amp;b=2 \n</loc></sitemap></sitemapindex>",
        );
        assert!(indeks);
        assert_eq!(locs, vec!["https://nova.pl/s.xml?a=1&b=2"]);
        let (indeks, locs) = lokacje(b"<urlset><url><loc>https://nova.pl/</loc></url></urlset>");
        assert!(!indeks);
        assert_eq!(locs, vec!["https://nova.pl/"]);
        assert_eq!(lokacje(b""), (false, Vec::new()));
        assert_eq!(
            html_unescape("a&#38;b&#x26;c&amp;d&notit;&bogus;"),
            "a&b&c&d\u{ac}it;&bogus;"
        );
        assert_eq!(
            html_unescape("&#0;&#x80;&#xD800;&#x110000;"),
            "\u{fffd}\u{20ac}\u{fffd}\u{fffd}"
        );
        assert_eq!(
            html_unescape("&eacute;&szlig;&NotEqualTilde;&CounterClockwiseContourIntegral;&notin;"),
            "éß≂̸∳∉"
        );
        assert_eq!(html_unescape("&#1;&#x7f;&#xFDD0;&#xFFFE;&#13;&#x9f;"), "\rŸ");

        let mapa = b"<urlset><url><loc>https://nova.pl/</loc></url></urlset>";
        let spakowane = gzip(mapa);
        assert_eq!(rozpakuj(&spakowane), mapa);
        assert_eq!(rozpakuj(mapa), mapa);
        assert_eq!(rozpakuj(b"\x1f\x8b"), Vec::<u8>::new());
        let mut urwany = spakowane.clone();
        urwany.truncate(urwany.len() - 4);
        assert_eq!(rozpakuj(&urwany), Vec::<u8>::new());
        assert_eq!(rozpakuj_z_limitem(&spakowane, 10), mapa[..10].to_vec());
        assert_eq!(rozpakuj_z_limitem(&urwany, 10), Vec::<u8>::new());

        let mut atrapa = Atrapa::nowa()
            .plik(
                "https://nova.pl/robots.txt",
                200,
                b"User-agent: *\nSitemap: https://nova.pl/sitemap-index.xml\n",
            )
            .plik(
                "https://nova.pl/sitemap-index.xml",
                200,
                b"<sitemapindex><sitemap><loc>https://nova.pl/sitemap-0.xml</loc></sitemap>\
                  <sitemap><loc>https://nova.pl/blog.xml.gz</loc></sitemap>\
                  <sitemap><loc>https://[::1</loc></sitemap>\
                  <sitemap><loc>https://obca.pl/x.xml</loc></sitemap></sitemapindex>",
            )
            .plik(
                "https://nova.pl/sitemap-0.xml",
                200,
                b"<urlset><url><loc>https://nova.pl/</loc></url>\
                  <url><loc>https://nova.pl/oferta/?a=1&amp;b=2</loc></url></urlset>",
            )
            .plik(
                "https://nova.pl/blog.xml.gz",
                200,
                &gzip(
                    b"<urlset><url><loc>https://nova.pl/blog/</loc></url>\
                        <url><loc>https://nova.pl/</loc></url></urlset>",
                ),
            );
        let (adresy, przeczytane) = adresy_z_sitemap("https://nova.pl", &mut atrapa).unwrap();
        assert_eq!(
            adresy,
            vec![
                "https://nova.pl/",
                "https://nova.pl/oferta/?a=1&b=2",
                "https://nova.pl/blog/"
            ]
        );
        assert_eq!(przeczytane.len(), 3);
        assert!(!przeczytane.iter().any(|m| m.contains("obca.pl")));
    }

    #[test]
    fn zglos_bledy_na_sucho_i_odpowiedzi() {
        let t = Katalog::nowy();
        let public = t.sciezka().join("public");
        let (klucz, _, _) = utworz_klucz(&public).unwrap();
        let mut atrapa = Atrapa::nowa();
        let a = |strona: &str| ArgumentyZglos {
            strona: strona.to_owned(),
            katalog: None,
            klucz: Some(klucz.clone()),
            url: None,
            na_sucho: false,
            json: false,
        };
        assert_eq!(zglos(&a("https://[::1"), &mut atrapa).unwrap_err(), BladTest::Rdzen);
        let w = zglos(&a("http://nova.pl"), &mut atrapa).unwrap();
        assert_eq!(w["errors"][0].as_str(), Some("podaj produkcyjny adres https://domena"));
        let w = zglos(&a("https://localhost:4321"), &mut atrapa).unwrap();
        assert_eq!(
            w["errors"][0].as_str(),
            Some("localhost to podgląd albo adres lokalny: IndexNow tylko dla strony produkcyjnej")
        );
        let mut bez_klucza = a("https://nova.pl");
        bez_klucza.klucz = None;
        bez_klucza.katalog = Some(t.sciezka().join("pusty"));
        let w = zglos(&bez_klucza, &mut atrapa).unwrap();
        assert_eq!(
            w["errors"][0].as_str(),
            Some(
                "brak klucza: `jarvo skrypt indexnow klucz <projekt>/public`, wdrożenie, potem --katalog <projekt>/public"
            )
        );
        bez_klucza.katalog = Some(public.clone());
        let w = zglos(&bez_klucza, &mut atrapa).unwrap();
        assert_eq!(
            w["errors"][0].as_str(),
            Some("brak sitemapy na stronie (robots.txt `Sitemap:`, /sitemap-index.xml, /sitemap.xml)")
        );
        assert!(atrapa.wyslane.is_empty());

        let mapa = b"<urlset><url><loc>https://nova.pl/</loc></url></urlset>";
        let mut atrapa = Atrapa::nowa().plik("https://nova.pl/sitemap.xml", 200, mapa).plik(
            &format!("https://nova.pl/{klucz}.txt"),
            200,
            b"zly klucz",
        );
        let w = zglos(&a("https://nova.pl"), &mut atrapa).unwrap();
        assert!(
            w["errors"][0]
                .as_str()
                .unwrap()
                .contains("nie zwraca klucza (HTTP 200)")
        );
        assert!(atrapa.wyslane.is_empty());

        let mut atrapa = Atrapa::nowa()
            .plik(
                "https://nova.pl/sitemap.xml",
                200,
                b"<urlset><url><loc>https://nova.pl/</loc></url>\
                  <url><loc>https://www.nova.pl/x</loc></url>\
                  <url><loc>https://nova.pl/kontakt/</loc></url></urlset>",
            )
            .plik(
                &format!("https://nova.pl/{klucz}.txt"),
                200,
                format!("{klucz}\n").as_bytes(),
            );
        let mut na_sucho = a("https://nova.pl");
        na_sucho.na_sucho = true;
        let w = zglos(&na_sucho, &mut atrapa).unwrap();
        assert_eq!(w["adresy"].as_i64(), Some(2));
        assert_eq!(
            w["przyklady"],
            serde_json::json!(["https://nova.pl/", "https://nova.pl/kontakt/"])
        );
        assert!(w.get("wyslane").is_none());
        assert_eq!(
            w["warnings"][0].as_str(),
            Some("1 adresów spoza nova.pl pominiętych, np. ['https://www.nova.pl/x']")
        );
        let info_plik = format!("plik klucza: https://nova.pl/{klucz}.txt");
        assert_eq!(w["info"][0].as_str(), Some(info_plik.as_str()));
        assert_eq!(w["info"][1].as_str(), Some("na sucho: nic nie wysłano"));
        let klucze: Vec<&str> = w.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            vec![
                "strona",
                "host",
                "errors",
                "warnings",
                "info",
                "klucz",
                "sitemapy",
                "adresy",
                "przyklady"
            ]
        );
        assert!(atrapa.wyslane.is_empty());

        let mut atrapa = Atrapa::nowa().plik("https://nova.pl/sitemap.xml", 200, mapa).plik(
            &format!("https://nova.pl/{klucz}.txt"),
            200,
            format!("{klucz}\n").as_bytes(),
        );
        atrapa.wynik_wysylki = vec![wynik(403, opis_odpowiedzi(403))];
        let w = zglos(&a("https://nova.pl"), &mut atrapa).unwrap();
        assert_eq!(
            w["errors"],
            serde_json::json!(["IndexNow HTTP 403: klucz nieważny (brak pliku klucza albo inna treść)"])
        );
        assert_eq!(
            atrapa.wyslane,
            vec![(
                "nova.pl".to_owned(),
                klucz.clone(),
                vec!["https://nova.pl/".to_owned()],
                API.to_owned()
            )]
        );
    }

    #[test]
    fn wyslij_cialo_json_i_pusta_lista() {
        let cialo = cialo_zgloszenia(
            "nova.pl",
            "abcdefgh",
            &["https://nova.pl/".to_owned(), "https://nova.pl/żółć".to_owned()],
        );
        let tekst = String::from_utf8(cialo).unwrap();
        assert_eq!(
            tekst,
            r#"{"host": "nova.pl", "key": "abcdefgh", "keyLocation": "https://nova.pl/abcdefgh.txt", "urlList": ["https://nova.pl/", "https://nova.pl/\u017c\u00f3\u0142\u0107"]}"#
        );
        let mut przerwanie = || -> Result<(), BladTest> { Err(BladTest::Tekst("nie wolno".to_owned())) };
        assert_eq!(wyslij("nova.pl", "abcdefgh", &[], API, &mut przerwanie), Ok(Vec::new()));
        assert_eq!(
            wyslij("nova.pl", "abcdefgh", &[], "://zle", &mut przerwanie),
            Ok(Vec::new())
        );
        assert_eq!(opis_odpowiedzi(202), ODPOWIEDZI[1].1);
        assert_eq!(opis_odpowiedzi(999), "nieznana odpowiedź");
    }

    #[test]
    fn proxy_i_bledne_adresy() {
        let ustaw = |pary: &[(&str, &str)], cgi| {
            proxy_z_listy(pary.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())), cgi)
        };
        let u = ustaw(
            &[
                ("HTTP_PROXY", "http://gorny:1"),
                ("http_proxy", "http://maly:2"),
                ("HTTPS_PROXY", "http://https:3"),
                ("ALL_PROXY", "http://all:4"),
                ("NO_PROXY", "localhost, .example.com, 127.0.0.1:8080"),
            ],
            false,
        );
        assert_eq!(
            proxy_dla_adresu("http://x.test/a", &u).as_deref(),
            Some("http://maly:2")
        );
        assert_eq!(
            proxy_dla_adresu("https://x.test/a", &u).as_deref(),
            Some("http://https:3")
        );
        for url in [
            "http://localhost/a",
            "https://sub.example.com/a",
            "http://127.0.0.1:8080/a",
        ] {
            assert!(proxy_dla_adresu(url, &u).is_none(), "{url}");
        }
        assert!(proxy_dla_adresu("http://127.0.0.1:9999/a", &u).is_some());
        let wszystkie = ustaw(&[("ALL_PROXY", "http://all:4")], false);
        assert_eq!(
            proxy_dla_adresu("https://x.test/", &wszystkie).as_deref(),
            Some("http://all:4")
        );
        let cgi = ustaw(&[("HTTP_PROXY", "http://gorny:1")], true);
        assert_eq!(cgi.http, None);
        let gwiazda = ustaw(&[("HTTPS_PROXY", "http://p:1"), ("NO_PROXY", "*")], false);
        assert!(proxy_dla_adresu("https://x.test/", &gwiazda).is_none());
        assert!(proxy_dla_adresu("://zle", &u).is_none());

        assert_eq!(podziel_url("https://[::1").unwrap_err().to_string(), "Invalid IPv6 URL");
        assert_eq!(
            podziel_url("https://[abc]").unwrap_err().to_string(),
            "'abc' does not appear to be an IPv4 or IPv6 address"
        );
        assert_eq!(
            podziel_url("https://[127.0.0.1]").unwrap_err().to_string(),
            "An IPv4 address cannot be in brackets"
        );
        assert_eq!(
            podziel_url("https://[vz.x]").unwrap_err().to_string(),
            "IPvFuture address is invalid"
        );
        assert_eq!(
            sprawdz_request("://zle").unwrap_err().to_string(),
            "unknown url type: '://zle'"
        );
        assert_eq!(
            sprawdz_request("https://[::1").unwrap_err().to_string(),
            "Invalid IPv6 URL"
        );
        assert_eq!(
            sprawdz_request("http://127.0.0.1:abc/").unwrap_err().to_string(),
            "nonnumeric port: 'abc'"
        );
        assert_eq!(
            sprawdz_request("http://127.0.0.1/a b").unwrap_err().to_string(),
            "URL can't contain control characters. '/a b' (found at least ' ')"
        );
        assert_eq!(
            tekst_bledu_io(&io::Error::new(io::ErrorKind::TimedOut, "x")),
            "timed out"
        );
        assert_eq!(
            tekst_bledu_io(&io::Error::new(io::ErrorKind::UnexpectedEof, "x")),
            "Remote end closed connection without response"
        );
        assert_eq!(tekst_bledu_io_tekstu("tcp connect error: timed out"), "timed out");
        assert_eq!(
            tekst_bledu_dns_tekstu("failed to lookup address information: Name or service not known"),
            "[Errno -2] Name or service not known"
        );
        assert_eq!(
            wyslij_http("foo://bar", Vec::new()).unwrap_err(),
            "brak połączenia: <urlopen error unknown url type: foo>"
        );
        assert_eq!(
            wyslij_http("http://", Vec::new()).unwrap_err(),
            "brak połączenia: <urlopen error no host given>"
        );
        let mut przerwanie = || -> Result<(), BladTest> { Ok(()) };
        assert_eq!(
            wyslij(
                "nova.pl",
                "abcdefgh",
                &["https://nova.pl/".to_owned()],
                "://zle",
                &mut przerwanie
            ),
            Err(BladTest::Rdzen)
        );
    }

    #[test]
    fn kod_wyjscia_i_komunikat_braku_polaczenia() {
        let klucz = "abcdefgh";
        let mapa = b"<urlset><url><loc>https://nova.pl/</loc></url></urlset>";
        let argv: Vec<String> = ["zglos", "nova.pl", "--klucz", klucz]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let mut atrapa = Atrapa::nowa().plik("https://nova.pl/sitemap.xml", 200, mapa).plik(
            "https://nova.pl/abcdefgh.txt",
            200,
            format!("{klucz}\n").as_bytes(),
        );
        atrapa.wynik_wysylki = vec![WynikWysylki {
            status: 0,
            opis: "brak połączenia: test".to_owned(),
            wartosc: wartosc_wyslanego(1, 0, "brak połączenia: test"),
        }];
        let wynik_main = main_z::<BladTest>("jarvo skrypt indexnow", &argv, &mut atrapa).unwrap();
        match wynik_main {
            WynikMain::Kod { kod, wyjscie } => {
                assert_eq!(kod, 1);
                assert!(
                    wyjscie.contains("ERROR: IndexNow HTTP 0: brak połączenia: test"),
                    "{wyjscie}"
                );
            }
            inne => panic!("oczekiwano kodu: {inne:?}"),
        }

        let mut atrapa = Atrapa::nowa().plik("https://nova.pl/sitemap.xml", 200, mapa).plik(
            "https://nova.pl/abcdefgh.txt",
            200,
            format!("{klucz}\n").as_bytes(),
        );
        atrapa.wynik_wysylki = vec![wynik(200, opis_odpowiedzi(200))];
        let wynik_main = main_z::<BladTest>("jarvo skrypt indexnow", &argv, &mut atrapa).unwrap();
        assert!(matches!(wynik_main, WynikMain::Kod { kod: 0, .. }));
    }

    #[test]
    fn przerwanie_czekania_i_wyjatki_operacji() {
        let mut przerwanie = || -> Result<(), BladTest> { Err(BladTest::Tekst("stop".to_owned())) };
        let start = Instant::now();
        let wynik = z_przerwaniem(
            || {
                std::thread::sleep(Duration::from_secs(5));
                1
            },
            &mut przerwanie,
        );
        assert_eq!(wynik, Err(BladTest::Tekst("stop".to_owned())));
        assert!(start.elapsed() < Duration::from_secs(4));
        assert_eq!(
            pobierz("https://example.invalid/", 10, &mut przerwanie),
            Err(BladTest::Tekst("stop".to_owned()))
        );
        assert_eq!(
            wyslij(
                "nova.pl",
                "abcdefgh",
                &["https://nova.pl/".to_owned()],
                API,
                &mut przerwanie
            ),
            Err(BladTest::Tekst("stop".to_owned()))
        );

        let t = Katalog::nowy();
        let (klucz, _, _) = utworz_klucz(t.sciezka()).unwrap();
        let a = ArgumentyZglos {
            strona: "https://nova.pl".to_owned(),
            katalog: None,
            klucz: Some(klucz.clone()),
            url: Some(vec!["https://nova.pl/".to_owned()]),
            na_sucho: false,
            json: false,
        };
        let mut atrapa = Atrapa::nowa();
        atrapa.blad_pobierania = Some(BladTest::Tekst("boom".to_owned()));
        assert_eq!(zglos(&a, &mut atrapa), Err(BladTest::Tekst("boom".to_owned())));
        let mut atrapa = Atrapa::nowa();
        atrapa.przerwij_po = Some(1);
        assert_eq!(zglos(&a, &mut atrapa), Err(BladTest::Tekst("przerwano".to_owned())));
        let mut atrapa = Atrapa::nowa().plik(
            &format!("https://nova.pl/{klucz}.txt"),
            200,
            format!("{klucz}\n").as_bytes(),
        );
        atrapa.blad_wysylania = Some(BladTest::Tekst("brak".to_owned()));
        assert_eq!(zglos(&a, &mut atrapa), Err(BladTest::Tekst("brak".to_owned())));
    }

    #[test]
    fn parser_pomoc_bledy_i_main() {
        assert_eq!(
            pomoc_glowna("jarvo skrypt indexnow"),
            "usage: jarvo skrypt indexnow [-h] {klucz,zglos} ...\n\nIndexNow: klucz strony i zgłoszenie adresów z sitemapy po wdrożeniu (tylko\nbiblioteka standardowa).\n\npositional arguments:\n  {klucz,zglos}\n    klucz        plik klucza IndexNow w public/ projektu\n    zglos        zgłoś adresy z sitemapy wdrożonej strony\n\noptions:\n  -h, --help     show this help message and exit\n"
        );
        assert_eq!(
            pomoc_klucz("jarvo skrypt indexnow"),
            "usage: jarvo skrypt indexnow klucz [-h] [--json] katalog\n\npositional arguments:\n  katalog\n\noptions:\n  -h, --help  show this help message and exit\n  --json\n"
        );
        assert_eq!(
            pomoc_zglos("jarvo skrypt indexnow"),
            "usage: jarvo skrypt indexnow zglos [-h] [--katalog KATALOG] [--klucz KLUCZ]\n                                   [--url URL] [--na-sucho] [--json]\n                                   strona\n\npositional arguments:\n  strona\n\noptions:\n  -h, --help         show this help message and exit\n  --katalog KATALOG  public/ albo dist/ z plikiem klucza\n  --klucz KLUCZ\n  --url URL          tylko te adresy (można powtórzyć)\n  --na-sucho\n  --json\n"
        );
        let args = |lista: &[&str]| lista.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            parsuj("jarvo skrypt indexnow", &args(&[])),
            Parsowanie::Blad(
                "usage: jarvo skrypt indexnow [-h] {klucz,zglos} ...\njarvo skrypt indexnow: error: the following arguments are required: cmd\n"
                    .to_owned()
            )
        );
        assert_eq!(
            parsuj("jarvo skrypt indexnow", &args(&["zle"])),
            Parsowanie::Blad(
                "usage: jarvo skrypt indexnow [-h] {klucz,zglos} ...\njarvo skrypt indexnow: error: argument cmd: invalid choice: 'zle' (choose from 'klucz', 'zglos')\n"
                    .to_owned()
            )
        );
        assert_eq!(
            parsuj("jarvo skrypt indexnow", &args(&["zglos"])),
            Parsowanie::Blad(
                "usage: jarvo skrypt indexnow zglos [-h] [--katalog KATALOG] [--klucz KLUCZ]\n                                   [--url URL] [--na-sucho] [--json]\n                                   strona\njarvo skrypt indexnow zglos: error: the following arguments are required: strona\n"
                    .to_owned()
            )
        );
        assert_eq!(
            parsuj("jarvo skrypt indexnow", &args(&["zglos", "x", "--url"])),
            Parsowanie::Blad(
                "usage: jarvo skrypt indexnow zglos [-h] [--katalog KATALOG] [--klucz KLUCZ]\n                                   [--url URL] [--na-sucho] [--json]\n                                   strona\njarvo skrypt indexnow zglos: error: argument --url: expected one argument\n"
                    .to_owned()
            )
        );
        assert_eq!(
            parsuj("jarvo skrypt indexnow", &args(&["zglos", "x", "--zle"])),
            Parsowanie::Blad(
                "usage: jarvo skrypt indexnow [-h] {klucz,zglos} ...\njarvo skrypt indexnow: error: unrecognized arguments: --zle\n"
                    .to_owned()
            )
        );
        assert_eq!(
            parsuj("jarvo skrypt indexnow", &args(&["zglos", "x", "--json=1"])),
            Parsowanie::Blad(
                "usage: jarvo skrypt indexnow zglos [-h] [--katalog KATALOG] [--klucz KLUCZ]\n                                   [--url URL] [--na-sucho] [--json]\n                                   strona\njarvo skrypt indexnow zglos: error: argument --json: ignored explicit argument '1'\n"
                    .to_owned()
            )
        );
        match parsuj(
            "jarvo skrypt indexnow",
            &args(&[
                "zglos",
                "nova.pl",
                "--klucz",
                "abcdefgh",
                "--url",
                "https://nova.pl/a",
                "--url=https://nova.pl/b",
                "--url",
                "-1",
                "--na-sucho",
                "--json",
            ]),
        ) {
            Parsowanie::Zglos(a) => {
                assert_eq!(a.strona, "nova.pl");
                assert_eq!(a.klucz.as_deref(), Some("abcdefgh"));
                assert_eq!(
                    a.url,
                    Some(vec![
                        "https://nova.pl/a".to_owned(),
                        "https://nova.pl/b".to_owned(),
                        "-1".to_owned()
                    ])
                );
                assert!(a.na_sucho && a.json);
            }
            inne => panic!("oczekiwano zglos: {inne:?}"),
        }
        match parsuj("jarvo skrypt indexnow", &args(&["klucz", "--", "-a"])) {
            Parsowanie::Klucz(a) => assert_eq!(a.katalog, PathBuf::from("-a")),
            inne => panic!("oczekiwano klucz: {inne:?}"),
        }

        let t = Katalog::nowy();
        let mut pusta = Pusta;
        let wynik = main_z(
            "jarvo skrypt indexnow",
            &args(&["klucz", t.sciezka().to_str().unwrap(), "--json"]),
            &mut pusta,
        )
        .unwrap();
        match wynik {
            WynikMain::Kod { kod, wyjscie } => {
                assert_eq!(kod, 0);
                let wartosc: Value = jarvo_fundament::json::loads(&wyjscie).unwrap();
                assert_eq!(wartosc["nowy"].as_bool(), Some(true));
                assert_eq!(wartosc["klucz"].as_str().unwrap().len(), 32);
            }
            inne => panic!("oczekiwano kodu: {inne:?}"),
        }
        assert!(matches!(
            main_z("jarvo skrypt indexnow", &args(&["--help"]), &mut pusta).unwrap(),
            WynikMain::Pomoc(_)
        ));
    }
}
