//! Dostęp panelu w sieci (hq/plugin/siec.py, jarvo/panel_siec.py): ustawienia i stan nasłuchu, klucze
//! jednorazowe, sesje HMAC i funkcje dla bramy publicznego proxy. Pliki sieci leżą w `<jarvo_dir>`:
//! `konfig/panel-siec.json`, `konfig/panel-siec.sekret`, `wejscie/<sha256 klucza>`, `state/panel-siec.json`;
//! `jarvo_dir` to `hq_hq_core::jarvo_dir(home, JARVO_DATA_DIR)`, a `home` to już korzeń `HERMES_HOME`.
//!
//! Trasy bez prefiksu `/api/plugins/jarvo-hq` (montowane w `main.rs`; zapis chroni globalny CSRF z `main.rs`):
//! - `GET /dostep`: stan `{wlaczony, adres, nazwa, https, port, nasluch, od, blad, klucze, sekret}`; odczyt
//!   przechodzi przez `crate::odmowa_odczytu`.
//! - `POST /dostep`: zmiana ustawień, pola opcjonalne `{wlaczony, adres, nazwa, https}` (pominięte zostają
//!   z bieżących ustawień); waliduje adres i nazwę, przy włączeniu tworzy brakujący sekret sesji; błędy 422
//!   `zly_adres`/`zla_nazwa`, 500 `zapis`; zwraca stan jak `GET /dostep`.
//! - `POST /dostep/paruj {waznosc?}`: klucz jednorazowy (domyślnie 3600 s, ważność ograniczana do 60..86400 s),
//!   odpowiedź `{kod, wygasa, linki}`; 409 `wylaczony`/`brak_sekretu`, 500 `zapis`.
//! - `GET /dostep/sesje?odswiez=1`: bieżąca sesja z ciasteczek `{zalogowany, sesja, sekret, klucze}`;
//!   `odswiez=1` (albo `true`/`tak`) odnawia sesję z RT i ustawia nowe ciasteczka.
//! - `POST /dostep/sesje {kod, next?}`: wymiana klucza jednorazowego na sesję (ciasteczka AT/RT/dostawcy),
//!   odpowiedź `{ok, next}` jak `POST /auth/password-login` bramy; 401 `zly_klucz`.
//! - `DELETE /dostep/sesje` i `POST /dostep/wyloguj`: nowy sekret (każda sesja traci ważność od razu),
//!   odpowiedź 204 z kasowaniem ciasteczek; 500 `zapis`.
//!
//! API bramy publicznego proxy (wejście): `publiczna(sciezka)` (ścieżki bez sesji: logowanie, favicony,
//! `/assets/`, `/fonts/`, `/fonts-terminal/`, `/ds-assets/`), `bezpieczny_next`, `nazwa_hosta`, `ciasteczka`,
//! `ciastko`, `skasuj_ciastka`, `ustaw_ciastka`, `Sesje` (`sekret`, `odczytaj`, `nowa`, `zaloguj`, `sprawdz`,
//! `odswiez`), `sesja_z_naglowkow`, `Sciezki` i `PROBY_LOGOWANIA` (limit 10 złych kluczy na minutę z adresu).
//! Sesje są bezstanowe (HMAC-SHA256 sekretem z pliku czytanym ponownie po zmianie pliku), jak w Pythonie;
//! na dysku nie ma listy sesji, jest tylko licznik ważnych kluczy i bieżąca sesja z ciasteczek.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::net::{IpAddr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use chrono::Local;
use jarvo_rdzen::fundament::json::{self as fjson, prawdziwa, tekst_pythona};
use jarvo_rdzen::fundament::skrot as skrot_rdzen;
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::task::spawn_blocking;
use url::form_urlencoded;

const USTAWIENIA: &str = "panel-siec.json";
const SEKRET: &str = "panel-siec.sekret";
const KLUCZE: &str = "wejscie";
const STAN: &str = "panel-siec.json";
const DOSTAWCA: &str = "jarvo";
const ZNAKI: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const NAJWIECEJ_KLUCZY: usize = 5;
const WAZNOSC_KLUCZA: i64 = 3600;
const WAZNOSC_MAKS: i64 = 24 * 3600;
const CZAS_DOSTEPU: i64 = 12 * 3600;
const CZAS_ODSWIEZENIA: i64 = 30 * 24 * 3600;
const DLUGOSC_PODPISU: usize = 32;

const CIASTKO_AT: &str = "hermes_session_at";
const CIASTKO_RT: &str = "hermes_session_rt";
const CIASTKO_DOSTAWCY: &str = "hermes_session_provider";
const PRZEDROSTKI: [&str; 3] = ["__Host-", "__Secure-", ""];

const PUBLICZNE: [&str; 5] = ["/login", "/auth/password-login", "/auth/logout", "/favicon.ico", "/favicon.svg"];
const PUBLICZNE_PRZEDROSTKI: [&str; 4] = ["/assets/", "/fonts/", "/fonts-terminal/", "/ds-assets/"];
#[allow(dead_code)]
pub(crate) const PROBY_LOGOWANIA: usize = 10;

const CIALO_MAKS: usize = 4096;
const CIALO_PARUJ_MAKS: usize = 1024;

const ZAPIS_SIECI_PL: &str = "Nie udało się zapisać ustawień sieci.";
const ZAPIS_SIECI_EN: &str = "Could not save the network settings.";
const ZAPIS_KLUCZA_PL: &str = "Nie udało się wydać klucza.";
const ZAPIS_KLUCZA_EN: &str = "Could not issue the key.";
const WYLOGUJ_BLAD_PL: &str = "Nie udało się wylogować.";
const WYLOGUJ_BLAD_EN: &str = "Could not log out.";
const ZLY_ADRES_PL: &str =
    "Adres sieci musi być konkretnym adresem IP tego komputera (nie 0.0.0.0, nie 127.0.0.1).";
