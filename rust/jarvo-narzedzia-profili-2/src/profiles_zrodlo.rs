//! Rozpoznanie nowego publicznego źródła danych: analiza HAR, różnice dwóch nagrań, schemat sumy odpowiedzi JSON.
//!
//! Logika bez Pythona. `strona` (dane ukryte w HTML, `robots.txt`) pochodzi z natywnego sąsiada rdzenia
//! `crate::profiles_strona`, a `lowca_lib` (uczciwy User-Agent, wzór e-maila) i ścieżka `har.cjs` przychodzą przez
//! traity: wiązanie PyO3 woła prawdziwe moduły leniwie, bez kopiowania ich logiki. Nagranie HAR uruchamia Node
//! z przerwaniem sygnałem Pythona i drzewem procesu właściwym dla platformy (`system::windows::uruchom_w_zadaniu`,
//! `libc::killpg`).

use crate::profiles_strona::czytaj_plik_replace;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{LazyLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

use crate::profiles_strona;
use jarvo_fundament as fundament;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{
    dumps, prawdziwa, repr_float, repr_wartosci, tekst_pythona, typ_pythona, wartosc_cyfry, zaokraglij,
};
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst_sciezki};
use jarvo_fundament::system;

/// Wzór plików statycznych (obrazy, fonty, skrypty, media).
pub(crate) const WZOR_STATYCZNE: &str =
    r"\.(?:js|mjs|css|png|jpe?g|gif|webp|avif|svg|ico|woff2?|ttf|otf|mp4|webm|mp3|map)$";
/// Wzór adresów analityki i reklam.
pub(crate) const WZOR_ANALITYKA: &str = r"google-analytics|googletagmanager|doubleclick|facebook\.(?:com|net)/tr|connect\.facebook|hotjar|clarity\.ms|sentry|segment\.(?:io|com)|mixpanel|analytics\.tiktok|px\.ads\.linkedin|bat\.bing|cookiebot|cookieyes|onetrust|pinterest\.com/(?:v3|user)|analytics\.twitter|ads-twitter|snapchat\.com|reddit\.com/rp|hs-analytics|track\.hubspot|plausible\.io|matomo|criteo|taboola";
/// Wzór pikseli i telemetrii spoza listy.
pub(crate) const WZOR_SLEDZENIE: &str = r"(?:^|[/_.-])(?:pixel|track|tracking|collect|beacon|telemetry)(?:[/_.-]|$)";
/// Nagłówki odpowiedzi do pobierania przyrostowego (kolejność jak w oryginale).
pub(crate) const PRZYROST: [&str; 6] = [
    "etag",
    "last-modified",
    "cache-control",
    "expires",
    "x-total-count",
    "link",
];
/// Poniżej tylu odpowiedzi schemat ostrzega o małej próbce.
pub(crate) const MALO_PROBEK: usize = 20;
/// Nazwa grupy dla plików `.json` bez żądania HAR.
pub(crate) const PLIKI_JSON: &str = "pliki JSON";

static STATYCZNE_RE: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_STATYCZNE));
static ANALITYKA_RE: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_ANALITYKA));
static SLEDZENIE_RE: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_SLEDZENIE));
static IDENTYFIKATOR_RE: LazyLock<Regex> = LazyLock::new(|| regex_ci(r"^(?:\d+|[0-9a-f]{8,}(?:-[0-9a-f]{4,})*)$"));

fn regex_ci(wzor: &str) -> Regex {
    RegexBuilder::new(wzor)
        .case_insensitive(true)
        .build()
        .expect("wzór modułu zrodlo")
}

/// Błąd modułu z rozróżnieniem błędu rdzenia i przerwania.
#[derive(Debug)]
pub enum BladZrodla {
    /// Błąd wspólnego rdzenia (OSError, JSONDecodeError, KeyError, TypeError).
    Rdzen(Blad),
    /// Przerwanie sygnałem (Ctrl+C).
    Przerwanie(io::Error),
}

impl From<Blad> for BladZrodla {
    fn from(blad: Blad) -> Self {
        BladZrodla::Rdzen(blad)
    }
}

/// Błąd natywnego sąsiada `profiles_strona` jako błąd modułu źródła.
fn blad_strony(blad: profiles_strona::BladStrony) -> BladZrodla {
    match blad {
        profiles_strona::BladStrony::Rdzen(b) => BladZrodla::Rdzen(b),
        profiles_strona::BladStrony::Przerwanie(e) => BladZrodla::Przerwanie(e),
        profiles_strona::BladStrony::Polaczenie(tekst) | profiles_strona::BladStrony::Blokada(tekst) => {
            BladZrodla::Rdzen(Blad::komunikat(Rodzaj::System, tekst))
        }
    }
}

/// `strona.ladunki(html)` z natywnego sąsiada `profiles_strona`.
pub(crate) fn ladunki_strony(html: &str) -> Vec<(String, Value)> {
    profiles_strona::ladunki(html)
}

/// `strona.robots(url).can_fetch(ua, url)` z natywnego sąsiada `profiles_strona`.
pub fn robots_pozwala_natywnie(
    url: &str,
    ua: &str,
    lowca: &dyn profiles_strona::Lowca,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, BladZrodla> {
    let robots = profiles_strona::robots(url, lowca, przerwanie).map_err(blad_strony)?;
    Ok(robots.can_fetch(ua, url))
}

/// Zależności z `lowca_lib` wołane przez rdzeń; wiązanie kieruje je do prawdziwego modułu.
pub trait Lowca {
    /// `lowca_lib.UA`.
    fn ua(&self) -> Result<String, BladZrodla>;
    /// `lowca_lib.EMAIL_RE.sub("<e-mail>", tekst)`.
    fn zamien_email(&self, tekst: &str) -> Result<String, BladZrodla>;
    /// HTTP dla natywnego sąsiada `profiles_strona`; wiązanie PyO3 dostarcza `lowca_lib.http`.
    fn lowca_strony(&self) -> Option<&dyn profiles_strona::Lowca> {
        None
    }
}

/// Zależności ze `strona` wołane przez rdzeń; wiązanie kieruje je do natywnego sąsiada `profiles_strona`.
pub trait Strona {
    /// `strona.ladunki(html)`: lista (skąd, dane).
    fn ladunki(&self, html: &str) -> Result<Vec<(String, Value)>, BladZrodla> {
        Ok(ladunki_strony(html))
    }
    /// `strona.robots(url).can_fetch(ua, url)`.
    fn robots_pozwala(&self, url: &str, ua: &str) -> Result<bool, BladZrodla>;
    /// `strona.robots(url).can_fetch(ua, url)` z natywnego sąsiada `profiles_strona`.
    fn robots_pozwala_z(
        &self,
        url: &str,
        ua: &str,
        lowca: &dyn profiles_strona::Lowca,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<bool, BladZrodla> {
        robots_pozwala_natywnie(url, ua, lowca, przerwanie)
    }
    /// Ścieżka `har.cjs` obok skryptu.
    fn har_cjs(&self) -> Result<PathBuf, BladZrodla>;
}

/// Wyjście tekstowe CLI (print w wiązaniu, bufor w testach rdzenia).
pub trait Wyjscie {
    /// Jedna linia: stdout albo stderr.
    fn linia(&self, blad: bool, tekst: &str) -> Result<(), BladZrodla>;
    /// Tekst bez dokładania końca linii (wyjście procesu).
    fn strumien(&self, blad: bool, tekst: &str) -> Result<(), BladZrodla>;
}

/// Wynik `main` jak w argparse: kod, tekst pomocy albo błąd argumentów.
#[derive(Debug)]
pub enum WynikMain {
    Kod(i32),
    Pomoc(String),
    BladArgumentow(String),
}

// ------------------------------------------------------------------ pomocnicze wartości

fn blad_brak_atrybutu(v: &Value, atrybut: &str) -> Blad {
    Blad::komunikat(
        Rodzaj::BrakAtrybutu,
        format!("'{}' object has no attribute '{atrybut}'", typ_pythona(v)),
    )
}

/// `v[klucz]` dla słownika z JSON.
fn indeks<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned())),
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

/// `v.get(klucz)` dla słownika z JSON.
fn get_opt<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa.get(klucz)),
        inne => Err(blad_brak_atrybutu(inne, "get")),
    }
}

/// `v.get(klucz, domysl)` dla słownika z JSON.
fn pole_lub<'a>(v: &'a Value, klucz: &str, domysl: &'a Value) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa.get(klucz).unwrap_or(domysl)),
        inne => Err(blad_brak_atrybutu(inne, "get")),
    }
}

/// `v or domysl`.
fn lub_pusty<'a>(v: Option<&'a Value>, domysl: &'a Value) -> &'a Value {
    match v {
        Some(x) if prawdziwa(x) => x,
        _ => domysl,
    }
}

fn jako_napis(v: &Value) -> Result<&str, Blad> {
    v.as_str()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, format!("'{}' object is not a string", typ_pythona(v))))
}

fn tablica(v: &Value) -> Result<&Vec<Value>, Blad> {
    match v {
        Value::Array(lista) => Ok(lista),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not a list", typ_pythona(inne)),
        )),
    }
}

fn liczba_jak(v: Option<&Value>, n: f64) -> bool {
    matches!(v, Some(Value::Number(x)) if x.as_f64() == Some(n))
}

fn liczba_f64(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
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

/// `json.loads(tekst) if tekst else None`, z `Value::Null` jako `None` i połkniętym `ValueError`.
fn json_opcjonalny(tekst: Option<&str>) -> Option<Value> {
    let tekst = tekst?;
    if tekst.is_empty() {
        return None;
    }
    let wartosc = jarvo_fundament::json::loads(tekst).ok()?;
    if wartosc.is_null() { None } else { Some(wartosc) }
}

// ------------------------------------------------------------------ URL i formularze

struct UrlCzesci {
    netloc: String,
    path: String,
    query: String,
}

/// `urllib.parse.urlsplit(url)` dla potrzeb tego modułu.
fn urlsplit(url: &str) -> UrlCzesci {
    let mut tekst: String = url.chars().skip_while(|c| u32::from(*c) <= 0x20).collect();
    tekst.retain(|c| !matches!(c, '\t' | '\r' | '\n'));
    let mut reszta = tekst.as_str();
    if let Some(i) = reszta.find(':')
        && i > 0
    {
        let kandydat = &reszta[..i];
        if kandydat.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && kandydat
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            reszta = &reszta[i + 1..];
        }
    }
    let mut netloc = String::new();
    if let Some(po) = reszta.strip_prefix("//") {
        let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
        netloc = po[..koniec].to_owned();
        reszta = &po[koniec..];
    }
    let (przed_fragmentem, _fragment) = match reszta.split_once('#') {
        Some((a, b)) => (a, b),
        None => (reszta, ""),
    };
    let (path, query) = match przed_fragmentem.split_once('?') {
        Some((a, b)) => (a, b),
        None => (przed_fragmentem, ""),
    };
    UrlCzesci {
        netloc,
        path: path.to_owned(),
        query: query.to_owned(),
    }
}

