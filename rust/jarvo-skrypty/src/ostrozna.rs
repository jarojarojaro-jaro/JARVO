//! Natywne wejście `ostrozna.py` (skill `ostrozna-przegladarka`): jedna publiczna strona przez przeglądarkę,
//! gdy zwykła droga dostała odmowę.
//!
//! Argumenty, pomoc, wyjście, kody i pliki stanu są jak w oryginale (`prog` = `ostrozna.py`). Silnikiem
//! przeglądarki jest Chrome z systemu (`CHROME_PATH` albo PATH), uruchamiany w tle z czystym profilem i
//! sterowany przez CDP po lokalnym porcie; pakiet Camoufox i jego pliki są sprawdzane jak w oryginale
//! (`--sprawdz`, `zapewnij_paczke`), a bez Pythona i bez PyO3.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
#[cfg(unix)]
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use regex::Regex;
use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::instalator;
use jarvo_rdzen::otoczenie::Proces;
use jarvo_rdzen::pobieracz;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::przy_uzyciu::{self, BladOperacji, Sasiedzi};
use jarvo_rdzen::profiles_strona::{Robots, html_unescape};
use jarvo_rdzen::sciezki::Uklad;
use jarvo_rdzen::system;
use jarvo_rdzen::venvy;
use jarvo_rdzen::Blad;

const OPIS: &str = r#"Ostrożna przeglądarka: jedna publiczna strona przez Camoufox, gdy zwykła przeglądarka dostała odmowę.

    ostrozna.py <url>                         # Markdown głównej treści (trafilatura, z linkami) na stdout
    ostrozna.py <url> -o strona.md            # to samo do pliku
    ostrozna.py <url> --html -o strona.html   # HTML po wykonaniu JavaScriptu
    ostrozna.py <url> --zrzut strona.png      # zrzut całej strony (PNG)
    ostrozna.py <url> --json                  # wynik i metadane jako JSON
    ostrozna.py --sprawdz                     # czy przeglądarka jest zainstalowana (bez sieci; healthcheck)

Tylko po blokadzie zwykłej drogi (extract.py, strona.py, browser_exec): 403/429,
„Just a moment…”, „Human Verification”, captcha. Nigdy domyślnie. Camoufox to Firefox z podmienionym odciskiem
przeglądarki (MPL-2.0): paczka z manifestu instalacji (JARVO_CAMOUFOX;
brak = pierwsza strona pobiera ją sama przez jarvo/przy_uzyciu.py, ok. 1,3 GB z sumą); RAM ok. 800 MB na czas
jednej strony. Odcisk przeglądarki udaje system, na którym działa (Windows, macOS, Linux), bo strona widzi fonty
tego systemu.

Zasady pilnowane w kodzie, nie tylko w skillu:
- jedna strona na wywołanie, jedna przeglądarka naraz na tym komputerze (blokada pliku), co najmniej 20 s między
  stronami jednej domeny i najwyżej 30 stron jednej domeny na dobę,
- tylko http(s) i adresy publiczne (bez localhost i sieci prywatnych),
- robots.txt sprawdzany tą samą przeglądarką: zakaz albo robots.txt niedostępny (401/403/429/5xx) = blokada,
- strona „sprawdzamy, czy jesteś człowiekiem” może sama przepuścić zwykłą przeglądarkę: skrypt czeka do 15 s, ale
  niczego nie klika i nie rozwiązuje captchy; captcha, kod 401/403/429 albo formularz logowania = blokada,
- czysty profil przy każdym uruchomieniu: bez ciasteczek, kont, proxy i dodatków; nie próbuje drugi raz.

Kody wyjścia: 0 strona przeczytana, 1 błąd (sieć, 404, awaria przeglądarki), 2 zły adres, 3 blokada (koniec,
zgłoś ją; zasada 16), 4 limit (odstęp, dzienny limit domeny albo przeglądarka zajęta zbyt długo).
"#;

const SYSTEM: &str = if cfg!(windows) {
    "windows"
} else if cfg!(target_os = "macos") {
    "macos"
} else {
    "linux"
};
const ODSTEP_S: f64 = 20.0;
const DZIENNIE: usize = 30;
const CZEKAJ_NA_ZAJETA_S: f64 = 180.0;
const CZEKAJ_NA_STRAZNIKA_S: f64 = 15.0;
const TIMEOUT_MS: u64 = 45_000;
const ROBOT: &str = "jarvo";
const KROTKA_STRONA: usize = 1500;
const ZMIENNE_PRZEGLADARKI: [&str; 14] = [
    "PATH",
    "LANG",
    "LC_ALL",
    "TZ",
    "TMPDIR",
    "LD_LIBRARY_PATH",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "all_proxy",
];
const ZMIENNE_WINDOWS: [&str; 3] = ["SYSTEMROOT", "WINDIR", "SYSTEMDRIVE"];
const KATALOGI_WINDOWS: [(&str, &str); 4] = [
    ("TEMP", "tmp"),
    ("TMP", "tmp"),
    ("APPDATA", "AppData/Roaming"),
    ("LOCALAPPDATA", "AppData/Local"),
];
const ZNACZNIKI_BLOKADY: [&str; 14] = [
    "cf-chl",
    "challenge-platform",
    "/cdn-cgi/challenge",
    "_Incapsula_Resource",
    "px-captcha",
    "captcha-delivery.com",
    "geo.captcha",
    "Request unsuccessful",
    "cf-turnstile",
    "g-recaptcha",
    "h-captcha",
    "hcaptcha.com",
    "unusual traffic",
    "Human Verification",
];
const BRAK_PACZKI: &str = "Camoufox nie jest zainstalowany na tym komputerze: to dodatek pobierany przy pierwszym użyciu \
(pierwsza strona przez ostrozna.py pobiera go sama, ok. 1,3 GB, z sumą z manifestu; nie instaluj go \
poleceniem `camoufox fetch` ani nie proś właściciela).";
const IMPORT_ERROR: &str = "✗ brak pakietu camoufox w tym Pythonie (Python narzędzi Jarva): ostrozna.py --sprawdz pokaże, czego \
brakuje";

static TYTULY_BLOKADY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        "(?i)just a moment|attention required|human verification|verify you are human|checking your browser|\
are you a robot|robot check|access denied|pardon our interruption|security check|captcha|\
jeste[śs] robotem|weryfikacja|dost[ęe]p zablokowany|sprawdzamy",
    )
    .expect("wzorzec tytułów blokady")
});
static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("wzorzec znacznika HTML"));
static PUSTE_LINIE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\n\s*\n+").expect("wzorzec pustych linii"));
static SPACJE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]+").expect("wzorzec spacji"));
static WERSJA_INI_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^Version=([0-9]+)\.").expect("wzorzec wersji Firefoksa"));

#[derive(Debug)]
enum BladOst {
    ZlyAdres(String),
    Blokada(String),
    Limit(String),
    Polaczenie(String),
    BrakPaczki(String),
    ImportError,
    Inny(String),
    Traceback { typ: String, tekst: String },
}

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn nazwa_wyjatku(blad: &Blad) -> String {
    match blad {
        Blad::System { zrodlo, .. } => match zrodlo.kind() {
            io::ErrorKind::NotFound => "FileNotFoundError".to_owned(),
            io::ErrorKind::PermissionDenied => "PermissionError".to_owned(),
            io::ErrorKind::AlreadyExists => "FileExistsError".to_owned(),
            io::ErrorKind::WouldBlock => "BlockingIOError".to_owned(),
            io::ErrorKind::IsADirectory => "IsADirectoryError".to_owned(),
            io::ErrorKind::NotADirectory => "NotADirectoryError".to_owned(),
            _ => "OSError".to_owned(),
        },
        Blad::Utf8 { .. } => "UnicodeDecodeError".to_owned(),
        Blad::Json { .. } => "json.decoder.JSONDecodeError".to_owned(),
        Blad::Komunikat { rodzaj, .. } => rodzaj.nazwa().to_owned(),
    }
}

fn inny_os(e: io::Error, p: &Path) -> BladOst {
    BladOst::Inny(Blad::systemu(e, p).to_string())
}

fn inny_os2(e: io::Error, p: &Path, p2: &Path) -> BladOst {
    BladOst::Inny(Blad::systemu2(e, p, p2).to_string())
}

fn traceback_os(e: io::Error, p: &Path) -> BladOst {
    let blad = Blad::systemu(e, p);
    BladOst::Traceback {
        typ: nazwa_wyjatku(&blad),
        tekst: blad.to_string(),
    }
}

fn pierwsza_linia(tekst: &str, max: usize) -> String {
    let pierwsza = linie(tekst).first().copied().unwrap_or("");
    pierwsza.chars().take(max).collect()
}