const ZLY_ADRES_EN: &str =
    "The network address must be a concrete IP address of this computer (not 0.0.0.0, not 127.0.0.1).";
const ZLA_NAZWA_PL: &str = "Nazwa MagicDNS to nie nazwa hosta (np. serwer.tail1234.ts.net).";
const ZLA_NAZWA_EN: &str = "The MagicDNS name is not a valid hostname (e.g. server.tail1234.ts.net).";
const HTTPS_NAZWA_PL: &str = "Do HTTPS potrzebna jest poprawna nazwa MagicDNS.";
const HTTPS_NAZWA_EN: &str = "HTTPS requires a valid MagicDNS name.";
const WYLACZONY_PL: &str =
    "Panel w sieci jest wyłączony, klucz nic by nie otworzył. Najpierw włącz panel w sieci.";
const WYLACZONY_EN: &str =
    "Panel on the network is off; a key would not open anything. Enable the network panel first.";
const BRAK_SEKRETU_PL: &str = "Brak sekretu sesji panelu w sieci. Włącz panel w sieci ponownie.";
const BRAK_SEKRETU_EN: &str = "The network panel has no session secret. Enable the network panel again.";
const ZLY_KLUCZ_PL: &str = "Nieprawidłowy albo wygasły klucz.";
const ZLY_KLUCZ_EN: &str = "Invalid or expired key.";

static WZOR_KLUCZA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\AJRV(-[0-9A-HJKMNP-TV-Z]{4}){3}\z").expect("wzór klucza jednorazowego")
});
static NAZWA_SIECI_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[a-z0-9]([a-z0-9-]{0,62})(\.[a-z0-9]([a-z0-9-]{0,62}))*\z")
        .expect("wzór nazwy MagicDNS")
});
static PORT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A:\d+\z").expect("wzór portu w autorytecie"));
static ZAMEK_ZAPISU: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

const B64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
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
pub(crate) struct Sciezki {
    #[allow(dead_code)]
    pub(crate) jarvo: PathBuf,
    pub(crate) ustawienia: PathBuf,
    pub(crate) sekret: PathBuf,
    pub(crate) klucze: PathBuf,
    pub(crate) stan: PathBuf,
}

impl Sciezki {
    pub(crate) fn new(jarvo_dir: &Path) -> Self {
        let jarvo = system::pathlib(jarvo_dir.as_os_str());
        let ustawienia = system::pathlib(jarvo.join("konfig").join(USTAWIENIA).as_os_str());
        let sekret = system::pathlib(jarvo.join("konfig").join(SEKRET).as_os_str());
        let klucze = system::pathlib(jarvo.join(KLUCZE).as_os_str());
        let stan = system::pathlib(jarvo.join("state").join(STAN).as_os_str());
        Self {
            jarvo,
            ustawienia,
            sekret,
            klucze,
            stan,
        }
    }
}

fn zapisz_atomowo(cel: &Path, tresc: &str, tryb: u32) -> io::Result<()> {
    przenosne::zapisz_atomowo(cel, tresc.as_bytes(), Some(tryb), 20)
        .map_err(|e| io::Error::other(e.to_string()))
}

