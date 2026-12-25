//! Dostęp panelu w sieci (hq/plugin/siec.py): drugi nasłuch na adresie Tailscale z bramą klucza
//! jednorazowego i sesjami HMAC, bez zmian lokalnego serwera. Ustawienia i stan leżą w `<jarvo_dir>`:
//! `konfig/panel-siec.json`, `konfig/panel-siec.sekret`, `wejscie/<sha256 klucza>`, `state/panel-siec.json`;
//! `jarvo_dir` to `hq_hq_core::jarvo_dir(home, JARVO_DATA_DIR)`, a `home` to korzeń `HERMES_HOME`.
//!
//! Bramka publicznego proxy robi to samo co `siec.Bramka`: Host tylko adres z ustawień albo nazwa MagicDNS,
//! Origin wskazuje ten sam serwer, bez sesji przechodzą tylko logowanie, zasoby statyczne (HTML z nich = 404)
//! i manifest/ikony aplikacji; reszta bez sesji to 401 dla `/api/…` i metod innych niż GET/HEAD albo 302 na
//! `/login?next=…`, WebSocket bez sesji jest odrzucany. Zalogowane żądanie idzie do lokalnego routera z Host
//! i Origin `127.0.0.1:<port>`, bez nagłówków `X-Forwarded-*`/`Forwarded`/`X-Real-IP`. Odpowiedzi tekstowe
//! z `Content-Length` 1 KB..8 MB są gzipowane (pliki `/assets/` z ETag zapamiętane, do 64), strumienie bez
//! zmian. Strona HTML zalogowanej sesji dostaje znaczniki aplikacji i klucz sesji; strona publiczna nigdy.
//! Włączenie i zatrzymanie nasłuchu sieciowego włącza i zatrzymuje drugi nasłuch podglądu stron
//! (`crate::linki::podglad_w_sieci`).

use crate::aplikacja::NAZWA_SIECI_RE;
use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use chrono::Local;
use flate2::Compression;
use flate2::write::GzEncoder;
use hmac::{Hmac, Mac};
use jarvo_fundament::json::{self as fjson, prawdziwa, tekst_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::skrot as skrot_rdzen;
use jarvo_fundament::system;
use jarvo_logika_panelu::hq_hq_core;
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::Sha256;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::{JoinHandle, spawn_blocking};
use tower::ServiceExt;

type HmacSha256 = Hmac<Sha256>;
type KluczGzip = (String, Vec<u8>, Vec<u8>);

const USTAWIENIA: &str = "panel-siec.json";
const SEKRET: &str = "panel-siec.sekret";
const KLUCZE: &str = "wejscie";
const STAN: &str = "panel-siec.json";
const DOSTAWCA: &str = "jarvo";
const CIASTKO_AT: &str = "hermes_session_at";
const CIASTKO_RT: &str = "hermes_session_rt";
const CIASTKO_DOSTAWCY: &str = "hermes_session_provider";
const PRZEDROSTKI: [&str; 3] = ["__Host-", "__Secure-", ""];
const CZAS_DOSTEPU: i64 = 12 * 3600;
const CZAS_ODSWIEZENIA: i64 = 30 * 24 * 3600;
const DLUGOSC_PODPISU: usize = 32;
const PROBY_LOGOWANIA: usize = 10;
const CO_ILE_SEKUND: u64 = 5;
const ZAMKNIECIE_SEKUND: u64 = 5;

const TRASY_LOGOWANIA: [&str; 3] = ["/login", "/auth/password-login", "/auth/logout"];
const PUBLICZNE: [&str; 5] = [
    "/login",
    "/auth/password-login",
    "/auth/logout",
    "/favicon.ico",
    "/favicon.svg",
];
const PUBLICZNE_PRZEDROSTKI: [&str; 4] = ["/assets/", "/fonts/", "/fonts-terminal/", "/ds-assets/"];
const NAGLOWKI_POSREDNIKA: [&str; 7] = [
    "x-forwarded-for",
    "x-forwarded-host",
    "x-forwarded-proto",
    "x-forwarded-prefix",
    "x-forwarded-port",
    "forwarded",
    "x-real-ip",
];
const ODMOWA_HOSTA: &str = concat!(
    "Invalid Host header. Dashboard requests must use the bound hostname ",
    "or the configured public hostname."
);
const IKONA_180: &str = "/jarvo-ikona-180.png";
const IKONA_512: &str = "/jarvo-ikona-512.png";
const MANIFEST_SCIEZKA: &str = "/jarvo-aplikacja.webmanifest";
const MANIFEST: &str = concat!(
    r##"{"name": "Jarvo", "short_name": "Jarvo", "start_url": "/jarvo", "scope": "/", "##,
    r##""display": "standalone", "background_color": "#000000", "theme_color": "#000000", "##,
    r##""icons": [{"src": "/jarvo-ikona-512.png", "sizes": "512x512", "type": "image/png"}, "##,
    r##"{"src": "/jarvo-ikona-180.png", "sizes": "180x180", "type": "image/png"}]}"##,
);
const ZNACZNIKI_APLIKACJI: &str = concat!(
    r##"<link rel="manifest" href="/jarvo-aplikacja.webmanifest">"##,
    r##"<link rel="apple-touch-icon" href="/jarvo-ikona-180.png">"##,
    r##"<meta name="apple-mobile-web-app-capable" content="yes">"##,
    r##"<meta name="mobile-web-app-capable" content="yes">"##,
    r##"<meta name="apple-mobile-web-app-status-bar-style" content="black">"##,
    r##"<meta name="apple-mobile-web-app-title" content="Jarvo">"##,
);
const PROSTE_LOGOWANIE: &str = concat!(
    r##"<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width">"##,
    r##"<title>Jarvo</title></head><body>"##,
    r##"<form data-provider="jarvo"><input name="password" placeholder="Klucz JRV-" "##,
    r##"autofocus><button>Wejdź</button><p></p></form><script>var f=document.forms[0];"##,
    r##"if(location.hash.indexOf("#klucz=")===0)f.password.value=decodeURIComponent(location.hash.slice(7));"##,
    r##"f.onsubmit=function(e){e.preventDefault();fetch("/auth/password-login",{method:"POST","##,
    r##"headers:{"Content-Type":"application/json"},body:JSON.stringify({password:f.password.value,"##,
    r##"next:new URLSearchParams(location.search).get("next")||""})}).then(function(r){if(!r.ok){"##,
    r##"f.querySelector("p").textContent=r.status===429?"Za dużo prób. Odczekaj chwilę.":"##,
    r##""Klucz nie zadziałał.";return}return r.json().then(function(d){location.assign(d.next||"/")})})}"##,
    r##"</script></body></html>"##,
);

const GZIP_MIN: u128 = 1024;
const GZIP_MAKS: u128 = 8 * 1024 * 1024;
const GZIP_TYPY: [&[u8]; 8] = [
    b"text/html",
    b"text/css",
    b"text/plain",
    b"text/javascript",
    b"application/javascript",
    b"application/json",
    b"image/svg+xml",
    b"application/manifest+json",
];

const QUOTE_USTAW: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'_')
    .remove(b'.')
    .remove(b'-')
    .remove(b'~');