fn pierwsze_znaki(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

fn py_rstrip(s: &str) -> &str {
    s.trim_end_matches(system::py_isspace)
}

fn przerwany_odczyt(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

// ------------------------------------------------------------------ adres i robots.txt

#[derive(Debug, Clone, Default)]
struct UrlCzesci {
    scheme: String,
    netloc: String,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

fn urlsplit(url: &str) -> Result<UrlCzesci, String> {
    let mut tekst: String = url.chars().skip_while(|c| u32::from(*c) <= 0x20).collect();
    tekst.retain(|c| !matches!(c, '\t' | '\r' | '\n'));
    let mut reszta = tekst.as_str();
    let mut scheme = String::new();
    if let Some(i) = reszta.find(':')
        && i > 0
    {
        let kandydat = &reszta[..i];
        if kandydat
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
            && kandydat
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            scheme = kandydat.to_ascii_lowercase();
            reszta = &reszta[i + 1..];
        }
    }
    let mut netloc = String::new();
    if let Some(po) = reszta.strip_prefix("//") {
        let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
        netloc = po[..koniec].to_owned();
        reszta = &po[koniec..];
        if (netloc.contains('[') && !netloc.contains(']')) || (netloc.contains(']') && !netloc.contains('[')) {
            return Err("Invalid IPv6 URL".to_owned());
        }
        if netloc.contains('[') && netloc.contains(']') {
            sprawdz_netloc_nawias(&netloc)?;
        }
    }
    let mut fragment = None;
    if let Some((przed, po)) = reszta.split_once('#') {
        fragment = Some(po.to_owned());
        reszta = przed;
    }
    let mut query = None;
    if let Some((przed, po)) = reszta.split_once('?') {
        query = Some(po.to_owned());
        reszta = przed;
    }
    Ok(UrlCzesci {
        scheme,
        netloc,
        path: reszta.to_owned(),
        query,
        fragment,
    })
}

fn sprawdz_netloc_nawias(netloc: &str) -> Result<(), String> {
    let hostname_and_port = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let hostname: &str;
    if let Some((przed, po)) = hostname_and_port.split_once('[') {
        if !przed.is_empty() {
            return Err("Invalid IPv6 URL".to_owned());
        }
        let (h, reszta) = po.split_once(']').ok_or_else(|| "Invalid IPv6 URL".to_owned())?;
        if !reszta.is_empty() && !reszta.starts_with(':') {
            return Err("Invalid IPv6 URL".to_owned());
        }
        hostname = h;
    } else {
        hostname = hostname_and_port.split(':').next().unwrap_or("");
    }
    sprawdz_host_w_nawiasie(hostname)
}

fn sprawdz_host_w_nawiasie(hostname: &str) -> Result<(), String> {
    if let Some(po_v) = hostname.strip_prefix('v') {
        let (heks, reszta) = po_v.split_once('.').ok_or_else(|| "IPvFuture address is invalid".to_owned())?;
        if heks.is_empty()
            || !heks.chars().all(|c| c.is_ascii_hexdigit())
            || reszta.is_empty()
            || reszta.contains('\n')
        {
            return Err("IPvFuture address is invalid".to_owned());
        }
        return Ok(());
    }
    let ip = parse_py_ip(hostname)?;
    if matches!(ip.addr, IpAddr::V4(_)) {
        return Err("An IPv4 address cannot be in brackets".to_owned());
    }
    Ok(())
}

impl UrlCzesci {
    fn userinfo(&self) -> (Option<String>, Option<String>) {
        match self.netloc.rsplit_once('@') {
            Some((userinfo, _)) => match userinfo.split_once(':') {
                Some((u, p)) => (Some(u.to_owned()), Some(p.to_owned())),
                None => (Some(userinfo.to_owned()), None),
            },
            None => (None, None),
        }
    }

    fn hostname(&self) -> Option<String> {
        let hostinfo = self.netloc.rsplit_once('@').map_or(self.netloc.as_str(), |(_, h)| h);
        let host = if let Some((_, po)) = hostinfo.split_once('[') {
            po.split_once(']').map_or(po, |(h, _)| h)
        } else {
            hostinfo.split(':').next().unwrap_or("")
        };
        if host.is_empty() {
            return None;
        }
        match host.split_once('%') {
            Some((h, z)) => Some(format!("{}%{}", h.to_lowercase(), z)),
            None => Some(host.to_lowercase()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct IpP {
    addr: IpAddr,
    zone: Option<String>,
}

fn parse_ipv4_py(s: &str) -> Option<Ipv4Addr> {
    let czesci: Vec<&str> = s.split('.').collect();
    if czesci.len() != 4 {
        return None;
    }
    let mut o = [0u8; 4];
    for (i, c) in czesci.iter().enumerate() {
        if c.is_empty() || !c.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        if c.len() > 1 && c.starts_with('0') {
            return None;
        }
        let n: u32 = c.parse().ok()?;
        if n > 255 {
            return None;
        }
        o[i] = n as u8;
    }
    Some(Ipv4Addr::from(o))
}

fn parse_py_ip(s: &str) -> Result<IpP, String> {
    if s.contains(':') {
        let (base, zone) = match s.split_once('%') {
            Some((b, z)) => (b, Some(z.to_owned())),
            None => (s, None),
        };
        let v6: Ipv6Addr = base
            .parse()
            .map_err(|_| format!("{} does not appear to be an IPv4 or IPv6 address", system::repr_napisu(s)))?;
        Ok(IpP {
            addr: IpAddr::V6(v6),
            zone,
        })
    } else {
        match parse_ipv4_py(s) {
            Some(v4) => Ok(IpP {
                addr: IpAddr::V4(v4),
                zone: None,
            }),
            None => Err(format!("{} does not appear to be an IPv4 or IPv6 address", system::repr_napisu(s))),
        }
    }
}

fn v6_mapped(v: &Ipv6Addr) -> Option<Ipv4Addr> {
    let s = v.segments();
    if s[..6] == [0, 0, 0, 0, 0, 0xffff] {
        Some(Ipv4Addr::new(
            (s[6] >> 8) as u8,
            (s[6] & 0xff) as u8,
            (s[7] >> 8) as u8,
            (s[7] & 0xff) as u8,
        ))
    } else {
        None
    }
}

fn format_ip_py(ip: &IpP) -> String {
    let base = match ip.addr {
        IpAddr::V4(v) => v.to_string(),
        IpAddr::V6(v) => {
            if let Some(v4) = v6_mapped(&v) {
                let o = v4.octets();
                format!("::ffff:{}.{}.{}.{}", o[0], o[1], o[2], o[3])
            } else {
                v.to_string()
            }
        }
    };
    match &ip.zone {
        Some(z) => format!("{base}%{z}"),
        None => base,
    }
}

fn ipv4_global(v: Ipv4Addr) -> bool {
    let [a, b, c, d] = v.octets();
    let prywatny = a == 0
        || a == 10
        || a == 127
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 0 && (c == 0 || c == 2))
        || (a == 192 && b == 168)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
        || a >= 240
        || (a == 255 && b == 255 && c == 255 && d == 255);
    let wyjatek = a == 192 && b == 0 && c == 0 && (d == 9 || d == 10);
    let prywatny = prywatny && !wyjatek;
    let publiczny_wyjatek = a == 100 && (64..=127).contains(&b);
    !prywatny && !publiczny_wyjatek
}

fn ipv6_global(v: Ipv6Addr) -> bool {
    if let Some(v4) = v6_mapped(&v) {
        return ipv4_global(v4);
    }
    let s = v.segments();
    let prywatny = s == [0, 0, 0, 0, 0, 0, 0, 1]
        || s == [0; 8]
        || (s[0] == 0x64 && s[1] == 0xff9b && s[2] == 1)
        || (s[0] == 0x100 && s[1] == 0 && s[2] == 0 && s[3] == 0)
        || (s[0] == 0x2001 && s[1] < 0x0200)
        || (s[0] == 0x2001 && s[1] == 0x0db8)
        || s[0] == 0x2002
        || (s[0] & 0xfff0) == 0x3ff0
        || (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80;
    let wyjatek = (s[0] == 0x2001
        && s[1] == 1
        && s[2] == 0
        && s[3] == 0
        && s[4] == 0
        && s[5] == 0
        && s[6] == 0
        && (s[7] == 1 || s[7] == 2))
        || (s[0] == 0x2001 && s[1] == 3)
        || (s[0] == 0x2001 && s[1] == 4 && s[2] == 0x112)
        || (s[0] == 0x2001 && (s[1] & 0xfff0) == 0x0020)
        || (s[0] == 0x2001 && (s[1] & 0xfff0) == 0x0030);
    let prywatny = prywatny && !wyjatek;
    !prywatny
}

fn ip_global(ip: &IpP) -> bool {
    match ip.addr {
        IpAddr::V4(v) => ipv4_global(v),
        IpAddr::V6(v) => ipv6_global(v),
    }
}

#[cfg(unix)]
fn resolve_host(host: &str) -> Vec<IpP> {
    use std::ffi::{CStr, CString};
    use std::os::raw::c_char;
    let Ok(c_host) = CString::new(host) else {
        return Vec::new();
    };
    // SAFETY: addrinfo to zwykła struktura C; zerujemy ją przed ustawieniem pól.
    let mut hints: libc::addrinfo = unsafe { std::mem::zeroed() };
    hints.ai_family = libc::AF_UNSPEC;
    hints.ai_socktype = libc::SOCK_STREAM;
    let mut res: *mut libc::addrinfo = std::ptr::null_mut();
    // SAFETY: wskaźniki wskazują na poprawne struktury; libc zwraca listę zwalnianą niżej.
    let kod = unsafe { libc::getaddrinfo(c_host.as_ptr(), std::ptr::null(), &hints, &mut res) };
    if kod != 0 {
        return Vec::new();
    }
    let mut wynik = BTreeSet::new();
    let mut p = res;
    let mut blad = false;
    while !p.is_null() {
        // SAFETY: p pochodzi z listy getaddrinfo i jest sprawdzone na null.
        let ai = unsafe { &*p };
        let mut buf = [0u8; 1024];
        // SAFETY: ai_addr i ai_addrlen pochodzą z getaddrinfo, a bufor ma poprawne wymiary.
        let n = unsafe {
            libc::getnameinfo(
                ai.ai_addr,
                ai.ai_addrlen,
                buf.as_mut_ptr() as *mut c_char,
                buf.len() as libc::socklen_t,
                std::ptr::null_mut(),
                0,
                libc::NI_NUMERICHOST,
            )
        };
        if n == 0 {
            // SAFETY: getnameinfo zapisał napis zakończony NUL w buforze.
            let s = unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char) }
                .to_string_lossy()
                .into_owned();
            let bez = s.split('%').next().unwrap_or("");
            match parse_py_ip(bez) {
                Ok(ip) => {
                    wynik.insert(ip);
                }
                Err(_) => {
                    blad = true;
                    break;
                }
            }
        }
        p = ai.ai_next;
    }
    // SAFETY: res to wynik getaddrinfo, zwalniany raz po odczytaniu listy.
    unsafe { libc::freeaddrinfo(res) };
    if blad { Vec::new() } else { wynik.into_iter().collect() }
}

#[cfg(not(unix))]
fn resolve_host(host: &str) -> Vec<IpP> {
    use std::net::ToSocketAddrs;
    let Ok(iter) = (host, 0u16).to_socket_addrs() else {
        return Vec::new();
    };
    let mut wynik = BTreeSet::new();
    for a in iter {
        let s = a.ip().to_string();
        let bez = s.split('%').next().unwrap_or("");
        match parse_py_ip(bez) {
            Ok(ip) => {
                wynik.insert(ip);
            }
            Err(_) => return Vec::new(),
        }
    }
    wynik.into_iter().collect()
}

fn sprawdz_adres(url: &str) -> Result<String, BladOst> {
    let url = system::py_strip(url);
    let url = if !url.contains("://") {
        format!("https://{url}")
    } else {
        url.to_owned()
    };
    let u = urlsplit(&url).map_err(BladOst::Inny)?;
    let hostname = u.hostname();
    if !matches!(u.scheme.as_str(), "http" | "https") || hostname.is_none() {
        return Err(BladOst::ZlyAdres(format!(
            "{url}: tylko adresy http(s) stron publicznych"
        )));
    }
    let (username, password) = u.userinfo();
    if username.as_deref().is_some_and(|s| !s.is_empty()) || password.as_deref().is_some_and(|s| !s.is_empty()) {
        return Err(BladOst::ZlyAdres(format!(
            "{url}: adres z loginem albo hasłem; logowanie nie wchodzi w grę (zasada 16)"
        )));
    }
    let host = hostname.unwrap_or_default().to_lowercase();
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.ends_with(".lan")
    {
        return Err(BladOst::ZlyAdres(format!(
            "{host}: adres wewnętrzny, nie strona publiczna"
        )));
    }
    let adresy = match parse_py_ip(&host) {
        Ok(ip) => vec![ip],
        Err(_) => resolve_host(&host),
    };
    for ip in adresy {
        if !ip_global(&ip) {
            return Err(BladOst::ZlyAdres(format!(
                "{host}: adres {} nie jest publiczny",
                format_ip_py(&ip)
            )));
        }
    }
    Ok(url)
}

fn robots_url(url: &str) -> Result<String, BladOst> {
    let u = urlsplit(url).map_err(BladOst::Inny)?;
    Ok(format!("{}://{}/robots.txt", u.scheme, u.netloc))
}

fn ocen_robots(kod: Option<i64>, tresc: &str, url: &str) -> Result<(), BladOst> {
    if matches!(kod, Some(404) | Some(410)) {
        return Ok(());
    }
    let pierwszy = system::py_strip(tresc).chars().next();
    let poczatek = pierwsze_znaki(tresc, 4000);
    let znacznik = ZNACZNIKI_BLOKADY.iter().any(|z| poczatek.contains(z));
    if kod != Some(200) || pierwszy == Some('<') || znacznik {
        let kod_t = match kod {
            Some(k) => k.to_string(),
            None => "None".to_owned(),
        };
        return Err(BladOst::Blokada(format!(
            "robots.txt niedostępny (kod {kod_t}): nie wiadomo, czy wolno czytać stronę"
        )));
    }
    let rp = Robots::z_linii(linie(tresc));
    if !(rp.can_fetch(ROBOT, url) && rp.can_fetch("*", url)) {
        return Err(BladOst::Blokada("robots.txt zabrania tej strony".to_owned()));
    }
    Ok(())
}

// ------------------------------------------------------------------ rozpoznanie blokady

fn oznaka_blokady(kod: Option<i64>, tytul: &str, tekst: &str, html: &str) -> Option<String> {
    if let Some(k) = kod
        && matches!(k, 401 | 407)
    {
        return Some(format!("strona wymaga logowania (kod {k})"));
    }
    if let Some(k) = kod
        && matches!(k, 403 | 429)
    {
        return Some(format!("serwis odmówił (kod {k})"));
    }
    if TYTULY_BLOKADY.is_match(tytul) {
        let krotki: String = system::py_strip(tytul).chars().take(60).collect();
        return Some(format!("strona sprawdzania automatów („{krotki}”)"));
    }
    if system::py_strip(tekst).chars().count() < KROTKA_STRONA {
        let html_maly = html.to_lowercase();
        for z in ZNACZNIKI_BLOKADY {
            if html_maly.contains(&z.to_lowercase()) {
                return Some(format!("strona sprawdzania automatów albo captcha ({z})"));
            }
        }
    }
    if let Some(k) = kod
        && k >= 500
    {
        let html_maly = html.to_lowercase();
        if ZNACZNIKI_BLOKADY.iter().any(|z| html_maly.contains(&z.to_lowercase())) {
            return Some(format!("serwis odmówił (kod {k}, ochrona przed automatami)"));
        }
    }
    None
}

// ------------------------------------------------------------------ treść

fn znajdz_bez_wielkosci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    h.windows(n.len()).position(|okno| okno.eq_ignore_ascii_case(n))
}

fn usun_skrypty_markdown(html: &str) -> String {
    let mut wynik = String::with_capacity(html.len());
    let mut kursor = 0usize;
    let mut szukaj = 0usize;
    while szukaj < html.len() {
        let Some(rel) = html[szukaj..].find('<') else {
            break;
        };
        let start = szukaj + rel;
        let po_lt = &html[start + 1..];
        let tag = ["script", "style", "noscript", "template"].into_iter().find(|t| {
            po_lt.len() >= t.len() && po_lt.as_bytes()[..t.len()].eq_ignore_ascii_case(t.as_bytes())
        });
        let Some(tag) = tag else {
            szukaj = start + 1;
            continue;
        };
        let Some(gt_rel) = po_lt.find('>') else {
            szukaj = start + 1;
            continue;
        };
        let koniec_otwarcia = start + 1 + gt_rel + 1;
        let zamykajacy = format!("</{tag}>");
        if let Some(po) = znajdz_bez_wielkosci(&html[koniec_otwarcia..], &zamykajacy) {
            wynik.push_str(&html[kursor..start]);
            wynik.push(' ');
            kursor = koniec_otwarcia + po + zamykajacy.len();
            szukaj = kursor;
        } else {
            szukaj = start + 1;
        }
    }
    wynik.push_str(&html[kursor..]);
    wynik
}

fn na_markdown(html: &str, _url: &str) -> String {
    let body = usun_skrypty_markdown(html);
    let bez_tagow = TAG_RE.replace_all(&body, " ");
    let tekst = html_unescape(&bez_tagow);
    let puste = PUSTE_LINIE_RE.replace_all(&tekst, "\n\n");
    let spacje = SPACJE_RE.replace_all(&puste, " ");
    format!("{}\n", system::py_strip(&spacje))
}

// ------------------------------------------------------------------ limity i stan

fn stan_dir() -> Result<PathBuf, BladOst> {
    if let Ok(stan) = std::env::var("JARVO_OSTROZNA_STAN")
        && !stan.is_empty()
    {
        return Ok(system::pathlib(OsStr::new(&stan)));
    }
    if let Ok(dane) = std::env::var("JARVO_DATA_DIR")
        && !dane.is_empty()
    {
        return Ok(zlacz_wiele(
            &system::pathlib(OsStr::new(&dane)),
            &["state", "ostrozna"],
        ));
    }
    let dom = system::dom().map_err(|b| BladOst::Traceback {
        typ: "RuntimeError".to_owned(),
        tekst: b.to_string(),
    })?;
    Ok(zlacz_wiele(&dom, &[".cache", "jarvo-ostrozna"]))
}

#[derive(Debug)]
struct BlokadaPrzegladarki {
    #[cfg(unix)]
    plik: File,
    #[cfg(not(unix))]
    _zamek: przenosne::Blokada,
}

impl Drop for BlokadaPrzegladarki {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // SAFETY: deskryptor otwartego pliku blokady; zwolnienie blokady ignoruje wynik.
            unsafe {
                libc::flock(self.plik.as_raw_fd(), libc::LOCK_UN);
            }
        }
    }
}

#[cfg(unix)]
fn zablokuj_nb(plik: &File) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    // SAFETY: deskryptor otwartego pliku blokady.
    let r = unsafe { libc::flock(plik.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if r == 0 {
        return Ok(());
    }
    Err(io::Error::last_os_error())
}

fn jedna_naraz(katalog: &Path, czekaj_s: f64) -> Result<BlokadaPrzegladarki, BladOst> {
    fs::create_dir_all(katalog).map_err(|e| inny_os(e, katalog))?;
    let lock_path = zlacz(katalog, "przegladarka.lock");
    let koniec = Instant::now() + Duration::from_secs_f64(czekaj_s.max(0.0));
    #[cfg(unix)]
    {
        let plik = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&lock_path)
            .map_err(|e| inny_os(e, &lock_path))?;
        loop {
            match zablokuj_nb(&plik) {
                Ok(()) => return Ok(BlokadaPrzegladarki { plik }),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {
                    if Instant::now() >= koniec {
                        return Err(BladOst::Limit(format!(
                            "przeglądarka zajęta przez inne zadanie dłużej niż {} s; spróbuj później",
                            czekaj_s as i64
                        )));
                    }
                    let _ = proces::spij::<()>(1.0);
                }
                Err(e) => return Err(inny_os(e, &lock_path)),
            }
        }
    }
    #[cfg(not(unix))]
    {
        fs::write(&lock_path, b"").map_err(|e| inny_os(e, &lock_path))?;
        loop {
            let zamek = przenosne::Zamek::new(&lock_path, false);
            let mut przerwanie = || -> io::Result<()> { Ok(()) };
            match zamek.zajmij(&mut przerwanie) {
                Ok(blokada) => {
                    return Ok(BlokadaPrzegladarki { _zamek: blokada });
                }
                Err(b) if przenosne::zajety(&b) => {
                    if Instant::now() >= koniec {
                        return Err(BladOst::Limit(format!(
                            "przeglądarka zajęta przez inne zadanie dłużej niż {} s; spróbuj później",
                            czekaj_s as i64
                        )));
                    }
                    let _ = proces::spij::<()>(1.0);
                }
                Err(b) => return Err(BladOst::Inny(b.to_string())),
            }
        }
    }
}

fn wartosc_float(v: &Value) -> Result<f64, BladOst> {
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64().ok_or_else(|| {
            BladOst::Inny("unsupported operand type(s) for -: 'float' and 'int'".to_owned())
        }),
        inne => Err(BladOst::Inny(format!(
            "unsupported operand type(s) for -: 'float' and '{}'",
            typ_pythona(inne)
        ))),
    }
}