fn chron(sciezka: &Path, katalog: bool) -> io::Result<()> {
    przenosne::chron(sciezka, Some(katalog)).map_err(|e| io::Error::other(e.to_string()))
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

pub(crate) fn adres_poprawny(adres: &str) -> bool {
    let adres = system::py_strip(adres);
    let Some(ip) = parsuj_ip(adres) else {
        return false;
    };
    match ip {
        IpAddr::V4(v4) => !v4.is_unspecified() && !v4.is_loopback() && !v4.is_multicast(),
        IpAddr::V6(v6) => !v6.is_unspecified() && !v6.is_loopback() && !v6.is_multicast(),
    }
}

pub(crate) fn nazwa_poprawna(nazwa: &str) -> bool {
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

pub(crate) fn ustawienia(sc: &Sciezki) -> Value {
    let d = czytaj_json_dict(&sc.ustawienia);
    let adres = system::py_strip(&tekst_wartosci(d.get("adres"))).to_owned();
    let nazwa = system::py_strip(&tekst_wartosci(d.get("nazwa")))
        .to_lowercase()
        .trim_end_matches('.')
        .to_owned();
    let nazwa = if nazwa_poprawna(&nazwa) { nazwa } else { String::new() };
    let wlaczony = matches!(d.get("wlaczony"), Some(Value::Bool(true))) && adres_poprawny(&adres);
    let https = matches!(d.get("https"), Some(Value::Bool(true))) && !nazwa.is_empty();
    let mut out = Map::new();
    out.insert("wlaczony".to_owned(), Value::Bool(wlaczony));
    out.insert("adres".to_owned(), Value::String(adres));
    out.insert("nazwa".to_owned(), Value::String(nazwa));
    out.insert("https".to_owned(), Value::Bool(https));
    out.insert("kiedy".to_owned(), d.get("kiedy").cloned().unwrap_or(Value::Null));
    Value::Object(out)
}

fn teraz_iso() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub(crate) fn zapisz_ustawienia(
    sc: &Sciezki,
    wlaczony: bool,
    adres: &str,
    nazwa: &str,
    https: bool,
) -> io::Result<Value> {
    let mut d = Map::new();
    d.insert("wlaczony".to_owned(), Value::Bool(wlaczony));
    d.insert("adres".to_owned(), Value::String(adres.to_owned()));
    d.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    d.insert("https".to_owned(), Value::Bool(https));
    d.insert("kiedy".to_owned(), Value::String(teraz_iso()));
    let wartosc = Value::Object(d);
    let tekst = format!("{}\n", fjson::dumps(&wartosc, false, false, Some(2)));
    zapisz_atomowo(&sc.ustawienia, &tekst, 0o600)?;
    Ok(wartosc)
}

pub(crate) fn stan(sc: &Sciezki) -> Value {
    Value::Object(czytaj_json_dict(&sc.stan))
}

pub(crate) fn dostep(sc: &Sciezki) -> Value {
    let u = ustawienia(sc);
    let s = match stan(sc) {
        Value::Object(mapa) => mapa,
        _ => Map::new(),
    };
    let port = s.get("port").cloned().unwrap_or(Value::Null);
    let nasluch = s.get("nasluch").is_some_and(prawdziwa);
    let od = s.get("od").cloned().unwrap_or(Value::Null);
    let blad = s.get("blad").cloned().unwrap_or(Value::Null);
    let mut out = Map::new();
    out.insert(
        "wlaczony".to_owned(),
        u.get("wlaczony").cloned().unwrap_or(Value::Bool(false)),
    );
    out.insert("adres".to_owned(), u.get("adres").cloned().unwrap_or(Value::Null));
    out.insert("nazwa".to_owned(), u.get("nazwa").cloned().unwrap_or(Value::Null));
    out.insert("https".to_owned(), u.get("https").cloned().unwrap_or(Value::Bool(false)));
    out.insert("port".to_owned(), port);
    out.insert("nasluch".to_owned(), Value::Bool(nasluch));
    out.insert("od".to_owned(), od);
    out.insert("blad".to_owned(), blad);
    Value::Object(out)
}

#[allow(dead_code)]
pub(crate) fn zapisz_stan(sc: &Sciezki, pola: Map<String, Value>) {
    let mut d = pola;
    d.insert("pid".to_owned(), Value::Number((u64::from(std::process::id())).into()));
    d.insert("zapisano".to_owned(), Value::String(teraz_iso()));
    let tekst = format!("{}\n", fjson::dumps(&Value::Object(d), false, false, Some(2)));
    let _ = przenosne::zapisz_atomowo(&sc.stan, tekst.as_bytes(), Some(0o644), 20);
}

// ----------------------------------------------------------------------------------------------- sekret i klucze

pub(crate) fn nowy_sekret(sc: &Sciezki) -> io::Result<()> {
    let mut buf = [0u8; 32];
    getrandom::getrandom(&mut buf).map_err(|e| io::Error::other(format!("getrandom: {e}")))?;
    let tresc = format!("{}\n", skrot_rdzen::hex(&buf));
    zapisz_atomowo(&sc.sekret, &tresc, 0o600)
}

pub(crate) fn nowy_kod() -> io::Result<String> {
    let mut buf = [0u8; 12];
    getrandom::getrandom(&mut buf).map_err(|e| io::Error::other(format!("getrandom: {e}")))?;
    let znaki = ZNAKI.as_bytes();
    let mut kod = String::from("JRV");
    for (i, &b) in buf.iter().enumerate() {
        if i % 4 == 0 {
            kod.push('-');
        }
        kod.push(char::from(znaki[usize::from(b & 31)]));
    }
    Ok(kod)
}

pub(crate) fn skrot(kod: &str) -> String {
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

fn sprzataj(katalog: &Path, teraz: f64) -> io::Result<()> {
    let mut wazne: Vec<(i128, PathBuf)> = Vec::new();
    for wpis in fs::read_dir(katalog)? {
        let p = wpis?.path();
        let nazwa = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let zuzyty = nazwa.ends_with(".zuzyty");
        let d = czytaj_json_dict(&p);
        let wygasa_val = d.get("wygasa").cloned().unwrap_or(Value::Number(0i64.into()));
        let wygasa = liczba_calkowita(&wygasa_val);
        let usun = zuzyty || !wygasa.is_some_and(|w| (w as f64) > teraz);
        if usun {
            usun_plik(&p)?;
        } else if let Some(w) = wygasa {
            wazne.push((w, p));
        }
    }
    wazne.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.file_name().cmp(&b.1.file_name()))
    });
    let nadmiar = wazne.len().saturating_sub(NAJWIECEJ_KLUCZY - 1);
    for (_, p) in wazne.into_iter().take(nadmiar) {
        usun_plik(&p)?;
    }
    Ok(())
}

pub(crate) fn wydaj_klucz(sc: &Sciezki, waznosc: i64) -> io::Result<(String, i64)> {
    let waznosc = waznosc.clamp(60, WAZNOSC_MAKS);
    fs::create_dir_all(&sc.klucze)?;
    chron(&sc.klucze, true)?;
    let teraz = teraz_f64();
    sprzataj(&sc.klucze, teraz)?;
    let kod = nowy_kod()?;
    let wygasa = teraz.trunc() as i64 + waznosc;
    let plik = sc.klucze.join(skrot(&kod));
    let mut mapa = Map::new();
    mapa.insert("wygasa".to_owned(), Value::Number(wygasa.into()));
    let tresc = fjson::dumps(&Value::Object(mapa), false, false, None);
    let mut opcje = fs::OpenOptions::new();
    opcje.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opcje.mode(0o600);
    }
    let mut f = opcje.open(&plik)?;
    f.write_all(tresc.as_bytes())?;
    Ok((kod, wygasa))
}

pub(crate) fn zuzyj_klucz(sc: &Sciezki, kod: &str) -> bool {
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

pub(crate) fn wazne_klucze(sc: &Sciezki) -> usize {
    let teraz = teraz_f64();
    let wpisy = match fs::read_dir(&sc.klucze) {
        Ok(rd) => rd,
        Err(_) => return 0,
    };
    let mut licznik = 0;
    for wpis in wpisy {
        let Ok(wpis) = wpis else {
            return 0;
        };
        let p = wpis.path();
        let nazwa = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if nazwa.ends_with(".zuzyty") {
            continue;
        }
        let d = czytaj_json_dict(&p);
        let wygasa = d.get("wygasa").cloned().unwrap_or(Value::Number(0i64.into()));
        if liczba_calkowita(&wygasa).is_some_and(|w| (w as f64) > teraz) {
            licznik += 1;
        }
    }
    licznik
}

// ----------------------------------------------------------------------------------------------- sesje (HMAC)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Odcisk {
    mtime_ns: i128,
    size: u64,
    ino: u64,
}