static WZOR_KLUCZA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\AJRV(-[0-9A-HJKMNP-TV-Z]{4}){3}\z").expect("wzór klucza jednorazowego"));
static PORT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A:\d+\z").expect("wzór portu w autorytecie"));
type PamiecGzip = Mutex<Vec<(KluczGzip, Bytes)>>;
static GZIP_PAMIEC: LazyLock<PamiecGzip> = LazyLock::new(|| Mutex::new(Vec::new()));

#[cfg(test)]
mod testy;

const B64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::URL_SAFE,
    GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

fn zablokuj<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

// ----------------------------------------------------------------------------------------------- ścieżki i pliki

/// Pliki trybu sieci w `<dane>/jarvo` (`jarvo_dir`).
#[derive(Clone, Debug)]
struct Sciezki {
    ustawienia: PathBuf,
    sekret: PathBuf,
    klucze: PathBuf,
    stan: PathBuf,
    user_md: PathBuf,
}

impl Sciezki {
    fn new(jarvo_dir: &Path) -> Self {
        let jarvo = system::pathlib(jarvo_dir.as_os_str());
        let ustawienia = system::pathlib(jarvo.join("konfig").join(USTAWIENIA).as_os_str());
        let sekret = system::pathlib(jarvo.join("konfig").join(SEKRET).as_os_str());
        let klucze = system::pathlib(jarvo.join(KLUCZE).as_os_str());
        let stan = system::pathlib(jarvo.join("state").join(STAN).as_os_str());
        let user_md = jarvo.join("knowledge").join("user").join("USER.md");
        Self {
            ustawienia,
            sekret,
            klucze,
            stan,
            user_md,
        }
    }
}

fn czytaj_json_dict(p: &Path) -> Map<String, Value> {
    let Ok(tekst) = przenosne::czytaj_tekst(p, Kodowanie::Utf8, 20) else {
        return Map::new();
    };
    match serde_json::from_str::<Value>(&tekst) {
        Ok(Value::Object(mapa)) => mapa,
        _ => Map::new(),
    }
}

fn usun_plik(p: &Path) -> io::Result<()> {
    match fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn parsuj_ip(adres: &str) -> Option<IpAddr> {
    if let Ok(ip) = adres.parse::<IpAddr>() {
        return Some(ip);
    }
    let (baza, zona) = adres.split_once('%')?;
    if zona.is_empty() || zona.contains('%') {
        return None;
    }
    baza.parse::<Ipv6Addr>().ok().map(IpAddr::V6)
}

fn adres_poprawny(adres: &str) -> bool {
    let adres = system::py_strip(adres);
    let Some(ip) = parsuj_ip(adres) else {
        return false;
    };
    match ip {
        IpAddr::V4(v4) => !v4.is_unspecified() && !v4.is_loopback() && !v4.is_multicast(),
        IpAddr::V6(v6) => !v6.is_unspecified() && !v6.is_loopback() && !v6.is_multicast(),
    }
}

fn nazwa_poprawna(nazwa: &str) -> bool {
    let dlugosc = nazwa.chars().count();
    (1..=253).contains(&dlugosc) && NAZWA_SIECI_RE.is_match(nazwa)
}

fn tekst_wartosci(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn tekst_lub(v: Option<&Value>, domyslny: &str) -> String {
    match v {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => domyslny.to_owned(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Ustawienia {
    wlaczony: bool,
    adres: String,
    nazwa: String,
    https: bool,
}

fn ustawienia(sc: &Sciezki) -> Ustawienia {
    let d = czytaj_json_dict(&sc.ustawienia);
    let adres = system::py_strip(&tekst_wartosci(d.get("adres"))).to_owned();
    let nazwa = system::py_strip(&tekst_wartosci(d.get("nazwa")))
        .to_lowercase()
        .trim_end_matches('.')
        .to_owned();
    let nazwa = if nazwa_poprawna(&nazwa) { nazwa } else { String::new() };
    let wlaczony = matches!(d.get("wlaczony"), Some(Value::Bool(true))) && adres_poprawny(&adres);
    let https = matches!(d.get("https"), Some(Value::Bool(true))) && !nazwa.is_empty();
    Ustawienia {
        wlaczony,
        adres,
        nazwa,
        https,
    }
}

fn teraz_iso() -> String {
    chrono::DateTime::<Local>::from(crate::teraz())
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string()
}

fn zapisz_stan(sc: &Sciezki, pola: Vec<(&str, Value)>) {
    let mut d = Map::new();
    for (nazwa, wartosc) in pola {
        d.insert(nazwa.to_owned(), wartosc);
    }
    d.insert("pid".to_owned(), Value::Number(u64::from(std::process::id()).into()));
    d.insert("zapisano".to_owned(), Value::String(teraz_iso()));
    let tekst = format!("{}\n", fjson::dumps(&Value::Object(d), false, false, Some(2)));
    let _ = przenosne::zapisz_atomowo(&sc.stan, tekst.as_bytes(), Some(0o644), 20);
}

// ----------------------------------------------------------------------------------------------- klucze

fn skrot(kod: &str) -> String {
    let normalny = system::py_strip(kod).to_uppercase();
    skrot_rdzen::sha256_hex(normalny.as_bytes())
}

fn liczba_calkowita(v: &Value) -> Option<i128> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i128::from(i))
            } else {
                n.as_u64().map(i128::from)
            }
        }
        _ => None,
    }
}

fn zuzyj_klucz(sc: &Sciezki, kod: &str) -> bool {
    let kod = system::py_strip(kod).to_uppercase();
    if !WZOR_KLUCZA.is_match(&kod) {
        return false;
    }
    let plik = sc.klucze.join(skrot(&kod));
    let mut nazwa = plik.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    nazwa.push(".zuzyty");
    let zuzyty = plik.with_file_name(nazwa);
    if fs::rename(&plik, &zuzyty).is_err() {
        return false;
    }
    let d = czytaj_json_dict(&zuzyty);
    let wygasa = d.get("wygasa").cloned().unwrap_or(Value::Number(0i64.into()));
    let _ = usun_plik(&zuzyty);
    liczba_calkowita(&wygasa).is_some_and(|w| (w as f64) > teraz_f64())
}

// ----------------------------------------------------------------------------------------------- sesje (HMAC)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Odcisk {
    mtime_ns: i128,
    size: u64,
    ino: u64,
}

fn teraz_f64() -> f64 {
    match crate::teraz().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn odcisk_pliku(meta: &fs::Metadata) -> Odcisk {
    let mtime_ns = match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        },
        Err(_) => 0,
    };
    #[cfg(unix)]
    let ino = {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    };
    #[cfg(not(unix))]
    let ino = 0u64;
    Odcisk {
        mtime_ns,
        size: meta.len(),
        ino,
    }
}

fn fromhex_python(tekst: &str) -> Option<Vec<u8>> {
    let mut cyfry: Vec<u8> = Vec::new();
    for c in tekst.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c') {
            continue;
        }
        let d = c.to_digit(16)?;
        cyfry.push(d as u8);
    }
    if !cyfry.len().is_multiple_of(2) {
        return None;
    }
    Some(cyfry.as_chunks::<2>().0.iter().map(|p| (p[0] << 4) | p[1]).collect())
}

