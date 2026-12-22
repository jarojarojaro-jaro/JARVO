//! Wspólne narzędzia Łowcy: grzeczne HTTP (uczciwy User-Agent, pauza na host, pamięć odpowiedzi), kontakty, JSONL.
//!
//! Źródła odpowiadające ochroną antybotową albo odmową traktujemy jak blokadę (kontrakt pkt 16): skrypt zgłasza błąd
//! i nie próbuje innej drogi. Logika bez Pythona; wiązanie w `rust/jarvo-py/src/profiles_lowca_lib.rs`.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, mpsc};
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use jarvo_fundament as fundament;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj, typ_pythona, wartosc_cyfry};
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::rodzic_pathlib;
use jarvo_fundament::skrot;
use jarvo_fundament::system;

/// Uczciwy User-Agent Łowcy.
pub const UA: &str = "Mozilla/5.0 (compatible; jarvo-lowca/1.0; +https://jarvo.pl)";
/// Domyślna pauza między zapytaniami do jednego hosta (zmienna `LOWCA_PAUZA`).
pub const PAUZA_DOMYSLNA: &str = "0.25";
/// Ciężkie odpowiedzi (pełny HTML ogłoszeń): wolniej.
pub const PAUZY_HOSTOW: [(&str, f64); 1] = [("ezamowienia.gov.pl", 4.0)];
/// Oznaki blokady w odpowiedzi HTML.
pub const OZNAKI_BLOKADY: [&str; 5] = [
    "_Incapsula_Resource",
    "cf-chl",
    "Dostęp zablokowany",
    "Access Blocked",
    "Request unsuccessful",
];
/// Kody województw (TERYT) i ich nazwy.
pub const WOJ: [(&str, &str); 16] = [
    ("PL02", "DOLNOŚLĄSKIE"),
    ("PL04", "KUJAWSKO-POMORSKIE"),
    ("PL06", "LUBELSKIE"),
    ("PL08", "LUBUSKIE"),
    ("PL10", "ŁÓDZKIE"),
    ("PL12", "MAŁOPOLSKIE"),
    ("PL14", "MAZOWIECKIE"),
    ("PL16", "OPOLSKIE"),
    ("PL18", "PODKARPACKIE"),
    ("PL20", "PODLASKIE"),
    ("PL22", "POMORSKIE"),
    ("PL24", "ŚLĄSKIE"),
    ("PL26", "ŚWIĘTOKRZYSKIE"),
    ("PL28", "WARMIŃSKO-MAZURSKIE"),
    ("PL30", "WIELKOPOLSKIE"),
    ("PL32", "ZACHODNIOPOMORSKIE"),
];
/// Darmowe skrzynki: adres osobowy (dane osobowe).
pub const DARMOWE: &[&str] = &[
    "gmail.com",
    "wp.pl",
    "o2.pl",
    "onet.pl",
    "onet.eu",
    "interia.pl",
    "interia.eu",
    "op.pl",
    "icloud.com",
    "yahoo.com",
    "outlook.com",
    "hotmail.com",
    "live.com",
    "gazeta.pl",
    "tlen.pl",
    "vp.pl",
    "poczta.fm",
    "proton.me",
    "protonmail.com",
    "me.com",
    "aol.com",
    "yandex.com",
    "mail.com",
    "go2.pl",
    "autograf.pl",
    "buziaczek.pl",
];
/// Ogólne skrzynki firmowe.
pub const OGOLNE: &[&str] = &[
    "biuro",
    "kontakt",
    "contact",
    "info",
    "office",
    "hello",
    "hej",
    "czesc",
    "sekretariat",
    "recepcja",
    "firma",
    "mail",
    "poczta",
    "admin",
    "sklep",
    "shop",
    "zamowienia",
    "obsluga",
    "bok",
    "support",
    "pomoc",
    "help",
];
/// Skrzynki funkcyjne (rolowe).
pub const ROLOWE: &[&str] = &[
    "sprzedaz",
    "sales",
    "handel",
    "marketing",
    "hr",
    "rekrutacja",
    "kariera",
    "praca",
    "jobs",
    "careers",
    "ksiegowosc",
    "faktury",
    "biznes",
    "b2b",
    "oferty",
    "zakupy",
    "press",
    "media",
    "pr",
    "partner",
    "partners",
    "wspolpraca",
    "it",
    "dev",
    "ceo",
    "zarzad",
    "board",
    "prezes",
    "dyrektor",
    "kadry",
    "rodo",
    "iod",
    "dpo",
];
/// Części adresów, których nie traktujemy jak kontakt (zasoby, podglądy).
pub const BEZ_SENSU: &[&str] = &[
    "example.", "domain.", "email.", "sentry", "wixpress", "@2x", ".png", ".jpg", ".webp", ".svg", ".gif",
];
/// Formy prawne i ich skróty (kolejność ma znaczenie).
pub const FORMY: [(&str, &str); 7] = [
    ("SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ", "sp. z o.o."),
    ("PROSTA SPÓŁKA AKCYJNA", "P.S.A."),
    ("SPÓŁKA KOMANDYTOWO-AKCYJNA", "S.K.A."),
    ("SPÓŁKA AKCYJNA", "S.A."),
    ("SPÓŁKA KOMANDYTOWA", "sp.k."),
    ("SPÓŁKA JAWNA", "sp.j."),
    ("SPÓŁKA PARTNERSKA", "sp.p."),
];

/// Wzór adresu e-mail (ten sam co `EMAIL_RE` w Pythonie).
pub const WZOR_EMAIL: &str =
    r"(?<![\w.+-])([a-z0-9][a-z0-9._%+-]{0,63})@([a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,24})(?![\w-])";
/// Wzór telefonu (ten sam co `PHONE_RE` w Pythonie).
pub const WZOR_TELEFON: &str = r"(?<![\d+])(?:\+?48[\s.-]?)?(?:\(?\d{2}\)?[\s.-]?\d{3}[\s.-]?\d{2}[\s.-]?\d{2}|\d{3}[\s.-]?\d{3}[\s.-]?\d{3})(?!\d)";
/// Wzór zasłony `[at]` (ten sam co w `ZASLONY` w Pythonie).
pub const WZOR_ZASLONA_AT: &str = r"\s*[\[\(\{<]\s*(?:at|małpa|malpa)\s*[\]\)\}>]\s*";
/// Wzór zasłony `[dot]` (ten sam co w `ZASLONY` w Pythonie).
pub const WZOR_ZASLONA_DOT: &str = r"\s*[\[\(\{<]\s*(?:dot|kropka)\s*[\]\)\}>]\s*";

static ZASLONA_AT_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_ZASLONA_AT)
        .case_insensitive(true)
        .build()
        .expect("poprawny wzór zasłony at")
});
static ZASLONA_DOT_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_ZASLONA_DOT)
        .case_insensitive(true)
        .build()
        .expect("poprawny wzór zasłony dot")
});
static FORMY_RE: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    FORMY
        .iter()
        .map(|(pelna, skrot)| {
            let wzor = RegexBuilder::new(&regex::escape(pelna))
                .case_insensitive(true)
                .build()
                .expect("poprawny wzór formy prawnej");
            (wzor, *skrot)
        })
        .collect()
});

static POCZATEK: LazyLock<Instant> = LazyLock::new(Instant::now);
static OSTATNIE: LazyLock<Mutex<HashMap<String, f64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Pole licznika, które `http` zwiększa w chwili zdarzenia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoleLicznika {
    Zapytania,
    ZPamieci,
    Bledy,
}

/// Funkcja dekodująca bajty odpowiedzi w kodowaniu `charset` (z zastępowaniem błędnych znaków).
pub type Dekoder<'a, E> = &'a mut dyn FnMut(&[u8], &str) -> Result<String, E>;

/// Parametry pojedynczego zapytania HTTP (`http` i `json_z`).
#[derive(Debug)]
pub struct ParametryHttp<'a> {
    pub metoda: &'a str,
    pub dane: Option<&'a Value>,
    pub pamiec_h: f64,
    pub naglowki: &'a [(String, String)],
    pub timeout: f64,
    pub max_mb: i64,
    pub pauza: Option<f64>,
    pub pauza_s: f64,
}