fn teraz_f64() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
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
    if cyfry.len() % 2 != 0 {
        return None;
    }
    Some(cyfry.chunks_exact(2).map(|p| (p[0] << 4) | p[1]).collect())
}

fn hmac_sha256(klucz: &[u8], dane: &[u8]) -> [u8; 32] {
    const ROZMIAR: usize = 64;
    let mut k = [0u8; ROZMIAR];
    if klucz.len() > ROZMIAR {
        let skrot_klucza = Sha256::digest(klucz);
        k[..32].copy_from_slice(&skrot_klucza);
    } else {
        k[..klucz.len()].copy_from_slice(klucz);
    }
    let mut ipad = [0x36u8; ROZMIAR];
    let mut opad = [0x5cu8; ROZMIAR];
    for i in 0..ROZMIAR {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut wewn = Sha256::new();
    wewn.update(ipad);
    wewn.update(dane);
    let wewn = wewn.finalize();
    let mut zewn = Sha256::new();
    zewn.update(opad);
    zewn.update(wewn);
    let wynik = zewn.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&wynik);
    out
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
    let mut znaki: Vec<u8> = Vec::new();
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
pub(crate) struct Sesja {
    pub(crate) kto: String,
    pub(crate) wygasa: i64,
    pub(crate) at: String,
    pub(crate) rt: String,
}

impl std::fmt::Debug for Sesja {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sesja")
            .field("kto", &self.kto)
            .field("wygasa", &self.wygasa)
            .finish_non_exhaustive()
    }
}

impl Sesja {
    pub(crate) fn wartosc(&self) -> Value {
        let mut m = Map::new();
        m.insert("kto".to_owned(), Value::String(self.kto.clone()));
        m.insert("wygasa".to_owned(), Value::Number(self.wygasa.into()));
        m.insert("at".to_owned(), Value::String(self.at.clone()));
        m.insert("rt".to_owned(), Value::String(self.rt.clone()));
        Value::Object(m)
    }
}

/// Tokeny sesji: base64url(JSON + HMAC-SHA256) sekretem z pliku (czytanym ponownie po zmianie pliku, więc
/// zmiana sekretu działa od razu). Bez sekretu nie ma sesji.
pub(crate) struct Sesje {
    sc: Sciezki,
    sekret_cache: Option<Vec<u8>>,
    odcisk: Option<Odcisk>,
}

impl std::fmt::Debug for Sesje {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sesje")
            .field("sc", &self.sc)
            .finish_non_exhaustive()
    }
}

impl Sesje {
    pub(crate) fn new(sc: &Sciezki) -> Self {
        Self {
            sc: sc.clone(),
            sekret_cache: None,
            odcisk: None,
        }
    }