fn napis_json_ascii(s: &str, out: &mut String) {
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
            c if !(' '..='~').contains(&c) => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{u:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn payload_podpisu(kto: &str, rodzaj: &str, wygasa: i64) -> Vec<u8> {
    let mut out = String::new();
    out.push_str("{\"kto\":");
    napis_json_ascii(kto, &mut out);
    out.push_str(",\"rodzaj\":");
    napis_json_ascii(rodzaj, &mut out);
    out.push_str(",\"wygasa\":");
    out.push_str(&wygasa.to_string());
    out.push('}');
    out.into_bytes()
}

fn b64_url(dane: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(dane)
}

fn z_b64_url(tekst: &str) -> Option<Vec<u8>> {
    if !tekst.is_ascii() {
        return None;
    }
    let mut znaki: Vec<u8> = Vec::with_capacity(tekst.len());
    for b in tekst.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => znaki.push(b),
            b'+' => znaki.push(b'-'),
            b'/' => znaki.push(b'_'),
            b'=' => break,
            _ => {}
        }
    }
    if znaki.len() % 4 == 1 {
        return None;
    }
    B64.decode(&znaki).ok()
}

#[derive(Clone)]
struct Sesja {
    wygasa: i64,
    at: String,
    rt: String,
}

impl std::fmt::Debug for Sesja {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sesja")
            .field("wygasa", &self.wygasa)
            .finish_non_exhaustive()
    }
}

struct Sesje {
    sc: Sciezki,
    sekret_cache: Option<Vec<u8>>,
    odcisk: Option<Odcisk>,
}

impl std::fmt::Debug for Sesje {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sesje").field("sc", &self.sc).finish_non_exhaustive()
    }
}

impl Sesje {
    fn new(sc: &Sciezki) -> Self {
        Self {
            sc: sc.clone(),
            sekret_cache: None,
            odcisk: None,
        }
    }

    fn sekret(&mut self) -> Option<Vec<u8>> {
        let Ok(meta) = fs::metadata(&self.sc.sekret) else {
            self.sekret_cache = None;
            self.odcisk = None;
            return None;
        };
        let odcisk = odcisk_pliku(&meta);
        if self.odcisk != Some(odcisk) {
            let surowy = match przenosne::czytaj_tekst(&self.sc.sekret, Kodowanie::Utf8, 20) {
                Ok(tekst) => fromhex_python(system::py_strip(&tekst)).unwrap_or_default(),
                Err(_) => Vec::new(),
            };
            self.sekret_cache = if surowy.len() >= 16 { Some(surowy) } else { None };
            self.odcisk = Some(odcisk);
        }
        self.sekret_cache.clone()
    }

    fn odczytaj(&mut self, token: &str, rodzaj: &str) -> Option<Map<String, Value>> {
        let sekret = self.sekret()?;
        if token.is_empty() || token.chars().count() > 4096 {
            return None;
        }
        let blob = z_b64_url(token)?;
        if blob.len() <= DLUGOSC_PODPISU {
            return None;
        }
        let podzial = blob.len() - DLUGOSC_PODPISU;
        let surowe = &blob[..podzial];
        let podpis = &blob[podzial..];
        let mut mac = HmacSha256::new_from_slice(&sekret).ok()?;
        mac.update(surowe);
        if mac.verify_slice(podpis).is_err() {
            return None;
        }
        let tresc = serde_json::from_slice::<Value>(surowe).ok()?;
        let Value::Object(mapa) = tresc else {
            return None;
        };
        if mapa.get("rodzaj").and_then(Value::as_str) != Some(rodzaj) {
            return None;
        }
        let wygasa = mapa.get("wygasa").and_then(liczba_calkowita)?;
        if (wygasa as f64) > teraz_f64() {
            Some(mapa)
        } else {
            None
        }
    }

    fn nowa(&mut self, kto: &str) -> Option<Sesja> {
        let sekret = self.sekret()?;
        let teraz = teraz_f64().trunc() as i64;
        let wygasa = teraz + CZAS_DOSTEPU;
        let at = podpisz(kto, "dostep", wygasa, &sekret);
        let rt = podpisz(kto, "odswiezenie", teraz + CZAS_ODSWIEZENIA, &sekret);
        Some(Sesja { wygasa, at, rt })
    }

    fn zaloguj(&mut self, kod: &str) -> Option<Sesja> {
        if self.sekret().is_none() || !zuzyj_klucz(&self.sc, kod) {
            return None;
        }
        self.nowa("wlasciciel")
    }

    fn sprawdz(&mut self, at: &str) -> bool {
        self.odczytaj(at, "dostep").is_some()
    }

    fn odswiez(&mut self, rt: &str) -> Option<Sesja> {
        let t = self.odczytaj(rt, "odswiezenie")?;
        let kto = tekst_lub(t.get("kto"), "wlasciciel");
        self.nowa(&kto)
    }
}

fn podpisz(kto: &str, rodzaj: &str, wygasa: i64, sekret: &[u8]) -> String {
    let surowe = payload_podpisu(kto, rodzaj, wygasa);
    let mut mac = HmacSha256::new_from_slice(sekret).expect("HMAC przyjmuje dowolny klucz");
    mac.update(&surowe);
    let podpis = mac.finalize().into_bytes();
    let mut blob = surowe;
    blob.extend_from_slice(&podpis[..]);
    b64_url(&blob)
}

// ----------------------------------------------------------------------------------------------- ciasteczka

fn ciasteczka(naglowek: &str) -> HashMap<String, String> {
    let mut wynik: HashMap<String, String> = HashMap::new();
    for kawalek in naglowek.split(';') {
        let kawalek = system::py_strip(kawalek);
        let Some((nazwa, wartosc)) = kawalek.split_once('=') else {
            continue;
        };
        if nazwa.is_empty() || wynik.contains_key(nazwa) {
            continue;
        }
        let mut wartosc = system::py_strip(wartosc).to_owned();
        if wartosc.len() >= 2 && wartosc.starts_with('"') && wartosc.ends_with('"') {
            wartosc = wartosc[1..wartosc.len() - 1].to_owned();
        }
        wynik.insert(nazwa.to_owned(), wartosc);
    }
    wynik
}

fn ciastko(c: &HashMap<String, String>, nazwa: &str) -> String {
    for p in PRZEDROSTKI {
        let klucz = format!("{p}{nazwa}");
        if let Some(v) = c.get(&klucz).filter(|v| !v.is_empty()) {
            return v.clone();
        }
    }
    String::new()
}

fn skasuj_ciastka() -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for n in [CIASTKO_AT, CIASTKO_RT, CIASTKO_DOSTAWCY] {
        for p in PRZEDROSTKI {
            let secure = if p.is_empty() { "" } else { "; Secure" };
            out.push((
                "set-cookie",
                format!("{p}{n}=; HttpOnly; Max-Age=0; Path=/; SameSite=lax{secure}"),
            ));
        }
    }
    out
}

fn ustaw_ciastka(sesja: &Sesja) -> Vec<(&'static str, String)> {
    let teraz = teraz_f64();
    let wiek_at = ((sesja.wygasa as f64 - teraz).trunc() as i64).max(1);
    vec![
        (
            "set-cookie",
            format!(
                "{CIASTKO_AT}={}; HttpOnly; Max-Age={wiek_at}; Path=/; SameSite=lax",
                sesja.at
            ),
        ),
        (
            "set-cookie",
            format!(
                "{CIASTKO_RT}={}; HttpOnly; Max-Age={CZAS_ODSWIEZENIA}; Path=/; SameSite=lax",
                sesja.rt
            ),
        ),
        (
            "set-cookie",
            format!("{CIASTKO_DOSTAWCY}={DOSTAWCA}; HttpOnly; Max-Age={CZAS_ODSWIEZENIA}; Path=/; SameSite=lax"),
        ),
    ]
}