fn rezerwuj(host: &str, teraz: Option<f64>, katalog: &Path) -> Result<f64, BladOst> {
    let teraz = teraz.unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    });
    let plik = zlacz(katalog, "domeny.json");
    let stan = match przenosne_czytaj_tekst(&plik) {
        Some(tekst) => match serde_json::from_str::<Value>(&tekst) {
            Ok(v) => v,
            Err(_) => Value::Object(Map::new()),
        },
        None => Value::Object(Map::new()),
    };
    let mapa = match stan {
        Value::Object(m) => m,
        inne => {
            return Err(BladOst::Inny(format!(
                "'{}' object has no attribute 'items'",
                typ_pythona(&inne)
            )));
        }
    };
    let mut nowy = Map::new();
    for (h, ts) in mapa {
        if let Value::Array(lista) = ts {
            let mut filtr = Vec::new();
            for t in lista {
                let liczba = wartosc_float(&t)?;
                if teraz - liczba < 86400.0 {
                    filtr.push(t);
                }
            }
            nowy.insert(h, Value::Array(filtr));
        }
    }
    let wizyty = match nowy.get(host).cloned() {
        Some(Value::Array(lista)) => lista,
        _ => Vec::new(),
    };
    let mut pary: Vec<(f64, Value)> = Vec::new();
    for t in wizyty {
        let liczba = wartosc_float(&t)?;
        pary.push((liczba, t));
    }
    pary.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    if pary.len() >= DZIENNIE {
        return Err(BladOst::Limit(format!(
            "{host}: {DZIENNIE} stron na dobę już przeczytane tą przeglądarką; zgłoś to zamiast szukać innej drogi"
        )));
    }
    let start = match pary.last() {
        Some((ostatni, _)) => teraz.max(ostatni + ODSTEP_S),
        None => teraz,
    };
    let mut nowe_wizyty: Vec<Value> = pary.into_iter().map(|(_, v)| v).collect();
    let start_v = serde_json::Number::from_f64(start).unwrap_or_else(|| serde_json::Number::from(0));
    nowe_wizyty.push(Value::Number(start_v));
    nowy.insert(host.to_owned(), Value::Array(nowe_wizyty));
    fs::create_dir_all(katalog).map_err(|e| inny_os(e, katalog))?;
    let tmp = zlacz(katalog, "domeny.tmp");
    let do_zapisu: Map<String, Value> = nowy.into_iter().filter(|(_, v)| prawdziwa(v)).collect();
    let mut tekst = dumps(&Value::Object(do_zapisu), true, false, None);
    if cfg!(windows) {
        tekst = tekst.replace('\n', "\r\n");
    }
    fs::write(&tmp, tekst.as_bytes()).map_err(|e| inny_os(e, &tmp))?;
    fs::rename(&tmp, &plik).map_err(|e| inny_os2(e, &tmp, &plik))?;
    Ok(start - teraz)
}

fn przenosne_czytaj_tekst(p: &Path) -> Option<String> {
    przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10).ok()
}

// ------------------------------------------------------------------ instalacja przy użyciu