fn hex_znak(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn unquote_plus(s: &str) -> String {
    let bajty = s.as_bytes();
    let mut wynik = Vec::with_capacity(bajty.len());
    let mut i = 0;
    while i < bajty.len() {
        match bajty[i] {
            b'+' => {
                wynik.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bajty.len() => {
                if let (Some(h), Some(l)) = (hex_znak(bajty[i + 1]), hex_znak(bajty[i + 2])) {
                    wynik.push(h * 16 + l);
                    i += 3;
                } else {
                    wynik.push(b'%');
                    i += 1;
                }
            }
            x => {
                wynik.push(x);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&wynik).into_owned()
}

/// `urllib.parse.parse_qsl(tekst, keep_blank_values=True)`.
fn parse_qsl(tekst: &str) -> Vec<(String, String)> {
    if tekst.is_empty() {
        return Vec::new();
    }
    let mut wynik = Vec::new();
    for pole in tekst.split('&') {
        if pole.is_empty() {
            continue;
        }
        let (nazwa, wartosc) = pole.split_once('=').unwrap_or((pole, ""));
        wynik.push((unquote_plus(nazwa), unquote_plus(wartosc)));
    }
    wynik
}

// ------------------------------------------------------------------ base64

fn base64_znak(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// `base64.b64decode(tekst)` w trybie domyślnym (`validate=False`); `None` przy `ValueError`.
fn base64_dekoduj(tekst: &str) -> Option<Vec<u8>> {
    if !tekst.is_ascii() {
        return None;
    }
    let mut symbole = Vec::with_capacity(tekst.len());
    for &b in tekst.as_bytes() {
        if let Some(v) = base64_znak(b) {
            symbole.push(v);
        } else if b == b'=' {
            symbole.push(255);
        }
    }
    let mut ogon_pad = 0usize;
    while symbole.last() == Some(&255) {
        symbole.pop();
        ogon_pad += 1;
    }
    let dane: Vec<u8> = symbole.into_iter().filter(|&x| x != 255).collect();
    if dane.len() % 4 == 1 {
        return None;
    }
    let potrzebne = (4 - dane.len() % 4) % 4;
    if potrzebne > 0 && ogon_pad < potrzebne {
        return None;
    }
    let mut wynik = Vec::with_capacity(dane.len() / 4 * 3 + 2);
    let mut i = 0;
    while i + 4 <= dane.len() {
        let (a, b, c, d) = (dane[i], dane[i + 1], dane[i + 2], dane[i + 3]);
        wynik.push((a << 2) | (b >> 4));
        wynik.push((b << 4) | (c >> 2));
        wynik.push((c << 6) | d);
        i += 4;
    }
    match dane.len() - i {
        0 => {}
        2 => wynik.push((dane[i] << 2) | (dane[i + 1] >> 4)),
        3 => {
            wynik.push((dane[i] << 2) | (dane[i + 1] >> 4));
            wynik.push((dane[i + 1] << 4) | (dane[i + 2] >> 2));
        }
        _ => return None,
    }
    Some(wynik)
}

// ------------------------------------------------------------------ HAR

/// `json.loads(Path(plik).read_text(encoding="utf-8"))["log"]["entries"]`.
pub(crate) fn wczytaj_har(plik: &Path) -> Result<Vec<Value>, BladZrodla> {
    let p = system::pathlib(plik.as_os_str());
    let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?;
    let dokument = parsuj_json(&tekst)?;
    let log = indeks(&dokument, "log")?;
    let entries = indeks(log, "entries")?;
    match entries {
        Value::Array(lista) => Ok(lista.clone()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )
        .into()),
    }
}

/// Treść odpowiedzi z HAR, z dekodowaniem base64 (zastępczo UTF-8 z błędami).
pub(crate) fn tresc(content: &Value) -> Result<String, BladZrodla> {
    let pusty = Value::String(String::new());
    let t = lub_pusty(get_opt(content, "text")?, &pusty);
    let t_tekst = match t {
        Value::String(s) => s.clone(),
        inne => tekst_pythona(inne),
    };
    let kodowanie = get_opt(content, "encoding")?;
    if matches!(kodowanie, Some(Value::String(s)) if s == "base64") {
        return match base64_dekoduj(&t_tekst) {
            Some(dane) => Ok(String::from_utf8_lossy(&dane).into_owned()),
            None => Ok(String::new()),
        };
    }
    Ok(t_tekst)
}

/// Ciało żądania z HAR: JSON, parametry albo formularz.
pub(crate) fn cialo_zadania(req: &Value) -> Result<Value, BladZrodla> {
    let puste = Value::Object(Map::new());
    let pusty_napis = Value::String(String::new());
    let pd = lub_pusty(get_opt(req, "postData")?, &puste);
    let t_val = lub_pusty(get_opt(pd, "text")?, &pusty_napis);
    let t = match t_val {
        Value::String(s) => s.clone(),
        inne => tekst_pythona(inne),
    };
    if let Some(j) = json_opcjonalny(Some(&t)) {
        return Ok(j);
    }
    if let Some(params) = get_opt(pd, "params")?
        && prawdziwa(params)
    {
        let lista = match params {
            Value::Array(a) => a,
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                )
                .into());
            }
        };
        let mut mapa = Map::new();
        for p in lista {
            let nazwa = indeks(p, "name")?;
            let klucz = tekst_pythona(nazwa);
            let wartosc = get_opt(p, "value")?.cloned().unwrap_or(Value::Null);
            mapa.insert(klucz, wartosc);
        }
        return Ok(Value::Object(mapa));
    }
    let mime_val = lub_pusty(get_opt(pd, "mimeType")?, &pusty_napis);
    let mime = jako_napis(mime_val)?;
    if mime.contains("form") && t.contains('=') {
        let mut mapa = Map::new();
        for (k, v) in parse_qsl(&t) {
            mapa.insert(k, Value::String(v));
        }
        return Ok(Value::Object(mapa));
    }
    if t.is_empty() {
        Ok(Value::Null)
    } else {
        Ok(Value::String(t))
    }
}

/// Host i ścieżka z identyfikatorami zamienionymi na `{id}`.
pub(crate) fn szablon(url: &str) -> Result<String, BladZrodla> {
    let u = urlsplit(url);
    let czesci: Vec<String> = u
        .path
        .split('/')
        .map(|s| {
            if IDENTYFIKATOR_RE.is_match(s) {
                "{id}".to_owned()
            } else {
                s.to_owned()
            }
        })
        .collect();
    Ok(format!("{}{}", u.netloc, czesci.join("/")))
}

/// Czy wpis HAR to żądanie z danymi (bez analityki, pikseli, statycznych plików i obrazów).
pub(crate) fn czy_dane(e: &Value) -> Result<bool, BladZrodla> {
    let req = indeks(e, "request")?;
    let url_val = indeks(req, "url")?;
    let url = jako_napis(url_val)?;
    let res = indeks(e, "response")?;
    let puste = Value::Object(Map::new());
    let pusty_napis = Value::String(String::new());
    let content = lub_pusty(get_opt(res, "content")?, &puste);
    let typ_val = pole_lub(content, "mimeType", &pusty_napis)?;
    let typ = jako_napis(typ_val)?;
    let sciezka = urlsplit(url).path;
    if ANALITYKA_RE.is_match(url)
        || SLEDZENIE_RE.is_match(&sciezka)
        || STATYCZNE_RE.is_match(&sciezka)
        || !url.starts_with("http")
    {
        return Ok(false);
    }
    if ["image/", "font/", "video/", "audio/"]
        .iter()
        .any(|p| typ.starts_with(p))
    {
        return Ok(false);
    }
    let zasob = get_opt(e, "_resourceType")?;
    let typ_zasobu = matches!(zasob, Some(Value::String(s)) if s == "xhr" || s == "fetch");
    Ok(typ_zasobu || typ.contains("json") || url.to_lowercase().contains("graphql"))
}

/// Krótki opis struktury wartości JSON.
pub(crate) fn ksztalt(v: &Value, gl: i64) -> String {
    match v {
        Value::Object(mapa) => {
            if gl >= 2 {
                return "{…}".to_owned();
            }
            let pola: Vec<String> = mapa
                .iter()
                .take(8)
                .map(|(k, x)| format!("{k}: {}", ksztalt(x, gl + 1)))
                .collect();
            format!("{{{}{}}}", pola.join(", "), if mapa.len() > 8 { ", …" } else { "" })
        }
        Value::Array(lista) => {
            let wnetrze = if lista.is_empty() {
                "–".to_owned()
            } else {
                ksztalt(&lista[0], gl)
            };
            format!("[{}× {}]", lista.len(), wnetrze)
        }
        _ => nazwa_typu(v).to_owned(),
    }
}

/// Nazwa typu wartości JSON po polsku.
pub(crate) fn nazwa_typu(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "logiczna",
        Value::Number(_) => "liczba",
        Value::String(_) => "tekst",
        Value::Array(_) => "lista",
        Value::Object(_) => "obiekt",
    }
}

/// Wpis HAR z żądaniem z danymi: metoda, parametry, ciało, kształt odpowiedzi, nagłówki przyrostowe.
pub(crate) fn wpis(e: &Value) -> Result<Value, BladZrodla> {
    let req = indeks(e, "request")?;
    let res = indeks(e, "response")?;
    let puste = Value::Object(Map::new());
    let pusty_napis = Value::String(String::new());
    let content = lub_pusty(get_opt(res, "content")?, &puste);
    let cialo = tresc(content)?;
    let j = json_opcjonalny(Some(&cialo));
    let mut h = Map::new();
    if let Some(headers_val) = get_opt(res, "headers")?
        && prawdziwa(headers_val)
    {
        let lista = match headers_val {
            Value::Array(a) => a,
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                )
                .into());
            }
        };
        for x in lista {
            let nazwa = jako_napis(indeks(x, "name")?)?.to_lowercase();
            let wartosc = indeks(x, "value")?.clone();
            h.insert(nazwa, wartosc);
        }
    }
    let metoda = indeks(req, "method")?.clone();
    let url_val = indeks(req, "url")?;
    let url_str = jako_napis(url_val)?;
    let szablon_str = szablon(url_str)?;
    let mut parametry = Map::new();
    for (k, v) in parse_qsl(&urlsplit(url_str).query) {
        parametry.insert(k, Value::String(v));
    }
    let cialo_val = cialo_zadania(req)?;
    let status = get_opt(res, "status")?.cloned().unwrap_or(Value::Null);
    let typ = pole_lub(content, "mimeType", &pusty_napis)?.clone();
    let rozmiar = match get_opt(content, "size")? {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::from(cialo.chars().count() as i64),
    };
    let mut przyrostowo = Map::new();
    for k in PRZYROST {
        if let Some(v) = h.get(k) {
            przyrostowo.insert(k.to_owned(), v.clone());
        }
    }
    let odpowiedz = match &j {
        Some(v) => Value::String(ksztalt(v, 0)),
        None => Value::Null,
    };
    let mut out = Map::new();
    out.insert("metoda".to_owned(), metoda);
    out.insert("url".to_owned(), url_val.clone());
    out.insert("szablon".to_owned(), Value::String(szablon_str));
    out.insert("parametry".to_owned(), Value::Object(parametry));
    out.insert("cialo".to_owned(), cialo_val);
    out.insert("status".to_owned(), status);
    out.insert("typ".to_owned(), typ);
    out.insert("rozmiar".to_owned(), rozmiar);
    out.insert("przyrostowo".to_owned(), Value::Object(przyrostowo));
    out.insert("odpowiedz".to_owned(), odpowiedz);
    out.insert("_json".to_owned(), j.unwrap_or(Value::Null));
    out.insert("_tekst".to_owned(), Value::String(cialo));
    Ok(Value::Object(out))
}

/// Płaskie pary ścieżka → wartość (skalary); listy do 50 elementów.
fn wartosci(v: &Value) -> Map<String, Value> {
    fn idz(v: &Value, sciezka: &str, out: &mut Map<String, Value>) {
        match v {
            Value::Object(mapa) => {
                for (k, x) in mapa {
                    let nowa = if sciezka.is_empty() {
                        k.clone()
                    } else {
                        format!("{sciezka}.{k}")
                    };
                    idz(x, &nowa, out);
                }
            }
            Value::Array(lista) => {
                for (i, x) in lista.iter().take(50).enumerate() {
                    let nowa = format!("{sciezka}[{i}]");
                    idz(x, &nowa, out);
                }
            }
            _ => {
                if !sciezka.is_empty() {
                    out.insert(sciezka.to_owned(), v.clone());
                }
            }
        }
    }
    let mut out = Map::new();
    idz(v, "", &mut out);
    out
}

fn czy_slowo(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn zawiera_z_granicami(tekst: &str, s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let mut start = 0;
    while start <= tekst.len() {
        let Some(pos) = tekst[start..].find(s) else {
            return false;
        };
        let i = start + pos;
        let j = i + s.len();
        let przed_ok = tekst[..i].chars().next_back().is_none_or(|c| !czy_slowo(c) && c != '-');
        let po_ok = tekst[j..].chars().next().is_none_or(|c| !czy_slowo(c) && c != '-');
        if przed_ok && po_ok {
            return true;
        }
        let krok = tekst[i..].chars().next().map_or(1, char::len_utf8);
        start = i + krok;
    }
    false
}

fn nazwa_zadania(w: &Value) -> Result<String, Blad> {
    Ok(format!(
        "{} {}",
        tekst_pythona(indeks(w, "metoda")?),
        tekst_pythona(indeks(w, "szablon")?)
    ))
}

/// Parametr albo pole ciała żądania, którego wartość pojawiła się wcześniej w odpowiedzi innego żądania.
pub(crate) fn zaleznosci(wpisy: &[Value]) -> Result<Value, BladZrodla> {
    let mut out = Vec::new();
    let mut wyslane: HashSet<String> = HashSet::new();
    for (i, w) in wpisy.iter().enumerate() {
        let mut wej = Map::new();
        let parametry = indeks(w, "parametry")?;
        let parametry = match parametry {
            Value::Object(m) => m,
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    format!("'{}' object has no attribute 'items'", typ_pythona(inne)),
                )
                .into());
            }
        };
        for (k, v) in parametry {
            wej.insert(format!("?{k}"), v.clone());
        }
        let cialo = indeks(w, "cialo")?;
        if cialo.is_object() {
            for (k, v) in wartosci(cialo) {
                wej.insert(k, v);
            }
        }
        for (k, v) in &wej {
            let s = tekst_pythona(v);
            if s.chars().count() < 6 || wyslane.contains(&s) {
                continue;
            }
            for wcz in &wpisy[..i] {
                let tekst = jako_napis(indeks(wcz, "_tekst")?)?;
                if !tekst.is_empty() && zawiera_z_granicami(tekst, &s) {
                    let mut z = Map::new();
                    z.insert("zadanie".to_owned(), Value::String(nazwa_zadania(w)?));
                    z.insert("pole".to_owned(), Value::String(k.clone()));
                    z.insert("z_odpowiedzi".to_owned(), Value::String(nazwa_zadania(wcz)?));
                    out.push(Value::Object(z));
                    break;
                }
            }
        }
        for v in wej.values() {
            wyslane.insert(tekst_pythona(v));
        }
    }
    Ok(Value::Array(out))
}

/// Pełna analiza nagrania HAR: dokumenty, żądania z danymi, zależności, odmowy.
pub(crate) fn analiza_har(plik: &Path, opis: &str, strona: &dyn Strona) -> Result<Value, BladZrodla> {
    let wpisy_all = wczytaj_har(plik)?;
    let mut dokumenty = Vec::new();
    for e in &wpisy_all {
        let res = indeks(e, "response")?;
        let puste = Value::Object(Map::new());
        let pusty_napis = Value::String(String::new());
        let content = lub_pusty(get_opt(res, "content")?, &puste);
        let typ_val = pole_lub(content, "mimeType", &pusty_napis)?;
        let typ = jako_napis(typ_val)?;
        let zasob = get_opt(e, "_resourceType")?;
        let jest_dokument = matches!(zasob, Some(Value::String(s)) if s == "document") || typ.contains("text/html");
        if jest_dokument && liczba_jak(get_opt(res, "status")?, 200.0) {
            let html = tresc(content)?;
            let ladunki = strona.ladunki(&html)?;
            let mut ukryte = Vec::with_capacity(ladunki.len());
            for (skad, dane) in ladunki {
                let tekst = match &dane {
                    Value::String(s) => s.clone(),
                    inne => dumps(inne, false, false, None),
                };
                let kb = zaokraglij(tekst.chars().count() as f64 / 1024.0, 1);
                let mut u = Map::new();
                u.insert("skad".to_owned(), Value::String(skad));
                u.insert("kB".to_owned(), liczba_f64(kb));
                ukryte.push(Value::Object(u));
            }
            let req = indeks(e, "request")?;
            let url = indeks(req, "url")?.clone();
            let mut dok = Map::new();
            dok.insert("url".to_owned(), url);
            dok.insert("ukryte".to_owned(), Value::Array(ukryte));
            dokumenty.push(Value::Object(dok));
        }
    }
    let mut dane = Vec::new();
    for e in &wpisy_all {
        if czy_dane(e)? {
            dane.push(wpis(e)?);
        }
    }
    let zaleznosci_val = zaleznosci(&dane)?;
    let mut odmowy = Vec::new();
    for w in &dane {
        let status = indeks(w, "status")?;
        if liczba_jak(Some(status), 401.0)
            || liczba_jak(Some(status), 403.0)
            || liczba_jak(Some(status), 429.0)
            || liczba_jak(Some(status), 503.0)
        {
            odmowy_push(&mut odmowy, w, status)?;
        }
    }
    let mut out = Map::new();
    out.insert("plik".to_owned(), Value::String(opis.to_owned()));
    out.insert("zadan".to_owned(), Value::from(wpisy_all.len() as i64));
    out.insert("dokumenty".to_owned(), Value::Array(dokumenty));
    out.insert("dane".to_owned(), Value::Array(dane));
    out.insert("zaleznosci".to_owned(), zaleznosci_val);
    out.insert("odmowy".to_owned(), Value::Array(odmowy));
    Ok(Value::Object(out))
}

