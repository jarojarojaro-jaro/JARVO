//! Natywne wejście `jarvo skrypt ostrozna` (skill `ostrozna-przegladarka`): jedna publiczna strona przez przeglądarkę,
//! gdy zwykła droga dostała odmowę.
//!
//! Argumenty, pomoc, wyjście, kody i pliki stanu są jak w oryginale (`prog` = `jarvo skrypt ostrozna`). Przeglądarką
//! jest Camoufox z manifestu instalacji: steruje nim jego biblioteka Pythona przez styk `ostrozna_model.py`.

use crate::cad::{Kontekst};
use crate::evals_wyniki::{akcja_pomocy};
use crate::ocr::{python_ze_zmiennej, znajdz_styk};
use crate::sources::{TAG_RE};
use std::collections::{BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs;
#[cfg(unix)]
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::LazyLock;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use regex::Regex;

use jarvo_fundament::wzor_py::wzor_py;
use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::proces;
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_fundament::tekst::linie;
use jarvo_logika_instalacji::instalator;
use jarvo_logika_instalacji::pobieracz;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_logika_instalacji::przy_uzyciu::{self, BladOperacji, Sasiedzi};
use jarvo_narzedzia::profiles_strona::{Robots, html_unescape};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;
use jarvo_logika_instalacji::venvy;
use jarvo_fundament::Blad;

const OPIS: &str = r#"Ostrożna przeglądarka: jedna publiczna strona przez Camoufox, gdy zwykła przeglądarka dostała odmowę.

    jarvo skrypt ostrozna <url>                         # Markdown głównej treści (trafilatura, z linkami) na stdout
    jarvo skrypt ostrozna <url> -o strona.md            # to samo do pliku
    jarvo skrypt ostrozna <url> --html -o strona.html   # HTML po wykonaniu JavaScriptu
    jarvo skrypt ostrozna <url> --zrzut strona.png      # zrzut całej strony (PNG)
    jarvo skrypt ostrozna <url> --json                  # wynik i metadane jako JSON
    jarvo skrypt ostrozna --sprawdz                     # czy przeglądarka jest zainstalowana (bez sieci; healthcheck)

Tylko po blokadzie zwykłej drogi (jarvo skrypt extract, jarvo skrypt strona, browser_exec): 403/429,
„Just a moment…”, „Human Verification”, captcha. Nigdy domyślnie. Camoufox to Firefox z podmienionym odciskiem
przeglądarki (MPL-2.0): paczka z manifestu instalacji (JARVO_CAMOUFOX;
brak = pierwsza strona pobiera ją sama, ok. 1,3 GB z sumą); RAM ok. 800 MB na czas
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
(pierwsza strona przez jarvo skrypt ostrozna pobiera go sama, ok. 1,3 GB, z sumą z manifestu; nie instaluj go \
poleceniem `camoufox fetch` ani nie proś właściciela).";
const IMPORT_ERROR: &str = "✗ brak pakietu camoufox w tym Pythonie (Python narzędzi Jarva): jarvo skrypt ostrozna --sprawdz pokaże, czego \
brakuje";

static TYTULY_BLOKADY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        "(?i)just a moment|attention required|human verification|verify you are human|checking your browser|\
are you a robot|robot check|access denied|pardon our interruption|security check|captcha|\
jeste[śs] robotem|weryfikacja|dost[ęe]p zablokowany|sprawdzamy",
    )
    .expect("wzorzec tytułów blokady")
});
static PUSTE_LINIE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"\n\s*\n+")).expect("wzorzec pustych linii"));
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

// ------------------------------------------------------------------ adres i robots.txt

#[derive(Debug, Clone, Default)]
struct UrlCzesci {
    scheme: String,
    netloc: String,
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
        if (netloc.contains('[') && !netloc.contains(']')) || (netloc.contains(']') && !netloc.contains('[')) {
            return Err("Invalid IPv6 URL".to_owned());
        }
        if netloc.contains('[') && netloc.contains(']') {
            sprawdz_netloc_nawias(&netloc)?;
        }
    }
    Ok(UrlCzesci { scheme, netloc })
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
    // NAT64: w ostatnich 32 bitach siedzi adres IPv4, na który naprawdę trafi połączenie.
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        let [.., a, b, c, d] = v.octets();
        return ipv4_global(Ipv4Addr::new(a, b, c, d));
    }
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