/// Pamięć odpowiedzi HTTP: `LOWCA_CACHE`, natywnie w danych Jarva (`JARVO_DATA_DIR/cache/lowca`), inaczej
/// `Path.home() / ".cache" / "jarvo-lowca"`.
pub fn pamiec(otoczenie: &impl Otoczenie) -> Result<PathBuf, Blad> {
    if let Some(pamiec) = otoczenie.zmienna("LOWCA_CACHE") {
        return Ok(system::pathlib(pamiec.as_os_str()));
    }
    if let Some(dane) = otoczenie.zmienna("JARVO_DATA_DIR") {
        let sciezka = PathBuf::from(dane).join("cache").join("lowca");
        return Ok(system::pathlib(sciezka.as_os_str()));
    }
    let sciezka = system::dom()?.join(".cache").join("jarvo-lowca");
    Ok(system::pathlib(sciezka.as_os_str()))
}

/// `PAUZA_S`: `float(os.environ.get("LOWCA_PAUZA", "0.25"))`.
pub fn pauza_s(otoczenie: &impl Otoczenie) -> Result<f64, Blad> {
    let surowa = otoczenie
        .surowa("LOWCA_PAUZA")
        .unwrap_or_else(|| OsString::from(PAUZA_DOMYSLNA));
    let tekst = surowa.to_string_lossy().into_owned();
    parsuj::<f64>(&tekst).ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("could not convert string to float: {}", system::repr_napisu(&tekst)),
        )
    })
}

/// Ścieżka pliku pamięci odpowiedzi: `CACHE / "http" / h[:2] / f"{h}.json"`.
pub fn klucz(cache: &Path, metoda: &str, url: &str, dane: Option<&[u8]>) -> PathBuf {
    let mut skrotnik = Sha256::new();
    skrotnik.update(format!("{metoda} {url}").as_bytes());
    skrotnik.update(dane.unwrap_or(b""));
    let suma = skrotnik.finalize();
    let hex = skrot::hex(&suma);
    let krotki = &hex[..32];
    let sciezka = cache.join("http").join(&krotki[..2]).join(format!("{krotki}.json"));
    system::pathlib(sciezka.as_os_str())
}