fn odmowy_push(odmowy: &mut Vec<Value>, w: &Value, status: &Value) -> Result<(), Blad> {
    let metoda = tekst_pythona(indeks(w, "metoda")?);
    let url = tekst_pythona(indeks(w, "url")?);
    let status = tekst_pythona(status);
    odmowy.push(Value::String(format!("{metoda} {url} → {status}")));
    Ok(())
}

// ------------------------------------------------------------------ różnice

struct Grupa<'a> {
    klucz: (String, String),
    wpisy: Vec<&'a Value>,
}

fn grupy<'a>(dane: &'a [Value]) -> Result<Vec<Grupa<'a>>, Blad> {
    let mut out: Vec<Grupa<'a>> = Vec::new();
    for w in dane {
        let klucz = (
            tekst_pythona(indeks(w, "metoda")?),
            tekst_pythona(indeks(w, "szablon")?),
        );
        if let Some(g) = out.iter_mut().find(|g| g.klucz == klucz) {
            g.wpisy.push(w);
        } else {
            out.push(Grupa { klucz, wpisy: vec![w] });
        }
    }
    Ok(out)
}

fn mapa_pola<'a>(w: &'a Value, pole: &str) -> Result<&'a Map<String, Value>, Blad> {
    match indeks(w, pole)? {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not a dict", typ_pythona(inne)),
        )),
    }
}

struct Porownanie {
    zmienione: Map<String, Value>,
    tylko_a: Map<String, Value>,
    tylko_b: Map<String, Value>,
}

impl Porownanie {
    fn odleglosc(&self) -> usize {
        self.zmienione.len() + self.tylko_a.len() + self.tylko_b.len()
    }

    fn puste(&self) -> bool {
        self.zmienione.is_empty() && self.tylko_a.is_empty() && self.tylko_b.is_empty()
    }

    fn do_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("zmienione".to_owned(), Value::Object(self.zmienione.clone()));
        m.insert("tylko_a".to_owned(), Value::Object(self.tylko_a.clone()));
        m.insert("tylko_b".to_owned(), Value::Object(self.tylko_b.clone()));
        Value::Object(m)
    }
}

fn porownaj(a: &Map<String, Value>, b: &Map<String, Value>) -> Porownanie {
    let mut zmienione = Map::new();
    for (k, va) in a {
        if let Some(vb) = b.get(k)
            && va != vb
        {
            zmienione.insert(k.clone(), Value::Array(vec![va.clone(), vb.clone()]));
        }
    }
    let mut tylko_a = Map::new();
    for (k, va) in a {
        if !b.contains_key(k) {
            tylko_a.insert(k.clone(), va.clone());
        }
    }
    let mut tylko_b = Map::new();
    for (k, vb) in b {
        if !a.contains_key(k) {
            tylko_b.insert(k.clone(), vb.clone());
        }
    }
    Porownanie {
        zmienione,
        tylko_a,
        tylko_b,
    }
}

fn paruj<'a>(la: &[&'a Value], lb: &[&'a Value]) -> Result<Vec<(&'a Value, &'a Value)>, BladZrodla> {
    let mut wolne: Vec<&'a Value> = lb.to_vec();
    let mut out = Vec::new();
    for wa in la {
        if wolne.is_empty() {
            break;
        }
        let params_a = mapa_pola(wa, "parametry")?;
        let mut najlepszy = 0usize;
        let mut najlepsza = usize::MAX;
        for (idx, wb) in wolne.iter().enumerate() {
            let params_b = mapa_pola(wb, "parametry")?;
            let odl = porownaj(params_a, params_b).odleglosc();
            if odl < najlepsza {
                najlepsza = odl;
                najlepszy = idx;
            }
        }
        let wb = wolne.remove(najlepszy);
        out.push((*wa, wb));
    }
    Ok(out)
}

fn kolejnosc(dane: &[Value]) -> Result<Vec<String>, Blad> {
    let mut widziane = HashSet::new();
    let mut out = Vec::new();
    for w in dane {
        let nazwa = nazwa_zadania(w)?;
        if widziane.insert(nazwa.clone()) {
            out.push(nazwa);
        }
    }
    Ok(out)
}

/// Różnice dwóch nagrań HAR: parametry, ciało, odpowiedź, nowe i zniknięte żądania, kolejność wywołań.
pub(crate) fn roznice(plik_a: &Path, plik_b: &Path, strona: &dyn Strona) -> Result<Value, BladZrodla> {
    let a = analiza_har(plik_a, &tekst_sciezki(plik_a), strona)?;
    let b = analiza_har(plik_b, &tekst_sciezki(plik_b), strona)?;
    let dane_a = tablica(indeks(&a, "dane")?)?;
    let dane_b = tablica(indeks(&b, "dane")?)?;
    let ga = grupy(dane_a)?;
    let gb = grupy(dane_b)?;
    let mut pary = Vec::new();
    for grupa_a in &ga {
        let Some(grupa_b) = gb.iter().find(|g| g.klucz == grupa_a.klucz) else {
            continue;
        };
        for (i, (wa, wb)) in paruj(&grupa_a.wpisy, &grupa_b.wpisy)?.into_iter().enumerate() {
            let nr = i + 1;
            let par = porownaj(mapa_pola(wa, "parametry")?, mapa_pola(wb, "parametry")?);
            let puste_cialo = Value::Object(Map::new());
            let cialo_a = indeks(wa, "cialo")?;
            let cialo_b = indeks(wb, "cialo")?;
            let ciala = porownaj(
                &wartosci(if cialo_a.is_object() || cialo_a.is_array() {
                    cialo_a
                } else {
                    &puste_cialo
                }),
                &wartosci(if cialo_b.is_object() || cialo_b.is_array() {
                    cialo_b
                } else {
                    &puste_cialo
                }),
            );
            let ra = wartosci(indeks(wa, "_json")?);
            let rb = wartosci(indeks(wb, "_json")?);
            let mut wspolne: Vec<String> = Vec::new();
            for k in ra.keys() {
                if rb.contains_key(k) {
                    wspolne.push(k.clone());
                }
            }
            let mut zmiana = 0usize;
            for k in &wspolne {
                if ra.get(k) != rb.get(k) {
                    zmiana += 1;
                }
            }
            let odp_a = indeks(wa, "odpowiedz")?;
            let odp_b = indeks(wb, "odpowiedz")?;
            if par.puste() && ciala.puste() && odp_a == odp_b && zmiana == 0 {
                continue;
            }
            let wiele = if grupa_a.wpisy.len() > 1 {
                format!(" ({nr}. wywołanie)")
            } else {
                String::new()
            };
            let mut odpowiedz = Map::new();
            odpowiedz.insert("a".to_owned(), odp_a.clone());
            odpowiedz.insert("b".to_owned(), odp_b.clone());
            odpowiedz.insert(
                "zmienione_pola".to_owned(),
                Value::String(if wspolne.is_empty() {
                    "–".to_owned()
                } else {
                    format!("{zmiana} z {}", wspolne.len())
                }),
            );
            let mut p = Map::new();
            p.insert(
                "zadanie".to_owned(),
                Value::String(format!("{} {}{}", grupa_a.klucz.0, grupa_a.klucz.1, wiele)),
            );
            p.insert("parametry".to_owned(), par.do_value());
            p.insert("cialo".to_owned(), ciala.do_value());
            p.insert("odpowiedz".to_owned(), Value::Object(odpowiedz));
            pary.push(Value::Object(p));
        }
    }
    let tylko_a: Vec<Value> = ga
        .iter()
        .filter(|g| !gb.iter().any(|x| x.klucz == g.klucz))
        .map(|g| Value::String(format!("{} {}", g.klucz.0, g.klucz.1)))
        .collect();
    let tylko_b: Vec<Value> = gb
        .iter()
        .filter(|g| !ga.iter().any(|x| x.klucz == g.klucz))
        .map(|g| Value::String(format!("{} {}", g.klucz.0, g.klucz.1)))
        .collect();
    let kolejnosc_a: Vec<Value> = kolejnosc(dane_a)?.into_iter().map(Value::String).collect();
    let kolejnosc_b: Vec<Value> = kolejnosc(dane_b)?.into_iter().map(Value::String).collect();
    let mut out = Map::new();
    out.insert("pary".to_owned(), Value::Array(pary));
    out.insert("tylko_a".to_owned(), Value::Array(tylko_a));
    out.insert("tylko_b".to_owned(), Value::Array(tylko_b));
    out.insert("kolejnosc_a".to_owned(), Value::Array(kolejnosc_a));
    out.insert("kolejnosc_b".to_owned(), Value::Array(kolejnosc_b));
    Ok(Value::Object(out))
}

// ------------------------------------------------------------------ schemat

fn sufiks_path(p: &Path) -> String {
    let nazwa = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let Some(i) = nazwa.rfind('.') else {
        return String::new();
    };
    if i == 0 || i == nazwa.len() - 1 {
        return String::new();
    }
    nazwa[i..].to_owned()
}

fn zbierz_rglob(katalog: &Path, sufiks: &str, out: &mut Vec<PathBuf>) -> Result<(), Blad> {
    let wpisy = fs::read_dir(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, katalog))?;
        let p = wpis.path();
        let nazwa = wpis.file_name();
        if nazwa.to_string_lossy().ends_with(sufiks) {
            out.push(system::pathlib(p.as_os_str()));
        }
        let typ = wpis.file_type().map_err(|e| Blad::systemu(e, &p))?;
        if typ.is_dir() && !typ.is_symlink() {
            zbierz_rglob(&p, sufiks, out)?;
        }
    }
    Ok(())
}

fn rglob_sufiks(katalog: &Path, sufiks: &str) -> Result<Vec<PathBuf>, Blad> {
    let mut out = Vec::new();
    zbierz_rglob(katalog, sufiks, &mut out)?;
    out.sort_by_key(|p| system::normcase(p.as_os_str()));
    Ok(out)
}

fn dodaj_grupe(grupy: &mut Vec<(String, Vec<Value>)>, klucz: String, wartosc: Value) {
    if let Some((_, lista)) = grupy.iter_mut().find(|(k, _)| *k == klucz) {
        lista.push(wartosc);
    } else {
        grupy.push((klucz, vec![wartosc]));
    }
}

/// Odpowiedzi pogrupowane po żądaniu („GET host/ścieżka/{id}”); pliki `.json` to jedna grupa.
pub(crate) fn dokumenty_json(
    zrodla: &[PathBuf],
    zadanie: Option<&str>,
    strona: &dyn Strona,
) -> Result<Map<String, Value>, BladZrodla> {
    let mut grupy: Vec<(String, Vec<Value>)> = Vec::new();
    for z in zrodla {
        let p = system::pathlib(z.as_os_str());
        let pliki: Vec<PathBuf> = if p.is_dir() {
            let mut pliki = rglob_sufiks(&p, ".json")?;
            pliki.extend(rglob_sufiks(&p, ".har")?);
            pliki
        } else {
            vec![p]
        };
        for f in pliki {
            if sufiks_path(&f) == ".har" {
                let analiza = analiza_har(&f, &tekst_sciezki(&f), strona)?;
                let dane = tablica(indeks(&analiza, "dane")?)?;
                for w in dane {
                    let j = indeks(w, "_json")?;
                    if !j.is_null() {
                        let klucz = nazwa_zadania(w)?;
                        dodaj_grupe(&mut grupy, klucz, j.clone());
                    }
                }
            } else {
                let tekst = czytaj_plik_replace(&f)?;
                if let Some(j) = json_opcjonalny(Some(&tekst)) {
                    dodaj_grupe(&mut grupy, PLIKI_JSON.to_owned(), j);
                }
            }
        }
    }
    if let Some(z) = zadanie
        && !z.is_empty()
    {
        let z_dolne = z.to_lowercase();
        grupy.retain(|(k, _)| k.to_lowercase().contains(&z_dolne));
    }
    grupy.sort_by_key(|a| std::cmp::Reverse(a.1.len()));
    let mut mapa = Map::new();
    for (k, v) in grupy {
        mapa.insert(k, Value::Array(v));
    }
    Ok(mapa)
}

fn czy_cyfra(c: char) -> bool {
    wartosc_cyfry(c).is_some()
}

fn czy_data(znaki: &[char], i: usize) -> bool {
    if i + 10 > znaki.len() {
        return false;
    }
    znaki[i..i + 4].iter().all(|&c| czy_cyfra(c))
        && znaki[i + 4] == '-'
        && czy_cyfra(znaki[i + 5])
        && czy_cyfra(znaki[i + 6])
        && znaki[i + 7] == '-'
        && czy_cyfra(znaki[i + 8])
        && czy_cyfra(znaki[i + 9])
}