#[derive(Debug, Clone)]
struct Kontekst {
    u: Uklad,
    app: PathBuf,
}

struct SasiedziOstrozna;

impl Sasiedzi<BladOperacji> for SasiedziOstrozna {
    fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), BladOperacji> {
        przenosne::zapisz_atomowo(cel, tekst.as_bytes(), None, 20).map_err(BladOperacji::Rdzen)
    }

    fn ustawienia(&mut self) -> Result<Vec<String>, BladOperacji> {
        Ok(instalator::USTAWIENIA.iter().map(|s| (*s).to_owned()).collect())
    }

    #[allow(clippy::too_many_arguments)]
    fn zainstaluj_venv(
        &mut self,
        u: &Uklad,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
        log: &mut dyn FnMut(&str) -> Result<(), BladOperacji>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Value, bool), BladOperacji> {
        venvy::zainstaluj::<BladOperacji>(u, app, nazwa, wpis, uv, python, log, przerwanie)
    }
}

fn przy_uzyciu_kontekst() -> Result<Option<Kontekst>, BladOst> {
    let Some(korzen_os) = std::env::var_os("JARVO_ROOT").filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let korzen = system::pathlib(&korzen_os);
    let biezace = zlacz_wiele(&korzen, &["program", "current.json"]);
    if !biezace.is_file() {
        return Ok(None);
    }
    let sciezka_app = match std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        Some(repo) => repo.to_string_lossy().into_owned(),
        None => {
            let Ok(tekst) = przenosne::czytaj_tekst(&biezace, Kodowanie::Utf8Sig, 10) else {
                return Ok(None);
            };
            let Ok(dane) = serde_json::from_str::<Value>(&tekst) else {
                return Ok(None);
            };
            let Value::Object(mapa) = dane else {
                return Ok(None);
            };
            match mapa.get("app") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => String::new(),
            }
        }
    };
    if !system::isabs(OsStr::new(&sciezka_app)) {
        return Ok(None);
    }
    let app = system::pathlib(OsStr::new(&sciezka_app));
    if !zlacz_wiele(&app, &["jarvo", "przy_uzyciu.py"]).is_file() {
        return Ok(None);
    }
    let mut env: HashMap<String, OsString> = HashMap::new();
    env.insert("JARVO_ROOT".to_owned(), korzen_os);
    let u = przy_uzyciu::uklad(&env).map_err(|b| BladOst::Inny(b.to_string()))?;
    Ok(Some(Kontekst { u, app }))
}

fn narzedzie_camoufox(k: &Kontekst) -> Result<Value, BladOst> {
    let mut log = |tekst: &str| -> Result<(), BladOperacji> {
        let mut err = io::stderr().lock();
        writeln!(err, "{tekst}").map_err(|e| BladOperacji::Rdzen(Blad::bez_sciezki(e)))?;
        err.flush().map_err(|e| BladOperacji::Rdzen(Blad::bez_sciezki(e)))
    };
    let mut wyjscie = pobieracz::Stderr;
    let mut sasiedzi = SasiedziOstrozna;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let zadanie = przy_uzyciu::Zadanie {
        u: &k.u,
        nazwa: "camoufox",
        app: None,
        platforma: None,
        app_domyslny: &k.app,
        pasek: true,
    };
    match przy_uzyciu::narzedzie::<BladOperacji, SasiedziOstrozna>(
        &zadanie,
        &mut log,
        &mut wyjscie,
        &mut sasiedzi,
        &mut przerwanie,
    ) {
        Ok(wpis) => Ok(wpis),
        Err(BladOperacji::PrzyUzyciu(b)) => Err(BladOst::BrakPaczki(format!("Camoufox: {b}"))),
        Err(BladOperacji::Rdzen(b)) => Err(BladOst::Inny(b.to_string())),
    }
}

fn katalog_paczki(exe: Option<&str>, exe_global: &str) -> PathBuf {
    let wybrane = exe.filter(|s| !s.is_empty()).unwrap_or(exe_global);
    let p = if wybrane.is_empty() {
        PathBuf::from(".")
    } else {
        system::pathlib(OsStr::new(wybrane))
    };
    let katalog = rodzic_pathlib(&p);
    if nazwa_path(&katalog) == "MacOS" {
        let zasoby = zlacz(&rodzic_pathlib(&katalog), "Resources");
        if zasoby.is_dir() {
            return zasoby;
        }
    }
    katalog
}

fn wersja_firefoksa(katalog: Option<&Path>, exe_global: &str) -> Result<i64, BladOst> {
    let kat = match katalog {
        Some(k) => system::pathlib(k.as_os_str()),
        None => katalog_paczki(None, exe_global),
    };
    let ini = zlacz(&kat, "application.ini");
    let dane = fs::read(&ini).map_err(|e| inny_os(e, &ini))?;
    let tekst = String::from_utf8_lossy(&dane);
    let tekst = przenosne::nowe_linie(&tekst);
    let Some(caps) = WERSJA_INI_RE.captures(&tekst) else {
        return Err(BladOst::Inny(format!(
            "{}: brak wersji przeglądarki",
            tekst_sciezki(&ini)
        )));
    };
    let n = caps.get(1).and_then(|m| m.as_str().parse::<i64>().ok()).unwrap_or(0);
    Ok(n)
}

fn pliki_paczki() -> &'static [&'static str] {
    match SYSTEM {
        "windows" | "macos" => &["application.ini", "properties.json"],
        _ => &[
            "fontconfig/linux/fonts.conf",
            "fonts/groups.json",
            "fonts/L",
            "properties.json",
        ],
    }
}

fn os_access_x(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        match fs::metadata(p) {
            Ok(m) => m.is_file() && (m.permissions().mode() & 0o111 != 0),
            Err(_) => false,
        }
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}

fn ma_pakiet_w_site_packages(sp: &Path) -> bool {
    sp.join("camoufox").is_dir() || sp.join("camoufox.py").is_file()
}

fn ma_camoufox_w_lib(lib: &Path) -> bool {
    let Ok(rd) = fs::read_dir(lib) else {
        return false;
    };
    for wpis in rd.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if !nazwa.starts_with("python") {
            continue;
        }
        for sp in ["site-packages", "dist-packages"] {
            if ma_pakiet_w_site_packages(&zlacz(&wpis.path(), sp)) {
                return true;
            }
        }
    }
    false
}

fn ma_camoufox_w_python(python: &Path) -> bool {
    let venv = rodzic_pathlib(&rodzic_pathlib(python));
    if ma_camoufox_w_lib(&zlacz(&venv, "lib")) {
        return true;
    }
    ma_pakiet_w_site_packages(&zlacz_wiele(&venv, &["Lib", "site-packages"]))
}