fn poprawny_schemat(s: &str) -> bool {
    let mut znaki = s.chars();
    match znaki.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    znaki.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn czysty_url(url: &str) -> String {
    let bez: String = url.chars().filter(|c| !matches!(c, '\t' | '\r' | '\n')).collect();
    bez.trim_matches(|c: char| (c as u32) <= 0x20).to_owned()
}

/// `urllib.parse.urlsplit(url).netloc`.
fn netloc_z_url(url: &str) -> String {
    let url = czysty_url(url);
    let reszta = match url.find(':') {
        Some(i) if poprawny_schemat(&url[..i]) => &url[i + 1..],
        _ => url.as_str(),
    };
    if let Some(po) = reszta.strip_prefix("//") {
        let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
        po[..koniec].to_owned()
    } else {
        String::new()
    }
}

fn hostname_z_netloc(netloc: &str) -> String {
    let hostinfo = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let host = if let Some(reszta) = hostinfo.strip_prefix('[') {
        reszta.split_once(']').map_or(reszta, |(h, _)| h)
    } else {
        hostinfo.split(':').next().unwrap_or("")
    };
    host.to_lowercase()
}

/// `urllib.parse.urlsplit(...).hostname` (małymi literami).
fn hostname_z_url(url: &str) -> String {
    hostname_z_netloc(&netloc_z_url(url))
}

fn pauza_dla_hosta(host: &str, pauza: Option<f64>, pauza_s: f64) -> f64 {
    match pauza {
        Some(p) => p,
        None => PAUZY_HOSTOW
            .iter()
            .find(|(h, _)| *h == host)
            .map_or(pauza_s, |(_, p)| *p),
    }
}

fn czekaj_hosta(
    host: &str,
    pauza: Option<f64>,
    pauza_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    let odstep = pauza_dla_hosta(host, pauza, pauza_s);
    let teraz = POCZATEK.elapsed().as_secs_f64();
    let start = {
        let mut mapa = OSTATNIE.lock().unwrap_or_else(|e| e.into_inner());
        let poprzednie = mapa.get(host).copied().unwrap_or(0.0);
        let start = teraz.max(poprzednie + odstep);
        mapa.insert(host.to_owned(), start);
        start
    };
    if start > teraz {
        fundament::sen_z_przerwaniem(start - teraz, przerwanie)?;
    }
    Ok(())
}

fn kapitalizuj(s: &str) -> String {
    let mut znaki = s.chars();
    match znaki.next() {
        Some(c) => {
            let mut wynik: String = c.to_uppercase().collect();
            wynik.push_str(&znaki.as_str().to_lowercase());
            wynik
        }
        None => String::new(),
    }
}

fn dodaj_naglowek(wynik: &mut Vec<(String, String)>, klucz: &str, wartosc: &str) {
    let klucz = kapitalizuj(klucz);
    if let Some((_, stara)) = wynik.iter_mut().find(|(k, _)| *k == klucz) {
        *stara = wartosc.to_owned();
    } else {
        wynik.push((klucz, wartosc.to_owned()));
    }
}

fn zloz_naglowki(naglowki: &[(String, String)], z_cialem: bool) -> Vec<(String, String)> {
    let mut wynik = Vec::new();
    dodaj_naglowek(&mut wynik, "User-Agent", UA);
    dodaj_naglowek(&mut wynik, "Accept", "application/json, text/html;q=0.9, */*;q=0.5");
    for (klucz, wartosc) in naglowki {
        dodaj_naglowek(&mut wynik, klucz, wartosc);
    }
    if z_cialem {
        dodaj_naglowek(&mut wynik, "Content-Type", "application/json");
    }
    wynik
}

fn charset_z_naglowka(header: &str) -> Option<String> {
    for czesc in header.split(';').skip(1) {
        let Some((klucz, wartosc)) = czesc.split_once('=') else {
            continue;
        };
        if klucz.trim().eq_ignore_ascii_case("charset") {
            let wartosc = wartosc.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            if !wartosc.is_empty() {
                return Some(wartosc.to_ascii_lowercase());
            }
        }
    }
    None
}

fn czas_unix(t: SystemTime) -> f64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn pierwsze_znaki(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

fn podejrzany_poczatek(tresc: &str) -> bool {
    match tresc.chars().next() {
        None => true,
        Some(c) => system::py_isspace(c) || c == '<',
    }
}

/// Ustawienia pośrednika z otoczenia, jak `urllib.request.getproxies_environment`.
/// Lokalna kopia zachowania `fundament::siec` (jego pomocniki są prywatne, a moduł poza zakresem).
#[derive(Debug, Default)]
struct UstawieniaProxy {
    http: Option<String>,
    https: Option<String>,
    all: Option<String>,
    no: Option<String>,
}

fn proxy_z_listy(zmienne: impl Iterator<Item = (String, String)>, cgi: bool) -> UstawieniaProxy {
    let mut wpisy: Vec<(String, String, bool)> = Vec::new();
    for (nazwa, wartosc) in zmienne {
        let dolna = nazwa.to_ascii_lowercase();
        if dolna.len() > 5 && dolna.ends_with("_proxy") {
            let klucz = dolna[..dolna.len() - 6].to_owned();
            let mala = nazwa.ends_with("_proxy");
            wpisy.push((wartosc, klucz, mala));
        }
    }
    let mut mapa: HashMap<String, String> = HashMap::new();
    for (wartosc, klucz, _) in &wpisy {
        if !wartosc.is_empty() {
            mapa.insert(klucz.clone(), wartosc.clone());
        }
    }
    // CVE-2016-1000110: w CGI (REQUEST_METHOD) HTTP_PROXY może pochodzić z nagłówka Proxy klienta.
    if cgi {
        mapa.remove("http");
    }
    for (wartosc, klucz, mala) in &wpisy {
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

fn host_z_adresu(url: &str) -> Option<&str> {
    let (_, reszta) = url.split_once("://")?;
    let koniec = reszta.find(['/', '?', '#']).unwrap_or(reszta.len());
    let authority = &reszta[..koniec];
    let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    (!hostport.is_empty()).then_some(hostport)
}

/// `host:port` jak `urllib.request._splitport`: port tylko z cyfr, inaczej całość to host.
fn host_bez_portu(host: &str) -> &str {
    if let Some((przed, po)) = host.rsplit_once(':')
        && !po.is_empty()
        && po.bytes().all(|b| b.is_ascii_digit())
    {
        return przed;
    }
    host
}

fn proxy_bypass(host: &str, no_proxy: Option<&str>) -> bool {
    let Some(no_proxy) = no_proxy else {
        return false;
    };
    if no_proxy == "*" {
        return true;
    }
    let host = host.to_lowercase();
    let hostonly = host_bez_portu(&host);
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
    if let Some(host) = host_z_adresu(url)
        && proxy_bypass(host, ustawienia.no.as_deref())
    {
        return None;
    }
    let scheme = url.split_once(':').map_or("", |(s, _)| s).to_ascii_lowercase();
    let wlasny = match scheme.as_str() {
        "https" => ustawienia.https.as_ref(),
        "http" => ustawienia.http.as_ref(),
        _ => None,
    };
    wlasny.or(ustawienia.all.as_ref()).cloned()
}

fn opis_os_jak_python(e: &io::Error) -> String {
    if let Some(kod) = e.raw_os_error() {
        let opis = system::opis_bledu(kod);
        if cfg!(windows) {
            format!("[WinError {kod}] {opis}")
        } else {
            format!("[Errno {kod}] {opis}")
        }
    } else {
        e.to_string()
    }
}

fn szukaj_io<'a>(blad: &'a (dyn std::error::Error + 'static)) -> Option<&'a io::Error> {
    if let Some(io) = blad.downcast_ref::<io::Error>() {
        return Some(io);
    }
    let mut zrodlo = std::error::Error::source(blad);
    while let Some(s) = zrodlo {
        if let Some(io) = s.downcast_ref::<io::Error>() {
            return Some(io);
        }
        zrodlo = std::error::Error::source(s);
    }
    None
}

fn domyslny_kod_odmowy() -> i32 {
    #[cfg(unix)]
    {
        libc::ECONNREFUSED
    }
    #[cfg(windows)]
    {
        10061
    }
    #[cfg(not(any(unix, windows)))]
    {
        111
    }
}

fn os_error_z_tekstu(tekst: &str) -> Option<i32> {
    let start = tekst.find("os error ")? + "os error ".len();
    let reszta = &tekst[start..];
    let koniec = reszta.find(|c: char| !c.is_ascii_digit()).unwrap_or(reszta.len());
    if koniec == 0 {
        return None;
    }
    reszta[..koniec].parse().ok()
}

fn komunikat_io(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "timed out".to_owned(),
        _ => opis_os_jak_python(e),
    }
}

fn komunikat_transportu(t: &ureq::Transport) -> String {
    let zrodlo = szukaj_io(t);
    let rodzaj_io = zrodlo.map(io::Error::kind);
    let pelny = t.to_string();
    let diagnostyka = format!("{:?} {} {}", t.kind(), t.message().unwrap_or(""), pelny).to_lowercase();
    let odmowa = rodzaj_io == Some(io::ErrorKind::ConnectionRefused)
        || diagnostyka.contains("connection refused")
        || diagnostyka.contains("refused");
    if odmowa {
        let opis = zrodlo
            .filter(|e| e.raw_os_error().is_some())
            .map(opis_os_jak_python)
            .or_else(|| {
                let kod = os_error_z_tekstu(&pelny)?;
                Some(opis_os_jak_python(&io::Error::from_raw_os_error(kod)))
            })
            .unwrap_or_else(|| opis_os_jak_python(&io::Error::from_raw_os_error(domyslny_kod_odmowy())));
        return format!("<urlopen error {opis}>");
    }
    let limit = rodzaj_io == Some(io::ErrorKind::TimedOut)
        || rodzaj_io == Some(io::ErrorKind::WouldBlock)
        || diagnostyka.contains("timed out")
        || diagnostyka.contains("timeout");
    if limit {
        if format!("{:?}", t.kind()).contains("ConnectionFailed") {
            return "<urlopen error timed out>".to_owned();
        }
        return "timed out".to_owned();
    }
    if let Some(e) = zrodlo {
        return format!("<urlopen error {}>", opis_os_jak_python(e));
    }
    if let Some(kod) = os_error_z_tekstu(&pelny) {
        return format!(
            "<urlopen error {}>",
            opis_os_jak_python(&io::Error::from_raw_os_error(kod))
        );
    }
    if let Some(wiadomosc) = t.message().filter(|w| !w.is_empty()) {
        format!("<urlopen error {wiadomosc}>")
    } else {
        "<urlopen error>".to_owned()
    }
}

struct Zadanie {
    url: String,
    metoda: String,
    body: Option<Vec<u8>>,
    naglowki: Vec<(String, String)>,
    timeout: f64,
    max_mb: i64,
}

enum WynikHttp {
    Odpowiedz {
        kod: u16,
        surowe: Vec<u8>,
        charset: Option<String>,
    },
    HttpBlad {
        kod: u16,
        surowe: Vec<u8>,
    },
    ZaDuza,
    BladSieci(String),
}

fn wyslij(z: Zadanie) -> WynikHttp {
    let mut budowniczy = ureq::AgentBuilder::new().redirects(10);
    let czas = fundament::limit_czasu(z.timeout);
    if !czas.is_zero() {
        budowniczy = budowniczy.timeout_connect(czas).timeout_read(czas).timeout_write(czas);
    }
    let ustawienia = proxy_z_otoczenia();
    if let Some(adres_proxy) = proxy_dla_adresu(&z.url, &ustawienia)
        && let Ok(proxy) = ureq::Proxy::new(&adres_proxy)
    {
        budowniczy = budowniczy.proxy(proxy);
    }
    let agent = budowniczy.build();
    let mut req = agent.request(&z.metoda, &z.url);
    for (klucz, wartosc) in &z.naglowki {
        req = req.set(klucz, wartosc);
    }
    let wynik = match &z.body {
        Some(bajty) => req.send_bytes(bajty),
        None => req.call(),
    };
    let limit = z.max_mb.saturating_mul(1_000_000);
    match wynik {
        Ok(odp) => {
            let kod = odp.status();
            let charset = odp.header("Content-Type").and_then(charset_z_naglowka);
            let do_przeczytania = if limit >= 0 {
                u64::try_from(limit.saturating_add(1)).unwrap_or(u64::MAX)
            } else {
                u64::MAX
            };
            let mut surowe = Vec::new();
            let mut czytnik = odp.into_reader().take(do_przeczytania);
            match czytnik.read_to_end(&mut surowe) {
                Ok(_) if surowe.len() as i64 > limit => WynikHttp::ZaDuza,
                Ok(_) => WynikHttp::Odpowiedz { kod, surowe, charset },
                Err(e) => WynikHttp::BladSieci(komunikat_io(&e)),
            }
        }
        Err(ureq::Error::Status(kod, odp)) => {
            let mut surowe = Vec::new();
            let mut czytnik = odp.into_reader().take(200_000);
            match czytnik.read_to_end(&mut surowe) {
                Ok(_) => WynikHttp::HttpBlad { kod, surowe },
                Err(e) => WynikHttp::BladSieci(komunikat_io(&e)),
            }
        }
        Err(ureq::Error::Transport(t)) => WynikHttp::BladSieci(komunikat_transportu(&t)),
    }
}

fn wyslij_z_przerwaniem(zadanie: Zadanie, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<WynikHttp, Blad> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(wyslij(zadanie));
    });
    loop {
        fundament::sprawdz_przerwanie(przerwanie)?;
        match rx.recv_timeout(fundament::KROK_PRZERWANIA) {
            Ok(wynik) => return Ok(wynik),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Ok(WynikHttp::BladSieci("połączenie przerwane".to_owned()));
            }
        }
    }
}

fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let poczatek_wiersza: usize = tekst
        .split_inclusive('\n')
        .take(wiersz.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        .min(tekst.len());
    let mut bajt = (poczatek_wiersza + kolumna.saturating_sub(1)).min(tekst.len());
    while !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    tekst[..bajt].chars().count()
}

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        });
    }
    jarvo_fundament::json::loads(tekst).map_err(|e| {
        let pelny = e.to_string();
        let komunikat = pelny
            .strip_suffix(&format!(" at line {} column {}", e.line(), e.column()))
            .unwrap_or(&pelny);
        Blad::Json {
            komunikat: komunikat.to_owned(),
            pozycja: pozycja_bledu(tekst, e.line(), e.column()),
            dokument: tekst.to_owned(),
        }
    })
}