fn dopasuj_telefon(znaki: &[char], i: usize) -> Option<usize> {
    if i > 0 && (czy_cyfra(znaki[i - 1]) || znaki[i - 1] == '-') {
        return None;
    }
    if czy_data(znaki, i) {
        return None;
    }
    let pierwsza = if znaki[i] == '+' {
        i + 1
    } else if czy_cyfra(znaki[i]) {
        i
    } else {
        return None;
    };
    if pierwsza >= znaki.len() || !czy_cyfra(znaki[pierwsza]) {
        return None;
    }
    let mut koniec = pierwsza + 1;
    while koniec < znaki.len()
        && (czy_cyfra(znaki[koniec]) || znaki[koniec] == '-' || system::py_isspace(znaki[koniec]))
    {
        koniec += 1;
    }
    let mut ostatnia = koniec;
    while ostatnia > pierwsza + 1 && !czy_cyfra(znaki[ostatnia - 1]) {
        ostatnia -= 1;
    }
    if ostatnia <= pierwsza + 1 || !czy_cyfra(znaki[ostatnia - 1]) {
        return None;
    }
    let ostatni_indeks = ostatnia - 1;
    if ostatni_indeks - pierwsza < 8 {
        return None;
    }
    Some(ostatnia)
}

fn zamien_telefony(tekst: &str) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0;
    while i < znaki.len() {
        if let Some(koniec) = dopasuj_telefon(&znaki, i) {
            wynik.push_str("<numer>");
            i = koniec;
        } else {
            wynik.push(znaki[i]);
            i += 1;
        }
    }
    wynik
}

fn przyklad(v: &Value, lowca: &dyn Lowca) -> Result<String, BladZrodla> {
    let s = tekst_pythona(v);
    let s = lowca.zamien_email(&s)?;
    let s = zamien_telefony(&s);
    Ok(s.chars().take(40).collect())
}

struct SchematStan<'a> {
    lowca: &'a dyn Lowca,
    typy: Vec<(String, Map<String, Value>)>,
    indeksy: HashMap<String, usize>,
    obiekty: HashMap<String, i64>,
    obecne: HashMap<String, i64>,
    przyklady: HashMap<String, Vec<String>>,
}

impl SchematStan<'_> {
    fn idz(&mut self, v: &Value, sciezka: &str) -> Result<(), BladZrodla> {
        let typ = nazwa_typu(v).to_owned();
        let idx = match self.indeksy.get(sciezka).copied() {
            Some(i) => i,
            None => {
                let i = self.typy.len();
                self.typy.push((sciezka.to_owned(), Map::new()));
                self.indeksy.insert(sciezka.to_owned(), i);
                i
            }
        };
        {
            let mapa_typow = &mut self.typy[idx].1;
            let nowa = mapa_typow.get(&typ).and_then(Value::as_i64).unwrap_or(0) + 1;
            mapa_typow.insert(typ, Value::from(nowa));
        }
        match v {
            Value::Object(mapa) => {
                *self.obiekty.entry(sciezka.to_owned()).or_insert(0) += 1;
                for (k, x) in mapa {
                    let nowa = format!("{sciezka}.{k}");
                    *self.obecne.entry(nowa.clone()).or_insert(0) += 1;
                    self.idz(x, &nowa)?;
                }
            }
            Value::Array(lista) => {
                let nowa = format!("{sciezka}[]");
                for x in lista {
                    self.idz(x, &nowa)?;
                }
            }
            _ if !v.is_null() => {
                let s = przyklad(v, self.lowca)?;
                let lista = self.przyklady.entry(sciezka.to_owned()).or_default();
                if lista.len() < 3 && !lista.contains(&s) {
                    lista.push(s);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// Schemat sumy odpowiedzi JSON: typy, pola opcjonalne, null, niespójne typy, przykłady.
pub(crate) fn schemat(dokumenty: &[Value], lowca: &dyn Lowca) -> Result<Value, BladZrodla> {
    let mut stan = SchematStan {
        lowca,
        typy: Vec::new(),
        indeksy: HashMap::new(),
        obiekty: HashMap::new(),
        obecne: HashMap::new(),
        przyklady: HashMap::new(),
    };
    for d in dokumenty {
        stan.idz(d, "$")?;
    }
    let mut pola: Vec<(String, Value)> = Vec::new();
    for (sciezka, t) in &stan.typy {
        if sciezka == "$" {
            continue;
        }
        let klucz = !sciezka.ends_with("[]");
        let rodzic = if klucz {
            Some(sciezka.rsplit_once('.').map_or(sciezka.as_str(), |(r, _)| r))
        } else {
            None
        };
        let ile: i64 = t.values().filter_map(Value::as_i64).sum();
        let niepuste = t.keys().filter(|n| n.as_str() != "null").count();
        let obecne_val = if klucz {
            *stan.obecne.get(sciezka).unwrap_or(&0)
        } else {
            ile
        };
        let obiektow_val = if klucz {
            rodzic.and_then(|r| stan.obiekty.get(r)).copied().unwrap_or(0)
        } else {
            ile
        };
        let opcjonalne = klucz && obecne_val < obiektow_val;
        let null_proc = if ile > 0 {
            let null_count = t.get("null").and_then(Value::as_i64).unwrap_or(0);
            (((100 * null_count) as f64) / (ile as f64)).round_ties_even() as i64
        } else {
            0
        };
        let niespojne = niepuste > 1;
        let mut m = Map::new();
        m.insert("sciezka".to_owned(), Value::String(sciezka.clone()));
        m.insert("typy".to_owned(), Value::Object(t.clone()));
        m.insert("obecne".to_owned(), Value::from(obecne_val));
        m.insert("obiektow".to_owned(), Value::from(obiektow_val));
        m.insert("opcjonalne".to_owned(), Value::Bool(opcjonalne));
        m.insert("null_proc".to_owned(), Value::from(null_proc));
        m.insert("niespojne".to_owned(), Value::Bool(niespojne));
        let lista = stan.przyklady.get(sciezka).cloned().unwrap_or_default();
        m.insert(
            "przyklady".to_owned(),
            Value::Array(lista.into_iter().map(Value::String).collect()),
        );
        pola.push((sciezka.clone(), Value::Object(m)));
    }
    pola.sort_by(|a, b| a.0.cmp(&b.0));
    let pol = pola.len() as i64;
    let mut opcjonalnych = 0i64;
    let mut z_null = 0i64;
    let mut niespojnych = 0i64;
    for (_, p) in &pola {
        if p.get("opcjonalne").and_then(Value::as_bool) == Some(true) {
            opcjonalnych += 1;
        }
        if p.get("null_proc").and_then(Value::as_i64).is_some_and(|x| x > 0) {
            z_null += 1;
        }
        if p.get("niespojne").and_then(Value::as_bool) == Some(true) {
            niespojnych += 1;
        }
    }
    let uwaga = if dokumenty.len() < MALO_PROBEK {
        Value::String(format!(
            "mało próbek ({}): zbierz {}–30 różnych odpowiedzi (inne frazy, filtry, typy rekordów, dalsze strony)",
            dokumenty.len(),
            MALO_PROBEK
        ))
    } else {
        Value::Null
    };
    let mut podsumowanie = Map::new();
    podsumowanie.insert("pol".to_owned(), Value::from(pol));
    podsumowanie.insert("opcjonalnych".to_owned(), Value::from(opcjonalnych));
    podsumowanie.insert("z_null".to_owned(), Value::from(z_null));
    podsumowanie.insert("niespojnych".to_owned(), Value::from(niespojnych));
    let mut out = Map::new();
    out.insert("dokumentow".to_owned(), Value::from(dokumenty.len() as i64));
    out.insert(
        "pola".to_owned(),
        Value::Array(pola.into_iter().map(|(_, v)| v).collect()),
    );
    out.insert("podsumowanie".to_owned(), Value::Object(podsumowanie));
    out.insert("uwaga".to_owned(), uwaga);
    Ok(Value::Object(out))
}

/// Jedna grupa = pełny schemat; kilka = lista żądań do wyboru.
pub(crate) fn schemat_zrodel(
    zrodla: &[PathBuf],
    zadanie: Option<&str>,
    lowca: &dyn Lowca,
    strona: &dyn Strona,
) -> Result<Value, BladZrodla> {
    let grupy = dokumenty_json(zrodla, zadanie, strona)?;
    if grupy.len() == 1
        && let Some((klucz, docs)) = grupy.iter().next()
    {
        let dokumenty: &[Value] = match docs {
            Value::Array(a) => a.as_slice(),
            _ => &[],
        };
        let sch = schemat(dokumenty, lowca)?;
        let mut out = Map::new();
        out.insert("zadanie".to_owned(), Value::String(klucz.clone()));
        if let Value::Object(mapa) = sch {
            for (k, v) in mapa {
                out.insert(k, v);
            }
        }
        return Ok(Value::Object(out));
    }
    let mut zadania = Vec::new();
    for (k, v) in &grupy {
        let mut z = Map::new();
        z.insert("zadanie".to_owned(), Value::String(k.clone()));
        let ile = match v {
            Value::Array(a) => a.len() as i64,
            _ => 0,
        };
        z.insert("odpowiedzi".to_owned(), Value::from(ile));
        zadania.push(Value::Object(z));
    }
    let uwaga = if !grupy.is_empty() {
        "wybierz jedno żądanie: --zadanie <fragment>, np. ścieżka listy wyników".to_owned()
    } else {
        let mut s = "brak odpowiedzi JSON".to_owned();
        if let Some(z) = zadanie
            && !z.is_empty()
        {
            s.push_str(&format!(" dla „{z}”"));
        }
        s
    };
    let mut out = Map::new();
    out.insert("zadania".to_owned(), Value::Array(zadania));
    out.insert("uwaga".to_owned(), Value::String(uwaga));
    Ok(Value::Object(out))
}

// ------------------------------------------------------------------ nagrywanie

fn milisekundy(czekaj: f64) -> Result<i64, Blad> {
    let x = czekaj * 1000.0;
    if x.is_nan() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "cannot convert float NaN to integer",
        ));
    }
    if x.is_infinite() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "cannot convert float infinity to integer",
        ));
    }
    Ok(x.trunc() as i64)
}

/// Zależności nagrywania HAR: sąsiedzi z Pythona i wyjście tekstowe.
pub(crate) struct Nagrywanie<'a> {
    pub lowca: &'a dyn Lowca,
    pub strona: &'a dyn Strona,
    pub wypisz: &'a dyn Wyjscie,
}

impl std::fmt::Debug for Nagrywanie<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Nagrywanie").finish_non_exhaustive()
    }
}

/// Proces z własnym drzewem: na Unix grupa procesów, na Windows obiekt zadania.
struct Proces {
    dziecko: Child,
    #[cfg(windows)]
    zadanie: std::os::windows::io::OwnedHandle,
    zakonczone: bool,
}

impl Proces {
    fn uruchom(cmd: &mut Command) -> io::Result<Self> {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
            Ok(Self {
                dziecko: cmd.spawn()?,
                zakonczone: false,
            })
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
            let flagi = if proces::ma_konsole() { 0 } else { CREATE_NO_WINDOW };
            let mut dziecko = cmd.creation_flags(flagi | CREATE_SUSPENDED).spawn()?;
            match system::windows::uruchom_w_zadaniu(&dziecko) {
                Ok(zadanie) => Ok(Self {
                    dziecko,
                    zadanie,
                    zakonczone: false,
                }),
                Err(e) => {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    Err(e)
                }
            }
        }
    }

    fn zatrzymaj(&mut self) {
        if self.zakonczone {
            return;
        }
        #[cfg(unix)]
        // SAFETY: proces uruchomiony z `process_group(0)` jest liderem własnej grupy procesów.
        unsafe {
            libc::killpg(self.dziecko.id() as libc::pid_t, libc::SIGKILL);
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            // SAFETY: posiadamy otwarty uchwyt zadania naszego procesu.
            unsafe {
                windows_sys::Win32::System::JobObjects::TerminateJobObject(self.zadanie.as_raw_handle(), 1);
            }
        }
        let _ = self.dziecko.kill();
        let _ = self.dziecko.wait();
        self.zakonczone = true;
    }
}

impl Drop for Proces {
    fn drop(&mut self) {
        self.zatrzymaj();
    }
}

/// Dekoder strumienia UTF-8: niepełny znak na końcu porcji czeka na następne bajty.
struct Dekoder {
    reszta: Vec<u8>,
}

impl Dekoder {
    fn nowy() -> Self {
        Self { reszta: Vec::new() }
    }

    fn dekoduj(&mut self, bajty: &[u8]) -> String {
        self.reszta.extend_from_slice(bajty);
        let mut wynik = String::new();
        loop {
            match std::str::from_utf8(&self.reszta) {
                Ok(tekst) => {
                    wynik.push_str(tekst);
                    self.reszta.clear();
                    break;
                }
                Err(e) => {
                    let poprawny = e.valid_up_to();
                    let blad = e.error_len();
                    if poprawny > 0
                        && let Ok(tekst) = std::str::from_utf8(&self.reszta[..poprawny])
                    {
                        wynik.push_str(tekst);
                    }
                    match blad {
                        Some(ile) => {
                            wynik.push('\u{fffd}');
                            self.reszta.drain(..poprawny + ile);
                        }
                        None => {
                            self.reszta.drain(..poprawny);
                            break;
                        }
                    }
                }
            }
        }
        wynik
    }

    fn zakoncz(&mut self) -> String {
        if self.reszta.is_empty() {
            return String::new();
        }
        let wynik = String::from_utf8_lossy(&self.reszta).into_owned();
        self.reszta.clear();
        wynik
    }
}