fn naglowek_latin1(naglowki: &HeaderMap, nazwa: &str) -> String {
    naglowki
        .get(nazwa)
        .map(|v| v.as_bytes().iter().map(|&b| b as char).collect())
        .unwrap_or_default()
}

/// Sesja z ciasteczek żądania, jak `Bramka._sesja`: (ważna sesja, nowa sesja do ciasteczek po odświeżeniu).
/// `odswiez = false` (WebSocket) przyjmuje ważny token odświeżenia bez wydawania nowego.
fn sesja_z_naglowkow(sesje: &mut Sesje, naglowki: &HeaderMap, odswiez: bool) -> (bool, Option<Sesja>) {
    let cookie = naglowek_latin1(naglowki, "cookie");
    let c = ciasteczka(&cookie);
    let at = ciastko(&c, CIASTKO_AT);
    let rt = ciastko(&c, CIASTKO_RT);
    if !at.is_empty() && sesje.sprawdz(&at) {
        return (true, None);
    }
    if rt.is_empty() {
        return (false, None);
    }
    if !odswiez {
        return (sesje.odczytaj(&rt, "odswiezenie").is_some(), None);
    }
    match sesje.odswiez(&rt) {
        Some(s) => (true, Some(s)),
        None => (false, None),
    }
}

// ----------------------------------------------------------------------------------------------- brama (wejście)

fn publiczna(sciezka: &str) -> bool {
    PUBLICZNE.contains(&sciezka) || PUBLICZNE_PRZEDROSTKI.iter().any(|p| sciezka.starts_with(p))
}

/// Nazwa z nagłówka Host (autorytet, nie URL), małymi literami, albo "" dla wartości niejednoznacznej.
fn nazwa_hosta(autorytet: &str) -> String {
    let v = system::py_strip(autorytet);
    if v.is_empty()
        || v.contains("://")
        || v.chars().any(|c| {
            matches!(
                c,
                '"' | '\'' | '<' | '>' | ' ' | '\n' | '\r' | '\t' | '/' | '?' | '#' | '@' | '\\'
            )
        })
    {
        return String::new();
    }
    if let Some(rest) = v.strip_prefix('[') {
        let Some(koniec) = rest.find(']') else {
            return String::new();
        };
        let host = &rest[..koniec];
        if !host.contains(':') {
            return String::new();
        }
        let reszta = &rest[koniec + 1..];
        if !reszta.is_empty() && !PORT_RE.is_match(reszta) {
            return String::new();
        }
        return host.to_lowercase();
    }
    if v.matches(':').count() > 1 {
        return String::new();
    }
    if let Some((host, port)) = v.rsplit_once(':') {
        if host.is_empty() || port.is_empty() || !port.chars().all(|c| c.is_numeric()) {
            return String::new();
        }
        return host.to_lowercase();
    }
    v.to_lowercase()
}

fn origin_dobry(origin: &str, hosty: &[String]) -> bool {
    if origin.is_empty() {
        return true;
    }
    let Some((schemat, reszta)) = origin.split_once("://") else {
        return false;
    };
    if schemat != "http" && schemat != "https" {
        return false;
    }
    let nazwa = nazwa_hosta(reszta);
    hosty.iter().any(|h| h == &nazwa)
}

/// Cel po zalogowaniu: ścieżka strony, nie `/api` i nie trasy logowania. `\` przeglądarka czyta jak `/`, a znaki
/// sterujące pomija, więc `/\zly.example` to obca strona.
fn bezpieczny_next(sciezka: &str, zapytanie: &str) -> String {
    if !sciezka.starts_with('/')
        || sciezka.starts_with("//")
        || sciezka.contains(|c: char| c == '\\' || c.is_control())
        || sciezka == "/api"
        || sciezka.starts_with("/api/")
    {
        return String::new();
    }
    if sciezka.starts_with("/login") || sciezka.starts_with("/auth/") {
        return String::new();
    }
    if zapytanie.is_empty() {
        sciezka.to_owned()
    } else {
        format!("{sciezka}?{zapytanie}")
    }
}

fn rozbij_next(tekst: &str) -> (String, String) {
    let mut url = tekst.trim_start_matches(|c: char| c <= ' ').to_owned();
    if url.contains('\t') {
        url = url.replace('\t', "");
    }
    if url.contains('\r') {
        url = url.replace('\r', "");
    }
    if url.contains('\n') {
        url = url.replace('\n', "");
    }
    if let Some(i) = url.find(':')
        && i > 0
        && url.as_bytes()[0].is_ascii_alphabetic()
        && url[..i]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return (String::new(), String::new());
    }
    let mut reszta = url.as_str();
    if let Some(rest) = reszta.strip_prefix("//") {
        let koniec = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        if !rest[..koniec].is_empty() {
            return (String::new(), String::new());
        }
        reszta = &rest[koniec..];
    }
    let bez_fragmentu = reszta.split('#').next().unwrap_or("");
    match bez_fragmentu.split_once('?') {
        Some((s, q)) => (s.to_owned(), q.to_owned()),
        None => (bez_fragmentu.to_owned(), String::new()),
    }
}

fn sciezka_asgi(raw: &str) -> String {
    percent_encoding::percent_decode_str(raw)
        .decode_utf8_lossy()
        .into_owned()
}

fn quote_python(tekst: &str) -> String {
    percent_encoding::utf8_percent_encode(tekst, QUOTE_USTAW).to_string()
}

fn latin1_bytes(tekst: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(tekst.len());
    for c in tekst.chars() {
        let kod = u32::from(c);
        if kod > 0xFF {
            return None;
        }
        out.push(kod as u8);
    }
    Some(out)
}

fn znajdz(stog: &[u8], igla: &[u8]) -> Option<usize> {
    if igla.is_empty() {
        return Some(0);
    }
    stog.windows(igla.len()).position(|okno| okno == igla)
}

fn z_kluczem_sesji(html: &[u8], klucz: Option<&str>) -> Vec<u8> {
    let Some(klucz) = klucz else {
        return html.to_vec();
    };
    if klucz.is_empty() || znajdz(html, b"__HERMES_SESSION_TOKEN__").is_some() {
        return html.to_vec();
    }
    let mut szukaj = 0usize;
    while let Some(wzgled) = znajdz(&html[szukaj..], b"<script>") {
        let po = szukaj + wzgled + b"<script>".len();
        let reszta = &html[po..];
        let koniec = reszta.iter().position(|&b| b == b'<').unwrap_or(reszta.len());
        if znajdz(&reszta[..koniec], b"window.__HERMES_BASE_PATH__=").is_some() {
            let mut tekst = String::new();
            napis_json_ascii(klucz, &mut tekst);
            let tekst = tekst.replace("</", "<\\/");
            let wstawka = format!("window.__HERMES_SESSION_TOKEN__={tekst};");
            let mut wynik = Vec::with_capacity(html.len() + wstawka.len());
            wynik.extend_from_slice(&html[..po]);
            wynik.extend_from_slice(wstawka.as_bytes());
            wynik.extend_from_slice(&html[po..]);
            return wynik;
        }
        szukaj = po;
    }
    html.to_vec()
}