fn z_cache(v: &Value) -> Result<(i64, String), Blad> {
    let mapa = match v {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("{} indices must be integers or slices, not str", typ_pythona(inne)),
            ));
        }
    };
    let kod = mapa
        .get("kod")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "kod"))?;
    let kod = match kod {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(0),
        _ => return Err(Blad::komunikat(Rodzaj::ZlyTyp, "kod: oczekiwano liczby")),
    };
    let tresc = mapa
        .get("tresc")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "tresc"))?;
    match tresc {
        Value::String(s) => Ok((kod, s.clone())),
        _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "tresc: oczekiwano napisu")),
    }
}

/// `http`: `(kod, treść)` z pamięcią odpowiedzi na dysku przez `pamiec_h` godzin (`0` = bez pamięci).
pub fn http<E: From<Blad>>(
    url: &str,
    parametry: &ParametryHttp<'_>,
    cache: &Path,
    licznik: &mut dyn FnMut(PoleLicznika) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    dekoduj: Dekoder<'_, E>,
) -> Result<(i64, String), E> {
    let body = parametry.dane.map(|v| dumps(v, true, false, None).into_bytes());
    let plik = klucz(cache, parametry.metoda, url, body.as_deref());
    if parametry.pamiec_h != 0.0
        && let Ok(meta) = fs::metadata(&plik)
        && meta.is_file()
        && let Ok(modified) = meta.modified()
    {
        let teraz = czas_unix(SystemTime::now());
        let mtime = czas_unix(modified);
        if teraz - mtime < parametry.pamiec_h * 3600.0 {
            licznik(PoleLicznika::ZPamieci)?;
            let tekst = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10).map_err(E::from)?;
            let z = parsuj_json(&tekst).map_err(E::from)?;
            let (kod, tresc) = z_cache(&z).map_err(E::from)?;
            return Ok((kod, tresc));
        }
    }
    let host = netloc_z_url(url);
    czekaj_hosta(&host, parametry.pauza, parametry.pauza_s, przerwanie).map_err(E::from)?;
    let naglowki = zloz_naglowki(parametry.naglowki, body.is_some());
    licznik(PoleLicznika::Zapytania)?;
    let zadanie = Zadanie {
        url: url.to_owned(),
        metoda: parametry.metoda.to_owned(),
        body,
        naglowki,
        timeout: parametry.timeout,
        max_mb: parametry.max_mb,
    };
    let wynik = wyslij_z_przerwaniem(zadanie, przerwanie).map_err(E::from)?;
    let (kod, tresc) = match wynik {
        WynikHttp::ZaDuza => {
            licznik(PoleLicznika::Bledy)?;
            let wewn = format!("{url}: odpowiedź większa niż {} MB (zawęź zapytanie)", parametry.max_mb);
            return Err(E::from(Blad::komunikat(Rodzaj::Polaczenie, format!("{url}: {wewn}"))));
        }
        WynikHttp::BladSieci(komunikat) => {
            licznik(PoleLicznika::Bledy)?;
            return Err(E::from(Blad::komunikat(
                Rodzaj::Polaczenie,
                format!("{url}: {komunikat}"),
            )));
        }
        WynikHttp::HttpBlad { kod, surowe } => {
            let tresc = dekoduj(&surowe, "utf-8")?;
            (i64::from(kod), tresc)
        }
        WynikHttp::Odpowiedz { kod, surowe, charset } => {
            let tresc = dekoduj(&surowe, charset.as_deref().unwrap_or("utf-8"))?;
            (i64::from(kod), tresc)
        }
    };
    let poczatek = pierwsze_znaki(&tresc, 4000);
    if kod == 403
        || kod == 429
        || (podejrzany_poczatek(&tresc) && OZNAKI_BLOKADY.iter().any(|oznaka| poczatek.contains(oznaka)))
    {
        licznik(PoleLicznika::Bledy)?;
        return Err(E::from(Blad::komunikat(
            Rodzaj::LowcaBlokada,
            format!("{host} odmówił ({kod}); nie obchodzimy ochrony, zgłoś blokadę"),
        )));
    }
    if parametry.pamiec_h != 0.0 && (kod == 200 || kod == 404) {
        let mut mapa = Map::new();
        mapa.insert("kod".to_owned(), Value::Number(kod.into()));
        mapa.insert("tresc".to_owned(), Value::String(tresc.clone()));
        let tekst = dumps(&Value::Object(mapa), false, false, None);
        przenosne::zapisz_tekst(&plik, &tekst, None).map_err(E::from)?;
    }
    Ok((kod, tresc))
}

/// `json_z`: JSON odpowiedzi 200 albo `None`; niepoprawny JSON usuwa wpis pamięci i rzuca `ConnectionError`.
pub fn json_z<E: From<Blad>>(
    url: &str,
    parametry: &ParametryHttp<'_>,
    cache: &Path,
    licznik: &mut dyn FnMut(PoleLicznika) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    dekoduj: Dekoder<'_, E>,
) -> Result<Option<Value>, E> {
    let (kod, tresc) = http(url, parametry, cache, licznik, przerwanie, dekoduj)?;
    if kod != 200 {
        return Ok(None);
    }
    match parsuj_json(&tresc) {
        Ok(wartosc) => Ok(Some(wartosc)),
        Err(blad) => {
            let plik = klucz(cache, parametry.metoda, url, None);
            match przenosne::usun_plik(&plik) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(E::from(Blad::systemu(e, &plik))),
            }
            Err(E::from(Blad::komunikat(
                Rodzaj::Polaczenie,
                format!("{url}: niepoprawny JSON ({blad})"),
            )))
        }
    }
}

/// `odslon`: „biuro [at] firma [dot] pl” → „biuro@firma.pl” (adres opublikowany, tylko zapisany inaczej).
pub fn odslon(tekst: &str) -> String {
    let pierwszy = ZASLONA_AT_RE.replace_all(tekst, "@");
    ZASLONA_DOT_RE.replace_all(&pierwszy, ".").into_owned()
}