fn ma_camoufox() -> bool {
    if let Ok(dom) = system::dom() {
        #[cfg(unix)]
        {
            if ma_camoufox_w_lib(&zlacz_wiele(&dom, &[".local", "lib"])) {
                return true;
            }
        }
        #[cfg(windows)]
        {
            if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty())
                && let Ok(rd) = fs::read_dir(zlacz(&PathBuf::from(appdata), "Python"))
            {
                for wpis in rd.flatten() {
                    if ma_pakiet_w_site_packages(&zlacz(&wpis.path(), "site-packages")) {
                        return true;
                    }
                }
            }
        }
    }
    for zmienna in ["JARVO_HERMES_PYTHON", "JARVO_TOOLS_PYTHON"] {
        if let Some(py) = std::env::var_os(zmienna).filter(|v| !v.is_empty())
            && ma_camoufox_w_python(&system::pathlib(&py))
        {
            return true;
        }
    }
    if let Some(root) = std::env::var_os("JARVO_ROOT").filter(|v| !v.is_empty()) {
        let r = system::pathlib(&root);
        for baza in [
            zlacz(&r, "venvs"),
            zlacz_wiele(&r, &["program", "venvs"]),
        ] {
            if let Ok(rd) = fs::read_dir(&baza) {
                for wpis in rd.flatten() {
                    if ma_camoufox_w_lib(&zlacz(&wpis.path(), "lib")) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn ma_sync_api_w_lib(lib: &Path) -> bool {
    let Ok(rd) = fs::read_dir(lib) else {
        return false;
    };
    for wpis in rd.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if !nazwa.starts_with("python") {
            continue;
        }
        for sp in ["site-packages", "dist-packages"] {
            let pkg = zlacz_wiele(&wpis.path(), &[sp, "camoufox"]);
            if pkg.join("sync_api.py").is_file() || pkg.join("sync_api").is_dir() {
                return true;
            }
        }
    }
    false
}

fn ma_sync_w_python(python: &Path) -> bool {
    let venv = rodzic_pathlib(&rodzic_pathlib(python));
    if ma_sync_api_w_lib(&zlacz(&venv, "lib")) {
        return true;
    }
    let pkg = zlacz_wiele(&venv, &["Lib", "site-packages", "camoufox"]);
    pkg.join("sync_api.py").is_file() || pkg.join("sync_api").is_dir()
}

fn ma_sync_api() -> bool {
    if let Ok(dom) = system::dom() {
        #[cfg(unix)]
        {
            if ma_sync_api_w_lib(&zlacz_wiele(&dom, &[".local", "lib"])) {
                return true;
            }
        }
        #[cfg(windows)]
        {
            if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty())
                && let Ok(rd) = fs::read_dir(zlacz(&PathBuf::from(appdata), "Python"))
            {
                for wpis in rd.flatten() {
                    let pkg = zlacz(&wpis.path(), "site-packages").join("camoufox");
                    if pkg.join("sync_api.py").is_file() || pkg.join("sync_api").is_dir() {
                        return true;
                    }
                }
            }
        }
    }
    for zmienna in ["JARVO_HERMES_PYTHON", "JARVO_TOOLS_PYTHON"] {
        if let Some(py) = std::env::var_os(zmienna).filter(|v| !v.is_empty())
            && ma_sync_w_python(&system::pathlib(&py))
        {
            return true;
        }
    }
    if let Some(root) = std::env::var_os("JARVO_ROOT").filter(|v| !v.is_empty()) {
        let r = system::pathlib(&root);
        for baza in [
            zlacz(&r, "venvs"),
            zlacz_wiele(&r, &["program", "venvs"]),
        ] {
            if let Ok(rd) = fs::read_dir(&baza) {
                for wpis in rd.flatten() {
                    if ma_sync_api_w_lib(&zlacz(&wpis.path(), "lib")) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn srodowisko_przegladarki(dom: &Path) -> Result<Vec<(String, String)>, BladOst> {
    let mut env: Vec<(String, String)> = Vec::new();
    for k in ZMIENNE_PRZEGLADARKI {
        if let Some(v) = std::env::var_os(k)
            && !v.is_empty()
        {
            env.push((k.to_owned(), v.to_string_lossy().into_owned()));
        }
    }
    env.push(("HOME".to_owned(), tekst_sciezki(dom)));
    env.push(("XDG_CACHE_HOME".to_owned(), tekst_sciezki(&zlacz(dom, ".cache"))));
    if cfg!(windows) {
        for k in ZMIENNE_WINDOWS {
            if let Some(v) = std::env::var_os(k)
                && !v.is_empty()
            {
                env.push((k.to_owned(), v.to_string_lossy().into_owned()));
            }
        }
        for (zmienna, rel) in KATALOGI_WINDOWS {
            let p = zlacz(dom, rel);
            fs::create_dir_all(&p).map_err(|e| inny_os(e, &p))?;
            env.push((zmienna.to_owned(), tekst_sciezki(&p)));
        }
    }
    Ok(env)
}

struct StanGlowny {
    exe: String,
    stan: PathBuf,
}

impl StanGlowny {
    fn nowy() -> Result<Self, BladOst> {
        let exe = std::env::var("JARVO_CAMOUFOX").unwrap_or_default();
        let stan = stan_dir()?;
        Ok(StanGlowny { exe, stan })
    }

    fn jest_paczka(&self) -> bool {
        !self.exe.is_empty() && Path::new(&self.exe).is_file()
    }

    fn katalog_paczki(&self, exe: Option<&str>) -> PathBuf {
        katalog_paczki(exe, &self.exe)
    }

    fn zapewnij_paczke(&mut self, instaluj: bool) -> Result<(), BladOst> {
        if self.jest_paczka() {
            return Ok(());
        }
        let Some(k) = przy_uzyciu_kontekst()? else {
            return Ok(());
        };
        let gotowe = przy_uzyciu::gotowe_narzedzie(&k.u, "camoufox", None, None, &k.app).map_err(|b| match b {
            BladOperacji::PrzyUzyciu(p) => BladOst::Inny(p.to_string()),
            BladOperacji::Rdzen(b) => BladOst::Inny(b.to_string()),
        })?;
        let wpis = match gotowe {
            Some(w) => Some(w),
            None if instaluj => Some(narzedzie_camoufox(&k)?),
            None => None,
        };
        if let Some(Value::Object(mapa)) = wpis
            && let Some(Value::Object(env)) = mapa.get("env")
            && let Some(v) = env.get("JARVO_CAMOUFOX")
            && prawdziwa(v)
        {
            self.exe = match v {
                Value::String(s) => s.clone(),
                inne => tekst_pythona(inne),
            };
        }
        Ok(())
    }

    fn sprawdz(&mut self) -> Result<i32, BladOst> {
        self.zapewnij_paczke(false)?;
        let ma = ma_camoufox();
        if !self.jest_paczka() && ma && przy_uzyciu_kontekst()?.is_some() {
            wypisz_stdout(
                "✓ Camoufox jeszcze niepobrany: pobierze się sam przy pierwszej stronie (ok. 1,3 GB, z sumą z manifestu)\n",
            );
            return Ok(0);
        }
        let mut braki: Vec<String> = Vec::new();
        if !ma {
            braki.push("pakiet camoufox (Python narzędzi Jarva)".to_owned());
        }
        let katalog = self.katalog_paczki(None);
        if !self.jest_paczka() || !os_access_x(Path::new(&self.exe)) {
            braki.push(format!("binarka {}", self.exe));
        }
        for &p in pliki_paczki() {
            let sciezka = zlacz(&katalog, p);
            if !sciezka.exists() {
                braki.push(tekst_sciezki(&sciezka));
            }
        }
        if !braki.is_empty() {
            wypisz_stderr(&format!("✗ brak: {}\n", braki.join(", ")));
            if !self.jest_paczka() {
                wypisz_stderr(&format!("  {BRAK_PACZKI}\n"));
            }
            return Ok(1);
        }
        wypisz_stdout(&format!(
            "✓ Camoufox gotowy: {} (odcisk: {SYSTEM})\n",
            self.exe
        ));
        Ok(0)
    }

    fn znajdz_chrome(&self) -> Option<String> {
        if let Some(p) = crate::audit::chrome_path()
            && Path::new(&p).is_file()
        {
            return Some(p);
        }
        let mut ktory = |nazwa: &str, path: Option<&OsStr>| -> Result<Option<OsString>, Blad> {
            Ok(system::ktory(OsStr::new(nazwa), path))
        };
        let mut istnieje = |p: &OsStr| -> Result<bool, Blad> { Ok(Path::new(p).is_file()) };
        match jarvo_rdzen::chrome::znajdz(&Proces, None, &mut ktory, &mut istnieje, None) {
            Ok(Some(p)) => Some(p.to_string_lossy().into_owned()),
            _ => None,
        }
    }

    fn otworz(&mut self, zrzut: bool) -> Result<Przegladarka, BladOst> {
        self.zapewnij_paczke(true)?;
        if !self.jest_paczka() {
            return Err(BladOst::BrakPaczki(BRAK_PACZKI.to_owned()));
        }
        let dom = zlacz(&self.stan, "dom");
        fs::create_dir_all(&dom).map_err(|e| inny_os(e, &dom))?;
        if !ma_camoufox() || !ma_sync_api() {
            return Err(BladOst::ImportError);
        }
        let env = srodowisko_przegladarki(&dom)?;
        let _wersja = wersja_firefoksa(None, &self.exe)?;
        let chrome = self
            .znajdz_chrome()
            .ok_or_else(|| BladOst::Inny(crate::audit::brak_chrome()))?;
        Przegladarka::uruchom(&chrome, &dom, &env, zrzut).map_err(BladOst::Inny)
    }
}

// ------------------------------------------------------------------ CDP przez WebSocket

struct Ws {
    strumien: TcpStream,
    bufor: Vec<u8>,
    fragmenty: Vec<u8>,
    frag_opcode: u8,
}

impl Ws {
    fn polacz(host: &str, port: u16, sciezka: &str) -> Result<Ws, String> {
        let mut s = TcpStream::connect((host, port)).map_err(|e| format!("nie połączę z przeglądarką: {e}"))?;
        let _ = s.set_nodelay(true);
        s.set_read_timeout(Some(Duration::from_millis(50)))
            .map_err(|e| e.to_string())?;
        s.set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| e.to_string())?;
        let mut losowe = [0u8; 16];
        let _ = getrandom::getrandom(&mut losowe);
        let klucz = BASE64.encode(losowe);
        let zapytanie = format!(
            "GET {sciezka} HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
Sec-WebSocket-Key: {klucz}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        s.write_all(zapytanie.as_bytes()).map_err(|e| e.to_string())?;
        let mut naglowki = Vec::new();
        let mut tmp = [0u8; 1024];
        let deadline = Instant::now() + Duration::from_secs(10);
        while !naglowki.windows(4).any(|w| w == b"\r\n\r\n") {
            if Instant::now() >= deadline {
                return Err("przeglądarka nie odpowiedziała na WebSocket".to_owned());
            }
            match s.read(&mut tmp) {
                Ok(0) => return Err("przeglądarka zamknęła połączenie WebSocket".to_owned()),
                Ok(n) => naglowki.extend_from_slice(&tmp[..n]),
                Err(e) if przerwany_odczyt(&e) => continue,
                Err(e) => return Err(e.to_string()),
            }
            if naglowki.len() > 64 * 1024 {
                return Err("za duża odpowiedź WebSocket".to_owned());
            }
        }
        let pozycja = naglowki.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(0);
        let koniec = pozycja + 4;
        let naglowek = String::from_utf8_lossy(&naglowki[..pozycja]);
        let pierwsza = naglowek.lines().next().unwrap_or("");
        if !pierwsza.contains(" 101") {
            return Err(format!("przeglądarka odrzuciła WebSocket: {pierwsza}"));
        }
        Ok(Ws {
            strumien: s,
            bufor: naglowki[koniec..].to_vec(),
            fragmenty: Vec::new(),
            frag_opcode: 0,
        })
    }

    fn wyslij_ramke(&mut self, opcode: u8, dane: &[u8]) -> Result<(), String> {
        let mut ramka = Vec::with_capacity(dane.len() + 14);
        ramka.push(0x80 | (opcode & 0x0f));
        let dl = dane.len();
        if dl < 126 {
            ramka.push(0x80 | dl as u8);
        } else if dl <= 0xffff {
            ramka.push(0x80 | 126);
            ramka.extend_from_slice(&(dl as u16).to_be_bytes());
        } else {
            ramka.push(0x80 | 127);
            ramka.extend_from_slice(&(dl as u64).to_be_bytes());
        }
        let mut maska = [0u8; 4];
        let _ = getrandom::getrandom(&mut maska);
        ramka.extend_from_slice(&maska);
        for (i, b) in dane.iter().enumerate() {
            ramka.push(b ^ maska[i % 4]);
        }
        self.strumien.write_all(&ramka).map_err(|e| e.to_string())
    }

    fn wyslij_tekst(&mut self, tekst: &str) -> Result<(), String> {
        self.wyslij_ramke(0x1, tekst.as_bytes())
    }

    fn sprobuj_ramke(&mut self) -> Result<Option<(bool, u8, Vec<u8>)>, String> {
        if self.bufor.len() < 2 {
            return Ok(None);
        }
        let fin = self.bufor[0] & 0x80 != 0;
        let opcode = self.bufor[0] & 0x0f;
        let maskowana = self.bufor[1] & 0x80 != 0;
        let mut len = (self.bufor[1] & 0x7f) as usize;
        let mut poz = 2usize;
        if len == 126 {
            if self.bufor.len() < 4 {
                return Ok(None);
            }
            len = u16::from_be_bytes([self.bufor[2], self.bufor[3]]) as usize;
            poz = 4;
        } else if len == 127 {
            if self.bufor.len() < 10 {
                return Ok(None);
            }
            let mut arr = [0u8; 8];
            arr.copy_from_slice(&self.bufor[2..10]);
            let l64 = u64::from_be_bytes(arr);
            if l64 > 64 * 1024 * 1024 {
                return Err("za duża ramka WebSocket".to_owned());
            }
            len = l64 as usize;
            poz = 10;
        }
        let klucz = if maskowana {
            if self.bufor.len() < poz + 4 {
                return Ok(None);
            }
            let mut k = [0u8; 4];
            k.copy_from_slice(&self.bufor[poz..poz + 4]);
            poz += 4;
            Some(k)
        } else {
            None
        };
        if self.bufor.len() < poz + len {
            return Ok(None);
        }
        let mut dane = self.bufor[poz..poz + len].to_vec();
        if let Some(k) = klucz {
            for (i, x) in dane.iter_mut().enumerate() {
                *x ^= k[i % 4];
            }
        }
        self.bufor.drain(..(poz + len));
        Ok(Some((fin, opcode, dane)))
    }

    fn czytaj_wiadomosc(&mut self, deadline: Option<Instant>) -> Result<Option<String>, String> {
        loop {
            if let Some((fin, opcode, dane)) = self.sprobuj_ramke()? {
                match opcode {
                    0x9 => {
                        self.wyslij_ramke(0xA, &dane)?;
                        continue;
                    }
                    0xA => continue,
                    0x8 => return Err("przeglądarka zamknęła połączenie".to_owned()),
                    0x1 | 0x2 => {
                        if fin {
                            return Ok(Some(String::from_utf8_lossy(&dane).into_owned()));
                        }
                        self.fragmenty = dane;
                        self.frag_opcode = opcode;
                        continue;
                    }
                    0x0 => {
                        if self.frag_opcode == 0 {
                            return Err("nieoczekiwana ramka kontynuacji".to_owned());
                        }
                        self.fragmenty.extend_from_slice(&dane);
                        if fin {
                            let tekst = String::from_utf8_lossy(&self.fragmenty).into_owned();
                            self.fragmenty.clear();
                            self.frag_opcode = 0;
                            return Ok(Some(tekst));
                        }
                        continue;
                    }
                    _ => continue,
                }
            }
            let limit = match deadline {
                Some(d) => {
                    let teraz = Instant::now();
                    if teraz >= d {
                        return Ok(None);
                    }
                    (d - teraz).min(Duration::from_millis(50))
                }
                None => Duration::from_millis(50),
            };
            self.strumien.set_read_timeout(Some(limit)).map_err(|e| e.to_string())?;
            let mut tmp = [0u8; 8192];
            match self.strumien.read(&mut tmp) {
                Ok(0) => return Err("przeglądarka zamknęła połączenie".to_owned()),
                Ok(n) => self.bufor.extend_from_slice(&tmp[..n]),
                Err(e) if przerwany_odczyt(&e) => {
                    if let Some(d) = deadline
                        && Instant::now() >= d
                    {
                        return Ok(None);
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

fn http_lokalne(port: u16, metoda: &str, sciezka: &str) -> Result<String, String> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
    s.set_write_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
    let zap = format!("{metoda} {sciezka} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    s.write_all(zap.as_bytes()).map_err(|e| e.to_string())?;
    let mut dane = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        match s.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                dane.extend_from_slice(&tmp[..n]);
                if dane.len() > 32 * 1024 * 1024 {
                    return Err("za duża odpowiedź HTTP".to_owned());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => break,
            Err(e) => return Err(e.to_string()),
        }
    }
    let Some(pos) = dane.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Err("niepełna odpowiedź HTTP".to_owned());
    };
    let naglowek = String::from_utf8_lossy(&dane[..pos]);
    let pierwsza = naglowek.lines().next().unwrap_or("");
    if !pierwsza.contains(" 200") {
        return Err(format!("HTTP przeglądarki: {pierwsza}"));
    }
    Ok(String::from_utf8_lossy(&dane[pos + 4..]).into_owned())
}

struct Przegladarka {
    dziecko: Child,
    profil: PathBuf,
    ws: Ws,
    next_id: u64,
    main_frame: String,
    kod: Option<i64>,
    request_id: Option<String>,
    url: String,
    zaladowano: bool,
    aktywne: HashSet<String>,
    zmiana_nawigacji: bool,
}

impl Drop for Przegladarka {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            let pid = self.dziecko.id() as libc::pid_t;
            // SAFETY: proces potomny jest liderem własnej grupy procesów (process_group(0)).
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
        }
        let _ = self.dziecko.kill();
        let _ = self.dziecko.wait();
        for _ in 0..5 {
            if fs::remove_dir_all(&self.profil).is_ok() {
                break;
            }
            let _ = proces::spij::<()>(0.02);
        }
    }
}

impl Przegladarka {
    fn uruchom(chrome: &str, dom: &Path, env: &[(String, String)], zrzut: bool) -> Result<Przegladarka, String> {
        static LICZNIK: AtomicU64 = AtomicU64::new(0);
        let nr = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let czas = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let profil = zlacz(
            dom,
            &format!("chrome-{}-{}-{nr}", std::process::id(), czas),
        );
        fs::create_dir(&profil).map_err(|e| Blad::systemu(e, &profil).to_string())?;
        let mut cmd = Command::new(chrome);
        cmd.arg("--headless=new")
            .arg(format!("--user-data-dir={}", tekst_sciezki(&profil)))
            .arg("--remote-debugging-port=0")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-extensions")
            .arg("--disable-background-networking")
            .arg("--disable-component-update")
            .arg("--disable-sync")
            .arg("--disable-default-apps")
            .arg("--disable-features=Translate,MediaRouter,OptimizationHints")
            .arg("--disable-blink-features=AutomationControlled")
            .arg("--disable-gpu")
            .arg("--lang=pl-PL")
            .arg("--accept-lang=pl-PL");
        if !zrzut {
            cmd.arg("--blink-settings=imagesEnabled=false");
        }
        if crate::audit::bez_piaskownicy(None) {
            cmd.arg("--no-sandbox");
        }
        cmd.arg("about:blank");
        cmd.env_clear();
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut dziecko = match cmd.spawn() {
            Ok(d) => d,
            Err(e) => {
                let _ = fs::remove_dir_all(&profil);
                return Err(Blad::systemu(e, Path::new(chrome)).to_string());
            }
        };
        let plik_portu = zlacz(&profil, "DevToolsActivePort");
        let start = Instant::now();
        let limit = Duration::from_secs(30);
        let mut port: Option<u16> = None;
        loop {
            if port.is_some() {
                break;
            }
            match dziecko.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {}
                Err(e) => {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    let _ = fs::remove_dir_all(&profil);
                    return Err(Blad::systemu(e, Path::new(chrome)).to_string());
                }
            }
            if start.elapsed() >= limit {
                break;
            }
            if let Ok(tekst) = fs::read_to_string(&plik_portu)
                && let Some(pierwsza) = tekst.lines().next()
            {
                let p = system::py_strip(pierwsza);
                if !p.is_empty()
                    && p.chars().all(|c| c.is_ascii_digit())
                    && let Ok(n) = p.parse::<u16>()
                {
                    port = Some(n);
                }
            }
            if port.is_none() {
                let _ = proces::spij::<()>(0.005);
            }
        }
        let Some(port) = port else {
            let _ = dziecko.kill();
            let _ = dziecko.wait();
            let _ = fs::remove_dir_all(&profil);
            return Err(format!("Google Chrome ({chrome}) nie otworzył portu DevTools w 30 s"));
        };
        let start_http = Instant::now();
        let lista = loop {
            match http_lokalne(port, "GET", "/json/list") {
                Ok(t) => break t,
                Err(e) => {
                    if start_http.elapsed() >= Duration::from_secs(2) {
                        let _ = dziecko.kill();
                        let _ = dziecko.wait();
                        let _ = fs::remove_dir_all(&profil);
                        return Err(e);
                    }
                    let _ = proces::spij::<()>(0.01);
                }
            }
        };
        let wartosc: Value = match serde_json::from_str(&lista) {
            Ok(v) => v,
            Err(e) => {
                let _ = dziecko.kill();
                let _ = dziecko.wait();
                let _ = fs::remove_dir_all(&profil);
                return Err(format!("zły JSON z przeglądarki: {e}"));
            }
        };
        let target = wartosc.as_array().and_then(|a| {
            a.iter()
                .find(|x| x.get("type").and_then(Value::as_str) == Some("page"))
                .or_else(|| a.first())
        });
        let Some(ws_url) = target
            .and_then(|t| t.get("webSocketDebuggerUrl"))
            .and_then(Value::as_str)
        else {
            let _ = dziecko.kill();
            let _ = dziecko.wait();
            let _ = fs::remove_dir_all(&profil);
            return Err("przeglądarka nie podała adresu WebSocket".to_owned());
        };
        let Some(reszta) = ws_url.strip_prefix("ws://") else {
            let _ = dziecko.kill();
            let _ = dziecko.wait();
            let _ = fs::remove_dir_all(&profil);
            return Err(format!("nieznany adres WebSocket: {ws_url}"));
        };
        let (hostport, sciezka) = match reszta.find('/') {
            Some(i) => (&reszta[..i], &reszta[i..]),
            None => (reszta, "/"),
        };
        let (ws_host, ws_port) = match hostport.rsplit_once(':') {
            Some((h, p)) => match p.parse::<u16>() {
                Ok(n) => (h, n),
                Err(_) => {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    let _ = fs::remove_dir_all(&profil);
                    return Err(format!("zły port WebSocket: {ws_url}"));
                }
            },
            None => (hostport, port),
        };
        let ws = match Ws::polacz(ws_host, ws_port, sciezka) {
            Ok(w) => w,
            Err(e) => {
                let _ = dziecko.kill();
                let _ = dziecko.wait();
                let _ = fs::remove_dir_all(&profil);
                return Err(e);
            }
        };
        let mut p = Przegladarka {
            dziecko,
            profil,
            ws,
            next_id: 1,
            main_frame: String::new(),
            kod: None,
            request_id: None,
            url: String::new(),
            zaladowano: false,
            aktywne: HashSet::new(),
            zmiana_nawigacji: false,
        };
        p.wyslij_do("Page.enable", json!({}), 10_000)?;
        p.wyslij_do("Network.enable", json!({}), 10_000)?;
        p.wyslij_do("Runtime.enable", json!({}), 10_000)?;
        if let Ok(tree) = p.wyslij_do("Page.getFrameTree", json!({}), 10_000)
            && let Some(id) = tree
                .get("frameTree")
                .and_then(|x| x.get("frame"))
                .and_then(|x| x.get("id"))
                .and_then(Value::as_str)
        {
            p.main_frame = id.to_owned();
        }
        Ok(p)
    }

    fn obsluz(&mut self, v: &Value) {
        let Some(metoda) = v.get("method").and_then(Value::as_str) else {
            return;
        };
        let params = v.get("params").cloned().unwrap_or(Value::Null);
        match metoda {
            "Network.responseReceived" => {
                let typ = params.get("type").and_then(Value::as_str);
                let frame = params.get("frameId").and_then(Value::as_str);
                if typ == Some("Document")
                    && (self.main_frame.is_empty() || frame == Some(self.main_frame.as_str()))
                {
                    if let Some(kod) = params
                        .get("response")
                        .and_then(|r| r.get("status"))
                        .and_then(Value::as_i64)
                    {
                        self.kod = Some(kod);
                        self.zmiana_nawigacji = true;
                    }
                    if let Some(rid) = params.get("requestId").and_then(Value::as_str) {
                        self.request_id = Some(rid.to_owned());
                    }
                    if let Some(url) = params
                        .get("response")
                        .and_then(|r| r.get("url"))
                        .and_then(Value::as_str)
                    {
                        self.url = url.to_owned();
                    }
                }
            }
            "Network.requestWillBeSent" => {
                if let Some(rid) = params.get("requestId").and_then(Value::as_str) {
                    self.aktywne.insert(rid.to_owned());
                }
            }
            "Network.loadingFinished" | "Network.loadingFailed" => {
                if let Some(rid) = params.get("requestId").and_then(Value::as_str) {
                    self.aktywne.remove(rid);
                }
            }
            "Page.loadEventFired" => {
                self.zaladowano = true;
            }
            "Page.frameNavigated" => {
                if let Some(frame) = params.get("frame")
                    && frame.get("parentId").is_none_or(Value::is_null)
                {
                    if self.main_frame.is_empty()
                        && let Some(id) = frame.get("id").and_then(Value::as_str)
                    {
                        self.main_frame = id.to_owned();
                    }
                    if let Some(url) = frame.get("url").and_then(Value::as_str) {
                        self.url = url.to_owned();
                    }
                    self.zmiana_nawigacji = true;
                }
            }
            _ => {}
        }
    }

    fn wyslij_do(&mut self, metoda: &str, params: Value, timeout_ms: u64) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let wiadomosc = json!({"id": id, "method": metoda, "params": params});
        self.ws.wyslij_tekst(&dumps(&wiadomosc, false, false, None))?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(1));
        loop {
            let Some(tekst) = self.ws.czytaj_wiadomosc(Some(deadline))? else {
                return Err(format!("page: Timeout {timeout_ms}ms exceeded."));
            };
            let v: Value = serde_json::from_str(&tekst).map_err(|e| format!("zły JSON CDP: {e}"))?;
            if v.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = v.get("error") {
                    let msg = err
                        .get("message")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| err.to_string());
                    return Err(msg);
                }
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
            if v.get("method").is_some() {
                self.obsluz(&v);
            }
        }
    }

    fn pompa(&mut self, do_kiedy: Instant) -> Result<(), String> {
        loop {
            let teraz = Instant::now();
            if teraz >= do_kiedy {
                return Ok(());
            }
            let krok = (do_kiedy - teraz).min(Duration::from_millis(50));
            match self.ws.czytaj_wiadomosc(Some(Instant::now() + krok))? {
                Some(tekst) => {
                    let v: Value = serde_json::from_str(&tekst).map_err(|e| e.to_string())?;
                    if v.get("method").is_some() {
                        self.obsluz(&v);
                    }
                }
                None => {}
            }
        }
    }

    fn goto(&mut self, url: &str, timeout_ms: u64) -> Result<Option<i64>, String> {
        self.kod = None;
        self.request_id = None;
        self.zaladowano = false;
        self.aktywne.clear();
        self.zmiana_nawigacji = false;
        self.url = url.to_owned();
        let wynik = self.wyslij_do("Page.navigate", json!({"url": url}), timeout_ms)?;
        if let Some(err) = wynik
            .get("errorText")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return Err(format!("page.goto: {err} at {url}"));
        }
        if self.main_frame.is_empty()
            && let Some(f) = wynik.get("frameId").and_then(Value::as_str)
        {
            self.main_frame = f.to_owned();
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(1));
        while !self.zaladowano {
            if Instant::now() >= deadline {
                return Err(format!("page.goto: Timeout {timeout_ms}ms exceeded."));
            }
            self.pompa((Instant::now() + Duration::from_millis(5)).min(deadline))?;
        }
        Ok(self.kod)
    }

    fn pobierz_tekst(&mut self) -> Result<String, String> {
        let Some(rid) = self.request_id.clone() else {
            return Ok(String::new());
        };
        let wynik = self.wyslij_do("Network.getResponseBody", json!({"requestId": rid}), TIMEOUT_MS)?;
        let body = wynik.get("body").and_then(Value::as_str).unwrap_or("").to_owned();
        let b64 = wynik
            .get("base64Encoded")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if b64 {
            let dane = BASE64.decode(body.as_bytes()).map_err(|e| e.to_string())?;
            Ok(String::from_utf8_lossy(&dane).into_owned())
        } else {
            Ok(body)
        }
    }

    fn poczekaj_networkidle(&mut self, timeout_ms: u64) {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            if self.zaladowano && self.aktywne.is_empty() {
                return;
            }
            if Instant::now() >= deadline {
                return;
            }
            if self
                .pompa((Instant::now() + Duration::from_millis(20)).min(deadline))
                .is_err()
            {
                return;
            }
        }
    }

    fn ocen(&mut self, wyrazenie: &str, timeout_ms: u64) -> Result<Value, String> {
        let wynik = self.wyslij_do(
            "Runtime.evaluate",
            json!({"expression": wyrazenie, "returnByValue": true, "awaitPromise": true}),
            timeout_ms,
        )?;
        if let Some(exc) = wynik.get("exceptionDetails") {
            let tekst = exc
                .get("exception")
                .and_then(|e| e.get("description"))
                .and_then(Value::as_str)
                .unwrap_or("błąd JavaScript");
            return Err(tekst.to_owned());
        }
        Ok(wynik
            .get("result")
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(Value::Null))
    }

    fn tytul(&mut self) -> Result<String, String> {
        let v = self.ocen(r#"document.title || """#, TIMEOUT_MS)?;
        Ok(v.as_str().unwrap_or("").to_owned())
    }

    fn zawartosc(&mut self) -> Result<String, String> {
        let v = self.ocen(
            "document.documentElement ? document.documentElement.outerHTML : \"\"",
            TIMEOUT_MS,
        )?;
        Ok(v.as_str().unwrap_or("").to_owned())
    }

    fn tekst_widoczny(&mut self) -> String {
        self.ocen("document.body ? document.body.innerText : \"\"", 5_000)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    fn stan_strony(&mut self) -> Result<(String, String, String), String> {
        let tytul = self.tytul()?;
        let html = self.zawartosc()?;
        let tekst = self.tekst_widoczny();
        Ok((tytul, tekst, html))
    }

    fn ma_logowanie(&mut self) -> bool {
        let js = "(function(){var e=document.querySelectorAll('input[type=password]');for(var i=0;i<e.length;i++){\
var r=e[i].getBoundingClientRect();var s=getComputedStyle(e[i]);if(r.width>0&&r.height>0&&s.visibility!=='hidden'&&s.display!=='none')return true;}return false;})()";
        self.ocen(js, TIMEOUT_MS)
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    fn url_koncowy(&mut self) -> String {
        self.ocen("location.href", TIMEOUT_MS)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.url.clone())
    }

    fn czekaj_ms(&mut self, ms: u64) -> Result<(), String> {
        if ms == 0 {
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_millis(ms);
        self.zmiana_nawigacji = false;
        while Instant::now() < deadline {
            let krok = (deadline - Instant::now()).min(Duration::from_millis(50));
            if let Some(tekst) = self.ws.czytaj_wiadomosc(Some(Instant::now() + krok))? {
                let v: Value = serde_json::from_str(&tekst).map_err(|e| e.to_string())?;
                if v.get("method").is_some() {
                    self.obsluz(&v);
                }
                if self.zmiana_nawigacji {
                    break;
                }
            }
        }
        Ok(())
    }

    fn zrzut(&mut self, sciezka: &str, pelna: bool) -> Result<(), BladOst> {
        let mut params = json!({"format": "png", "captureBeyondViewport": true});
        if pelna
            && let Ok(m) = self.wyslij_do("Page.getLayoutMetrics", json!({}), TIMEOUT_MS)
            && let Some(rozmiar) = m.get("cssContentSize")
            && let (Some(w), Some(h)) = (
                rozmiar.get("width").and_then(Value::as_f64),
                rozmiar.get("height").and_then(Value::as_f64),
            )
            && w > 0.0
            && h > 0.0
        {
            params = json!({
                "format": "png",
                "captureBeyondViewport": true,
                "clip": {"x": 0.0, "y": 0.0, "width": w, "height": h, "scale": 1.0}
            });
        }
        let wynik = self
            .wyslij_do("Page.captureScreenshot", params, TIMEOUT_MS)
            .map_err(BladOst::Inny)?;
        let data = wynik
            .get("data")
            .and_then(Value::as_str)
            .ok_or_else(|| BladOst::Inny("przeglądarka nie zwróciła zrzutu".to_owned()))?;
        let bajty = BASE64
            .decode(data.as_bytes())
            .map_err(|e| BladOst::Inny(e.to_string()))?;
        let p = system::pathlib(OsStr::new(sciezka));
        fs::write(&p, &bajty).map_err(|e| inny_os(e, &p))?;
        Ok(())
    }
}

// ------------------------------------------------------------------ treść strony (czytaj)

fn czytaj(
    stan: &mut StanGlowny,
    url: &str,
    tryb: &str,
    zrzut: Option<&str>,
    czekaj_s: f64,
) -> Result<Map<String, Value>, BladOst> {
    let mut page = stan.otworz(zrzut.is_some_and(|s| !s.is_empty()))?;
    let r_url = robots_url(url)?;
    let status_robots = match page.goto(&r_url, TIMEOUT_MS) {
        Ok(k) => k,
        Err(e) => {
            return Err(BladOst::Polaczenie(format!(
                "robots.txt: {}",
                pierwsza_linia(&e, 200)
            )));
        }
    };
    let tresc_robots = if status_robots.is_some() {
        match page.pobierz_tekst() {
            Ok(t) => t,
            Err(e) => {
                return Err(BladOst::Polaczenie(format!(
                    "robots.txt: {}",
                    pierwsza_linia(&e, 200)
                )));
            }
        }
    } else {
        String::new()
    };
    ocen_robots(status_robots, &tresc_robots, url)?;
    let status_strony = match page.goto(url, TIMEOUT_MS) {
        Ok(k) => k,
        Err(e) => {
            return Err(BladOst::Polaczenie(pierwsza_linia(&e, 200)));
        }
    };
    let kod_poczatkowy = status_strony;
    page.kod = status_strony;
    page.poczekaj_networkidle(8000);
    let (mut tytul, mut tekst, mut html) = page.stan_strony().map_err(BladOst::Inny)?;
    let mut powod = oznaka_blokady(page.kod, &tytul, &tekst, &html);
    if powod.is_some() && !matches!(kod_poczatkowy, Some(401) | Some(407) | Some(429)) {
        let koniec = Instant::now() + Duration::from_secs_f64(czekaj_s.max(0.0));
        while powod.is_some() && Instant::now() < koniec {
            page.czekaj_ms(1000).map_err(BladOst::Inny)?;
            let (t, k, h) = page.stan_strony().map_err(BladOst::Inny)?;
            tytul = t;
            tekst = k;
            html = h;
            powod = oznaka_blokady(page.kod, &tytul, &tekst, &html);
        }
    }
    let kod = page.kod.or(kod_poczatkowy);
    if let Some(p) = powod {
        return Err(BladOst::Blokada(p));
    }
    if page.ma_logowanie() && system::py_strip(&tekst).chars().count() < KROTKA_STRONA {
        return Err(BladOst::Blokada(
            "strona pokazuje tylko formularz logowania; nie logujemy się (zasada 16)".to_owned(),
        ));
    }
    if let Some(k) = kod
        && k >= 400
    {
        return Err(BladOst::Polaczenie(format!("kod HTTP {k}")));
    }
    let url_koncowy = page.url_koncowy();
    let mut wynik = Map::new();
    wynik.insert("url".to_owned(), Value::String(url.to_owned()));
    wynik.insert("url_koncowy".to_owned(), Value::String(url_koncowy.clone()));
    wynik.insert(
        "kod".to_owned(),
        kod.map(|k| Value::Number(k.into())).unwrap_or(Value::Null),
    );
    wynik.insert("tytul".to_owned(), Value::String(system::py_strip(&tytul).to_owned()));
    wynik.insert("tryb".to_owned(), Value::String(tryb.to_owned()));
    if let Some(z) = zrzut.filter(|s| !s.is_empty()) {
        let p = system::pathlib(OsStr::new(z));
        let par = rodzic_pathlib(&p);
        fs::create_dir_all(&par).map_err(|e| inny_os(e, &par))?;
        page.zrzut(z, true)?;
        wynik.insert("zrzut".to_owned(), Value::String(z.to_owned()));
    }
    let tresc = if tryb == "html" {
        html
    } else if tryb == "markdown" {
        na_markdown(&html, &url_koncowy)
    } else {
        String::new()
    };
    wynik.insert("tresc".to_owned(), Value::String(tresc));
    Ok(wynik)
}

// ------------------------------------------------------------------ argumenty

fn akcja_pomocy() -> Value {
    json!({
        "flagi": ["-h", "--help"],
        "dest": "help",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": "show this help message and exit",
        "dzieci": [],
        "akcja": "_HelpAction",
        "typ": "str",
        "domyslna": "==SUPPRESS=="
    })
}

fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    akcja: &str,
    typ: &str,
    metavar: Option<&str>,
    domyslna: Value,
    pomoc: Option<&str>,
) -> Value {
    let nargs = if matches!(akcja, "_StoreTrueAction" | "_HelpAction") {
        Value::String("0".to_owned())
    } else {
        Value::Null
    };
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": nargs,
        "metavar": metavar,
        "wybory": null,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": akcja,
        "typ": typ,
        "domyslna": domyslna
    })
}

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "ostrozna.py",
        "opis": OPIS,
        "skroty": true,
        "wykluczenia": [{"wymagane": false, "flagi": ["--markdown", "--html", "--zrzut"]}],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "url",
                    "nargs": "?",
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(
                        &["--markdown"],
                        "markdown",
                        "_StoreTrueAction",
                        "str",
                        None,
                        Value::Bool(false),
                        Some("główna treść jako Markdown (domyślnie)")
                    ),
                    akcja_opcji(
                        &["--html"],
                        "html",
                        "_StoreTrueAction",
                        "str",
                        None,
                        Value::Bool(false),
                        Some("HTML po wykonaniu JavaScriptu")
                    ),
                    akcja_opcji(
                        &["--zrzut"],
                        "zrzut",
                        "_StoreAction",
                        "str",
                        Some("PLIK.png"),
                        Value::Null,
                        Some("zrzut całej strony")
                    ),
                    akcja_opcji(
                        &["-o", "--wyjscie"],
                        "wyjscie",
                        "_StoreAction",
                        "str",
                        Some("PLIK"),
                        Value::Null,
                        Some("zapisz treść do pliku zamiast na stdout")
                    ),
                    akcja_opcji(
                        &["--json"],
                        "json",
                        "_StoreTrueAction",
                        "str",
                        None,
                        Value::Bool(false),
                        Some("wynik jako JSON")
                    ),
                    akcja_opcji(
                        &["--max-znakow"],
                        "max_znakow",
                        "_StoreAction",
                        "int",
                        None,
                        json!(20000),
                        Some("limit treści na stdout (plik zawsze w całości)")
                    ),
                    akcja_opcji(
                        &["--sprawdz"],
                        "sprawdz",
                        "_StoreTrueAction",
                        "str",
                        None,
                        Value::Bool(false),
                        Some("czy przeglądarka jest zainstalowana (bez sieci)")
                    )
                ]
            }
        ]
    })
}