fn czytaj_strumien(mut strumien: impl Read, blad: bool, nadawca: mpsc::Sender<(bool, io::Result<String>)>) {
    let mut dekoder = Dekoder::nowy();
    let mut bufor = [0u8; 8192];
    loop {
        match strumien.read(&mut bufor) {
            Ok(0) => break,
            Ok(n) => {
                let tekst = dekoder.dekoduj(&bufor[..n]);
                if !tekst.is_empty() && nadawca.send((blad, Ok(tekst))).is_err() {
                    return;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                let _ = nadawca.send((blad, Err(e)));
                return;
            }
        }
    }
    let reszta = dekoder.zakoncz();
    if !reszta.is_empty() {
        let _ = nadawca.send((blad, Ok(reszta)));
    }
}

fn przekaz_dane(
    proces: &mut Proces,
    wypisz: &dyn Wyjscie,
    blad: bool,
    dane: io::Result<String>,
) -> Result<(), BladZrodla> {
    match dane {
        Ok(tekst) => {
            if let Err(b) = wypisz.strumien(blad, &tekst) {
                proces.zatrzymaj();
                return Err(b);
            }
            Ok(())
        }
        Err(e) => {
            proces.zatrzymaj();
            Err(Blad::bez_sciezki(e).into())
        }
    }
}

/// Uruchamia polecenie i przekazuje stdout oraz stderr na bieżąco, z przerwaniem i drzewem procesu.
fn uruchom_strumien(
    cmd: &mut Command,
    wypisz: &dyn Wyjscie,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, BladZrodla> {
    let mut proces = match Proces::uruchom(cmd) {
        Ok(proces) => proces,
        Err(e) => {
            let program = cmd.get_program().to_os_string();
            return Err(Blad::systemu(e, Path::new(&program)).into());
        }
    };
    let (nadawca, odbiorca) = mpsc::channel();
    let wyjscie = proces.dziecko.stdout.take().expect("stdout potoku");
    let bledy = proces.dziecko.stderr.take().expect("stderr potoku");
    let nadawca_wyjscia = nadawca.clone();
    let nadawca_bledow = nadawca;
    let watek_wyjscia = thread::spawn(move || czytaj_strumien(wyjscie, false, nadawca_wyjscia));
    let watek_bledow = thread::spawn(move || czytaj_strumien(bledy, true, nadawca_bledow));
    let mut kod: Option<i32> = None;
    let mut po_wyjsciu: Option<Instant> = None;
    let mut rozlaczony = false;
    loop {
        if let Err(e) = przerwanie() {
            proces.zatrzymaj();
            return Err(BladZrodla::Przerwanie(e));
        }
        while let Ok((blad, dane)) = odbiorca.try_recv() {
            if let Err(e) = przerwanie() {
                proces.zatrzymaj();
                return Err(BladZrodla::Przerwanie(e));
            }
            przekaz_dane(&mut proces, wypisz, blad, dane)?;
        }
        if kod.is_none() {
            match proces.dziecko.try_wait() {
                Ok(Some(status)) => {
                    kod = Some(proces::kod(status));
                    po_wyjsciu = Some(Instant::now());
                }
                Ok(None) => {}
                Err(e) => {
                    proces.zatrzymaj();
                    return Err(Blad::bez_sciezki(e).into());
                }
            }
        }
        if rozlaczony {
            let Some(wynik) = kod else {
                thread::sleep(Duration::from_millis(20));
                continue;
            };
            let _ = watek_wyjscia.join();
            let _ = watek_bledow.join();
            proces.zakonczone = true;
            return Ok(wynik);
        }
        match odbiorca.recv_timeout(Duration::from_millis(20)) {
            Ok((blad, dane)) => {
                if let Err(e) = przerwanie() {
                    proces.zatrzymaj();
                    return Err(BladZrodla::Przerwanie(e));
                }
                przekaz_dane(&mut proces, wypisz, blad, dane)?;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => rozlaczony = true,
        }
        if let Some(wynik) = kod
            && po_wyjsciu.is_some_and(|start| start.elapsed() >= Duration::from_millis(500))
        {
            proces.zatrzymaj();
            let _ = watek_wyjscia.join();
            let _ = watek_bledow.join();
            while let Ok((blad, dane)) = odbiorca.try_recv() {
                przekaz_dane(&mut proces, wypisz, blad, dane)?;
            }
            return Ok(wynik);
        }
    }
}

/// Nagranie ruchu strony do HAR przez Node i `har.cjs`; najpierw sprawdza `robots.txt`.
pub(crate) fn nagraj(
    url: &str,
    plik_wyjscia: &str,
    czekaj: f64,
    przewin: bool,
    srodowisko: &Nagrywanie<'_>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, BladZrodla> {
    przerwanie().map_err(BladZrodla::Przerwanie)?;
    let url = if url.contains("://") {
        url.to_owned()
    } else {
        format!("https://{url}")
    };
    let ua = srodowisko.lowca.ua()?;
    let strona = srodowisko.strona;
    let pozwala = match srodowisko.lowca.lowca_strony() {
        Some(lowca_strony) => strona.robots_pozwala_z(&url, &ua, lowca_strony, przerwanie)?,
        None => strona.robots_pozwala(&url, &ua)?,
    };
    if !pozwala {
        srodowisko.wypisz.linia(
            true,
            &format!("✗ {url}: robots.txt nie pozwala (User-Agent jarvo-lowca); to granica, nie zagadka"),
        )?;
        return Ok(3);
    }
    let wyjscie = system::pathlib(OsStr::new(plik_wyjscia));
    let rodzic = rodzic_pathlib(&wyjscie);
    fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
    let Some(node) = przenosne::program(OsStr::new("node"), None) else {
        srodowisko.wypisz.linia(
            true,
            "✗ brak programu node (Node.js z instalacji Jarva w PATH); nagranie HAR wymaga playwright-core",
        )?;
        return Ok(1);
    };
    let har = srodowisko.strona.har_cjs()?;
    let ms = milisekundy(czekaj)?;
    let mut cmd = Command::new(&node);
    cmd.arg(&har);
    cmd.arg(&url);
    cmd.arg(plik_wyjscia);
    cmd.arg("--czekaj");
    cmd.arg(ms.to_string());
    if przewin {
        cmd.arg("--przewin");
    }
    cmd.env("JARVO_UA", &ua);
    przerwanie().map_err(BladZrodla::Przerwanie)?;
    uruchom_strumien(&mut cmd, srodowisko.wypisz, przerwanie)
}

// ------------------------------------------------------------------ wydruk

fn bez_prywatnych(v: &Value) -> Value {
    match v {
        Value::Object(mapa) => {
            let mut out = Map::new();
            for (k, x) in mapa {
                if !k.starts_with('_') {
                    out.insert(k.clone(), bez_prywatnych(x));
                }
            }
            Value::Object(out)
        }
        Value::Array(lista) => Value::Array(lista.iter().map(bez_prywatnych).collect()),
        inne => inne.clone(),
    }
}

/// Wydruk analizy HAR dla człowieka.
pub(crate) fn drukuj_har(a: &Value, wypisz: &dyn Wyjscie) -> Result<(), BladZrodla> {
    let dane = tablica(indeks(a, "dane")?)?;
    wypisz.linia(
        false,
        &format!(
            "{}: {} żądań, z danymi: {}",
            tekst_pythona(indeks(a, "plik")?),
            tekst_pythona(indeks(a, "zadan")?),
            dane.len()
        ),
    )?;
    for d in tablica(indeks(a, "dokumenty")?)? {
        let ukryte = tablica(indeks(d, "ukryte")?)?;
        if !ukryte.is_empty() {
            let lista: Vec<String> = ukryte
                .iter()
                .map(|u| {
                    Ok(format!(
                        "{} {} kB",
                        tekst_pythona(indeks(u, "skad")?),
                        tekst_pythona(indeks(u, "kB")?)
                    ))
                })
                .collect::<Result<Vec<_>, Blad>>()?;
            wypisz.linia(
                false,
                &format!(
                    "  dokument {}: dane ukryte w HTML: {}",
                    tekst_pythona(indeks(d, "url")?),
                    lista.join(", ")
                ),
            )?;
        }
    }
    for w in dane {
        let parametry = match indeks(w, "parametry")? {
            Value::Object(m) => m,
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    format!("'{}' object has no attribute 'items'", typ_pythona(inne)),
                )
                .into());
            }
        };
        let par = parametry
            .iter()
            .map(|(k, v)| format!("{k}={}", tekst_pythona(v)).chars().take(40).collect::<String>())
            .collect::<Vec<_>>()
            .join(", ");
        let cialo_val = indeks(w, "cialo")?;
        let cialo = match cialo_val {
            Value::Object(m) => m.keys().take(8).cloned().collect::<Vec<_>>().join(", "),
            inne => {
                if prawdziwa(inne) {
                    "tekst".to_owned()
                } else {
                    String::new()
                }
            }
        };
        let mut linia = format!(
            "  {} {}",
            tekst_pythona(indeks(w, "metoda")?),
            tekst_pythona(indeks(w, "szablon")?)
        );
        if !par.is_empty() {
            linia.push_str(&format!(" ?{par}"));
        }
        if !cialo.is_empty() {
            linia.push_str(&format!(" · ciało: {cialo}"));
        }
        wypisz.linia(false, &linia)?;
        let rozmiar = match indeks(w, "rozmiar")? {
            Value::Number(n) => n.as_f64().unwrap_or(0.0),
            inne if prawdziwa(inne) => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("unsupported operand type(s) for /: '{}' and 'int'", typ_pythona(inne)),
                )
                .into());
            }
            _ => 0.0,
        };
        let kb = zaokraglij(rozmiar / 1024.0, 1);
        let odpowiedz = indeks(w, "odpowiedz")?;
        let odp = if prawdziwa(odpowiedz) {
            tekst_pythona(odpowiedz)
        } else {
            "(nie JSON)".to_owned()
        };
        wypisz.linia(
            false,
            &format!(
                "      {} {} {} kB · {}",
                tekst_pythona(indeks(w, "status")?),
                tekst_pythona(indeks(w, "typ")?),
                repr_float(kb),
                odp
            ),
        )?;
        let przyrostowo = match indeks(w, "przyrostowo")? {
            Value::Object(m) => m,
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    format!("'{}' object has no attribute 'items'", typ_pythona(inne)),
                )
                .into());
            }
        };
        if !przyrostowo.is_empty() {
            let lista = przyrostowo
                .iter()
                .map(|(k, v)| {
                    format!("{k}: {}", tekst_pythona(v))
                        .chars()
                        .take(60)
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join(", ");
            wypisz.linia(false, &format!("      przyrostowo: {lista}"))?;
        }
    }
    for z in tablica(indeks(a, "zaleznosci")?)? {
        wypisz.linia(
            false,
            &format!(
                "  zależność: {} bierze {} z odpowiedzi {}",
                tekst_pythona(indeks(z, "zadanie")?),
                tekst_pythona(indeks(z, "pole")?),
                tekst_pythona(indeks(z, "z_odpowiedzi")?)
            ),
        )?;
    }
    for o in tablica(indeks(a, "odmowy")?)? {
        wypisz.linia(
            false,
            &format!("  ✗ odmowa: {} (blokada: nie obchodzimy)", tekst_pythona(o)),
        )?;
    }
    Ok(())
}

/// Wydruk różnic dwóch nagrań HAR.
pub(crate) fn drukuj_roznice(r: &Value, wypisz: &dyn Wyjscie) -> Result<(), BladZrodla> {
    let pary = tablica(indeks(r, "pary")?)?;
    let tylko_a = tablica(indeks(r, "tylko_a")?)?;
    let tylko_b = tablica(indeks(r, "tylko_b")?)?;
    if pary.is_empty() && tylko_a.is_empty() && tylko_b.is_empty() {
        wypisz.linia(false, "bez różnic w żądaniach z danymi")?;
    }
    for p in pary {
        wypisz.linia(false, &tekst_pythona(indeks(p, "zadanie")?))?;
        for (co, klucz) in [("parametr", "parametry"), ("ciało", "cialo")] {
            let d = indeks(p, klucz)?;
            let zmienione = match indeks(d, "zmienione")? {
                Value::Object(m) => m,
                inne => {
                    return Err(Blad::komunikat(
                        Rodzaj::BrakAtrybutu,
                        format!("'{}' object has no attribute 'items'", typ_pythona(inne)),
                    )
                    .into());
                }
            };
            for (k, v) in zmienione {
                let para = tablica(v)?;
                let va = para.first().cloned().unwrap_or(Value::Null);
                let vb = para.get(1).cloned().unwrap_or(Value::Null);
                wypisz.linia(
                    false,
                    &format!("  {co} {k}: {} → {}", tekst_pythona(&va), tekst_pythona(&vb)),
                )?;
            }
            for (k, v) in object_entries(indeks(d, "tylko_a")?)? {
                wypisz.linia(false, &format!("  {co} {k}: tylko w A ({})", tekst_pythona(v)))?;
            }
            for (k, v) in object_entries(indeks(d, "tylko_b")?)? {
                wypisz.linia(false, &format!("  {co} {k}: tylko w B ({})", tekst_pythona(v)))?;
            }
        }
        let o = indeks(p, "odpowiedz")?;
        let oa = indeks(o, "a")?;
        let ob = indeks(o, "b")?;
        let mut linia = format!("  odpowiedź: {}", tekst_pythona(oa));
        if oa != ob {
            linia.push_str(&format!(" → {}", tekst_pythona(ob)));
        }
        linia.push_str(&format!(
            "; zmienione wartości: {}",
            tekst_pythona(indeks(o, "zmienione_pola")?)
        ));
        wypisz.linia(false, &linia)?;
    }
    for s in tylko_a {
        wypisz.linia(false, &format!("tylko w A: {}", tekst_pythona(s)))?;
    }
    for s in tylko_b {
        wypisz.linia(false, &format!("tylko w B: {}", tekst_pythona(s)))?;
    }
    let kolejnosc_a = tablica(indeks(r, "kolejnosc_a")?)?;
    let kolejnosc_b = tablica(indeks(r, "kolejnosc_b")?)?;
    if kolejnosc_a != kolejnosc_b {
        let a = kolejnosc_a.iter().map(tekst_pythona).collect::<Vec<_>>().join(" → ");
        let b = kolejnosc_b.iter().map(tekst_pythona).collect::<Vec<_>>().join(" → ");
        wypisz.linia(false, &format!("kolejność A: {a}"))?;
        wypisz.linia(false, &format!("kolejność B: {b}"))?;
    }
    Ok(())
}