fn jest_slowo(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn jest_lokalny(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-')
}

fn jest_domena_znak(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-'
}

/// `typ_emaila`: ogolny (`biuro@`), rolowy (`sprzedaz@`), osobowy (imię i nazwisko albo skrzynka darmowa).
pub fn typ_emaila(email: &str) -> String {
    let mala = email.to_lowercase();
    let (lokal, domena) = mala.split_once('@').unwrap_or((mala.as_str(), ""));
    if DARMOWE.contains(&domena) {
        return "osobowy".to_owned();
    }
    let mut koniec = lokal.len();
    for (i, c) in lokal.char_indices().rev() {
        if wartosc_cyfry(c).is_some() || matches!(c, '.' | '_' | '-') {
            koniec = i;
        } else {
            break;
        }
    }
    let baza = &lokal[..koniec];
    if OGOLNE.contains(&baza) {
        return "ogolny".to_owned();
    }
    if ROLOWE.contains(&baza)
        || ROLOWE.iter().any(|r| {
            baza.strip_prefix(*r)
                .is_some_and(|reszta| reszta.starts_with('.') || reszta.starts_with('-'))
        })
    {
        return "rolowy".to_owned();
    }
    "osobowy".to_owned()
}

/// `emaile`: adresy e-mail z tekstu (z odsłonięciem `[at]`/`[dot]`, bez zasobów i duplikatów).
pub fn emaile(tekst: &str) -> Vec<String> {
    let tekst = odslon(tekst);
    let znaki: Vec<char> = tekst.chars().collect();
    let mut wynik: Vec<String> = Vec::new();
    let mut i = 0;
    while i < znaki.len() {
        if !znaki[i].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        if i > 0 {
            let poprzedni = znaki[i - 1];
            if jest_slowo(poprzedni) || matches!(poprzedni, '.' | '+' | '-') {
                i += 1;
                continue;
            }
        }
        let mut j = i + 1;
        let mut liczba = 1;
        while j < znaki.len() && liczba < 64 && jest_lokalny(znaki[j]) {
            j += 1;
            liczba += 1;
        }
        if j < znaki.len() && jest_lokalny(znaki[j]) {
            i += 1;
            continue;
        }
        if j >= znaki.len() || znaki[j] != '@' {
            i += 1;
            continue;
        }
        let at = j;
        let mut k = at + 1;
        if k >= znaki.len() || !jest_domena_znak(znaki[k]) {
            i += 1;
            continue;
        }
        let mut komponenty: Vec<(usize, usize)> = Vec::new();
        loop {
            let start = k;
            while k < znaki.len() && jest_domena_znak(znaki[k]) {
                k += 1;
            }
            komponenty.push((start, k));
            if k < znaki.len() && znaki[k] == '.' && k + 1 < znaki.len() && jest_domena_znak(znaki[k + 1]) {
                k += 1;
                continue;
            }
            break;
        }
        let mut koniec = None;
        if komponenty.len() >= 2 {
            for &(start, stop) in komponenty[1..].iter().rev() {
                let dlugosc = stop - start;
                if !(2..=24).contains(&dlugosc) {
                    continue;
                }
                if !znaki[start..stop].iter().all(|c| c.is_ascii_alphabetic()) {
                    continue;
                }
                if stop < znaki.len() {
                    let nastepny = znaki[stop];
                    if jest_slowo(nastepny) || nastepny == '-' {
                        continue;
                    }
                }
                koniec = Some(stop);
                break;
            }
        }
        if let Some(stop) = koniec {
            let lokal: String = znaki[i..at].iter().collect();
            let domena: String = znaki[at + 1..stop].iter().collect();
            let email = format!("{lokal}@{domena}").to_lowercase().trim_matches('.').to_owned();
            if !BEZ_SENSU.iter().any(|b| email.contains(b)) && !wynik.contains(&email) {
                wynik.push(email);
            }
            i = stop;
        } else {
            i += 1;
        }
    }
    wynik
}

fn cyfra(c: char) -> bool {
    wartosc_cyfry(c).is_some()
}

fn jest_separator(c: char) -> bool {
    system::py_isspace(c) || c == '.' || c == '-'
}

fn czytaj_cyfry(znaki: &[char], mut i: usize, ile: usize) -> Option<usize> {
    for _ in 0..ile {
        let c = *znaki.get(i)?;
        if !cyfra(c) {
            return None;
        }
        i += 1;
    }
    Some(i)
}

fn dopasuj_telefon_a(znaki: &[char], mut i: usize) -> Option<usize> {
    if znaki.get(i) == Some(&'(') {
        i += 1;
    }
    i = czytaj_cyfry(znaki, i, 2)?;
    if znaki.get(i) == Some(&')') {
        i += 1;
    }
    if znaki.get(i).is_some_and(|c| jest_separator(*c)) {
        i += 1;
    }
    i = czytaj_cyfry(znaki, i, 3)?;
    if znaki.get(i).is_some_and(|c| jest_separator(*c)) {
        i += 1;
    }
    i = czytaj_cyfry(znaki, i, 2)?;
    if znaki.get(i).is_some_and(|c| jest_separator(*c)) {
        i += 1;
    }
    czytaj_cyfry(znaki, i, 2)
}

fn dopasuj_telefon_b(znaki: &[char], mut i: usize) -> Option<usize> {
    i = czytaj_cyfry(znaki, i, 3)?;
    if znaki.get(i).is_some_and(|c| jest_separator(*c)) {
        i += 1;
    }
    i = czytaj_cyfry(znaki, i, 3)?;
    if znaki.get(i).is_some_and(|c| jest_separator(*c)) {
        i += 1;
    }
    czytaj_cyfry(znaki, i, 3)
}

fn dopasuj_9_cyfr(znaki: &[char], start: usize) -> Option<usize> {
    dopasuj_telefon_a(znaki, start).or_else(|| dopasuj_telefon_b(znaki, start))
}

fn dopasuj_telefon(znaki: &[char], i: usize) -> Option<usize> {
    let sprawdz = |k: usize| {
        if znaki.get(k).is_some_and(|c| cyfra(*c)) {
            None
        } else {
            Some(k)
        }
    };
    if znaki.get(i) == Some(&'+') && znaki.get(i + 1) == Some(&'4') && znaki.get(i + 2) == Some(&'8') {
        let mut j = i + 3;
        if znaki.get(j).is_some_and(|c| jest_separator(*c)) {
            j += 1;
        }
        if let Some(k) = dopasuj_9_cyfr(znaki, j)
            && let Some(k) = sprawdz(k)
        {
            return Some(k);
        }
    } else if znaki.get(i) == Some(&'4') && znaki.get(i + 1) == Some(&'8') {
        let mut j = i + 2;
        if znaki.get(j).is_some_and(|c| jest_separator(*c)) {
            j += 1;
        }
        if let Some(k) = dopasuj_9_cyfr(znaki, j)
            && let Some(k) = sprawdz(k)
        {
            return Some(k);
        }
    }
    if let Some(k) = dopasuj_9_cyfr(znaki, i)
        && let Some(k) = sprawdz(k)
    {
        return Some(k);
    }
    None
}

/// `telefony`: polskie numery 9-cyfrowe w formacie `+48 XXX XXX XXX`, bez duplikatów.
pub fn telefony(tekst: &str) -> Vec<String> {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut wynik: Vec<String> = Vec::new();
    let mut i = 0;
    while i < znaki.len() {
        let moze_start =
            cyfra(znaki[i]) || (znaki[i] == '+' && znaki.get(i + 1) == Some(&'4') && znaki.get(i + 2) == Some(&'8'));
        if !moze_start {
            i += 1;
            continue;
        }
        if i > 0 {
            let poprzedni = znaki[i - 1];
            if cyfra(poprzedni) || poprzedni == '+' {
                i += 1;
                continue;
            }
        }
        if let Some(koniec) = dopasuj_telefon(&znaki, i) {
            let mut cyfry: Vec<char> = znaki[i..koniec].iter().copied().filter(|c| cyfra(*c)).collect();
            if cyfry.len() == 11 && cyfry[0] == '4' && cyfry[1] == '8' {
                cyfry.drain(..2);
            }
            if cyfry.len() == 9 && matches!(cyfry[0], '1'..='9') {
                let unikalne: HashSet<char> = cyfry.iter().copied().collect();
                if unikalne.len() > 2 {
                    let numer = format!(
                        "+48 {}{}{} {}{}{} {}{}{}",
                        cyfry[0], cyfry[1], cyfry[2], cyfry[3], cyfry[4], cyfry[5], cyfry[6], cyfry[7], cyfry[8]
                    );
                    if !wynik.contains(&numer) {
                        wynik.push(numer);
                    }
                }
            }
            i = koniec;
        } else {
            i += 1;
        }
    }
    wynik
}

/// `nip`: NIP z sumą kontrolną albo `None`.
pub fn nip(tekst: &str) -> Option<String> {
    let cyfry: Vec<char> = tekst.chars().filter(|c| cyfra(*c)).collect();
    if cyfry.len() != 10 {
        return None;
    }
    let wartosci: Vec<u32> = cyfry.iter().map(|c| wartosc_cyfry(*c).unwrap_or(0)).collect();
    let wagi = [6u32, 5, 7, 2, 3, 4, 5, 6, 7];
    let suma: u32 = wagi.iter().zip(&wartosci).map(|(w, d)| w * d).sum();
    if suma % 11 == wartosci[9] {
        Some(cyfry.into_iter().collect())
    } else {
        None
    }
}

fn zwin_spacje(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len());
    let mut odstep = false;
    for c in s.chars() {
        if system::py_isspace(c) {
            if !odstep {
                wynik.push(' ');
                odstep = true;
            }
        } else {
            wynik.push(c);
            odstep = false;
        }
    }
    wynik
}