fn prosty_tekst(html: &str) -> String {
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
    if !zlacz_wiele(&app, &["vendor", "natywne.lock.json"]).is_file() {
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

/// Python z pakietem camoufox: venv narzędzi floty albo Python Hermesa.
fn python_camoufox() -> Option<PathBuf> {
    ["JARVO_TOOLS_PYTHON", "JARVO_HERMES_PYTHON"]
        .into_iter()
        .filter_map(python_ze_zmiennej)
        .find(|p| ma_camoufox(p))
}

fn ma_camoufox(python: &Path) -> bool {
    let venv = rodzic_pathlib(&rodzic_pathlib(python));
    if zlacz_wiele(&venv, &["Lib", "site-packages", "camoufox"]).is_dir() {
        return true;
    }
    fs::read_dir(zlacz(&venv, "lib")).is_ok_and(|wpisy| {
        wpisy
            .flatten()
            .any(|w| zlacz_wiele(&w.path(), &["site-packages", "camoufox"]).is_dir())
    })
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
        let ma = python_camoufox().is_some();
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

    fn otworz(&mut self, zrzut: bool) -> Result<Przegladarka, BladOst> {
        self.zapewnij_paczke(true)?;
        if !self.jest_paczka() {
            return Err(BladOst::BrakPaczki(BRAK_PACZKI.to_owned()));
        }
        let dom = zlacz(&self.stan, "dom");
        fs::create_dir_all(&dom).map_err(|e| inny_os(e, &dom))?;
        let (Some(python), Some(styk)) = (
            python_camoufox(),
            znajdz_styk("ostrozna-przegladarka", "ostrozna_model.py"),
        ) else {
            return Err(BladOst::ImportError);
        };
        let env: Map<String, Value> = srodowisko_przegladarki(&dom)?
            .into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect();
        let ustawienia = json!({
            "env": env,
            "program": self.exe,
            "wersja": wersja_firefoksa(None, &self.exe)?,
            "system": SYSTEM,
            "zrzut": zrzut,
        });
        Przegladarka::uruchom(&python, &styk, &ustawienia).map_err(BladOst::Inny)
    }
}

// ------------------------------------------------------------------ przeglądarka (styk Camoufoksa)

struct StanStrony {
    kod: Option<i64>,
    url: String,
    tytul: String,
    tekst: String,
    html: String,
    logowanie: bool,
}

/// Camoufox sterowany przez `ostrozna_model.py`: wiersz JSON z poleceniem, wiersz JSON z odpowiedzią.
struct Przegladarka {
    dziecko: Child,
    polecenia: Option<ChildStdin>,
    odpowiedzi: BufReader<ChildStdout>,
}

impl Drop for Przegladarka {
    fn drop(&mut self) {
        // koniec wejścia: styk sam zamyka przeglądarkę i jej czysty profil
        drop(self.polecenia.take());
        let koniec = Instant::now() + Duration::from_secs(20);
        while Instant::now() < koniec {
            if !matches!(self.dziecko.try_wait(), Ok(None)) {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = self.dziecko.kill();
        let _ = self.dziecko.wait();
    }
}

impl Przegladarka {
    fn uruchom(python: &Path, styk: &Path, ustawienia: &Value) -> Result<Przegladarka, String> {
        let mut cmd = Command::new(python);
        cmd.args(["-I", "-X", "utf8"])
            .arg(styk)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut dziecko = cmd.spawn().map_err(|e| Blad::systemu(e, python).to_string())?;
        let (Some(polecenia), Some(wyjscie)) = (dziecko.stdin.take(), dziecko.stdout.take()) else {
            return Err("przeglądarka bez wejścia i wyjścia".to_owned());
        };
        let mut p = Przegladarka {
            dziecko,
            polecenia: Some(polecenia),
            odpowiedzi: BufReader::new(wyjscie),
        };
        p.wyslij(ustawienia)?;
        Ok(p)
    }

    fn wyslij(&mut self, polecenie: &Value) -> Result<Value, String> {
        let zamknieta = || "przeglądarka zakończyła pracę".to_owned();
        let wejscie = self.polecenia.as_mut().ok_or_else(zamknieta)?;
        writeln!(wejscie, "{polecenie}")
            .and_then(|()| wejscie.flush())
            .map_err(|_| zamknieta())?;
        let mut wiersz = String::new();
        if self.odpowiedzi.read_line(&mut wiersz).map_err(|e| e.to_string())? == 0 {
            return Err(zamknieta());
        }
        let odp: Value = serde_json::from_str(&wiersz).map_err(|e| e.to_string())?;
        match odp.get("blad").and_then(Value::as_str) {
            Some(blad) => Err(blad.to_owned()),
            None => Ok(odp),
        }
    }

    /// Kod odpowiedzi i, gdy `tresc`, jej treść (robots.txt).
    fn idz(&mut self, url: &str, tresc: bool) -> Result<(Option<i64>, String), String> {
        let odp = self.wyslij(&json!({"polecenie": "idz", "url": url, "limit_ms": TIMEOUT_MS, "tresc": tresc}))?;
        Ok((odp.get("kod").and_then(Value::as_i64), napis(&odp, "tresc")))
    }

    fn stan_strony(&mut self) -> Result<StanStrony, String> {
        let odp = self.wyslij(&json!({"polecenie": "stan"}))?;
        Ok(StanStrony {
            kod: odp.get("kod").and_then(Value::as_i64),
            url: napis(&odp, "url"),
            tytul: napis(&odp, "tytul"),
            tekst: napis(&odp, "tekst"),
            html: napis(&odp, "html"),
            logowanie: odp.get("logowanie").and_then(Value::as_bool).unwrap_or(false),
        })
    }

    /// Główna treść jako Markdown (trafilatura); bez niej prosty tekst strony.
    fn markdown(&mut self, html: &str) -> Result<String, String> {
        let md = napis(&self.wyslij(&json!({"polecenie": "markdown", "html": html}))?, "markdown");
        let md = system::py_strip(&md);
        Ok(if md.is_empty() { prosty_tekst(html) } else { format!("{md}\n") })
    }
}

fn napis(v: &Value, klucz: &str) -> String {
    v.get(klucz).and_then(Value::as_str).unwrap_or("").to_owned()
}

// ------------------------------------------------------------------ treść strony (czytaj)

fn czytaj(
    stan: &mut StanGlowny,
    url: &str,
    tryb: &str,
    zrzut: Option<&str>,
    czekaj_s: f64,
) -> Result<Map<String, Value>, BladOst> {
    let zrzut = zrzut.filter(|s| !s.is_empty());
    let mut page = stan.otworz(zrzut.is_some())?;
    let (kod_robots, robots) = page
        .idz(&robots_url(url)?, true)
        .map_err(|e| BladOst::Polaczenie(format!("robots.txt: {}", pierwsza_linia(&e, 200))))?;
    ocen_robots(kod_robots, &robots, url)?;
    let (kod_poczatkowy, _) = page
        .idz(url, false)
        .map_err(|e| BladOst::Polaczenie(pierwsza_linia(&e, 200)))?;
    page.wyslij(&json!({"polecenie": "spokoj", "limit_ms": 8000}))
        .map_err(BladOst::Inny)?;
    let mut strona = page.stan_strony().map_err(BladOst::Inny)?;
    let mut powod = oznaka_blokady(strona.kod, &strona.tytul, &strona.tekst, &strona.html);
    if powod.is_some() && !matches!(kod_poczatkowy, Some(401) | Some(407) | Some(429)) {
        let koniec = Instant::now() + Duration::from_secs_f64(czekaj_s.max(0.0));
        while powod.is_some() && Instant::now() < koniec {
            page.wyslij(&json!({"polecenie": "czekaj", "ms": 1000}))
                .map_err(BladOst::Inny)?;
            strona = page.stan_strony().map_err(BladOst::Inny)?;
            powod = oznaka_blokady(strona.kod, &strona.tytul, &strona.tekst, &strona.html);
        }
    }
    if let Some(p) = powod {
        return Err(BladOst::Blokada(p));
    }
    if strona.logowanie && system::py_strip(&strona.tekst).chars().count() < KROTKA_STRONA {
        return Err(BladOst::Blokada(
            "strona pokazuje tylko formularz logowania; nie logujemy się (zasada 16)".to_owned(),
        ));
    }
    if let Some(k) = strona.kod.filter(|k| *k >= 400) {
        return Err(BladOst::Polaczenie(format!("kod HTTP {k}")));
    }
    let mut wynik = Map::new();
    wynik.insert("url".to_owned(), Value::String(url.to_owned()));
    wynik.insert("url_koncowy".to_owned(), Value::String(strona.url));
    wynik.insert("kod".to_owned(), json!(strona.kod));
    wynik.insert(
        "tytul".to_owned(),
        Value::String(system::py_strip(&strona.tytul).to_owned()),
    );
    wynik.insert("tryb".to_owned(), Value::String(tryb.to_owned()));
    if let Some(z) = zrzut {
        let p = system::pathlib(OsStr::new(z));
        let par = rodzic_pathlib(&p);
        fs::create_dir_all(&par).map_err(|e| inny_os(e, &par))?;
        page.wyslij(&json!({"polecenie": "zrzut", "plik": tekst_sciezki(&p)}))
            .map_err(BladOst::Inny)?;
        wynik.insert("zrzut".to_owned(), Value::String(z.to_owned()));
    }
    let tresc = match tryb {
        "html" => strona.html,
        "markdown" => page.markdown(&strona.html).map_err(BladOst::Inny)?,
        _ => String::new(),
    };
    wynik.insert("tresc".to_owned(), Value::String(tresc));
    Ok(wynik)
}

// ------------------------------------------------------------------ argumenty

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
        "prog": "jarvo skrypt ostrozna",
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
        "usage: jarvo skrypt ostrozna [-h] [--markdown | --html | --zrzut PLIK.png]\n                             [-o PLIK] [--json] [--max-znakow MAX_ZNAKOW]\n                             [--sprawdz]\n                             [url]\njarvo skrypt ostrozna: error: podaj adres strony albo --sprawdz\n",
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

/// Uruchamia `jarvo skrypt ostrozna` z argumentami bez nazwy programu; zwraca kod wyjścia.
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

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn nat64_do_sieci_lokalnej_nie_jest_publiczny() {
        for (adres, publiczny) in [("64:ff9b::7f00:1", false), ("64:ff9b::a00:1", false), ("64:ff9b::808:808", true)] {
            assert_eq!(ip_global(&parse_py_ip(adres).unwrap()), publiczny, "{adres}");
        }
    }
}