fn object_entries(v: &Value) -> Result<&Map<String, Value>, Blad> {
    match v {
        Value::Object(m) => Ok(m),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'items'", typ_pythona(inne)),
        )),
    }
}

/// Wydruk schematu odpowiedzi JSON.
pub(crate) fn drukuj_schemat(s: &Value, wypisz: &dyn Wyjscie) -> Result<(), BladZrodla> {
    if let Some(zadania) = s.get("zadania") {
        for z in tablica(zadania)? {
            let ile = indeks(z, "odpowiedzi")?.as_i64().unwrap_or(0);
            wypisz.linia(
                false,
                &format!("  {:>3}× {}", ile, tekst_pythona(indeks(z, "zadanie")?)),
            )?;
        }
        wypisz.linia(false, &format!("! {}", tekst_pythona(indeks(s, "uwaga")?)))?;
        return Ok(());
    }
    let p = indeks(s, "podsumowanie")?;
    wypisz.linia(
        false,
        &format!(
            "{}: dokumentów: {}, pól: {}, opcjonalnych: {}, z null: {}, niespójnych typów: {}",
            tekst_pythona(indeks(s, "zadanie")?),
            tekst_pythona(indeks(s, "dokumentow")?),
            tekst_pythona(indeks(p, "pol")?),
            tekst_pythona(indeks(p, "opcjonalnych")?),
            tekst_pythona(indeks(p, "z_null")?),
            tekst_pythona(indeks(p, "niespojnych")?)
        ),
    )?;
    let uwaga = indeks(s, "uwaga")?;
    if prawdziwa(uwaga) {
        wypisz.linia(false, &format!("  ! {}", tekst_pythona(uwaga)))?;
    }
    for f in tablica(indeks(s, "pola")?)? {
        let typy_map = object_entries(indeks(f, "typy")?)?;
        let typy = typy_map
            .iter()
            .map(|(t, n)| format!("{t} {}", tekst_pythona(n)))
            .collect::<Vec<_>>()
            .join("/");
        let mut znaki = Vec::new();
        if indeks(f, "opcjonalne")?.as_bool().unwrap_or(false) {
            znaki.push(format!(
                "OPCJONALNE ({}/{})",
                tekst_pythona(indeks(f, "obecne")?),
                tekst_pythona(indeks(f, "obiektow")?)
            ));
        }
        if prawdziwa(indeks(f, "null_proc")?) {
            znaki.push(format!("NULL {}%", tekst_pythona(indeks(f, "null_proc")?)));
        }
        if indeks(f, "niespojne")?.as_bool().unwrap_or(false) {
            znaki.push("NIESPÓJNE TYPY".to_owned());
        }
        let znaczniki: String = znaki
            .iter()
            .filter(|z| !z.is_empty())
            .map(|z| format!(" · {z}"))
            .collect();
        let lista = tablica(indeks(f, "przyklady")?)?;
        let przyklady = if lista.is_empty() {
            String::new()
        } else {
            let x = lista.iter().map(repr_wartosci).collect::<Vec<_>>().join(", ");
            format!(" · np. {x}")
        };
        wypisz.linia(
            false,
            &format!(
                "  {}: {}{}{}",
                tekst_pythona(indeks(f, "sciezka")?),
                typy,
                znaczniki,
                przyklady
            ),
        )?;
    }
    Ok(())
}

// ------------------------------------------------------------------ CLI

/// Pomoc główna CLI (`jarvo skrypt zrodlo --help`), z `{prog}` do podmiany.
pub(crate) const POMOC_TOP: &str = r#"usage: {prog} [-h] {nagraj,har,roznice,schemat} ...

Rozpoznanie nowego publicznego źródła danych, zanim powstanie skrypt (skill `rozpoznanie-zrodla`, 0 tokenów).

    jarvo skrypt zrodlo nagraj <url> -o a.har [--czekaj 3] [--przewin]   # ruch strony w przeglądarce (bez obrazków i fontów)
    jarvo skrypt zrodlo har a.har [--json]                               # żądania z danymi: metoda, ścieżka, parametry, kształt
                                                               # odpowiedzi, nagłówki do pobierania przyrostowego
                                                               # (ETag, Last-Modified), zależności, dane ukryte w HTML
    jarvo skrypt zrodlo roznice a.har b.har [--json]                     # nagrania różniące się JEDNĄ rzeczą (strona 2, inna
                                                               # fraza, filtr): co się zmieniło w parametrach, ciele,
                                                               # odpowiedzi; nowe i zniknięte żądania
    jarvo skrypt zrodlo schemat <plik.json|plik.har|katalog>… [--zadanie /v1/szukaj] [--json]
                                                               # schemat jednego żądania z 20–30 różnych odpowiedzi:
                                                               # typy, pola opcjonalne, null, niespójne typy, przykłady

Po co: zrozumieć model zapytań źródła (parametry, paginacja, kolejność wywołań) i pełny kształt danych, zanim
napiszemy skrypt, zamiast klikać stronę w przeglądarce przy każdym przebiegu. Ekstraktor zbudowany na pierwszych
100 rekordach potrafi po cichu gubić pola, które pojawiają się dalej: schemat sumy to pokazuje.

Granice jak w całym Łowcy: tylko strony publiczne bez logowania, `robots.txt` (nagraj sprawdza), uczciwy User-Agent,
odmowa albo ochrona antybotowa = blokada (kod 3). Najpierw oficjalne API i dokumentacja źródła; regulamin i prawo do
bazy danych (pobieranie istotnej części cudzej bazy) ocenia człowiek przed pierwszym przebiegiem.

positional arguments:
  {nagraj,har,roznice,schemat}

options:
  -h, --help            show this help message and exit
"#;

/// Pomoc podkomendy `nagraj`.
pub(crate) const POMOC_NAGRAJ: &str = r#"usage: {prog} nagraj [-h] -o WYJSCIE [--czekaj CZEKAJ] [--przewin] url

positional arguments:
  url

options:
  -h, --help            show this help message and exit
  -o, --wyjscie WYJSCIE
  --czekaj CZEKAJ       sekundy po załadowaniu (doładowania, leniwe listy)
  --przewin             przewiń stronę (listy doładowywane przy przewijaniu)
"#;

/// Pomoc podkomendy `har`.
pub(crate) const POMOC_HAR: &str = r#"usage: {prog} har [-h] [--json] plik

positional arguments:
  plik

options:
  -h, --help  show this help message and exit
  --json
"#;

/// Pomoc podkomendy `roznice`.
pub(crate) const POMOC_ROZNICE: &str = r#"usage: {prog} roznice [-h] [--json] a b

positional arguments:
  a
  b

options:
  -h, --help  show this help message and exit
  --json
"#;

/// Pomoc podkomendy `schemat`.
pub(crate) const POMOC_SCHEMAT: &str = r#"usage: {prog} schemat [-h] [--zadanie ZADANIE] [--json] zrodla [zrodla ...]

positional arguments:
  zrodla

options:
  -h, --help         show this help message and exit
  --zadanie ZADANIE  fragment żądania z `har`, np. /v1/szukaj (gdy nagranie ma
                     kilka)
  --json
"#;

fn podstaw_prog(szablon: &str, prog: &str) -> String {
    szablon.replace("{prog}", prog)
}

fn usage(szablon: &str, prog: &str) -> String {
    podstaw_prog(szablon, prog).split('\n').next().unwrap_or("").to_owned()
}

fn blad_argumentu(szablon: &str, prog: &str, komenda: Option<&str>, tekst: &str) -> String {
    let uzycie = usage(szablon, prog);
    let przedrostek = match komenda {
        Some(k) => format!("{prog} {k}"),
        None => prog.to_owned(),
    };
    format!("{uzycie}\n{przedrostek}: error: {tekst}\n")
}

fn brak_wartosci(prog: &str, szablon: &str, komenda: &str, opcja: &str) -> String {
    blad_argumentu(
        szablon,
        prog,
        Some(komenda),
        &format!("argument {opcja}: expected one argument"),
    )
}

fn liczba_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    let cyfra = |c: char| wartosc_cyfry(c).is_some();
    let same_cyfry = |x: &str| x.chars().all(cyfra);
    let mut czesci = reszta.splitn(2, '.');
    let calosc = czesci.next().unwrap_or("");
    match czesci.next() {
        None => !calosc.is_empty() && same_cyfry(calosc),
        Some(ulamek) => same_cyfry(calosc) && !ulamek.is_empty() && same_cyfry(ulamek),
    }
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.starts_with('-') && s != "-" && !liczba_ujemna(s) && !s.contains(' ')
}

fn wez_wartosc(
    reszta: &[String],
    indeks: usize,
    wbudowana: Option<String>,
    blad: impl FnOnce() -> String,
) -> Result<(String, bool), String> {
    if let Some(w) = wbudowana {
        return Ok((w, false));
    }
    match reszta.get(indeks + 1) {
        Some(n) if !wyglada_na_opcje(n) => Ok((n.clone(), true)),
        _ => Err(blad()),
    }
}

enum Dluga<'a> {
    Opcja(&'static str, Option<&'a str>),
    Ambig(Vec<&'static str>),
    Nieznana,
}

fn dluga_opcja<'a>(arg: &'a str, opcje: &[&'static str]) -> Dluga<'a> {
    let (nazwa, wartosc) = match arg.split_once('=') {
        Some((nazwa, wartosc)) => (nazwa, Some(wartosc)),
        None => (arg, None),
    };
    if let Some(&dokladna) = opcje.iter().find(|opcja| **opcja == nazwa) {
        return Dluga::Opcja(dokladna, wartosc);
    }
    let pasujace: Vec<&'static str> = opcje.iter().copied().filter(|opcja| opcja.starts_with(nazwa)).collect();
    match pasujace.len() {
        0 => Dluga::Nieznana,
        1 => Dluga::Opcja(pasujace[0], wartosc),
        _ => Dluga::Ambig(pasujace),
    }
}

fn blad_ambig(szablon: &str, prog: &str, komenda: &str, arg: &str, pasujace: &[&'static str]) -> String {
    blad_argumentu(
        szablon,
        prog,
        Some(komenda),
        &format!("ambiguous option: {arg} could match {}", pasujace.join(", ")),
    )
}

fn blad_jawny(szablon: &str, prog: &str, komenda: Option<&str>, opcja: &str, wartosc: &str) -> String {
    blad_argumentu(
        szablon,
        prog,
        komenda,
        &format!(
            "argument {opcja}: ignored explicit argument {}",
            system::repr_napisu(wartosc)
        ),
    )
}

enum Pomoc<'a> {
    Nie,
    Pokaz,
    Jawny(&'a str),
}

/// `-h` i jego klastry (`-hx`, `-h=x`) jak argparse: jawny argument daje błąd `ignored explicit argument`.
fn krotka_pomoc(arg: &str) -> Pomoc<'_> {
    let Some(reszta) = arg.strip_prefix("-h") else {
        return Pomoc::Nie;
    };
    if reszta.is_empty() {
        return Pomoc::Pokaz;
    }
    let jawny = reszta.strip_prefix('=').unwrap_or(reszta);
    Pomoc::Jawny(jawny)
}

#[derive(Debug)]
enum Polecenie {
    Nagraj {
        url: String,
        wyjscie: String,
        czekaj: f64,
        przewin: bool,
    },
    Har {
        plik: String,
        json: bool,
    },
    Roznice {
        a: String,
        b: String,
        json: bool,
    },
    Schemat {
        zrodla: Vec<String>,
        zadanie: Option<String>,
        json: bool,
    },
}

fn parsuj_nagraj(prog: &str, reszta: &[String], extra: &mut Vec<String>) -> Result<Result<Polecenie, String>, String> {
    let szablon = POMOC_NAGRAJ;
    let mut url: Option<String> = None;
    let mut wyjscie: Option<String> = None;
    let mut czekaj = 3.0f64;
    let mut przewin = false;
    let mut pomijaj = false;
    let mut po_kresce = false;
    for (i, arg) in reszta.iter().enumerate() {
        if pomijaj {
            pomijaj = false;
            continue;
        }
        if po_kresce {
            if url.is_none() {
                url = Some(arg.clone());
            } else {
                extra.push(arg.clone());
            }
            continue;
        }
        if arg == "--" {
            po_kresce = true;
            continue;
        }
        match krotka_pomoc(arg) {
            Pomoc::Pokaz => return Ok(Err(podstaw_prog(szablon, prog))),
            Pomoc::Jawny(w) => return Err(blad_jawny(szablon, prog, Some("nagraj"), "-h/--help", w)),
            Pomoc::Nie => {}
        }
        if arg.starts_with("--") {
            match dluga_opcja(arg, &["--help", "--wyjscie", "--czekaj", "--przewin"]) {
                Dluga::Ambig(pasujace) => {
                    return Err(blad_ambig(szablon, prog, "nagraj", arg, &pasujace));
                }
                Dluga::Nieznana => {
                    extra.push(arg.clone());
                    continue;
                }
                Dluga::Opcja("--help", wartosc) => {
                    if let Some(w) = wartosc {
                        return Err(blad_jawny(szablon, prog, Some("nagraj"), "-h/--help", w));
                    }
                    return Ok(Err(podstaw_prog(szablon, prog)));
                }
                Dluga::Opcja("--wyjscie", wartosc) => {
                    let (w, zjedz) = wez_wartosc(reszta, i, wartosc.map(str::to_owned), || {
                        brak_wartosci(prog, szablon, "nagraj", "-o/--wyjscie")
                    })?;
                    pomijaj = zjedz;
                    wyjscie = Some(w);
                }
                Dluga::Opcja("--czekaj", wartosc) => {
                    let (w, zjedz) = wez_wartosc(reszta, i, wartosc.map(str::to_owned), || {
                        brak_wartosci(prog, szablon, "nagraj", "--czekaj")
                    })?;
                    pomijaj = zjedz;
                    czekaj = fundament::json::parsuj::<f64>(&w).ok_or_else(|| {
                        blad_argumentu(
                            szablon,
                            prog,
                            Some("nagraj"),
                            &format!("argument --czekaj: invalid float value: {}", system::repr_napisu(&w)),
                        )
                    })?;
                }
                Dluga::Opcja("--przewin", wartosc) => {
                    if let Some(w) = wartosc {
                        return Err(blad_jawny(szablon, prog, Some("nagraj"), "--przewin", w));
                    }
                    przewin = true;
                }
                Dluga::Opcja(_, _) => unreachable!(),
            }
            continue;
        }
        if let Some(reszta_o) = arg.strip_prefix("-o") {
            let wbudowana = if reszta_o.is_empty() {
                None
            } else if let Some(w) = reszta_o.strip_prefix('=') {
                Some(w.to_owned())
            } else {
                Some(reszta_o.to_owned())
            };
            let (w, zjedz) = wez_wartosc(reszta, i, wbudowana, || {
                brak_wartosci(prog, szablon, "nagraj", "-o/--wyjscie")
            })?;
            pomijaj = zjedz;
            wyjscie = Some(w);
            continue;
        }
        if wyglada_na_opcje(arg) {
            extra.push(arg.clone());
            continue;
        }
        if url.is_none() {
            url = Some(arg.clone());
        } else {
            extra.push(arg.clone());
        }
    }
    let mut brak = Vec::new();
    if url.is_none() {
        brak.push("url");
    }
    if wyjscie.is_none() {
        brak.push("-o/--wyjscie");
    }
    if !brak.is_empty() {
        return Err(blad_argumentu(
            szablon,
            prog,
            Some("nagraj"),
            &format!("the following arguments are required: {}", brak.join(", ")),
        ));
    }
    if !extra.is_empty() {
        return Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            &format!("unrecognized arguments: {}", extra.join(" ")),
        ));
    }
    Ok(Ok(Polecenie::Nagraj {
        url: url.unwrap_or_default(),
        wyjscie: wyjscie.unwrap_or_default(),
        czekaj,
        przewin,
    }))
}