/// `krotka_nazwa`: „ARAS SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ” → „ARAS sp. z o.o.”.
pub fn krotka_nazwa(nazwa: &str) -> String {
    let mut wynik = nazwa.to_owned();
    for (wzor, skrot) in FORMY_RE.iter() {
        wynik = wzor.replace_all(&wynik, *skrot).into_owned();
    }
    let zwiniete = zwin_spacje(&wynik);
    zwiniete.trim_matches(system::py_isspace).to_owned()
}

/// `domena`: host z adresu małymi literami, bez `www.` i portu.
pub fn domena(url: &str) -> String {
    let wejscie = if url.contains("://") {
        url.to_owned()
    } else {
        format!("https://{url}")
    };
    let host = hostname_z_url(&wejscie);
    match host.strip_prefix("www.") {
        Some(reszta) => reszta.to_owned(),
        None => host,
    }
}

/// `zapisz_jsonl`: dopisuje wiersze JSONL do pliku (`None`: zwraca tekst do wypisania).
pub fn zapisz_jsonl(wiersze: &[Value], plik: Option<&Path>) -> Result<Option<String>, Blad> {
    let mut tekst = String::new();
    for w in wiersze {
        tekst.push_str(&dumps(w, false, false, None));
        tekst.push('\n');
    }
    let Some(plik) = plik else {
        return Ok(Some(tekst));
    };
    let p = system::pathlib(plik.as_os_str());
    let rodzic = rodzic_pathlib(&p);
    fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
    let mut plik_otwarty = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&p)
        .map_err(|e| Blad::systemu(e, &p))?;
    plik_otwarty.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
    plik_otwarty.flush().map_err(Blad::bez_sciezki)?;
    Ok(None)
}

/// `czytaj_jsonl`: wiersze JSONL z pliku (brak pliku = pusta lista, puste wiersze pomijane).
pub fn czytaj_jsonl(plik: &Path) -> Result<Vec<Value>, Blad> {
    let p = system::pathlib(plik.as_os_str());
    if !p.is_file() {
        return Ok(Vec::new());
    }
    let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?;
    let mut wynik = Vec::new();
    for linia in jarvo_fundament::tekst::linie(&tekst) {
        if system::py_strip(linia).is_empty() {
            continue;
        }
        wynik.push(parsuj_json(linia)?);
    }
    Ok(wynik)
}