fn ze_znaczniki(html: &[u8]) -> Vec<u8> {
    if znajdz(html, b"apple-mobile-web-app-capable").is_some() {
        return html.to_vec();
    }
    let mut i = 0usize;
    while i + 5 <= html.len() {
        if html[i..i + 5].eq_ignore_ascii_case(b"<head")
            && let Some(wzgled) = html[i + 5..].iter().position(|&b| b == b'>')
        {
            let po = i + 5 + wzgled + 1;
            let mut wynik = Vec::with_capacity(html.len() + ZNACZNIKI_APLIKACJI.len());
            wynik.extend_from_slice(&html[..po]);
            wynik.extend_from_slice(ZNACZNIKI_APLIKACJI.as_bytes());
            wynik.extend_from_slice(&html[po..]);
            return wynik;
        }
        i += 1;
    }
    html.to_vec()
}

/// Strona logowania z `data-jezyk` na `<html>`: przeglądarka bez wybranego języka nie wie, czy to nowa osoba.
fn z_jezykiem(html: &[u8], jezyk: &str) -> Vec<u8> {
    let Some(i) = znajdz(html, b"<html").filter(|_| !jezyk.is_empty()) else {
        return html.to_vec();
    };
    let (przed, po) = html.split_at(i + 5);
    [przed, format!(" data-jezyk=\"{jezyk}\"").as_bytes(), po].concat()
}

// ----------------------------------------------------------------------------------------------- odpowiedzi

fn pusta(status: StatusCode) -> Response {
    let mut odp = Response::new(Body::empty());
    *odp.status_mut() = status;
    odp
}

fn odpowiedz(kod: u16, tresc: Vec<u8>, typ: &'static str, dodatkowe: Vec<(&'static str, Vec<u8>)>) -> Response {
    let dlugosc = tresc.len();
    let mut odp = Response::new(Body::from(tresc));
    *odp.status_mut() = StatusCode::from_u16(kod).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let naglowki = odp.headers_mut();
    naglowki.insert(header::CONTENT_TYPE, HeaderValue::from_static(typ));
    if let Ok(v) = HeaderValue::from_str(&dlugosc.to_string()) {
        naglowki.insert(header::CONTENT_LENGTH, v);
    }
    naglowki.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    for (nazwa, wartosc) in dodatkowe {
        if let Ok(v) = HeaderValue::from_bytes(&wartosc) {
            naglowki.append(HeaderName::from_static(nazwa), v);
        }
    }
    odp
}

fn json_python(kod: u16, wartosc: &Value) -> Response {
    let tresc = fjson::dumps(wartosc, false, false, None).into_bytes();
    odpowiedz(kod, tresc, "application/json; charset=utf-8", Vec::new())
}

fn dodaj_ciastka(odp: &mut Response, lista: Vec<(&'static str, String)>) {
    for (nazwa, wartosc) in lista {
        if let Ok(v) = HeaderValue::from_str(&wartosc) {
            odp.headers_mut().append(HeaderName::from_static(nazwa), v);
        }
    }
}

fn ostatni_naglowek<'a>(naglowki: &'a HeaderMap, nazwa: &str) -> Option<&'a HeaderValue> {
    naglowki.get_all(nazwa).iter().next_back()
}

fn trim_ascii_bytes(mut b: &[u8]) -> &[u8] {
    while let Some((&p, reszta)) = b.split_first() {
        if matches!(p, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
            b = reszta;
        } else {
            break;
        }
    }
    while let Some((&k, reszta)) = b.split_last() {
        if matches!(k, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
            b = reszta;
        } else {
            break;
        }
    }
    b
}

fn spakuj_gzip(dane: &[u8]) -> Option<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::new(6));
    encoder.write_all(dane).ok()?;
    encoder.finish().ok()
}

struct GzipInfo {
    get: bool,
    gzip: bool,
    sciezka: String,
}

impl GzipInfo {
    fn z_req(req: &Request, sciezka: &str) -> Self {
        let get = req.method().as_str() == "GET";
        let gzip = req
            .headers()
            .get_all(header::ACCEPT_ENCODING)
            .iter()
            .next_back()
            .map(|v| v.as_bytes().iter().map(|b| b.to_ascii_lowercase()).collect::<Vec<u8>>())
            .is_some_and(|v| v.windows(4).any(|w| w == b"gzip".as_slice()));
        Self {
            get,
            gzip,
            sciezka: sciezka.to_owned(),
        }
    }
}

async fn moze_gzip(odp: Response, info: &GzipInfo) -> Response {
    if !info.get || !info.gzip || odp.status() != StatusCode::OK {
        return odp;
    }
    let dlugosc_bajty = match ostatni_naglowek(odp.headers(), "content-length") {
        Some(v) => v.as_bytes().to_vec(),
        None => return odp,
    };
    if dlugosc_bajty.is_empty() || !dlugosc_bajty.iter().all(|b| b.is_ascii_digit()) {
        return odp;
    }
    let dlugosc_ok = std::str::from_utf8(&dlugosc_bajty)
        .ok()
        .and_then(|s| s.parse::<u128>().ok())
        .is_some_and(|n| (GZIP_MIN..=GZIP_MAKS).contains(&n));
    if !dlugosc_ok || odp.headers().contains_key(header::CONTENT_ENCODING) {
        return odp;
    }
    let typ_ok = match ostatni_naglowek(odp.headers(), "content-type") {
        Some(v) => {
            let b = v.as_bytes();
            let czesc = b.split(|&x| x == b';').next().unwrap_or(&[]);
            let czesc = trim_ascii_bytes(czesc);
            GZIP_TYPY.contains(&czesc)
        }
        None => false,
    };
    if !typ_ok {
        return odp;
    }
    let etag = ostatni_naglowek(odp.headers(), "etag")
        .map(|v| v.as_bytes().to_vec())
        .unwrap_or_default();
    let klucz: KluczGzip = (info.sciezka.clone(), dlugosc_bajty, etag);
    let (czesci, cialo) = odp.into_parts();
    let tresc = match to_bytes(cialo, usize::MAX).await {
        Ok(b) => b,
        Err(_) => return pusta(StatusCode::INTERNAL_SERVER_ERROR),
    };
    let z_pamieci = {
        let pamiec = zablokuj(&GZIP_PAMIEC);
        pamiec.iter().find(|(k, _)| k == &klucz).map(|(_, v)| v.clone())
    };
    let spakowane = match z_pamieci {
        Some(v) => v,
        None => {
            let wynik = if tresc.len() > 256 * 1024 {
                let dane = tresc.clone();
                match spawn_blocking(move || spakuj_gzip(&dane)).await {
                    Ok(Some(v)) => Some(v),
                    _ => None,
                }
            } else {
                spakuj_gzip(&tresc)
            };
            let Some(v) = wynik else {
                return Response::from_parts(czesci, Body::from(tresc));
            };
            let v = Bytes::from(v);
            if info.sciezka.starts_with("/assets/") && !klucz.2.is_empty() {
                let mut pamiec = zablokuj(&GZIP_PAMIEC);
                if pamiec.len() >= 64 {
                    pamiec.remove(0);
                }
                pamiec.push((klucz, v.clone()));
            }
            v
        }
    };
    if spakowane.len() >= tresc.len() {
        return Response::from_parts(czesci, Body::from(tresc));
    }
    let mut czesci = czesci;
    czesci.headers.remove(header::CONTENT_LENGTH);
    czesci.headers.remove(header::VARY);
    czesci
        .headers
        .append(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    czesci
        .headers
        .append(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    if let Ok(v) = HeaderValue::from_str(&spakowane.len().to_string()) {
        czesci.headers.append(header::CONTENT_LENGTH, v);
    }
    Response::from_parts(czesci, Body::from(spakowane))
}

async fn html_aplikacji(odp: Response, klucz: &str) -> Response {
    if odp.status() != StatusCode::OK {
        return odp;
    }
    let typ = match ostatni_naglowek(odp.headers(), "content-type") {
        Some(v) => v.as_bytes().to_vec(),
        None => return odp,
    };
    if !typ.starts_with(b"text/html") {
        return odp;
    }
    let (mut czesci, cialo) = odp.into_parts();
    let bajty = match to_bytes(cialo, usize::MAX).await {
        Ok(b) => b,
        Err(_) => return pusta(StatusCode::INTERNAL_SERVER_ERROR),
    };
    let nowe = ze_znaczniki(&z_kluczem_sesji(&bajty, Some(klucz)));
    czesci.headers.remove(header::CONTENT_LENGTH);
    if let Ok(v) = HeaderValue::from_str(&nowe.len().to_string()) {
        czesci.headers.append(header::CONTENT_LENGTH, v);
    }
    Response::from_parts(czesci, Body::from(nowe))
}

fn bez_strony(odp: Response) -> Response {
    let html = odp.headers().get_all(header::CONTENT_TYPE).iter().any(|v| {
        let b = trim_ascii_bytes(v.as_bytes());
        b.len() >= 9 && b[..9].eq_ignore_ascii_case(b"text/html")
    });
    if html {
        return odpowiedz(
            404,
            b"{\"detail\":\"Not Found\"}".to_vec(),
            "application/json",
            Vec::new(),
        );
    }
    odp
}

// ----------------------------------------------------------------------------------------------- brama

fn jest_ws(req: &Request) -> bool {
    req.headers()
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("websocket")))
}