fn parsuj_har(prog: &str, reszta: &[String], extra: &mut Vec<String>) -> Result<Result<Polecenie, String>, String> {
    let szablon = POMOC_HAR;
    let mut plik: Option<String> = None;
    let mut json = false;
    let mut po_kresce = false;
    for arg in reszta {
        if po_kresce {
            if plik.is_none() {
                plik = Some(arg.clone());
            } else {
                extra.push(arg.clone());
            }
            continue;
        }
        if arg == "--" {
            po_kresce = true;
            continue;
        }
        match krotka_pomoc(arg) {
            Pomoc::Pokaz => return Ok(Err(podstaw_prog(szablon, prog))),
            Pomoc::Jawny(w) => return Err(blad_jawny(szablon, prog, Some("har"), "-h/--help", w)),
            Pomoc::Nie => {}
        }
        if arg.starts_with("--") {
            match dluga_opcja(arg, &["--help", "--json"]) {
                Dluga::Ambig(pasujace) => {
                    return Err(blad_ambig(szablon, prog, "har", arg, &pasujace));
                }
                Dluga::Nieznana => {
                    extra.push(arg.clone());
                    continue;
                }
                Dluga::Opcja("--help", wartosc) => {
                    if let Some(w) = wartosc {
                        return Err(blad_jawny(szablon, prog, Some("har"), "-h/--help", w));
                    }
                    return Ok(Err(podstaw_prog(szablon, prog)));
                }
                Dluga::Opcja("--json", wartosc) => {
                    if let Some(w) = wartosc {
                        return Err(blad_jawny(szablon, prog, Some("har"), "--json", w));
                    }
                    json = true;
                }
                Dluga::Opcja(_, _) => unreachable!(),
            }
            continue;
        }
        if wyglada_na_opcje(arg) {
            extra.push(arg.clone());
            continue;
        }
        if plik.is_none() {
            plik = Some(arg.clone());
        } else {
            extra.push(arg.clone());
        }
    }
    if plik.is_none() {
        return Err(blad_argumentu(
            szablon,
            prog,
            Some("har"),
            "the following arguments are required: plik",
        ));
    }
    if !extra.is_empty() {
        return Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            &format!("unrecognized arguments: {}", extra.join(" ")),
        ));
    }
    Ok(Ok(Polecenie::Har {
        plik: plik.unwrap_or_default(),
        json,
    }))
}

fn parsuj_roznice(prog: &str, reszta: &[String], extra: &mut Vec<String>) -> Result<Result<Polecenie, String>, String> {
    let szablon = POMOC_ROZNICE;
    let mut a: Option<String> = None;
    let mut b: Option<String> = None;
    let mut json = false;
    let mut po_kresce = false;
    for arg in reszta {
        if po_kresce {
            if a.is_none() {
                a = Some(arg.clone());
            } else if b.is_none() {
                b = Some(arg.clone());
            } else {
                extra.push(arg.clone());
            }
            continue;
        }
        if arg == "--" {
            po_kresce = true;
            continue;
        }
        match krotka_pomoc(arg) {
            Pomoc::Pokaz => return Ok(Err(podstaw_prog(szablon, prog))),
            Pomoc::Jawny(w) => return Err(blad_jawny(szablon, prog, Some("roznice"), "-h/--help", w)),
            Pomoc::Nie => {}
        }
        if arg.starts_with("--") {
            match dluga_opcja(arg, &["--help", "--json"]) {
                Dluga::Ambig(pasujace) => {
                    return Err(blad_ambig(szablon, prog, "roznice", arg, &pasujace));
                }
                Dluga::Nieznana => {
                    extra.push(arg.clone());
                    continue;
                }
                Dluga::Opcja("--help", wartosc) => {
                    if let Some(w) = wartosc {
                        return Err(blad_jawny(szablon, prog, Some("roznice"), "-h/--help", w));
                    }
                    return Ok(Err(podstaw_prog(szablon, prog)));
                }
                Dluga::Opcja("--json", wartosc) => {
                    if let Some(w) = wartosc {
                        return Err(blad_jawny(szablon, prog, Some("roznice"), "--json", w));
                    }
                    json = true;
                }
                Dluga::Opcja(_, _) => unreachable!(),
            }
            continue;
        }
        if wyglada_na_opcje(arg) {
            extra.push(arg.clone());
            continue;
        }
        if a.is_none() {
            a = Some(arg.clone());
        } else if b.is_none() {
            b = Some(arg.clone());
        } else {
            extra.push(arg.clone());
        }
    }
    let mut brak = Vec::new();
    if a.is_none() {
        brak.push("a");
    }
    if b.is_none() {
        brak.push("b");
    }
    if !brak.is_empty() {
        return Err(blad_argumentu(
            szablon,
            prog,
            Some("roznice"),
            &format!("the following arguments are required: {}", brak.join(", ")),
        ));
    }
    if !extra.is_empty() {
        return Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            &format!("unrecognized arguments: {}", extra.join(" ")),
        ));
    }
    Ok(Ok(Polecenie::Roznice {
        a: a.unwrap_or_default(),
        b: b.unwrap_or_default(),
        json,
    }))
}

fn parsuj_schemat(prog: &str, reszta: &[String], extra: &mut Vec<String>) -> Result<Result<Polecenie, String>, String> {
    let szablon = POMOC_SCHEMAT;
    let mut zrodla: Vec<String> = Vec::new();
    let mut zadanie: Option<String> = None;
    let mut json = false;
    let mut przerwane = false;
    let mut pomijaj = false;
    let mut po_kresce = false;
    for (i, arg) in reszta.iter().enumerate() {
        if pomijaj {
            pomijaj = false;
            continue;
        }
        if po_kresce {
            if przerwane {
                extra.push(arg.clone());
            } else {
                zrodla.push(arg.clone());
            }
            continue;
        }
        if arg == "--" {
            if przerwane {
                extra.push(arg.clone());
            }
            po_kresce = true;
            continue;
        }
        match krotka_pomoc(arg) {
            Pomoc::Pokaz => return Ok(Err(podstaw_prog(szablon, prog))),
            Pomoc::Jawny(w) => return Err(blad_jawny(szablon, prog, Some("schemat"), "-h/--help", w)),
            Pomoc::Nie => {}
        }
        if arg.starts_with("--") {
            match dluga_opcja(arg, &["--help", "--zadanie", "--json"]) {
                Dluga::Ambig(pasujace) => {
                    return Err(blad_ambig(szablon, prog, "schemat", arg, &pasujace));
                }
                Dluga::Nieznana => {
                    extra.push(arg.clone());
                    if !zrodla.is_empty() {
                        przerwane = true;
                    }
                    continue;
                }
                Dluga::Opcja("--help", wartosc) => {
                    if let Some(w) = wartosc {
                        return Err(blad_jawny(szablon, prog, Some("schemat"), "-h/--help", w));
                    }
                    return Ok(Err(podstaw_prog(szablon, prog)));
                }
                Dluga::Opcja("--json", wartosc) => {
                    if let Some(w) = wartosc {
                        return Err(blad_jawny(szablon, prog, Some("schemat"), "--json", w));
                    }
                    json = true;
                    if !zrodla.is_empty() {
                        przerwane = true;
                    }
                }
                Dluga::Opcja("--zadanie", wartosc) => {
                    if !zrodla.is_empty() {
                        przerwane = true;
                    }
                    let (w, zjedz) = wez_wartosc(reszta, i, wartosc.map(str::to_owned), || {
                        brak_wartosci(prog, szablon, "schemat", "--zadanie")
                    })?;
                    pomijaj = zjedz;
                    zadanie = Some(w);
                }
                Dluga::Opcja(_, _) => unreachable!(),
            }
            continue;
        }
        if wyglada_na_opcje(arg) {
            extra.push(arg.clone());
            if !zrodla.is_empty() {
                przerwane = true;
            }
            continue;
        }
        if przerwane {
            extra.push(arg.clone());
        } else {
            zrodla.push(arg.clone());
        }
    }
    if zrodla.is_empty() {
        return Err(blad_argumentu(
            szablon,
            prog,
            Some("schemat"),
            "the following arguments are required: zrodla",
        ));
    }
    if !extra.is_empty() {
        return Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            &format!("unrecognized arguments: {}", extra.join(" ")),
        ));
    }
    Ok(Ok(Polecenie::Schemat { zrodla, zadanie, json }))
}

fn parsuj_argv(argv: &[String], prog: &str) -> Result<Result<Polecenie, String>, String> {
    let mut extra: Vec<String> = Vec::new();
    let mut iterator = argv.iter().peekable();
    let mut po_kresce = false;
    let mut komenda: Option<String> = None;
    for arg in iterator.by_ref() {
        if !po_kresce && arg == "--" {
            po_kresce = true;
            continue;
        }
        if !po_kresce && arg.starts_with("--") {
            match dluga_opcja(arg, &["--help"]) {
                Dluga::Ambig(pasujace) => {
                    return Err(blad_argumentu(
                        POMOC_TOP,
                        prog,
                        None,
                        &format!("ambiguous option: {arg} could match {}", pasujace.join(", ")),
                    ));
                }
                Dluga::Nieznana => {
                    extra.push(arg.clone());
                    continue;
                }
                Dluga::Opcja("--help", wartosc) => {
                    if let Some(w) = wartosc {
                        return Err(blad_jawny(POMOC_TOP, prog, None, "-h/--help", w));
                    }
                    return Ok(Err(podstaw_prog(POMOC_TOP, prog)));
                }
                Dluga::Opcja(_, _) => unreachable!(),
            }
        }
        if !po_kresce {
            match krotka_pomoc(arg) {
                Pomoc::Pokaz => return Ok(Err(podstaw_prog(POMOC_TOP, prog))),
                Pomoc::Jawny(w) => return Err(blad_jawny(POMOC_TOP, prog, None, "-h/--help", w)),
                Pomoc::Nie => {}
            }
        }
        if !po_kresce && wyglada_na_opcje(arg) {
            extra.push(arg.clone());
            continue;
        }
        komenda = Some(arg.clone());
        break;
    }
    let Some(cmd) = komenda else {
        return Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            "the following arguments are required: cmd",
        ));
    };
    let reszta: Vec<String> = iterator.cloned().collect();
    match cmd.as_str() {
        "nagraj" => parsuj_nagraj(prog, &reszta, &mut extra),
        "har" => parsuj_har(prog, &reszta, &mut extra),
        "roznice" => parsuj_roznice(prog, &reszta, &mut extra),
        "schemat" => parsuj_schemat(prog, &reszta, &mut extra),
        _ => Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            &format!(
                "argument cmd: invalid choice: {} (choose from 'nagraj', 'har', 'roznice', 'schemat')",
                system::repr_napisu(&cmd)
            ),
        )),
    }
}