    pub(crate) fn sekret(&mut self) -> Option<Vec<u8>> {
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

    pub(crate) fn odczytaj(&mut self, token: &str, rodzaj: &str) -> Option<Map<String, Value>> {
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
        let oczekiwany = hmac_sha256(&sekret, surowe);
        let oczekiwany_bajty: &[u8] = &oczekiwany;
        if !bool::from(podpis.ct_eq(oczekiwany_bajty)) {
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

    pub(crate) fn nowa(&mut self, kto: &str) -> Option<Sesja> {
        let sekret = self.sekret()?;
        let teraz = teraz_f64().trunc() as i64;
        let wygasa = teraz + CZAS_DOSTEPU;
        let at = podpisz(kto, "dostep", wygasa, &sekret);
        let rt = podpisz(kto, "odswiezenie", teraz + CZAS_ODSWIEZENIA, &sekret);
        Some(Sesja {
            kto: kto.to_owned(),
            wygasa,
            at,
            rt,
        })
    }

    pub(crate) fn zaloguj(&mut self, kod: &str) -> Option<Sesja> {
        if self.sekret().is_none() || !zuzyj_klucz(&self.sc, kod) {
            return None;
        }
        self.nowa("wlasciciel")
    }

    pub(crate) fn sprawdz(&mut self, at: &str) -> Option<Value> {
        let t = self.odczytaj(at, "dostep")?;
        let mut m = Map::new();
        m.insert("kto".to_owned(), Value::String(tekst_lub(t.get("kto"), "")));
        m.insert("wygasa".to_owned(), t.get("wygasa").cloned().unwrap_or(Value::Null));
        m.insert("at".to_owned(), Value::String(at.to_owned()));
        m.insert("rt".to_owned(), Value::String(String::new()));
        Some(Value::Object(m))
    }

    pub(crate) fn odswiez(&mut self, rt: &str) -> Option<Sesja> {
        let t = self.odczytaj(rt, "odswiezenie")?;
        let kto = tekst_lub(t.get("kto"), "wlasciciel");
        self.nowa(&kto)
    }
}

fn podpisz(kto: &str, rodzaj: &str, wygasa: i64, sekret: &[u8]) -> String {
    let surowe = payload_podpisu(kto, rodzaj, wygasa);
    let podpis = hmac_sha256(sekret, &surowe);
    let mut blob = surowe;
    blob.extend_from_slice(&podpis);
    b64_url(&blob)
}

// ----------------------------------------------------------------------------------------------- ciasteczka

pub(crate) fn ciasteczka(naglowek: &str) -> HashMap<String, String> {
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

pub(crate) fn ciastko(c: &HashMap<String, String>, nazwa: &str) -> String {
    for p in PRZEDROSTKI {
        let klucz = format!("{p}{nazwa}");
        if let Some(v) = c.get(&klucz).filter(|v| !v.is_empty()) {
            return v.clone();
        }
    }
    String::new()
}

pub(crate) fn skasuj_ciastka() -> Vec<(&'static str, String)> {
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

pub(crate) fn ustaw_ciastka(sesja: &Sesja) -> Vec<(&'static str, String)> {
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
            format!(
                "{CIASTKO_DOSTAWCY}={DOSTAWCA}; HttpOnly; Max-Age={CZAS_ODSWIEZENIA}; Path=/; SameSite=lax"
            ),
        ),
    ]
}

fn dodaj_ciastka(odp: &mut Response, lista: Vec<(&'static str, String)>) {
    for (nazwa, wartosc) in lista {
        if let Ok(v) = HeaderValue::from_str(&wartosc) {
            odp.headers_mut().append(HeaderName::from_static(nazwa), v);
        }
    }
}

fn naglowek_latin1(naglowki: &HeaderMap, nazwa: &str) -> String {
    naglowki
        .get(nazwa)
        .map(|v| v.as_bytes().iter().map(|&b| b as char).collect())
        .unwrap_or_default()
}

/// Sesja z ciasteczek żądania, jak `Bramka._sesja`: (sesja, nowa sesja do ciasteczek po odświeżeniu).
/// `odswiez = false` (WebSocket) przyjmuje ważny token odświeżenia bez wydawania nowego.
pub(crate) fn sesja_z_naglowkow(
    sesje: &mut Sesje,
    naglowki: &HeaderMap,
    odswiez: bool,
) -> (Option<Value>, Option<Sesja>) {
    let cookie = naglowek_latin1(naglowki, "cookie");
    let c = ciasteczka(&cookie);
    let at = ciastko(&c, CIASTKO_AT);
    let rt = ciastko(&c, CIASTKO_RT);
    let sprawdzony = if at.is_empty() {
        None
    } else {
        sesje.sprawdz(&at)
    };
    if let Some(s) = sprawdzony {
        return (Some(s), None);
    }
    if rt.is_empty() {
        return (None, None);
    }
    if odswiez {
        return match sesje.odswiez(&rt) {
            Some(s) => (Some(s.wartosc()), Some(s)),
            None => (None, None),
        };
    }
    let t = sesje.odczytaj(&rt, "odswiezenie");
    if let Some(t) = t {
        let mut m = Map::new();
        m.insert("kto".to_owned(), Value::String(tekst_lub(t.get("kto"), "")));
        m.insert("wygasa".to_owned(), t.get("wygasa").cloned().unwrap_or(Value::Null));
        return (Some(Value::Object(m)), None);
    }
    (None, None)
}

// ----------------------------------------------------------------------------------------------- brama (wejście)

/// Ścieżki dostępne bez sesji w bramie publicznego proxy (jak `siec.publiczna`).
#[allow(dead_code)]
pub(crate) fn publiczna(sciezka: &str) -> bool {
    PUBLICZNE.contains(&sciezka)
        || PUBLICZNE_PRZEDROSTKI
            .iter()
            .any(|p| sciezka.starts_with(*p))
}

/// Nazwa z nagłówka Host (autorytet, nie URL), małymi literami, albo "" dla wartości niejednoznacznej.
#[allow(dead_code)]
pub(crate) fn nazwa_hosta(autorytet: &str) -> String {
    let v = system::py_strip(autorytet);
    if v.is_empty()
        || v.contains("://")
        || v.chars()
            .any(|c| matches!(c, '"' | '\'' | '<' | '>' | ' ' | '\n' | '\r' | '\t' | '/' | '?' | '#' | '@' | '\\'))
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

/// Cel po zalogowaniu (jak `is_safe_next_path`): ścieżka strony, nie `/api` i nie trasy logowania.
pub(crate) fn bezpieczny_next(sciezka: &str, zapytanie: &str) -> String {
    if !sciezka.starts_with('/')
        || sciezka.starts_with("//")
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
    let tekst = tekst.trim_matches(|c: char| c <= ' ');
    let bez_fragmentu = tekst.split('#').next().unwrap_or("");
    if bez_fragmentu.starts_with("//") {
        return (String::new(), String::new());
    }
    let mut znaki = bez_fragmentu.char_indices();
    let pierwszy_alfa = znaki
        .next()
        .is_some_and(|(_, c)| c.is_ascii_alphabetic());
    if pierwszy_alfa {
        for (_, c) in znaki {
            if c == ':' {
                return (String::new(), String::new());
            }
            if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
                break;
            }
        }
    }
    match bez_fragmentu.split_once('?') {
        Some((s, q)) => (s.to_owned(), q.to_owned()),
        None => (bez_fragmentu.to_owned(), String::new()),
    }
}

// ----------------------------------------------------------------------------------------------- trasy

#[derive(Clone, Debug)]
struct Stan {
    sc: Arc<Sciezki>,
}

#[derive(Debug)]
struct BladD {
    status: u16,
    kod: &'static str,
    pl: String,
    en: String,
    pole: Option<String>,
}

impl BladD {
    fn nowy(status: u16, kod: &'static str, pl: &str, en: &str) -> Self {
        Self {
            status,
            kod,
            pl: pl.to_owned(),
            en: en.to_owned(),
            pole: None,
        }
    }

    fn z_polem(pole: &str) -> Self {
        let (pl, en) = if pole.is_empty() {
            (
                "Niepoprawne dane (treść).".to_owned(),
                "Invalid data (body).".to_owned(),
            )
        } else {
            (
                format!("Niepoprawne dane ({pole})."),
                format!("Invalid data ({pole})."),
            )
        };
        Self {
            status: 422,
            kod: "zle_dane",
            pl,
            en,
            pole: Some(pole.to_owned()),
        }
    }

    fn odpowiedz(self) -> Response {
        let Self {
            status,
            kod,
            pl,
            en,
            pole,
        } = self;
        if let Some(pole) = pole {
            let mut blad = Map::new();
            blad.insert("kod".to_owned(), Value::String(kod.to_owned()));
            blad.insert("komunikat".to_owned(), Value::String(pl));
            blad.insert("komunikat_en".to_owned(), Value::String(en));
            blad.insert("pole".to_owned(), Value::String(pole));
            let mut out = Map::new();
            out.insert("blad".to_owned(), Value::Object(blad));
            crate::odpowiedz_json(status, &Value::Object(out))
        } else {
            crate::blad(status, kod, &pl, &en)
        }
    }
}

fn blad_zapisu(pl: &str, en: &str) -> BladD {
    BladD::nowy(500, "zapis", pl, en)
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn za_duze() -> Response {
    crate::blad(
        413,
        "za_duze",
        "Za duża wiadomość: wyślij mniejsze albo mniej obrazów.",
        "The message is too large: send smaller or fewer images.",
    )
}

async fn czytaj_cialo(request: Request, maks: usize) -> Result<Map<String, Value>, Response> {
    let (typ, dl_raw) = {
        let naglowki = request.headers();
        (
            naglowek_latin1(naglowki, "content-type"),
            naglowek_latin1(naglowki, "content-length"),
        )
    };
    let typ = typ.split(';').next().unwrap_or("");
    let typ = system::py_strip(typ).to_lowercase();
    if typ != "application/json" {
        return Err(crate::blad(
            415,
            "zly_typ",
            "Treść musi być w JSON.",
            "The body must be JSON.",
        ));
    }
    let dlugosc = fjson::parsuj::<i128>(&dl_raw).unwrap_or(0);
    if dlugosc > maks as i128 {
        return Err(za_duze());
    }
    let cialo = match to_bytes(request.into_body(), maks + 1).await {
        Ok(b) => b,
        Err(_) => return Err(za_duze()),
    };
    if cialo.len() > maks {
        return Err(za_duze());
    }
    let bajty: &[u8] = if cialo.is_empty() { b"{}" } else { cialo.as_ref() };
    match serde_json::from_slice::<Value>(bajty) {
        Ok(Value::Object(mapa)) => Ok(mapa),
        _ => Err(BladD::z_polem("").odpowiedz()),
    }
}

struct Zmiana {
    wlaczony: Option<bool>,
    adres: Option<String>,
    nazwa: Option<String>,
    https: Option<bool>,
}

fn pole_bool(mapa: &Map<String, Value>, nazwa: &str) -> Result<Option<bool>, Response> {
    match mapa.get(nazwa) {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(BladD::z_polem(nazwa).odpowiedz()),
    }
}

fn pole_tekst(mapa: &Map<String, Value>, nazwa: &str) -> Result<Option<String>, Response> {
    match mapa.get(nazwa) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(BladD::z_polem(nazwa).odpowiedz()),
    }
}

fn parsuj_zmiane(mapa: &Map<String, Value>) -> Result<Zmiana, Response> {
    Ok(Zmiana {
        wlaczony: pole_bool(mapa, "wlaczony")?,
        adres: pole_tekst(mapa, "adres")?,
        nazwa: pole_tekst(mapa, "nazwa")?,
        https: pole_bool(mapa, "https")?,
    })
}

pub(crate) fn waznosc(tekst: &str) -> Option<i64> {
    let mut iter = tekst.chars().peekable();
    while iter.peek().is_some_and(|c| system::py_isspace(*c)) {
        iter.next();
    }
    let mut cyfry = String::new();
    while let Some(c) = iter.peek().copied() {
        let Some(d) = fjson::wartosc_cyfry(c) else {
            break;
        };
        cyfry.push(char::from_digit(d, 10)?);
        iter.next();
    }
    if cyfry.is_empty() {
        return None;
    }
    while iter.peek().is_some_and(|c| system::py_isspace(*c)) {
        iter.next();
    }
    let jednostka = match iter.peek().copied() {
        Some('s' | 'm' | 'h' | 'd') => iter.next().unwrap_or(' '),
        _ => ' ',
    };
    while iter.peek().is_some_and(|c| system::py_isspace(*c)) {
        iter.next();
    }
    if iter.next().is_some() {
        return None;
    }
    let wartosc = fjson::parsuj::<i64>(&cyfry).unwrap_or(i64::MAX);
    let mnoznik = match jednostka {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86400,
        _ => 1,
    };
    Some(wartosc.saturating_mul(mnoznik))
}

fn pole_waznosc(mapa: &Map<String, Value>) -> Result<i64, Response> {
    match mapa.get("waznosc") {
        None | Some(Value::Null) => Ok(WAZNOSC_KLUCZA),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                Ok(i64::try_from(u).unwrap_or(i64::MAX))
            } else {
                Err(BladD::z_polem("waznosc").odpowiedz())
            }
        }
        Some(Value::String(s)) => match waznosc(s) {
            Some(v) => Ok(v),
            None => Err(BladD::z_polem("waznosc").odpowiedz()),
        },
        Some(_) => Err(BladD::z_polem("waznosc").odpowiedz()),
    }
}

fn pole_kod(mapa: &Map<String, Value>) -> Result<String, Response> {
    match mapa.get("kod") {
        Some(Value::String(s)) if !s.is_empty() => Ok(s.clone()),
        _ => Err(BladD::z_polem("kod").odpowiedz()),
    }
}

fn pole_next(mapa: &Map<String, Value>) -> Result<String, Response> {
    match mapa.get("next") {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(BladD::z_polem("next").odpowiedz()),
    }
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

fn port_panelu(sc: &Sciezki) -> u16 {
    let ze_stanu = czytaj_json_dict(&sc.stan)
        .get("port")
        .and_then(Value::as_u64)
        .filter(|p| (1..=65535).contains(p));
    if let Some(p) = ze_stanu {
        return p as u16;
    }
    let raw = std::env::var("JARVO_PANEL_PORT").unwrap_or_default();
    let raw = system::py_strip(&raw);
    let z_otoczenia = raw
        .parse::<u32>()
        .ok()
        .filter(|p| (1..=65535).contains(p));
    if let Some(p) = z_otoczenia {
        return p as u16;
    }
    9119
}

pub(crate) fn adresy(ust: &Value, port: u16, sciezka: &str) -> Vec<String> {
    let https = ust.get("https").is_some_and(prawdziwa);
    let nazwa = ust.get("nazwa").and_then(Value::as_str).unwrap_or("");
    let adres = ust.get("adres").and_then(Value::as_str).unwrap_or("");
    if https && !nazwa.is_empty() {
        return vec![format!("https://{nazwa}{sciezka}")];
    }
    let mut out = Vec::new();
    for h in [adres, nazwa] {
        if h.is_empty() {
            continue;
        }
        let host = if h.contains(':') {
            format!("[{h}]")
        } else {
            h.to_owned()
        };
        out.push(format!("http://{host}:{port}{sciezka}"));
    }
    out
}

fn dostep_stanu(sc: &Sciezki) -> Value {
    let mut mapa = match dostep(sc) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    mapa.insert("klucze".to_owned(), Value::Number((wazne_klucze(sc) as u64).into()));
    let mut sesje = Sesje::new(sc);
    let sekret = sesje.sekret().is_some();
    mapa.insert("sekret".to_owned(), Value::Bool(sekret));
    Value::Object(mapa)
}

async fn trasa_stan(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let sc = stan.sc.clone();
    match spawn_blocking(move || dostep_stanu(&sc)).await {
        Ok(v) => crate::odpowiedz_json(200, &v),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn trasa_zmien(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    let mapa = match czytaj_cialo(request, CIALO_MAKS).await {
        Ok(m) => m,
        Err(odp) => return odp,
    };
    let zmiana = match parsuj_zmiane(&mapa) {
        Ok(z) => z,
        Err(odp) => return odp,
    };
    let sc = stan.sc.clone();
    let wynik = spawn_blocking(move || -> Result<Value, BladD> {
        let _zamek = zablokuj(&ZAMEK_ZAPISU);
        let biezace = ustawienia(&sc);
        let biez_wl = biezace.get("wlaczony").and_then(Value::as_bool).unwrap_or(false);
        let biez_adres = biezace
            .get("adres")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let biez_nazwa = biezace
            .get("nazwa")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let biez_https = biezace.get("https").and_then(Value::as_bool).unwrap_or(false);
        let wlaczony = zmiana.wlaczony.unwrap_or(biez_wl);
        let adres = match zmiana.adres.as_deref() {
            Some(s) => system::py_strip(s).to_owned(),
            None => biez_adres,
        };
        let nazwa = match zmiana.nazwa.as_deref() {
            Some(s) => {
                let n = system::py_strip(s).to_lowercase();
                let n = n.trim_end_matches('.').to_owned();
                if !n.is_empty() && !nazwa_poprawna(&n) {
                    return Err(BladD::nowy(422, "zla_nazwa", ZLA_NAZWA_PL, ZLA_NAZWA_EN));
                }
                n
            }
            None => biez_nazwa.clone(),
        };
        let https = match zmiana.https {
            Some(v) => v,
            None => biez_https && nazwa == biez_nazwa,
        };
        if https && nazwa.is_empty() {
            return Err(BladD::nowy(422, "zla_nazwa", HTTPS_NAZWA_PL, HTTPS_NAZWA_EN));
        }
        if wlaczony && !adres_poprawny(&adres) {
            return Err(BladD::nowy(422, "zly_adres", ZLY_ADRES_PL, ZLY_ADRES_EN));
        }
        if wlaczony {
            if let Some(katalog) = sc.ustawienia.parent() {
                fs::create_dir_all(katalog).map_err(|_| blad_zapisu(ZAPIS_SIECI_PL, ZAPIS_SIECI_EN))?;
                chron(katalog, true).map_err(|_| blad_zapisu(ZAPIS_SIECI_PL, ZAPIS_SIECI_EN))?;
            }
            let mut sesje = Sesje::new(&sc);
            if sesje.sekret().is_none() {
                nowy_sekret(&sc).map_err(|_| blad_zapisu(ZAPIS_SIECI_PL, ZAPIS_SIECI_EN))?;
                chron(&sc.sekret, false).map_err(|_| blad_zapisu(ZAPIS_SIECI_PL, ZAPIS_SIECI_EN))?;
            }
        }
        zapisz_ustawienia(&sc, wlaczony, &adres, &nazwa, https)
            .map_err(|_| blad_zapisu(ZAPIS_SIECI_PL, ZAPIS_SIECI_EN))?;
        Ok(dostep_stanu(&sc))
    })
    .await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(b)) => b.odpowiedz(),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn trasa_paruj(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    let mapa = match czytaj_cialo(request, CIALO_PARUJ_MAKS).await {
        Ok(m) => m,
        Err(odp) => return odp,
    };
    let waznosc = match pole_waznosc(&mapa) {
        Ok(w) => w,
        Err(odp) => return odp,
    };
    let sc = stan.sc.clone();
    let wynik = spawn_blocking(move || -> Result<Value, BladD> {
        let _zamek = zablokuj(&ZAMEK_ZAPISU);
        let ust = ustawienia(&sc);
        if !ust.get("wlaczony").and_then(Value::as_bool).unwrap_or(false) {
            return Err(BladD::nowy(409, "wylaczony", WYLACZONY_PL, WYLACZONY_EN));
        }
        let mut sesje = Sesje::new(&sc);
        if sesje.sekret().is_none() {
            return Err(BladD::nowy(409, "brak_sekretu", BRAK_SEKRETU_PL, BRAK_SEKRETU_EN));
        }
        let (kod, wygasa) = wydaj_klucz(&sc, waznosc)
            .map_err(|_| blad_zapisu(ZAPIS_KLUCZA_PL, ZAPIS_KLUCZA_EN))?;
        let port = port_panelu(&sc);
        let linki: Vec<Value> = adresy(&ust, port, "/login?next=%2Fjarvo")
            .into_iter()
            .map(|a| Value::String(format!("{a}#klucz={kod}")))
            .collect();
        let mut out = Map::new();
        out.insert("kod".to_owned(), Value::String(kod));
        out.insert("wygasa".to_owned(), Value::Number(wygasa.into()));
        out.insert("linki".to_owned(), Value::Array(linki));
        Ok(Value::Object(out))
    })
    .await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(b)) => b.odpowiedz(),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn trasa_sesje(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let odswiez = parametr_zapytania(request.uri().query(), "odswiez")
        .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "tak"));
    let naglowki = request.headers().clone();
    let sc = stan.sc.clone();
    let wynik = spawn_blocking(move || -> (Value, Option<Sesja>) {
        let mut sesje = Sesje::new(&sc);
        let (wartosc_sesji, nowa) = sesja_z_naglowkow(&mut sesje, &naglowki, odswiez);
        let zalogowany = wartosc_sesji.is_some();
        let sekret = sesje.sekret().is_some();
        let klucze = wazne_klucze(&sc);
        let mut out = Map::new();
        out.insert("zalogowany".to_owned(), Value::Bool(zalogowany));
        out.insert("sesja".to_owned(), wartosc_sesji.unwrap_or(Value::Null));
        out.insert("sekret".to_owned(), Value::Bool(sekret));
        out.insert("klucze".to_owned(), Value::Number((klucze as u64).into()));
        (Value::Object(out), nowa)
    })
    .await;
    match wynik {
        Ok((wartosc, nowa)) => {
            let mut odp = crate::odpowiedz_json(200, &wartosc);
            if let Some(sesja) = nowa {
                dodaj_ciastka(&mut odp, ustaw_ciastka(&sesja));
            }
            odp
        }
        Err(_) => blad_wewnetrzny(),
    }
}

async fn trasa_zaloguj(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    let mapa = match czytaj_cialo(request, CIALO_PARUJ_MAKS).await {
        Ok(m) => m,
        Err(odp) => return odp,
    };
    let kod = match pole_kod(&mapa) {
        Ok(k) => k,
        Err(odp) => return odp,
    };
    let next = match pole_next(&mapa) {
        Ok(n) => n,
        Err(odp) => return odp,
    };
    let sc = stan.sc.clone();
    let wynik = spawn_blocking(move || -> Result<(Value, Sesja), BladD> {
        let mut sesje = Sesje::new(&sc);
        let sesja = sesje
            .zaloguj(&kod)
            .ok_or_else(|| BladD::nowy(401, "zly_klucz", ZLY_KLUCZ_PL, ZLY_KLUCZ_EN))?;
        let (sciezka, zapytanie) = rozbij_next(&next);
        let cel = bezpieczny_next(&sciezka, &zapytanie);
        let cel = if cel.is_empty() { "/".to_owned() } else { cel };
        let mut out = Map::new();
        out.insert("ok".to_owned(), Value::Bool(true));
        out.insert("next".to_owned(), Value::String(cel));
        Ok((Value::Object(out), sesja))
    })
    .await;
    match wynik {
        Ok(Ok((wartosc, sesja))) => {
            let mut odp = crate::odpowiedz_json(200, &wartosc);
            dodaj_ciastka(&mut odp, ustaw_ciastka(&sesja));
            odp
        }
        Ok(Err(b)) => b.odpowiedz(),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn trasa_wyloguj(State(stan): State<Arc<Stan>>) -> Response {
    let sc = stan.sc.clone();
    let wynik = spawn_blocking(move || -> Result<(), BladD> {
        let _zamek = zablokuj(&ZAMEK_ZAPISU);
        nowy_sekret(&sc).map_err(|_| blad_zapisu(WYLOGUJ_BLAD_PL, WYLOGUJ_BLAD_EN))?;
        chron(&sc.sekret, false).map_err(|_| blad_zapisu(WYLOGUJ_BLAD_PL, WYLOGUJ_BLAD_EN))?;
        Ok(())
    })
    .await;
    match wynik {
        Ok(Ok(())) => {
            let mut odp = Response::new(Body::empty());
            *odp.status_mut() = StatusCode::NO_CONTENT;
            dodaj_ciastka(&mut odp, skasuj_ciastka());
            odp
        }
        Ok(Err(b)) => b.odpowiedz(),
        Err(_) => blad_wewnetrzny(),
    }
}

pub(crate) fn router(home: PathBuf, hub: crate::strumien::Hub) -> axum::Router {
    let _ = &hub;
    let home = system::pathlib(home.as_os_str());
    let env = std::env::var("JARVO_DATA_DIR").ok();
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, env.as_deref());
    let sc = Arc::new(Sciezki::new(&jarvo_dir));
    let stan = Arc::new(Stan { sc });
    Router::new()
        .route("/dostep", get(trasa_stan).post(trasa_zmien))
        .route("/dostep/paruj", post(trasa_paruj))
        .route(
            "/dostep/sesje",
            get(trasa_sesje).post(trasa_zaloguj).delete(trasa_wyloguj),
        )
        .route("/dostep/wyloguj", post(trasa_wyloguj))
        .with_state(stan)
}