fn na_https(req: &Request, sciezka: &str) -> bool {
    let metoda = req.method().as_str();
    if !(metoda == "GET" || metoda == "HEAD") || sciezka.starts_with("/api/") {
        return false;
    }
    if naglowek_latin1(req.headers(), "x-forwarded-proto").to_lowercase() == "https" {
        return false;
    }
    let cel = naglowek_latin1(req.headers(), "sec-fetch-dest");
    if !cel.is_empty() {
        cel == "document"
    } else {
        naglowek_latin1(req.headers(), "accept").contains("text/html")
    }
}

fn jak_lokalne(mut req: Request, lokalny: &str) -> Request {
    for nazwa in NAGLOWKI_POSREDNIKA {
        req.headers_mut().remove(nazwa);
    }
    let ile_host = req.headers().get_all(header::HOST).iter().count();
    if ile_host > 0 {
        req.headers_mut().remove(header::HOST);
        if let Ok(v) = HeaderValue::from_str(lokalny) {
            for _ in 0..ile_host {
                req.headers_mut().append(header::HOST, v.clone());
            }
        }
    }
    let ile_origin = req.headers().get_all(header::ORIGIN).iter().count();
    if ile_origin > 0 {
        req.headers_mut().remove(header::ORIGIN);
        if let Ok(v) = HeaderValue::from_str(&format!("http://{lokalny}")) {
            for _ in 0..ile_origin {
                req.headers_mut().append(header::ORIGIN, v.clone());
            }
        }
    }
    req
}

async fn wywolaj_lokalny(lokalny: &Router, req: Request) -> Response {
    match lokalny.clone().oneshot(req).await {
        Ok(odp) => odp,
        Err(never) => match never {},
    }
}

fn bez_sesji(sciezka: &str, zapytanie: &str, metoda: &str) -> Response {
    let nastepny = bezpieczny_next(sciezka, zapytanie);
    let logowanie = if nastepny.is_empty() {
        "/login".to_owned()
    } else {
        format!("/login?next={}", quote_python(&nastepny))
    };
    if sciezka.starts_with("/api/") || !(metoda == "GET" || metoda == "HEAD") {
        let mut m = Map::new();
        m.insert("error".to_owned(), Value::String("unauthenticated".to_owned()));
        m.insert("detail".to_owned(), Value::String("Unauthorized".to_owned()));
        m.insert("login_url".to_owned(), Value::String(logowanie));
        m.insert("jarvo".to_owned(), Value::String("panel-siec".to_owned()));
        json_python(401, &Value::Object(m))
    } else {
        let lok = latin1_bytes(&logowanie).unwrap_or_default();
        odpowiedz(302, Vec::new(), "text/plain; charset=utf-8", vec![("location", lok)])
    }
}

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