/// Polecenie CLI: parser, komenda i kody wyjścia jak w Pythonie.
pub fn main_cli(
    argv: &[String],
    prog: &str,
    lowca: &dyn Lowca,
    strona: &dyn Strona,
    wyjscie: &dyn Wyjscie,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, BladZrodla> {
    let polecenie = match parsuj_argv(argv, prog) {
        Ok(Ok(p)) => p,
        Ok(Err(tekst)) => return Ok(WynikMain::Pomoc(tekst)),
        Err(tekst) => return Ok(WynikMain::BladArgumentow(tekst)),
    };
    let (cmd, wynik, json) = match polecenie {
        Polecenie::Nagraj {
            url,
            wyjscie: plik,
            czekaj,
            przewin,
        } => {
            let srodowisko = Nagrywanie {
                lowca,
                strona,
                wypisz: wyjscie,
            };
            let kod = nagraj(&url, &plik, czekaj, przewin, &srodowisko, przerwanie)?;
            return Ok(WynikMain::Kod(kod));
        }
        Polecenie::Har { plik, json } => {
            let wynik = analiza_har(Path::new(&plik), &plik, strona)?;
            ("har", wynik, json)
        }
        Polecenie::Roznice { a, b, json } => {
            let wynik = roznice(Path::new(&a), Path::new(&b), strona)?;
            ("roznice", wynik, json)
        }
        Polecenie::Schemat { zrodla, zadanie, json } => {
            let sciezki: Vec<PathBuf> = zrodla.iter().map(|z| system::pathlib(OsStr::new(z))).collect();
            let wynik = schemat_zrodel(&sciezki, zadanie.as_deref(), lowca, strona)?;
            ("schemat", wynik, json)
        }
    };
    if json {
        let publiczny = bez_prywatnych(&wynik);
        let tekst = dumps(&publiczny, false, false, Some(1));
        wyjscie.linia(false, &tekst)?;
    } else {
        match cmd {
            "har" => drukuj_har(&wynik, wyjscie)?,
            "roznice" => drukuj_roznice(&wynik, wyjscie)?,
            "schemat" => drukuj_schemat(&wynik, wyjscie)?,
            _ => {}
        }
    }
    if cmd == "har" && !tablica(indeks(&wynik, "odmowy")?)?.is_empty() {
        return Ok(WynikMain::Kod(3));
    }
    if cmd == "schemat" {
        let prawda = match wynik.get("zadania") {
            Some(v) => prawdziwa(v),
            None => true,
        };
        if !prawda {
            return Ok(WynikMain::Kod(1));
        }
    }
    Ok(WynikMain::Kod(0))
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::cell::RefCell;

    struct Brak;

    impl Lowca for Brak {
        fn ua(&self) -> Result<String, BladZrodla> {
            Ok("Mozilla/5.0 (compatible; jarvo-lowca/1.0; +https://jarvo.pl)".to_owned())
        }

        fn zamien_email(&self, tekst: &str) -> Result<String, BladZrodla> {
            Ok(tekst.replace("biuro@a.pl", "<e-mail>"))
        }
    }

    impl Strona for Brak {
        fn ladunki(&self, _html: &str) -> Result<Vec<(String, Value)>, BladZrodla> {
            Ok(Vec::new())
        }

        fn robots_pozwala(&self, _url: &str, _ua: &str) -> Result<bool, BladZrodla> {
            Ok(true)
        }

        fn har_cjs(&self) -> Result<PathBuf, BladZrodla> {
            Ok(PathBuf::from("har.cjs"))
        }
    }

    struct Bufor(RefCell<Vec<(bool, String)>>);

    impl Bufor {
        fn nowy() -> Self {
            Self(RefCell::new(Vec::new()))
        }
    }

    impl Wyjscie for Bufor {
        fn linia(&self, blad: bool, tekst: &str) -> Result<(), BladZrodla> {
            self.0.borrow_mut().push((blad, tekst.to_owned()));
            Ok(())
        }

        fn strumien(&self, blad: bool, tekst: &str) -> Result<(), BladZrodla> {
            self.linia(blad, tekst)
        }
    }

    #[test]
    fn base64_i_json_opcjonalny() {
        assert_eq!(
            base64_dekoduj("aGVsbG8=").map(|b| String::from_utf8_lossy(&b).into_owned()),
            Some("hello".to_owned())
        );
        assert_eq!(base64_dekoduj("aGVsbG8="), base64_dekoduj("aGVsbG8==="));
        assert!(base64_dekoduj("aGVsbG8").is_none());
        assert!(base64_dekoduj("YQ=").is_none());
        assert_eq!(base64_dekoduj("!!!"), Some(Vec::new()));
        assert!(json_opcjonalny(Some("null")).is_none());
        assert!(json_opcjonalny(Some("")).is_none());
        assert!(json_opcjonalny(Some("{zle")).is_none());
        assert_eq!(json_opcjonalny(Some("0")), Some(Value::from(0)));
    }

    #[test]
    fn formularz_i_szablon_url() {
        assert_eq!(
            parse_qsl("a=1&&b=&c=&a=2"),
            vec![
                ("a".to_owned(), "1".to_owned()),
                ("b".to_owned(), String::new()),
                ("c".to_owned(), String::new()),
                ("a".to_owned(), "2".to_owned())
            ]
        );
        assert_eq!(parse_qsl("="), vec![(String::new(), String::new())]);
        assert_eq!(
            szablon("https://api.katalog.pl/v1/firma/110?x=1").unwrap(),
            "api.katalog.pl/v1/firma/{id}"
        );
        assert_eq!(
            szablon("https://api.katalog.pl/v1/firma/12345678-1234-abcd?x=1").unwrap(),
            "api.katalog.pl/v1/firma/{id}"
        );
        let req =
            serde_json::json!({"postData": {"mimeType": "application/x-www-form-urlencoded", "text": "a=1&b=x+y"}});
        assert_eq!(cialo_zadania(&req).unwrap(), serde_json::json!({"a": "1", "b": "x y"}));
        let req = serde_json::json!({"postData": {"params": [{"name": "k", "value": "v"}]}});
        assert_eq!(cialo_zadania(&req).unwrap(), serde_json::json!({"k": "v"}));
    }

    #[test]
    fn przyklad_maskuje_telefon_i_zostawia_date() {
        let lowca = Brak;
        assert_eq!(
            przyklad(&Value::String("601 222 333".to_owned()), &lowca).unwrap(),
            "<numer>"
        );
        assert_eq!(
            przyklad(&Value::String("2026-09-29T10:00:08+00:00".to_owned()), &lowca).unwrap(),
            "2026-09-29T10:00:08+00:00"
        );
        assert_eq!(
            przyklad(&Value::String("biuro@a.pl".to_owned()), &lowca).unwrap(),
            "<e-mail>"
        );
        assert_eq!(
            przyklad(&Value::String("12345678".to_owned()), &lowca).unwrap(),
            "12345678"
        );
        let dlugi = "x".repeat(50);
        assert_eq!(przyklad(&Value::String(dlugi), &lowca).unwrap(), "x".repeat(40));
    }

    #[test]
    fn schemat_scalara_listy_i_uwaga() {
        let lowca = Brak;
        let dokumenty = vec![
            serde_json::json!({"firmy": [{"id": 1, "www": null}, {"id": 3}]}),
            serde_json::json!({"firmy": [{"id": "2", "www": "https://c.pl"}], "nastepna": null}),
        ];
        let s = schemat(&dokumenty, &lowca).unwrap();
        assert_eq!(s["dokumentow"].as_i64(), Some(2));
        assert!(s["uwaga"].as_str().unwrap().starts_with("mało próbek (2)"));
        let pola = s["pola"].as_array().unwrap();
        let id = pola
            .iter()
            .find(|p| p["sciezka"].as_str() == Some("$.firmy[].id"))
            .unwrap();
        assert_eq!(id["niespojne"].as_bool(), Some(true));
        assert_eq!(id["typy"], serde_json::json!({"liczba": 2, "tekst": 1}));
        let www = pola
            .iter()
            .find(|p| p["sciezka"].as_str() == Some("$.firmy[].www"))
            .unwrap();
        assert_eq!(www["opcjonalne"].as_bool(), Some(true));
        assert_eq!(www["null_proc"].as_i64(), Some(50));
    }

    #[test]
    fn wczytaj_har_bledy_klucza_i_json() {
        let t = jarvo_fundament::testowe::Katalog::nowy();
        let zly = t.sciezka().join("zly.har");
        fs::write(&zly, "{\"log\": {}}").unwrap();
        let blad = wczytaj_har(&zly).unwrap_err();
        assert!(matches!(
            blad,
            BladZrodla::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ..
            })
        ));
        fs::write(&zly, "{zle").unwrap();
        let blad = wczytaj_har(&zly).unwrap_err();
        assert!(matches!(blad, BladZrodla::Rdzen(Blad::Json { .. })));
    }

    #[test]
    fn nagraj_przerwanie_i_robots() {
        let lowca = Brak;
        let strona = Brak;
        let buf = Bufor::nowy();
        let mut licznik = 0;
        let srodowisko = Nagrywanie {
            lowca: &lowca,
            strona: &strona,
            wypisz: &buf,
        };
        let wynik = nagraj("https://x.pl", "a.har", 3.0, false, &srodowisko, &mut || {
            licznik += 1;
            Err(io::Error::new(io::ErrorKind::Interrupted, "ctrl+c"))
        });
        assert!(matches!(wynik, Err(BladZrodla::Przerwanie(_))));
        assert_eq!(licznik, 1);
        assert!(buf.0.borrow().is_empty());
    }

    #[test]
    fn cli_help_i_blad_argumentu() {
        let lowca = Brak;
        let strona = Brak;
        let buf = Bufor::nowy();
        let pomoc = main_cli(
            &["--help".to_owned()],
            "jarvo skrypt zrodlo",
            &lowca,
            &strona,
            &buf,
            &mut || Ok(()),
        )
        .unwrap();
        match pomoc {
            WynikMain::Pomoc(tekst) => {
                assert!(tekst.starts_with("usage: jarvo skrypt zrodlo [-h] {nagraj,har,roznice,schemat} ...\n"));
                assert!(tekst.ends_with("  -h, --help            show this help message and exit\n"));
            }
            inne => panic!("oczekiwano pomocy, było {inne:?}"),
        }
        let blad = main_cli(
            &["nagraj".to_owned()],
            "jarvo skrypt zrodlo",
            &lowca,
            &strona,
            &buf,
            &mut || Ok(()),
        )
        .unwrap();
        match blad {
            WynikMain::BladArgumentow(tekst) => {
                assert!(tekst.contains(
                    "jarvo skrypt zrodlo nagraj: error: the following arguments are required: url, -o/--wyjscie"
                ));
            }
            inne => panic!("oczekiwano błędu argumentów, było {inne:?}"),
        }
    }

    #[test]
    fn cli_skroty_i_bledy_argparse() {
        let arg = |lista: &[&str]| lista.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        let polecenie = parsuj_argv(
            &arg(&["nagraj", "--wyj", "x", "--cz", "1.5", "--prz", "url"]),
            "jarvo skrypt zrodlo",
        )
        .unwrap()
        .unwrap();
        match polecenie {
            Polecenie::Nagraj {
                url,
                wyjscie,
                czekaj,
                przewin,
            } => {
                assert_eq!(url, "url");
                assert_eq!(wyjscie, "x");
                assert_eq!(czekaj, 1.5);
                assert!(przewin);
            }
            _ => panic!("oczekiwano nagraj"),
        }
        let har = parsuj_argv(&arg(&["har", "--js", "a"]), "jarvo skrypt zrodlo")
            .unwrap()
            .unwrap();
        assert!(matches!(har, Polecenie::Har { ref plik, json } if plik.as_str() == "a" && json));
        let blad = parsuj_argv(&arg(&["schemat", "a", "--json", "b"]), "jarvo skrypt zrodlo").unwrap_err();
        assert!(blad.contains("jarvo skrypt zrodlo: error: unrecognized arguments: b"));
        let blad = parsuj_argv(&arg(&["har", "-x", "a"]), "jarvo skrypt zrodlo").unwrap_err();
        assert!(blad.contains("jarvo skrypt zrodlo: error: unrecognized arguments: -x"));
        let blad = parsuj_argv(&arg(&["nagraj", "--wyj"]), "jarvo skrypt zrodlo").unwrap_err();
        assert!(blad.contains("jarvo skrypt zrodlo nagraj: error: argument -o/--wyjscie: expected one argument"));
        let blad = parsuj_argv(&arg(&["har", "--js=x", "a"]), "jarvo skrypt zrodlo").unwrap_err();
        assert!(blad.contains("jarvo skrypt zrodlo har: error: argument --json: ignored explicit argument 'x'"));
        let blad = parsuj_argv(&arg(&["har", "-hx", "a"]), "jarvo skrypt zrodlo").unwrap_err();
        assert!(blad.contains("jarvo skrypt zrodlo har: error: argument -h/--help: ignored explicit argument 'x'"));
        let blad = parsuj_argv(&arg(&["-hx"]), "jarvo skrypt zrodlo").unwrap_err();
        assert!(blad.contains("jarvo skrypt zrodlo: error: argument -h/--help: ignored explicit argument 'x'"));
        let blad = parsuj_argv(&arg(&["--foo", "har", "a"]), "jarvo skrypt zrodlo").unwrap_err();
        assert!(blad.contains("jarvo skrypt zrodlo: error: unrecognized arguments: --foo"));
    }

    #[cfg(unix)]
    #[test]
    fn uruchom_strumien_przekazuje_wyjscie_i_kod() {
        let buf = Bufor::nowy();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "printf 'a\\nb\\n'; printf 'blad\\n' >&2; exit 7"]);
        let kod = uruchom_strumien(&mut cmd, &buf, &mut || Ok(())).unwrap();
        assert_eq!(kod, 7);
        let wpisy = buf.0.borrow();
        let wyjscie: String = wpisy
            .iter()
            .filter(|(blad, _)| !*blad)
            .map(|(_, tekst)| tekst.as_str())
            .collect();
        let bledy: String = wpisy
            .iter()
            .filter(|(blad, _)| *blad)
            .map(|(_, tekst)| tekst.as_str())
            .collect();
        assert_eq!(wyjscie, "a\nb\n");
        assert_eq!(bledy, "blad\n");
    }

    #[cfg(unix)]
    #[test]
    fn uruchom_strumien_przerwanie_zabija_proces() {
        let buf = Bufor::nowy();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 5"]);
        let mut wywolania = 0;
        let wynik = uruchom_strumien(&mut cmd, &buf, &mut || {
            wywolania += 1;
            if wywolania == 1 {
                Ok(())
            } else {
                Err(io::Error::new(io::ErrorKind::Interrupted, "ctrl+c"))
            }
        });
        assert!(matches!(wynik, Err(BladZrodla::Przerwanie(_))));
        assert!(wywolania >= 2);
    }
}