fn uzycie_blad_podaj() -> i32 {
    wypisz_stderr(
        "usage: ostrozna.py [-h] [--markdown | --html | --zrzut PLIK.png] [-o PLIK]\n\
                   [--json] [--max-znakow MAX_ZNAKOW] [--sprawdz]\n\
                   [url]\nostrozna.py: error: podaj adres strony albo --sprawdz\n",
    );
    2
}

fn pole_bool(pola: &Map<String, Value>, klucz: &str) -> bool {
    pola.get(klucz).and_then(Value::as_bool).unwrap_or(false)
}

fn pole_tekst(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    match pola.get(klucz) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn pole_int(pola: &Map<String, Value>, klucz: &str, domyslna: i128) -> i128 {
    match pola.get(klucz) {
        Some(Value::Number(n)) => {
            let tekst = n.to_string();
            match tekst.parse::<i128>() {
                Ok(w) => w,
                Err(_) if tekst.starts_with('-') => i128::MIN,
                Err(_) => i128::MAX,
            }
        }
        Some(Value::String(s)) => match s.parse::<i128>() {
            Ok(w) => w,
            Err(_) if s.starts_with('-') => i128::MIN,
            Err(_) => i128::MAX,
        },
        _ => domyslna,
    }
}

fn przetnij(tekst: &str, max: i128) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let n = znaki.len() as i128;
    let koniec = if max >= 0 { max.min(n) } else { (n + max).max(0) };
    znaki[..koniec as usize].iter().collect()
}