/// `podsumowanie`: tekst licznika HTTP.
pub fn podsumowanie(zapytania: &str, z_pamieci: &str, bledy: &str) -> String {
    format!("zapytań {zapytania}, z pamięci {z_pamieci}, błędów {bledy}")
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    struct Licznik {
        zapytania: i64,
        z_pamieci: i64,
        bledy: i64,
    }

    impl Licznik {
        fn nowy() -> Self {
            Licznik {
                zapytania: 0,
                z_pamieci: 0,
                bledy: 0,
            }
        }

        fn dodaj(&mut self, pole: PoleLicznika) {
            match pole {
                PoleLicznika::Zapytania => self.zapytania += 1,
                PoleLicznika::ZPamieci => self.z_pamieci += 1,
                PoleLicznika::Bledy => self.bledy += 1,
            }
        }
    }

    fn katalog_testowy(nazwa: &str) -> PathBuf {
        let katalog = std::env::temp_dir().join(format!(
            "lowca-{nazwa}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&katalog).unwrap();
        katalog
    }

    fn serwer(odpowiedzi: Vec<(u16, &'static str, String)>) -> (String, Arc<AtomicUsize>) {
        let zamek = jarvo_fundament::testowe::ZAMEK_GNIAZDA
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let gniazdo = TcpListener::bind("127.0.0.1:0").unwrap();
        drop(zamek);
        let port = gniazdo.local_addr().unwrap().port();
        let liczba = Arc::new(AtomicUsize::new(0));
        let liczba2 = Arc::clone(&liczba);
        thread::spawn(move || {
            for (kod, naglowki, cialo) in odpowiedzi {
                let Ok((mut strumien, _)) = gniazdo.accept() else {
                    break;
                };
                liczba2.fetch_add(1, Ordering::SeqCst);
                let mut bufor = [0u8; 4096];
                let mut odebrane = Vec::new();
                loop {
                    match strumien.read(&mut bufor) {
                        Ok(0) => break,
                        Ok(n) => {
                            odebrane.extend_from_slice(&bufor[..n]);
                            if odebrane.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let mut odp = format!(
                    "HTTP/1.1 {kod} OK\r\nContent-Length: {}\r\nConnection: close\r\n",
                    cialo.len()
                );
                if !naglowki.is_empty() {
                    odp.push_str(naglowki.trim_end());
                    odp.push_str("\r\n");
                }
                odp.push_str("\r\n");
                odp.push_str(&cialo);
                let _ = strumien.write_all(odp.as_bytes());
                let _ = strumien.flush();
            }
        });
        (format!("http://127.0.0.1:{port}"), liczba)
    }

    fn dekoduj_utf8(bajty: &[u8], _charset: &str) -> String {
        String::from_utf8_lossy(bajty).into_owned()
    }

    fn serwer_wolny(opoznienie: Duration) -> String {
        let zamek = jarvo_fundament::testowe::ZAMEK_GNIAZDA
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let gniazdo = TcpListener::bind("127.0.0.1:0").unwrap();
        drop(zamek);
        let port = gniazdo.local_addr().unwrap().port();
        thread::spawn(move || {
            let Ok((mut strumien, _)) = gniazdo.accept() else {
                return;
            };
            let mut bufor = [0u8; 4096];
            let mut odebrane = Vec::new();
            loop {
                match strumien.read(&mut bufor) {
                    Ok(0) => break,
                    Ok(n) => {
                        odebrane.extend_from_slice(&bufor[..n]);
                        if odebrane.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            thread::sleep(opoznienie);
            let odp = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
            let _ = strumien.write_all(odp.as_bytes());
            let _ = strumien.flush();
        });
        format!("http://127.0.0.1:{port}")
    }

    #[test]
    fn kontakty_granice() {
        assert_eq!(odslon("biuro [at] firma [dot] pl"), "biuro@firma.pl");
        assert_eq!(
            emaile("Pisz: biuro [at] firma [dot] pl, jan.kowalski@firma.pl, logo@2x.png, biuro@firma.pl"),
            vec!["biuro@firma.pl", "jan.kowalski@firma.pl"]
        );
        assert!(emaile(&format!("{}@firma.pl", "a".repeat(65))).is_empty());
        assert_eq!(emaile("x@y.co.uk1"), vec!["x@y.co"]);
        assert!(emaile("x@y.com-").is_empty());
        assert!(emaile("x@y.com1").is_empty());
        assert_eq!(
            vec![
                typ_emaila("biuro@firma.pl"),
                typ_emaila("sprzedaz@firma.pl"),
                typ_emaila("anna.nowak@firma.pl"),
                typ_emaila("kontakt@gmail.com"),
                typ_emaila("biuro123@firma.pl"),
            ],
            vec!["ogolny", "rolowy", "osobowy", "osobowy", "ogolny"]
        );
        assert_eq!(
            telefony("tel. 22 123 45 67, +48 601-234-567, 48 601 234 567, NIP 5250000251"),
            vec!["+48 221 234 567", "+48 601 234 567"]
        );
        assert_eq!(telefony("(22) 123-45-67"), vec!["+48 221 234 567"]);
        assert_eq!(nip("525-000-02-51").as_deref(), Some("5250000251"));
        assert_eq!(nip("5250000252"), None);
        assert_eq!(nip("12345"), None);
        assert_eq!(
            krotka_nazwa("aras spółka z ograniczoną odpowiedzialnością"),
            "aras sp. z o.o."
        );
        assert_eq!(krotka_nazwa("  X   SPÓŁKA AKCYJNA "), "X S.A.");
        assert_eq!(domena("https://www.Firma.pl/kontakt"), "firma.pl");
        assert_eq!(domena("user:haslo@WWW.Firma.pl:8080/x"), "firma.pl");
        assert_eq!(domena("firma.pl"), "firma.pl");
        assert_eq!(domena("https://www.żółć.pl/kontakt"), "żółć.pl");
        assert_eq!(domena("www.ŻÓŁĆ.pl"), "żółć.pl");
    }

    #[test]
    fn pamiec_i_pauza_z_otoczenia() {
        let mut env = HashMap::new();
        assert_eq!(pauza_s(&env).unwrap(), 0.25);
        env.insert("LOWCA_PAUZA".to_owned(), OsString::from("1.5"));
        assert_eq!(pauza_s(&env).unwrap(), 1.5);
        env.insert("LOWCA_PAUZA".to_owned(), OsString::from("abc"));
        let blad = pauza_s(&env).unwrap_err();
        assert_eq!(blad.to_string(), "could not convert string to float: 'abc'");
        let mut env = HashMap::new();
        env.insert("JARVO_DATA_DIR".to_owned(), OsString::from("/dane/jarvo"));
        assert_eq!(pamiec(&env).unwrap(), PathBuf::from("/dane/jarvo/cache/lowca"));
        env.insert("LOWCA_CACHE".to_owned(), OsString::from("/pamiec"));
        assert_eq!(pamiec(&env).unwrap(), PathBuf::from("/pamiec"));
        let puste = HashMap::new();
        assert!(pamiec(&puste).unwrap().ends_with(".cache/jarvo-lowca"));
    }

    #[test]
    fn jsonl_zapis_odczyt_i_blad() {
        let katalog = katalog_testowy("jsonl");
        let plik = katalog.join("dane.jsonl");
        let wiersze = vec![
            serde_json::json!({"a": "Ł", "b": [1, 2]}),
            serde_json::json!({"c": true}),
        ];
        assert_eq!(
            zapisz_jsonl(&wiersze, None).unwrap().unwrap(),
            "{\"a\": \"Ł\", \"b\": [1, 2]}\n{\"c\": true}\n"
        );
        assert!(zapisz_jsonl(&wiersze, Some(&plik)).unwrap().is_none());
        assert!(zapisz_jsonl(&wiersze[1..], Some(&plik)).unwrap().is_none());
        let odczyt = czytaj_jsonl(&plik).unwrap();
        assert_eq!(odczyt.len(), 3);
        assert_eq!(odczyt[0]["a"], "Ł");
        assert!(odczyt[2]["c"].as_bool().unwrap());
        let puste = katalog.join("brak.jsonl");
        assert!(czytaj_jsonl(&puste).unwrap().is_empty());
        fs::write(&plik, "{\"a\": 1}\n\n  \n{\"b\": 2}\n").unwrap();
        assert_eq!(czytaj_jsonl(&plik).unwrap().len(), 2);
        fs::write(&plik, "{\"a\": }\n").unwrap();
        let blad = czytaj_jsonl(&plik).unwrap_err();
        assert!(matches!(blad, Blad::Json { .. }));
        fs::remove_dir_all(katalog).unwrap();
    }

    #[test]
    fn http_pamiec_i_json_z() {
        let katalog = katalog_testowy("http");
        let (baza, liczba) = serwer(vec![(
            200,
            "Content-Type: application/json; charset=utf-8",
            "{\"a\": 1}".to_owned(),
        )]);
        let url = format!("{baza}/dane");
        let mut licznik = Licznik::nowy();
        let parametry = ParametryHttp {
            metoda: "GET",
            dane: None,
            pamiec_h: 12.0,
            naglowki: &[],
            timeout: 5.0,
            max_mb: 6,
            pauza: Some(0.0),
            pauza_s: 0.25,
        };
        let mut przerwanie = || Ok(());
        let mut dekoduj = |bajty: &[u8], charset: &str| {
            assert_eq!(charset, "utf-8");
            Ok::<String, Blad>(dekoduj_utf8(bajty, charset))
        };
        {
            let mut licznik_f = |pole| {
                licznik.dodaj(pole);
                Ok::<(), Blad>(())
            };
            let pierwszy = json_z(
                &url,
                &parametry,
                &katalog,
                &mut licznik_f,
                &mut przerwanie,
                &mut dekoduj,
            )
            .unwrap()
            .unwrap();
            assert_eq!(pierwszy["a"], 1);
            assert_eq!(liczba.load(Ordering::SeqCst), 1);
            let drugi = json_z(
                &url,
                &parametry,
                &katalog,
                &mut licznik_f,
                &mut przerwanie,
                &mut dekoduj,
            )
            .unwrap()
            .unwrap();
            assert_eq!(drugi["a"], 1);
            assert_eq!(liczba.load(Ordering::SeqCst), 1);
        }
        assert_eq!((licznik.zapytania, licznik.z_pamieci, licznik.bledy), (1, 1, 0));
        assert!(klucz(&katalog, "GET", &url, None).is_file());
        fs::remove_dir_all(katalog).unwrap();
    }

    #[test]
    fn http_blokada_i_blad_json() {
        let katalog = katalog_testowy("blokada");
        let (baza, _) = serwer(vec![(
            200,
            "Content-Type: text/html; charset=utf-8",
            "<html>Dostęp zablokowany</html>".to_owned(),
        )]);
        let url = format!("{baza}/x");
        let mut licznik = Licznik::nowy();
        let parametry = ParametryHttp {
            metoda: "GET",
            dane: None,
            pamiec_h: 0.0,
            naglowki: &[],
            timeout: 5.0,
            max_mb: 6,
            pauza: Some(0.0),
            pauza_s: 0.25,
        };
        let mut przerwanie = || Ok(());
        let mut dekoduj = |bajty: &[u8], charset: &str| Ok::<String, Blad>(dekoduj_utf8(bajty, charset));
        let blad = {
            let mut licznik_f = |pole| {
                licznik.dodaj(pole);
                Ok::<(), Blad>(())
            };
            http(
                &url,
                &parametry,
                &katalog,
                &mut licznik_f,
                &mut przerwanie,
                &mut dekoduj,
            )
            .unwrap_err()
        };
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::LowcaBlokada,
                ..
            }
        ));
        assert_eq!(licznik.bledy, 1);

        let (baza, _) = serwer(vec![(200, "Content-Type: application/json", "nie-json".to_owned())]);
        let url = format!("{baza}/json");
        let parametry = ParametryHttp {
            metoda: "GET",
            dane: None,
            pamiec_h: 12.0,
            naglowki: &[],
            timeout: 5.0,
            max_mb: 6,
            pauza: Some(0.0),
            pauza_s: 0.25,
        };
        let mut licznik2 = Licznik::nowy();
        let mut licznik_f2 = |pole| {
            licznik2.dodaj(pole);
            Ok::<(), Blad>(())
        };
        let blad = json_z(
            &url,
            &parametry,
            &katalog,
            &mut licznik_f2,
            &mut przerwanie,
            &mut dekoduj,
        )
        .unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Polaczenie,
                ..
            }
        ));
        assert!(!klucz(&katalog, "GET", &url, None).exists());
        fs::remove_dir_all(katalog).unwrap();
    }

    #[test]
    fn http_za_duza_i_przerwanie() {
        let katalog = katalog_testowy("granice");
        let (baza, _) = serwer(vec![(200, "Content-Type: text/plain", "x".to_owned())]);
        let url = format!("{baza}/duza");
        let mut licznik = Licznik::nowy();
        let parametry = ParametryHttp {
            metoda: "GET",
            dane: None,
            pamiec_h: 0.0,
            naglowki: &[],
            timeout: 5.0,
            max_mb: 0,
            pauza: Some(0.0),
            pauza_s: 0.25,
        };
        let mut przerwanie = || Ok(());
        let mut dekoduj = |bajty: &[u8], charset: &str| Ok::<String, Blad>(dekoduj_utf8(bajty, charset));
        {
            let mut licznik_f = |pole| {
                licznik.dodaj(pole);
                Ok::<(), Blad>(())
            };
            let blad = http(
                &url,
                &parametry,
                &katalog,
                &mut licznik_f,
                &mut przerwanie,
                &mut dekoduj,
            )
            .unwrap_err();
            assert_eq!(
                blad.to_string(),
                format!("{url}: {url}: odpowiedź większa niż 0 MB (zawęź zapytanie)")
            );

            let url = serwer_wolny(Duration::from_millis(400));
            let parametry = ParametryHttp {
                metoda: "GET",
                dane: None,
                pamiec_h: 0.0,
                naglowki: &[],
                timeout: 5.0,
                max_mb: 6,
                pauza: Some(0.0),
                pauza_s: 0.25,
            };
            let mut wywolania = 0;
            let mut przerwanie = || {
                wywolania += 1;
                if wywolania > 1 {
                    Err(io::Error::new(io::ErrorKind::Interrupted, "ctrl-c"))
                } else {
                    Ok(())
                }
            };
            let blad = http(
                &url,
                &parametry,
                &katalog,
                &mut licznik_f,
                &mut przerwanie,
                &mut dekoduj,
            )
            .unwrap_err();
            assert_eq!(
                blad.zrodlo_systemu().map(io::Error::kind),
                Some(io::ErrorKind::Interrupted)
            );
        }
        assert_eq!(licznik.bledy, 1);
        fs::remove_dir_all(katalog).unwrap();
    }

    #[test]
    fn proxy_i_no_proxy_z_idn() {
        let pary = [
            ("HTTP_PROXY", "http://proxy:3128"),
            ("HTTPS_PROXY", "http://proxy-https:3128"),
            ("NO_PROXY", "localhost, .example.com, 127.0.0.1:8080, żółć.pl"),
        ];
        let ustawienia = proxy_z_listy(pary.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())), false);
        assert_eq!(
            proxy_dla_adresu("http://firma.pl/x", &ustawienia).as_deref(),
            Some("http://proxy:3128")
        );
        assert!(proxy_dla_adresu("http://www.żółć.pl/x", &ustawienia).is_none());
        assert!(proxy_dla_adresu("http://127.0.0.1:8080/x", &ustawienia).is_none());
        assert_eq!(
            proxy_dla_adresu("http://127.0.0.1:9999/x", &ustawienia).as_deref(),
            Some("http://proxy:3128")
        );
        let bez_no = proxy_z_listy(pary[..2].iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())), false);
        assert_eq!(
            proxy_dla_adresu("http://127.0.0.1:8080/x", &bez_no).as_deref(),
            Some("http://proxy:3128")
        );
        let nadpisane = proxy_z_listy(
            [
                ("HTTP_PROXY".to_owned(), "http://gorny:1".to_owned()),
                ("http_proxy".to_owned(), "http://maly:2".to_owned()),
                ("HTTPS_PROXY".to_owned(), "http://https:3".to_owned()),
                ("ALL_PROXY".to_owned(), "http://all:4".to_owned()),
            ]
            .into_iter(),
            false,
        );
        assert_eq!(
            proxy_dla_adresu("http://x.test/a", &nadpisane).as_deref(),
            Some("http://maly:2")
        );
        assert_eq!(
            proxy_dla_adresu("https://x.test/a", &nadpisane).as_deref(),
            Some("http://https:3")
        );
        let puste = proxy_z_listy(
            [
                ("HTTP_PROXY".to_owned(), "http://gorny:1".to_owned()),
                ("http_proxy".to_owned(), String::new()),
            ]
            .into_iter(),
            false,
        );
        assert!(proxy_dla_adresu("http://x.test/a", &puste).is_none());
        let cgi = proxy_z_listy(
            [
                ("HTTP_PROXY".to_owned(), "http://gorny:1".to_owned()),
                ("http_proxy".to_owned(), "http://maly:2".to_owned()),
            ]
            .into_iter(),
            true,
        );
        assert_eq!(cgi.http.as_deref(), Some("http://maly:2"));
        let tylko_gorny = proxy_z_listy(
            [("HTTP_PROXY".to_owned(), "http://gorny:1".to_owned())].into_iter(),
            true,
        );
        assert!(proxy_dla_adresu("http://x.test/a", &tylko_gorny).is_none());
    }

    #[test]
    fn blad_transportu_jak_urllib() {
        let katalog = katalog_testowy("transport");
        {
            let _zamek = jarvo_fundament::testowe::ZAMEK_GNIAZDA
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let gniazdo = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = gniazdo.local_addr().unwrap().port();
            drop(gniazdo);
            let url = format!("http://127.0.0.1:{port}/x");
            let mut licznik = Licznik::nowy();
            {
                let mut licznik_f = |pole| {
                    licznik.dodaj(pole);
                    Ok::<(), Blad>(())
                };
                let parametry = ParametryHttp {
                    metoda: "GET",
                    dane: None,
                    pamiec_h: 0.0,
                    naglowki: &[],
                    timeout: 5.0,
                    max_mb: 6,
                    pauza: Some(0.0),
                    pauza_s: 0.25,
                };
                let mut przerwanie = || Ok(());
                let mut dekoduj = |bajty: &[u8], charset: &str| Ok::<String, Blad>(dekoduj_utf8(bajty, charset));
                let blad = http(
                    &url,
                    &parametry,
                    &katalog,
                    &mut licznik_f,
                    &mut przerwanie,
                    &mut dekoduj,
                )
                .unwrap_err();
                #[cfg(unix)]
                assert_eq!(
                    blad.to_string(),
                    format!(
                        "{url}: <urlopen error [Errno {}] Connection refused>",
                        libc::ECONNREFUSED
                    )
                );
                #[cfg(windows)]
                assert!(blad.to_string().contains("WinError 10061"), "{blad}");
            }
            assert_eq!(licznik.bledy, 1);
        }

        let url = serwer_wolny(Duration::from_millis(600));
        let mut licznik = Licznik::nowy();
        {
            let mut licznik_f = |pole| {
                licznik.dodaj(pole);
                Ok::<(), Blad>(())
            };
            let parametry = ParametryHttp {
                metoda: "GET",
                dane: None,
                pamiec_h: 0.0,
                naglowki: &[],
                timeout: 0.15,
                max_mb: 6,
                pauza: Some(0.0),
                pauza_s: 0.25,
            };
            let mut przerwanie = || Ok(());
            let mut dekoduj = |bajty: &[u8], charset: &str| Ok::<String, Blad>(dekoduj_utf8(bajty, charset));
            let blad = http(
                &url,
                &parametry,
                &katalog,
                &mut licznik_f,
                &mut przerwanie,
                &mut dekoduj,
            )
            .unwrap_err();
            assert_eq!(blad.to_string(), format!("{url}: timed out"));
        }
        assert_eq!(licznik.bledy, 1);
        fs::remove_dir_all(katalog).unwrap();
    }

    #[test]
    fn czekanie_na_host_przerywalne() {
        let host = "test-przerwanie.invalid";
        let mut przerwanie = || Ok(());
        czekaj_hosta(host, Some(5.0), 0.25, &mut przerwanie).unwrap();
        let mut przerwanie = || Err(io::Error::new(io::ErrorKind::Interrupted, "ctrl-c"));
        let blad = czekaj_hosta(host, Some(5.0), 0.25, &mut przerwanie).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
    }
}