async fn logowanie(stan: Arc<BramkaStan>, req: Request) -> Response {
    let klient = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip().to_string())
        .unwrap_or_default();
    let teraz = Instant::now();
    let proby = {
        let zle = zablokuj(&stan.zle_klucze);
        zle.get(&klient)
            .map(|lista| {
                lista
                    .iter()
                    .copied()
                    .filter(|t| teraz.saturating_duration_since(*t) < Duration::from_secs(60))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    if proby.len() >= PROBY_LOGOWANIA {
        return json_python(429, &json!({"detail": "Za dużo prób logowania. Odczekaj chwilę."}));
    }
    let cialo = match to_bytes(req.into_body(), 8193).await {
        Ok(b) if b.len() <= 8192 => b,
        _ => {
            return json_python(400, &json!({"detail": "Oczekiwany JSON z polem password"}));
        }
    };
    let dane = match parsuj_json_py(&cialo) {
        Some(Value::Object(m)) => m,
        _ => {
            return json_python(400, &json!({"detail": "Oczekiwany JSON z polem password"}));
        }
    };
    let haslo = dane
        .get("password")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_default();
    let sesje_arc = stan.sesje.clone();
    let wynik = spawn_blocking(move || {
        let mut sesje = zablokuj(&sesje_arc);
        sesje.zaloguj(&haslo)
    })
    .await;
    let sesja = match wynik {
        Ok(Some(s)) => s,
        Ok(None) => {
            {
                let mut zle = zablokuj(&stan.zle_klucze);
                if zle.len() > 1024 {
                    zle.clear();
                }
                let wpis = zle.entry(klient).or_default();
                *wpis = proby;
                wpis.push(teraz);
            }
            return json_python(401, &json!({"detail": "Invalid credentials"}));
        }
        Err(_) => return pusta(StatusCode::INTERNAL_SERVER_ERROR),
    };
    let nastepny = dane
        .get("next")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_default();
    let (sciezka_next, query_next) = rozbij_next(&nastepny);
    let cel = bezpieczny_next(&sciezka_next, &query_next);
    let cel = if cel.is_empty() { "/".to_owned() } else { cel };
    let mut out = Map::new();
    out.insert("ok".to_owned(), Value::Bool(true));
    out.insert("next".to_owned(), Value::String(cel));
    let tresc = fjson::dumps(&Value::Object(out), true, false, None).into_bytes();
    let dodatkowe = ustaw_ciastka(&sesja)
        .into_iter()
        .map(|(n, v)| (n, v.into_bytes()))
        .collect();
    odpowiedz(200, tresc, "application/json; charset=utf-8", dodatkowe)
}

async fn obsluz_logowanie(
    stan: Arc<BramkaStan>,
    req: Request,
    sciezka: &str,
    metoda: &str,
    gzip: &GzipInfo,
) -> Response {
    match (sciezka, metoda) {
        ("/login", "GET" | "HEAD") => {
            let plik = stan.katalog_wtyczki.join("logowanie.html");
            let html = match fs::read(&plik) {
                Ok(b) if !b.is_empty() => b,
                _ => PROSTE_LOGOWANIE.as_bytes().to_vec(),
            };
            let html = z_jezykiem(&ze_znaczniki(&html), crate::aplikacja::jezyk_logowania(&stan.user_md));
            let odp = odpowiedz(200, html, "text/html; charset=utf-8", Vec::new());
            moze_gzip(odp, gzip).await
        }
        ("/auth/password-login", "POST") => logowanie(stan, req).await,
        ("/auth/logout", "GET" | "POST") => {
            let mut dodatkowe = Vec::with_capacity(10);
            dodatkowe.push(("location", b"/login".to_vec()));
            for (nazwa, wartosc) in skasuj_ciastka() {
                dodatkowe.push((nazwa, wartosc.into_bytes()));
            }
            odpowiedz(302, Vec::new(), "text/plain; charset=utf-8", dodatkowe)
        }
        _ => json_python(405, &json!({"detail": "Method Not Allowed"})),
    }
}

async fn obsluz(State(stan): State<Arc<BramkaStan>>, req: Request) -> Response {
    let ws = jest_ws(&req);
    let host = naglowek_latin1(req.headers(), "host");
    let host_nazwa = nazwa_hosta(&host);
    if !stan.hosty.iter().any(|h| h == &host_nazwa) {
        return if ws {
            pusta(StatusCode::FORBIDDEN)
        } else {
            json_python(400, &json!({"detail": ODMOWA_HOSTA}))
        };
    }
    let origin = naglowek_latin1(req.headers(), "origin");
    if !origin_dobry(&origin, &stan.hosty) {
        return if ws {
            pusta(StatusCode::FORBIDDEN)
        } else {
            json_python(403, &json!({"detail": "Origin spoza panelu Jarva"}))
        };
    }
    let raw_path = req.uri().path();
    let raw_path = if raw_path.is_empty() { "/" } else { raw_path };
    let sciezka = sciezka_asgi(raw_path);
    let query = req.uri().query().unwrap_or("").to_owned();
    if ws {
        let wazna = {
            let mut sesje = zablokuj(&stan.sesje);
            sesja_z_naglowkow(&mut sesje, req.headers(), false).0
        };
        if !wazna {
            return pusta(StatusCode::FORBIDDEN);
        }
        let req = jak_lokalne(req, &stan.lokalny_autorytet);
        return wywolaj_lokalny(&stan.lokalny, req).await;
    }
    if !stan.https.is_empty() && na_https(&req, &sciezka) {
        let cel = format!(
            "https://{}{}{}",
            stan.https,
            sciezka,
            if query.is_empty() {
                String::new()
            } else {
                format!("?{query}")
            }
        );
        let Some(lok) = latin1_bytes(&cel) else {
            return pusta(StatusCode::INTERNAL_SERVER_ERROR);
        };
        return odpowiedz(302, Vec::new(), "text/plain; charset=utf-8", vec![("location", lok)]);
    }
    let metoda = req.method().as_str().to_owned();
    let gzip = GzipInfo::z_req(&req, &sciezka);
    if (metoda == "GET" || metoda == "HEAD")
        && (sciezka == IKONA_180 || sciezka == IKONA_512 || sciezka == MANIFEST_SCIEZKA)
    {
        let odp = if sciezka == MANIFEST_SCIEZKA {
            odpowiedz(
                200,
                MANIFEST.as_bytes().to_vec(),
                "application/manifest+json",
                vec![("cache-control", b"public, max-age=86400".to_vec())],
            )
        } else {
            let nazwa = if sciezka == IKONA_180 {
                "ikona-180.png"
            } else {
                "ikona-512.png"
            };
            match fs::read(stan.katalog_wtyczki.join(nazwa)) {
                Ok(tresc) => odpowiedz(
                    200,
                    tresc,
                    "image/png",
                    vec![("cache-control", b"public, max-age=86400".to_vec())],
                ),
                Err(_) => json_python(404, &json!({"detail": "Not Found"})),
            }
        };
        return moze_gzip(odp, &gzip).await;
    }
    if TRASY_LOGOWANIA.contains(&sciezka.as_str()) {
        return obsluz_logowanie(stan.clone(), req, &sciezka, &metoda, &gzip).await;
    }
    if publiczna(&sciezka) {
        let req = jak_lokalne(req, &stan.lokalny_autorytet);
        let odp = wywolaj_lokalny(&stan.lokalny, req).await;
        let odp = bez_strony(odp);
        return moze_gzip(odp, &gzip).await;
    }
    let (wazna, nowa) = {
        let mut sesje = zablokuj(&stan.sesje);
        sesja_z_naglowkow(&mut sesje, req.headers(), true)
    };
    if !wazna && !crate::pliki::wpuszcza_bilet(req.method(), &sciezka, req.uri().query()) {
        return bez_sesji(&sciezka, &query, &metoda);
    }
    let req = jak_lokalne(req, &stan.lokalny_autorytet);
    let mut odp = wywolaj_lokalny(&stan.lokalny, req).await;
    if let Some(sesja) = nowa {
        dodaj_ciastka(&mut odp, ustaw_ciastka(&sesja));
    }
    let odp = html_aplikacji(odp, stan.klucz.as_str()).await;
    moze_gzip(odp, &gzip).await
}

// ----------------------------------------------------------------------------------------------- nasłuch w procesie

struct BramkaStan {
    lokalny: Router,
    klucz: Arc<String>,
    hosty: Vec<String>,
    https: String,
    lokalny_autorytet: String,
    sesje: Arc<Mutex<Sesje>>,
    zle_klucze: Mutex<HashMap<String, Vec<Instant>>>,
    katalog_wtyczki: PathBuf,
    user_md: PathBuf,
}

struct Nasluch {
    handle: Option<JoinHandle<()>>,
    stop: Option<oneshot::Sender<()>>,
}

impl Drop for Nasluch {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Cel {
    adres: String,
    nazwa: String,
    https: bool,
}

struct Petla {
    sc: Sciezki,
    port: u16,
    lokalny: Router,
    klucz: Arc<String>,
    katalog_wtyczki: PathBuf,
    sesje: Arc<Mutex<Sesje>>,
    nasluch: Option<Nasluch>,
    cel: Option<Cel>,
    ostatni_blad: String,
}

impl Drop for Petla {
    fn drop(&mut self) {
        let mial_nasluch = self.nasluch.is_some();
        let nasluch = self.nasluch.take();
        if mial_nasluch || self.cel.is_some() {
            drop(nasluch);
            crate::linki::podglad_w_sieci(None);
            let adres = self.cel.as_ref().map(|c| c.adres.as_str()).unwrap_or("").to_owned();
            zapisz_stan(
                &self.sc,
                vec![
                    ("nasluch", Value::Bool(false)),
                    ("adres", Value::String(adres)),
                    ("port", Value::Number(u64::from(self.port).into())),
                    ("blad", Value::Null),
                ],
            );
        }
    }
}

fn tekst_bledu_os(e: &io::Error) -> String {
    let tekst = e.to_string();
    if let Some(i) = tekst.rfind(" (os error ")
        && tekst.ends_with(')')
    {
        return tekst[..i].to_owned();
    }
    tekst
}

impl Petla {
    async fn zatrzymaj_nasluch(&mut self) {
        if let Some(mut nasluch) = self.nasluch.take() {
            if let Some(stop) = nasluch.stop.take() {
                let _ = stop.send(());
            }
            let zakonczone = match nasluch.handle.as_mut() {
                Some(handle) => tokio::time::timeout(Duration::from_secs(ZAMKNIECIE_SEKUND), handle)
                    .await
                    .is_ok(),
                None => true,
            };
            if !zakonczone && let Some(handle) = nasluch.handle.take() {
                handle.abort();
                let _ = handle.await;
            }
        }
    }

    async fn uruchom_nasluch(&self, cel: &Cel) -> Result<Nasluch, String> {
        let ma_sekret = {
            let mut sesje = zablokuj(&self.sesje);
            sesje.sekret().is_some()
        };
        if !ma_sekret {
            return Err(format!(
                "brak sekretu sesji {} (jarvo panel siec on)",
                self.sc.sekret.display()
            ));
        }
        let listener = match TcpListener::bind((cel.adres.as_str(), self.port)).await {
            Ok(l) => l,
            Err(e) => {
                return Err(format!("{}:{}: {}", cel.adres, self.port, tekst_bledu_os(&e)));
            }
        };
        let mut hosty = vec![cel.adres.to_lowercase()];
        if !cel.nazwa.is_empty() {
            hosty.push(cel.nazwa.clone());
        }
        let stan = Arc::new(BramkaStan {
            lokalny: self.lokalny.clone(),
            klucz: self.klucz.clone(),
            hosty,
            https: if cel.https { cel.nazwa.clone() } else { String::new() },
            lokalny_autorytet: format!("127.0.0.1:{}", self.port),
            sesje: self.sesje.clone(),
            zle_klucze: Mutex::new(HashMap::new()),
            katalog_wtyczki: self.katalog_wtyczki.clone(),
            user_md: self.sc.user_md.clone(),
        });
        let app = Router::new().fallback(obsluz).with_state(stan);
        let (stop, stop_rx) = oneshot::channel::<()>();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(
                crate::bez_zwloki(listener),
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(async move {
                let _ = stop_rx.await;
            })
            .await;
        });
        Ok(Nasluch {
            handle: Some(handle),
            stop: Some(stop),
        })
    }

    async fn krok(&mut self) {
        let u = ustawienia(&self.sc);
        let nowy_cel = if u.wlaczony && self.port != 0 {
            Some(Cel {
                adres: u.adres.clone(),
                nazwa: u.nazwa.clone(),
                https: u.https,
            })
        } else {
            None
        };
        if nowy_cel != self.cel && self.nasluch.is_some() {
            self.zatrzymaj_nasluch().await;
            let _ = tokio::task::spawn_blocking(|| crate::linki::podglad_w_sieci(None)).await;
            self.cel = None;
            zapisz_stan(
                &self.sc,
                vec![
                    ("nasluch", Value::Bool(false)),
                    ("adres", Value::String(u.adres.clone())),
                    ("port", Value::Number(u64::from(self.port).into())),
                    ("blad", Value::Null),
                ],
            );
        }
        if let Some(cel) = nowy_cel.clone() {
            if self.nasluch.is_none() {
                match self.uruchom_nasluch(&cel).await {
                    Ok(nasluch) => {
                        self.nasluch = Some(nasluch);
                        self.cel = Some(cel.clone());
                        self.ostatni_blad.clear();
                        let adres = cel.adres.clone();
                        let _ =
                            tokio::task::spawn_blocking(move || crate::linki::podglad_w_sieci(Some(adres.as_str())))
                                .await;
                        zapisz_stan(
                            &self.sc,
                            vec![
                                ("nasluch", Value::Bool(true)),
                                ("adres", Value::String(cel.adres.clone())),
                                ("nazwa", Value::String(cel.nazwa.clone())),
                                ("port", Value::Number(u64::from(self.port).into())),
                                ("blad", Value::Null),
                                ("od", Value::String(teraz_iso())),
                            ],
                        );
                    }
                    Err(blad) => {
                        if blad != self.ostatni_blad {
                            self.ostatni_blad = blad.clone();
                            zapisz_stan(
                                &self.sc,
                                vec![
                                    ("nasluch", Value::Bool(false)),
                                    ("adres", Value::String(cel.adres.clone())),
                                    ("nazwa", Value::String(cel.nazwa.clone())),
                                    ("port", Value::Number(u64::from(self.port).into())),
                                    ("blad", Value::String(blad)),
                                ],
                            );
                        }
                    }
                }
            }
        } else if self.cel.is_none() && czytaj_json_dict(&self.sc.stan).get("nasluch").is_some_and(prawdziwa) {
            zapisz_stan(
                &self.sc,
                vec![
                    ("nasluch", Value::Bool(false)),
                    ("adres", Value::String(u.adres.clone())),
                    ("port", Value::Number(u64::from(self.port).into())),
                    ("blad", Value::Null),
                ],
            );
        }
    }

    async fn bieg(mut self) {
        let mut nastepny = tokio::time::Instant::now() + Duration::from_secs(CO_ILE_SEKUND);
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if tokio::time::Instant::now() >= nastepny {
                nastepny = tokio::time::Instant::now() + Duration::from_secs(CO_ILE_SEKUND);
                self.krok().await;
            }
        }
    }
}

/// Dodatkowy nasłuch sieciowy panelu na adresie Tailscale, tylko gdy `panel-siec.json` ma `wlaczony`.
/// Pętla pilnuje ustawień co 5 s (włączenie, wyłączenie, zmiana adresu/nazwy/https), a gniazdo otwiera
/// dopiero dla włączonego konfigu; dla `port == 0` zwraca `Ok(None)` bez nasłuchu.
pub(crate) async fn uruchom(
    home: &std::path::Path,
    port: u16,
    lokalny: axum::Router,
    klucz: Arc<String>,
) -> Result<Option<tokio::task::JoinHandle<()>>, String> {
    let home = system::pathlib(home.as_os_str());
    let env = std::env::var("JARVO_DATA_DIR").ok();
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, env.as_deref());
    let sc = Sciezki::new(&jarvo_dir);
    let katalog_wtyczki = home.join("plugins").join("jarvo-hq").join("dashboard");
    let sesje = Arc::new(Mutex::new(Sesje::new(&sc)));
    let mut petla = Petla {
        sc,
        port,
        lokalny,
        klucz,
        katalog_wtyczki,
        sesje,
        nasluch: None,
        cel: None,
        ostatni_blad: String::new(),
    };
    petla.krok().await;
    if port == 0 {
        return Ok(None);
    }
    let handle = tokio::spawn(async move {
        petla.bieg().await;
    });
    Ok(Some(handle))
}