fn glowny(argv: &[String]) -> Result<i32, BladOst> {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => {
            return Err(BladOst::Traceback {
                typ: nazwa_wyjatku(&blad),
                tekst: blad.to_string(),
            });
        }
    };
    let mut stan = StanGlowny::nowy()?;
    if pole_bool(&pola, "sprawdz") {
        return stan.sprawdz();
    }
    let url = pola.get("url").and_then(Value::as_str).unwrap_or("").to_owned();
    if url.is_empty() {
        return Ok(uzycie_blad_podaj());
    }
    let html_flag = pole_bool(&pola, "html");
    let zrzut = pole_tekst(&pola, "zrzut");
    let wyjscie = pole_tekst(&pola, "wyjscie");
    let json_flag = pole_bool(&pola, "json");
    let max_znakow = pole_int(&pola, "max_znakow", 20000);
    let tryb_ = if html_flag {
        "html"
    } else if zrzut.as_deref().is_some_and(|s| !s.is_empty()) {
        "zrzut"
    } else {
        "markdown"
    };
    let wynik = (|| -> Result<Map<String, Value>, BladOst> {
        let url_norm = sprawdz_adres(&url)?;
        let host = urlsplit(&url_norm)
            .map_err(BladOst::Inny)?
            .hostname()
            .unwrap_or_default();
        let _blokada = jedna_naraz(&stan.stan, CZEKAJ_NA_ZAJETA_S)?;
        let pauza = rezerwuj(&host, None, &stan.stan)?;
        if pauza > 0.0 {
            let _ = proces::spij::<()>(pauza);
        }
        czytaj(
            &mut stan,
            &url_norm,
            tryb_,
            zrzut.as_deref(),
            CZEKAJ_NA_STRAZNIKA_S,
        )
    })();
    let mut wynik = match wynik {
        Ok(w) => w,
        Err(BladOst::ZlyAdres(msg)) => {
            wypisz_stderr(&format!("✗ {msg}\n"));
            return Ok(2);
        }
        Err(BladOst::Blokada(msg)) => {
            wypisz_stderr(&format!(
                "✗ blokada: {msg}. Koniec próby: zapisz w risks i zgłoś (zasada 16); bez kolejnej drogi.\n"
            ));
            if json_flag {
                let mut m = Map::new();
                m.insert("url".to_owned(), Value::String(url.clone()));
                m.insert("blokada".to_owned(), Value::String(msg));
                wypisz_stdout(&format!(
                    "{}\n",
                    dumps(&Value::Object(m), false, false, None)
                ));
            }
            return Ok(3);
        }
        Err(BladOst::Limit(msg)) => {
            wypisz_stderr(&format!("✗ limit: {msg}\n"));
            return Ok(4);
        }
        Err(BladOst::Polaczenie(msg)) => {
            wypisz_stderr(&format!("✗ {url}: {msg}\n"));
            return Ok(1);
        }
        Err(BladOst::BrakPaczki(msg)) => {
            wypisz_stderr(&format!("✗ {msg}.\n"));
            return Ok(1);
        }
        Err(BladOst::ImportError) => {
            wypisz_stderr(&format!("{IMPORT_ERROR}\n"));
            return Ok(1);
        }
        Err(BladOst::Inny(msg)) => {
            wypisz_stderr(&format!("✗ przeglądarka: {}\n", pierwsza_linia(&msg, 300)));
            return Ok(1);
        }
        Err(e @ BladOst::Traceback { .. }) => return Err(e),
    };
    let mut tresc = match wynik.remove("tresc") {
        Some(Value::String(s)) => s,
        Some(inne) => tekst_pythona(&inne),
        None => String::new(),
    };
    let znaki = tresc.chars().count();
    wynik.insert("znaki".to_owned(), Value::Number((znaki as u64).into()));
    let mut uciete = false;
    if let Some(wyj) = wyjscie.as_deref().filter(|s| !s.is_empty()) {
        let p = system::pathlib(OsStr::new(wyj));
        let par = rodzic_pathlib(&p);
        fs::create_dir_all(&par).map_err(|e| traceback_os(e, &par))?;
        if cfg!(windows) {
            let zapis = tresc.replace('\n', "\r\n");
            fs::write(&p, zapis.as_bytes()).map_err(|e| traceback_os(e, &p))?;
        } else {
            fs::write(&p, tresc.as_bytes()).map_err(|e| traceback_os(e, &p))?;
        }
        wynik.insert("plik".to_owned(), Value::String(wyj.to_owned()));
        tresc.clear();
    } else if (tresc.chars().count() as i128) > max_znakow {
        tresc = przetnij(&tresc, max_znakow);
        uciete = true;
    }
    if json_flag {
        wynik.insert("tresc".to_owned(), Value::String(tresc));
        if uciete {
            wynik.insert("uciete".to_owned(), Value::Bool(true));
        }
        wypisz_stdout(&format!(
            "{}\n",
            dumps(&Value::Object(wynik), false, false, Some(1))
        ));
        return Ok(0);
    }
    let tytul = wynik.get("tytul").and_then(Value::as_str).unwrap_or("");
    let tytul_w = if tytul.is_empty() { "(bez tytułu)" } else { tytul };
    let url_k = wynik
        .get("url_koncowy")
        .and_then(Value::as_str)
        .unwrap_or("");
    let kod_t = match wynik.get("kod") {
        Some(Value::Null) | None => "None".to_owned(),
        Some(v) => tekst_pythona(v),
    };
    wypisz_stdout(&format!(
        "# {tytul_w}\nURL: {url_k} (kod {kod_t}, Camoufox)\n"
    ));
    if let Some(plik) = wynik.get("plik").filter(|v| prawdziwa(v)) {
        wypisz_stdout(&format!(
            "zapisane: {} ({znaki} znaków)\n",
            tekst_pythona(plik)
        ));
    }
    if let Some(zrzut_w) = wynik.get("zrzut").filter(|v| prawdziwa(v)) {
        wypisz_stdout(&format!("zrzut: {}\n", tekst_pythona(zrzut_w)));
    }
    if !tresc.is_empty() {
        wypisz_stdout("\n");
        wypisz_stdout(&format!("{}\n", py_rstrip(&tresc)));
        if uciete {
            wypisz_stdout("\n[… ucięte, użyj -o PLIK albo --max-znakow]\n");
        }
    }
    Ok(0)
}

/// Uruchamia `ostrozna.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    match glowny(argv) {
        Ok(kod) => kod,
        Err(BladOst::Traceback { typ, tekst }) => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {typ}: {tekst}\n"));
            1
        }
        Err(BladOst::Inny(msg)) => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  RuntimeError: {msg}\n"
            ));
            1
        }
        Err(BladOst::BrakPaczki(msg)) => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  BrakPaczki: {msg}\n"
            ));
            1
        }
        Err(_) => 1,
    }
}
