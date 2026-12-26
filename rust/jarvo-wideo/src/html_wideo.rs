//! `jarvo skrypt html_wideo`: animacja HTML albo Lottie → klatki, arkusz do oceny, wideo i pomiar (bez Pythona i PyO3).
//!
//! Przeglądarka idzie przez `crate::przegladarka` (stały proces Node + Playwright, Chrome headless z
//! `narzedzia::wymagaj_przegladarki`), lokalny serwer HTTP stoi w tym procesie (`TcpListener` 127.0.0.1),
//! pomiar przez `crate::pomiar` (wsadowe dekodowanie JPEG), kodowanie przez `crate::wideo_lib`/`edytor`.

use crate::zywy_schemat::zapisz_tekst_py;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::blad::Rodzaj;
use jarvo_fundament::json as fjson;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor;
use crate::krytyka::{self, KatalogTymczasowyGuard, RgbImage, TekstRys};
use crate::narzedzia as nz;
use crate::pomiar as pm;
use crate::projekt;
use crate::przegladarka::{OpcjeStrony, OpcjeZrzutu, Przegladarka};
use crate::wideo_lib as wl;

const BANG_SEEK: &str = r#"async (t) => {
  const O = window.OPENER;
  if (O.seekFrame) { await O.seekFrame(t); O.seek(t); return; }
  O.seek(t);
  await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
  O.seek(t);
}"#;
const MG_SEEK: &str = r#"async (t) => {
  for (const a of document.getAnimations()) { try { a.pause(); a.currentTime = t * 1000; } catch (e) {} }
  if (typeof window.renderAt === 'function') await window.renderAt(t);
}"#;
const RAF2: &str = "() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))";
pub(crate) const FONTS: &str = "() => (document.fonts ? document.fonts.ready.then(() => true) : true)";
const LOTTIE_ASSET_EXT: [&str; 11] = [
    ".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".ttf", ".otf", ".ttc", ".woff", ".woff2",
];
pub(crate) const TIMEOUT_MS: i64 = 60_000;
const KROK_GOTOWOSCI_MS: i64 = 500;
const PO_BLEDZIE_JS_MS: i64 = 3_000;

const LOTTIE_PAGE: &str = r#"<!doctype html>
<html><head><meta charset="utf-8">
<style>html,body{margin:0;background:__BG__}canvas{display:block}</style></head>
<body><canvas id="c"></canvas>
<script src="/ck/canvaskit.js"></script>
<script>
(async () => {
  try {
    const CK = await CanvasKitInit({ locateFile: (f) => '/ck/' + f });
    const json = await (await fetch('/scene/' + encodeURIComponent(__NAME__))).text();
    const assets = {};
    for (const a of __ASSETS__) assets[a] = await (await fetch('/scene/' + encodeURIComponent(a))).arrayBuffer();
    const anim = CK.MakeManagedAnimation(json, assets);
    if (!anim) throw new Error('Skottie nie wczytał animacji (zły JSON albo nieobsługiwana funkcja)');
    const size = anim.size();
    const el = document.getElementById('c');
    el.width = Math.round(size[0] * __SCALE__);
    el.height = Math.round(size[1] * __SCALE__);
    const surface = CK.MakeSWCanvasSurface(el);
    const cv = surface.getCanvas();
    const rect = CK.LTRBRect(0, 0, el.width, el.height);
    window.__lottie = { fps: anim.fps(), frames: Math.round(anim.duration() * anim.fps()), w: el.width, h: el.height };
    window.__seek = (f) => { cv.clear(CK.TRANSPARENT); anim.seekFrame(f); anim.render(cv, rect); surface.flush(); };
    window.__seek(0);
    window.__ready = true;
  } catch (e) { window.__error = String((e && e.stack) || e); }
})();
</script></body></html>
"#;

struct Preset {
    param: Option<&'static str>,
    jednostka: Option<&'static str>,
    gotowe: Option<&'static str>,
    seek: Option<&'static str>,
    selektor: Option<&'static str>,
    query: &'static [(&'static str, &'static str)],
    rozmiar_js: Option<&'static str>,
    serwer: bool,
    aliasy: Option<&'static str>,
    blad_startu: Option<&'static str>,
}

fn preset(nazwa: &str) -> Option<Preset> {
    let p = match nazwa {
        "jarvo" => Preset {
            param: None,
            jednostka: None,
            gotowe: Some("window.__ready === true"),
            seek: Some("async (t) => { const r = window.__seek(t); if (r instanceof Promise) await r; }"),
            selektor: None,
            query: &[("render", "1")],
            rozmiar_js: Some("[window.__W || 1920, window.__H || 1080]"),
            serwer: true,
            aliasy: None,
            blad_startu: None,
        },
        "iart" => Preset {
            param: Some("t"),
            jednostka: Some("s"),
            gotowe: Some("window.__ready === true"),
            seek: None,
            selektor: None,
            query: &[],
            rozmiar_js: None,
            serwer: false,
            aliasy: None,
            blad_startu: None,
        },
        "pixel2motion" => Preset {
            param: Some("t"),
            jednostka: Some("ms"),
            gotowe: Some("window.__p2mReady === true"),
            seek: None,
            selektor: Some("#logo-root"),
            query: &[],
            rozmiar_js: None,
            serwer: false,
            aliasy: None,
            blad_startu: None,
        },
        "bang" => Preset {
            param: None,
            jednostka: None,
            gotowe: Some(
                "window.OPENER && window.OPENER.ready && (!window.OPENER.clipsReady || window.OPENER.clipsReady())",
            ),
            seek: Some(BANG_SEEK),
            selektor: None,
            query: &[("clean", "1")],
            rozmiar_js: Some("[window.OPENER.W || 1920, window.OPENER.H || 1080]"),
            serwer: false,
            aliasy: None,
            blad_startu: None,
        },
        "mg" => Preset {
            param: None,
            jednostka: None,
            gotowe: Some("window.__ready === true"),
            seek: Some(MG_SEEK),
            selektor: None,
            query: &[],
            rozmiar_js: Some("[(window.DEMO || {}).width || 1920, (window.DEMO || {}).height || 1080]"),
            serwer: true,
            aliasy: Some("mg"),
            blad_startu: None,
        },
        "huashu" => Preset {
            param: None,
            jednostka: None,
            gotowe: Some("window.__ready === true"),
            seek: Some("async (t) => { if (window.prepare) await window.prepare(t); window.renderFrame(t); }"),
            selektor: None,
            query: &[("render", "1")],
            rozmiar_js: Some("window.__size || [1920, 1080]"),
            serwer: true,
            aliasy: None,
            blad_startu: Some("window.__bootFailed"),
        },
        "livepanel" => Preset {
            param: None,
            jednostka: None,
            gotowe: Some("window.__ready === true"),
            seek: Some("(t) => { window.seek(t); }"),
            selektor: None,
            query: &[("manual", "1")],
            rozmiar_js: Some(
                "[parseInt(document.getElementById('stage').style.width) || 1200, \
parseInt(document.getElementById('stage').style.height) || 1500]",
            ),
            serwer: false,
            aliasy: None,
            blad_startu: None,
        },
        _ => return None,
    };
    Some(p)
}

fn nazwy_presetow() -> [&'static str; 7] {
    ["jarvo", "iart", "pixel2motion", "bang", "mg", "huashu", "livepanel"]
}

#[derive(Clone, Debug)]
pub(crate) struct Opcje {
    pub param: String,
    pub jednostka: String,
    pub gotowe: Option<String>,
    pub seek: Option<String>,
    pub selektor: Option<String>,
    pub query: Map<String, Value>,
    pub rozmiar_js: Option<String>,
    pub serwer: bool,
    pub aliasy: Option<String>,
    pub blad_startu: Option<String>,
    pub zrzut_lekki: bool,
}

impl Default for Opcje {
    fn default() -> Self {
        Opcje {
            param: "t".to_owned(),
            jednostka: "s".to_owned(),
            gotowe: None,
            seek: None,
            selektor: None,
            query: Map::new(),
            rozmiar_js: None,
            serwer: false,
            aliasy: None,
            blad_startu: None,
            zrzut_lekki: false,
        }
    }
}

struct Flagi {
    param: Option<String>,
    jednostka: Option<String>,
    gotowe: Option<String>,
    seek: Option<String>,
    selektor: Option<String>,
    query: Option<Map<String, Value>>,
    serwer: Option<bool>,
}

fn resolve_opts(preset_nazwa: Option<&str>, flagi: Flagi) -> Result<Opcje, BladSkryptu> {
    if let Some(p) = preset_nazwa
        && preset(p).is_none()
    {
        return Err(BladSkryptu::SystemExit(format!(
            "nieznany preset {} ({})",
            system::repr_napisu(p),
            nazwy_presetow().join(" | ")
        )));
    }
    let mut o = Opcje::default();
    if let Some(p) = preset_nazwa.and_then(preset) {
        if let Some(v) = p.param {
            o.param = v.to_owned();
        }
        if let Some(v) = p.jednostka {
            o.jednostka = v.to_owned();
        }
        if let Some(v) = p.gotowe {
            o.gotowe = Some(v.to_owned());
        }
        if let Some(v) = p.seek {
            o.seek = Some(v.to_owned());
        }
        if let Some(v) = p.selektor {
            o.selektor = Some(v.to_owned());
        }
        for (k, v) in p.query {
            o.query.insert((*k).to_owned(), Value::String((*v).to_owned()));
        }
        if let Some(v) = p.rozmiar_js {
            o.rozmiar_js = Some(v.to_owned());
        }
        o.serwer = p.serwer;
        o.aliasy = p.aliasy.map(str::to_owned);
        o.blad_startu = p.blad_startu.map(str::to_owned);
    }
    if let Some(v) = flagi.param {
        o.param = v;
    }
    if let Some(v) = flagi.jednostka {
        o.jednostka = v;
    }
    if let Some(v) = flagi.gotowe {
        o.gotowe = Some(v);
    }
    if let Some(v) = flagi.seek {
        o.seek = Some(v);
    }
    if let Some(v) = flagi.selektor {
        o.selektor = Some(v);
    }
    if let Some(q) = flagi.query {
        for (k, v) in q {
            o.query.insert(k, v);
        }
    }
    if flagi.serwer == Some(true) {
        o.serwer = true;
    }
    Ok(o)
}

// ---------------------------------------------------------------- ścieżki i pomocnicze

pub(crate) fn katalog_skryptow() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(repo).join("profiles").join("jarvo-wideo").join("scripts");
        if p.is_dir() {
            return edytor::resolve_sciezki(&p);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            let p = korzen.join("profiles").join("jarvo-wideo").join("scripts");
            if p.is_dir() {
                return edytor::resolve_sciezki(&p);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            let p = korzen.join("profiles").join("jarvo-wideo").join("scripts");
            if p.is_dir() {
                return edytor::resolve_sciezki(&p);
            }
        }
    }
    edytor::resolve_sciezki(Path::new("profiles/jarvo-wideo/scripts"))
}

pub(crate) fn katalog_repo() -> PathBuf {
    let h = katalog_skryptow();
    h.ancestors().nth(3).map(Path::to_path_buf).unwrap_or(h)
}

pub(crate) fn katalog_krojow() -> Option<PathBuf> {
    let h = katalog_skryptow();
    let repo = katalog_repo();
    [h.join("kroje"), repo.join("hq").join("web").join("fonts").join("kroje")]
        .into_iter()
        .find(|p| p.join("kroje.css").exists())
}

fn skroc_znaki(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn dedup_keep_order(items: &[String]) -> Vec<String> {
    let mut widziane = HashSet::new();
    let mut out = Vec::new();
    for x in items {
        if widziane.insert(x.clone()) {
            out.push(x.clone());
        }
    }
    out
}

fn pole_v<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, BladSkryptu> {
    v.get(klucz)
        .ok_or_else(|| traceback("KeyError", system::repr_napisu(klucz)))
}

fn liczba_pole(v: &Value, klucz: &str) -> Result<f64, BladSkryptu> {
    let x = pole_v(v, klucz)?;
    x.as_f64().ok_or_else(|| {
        traceback(
            "TypeError",
            format!("'{}' object is not a number", fjson::typ_pythona(x)),
        )
    })
}

fn f64_value(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn wartosc_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        _ => fjson::tekst_pythona(v),
    }
}

fn int_py(v: &Value) -> Result<i64, BladSkryptu> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().map(|x| x.min(i64::MAX as u64) as i64))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .ok_or_else(|| traceback("TypeError", "int() argument must be a string or a real number")),
        Value::String(s) => fjson::parsuj::<i64>(s).ok_or_else(|| {
            traceback(
                "ValueError",
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            )
        }),
        inne => Err(traceback(
            "TypeError",
            format!(
                "int() argument must be a string or a real number, not '{}'",
                fjson::typ_pythona(inne)
            ),
        )),
    }
}

fn czytaj_tekst_py(p: &Path) -> Result<String, BladSkryptu> {
    przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)
}

pub(crate) fn zapisz_tekst_public(p: &Path, tekst: &str) -> Result<(), BladSkryptu> {
    zapisz_tekst_py(p, tekst)
}

pub(crate) fn zapisz_json_public(p: &Path, data: &Value, indent: Option<usize>) -> Result<(), BladSkryptu> {
    zapisz_tekst_py(p, &fjson::dumps(data, false, false, indent))
}

fn utworz_katalogi(p: &Path) -> Result<(), BladSkryptu> {
    if let Some(parent) = p.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| BladSkryptu::from(Blad::systemu(e, parent)))?;
    }
    Ok(())
}

fn rodzic_albo_kropka(p: &Path) -> PathBuf {
    match p.parent() {
        Some(r) if !r.as_os_str().is_empty() => r.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

fn blad_strony(tekst: impl Into<String>) -> BladSkryptu {
    traceback("playwright._impl._errors.Error", tekst)
}

fn ff_err(e: Blad) -> BladSkryptu {
    match e {
        Blad::Komunikat {
            rodzaj: Rodzaj::Runtime,
            tekst,
        } => traceback("wideo_lib.FFError", tekst),
        inne => BladSkryptu::from(inne),
    }
}

pub(crate) fn ensure_playwright() -> Result<(), BladSkryptu> {
    projekt::ensure_playwright_komunikat("brak Playwrighta").map(|_| ())
}

// ---------------------------------------------------------------- czyste funkcje

fn parse_times(text: &str) -> Result<Vec<f64>, BladSkryptu> {
    let mut out = Vec::new();
    for x in text.replace(';', ",").split(',') {
        if x.trim().is_empty() {
            continue;
        }
        let v = fjson::parsuj::<f64>(x.trim()).ok_or_else(|| {
            traceback(
                "ValueError",
                format!("could not convert string to float: {}", system::repr_napisu(x)),
            )
        })?;
        out.push(v);
    }
    Ok(out)
}

fn parse_size(text: &str) -> Result<(i64, i64), BladSkryptu> {
    let low = text.to_lowercase();
    let (w, h) = match low.split_once('x') {
        Some((a, b)) => (a, b),
        None => (low.as_str(), ""),
    };
    let parse = |s: &str| -> Result<i64, BladSkryptu> {
        fjson::parsuj::<i64>(s.trim()).ok_or_else(|| {
            traceback(
                "ValueError",
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            )
        })
    };
    Ok((parse(w)?, parse(h)?))
}

fn is_hex(c: u8) -> bool {
    c.is_ascii_hexdigit()
}

fn hex_val(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => 0,
    }
}

/// `urllib.parse.unquote(s)` (UTF-8, błędy → znak zastępczy).
pub(crate) fn unquote_py(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() && is_hex(bytes[i + 1]) && is_hex(bytes[i + 2]) {
            out.push((hex_val(bytes[i + 1]) << 4) | hex_val(bytes[i + 2]));
            i += 3;
        } else {
            let ch = s[i..].chars().next().unwrap_or('\u{fffd}');
            let mut buf = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            i += ch.len_utf8();
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn unquote_plus_py(s: &str) -> String {
    unquote_py(&s.replace('+', " "))
}

fn is_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~')
}

/// `urllib.parse.quote(s, safe)` (UTF-8, wielkie cyfry szesnastkowe).
pub(crate) fn quote_py(s: &str, safe: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let safe_bytes: Vec<u8> = safe.bytes().collect();
    for &b in s.as_bytes() {
        if is_unreserved(b) || safe_bytes.contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn quote_plus_py(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if is_unreserved(b) {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn parse_qsl_py(qs: &str, keep_blank: bool) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for pair in qs.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (name, value) = match pair.find('=') {
            Some(i) => (&pair[..i], &pair[i + 1..]),
            None => (pair, ""),
        };
        if value.is_empty() && !keep_blank {
            continue;
        }
        out.push((unquote_plus_py(name), unquote_plus_py(value)));
    }
    out
}

/// `urllib.parse.urlsplit` → (scheme, netloc, path, query, fragment).
pub(crate) fn urlsplit_py(url: &str) -> (String, String, String, String, String) {
    let mut s = url;
    let fragment = match s.find('#') {
        Some(i) => {
            let f = s[i + 1..].to_owned();
            s = &s[..i];
            f
        }
        None => String::new(),
    };
    let query = match s.find('?') {
        Some(i) => {
            let q = s[i + 1..].to_owned();
            s = &s[..i];
            q
        }
        None => String::new(),
    };
    let mut scheme = String::new();
    if let Some(i) = s.find(':') {
        let kandydat = &s[..i];
        let poprawny = !kandydat.is_empty()
            && kandydat.as_bytes()[0].is_ascii_alphabetic()
            && kandydat
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'));
        if poprawny {
            scheme = kandydat.to_ascii_lowercase();
            s = &s[i + 1..];
        }
    }
    let mut netloc = String::new();
    let path;
    if let Some(reszta) = s.strip_prefix("//") {
        let (n, p) = match reszta.find('/') {
            Some(i) => (&reszta[..i], &reszta[i..]),
            None => (reszta, ""),
        };
        netloc = n.to_owned();
        path = p.to_owned();
    } else {
        path = s.to_owned();
    }
    (scheme, netloc, path, query, fragment)
}

fn uses_netloc(scheme: &str) -> bool {
    matches!(
        scheme,
        "file"
            | "http"
            | "https"
            | "ftp"
            | "ftps"
            | "ws"
            | "wss"
            | "gopher"
            | "nntp"
            | "telnet"
            | "imap"
            | "wais"
            | "ldap"
            | "prospero"
            | "rtsp"
            | "sftp"
            | "svn"
            | "svn+ssh"
            | "git"
            | "git+ssh"
            | "rsync"
            | "ssh"
            | "smb"
            | "s3"
            | "jar"
    )
}

pub(crate) fn urlunsplit_py(scheme: &str, netloc: &str, path: &str, query: &str, fragment: &str) -> String {
    let mut url = path.to_owned();
    if !netloc.is_empty() || (!scheme.is_empty() && uses_netloc(scheme) && !url.starts_with("//")) {
        if !url.is_empty() && !url.starts_with('/') {
            url.insert(0, '/');
        }
        url = format!("//{netloc}{url}");
    }
    if !scheme.is_empty() {
        url = format!("{scheme}:{url}");
    }
    if !query.is_empty() {
        url = format!("{url}?{query}");
    }
    if !fragment.is_empty() {
        url = format!("{url}#{fragment}");
    }
    url
}

fn usun_kropki_sciezki(path: &str) -> String {
    let mut wejscie = path.to_owned();
    let mut wyjscie = String::new();
    while !wejscie.is_empty() {
        if let Some(rest) = wejscie.strip_prefix("../") {
            wejscie = rest.to_owned();
        } else if let Some(rest) = wejscie.strip_prefix("./") {
            wejscie = rest.to_owned();
        } else if let Some(rest) = wejscie.strip_prefix("/./") {
            wejscie = format!("/{rest}");
        } else if wejscie == "/." {
            wejscie = "/".to_owned();
        } else if let Some(rest) = wejscie.strip_prefix("/../") {
            wejscie = format!("/{rest}");
            match wyjscie.rfind('/') {
                Some(i) => wyjscie.truncate(i),
                None => wyjscie.clear(),
            }
        } else if wejscie == "/.." {
            wejscie = "/".to_owned();
            match wyjscie.rfind('/') {
                Some(i) => wyjscie.truncate(i),
                None => wyjscie.clear(),
            }
        } else if wejscie == "." || wejscie == ".." {
            wejscie.clear();
        } else {
            let start = if wejscie.starts_with('/') { 1 } else { 0 };
            match wejscie[start..].find('/').map(|i| i + start) {
                Some(i) => {
                    wyjscie.push_str(&wejscie[..i]);
                    wejscie = wejscie[i..].to_owned();
                }
                None => {
                    wyjscie.push_str(&wejscie);
                    wejscie.clear();
                }
            }
        }
    }
    wyjscie
}

/// `urllib.parse.urljoin(base, url)` dla zwykłych adresów (ścieżki podstron, kotwice, zapytania).
pub(crate) fn urljoin_py(base: &str, url: &str) -> String {
    if url.is_empty() {
        return base.to_owned();
    }
    let (u_scheme, u_netloc, u_path, u_query, u_frag) = urlsplit_py(url);
    if !u_scheme.is_empty() {
        return urlunsplit_py(&u_scheme, &u_netloc, &u_path, &u_query, &u_frag);
    }
    let (b_scheme, b_netloc, b_path, b_query, _b_frag) = urlsplit_py(base);
    if !u_netloc.is_empty() || u_path.starts_with("//") {
        return urlunsplit_py(&b_scheme, &u_netloc, &u_path, &u_query, &u_frag);
    }
    let (new_path, new_query) = if u_path.is_empty() {
        let q = if u_query.is_empty() {
            b_query.clone()
        } else {
            u_query.clone()
        };
        (b_path.clone(), q)
    } else if u_path.starts_with('/') {
        (usun_kropki_sciezki(&u_path), u_query.clone())
    } else {
        let baza_dir = if b_path.is_empty() {
            "/".to_owned()
        } else {
            match b_path.rfind('/') {
                Some(i) => b_path[..=i].to_owned(),
                None => String::new(),
            }
        };
        (usun_kropki_sciezki(&format!("{baza_dir}{u_path}")), u_query.clone())
    };
    urlunsplit_py(&b_scheme, &b_netloc, &new_path, &new_query, &u_frag)
}

/// `Path(p).resolve().as_uri()` dla absolutnej ścieżki.
pub(crate) fn sciezka_do_uri(p: &Path) -> String {
    let s = edytor::as_posix(p);
    if cfg!(windows) {
        let b = s.as_bytes();
        if b.len() >= 2 && b[1] == b':' {
            let drive = &s[..2];
            let reszta = &s[2..];
            return format!("file:///{drive}{}", quote_py(reszta, "/"));
        }
    }
    if s.starts_with('/') {
        format!("file://{}", quote_py(&s, "/"))
    } else {
        format!("file:///{}", quote_py(&s, "/"))
    }
}

pub(crate) fn page_url(src: &str, query: &Map<String, Value>) -> Result<String, BladSkryptu> {
    let base = if src.contains("://") {
        src.to_owned()
    } else {
        let path = Path::new(src);
        if !path.exists() {
            return Err(BladSkryptu::SystemExit(format!("brak pliku: {src}")));
        }
        let resolved = edytor::resolve_sciezki(path);
        sciezka_do_uri(&resolved)
    };
    let (scheme, netloc, path, qs, frag) = urlsplit_py(&base);
    let mut q: IndexMap<String, String> = IndexMap::new();
    for (k, v) in parse_qsl_py(&qs, true) {
        q.insert(k, v);
    }
    for (k, v) in query {
        q.insert(k.clone(), wartosc_str(v));
    }
    let qs2 = q
        .iter()
        .map(|(k, v)| format!("{}={}", quote_plus_py(k), quote_plus_py(v)))
        .collect::<Vec<_>>()
        .join("&");
    Ok(urlunsplit_py(&scheme, &netloc, &path, &qs2, &frag))
}

fn time_value(t: f64, unit: &str, fps: f64) -> String {
    if unit == "ms" {
        return edytor::zaokraglij_do_int(t * 1000.0).to_string();
    }
    if unit == "klatka" {
        return edytor::zaokraglij_do_int(t * fps).to_string();
    }
    let s = format!("{t:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() { "0".to_owned() } else { s.to_owned() }
}

fn frame_times(duration: f64, fps: f64) -> Vec<f64> {
    let n = edytor::zaokraglij_do_int(duration * fps).max(1);
    (0..n).map(|i| i as f64 / fps).collect()
}

fn subframe_times(times: &[f64], fps: f64, n: i64) -> Vec<f64> {
    let n = n.max(1);
    let mut out = Vec::with_capacity(times.len() * n as usize);
    for &t in times {
        for k in 0..n {
            out.push(t + k as f64 / (fps * n as f64));
        }
    }
    out
}

fn cpu_count() -> Option<i64> {
    #[cfg(unix)]
    {
        // SAFETY: sysconf czyta stałą systemową i nie dotyka pamięci procesu.
        let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
        if n > 0 {
            return Some(n as i64);
        }
    }
    thread::available_parallelism().ok().map(|n| n.get() as i64)
}

fn ile_przegladarek(klatek: i64, zadane: Option<i64>, rdzenie: Option<i64>, wolne_gb: Option<f64>) -> i64 {
    let zadane = match zadane {
        Some(z) if z != 0 => z,
        _ => {
            let rdzenie = rdzenie.filter(|r| *r != 0).unwrap_or_else(|| cpu_count().unwrap_or(2));
            let wolne_gb = wolne_gb.unwrap_or_else(|| wl::wolna_pamiec().1);
            let a = 4i64.min((rdzenie / 2).max(1));
            let b = (wolne_gb.trunc() as i64).max(1);
            a.min(b)
        }
    };
    let k = if klatek / 24 == 0 { 1 } else { klatek / 24 };
    zadane.min(k).max(1)
}

fn odcinki(times: &[f64], names: &[String], n: i64) -> Vec<(Vec<f64>, Vec<String>)> {
    let n = n.max(1) as usize;
    let k = times.len().div_ceil(n).max(1);
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < times.len() {
        let end = (i + k).min(times.len());
        out.push((times[i..end].to_vec(), names[i..end.min(names.len())].to_vec()));
        i += k;
    }
    out
}

fn aliasy(o: &Opcje) -> Vec<(String, PathBuf)> {
    if o.aliasy.as_deref() == Some("mg") {
        vec![
            ("/node_modules/".to_owned(), nz::NODE.join("node_modules")),
            ("/assets/".to_owned(), nz::MGSTYLES.join("assets")),
            ("/demos/".to_owned(), nz::MGSTYLES.join("demos")),
        ]
    } else {
        Vec::new()
    }
}

fn encode_cmd(pattern: &str, fps: f64, out: &Path, alfa: bool) -> Result<Vec<String>, BladSkryptu> {
    let mut head = vec![
        "ffmpeg".to_owned(),
        "-y".to_owned(),
        "-framerate".to_owned(),
        edytor::py_g(fps),
        "-i".to_owned(),
        pattern.to_owned(),
    ];
    let ext = edytor::sufiks_sciezki(out).to_lowercase();
    if ext == ".mov" {
        head.extend([
            "-c:v".to_owned(),
            "prores_ks".to_owned(),
            "-profile:v".to_owned(),
            if alfa { "4444" } else { "3" }.to_owned(),
            "-pix_fmt".to_owned(),
            if alfa { "yuva444p10le" } else { "yuv422p10le" }.to_owned(),
            edytor::tekst_sciezki(out),
        ]);
        return Ok(head);
    }
    if ext == ".webm" {
        head.extend([
            "-c:v".to_owned(),
            "libvpx-vp9".to_owned(),
            "-b:v".to_owned(),
            "0".to_owned(),
            "-crf".to_owned(),
            "30".to_owned(),
            "-row-mt".to_owned(),
            "1".to_owned(),
            "-pix_fmt".to_owned(),
            if alfa { "yuva420p" } else { "yuv420p" }.to_owned(),
            edytor::tekst_sciezki(out),
        ]);
        return Ok(head);
    }
    if ext == ".gif" {
        head.extend([
            "-vf".to_owned(),
            "split[a][b];[a]palettegen=reserve_transparent=1[p];[b][p]paletteuse".to_owned(),
            edytor::tekst_sciezki(out),
        ]);
        return Ok(head);
    }
    if ext != ".mp4" {
        return Err(BladSkryptu::SystemExit(format!(
            "nieobsługiwany format wyjścia {} (.mp4 | .mov | .webm | .gif)",
            system::repr_napisu(&ext)
        )));
    }
    if alfa {
        return Err(BladSkryptu::SystemExit(
            "--alfa: MP4 (H.264) nie ma przezroczystości; użyj .mov (ProRes 4444) albo .webm".to_owned(),
        ));
    }
    let kod = wl::koder_wideo(18, "medium", true, None).map_err(BladSkryptu::from)?;
    let mut cmd = vec!["ffmpeg".to_owned(), "-y".to_owned()];
    cmd.extend(kod.wejscie.iter().cloned());
    cmd.extend([
        "-framerate".to_owned(),
        edytor::py_g(fps),
        "-i".to_owned(),
        pattern.to_owned(),
        "-vf".to_owned(),
        kod.obraz(&format!("pad=ceil(iw/2)*2:ceil(ih/2)*2,{}", wl::TV_RANGE)),
    ]);
    cmd.extend(kod.wyjscie.iter().cloned());
    cmd.extend([
        "-movflags".to_owned(),
        "+faststart".to_owned(),
        edytor::tekst_sciezki(out),
    ]);
    Ok(cmd)
}

fn lottie_check(data: &Value) -> Result<Vec<String>, BladSkryptu> {
    let zawiera = |klucz: &str| -> bool {
        match data {
            Value::Object(m) => m.contains_key(klucz),
            Value::Array(a) => a.iter().any(|x| x.as_str() == Some(klucz)),
            Value::String(s) => s.contains(klucz),
            _ => false,
        }
    };
    let mut problems = Vec::new();
    for k in ["v", "fr", "ip", "op", "w", "h", "layers"] {
        if !zawiera(k) {
            problems.push(format!("brak pola {}", system::repr_napisu(k)));
        }
    }
    if problems.is_empty() {
        let obj = data.as_object().ok_or_else(|| {
            traceback(
                "TypeError",
                format!("'{}' object is not subscriptable", fjson::typ_pythona(data)),
            )
        })?;
        if !obj.get("layers").is_some_and(fjson::prawdziwa) {
            problems.push("pusta lista layers".to_owned());
        }
        let op = fjson::float_json(obj.get("op").unwrap_or(&Value::Null)).map_err(BladSkryptu::from)?;
        let ip = fjson::float_json(obj.get("ip").unwrap_or(&Value::Null)).map_err(BladSkryptu::from)?;
        if op <= ip {
            problems.push("op ≤ ip (animacja bez klatek)".to_owned());
        }
        let fr = fjson::float_json(obj.get("fr").unwrap_or(&Value::Null)).map_err(BladSkryptu::from)?;
        if fr <= 0.0 {
            problems.push("fr ≤ 0".to_owned());
        }
    }
    Ok(problems)
}
// ---------------------------------------------------------------- przeglądarka i klatki

fn niepusty(v: &Option<String>) -> Option<&str> {
    v.as_deref().filter(|s| !s.is_empty())
}

fn settle(page: &mut Przegladarka, o: &Opcje) -> Result<(), BladSkryptu> {
    if let Some(gotowe) = niepusty(&o.gotowe) {
        czekaj_gotowe(page, gotowe, niepusty(&o.blad_startu))?;
    }
    page.evaluate(FONTS, Value::Null)?;
    page.evaluate(RAF2, Value::Null)?;
    Ok(())
}

pub(crate) fn czekaj_gotowe(
    page: &mut Przegladarka,
    warunek: &str,
    blad_startu: Option<&str>,
) -> Result<(), BladSkryptu> {
    let krokow = TIMEOUT_MS / KROK_GOTOWOSCI_MS;
    let po_bledzie = PO_BLEDZIE_JS_MS / KROK_GOTOWOSCI_MS;
    let mut blad_w: Option<i64> = None;
    for n in 1..=krokow {
        if page.wait_for_function(warunek, KROK_GOTOWOSCI_MS)? {
            return Ok(());
        }
        if let Some(bs) = blad_startu {
            let msg = page.evaluate(&format!("() => {bs}"), Value::Null)?;
            if fjson::prawdziwa(&msg) {
                let tekst = fjson::tekst_pythona(&msg);
                return Err(BladSkryptu::SystemExit(format!(
                    "strona nie wstała: {}",
                    skroc_znaki(&tekst, 400)
                )));
            }
        }
        if blad_w.is_none() && page.bledy().iter().any(|e| !e.starts_with("brak pliku ")) {
            blad_w = Some(n);
        }
        if n == krokow || blad_w.is_some_and(|bw| n - bw >= po_bledzie) {
            let powody: Vec<String> = dedup_keep_order(page.bledy())
                .iter()
                .map(|e| skroc_znaki(e, 200))
                .collect();
            let powody = if powody.is_empty() {
                "bez błędów JS i brakujących plików".to_owned()
            } else {
                powody.join("; ")
            };
            let sek = (n * KROK_GOTOWOSCI_MS) as f64 / 1000.0;
            return Err(BladSkryptu::SystemExit(format!(
                "strona nie jest gotowa po {} s ({warunek}): {powody}",
                edytor::py_g(sek)
            )));
        }
    }
    Ok(())
}

fn postep() -> bool {
    std::env::var_os("JARVO_HTML_POSTEP").is_some_and(|v| v.as_os_str() == OsStr::new("1"))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn capture(
    src: &str,
    times: &[f64],
    names: &[String],
    out_dir: &Path,
    o: &Opcje,
    fps: f64,
    size: (i64, i64),
    size_explicit: bool,
    scale: f64,
    alfa: bool,
    wait_ms: i64,
) -> Result<Vec<PathBuf>, BladSkryptu> {
    fs::create_dir_all(out_dir).map_err(|e| BladSkryptu::from(Blad::systemu(e, out_dir)))?;
    let mut src_owned = src.to_owned();
    let mut httpd: Option<Serwer> = None;
    if o.serwer && !src.contains("://") {
        let page_file = edytor::resolve_sciezki(Path::new(src));
        if !page_file.exists() {
            return Err(BladSkryptu::SystemExit(format!("brak pliku: {src}")));
        }
        let katalog = rodzic_albo_kropka(&page_file);
        let srv = serve(katalog, true, aliasy(o))?;
        let nazwa = quote_py(&edytor::nazwa_sciezki(&page_file), "/");
        src_owned = format!("http://127.0.0.1:{}/{nazwa}", srv.port());
        httpd = Some(srv);
    }
    let wynik = (|| -> Result<(Vec<PathBuf>, Vec<String>), BladSkryptu> {
        let mut page = Przegladarka::start()?;
        page.nowa_strona(&OpcjeStrony {
            szer: size.0,
            wys: size.1,
            skala: scale,
            timeout_ms: TIMEOUT_MS,
        })?;
        let lekki = niepusty(&o.selektor).is_some() || alfa || o.zrzut_lekki;
        let cdp = if lekki { false } else { page.cdp_init()? };
        let seek = niepusty(&o.seek);
        let mut frames: Vec<PathBuf> = Vec::with_capacity(times.len());
        if seek.is_some() {
            let url = page_url(&src_owned, &o.query)?;
            if let Some(msg) = page.goto(&url, "load", None)? {
                return Err(blad_strony(msg));
            }
            settle(&mut page, o)?;
            if let Some(rjs) = niepusty(&o.rozmiar_js)
                && !size_explicit
            {
                let v = page.evaluate(&format!("() => {rjs}"), Value::Null)?;
                let arr = v.as_array().ok_or_else(|| {
                    traceback(
                        "TypeError",
                        format!("cannot unpack non-iterable {} object", fjson::typ_pythona(&v)),
                    )
                })?;
                if arr.len() < 2 {
                    return Err(traceback(
                        "ValueError",
                        format!("not enough values to unpack (expected 2, got {})", arr.len()),
                    ));
                }
                if arr.len() > 2 {
                    return Err(traceback("ValueError", "too many values to unpack (expected 2)"));
                }
                let w = int_py(&arr[0])?;
                let h = int_py(&arr[1])?;
                page.set_viewport(w, h)?;
                page.evaluate(RAF2, Value::Null)?;
            }
        }
        for (t, name) in times.iter().zip(names.iter()) {
            if let Some(seek_js) = seek {
                page.evaluate(seek_js, f64_value(*t))?;
                page.evaluate(RAF2, Value::Null)?;
            } else {
                let mut q = o.query.clone();
                q.insert(o.param.clone(), Value::String(time_value(*t, &o.jednostka, fps)));
                let url = page_url(&src_owned, &q)?;
                if let Some(msg) = page.goto(&url, "load", None)? {
                    return Err(blad_strony(msg));
                }
                settle(&mut page, o)?;
            }
            if wait_ms != 0 {
                page.wait_for_timeout(wait_ms)?;
            }
            let path = out_dir.join(name);
            if cdp {
                page.cdp_shot(&path)?;
            } else if let Some(sel) = niepusty(&o.selektor) {
                let opcje = OpcjeZrzutu {
                    path: Some(path.clone()),
                    omit_background: alfa,
                    ..Default::default()
                };
                if let Some(err) = page.screenshot_element(sel, &opcje, true)? {
                    return Err(blad_strony(err));
                }
            } else {
                let opcje = OpcjeZrzutu {
                    path: Some(path.clone()),
                    omit_background: alfa,
                    ..Default::default()
                };
                let _ = page.screenshot(&opcje)?;
            }
            frames.push(path);
            if postep() {
                let mut out = std::io::stdout();
                let _ = out.write_all(b"klatka\n");
                let _ = out.flush();
            }
        }
        page.zamknij();
        let bledy = dedup_keep_order(page.bledy());
        Ok((frames, bledy))
    })();
    drop(httpd);
    let (frames, bledy) = wynik?;
    for e in bledy {
        eprintln!("  ! strona: {}", skroc_znaki(&e, 300));
    }
    Ok(frames)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn capture_rownolegle(
    src: &str,
    times: &[f64],
    names: &[String],
    out_dir: &Path,
    o: &Opcje,
    fps: f64,
    size: (i64, i64),
    size_explicit: bool,
    scale: f64,
    alfa: bool,
    wait_ms: i64,
    n: i64,
) -> Result<Vec<PathBuf>, BladSkryptu> {
    let kawalki = odcinki(times, names, n);
    if kawalki.len() <= 1 {
        return capture(
            src,
            times,
            names,
            out_dir,
            o,
            fps,
            size,
            size_explicit,
            scale,
            alfa,
            wait_ms,
        );
    }
    let wyniki: Vec<Result<Vec<PathBuf>, BladSkryptu>> = thread::scope(|s| {
        let mut handles = Vec::new();
        for (ts, ns) in &kawalki {
            handles.push(
                s.spawn(move || capture(src, ts, ns, out_dir, o, fps, size, size_explicit, scale, alfa, wait_ms)),
            );
        }
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err(traceback("RuntimeError", "wątek renderu klatek zakończył się błędem")))
            })
            .collect()
    });
    let mut out = Vec::new();
    for w in wyniki {
        out.extend(w?);
    }
    Ok(out)
}

fn zrzut_na_dysk(klatek: i64, size: (i64, i64), skala: f64, wolne: u64) -> Result<bool, BladSkryptu> {
    let px = klatek as f64 * size.0 as f64 * size.1 as f64 * skala.powi(2);
    let zapas = 0.5e9;
    let wolne_f = wolne as f64;
    if wolne_f >= 2.0 * px + zapas {
        return Ok(true);
    }
    if wolne_f >= px + zapas {
        return Ok(false);
    }
    Err(BladSkryptu::SystemExit(format!(
        "za mało miejsca na klatki ({klatek}): potrzeba ok. {:.1} GB, wolne {:.1} GB; skróć film, zmniejsz --rozmiar/--skala albo zwolnij miejsce",
        (px + zapas) / 1e9,
        wolne_f / 1e9
    )))
}

#[cfg(unix)]
fn disk_usage_free(path: &Path) -> Result<u64, BladSkryptu> {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return Err(traceback("ValueError", "embedded null byte"));
    };
    // SAFETY: zerowany statvfs i poprawny wskaźnik C; statvfs nie dotyka pamięci procesu poza strukturą.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźniki są poprawne (CString i &mut statvfs).
    let r = unsafe { libc::statvfs(c.as_ptr(), &mut st) };
    if r != 0 {
        return Err(BladSkryptu::from(Blad::bez_sciezki(std::io::Error::last_os_error())));
    }
    Ok(st.f_bavail as u64 * st.f_frsize as u64)
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetDiskFreeSpaceExW(
        lp_directory_name: *const u16,
        lp_free_bytes_available_to_caller: *mut u64,
        lp_total_number_of_bytes: *mut u64,
        lp_total_number_of_free_bytes: *mut u64,
    ) -> i32;
}

#[cfg(windows)]
fn disk_usage_free(path: &Path) -> Result<u64, BladSkryptu> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut wolne: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    // SAFETY: ścieżka zakończona zerem, wskaźniki do poprawnych zmiennych.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut wolne, &mut total, &mut total_free) };
    if ok == 0 {
        return Err(BladSkryptu::from(Blad::bez_sciezki(std::io::Error::last_os_error())));
    }
    Ok(wolne)
}

#[cfg(not(any(unix, windows)))]
fn disk_usage_free(_path: &Path) -> Result<u64, BladSkryptu> {
    Ok(u64::MAX / 4)
}

// ---------------------------------------------------------------- obrazy PNG (RGBA), arkusz, blend

struct ObrazRgba {
    w: usize,
    h: usize,
    px: Vec<u8>,
    tryb_alfa: bool,
}

fn png_ihdr(dane: &[u8]) -> Option<(usize, usize, u8, u8, bool)> {
    if dane.len() < 33 || &dane[..8] != b"\x89PNG\r\n\x1a\n" || &dane[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([dane[16], dane[17], dane[18], dane[19]]) as usize;
    let h = u32::from_be_bytes([dane[20], dane[21], dane[22], dane[23]]) as usize;
    let bit_depth = dane[24];
    let color_type = dane[25];
    if w == 0 || h == 0 {
        return None;
    }
    let mut ma_trns = false;
    let mut pos = 8usize;
    while pos + 8 <= dane.len() {
        let len = u32::from_be_bytes([dane[pos], dane[pos + 1], dane[pos + 2], dane[pos + 3]]) as usize;
        let typ = &dane[pos + 4..pos + 8];
        if typ == b"tRNS" {
            ma_trns = true;
            break;
        }
        if typ == b"IEND" {
            break;
        }
        pos = pos.checked_add(12)?.checked_add(len)?;
    }
    Some((w, h, bit_depth, color_type, ma_trns))
}

fn dekoduj_png_rgba_ffmpeg(dane: &[u8]) -> Result<ObrazRgba, BladSkryptu> {
    let (w, h, _bit, color_type, ma_trns) =
        png_ihdr(dane).ok_or_else(|| traceback("OSError", "cannot identify image file"))?;
    let ffmpeg = wl::need("ffmpeg").map_err(BladSkryptu::from)?;
    let mut child = Command::new(&ffmpeg)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "-i",
            "-",
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&ffmpeg))))?;
    let Some(mut stdin) = child.stdin.take() else {
        return Err(traceback("OSError", "brak strumienia wejścia ffmpeg"));
    };
    let dane_w = dane.to_vec();
    let pisarz = thread::spawn(move || {
        let _ = stdin.write_all(&dane_w);
    });
    let wyjscie = child
        .wait_with_output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&ffmpeg))))?;
    let _ = pisarz.join();
    let oczekiwane = w
        .checked_mul(h)
        .and_then(|x| x.checked_mul(4))
        .ok_or_else(|| traceback("OSError", "obraz ma zbyt duże wymiary"))?;
    if !wyjscie.status.success() || wyjscie.stdout.len() < oczekiwane {
        return Err(traceback("OSError", "cannot identify image file"));
    }
    Ok(ObrazRgba {
        w,
        h,
        px: wyjscie.stdout[..oczekiwane].to_vec(),
        tryb_alfa: matches!(color_type, 3 | 4 | 6) || ma_trns,
    })
}

fn dekoduj_png_rgba(dane: &[u8]) -> Result<ObrazRgba, BladSkryptu> {
    let fallback = |_e: &str| dekoduj_png_rgba_ffmpeg(dane);
    if dane.len() < 8 || &dane[..8] != b"\x89PNG\r\n\x1a\n" {
        return Err(traceback("OSError", "cannot identify image file"));
    }
    let mut pos = 8usize;
    let mut width = 0usize;
    let mut height = 0usize;
    let mut bit_depth = 0u8;
    let mut color_type = 0u8;
    let mut interlace = 0u8;
    let mut idat: Vec<u8> = Vec::new();
    let mut plte: Vec<u8> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    while pos + 8 <= dane.len() {
        let len = u32::from_be_bytes([dane[pos], dane[pos + 1], dane[pos + 2], dane[pos + 3]]) as usize;
        let typ = &dane[pos + 4..pos + 8];
        let start = pos + 8;
        let Some(end) = start.checked_add(len) else {
            return fallback("zły chunk");
        };
        let Some(end_crc) = end.checked_add(4) else {
            return fallback("zły chunk");
        };
        if end_crc > dane.len() {
            return fallback("ucięty PNG");
        }
        let data = &dane[start..end];
        if typ == b"IHDR" {
            if data.len() < 13 {
                return fallback("zły IHDR");
            }
            width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
            height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;
            bit_depth = data[8];
            color_type = data[9];
            if data[10] != 0 || data[11] != 0 {
                return fallback("zły nagłówek");
            }
            interlace = data[12];
        } else if typ == b"PLTE" {
            plte = data.to_vec();
        } else if typ == b"tRNS" {
            trns = data.to_vec();
        } else if typ == b"IDAT" {
            idat.extend_from_slice(data);
        } else if typ == b"IEND" {
            break;
        }
        pos = end_crc;
    }
    if width == 0 || height == 0 || idat.is_empty() || interlace != 0 {
        return fallback("nieobsługiwany PNG");
    }
    if !(bit_depth == 8 || bit_depth == 16) {
        return fallback("nieobsługiwana głębia PNG");
    }
    let channels = match color_type {
        0 => 1usize,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => return fallback("nieznany typ koloru"),
    };
    if color_type == 3 && bit_depth != 8 {
        return fallback("paleta PNG");
    }
    let bytes_pp = (bit_depth as usize) / 8;
    let bpp = channels * bytes_pp;
    let Some(row_bytes) = width.checked_mul(bpp) else {
        return fallback("zbyt szeroki PNG");
    };
    let Some(expected) = (row_bytes + 1).checked_mul(height) else {
        return fallback("zbyt wysoki PNG");
    };
    let mut zlib = flate2::read::ZlibDecoder::new(&idat[..]);
    let mut raw = Vec::new();
    if zlib.read_to_end(&mut raw).is_err() || raw.len() < expected {
        return fallback("złe dane PNG");
    }
    let mut prev = vec![0u8; row_bytes];
    let mut out = Vec::with_capacity(width * height * 4);
    let tryb_alfa = matches!(color_type, 3 | 4 | 6) || !trns.is_empty();
    let trns_gray = if trns.len() >= 2 {
        Some(u16::from_be_bytes([trns[0], trns[1]]))
    } else {
        None
    };
    let trns_rgb = if trns.len() >= 6 {
        Some((
            u16::from_be_bytes([trns[0], trns[1]]),
            u16::from_be_bytes([trns[2], trns[3]]),
            u16::from_be_bytes([trns[4], trns[5]]),
        ))
    } else {
        None
    };
    for y in 0..height {
        let base = y * (row_bytes + 1);
        let filtr = raw[base];
        let line = &raw[base + 1..base + 1 + row_bytes];
        let mut cur = vec![0u8; row_bytes];
        for i in 0..row_bytes {
            let x = line[i];
            let a = if i >= bpp { cur[i - bpp] } else { 0 };
            let b = prev[i];
            let c = if i >= bpp { prev[i - bpp] } else { 0 };
            cur[i] = match filtr {
                0 => x,
                1 => x.wrapping_add(a),
                2 => x.wrapping_add(b),
                3 => x.wrapping_add(((a as u16 + b as u16) / 2) as u8),
                4 => x.wrapping_add(paeth_png(a, b, c)),
                _ => return fallback("zły filtr PNG"),
            };
        }
        for x in 0..width {
            let off = x * bpp;
            let raw_sample = |ch: usize| -> u16 {
                let o = off + ch * bytes_pp;
                if bytes_pp == 2 {
                    u16::from_be_bytes([cur[o], cur[o + 1]])
                } else {
                    cur[o] as u16
                }
            };
            let hi = |ch: usize| -> u8 {
                let o = off + ch * bytes_pp;
                cur[o]
            };
            match color_type {
                0 => {
                    let g = hi(0);
                    let a = if trns_gray == Some(raw_sample(0)) { 0 } else { 255 };
                    out.extend_from_slice(&[g, g, g, a]);
                }
                2 => {
                    let (r, g, b) = (hi(0), hi(1), hi(2));
                    let a = if trns_rgb == Some((raw_sample(0), raw_sample(1), raw_sample(2))) {
                        0
                    } else {
                        255
                    };
                    out.extend_from_slice(&[r, g, b, a]);
                }
                3 => {
                    let idx = hi(0) as usize;
                    let p = idx * 3;
                    if p + 3 > plte.len() {
                        return fallback("zły indeks palety PNG");
                    }
                    let a = trns.get(idx).copied().unwrap_or(255);
                    out.extend_from_slice(&[plte[p], plte[p + 1], plte[p + 2], a]);
                }
                4 => {
                    let g = hi(0);
                    let a = hi(1);
                    out.extend_from_slice(&[g, g, g, a]);
                }
                6 => out.extend_from_slice(&[hi(0), hi(1), hi(2), hi(3)]),
                _ => return fallback("nieobsługiwany typ koloru"),
            }
        }
        prev = cur;
    }
    Ok(ObrazRgba {
        w: width,
        h: height,
        px: out,
        tryb_alfa,
    })
}

fn paeth_png(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i32 + b as i32 - c as i32;
    let pa = (p - a as i32).abs();
    let pb = (p - b as i32).abs();
    let pc = (p - c as i32).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn wczytaj_png_rgba(path: &Path) -> Result<ObrazRgba, BladSkryptu> {
    let dane = fs::read(path).map_err(|e| BladSkryptu::from(Blad::systemu(e, path)))?;
    if dane.len() >= 8 && &dane[..8] == b"\x89PNG\r\n\x1a\n" {
        dekoduj_png_rgba(&dane)
    } else {
        Err(traceback(
            "OSError",
            format!(
                "cannot identify image file {}",
                system::repr_napisu(&edytor::tekst_sciezki(path))
            ),
        ))
    }
}

/// Obraz RGB 8-bit jak `Image.open(path).convert("RGB")`: PNG dekodowane natywnie (bez kanału alfa),
/// inne formaty przez ffmpeg, który zamienia je na PNG, więc wymiary są zawsze z samego obrazu.
pub(crate) fn wczytaj_rgb(path: &Path) -> Result<(usize, usize, Vec<u8>), BladSkryptu> {
    let dane = fs::read(path).map_err(|e| BladSkryptu::from(Blad::systemu(e, path)))?;
    if dane.len() >= 8 && &dane[..8] == b"\x89PNG\r\n\x1a\n" {
        return rgb_z_png(&dane);
    }
    let wyjscie = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-f",
            "image2pipe",
            "-c:v",
            "png",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::bez_sciezki(e)))?;
    if !wyjscie.status.success() {
        return Err(traceback("OSError", "cannot identify image file"));
    }
    rgb_z_png(&wyjscie.stdout)
}

fn rgb_z_png(dane: &[u8]) -> Result<(usize, usize, Vec<u8>), BladSkryptu> {
    let o = dekoduj_png_rgba(dane)?;
    let mut rgb = Vec::with_capacity(o.w * o.h * 3);
    for px in o.px.as_chunks::<4>().0 {
        rgb.extend_from_slice(&px[..3]);
    }
    Ok((o.w, o.h, rgb))
}

fn png_chunk(typ: &[u8; 4], dane: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + dane.len());
    out.extend_from_slice(&(dane.len() as u32).to_be_bytes());
    out.extend_from_slice(typ);
    out.extend_from_slice(dane);
    let mut do_crc = Vec::with_capacity(4 + dane.len());
    do_crc.extend_from_slice(typ);
    do_crc.extend_from_slice(dane);
    out.extend_from_slice(&edytor::crc32(&do_crc).to_be_bytes());
    out
}

fn zapisz_png_rgba(path: &Path, w: usize, h: usize, rgba: &[u8], alfa: bool) -> Result<(), BladSkryptu> {
    let channels = if alfa { 4usize } else { 3 };
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.push(8);
    ihdr.push(if alfa { 6 } else { 2 });
    ihdr.extend_from_slice(&[0, 0, 0]);
    let mut surowe = Vec::with_capacity(h * (1 + w * channels));
    for y in 0..h {
        surowe.push(0);
        for x in 0..w {
            let i = (y * w + x) * 4;
            if alfa {
                surowe.extend_from_slice(&rgba[i..i + 4]);
            } else {
                surowe.extend_from_slice(&rgba[i..i + 3]);
            }
        }
    }
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    enc.write_all(&surowe)
        .map_err(|e| BladSkryptu::from(Blad::bez_sciezki(e)))?;
    let idat = enc.finish().map_err(|e| BladSkryptu::from(Blad::bez_sciezki(e)))?;
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
    png.extend_from_slice(&png_chunk(b"IDAT", &idat));
    png.extend_from_slice(&png_chunk(b"IEND", b""));
    fs::write(path, png).map_err(|e| BladSkryptu::from(Blad::systemu(e, path)))
}

fn zloz_na_szary(rgba: &[u8]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
    for px in rgba.as_chunks::<4>().0 {
        let (r, g, b, a) = (px[0] as u32, px[1] as u32, px[2] as u32, px[3] as u32);
        if a == 255 {
            rgb.extend_from_slice(&[px[0], px[1], px[2]]);
        } else if a == 0 {
            rgb.extend_from_slice(&[0x80, 0x80, 0x80]);
        } else {
            let mieszaj = |c: u32| -> u8 { ((c * a + 0x80 * (255 - a) + 127) / 255).min(255) as u8 };
            rgb.extend_from_slice(&[mieszaj(r), mieszaj(g), mieszaj(b)]);
        }
    }
    rgb
}

fn sheet(frames: &[PathBuf], labels: &[String], out: &Path, width: i64) -> Result<PathBuf, BladSkryptu> {
    if frames.is_empty() {
        return Err(traceback("IndexError", "list index out of range"));
    }
    let mut ims: Vec<RgbImage> = Vec::with_capacity(frames.len());
    for f in frames {
        let obraz = wczytaj_png_rgba(f)?;
        let rgb = if obraz.tryb_alfa {
            zloz_na_szary(&obraz.px)
        } else {
            let mut v = Vec::with_capacity(obraz.w * obraz.h * 3);
            for px in obraz.px.as_chunks::<4>().0 {
                v.extend_from_slice(&px[..3]);
            }
            v
        };
        ims.push(RgbImage::z_bajtow(rgb, obraz.w, obraz.h));
    }
    let n = ims.len();
    let cols = n.min(if ims[0].w >= ims[0].h { 4 } else { 6 });
    let rows = n.div_ceil(cols);
    let cw = (width / cols as i64).max(0);
    let ch = 1i64.max(((cw as f64) * (ims[0].h as f64) / (ims[0].w as f64)) as i64);
    let lab = 24i64;
    let mut canvas = RgbImage::nowy(
        (cw * cols as i64).max(0) as usize,
        ((ch + lab) * rows as i64).max(0) as usize,
        [0x1c, 0x1c, 0x1c],
    );
    let mut teksty: Vec<TekstRys> = Vec::with_capacity(n);
    for (i, im) in ims.iter().enumerate() {
        let x = (i % cols) as i64 * cw;
        let y = (i / cols) as i64 * (ch + lab);
        let przeskalowany = im.przeskaluj(cw as usize, ch as usize);
        canvas.wklej(&przeskalowany, x, y + lab);
        let label = labels.get(i).cloned().unwrap_or_default();
        teksty.push(TekstRys {
            x: (x + 6) as f64,
            y: (y + 5) as f64,
            tekst: label,
            rozmiar: 10,
            gruby: false,
            kolor: [255, 255, 255],
            tlo: None,
        });
    }
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| BladSkryptu::from(Blad::systemu(e, parent)))?;
    }
    let tmp = KatalogTymczasowyGuard::nowy("jarvo-html-")?;
    let mut licznik = 0usize;
    if edytor::sufiks_sciezki(out).to_lowercase() == ".png" {
        let z_tekstem = krytyka::z_tekstem(&canvas, &teksty, &tmp, &mut licznik)?;
        let mut rgba = Vec::with_capacity(z_tekstem.w * z_tekstem.h * 4);
        for px in z_tekstem.data.as_chunks::<3>().0 {
            rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
        zapisz_png_rgba(out, z_tekstem.w, z_tekstem.h, &rgba, false)?;
    } else {
        krytyka::zapisz_jpeg(&canvas, out, &teksty, 88, &tmp, &mut licznik)?;
    }
    Ok(out.to_path_buf())
}

fn blend(paths: &[PathBuf], out: &Path, alfa: bool) -> Result<PathBuf, BladSkryptu> {
    if paths.is_empty() {
        return Err(traceback(
            "TypeError",
            "unsupported operand type(s) for /: 'NoneType' and 'int'",
        ));
    }
    let pierwszy = wczytaj_png_rgba(&paths[0])?;
    let (w, h) = (pierwszy.w, pierwszy.h);
    let mut acc = vec![0.0f32; w * h * 4];
    for (i, px) in pierwszy.px.iter().enumerate() {
        acc[i] = *px as f32;
    }
    for p in &paths[1..] {
        let obraz = wczytaj_png_rgba(p)?;
        if obraz.w != w || obraz.h != h {
            return Err(traceback(
                "ValueError",
                "operands could not be broadcast together with shapes",
            ));
        }
        for (i, px) in obraz.px.iter().enumerate() {
            acc[i] += *px as f32;
        }
    }
    let n = paths.len() as f32;
    let mut wynik = vec![0u8; w * h * 4];
    for (i, v) in acc.iter().enumerate() {
        let x = (*v / n + 0.5).clamp(0.0, 255.0);
        wynik[i] = x as u8;
    }
    zapisz_png_rgba(out, w, h, &wynik, alfa)?;
    Ok(out.to_path_buf())
}

fn encode(frames_dir: &Path, fps: f64, out: &Path, alfa: bool) -> Result<PathBuf, BladSkryptu> {
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| BladSkryptu::from(Blad::systemu(e, parent)))?;
    }
    let pattern = edytor::tekst_sciezki(&frames_dir.join("f%05d.png"));
    let cmd = encode_cmd(&pattern, fps, out, alfa)?;
    wl::run(&cmd, None, true).map_err(ff_err)?;
    Ok(out.to_path_buf())
}
// ---------------------------------------------------------------- lokalny serwer HTTP

fn python_resolve(p: &Path) -> PathBuf {
    if let Ok(r) = fs::canonicalize(p) {
        return r;
    }
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|c| c.join(p))
            .unwrap_or_else(|_| p.to_path_buf())
    };
    let mut norm = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::Prefix(pre) => norm.push(pre.as_os_str()),
            Component::RootDir => norm.push(std::path::MAIN_SEPARATOR.to_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                norm.pop();
            }
            Component::Normal(x) => norm.push(x),
        }
    }
    let mut istniejacy = norm.clone();
    let mut ogon: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(r) = fs::canonicalize(&istniejacy) {
            let mut out = r;
            for x in ogon.iter().rev() {
                out.push(x);
            }
            return out;
        }
        let Some(name) = istniejacy_nazwa(&istniejacy) else {
            return norm;
        };
        ogon.push(name);
        if !istniejacy.pop() {
            return norm;
        }
    }
}

fn istniejacy_nazwa(p: &Path) -> Option<std::ffi::OsString> {
    p.file_name().map(|n| n.to_os_string())
}

fn czy_wewnatrz(root: &Path, target: &Path) -> bool {
    target != root && target.starts_with(root)
}

struct KonfiguracjaSerwera {
    root: PathBuf,
    lib_root: Option<PathBuf>,
    jarvo_root: Option<PathBuf>,
    kroje_root: Option<PathBuf>,
    huashu_root: Option<PathBuf>,
    silnikjava_root: Option<PathBuf>,
    malarz_root: Option<PathBuf>,
    aliasy: Vec<(String, PathBuf)>,
}

pub(crate) struct Serwer {
    port: u16,
    stop: Arc<AtomicBool>,
    watek: Option<thread::JoinHandle<()>>,
    polaczenia: Arc<Mutex<Vec<thread::JoinHandle<()>>>>,
}

impl Serwer {
    pub(crate) fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Serwer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(w) = self.watek.take() {
            let _ = w.join();
        }
        // Wątki połączeń kończą się same po odpowiedzi (HTTP/1.0 zamyka połączenie); bez join, żeby
        // bezczynne gniazdo przeglądarki nie blokowało zamknięcia serwera.
        if let Ok(mut g) = self.polaczenia.lock() {
            g.clear();
        }
    }
}

pub(crate) fn serve(root: PathBuf, lib: bool, alias: Vec<(String, PathBuf)>) -> Result<Serwer, BladSkryptu> {
    let konfiguracja = if lib {
        KonfiguracjaSerwera {
            root,
            lib_root: Some(nz::NODE.join("node_modules")),
            jarvo_root: Some(nz::sync_jarvo_js()?),
            kroje_root: katalog_krojow(),
            huashu_root: Some(nz::HUASHU.join("scripts").join("engine")),
            silnikjava_root: Some(nz::SILNIKJAVA.to_path_buf()),
            malarz_root: Some(nz::MALARZ.to_path_buf()),
            aliasy: alias,
        }
    } else {
        KonfiguracjaSerwera {
            root,
            lib_root: None,
            jarvo_root: None,
            kroje_root: None,
            huashu_root: None,
            silnikjava_root: None,
            malarz_root: None,
            aliasy: alias,
        }
    };
    let listener =
        TcpListener::bind(("127.0.0.1", 0)).map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("127.0.0.1"))))?;
    let port = listener
        .local_addr()
        .map_err(|e| BladSkryptu::from(Blad::bez_sciezki(e)))?
        .port();
    listener
        .set_nonblocking(true)
        .map_err(|e| BladSkryptu::from(Blad::bez_sciezki(e)))?;
    let cfg = Arc::new(konfiguracja);
    let stop = Arc::new(AtomicBool::new(false));
    let polaczenia: Arc<Mutex<Vec<thread::JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));
    let stop_w = Arc::clone(&stop);
    let pol_w = Arc::clone(&polaczenia);
    let cfg_w = Arc::clone(&cfg);
    let watek = thread::spawn(move || {
        while !stop_w.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    // Windows i macOS: połączenie dziedziczy po nasłuchu tryb bez czekania
                    let _ = stream.set_nonblocking(false);
                    let cfg = Arc::clone(&cfg_w);
                    let h = thread::spawn(move || {
                        let _ = obsluz_polaczenie(stream, &cfg);
                    });
                    if let Ok(mut v) = pol_w.lock() {
                        v.push(h);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(2));
                }
                Err(_) => {
                    if stop_w.load(Ordering::SeqCst) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(2));
                }
            }
        }
    });
    Ok(Serwer {
        port,
        stop,
        watek: Some(watek),
        polaczenia,
    })
}

fn http_date(secs: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0)
        .map(|d| d.format("%a, %d %b %Y %H:%M:%S GMT").to_string())
        .unwrap_or_else(|| "Thu, 01 Jan 1970 00:00:00 GMT".to_owned())
}

fn teraz_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn naglowki_bazowe(kod: u16, powod: &str) -> String {
    format!(
        "HTTP/1.0 {kod} {powod}\r\nServer: SimpleHTTP/0.6 Python/3.13.0\r\nDate: {}\r\n",
        http_date(teraz_secs())
    )
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn wyslij_blad(
    stream: &mut TcpStream,
    kod: u16,
    powod: &str,
    message: &str,
    explain: &str,
    head: bool,
) -> std::io::Result<()> {
    let body = format!(
        "<!DOCTYPE HTML>\n<html lang=\"en\">\n    <head>\n        <meta charset=\"utf-8\">\n        <style type=\"text/css\">\n            :root {{\n                color-scheme: light dark;\n            }}\n        </style>\n        <title>Error response</title>\n    </head>\n    <body>\n        <h1>Error response</h1>\n        <p>Error code: {kod}</p>\n        <p>Message: {}.</p>\n        <p>Error code explanation: {kod} - {}.</p>\n    </body>\n</html>\n",
        escape_html(message),
        escape_html(explain)
    );
    let mut naglowki = naglowki_bazowe(kod, powod);
    naglowki.push_str("Connection: close\r\n");
    naglowki.push_str("Content-Type: text/html;charset=utf-8\r\n");
    naglowki.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    stream.write_all(naglowki.as_bytes())?;
    if !head {
        stream.write_all(body.as_bytes())?;
    }
    stream.flush()
}

fn posixpath_normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }
    let initial_slashes =
        path.starts_with('/') && (!path.starts_with("//") || (path.starts_with("///") && !path.starts_with("////")));
    let mut comps: Vec<&str> = Vec::new();
    for comp in path.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp != ".."
            || (!initial_slashes && comps.is_empty())
            || (!comps.is_empty() && comps[comps.len() - 1] == "..")
        {
            comps.push(comp);
        } else if !comps.is_empty() {
            comps.pop();
        }
    }
    let mut wynik = comps.join("/");
    if initial_slashes {
        wynik = format!("/{wynik}");
    }
    if wynik.is_empty() { ".".to_owned() } else { wynik }
}

struct Przetlumaczona {
    sciezka: PathBuf,
    ukosnik_koncowy: bool,
}

fn translate_path(path: &str, cfg: &KonfiguracjaSerwera) -> Przetlumaczona {
    let clean = unquote_py(&urlsplit_py(path).2);
    if let Some(lib_root) = &cfg.lib_root
        && clean.starts_with("/_lib/")
    {
        let mut root = python_resolve(lib_root);
        let mut rel = clean[6..].to_owned();
        if let Some(jarvo) = &cfg.jarvo_root
            && rel.starts_with("jarvo/")
        {
            root = python_resolve(jarvo);
            rel = rel[6..].to_owned();
        } else if let Some(kroje) = &cfg.kroje_root
            && rel.starts_with("kroje/")
        {
            root = python_resolve(kroje);
            rel = rel[6..].to_owned();
        } else if let Some(huashu) = &cfg.huashu_root
            && rel.starts_with("huashu/")
        {
            root = python_resolve(huashu);
            rel = rel[7..].to_owned();
        } else if let Some(silnik) = &cfg.silnikjava_root
            && rel.starts_with("silnikjava/")
        {
            root = python_resolve(silnik);
            rel = rel[11..].to_owned();
        } else if let Some(malarz) = &cfg.malarz_root
            && rel.starts_with("malarz/")
        {
            root = python_resolve(malarz);
            rel = rel[7..].to_owned();
        }
        let target = python_resolve(&root.join(&rel));
        let sciezka = if czy_wewnatrz(&root, &target) {
            target
        } else {
            root.join("__poza_lib__")
        };
        return Przetlumaczona {
            sciezka,
            ukosnik_koncowy: false,
        };
    }
    for (prefiks, katalog) in &cfg.aliasy {
        if clean.starts_with(prefiks.as_str()) {
            let root = python_resolve(katalog);
            let rel = &clean[prefiks.len()..];
            let target = python_resolve(&root.join(rel));
            let sciezka = if czy_wewnatrz(&root, &target) {
                target
            } else {
                root.join("__poza_aliasu__")
            };
            return Przetlumaczona {
                sciezka,
                ukosnik_koncowy: false,
            };
        }
    }
    let mut p = path;
    if let Some((a, _)) = p.split_once('#') {
        p = a;
    }
    if let Some((a, _)) = p.split_once('?') {
        p = a;
    }
    let decoded = unquote_py(p);
    let ukosnik_koncowy = decoded.ends_with('/');
    let norm = posixpath_normpath(&decoded);
    let mut sciezka = cfg.root.clone();
    for word in norm.split('/') {
        if word.is_empty() || word == "." || word == ".." {
            continue;
        }
        if word.contains('/') || (cfg!(windows) && word.contains('\\')) {
            continue;
        }
        sciezka.push(word);
    }
    Przetlumaczona {
        sciezka,
        ukosnik_koncowy,
    }
}

fn guess_type(path: &Path) -> &'static str {
    const MAPA: &[(&str, &str)] = &[
        (".gz", "application/gzip"),
        (".Z", "application/octet-stream"),
        (".bz2", "application/x-bzip2"),
        (".xz", "application/x-xz"),
        (".wasm", "application/wasm"),
        (".js", "text/javascript"),
        (".mjs", "text/javascript"),
        (".json", "application/json"),
        (".html", "text/html"),
        (".htm", "text/html"),
        (".css", "text/css"),
        (".txt", "text/plain"),
        (".xml", "application/xml"),
        (".svg", "image/svg+xml"),
        (".png", "image/png"),
        (".jpg", "image/jpeg"),
        (".jpeg", "image/jpeg"),
        (".gif", "image/gif"),
        (".webp", "image/webp"),
        (".avif", "image/avif"),
        (".bmp", "image/bmp"),
        (".ico", "image/vnd.microsoft.icon"),
        (".woff", "font/woff"),
        (".woff2", "font/woff2"),
        (".ttf", "font/sfnt"),
        (".otf", "font/sfnt"),
        (".mp4", "video/mp4"),
        (".webm", "video/webm"),
        (".mov", "video/quicktime"),
        (".mp3", "audio/mpeg"),
        (".wav", "audio/x-wav"),
        (".m4a", "audio/mp4"),
        (".pdf", "application/pdf"),
        (".glb", "model/gltf-binary"),
        (".gltf", "model/gltf+json"),
    ];
    let ext = edytor::sufiks_sciezki(path);
    for (e, t) in MAPA {
        if *e == ext.as_str() {
            return t;
        }
    }
    let ext_low = ext.to_lowercase();
    for (e, t) in MAPA {
        if e.to_lowercase() == ext_low && !ext_low.is_empty() {
            return t;
        }
    }
    "application/octet-stream"
}

fn wyslij_liste_katalogu(stream: &mut TcpStream, katalog: &Path, target: &str, head: bool) -> std::io::Result<()> {
    let wpisy = match fs::read_dir(katalog) {
        Ok(r) => r,
        Err(_) => {
            return wyslij_blad(
                stream,
                404,
                "No permission to list directory",
                "No permission to list directory",
                "Nothing matches the given URI.",
                head,
            );
        }
    };
    let mut nazwy: Vec<String> = wpisy
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    nazwy.sort();
    let displaypath = escape_html(&unquote_py(
        target.split('#').next().unwrap_or("").split('?').next().unwrap_or(""),
    ));
    let title = format!("Directory listing for {displaypath}");
    let mut r: Vec<String> = Vec::new();
    r.push("<!DOCTYPE HTML>".to_owned());
    r.push("<html lang=\"en\">".to_owned());
    r.push("<head>".to_owned());
    r.push("<meta charset=\"utf-8\">".to_owned());
    r.push("<style type=\"text/css\">\n:root {\ncolor-scheme: light dark;\n}\n</style>".to_owned());
    r.push(format!("<title>{title}</title>\n</head>"));
    r.push(format!("<body>\n<h1>{title}</h1>"));
    r.push("<hr>\n<ul>".to_owned());
    for name in &nazwy {
        let full = katalog.join(name);
        let mut displayname = name.clone();
        let mut linkname = name.clone();
        if full.is_dir() {
            displayname = format!("{name}/");
            linkname = format!("{name}/");
        }
        if fs::symlink_metadata(&full)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            displayname = format!("{name}@");
        }
        r.push(format!(
            "<li><a href=\"{}\">{}</a></li>",
            quote_py(&linkname, "/"),
            escape_html(&displayname)
        ));
    }
    r.push("</ul>\n<hr>\n</body>\n</html>\n".to_owned());
    let body = r.join("\n");
    let mut naglowki = naglowki_bazowe(200, "OK");
    naglowki.push_str("Content-type: text/html; charset=utf-8\r\n");
    naglowki.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    stream.write_all(naglowki.as_bytes())?;
    if !head {
        stream.write_all(body.as_bytes())?;
    }
    stream.flush()
}

fn obsluz_get(
    stream: &mut TcpStream,
    target: &str,
    head: bool,
    naglowki_zadania: &HashMap<String, String>,
    cfg: &KonfiguracjaSerwera,
) -> std::io::Result<()> {
    let (scheme, netloc, zad_path, query, frag) = urlsplit_py(target);
    let zad_konczy = zad_path.ends_with('/') || zad_path.ends_with("%2f") || zad_path.ends_with("%2F");
    let przetlumaczona = translate_path(target, cfg);
    let mut sciezka = przetlumaczona.sciezka;
    if sciezka.is_dir() {
        if !zad_konczy {
            let nowa_sciezka = format!("{zad_path}/");
            let location = urlunsplit_py(&scheme, &netloc, &nowa_sciezka, &query, &frag);
            let mut naglowki = naglowki_bazowe(301, "Moved Permanently");
            naglowki.push_str(&format!("Location: {location}\r\n"));
            naglowki.push_str("Content-Length: 0\r\n\r\n");
            stream.write_all(naglowki.as_bytes())?;
            return stream.flush();
        }
        let mut znaleziony = None;
        for index in ["index.html", "index.htm"] {
            let kandydat = sciezka.join(index);
            if kandydat.is_file() {
                znaleziony = Some(kandydat);
                break;
            }
        }
        match znaleziony {
            Some(p) => sciezka = p,
            None => return wyslij_liste_katalogu(stream, &sciezka, target, head),
        }
    } else if przetlumaczona.ukosnik_koncowy {
        return wyslij_blad(
            stream,
            404,
            "File not found",
            "File not found",
            "Nothing matches the given URI.",
            head,
        );
    }
    let ctype = guess_type(&sciezka);
    let mut plik = match fs::File::open(&sciezka) {
        Ok(f) => f,
        Err(_) => {
            return wyslij_blad(
                stream,
                404,
                "File not found",
                "File not found",
                "Nothing matches the given URI.",
                head,
            );
        }
    };
    let meta = plik.metadata()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if !naglowki_zadania.contains_key("if-none-match")
        && let Some(ims) = naglowki_zadania.get("if-modified-since")
        && let Ok(dt) = chrono::NaiveDateTime::parse_from_str(ims.trim(), "%a, %d %b %Y %H:%M:%S GMT")
        && mtime <= dt.and_utc().timestamp()
    {
        let naglowki = naglowki_bazowe(304, "Not Modified");
        stream.write_all(format!("{naglowki}\r\n").as_bytes())?;
        return stream.flush();
    }
    let mut naglowki = naglowki_bazowe(200, "OK");
    naglowki.push_str(&format!("Content-type: {ctype}\r\n"));
    naglowki.push_str(&format!("Content-Length: {}\r\n", meta.len()));
    naglowki.push_str(&format!("Last-Modified: {}\r\n\r\n", http_date(mtime)));
    stream.write_all(naglowki.as_bytes())?;
    if !head {
        let mut buf = [0u8; 65536];
        loop {
            let n = plik.read(&mut buf)?;
            if n == 0 {
                break;
            }
            stream.write_all(&buf[..n])?;
        }
    }
    stream.flush()
}

fn obsluz_polaczenie(mut stream: TcpStream, cfg: &KonfiguracjaSerwera) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 65536 {
            break;
        }
    }
    if buf.is_empty() {
        return Ok(());
    }
    let tekst = String::from_utf8_lossy(&buf);
    let pierwsza = tekst.lines().next().unwrap_or("");
    let mut czesci = pierwsza.split_whitespace();
    let metoda = czesci.next().unwrap_or("");
    let target = czesci.next().unwrap_or("");
    if metoda.is_empty() || target.is_empty() {
        return wyslij_blad(
            &mut stream,
            400,
            "Bad request",
            "Bad request syntax",
            "Bad request syntax or unsupported method",
            false,
        );
    }
    let mut naglowki: HashMap<String, String> = HashMap::new();
    for linia in tekst.lines().skip(1) {
        if linia.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = linia.split_once(':') {
            naglowki.insert(k.trim().to_lowercase(), v.trim().to_owned());
        }
    }
    let head = metoda == "HEAD";
    if metoda == "GET" || head {
        obsluz_get(&mut stream, target, head, &naglowki, cfg)
    } else {
        wyslij_blad(
            &mut stream,
            501,
            "Unsupported method",
            &format!("Unsupported method ({})", system::repr_napisu(metoda)),
            "Server does not support this operation",
            false,
        )
    }
}
// ---------------------------------------------------------------- Lottie

fn lottie_render(
    src: &Path,
    frames_sel: Option<&[f64]>,
    fps_out: Option<f64>,
    out_dir: &Path,
    alfa: bool,
    bg: &str,
    scale: f64,
) -> Result<(Vec<PathBuf>, Vec<String>, Value), BladSkryptu> {
    let ck = nz::canvaskit_dir();
    if !ck.join("canvaskit.js").exists() {
        return Err(BladSkryptu::SystemExit(
            "brak playera Lottie (canvaskit): jarvo skrypt narzedzia instaluj lottie".to_owned(),
        ));
    }
    let tekst = czytaj_tekst_py(src)?;
    let data = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
    let problems = lottie_check(&data)?;
    if !problems.is_empty() {
        return Err(BladSkryptu::SystemExit(format!(
            "{}: {}",
            edytor::tekst_sciezki(src),
            problems.join("; ")
        )));
    }
    let scene = rodzic_albo_kropka(src);
    let nazwa_src = edytor::nazwa_sciezki(src);
    let mut assets: Vec<String> = Vec::new();
    let rd = fs::read_dir(&scene).map_err(|e| BladSkryptu::from(Blad::systemu(e, &scene)))?;
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let nazwa = edytor::nazwa_sciezki(&p);
        if nazwa == nazwa_src || nazwa == "controls.json" {
            continue;
        }
        let suf = edytor::sufiks_sciezki(&p).to_lowercase();
        if LOTTIE_ASSET_EXT.contains(&suf.as_str()) {
            assets.push(nazwa);
        }
    }
    assets.sort();
    let tmp = wl::katalog_roboczy("jarvo-lottie-").map_err(BladSkryptu::from)?;
    let wynik = (|| -> Result<(Vec<PathBuf>, Vec<String>, Value), BladSkryptu> {
        let name_json = fjson::dumps(&Value::String(nazwa_src.clone()), true, false, None);
        let assets_val = Value::Array(assets.iter().map(|a| Value::String(a.clone())).collect());
        let assets_json = fjson::dumps(&assets_val, true, false, None);
        let html = LOTTIE_PAGE
            .replace("__BG__", if alfa { "transparent" } else { bg })
            .replace("__NAME__", &name_json)
            .replace("__ASSETS__", &assets_json)
            .replace("__SCALE__", &edytor::py_g(scale));
        zapisz_tekst_py(&tmp.join("index.html"), &html)?;
        let httpd = serve(
            tmp.clone(),
            false,
            vec![("/ck/".to_owned(), ck.clone()), ("/scene/".to_owned(), scene.clone())],
        )?;
        let url = format!("http://127.0.0.1:{}/index.html", httpd.port());
        fs::create_dir_all(out_dir).map_err(|e| BladSkryptu::from(Blad::systemu(e, out_dir)))?;
        let mut page = Przegladarka::start()?;
        page.nowa_strona(&OpcjeStrony {
            szer: 64,
            wys: 64,
            skala: 1.0,
            timeout_ms: TIMEOUT_MS,
        })?;
        if let Some(msg) = page.goto(&url, "load", None)? {
            return Err(blad_strony(msg));
        }
        if !page.wait_for_function("window.__ready === true || !!window.__error", TIMEOUT_MS)? {
            return Err(traceback(
                "playwright._impl._errors.TimeoutError",
                format!("Page.wait_for_function: Timeout {TIMEOUT_MS}ms exceeded."),
            ));
        }
        let err = page.evaluate("() => window.__error || null", Value::Null)?;
        if fjson::prawdziwa(&err) {
            return Err(BladSkryptu::SystemExit(format!(
                "Skottie: {}",
                fjson::tekst_pythona(&err)
            )));
        }
        let info = page.evaluate("() => window.__lottie", Value::Null)?;
        let w = int_py(pole_v(&info, "w")?)?;
        let h = int_py(pole_v(&info, "h")?)?;
        page.set_viewport(w, h)?;
        let fps_anim = liczba_pole(&info, "fps")?;
        let frames_anim = liczba_pole(&info, "frames")?;
        let sel: Vec<f64> = if let Some(s) = frames_sel {
            s.to_vec()
        } else {
            let fps = match fps_out {
                Some(f) if f != 0.0 => f,
                _ => fps_anim,
            };
            let n = edytor::zaokraglij_do_int(frames_anim * fps / fps_anim).max(1);
            (0..n).map(|i| i as f64 * fps_anim / fps).collect()
        };
        let mut paths = Vec::new();
        let mut labels = Vec::new();
        for (i, f) in sel.iter().enumerate() {
            page.evaluate("(f) => window.__seek(f)", f64_value(*f))?;
            let path = out_dir.join(format!("f{i:05}.png"));
            let opcje = OpcjeZrzutu {
                path: Some(path.clone()),
                omit_background: alfa,
                ..Default::default()
            };
            if let Some(msg) = page.screenshot_element("#c", &opcje, false)? {
                return Err(blad_strony(msg));
            }
            paths.push(path);
            labels.push(format!("klatka {}", edytor::py_g(*f)));
        }
        page.zamknij();
        let bledy = dedup_keep_order(page.bledy());
        for e in bledy {
            eprintln!("  ! błąd JS: {}", skroc_znaki(&e, 300));
        }
        drop(httpd);
        Ok((paths, labels, info))
    })();
    let _ = fs::remove_dir_all(&tmp);
    wynik
}

// ---------------------------------------------------------------- pomiar animacji (DOM + klatki)

struct ProbkaSurowa {
    t: f64,
    w: Value,
    h: Value,
    teksty: Value,
    jpg: Vec<u8>,
    ma_teksty: bool,
}

struct WynikPomiaru {
    probki: Vec<Value>,
    jpgs: BTreeMap<usize, Vec<u8>>,
    czcionki: Value,
    bledy_js: Vec<String>,
    zasoby: Vec<String>,
    rozmiar: (i64, i64),
}

fn pierwsza_rodzina(stos: &str) -> String {
    let first = stos.split(',').next().unwrap_or("");
    first.trim().trim_matches(|c| c == '\'' || c == '"').to_owned()
}

#[allow(clippy::too_many_arguments)]
fn zmierz(
    src: &str,
    o: &Opcje,
    dlugosc: f64,
    hz: f64,
    size: (i64, i64),
    size_explicit: bool,
    wait_ms: i64,
) -> Result<WynikPomiaru, BladSkryptu> {
    let mut src_owned = src.to_owned();
    let mut httpd: Option<Serwer> = None;
    if o.serwer && !src.contains("://") {
        let page_file = edytor::resolve_sciezki(Path::new(src));
        if !page_file.exists() {
            return Err(BladSkryptu::SystemExit(format!("brak pliku: {src}")));
        }
        let katalog = rodzic_albo_kropka(&page_file);
        let srv = serve(katalog, true, aliasy(o))?;
        let nazwa = quote_py(&edytor::nazwa_sciezki(&page_file), "/");
        src_owned = format!("http://127.0.0.1:{}/{nazwa}", srv.port());
        httpd = Some(srv);
    }
    let wynik = (|| -> Result<WynikPomiaru, BladSkryptu> {
        let n_probek = ((dlugosc * hz + 1e-9).floor() as i64).max(1);
        let times: Vec<f64> = (0..n_probek).map(|i| i as f64 / hz).collect();
        let mut page = Przegladarka::start()?;
        page.nowa_strona(&OpcjeStrony {
            szer: size.0,
            wys: size.1,
            skala: 1.0,
            timeout_ms: TIMEOUT_MS,
        })?;
        let seek = niepusty(&o.seek);
        if seek.is_some() {
            let url = page_url(&src_owned, &o.query)?;
            if let Some(msg) = page.goto(&url, "load", None)? {
                return Err(blad_strony(msg));
            }
            settle(&mut page, o)?;
            if let Some(rjs) = niepusty(&o.rozmiar_js)
                && !size_explicit
            {
                let v = page.evaluate(&format!("() => {rjs}"), Value::Null)?;
                let arr = v.as_array().ok_or_else(|| {
                    traceback(
                        "TypeError",
                        format!("cannot unpack non-iterable {} object", fjson::typ_pythona(&v)),
                    )
                })?;
                if arr.len() < 2 {
                    return Err(traceback(
                        "ValueError",
                        format!("not enough values to unpack (expected 2, got {})", arr.len()),
                    ));
                }
                if arr.len() > 2 {
                    return Err(traceback("ValueError", "too many values to unpack (expected 2)"));
                }
                let w = int_py(&arr[0])?;
                let h = int_py(&arr[1])?;
                page.set_viewport(w, h)?;
                page.evaluate(RAF2, Value::Null)?;
            }
        }
        let mut surowki: Vec<ProbkaSurowa> = Vec::with_capacity(times.len());
        let mut rodziny: HashSet<String> = HashSet::new();
        for &t in &times {
            if let Some(seek_js) = seek {
                page.evaluate(seek_js, f64_value(t))?;
                page.evaluate(RAF2, Value::Null)?;
            } else {
                let mut q = o.query.clone();
                q.insert(o.param.clone(), Value::String(time_value(t, &o.jednostka, 30.0)));
                let url = page_url(&src_owned, &q)?;
                if let Some(msg) = page.goto(&url, "load", None)? {
                    return Err(blad_strony(msg));
                }
                settle(&mut page, o)?;
            }
            if wait_ms != 0 {
                page.wait_for_timeout(wait_ms)?;
            }
            let d = page.evaluate(pm::SONDA_JS, Value::Null)?;
            let d_obj = d
                .as_object()
                .ok_or_else(|| traceback("TypeError", "sonda nie zwróciła obiektu"))?;
            let w_val = d_obj
                .get("W")
                .cloned()
                .ok_or_else(|| traceback("KeyError", system::repr_napisu("W")))?;
            let h_val = d_obj
                .get("H")
                .cloned()
                .ok_or_else(|| traceback("KeyError", system::repr_napisu("H")))?;
            let teksty = d_obj
                .get("teksty")
                .cloned()
                .ok_or_else(|| traceback("KeyError", system::repr_napisu("teksty")))?;
            let opcje = OpcjeZrzutu {
                typ: Some("jpeg".to_owned()),
                quality: Some(60),
                zwroc: true,
                ..Default::default()
            };
            let jpg = page.screenshot(&opcje)?.unwrap_or_default();
            let arr = teksty
                .as_array()
                .ok_or_else(|| traceback("TypeError", "'teksty' object is not iterable"))?;
            for x in arr {
                let family = pole_v(x, "family")?
                    .as_str()
                    .ok_or_else(|| traceback("TypeError", "family nie jest napisem"))?;
                let first = pierwsza_rodzina(family);
                if !first.is_empty() && !pm::GENERYCZNE.contains(&first.to_lowercase().as_str()) {
                    rodziny.insert(first);
                }
            }
            let ma_teksty = !arr.is_empty();
            surowki.push(ProbkaSurowa {
                t,
                w: w_val,
                h: h_val,
                teksty,
                jpg,
                ma_teksty,
            });
        }
        let mut probki: Vec<Value> = Vec::with_capacity(surowki.len());
        let mut jpgs: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        let mut prev: Option<Vec<u8>> = None;
        let mut miniatury: Vec<Vec<u8>> = Vec::with_capacity(surowki.len());
        let mut i = 0usize;
        const CHUNK: usize = 8;
        while i < surowki.len() {
            let end = (i + CHUNK).min(surowki.len());
            let mut jpgs_chunk: Vec<Vec<u8>> = Vec::with_capacity(end - i);
            for s in &mut surowki[i..end] {
                jpgs_chunk.push(std::mem::take(&mut s.jpg));
            }
            let obrazy = pm::dekoduj_jpegi_wsadowo(&jpgs_chunk)?;
            for (k, img) in obrazy.iter().enumerate() {
                let idx = i + k;
                let s = &surowki[idx];
                let (luma, zmiana, ruch, nowy_prev) = pm::luma_i_zmiana_obraz(img, prev.as_deref())?;
                miniatury.push(nowy_prev.clone());
                prev = Some(nowy_prev);
                let obiekt = pm::obiekt_glowny_obraz(img)?;
                let mut m = Map::new();
                m.insert("t".to_owned(), f64_value(edytor::zaokraglij(s.t, 4)));
                m.insert("W".to_owned(), s.w.clone());
                m.insert("H".to_owned(), s.h.clone());
                m.insert("teksty".to_owned(), s.teksty.clone());
                m.insert("luma".to_owned(), f64_value(edytor::zaokraglij(luma, 4)));
                m.insert(
                    "zmiana".to_owned(),
                    zmiana.map_or(Value::Null, |z| f64_value(edytor::zaokraglij(z, 5))),
                );
                m.insert(
                    "ruch".to_owned(),
                    ruch.map_or(Value::Null, |r| f64_value(edytor::zaokraglij(r, 4))),
                );
                m.insert("obiekt".to_owned(), f64_value(obiekt));
                probki.push(Value::Object(m));
                if s.ma_teksty {
                    jpgs.insert(idx, std::mem::take(&mut jpgs_chunk[k]));
                }
            }
            i = end;
        }
        let ruchy = pm::ruch_kadru(&miniatury);
        for (p, r) in probki.iter_mut().zip(ruchy) {
            if let (Some(po), Some(ro)) = (p.as_object_mut(), r.as_object()) {
                for (k, v) in ro {
                    po.insert(k.clone(), v.clone());
                }
            }
        }
        let mut rodziny_vec: Vec<String> = rodziny.into_iter().collect();
        rodziny_vec.sort();
        let czcionki = page.evaluate(
            pm::CZCIONKI_JS,
            Value::Array(rodziny_vec.into_iter().map(Value::String).collect()),
        )?;
        let rozmiar = page.viewport_size()?;
        page.zamknij();
        let bledy_js: Vec<String> = dedup_keep_order(page.bledy())
            .into_iter()
            .filter(|e| !e.starts_with("brak pliku "))
            .collect();
        let zasoby: Vec<String> = dedup_keep_order(page.zasoby())
            .into_iter()
            .filter(|f| !f.split(" (").next().unwrap_or("").ends_with("/favicon.ico"))
            .collect();
        Ok(WynikPomiaru {
            probki,
            jpgs,
            czcionki,
            bledy_js,
            zasoby,
            rozmiar,
        })
    })();
    drop(httpd);
    wynik
}

fn raport_pomiaru(
    anim: &Path,
    wynik: &mut WynikPomiaru,
    ustawienia: &Value,
    tryb: &str,
    hz: f64,
    wyjatki_: &[Value],
) -> Result<Value, BladSkryptu> {
    let WynikPomiaru {
        probki,
        jpgs,
        czcionki,
        bledy_js,
        zasoby,
        rozmiar,
    } = wynik;
    let mut chwile: IndexMap<pm::IdTekstu, Vec<(usize, Value)>> = IndexMap::new();
    for (i, p) in probki.iter().enumerate() {
        let teksty = pole_v(p, "teksty")?
            .as_array()
            .ok_or_else(|| traceback("TypeError", "'teksty' object is not iterable"))?;
        for x in teksty {
            let a = pole_v(x, "a")?
                .as_f64()
                .ok_or_else(|| traceback("TypeError", "a nie jest liczbą"))?;
            let seen = pole_v(x, "seen")?
                .as_str()
                .ok_or_else(|| traceback("TypeError", "seen nie jest napisem"))?;
            let full = pole_v(x, "full")?
                .as_str()
                .ok_or_else(|| traceback("TypeError", "full nie jest napisem"))?;
            if a >= 0.6 && seen.chars().count() as f64 >= full.chars().count() as f64 * 0.98 && jpgs.contains_key(&i) {
                let id =
                    pm::IdTekstu::z_value(pole_v(x, "id")?).ok_or_else(|| traceback("TypeError", "zły id tekstu"))?;
                chwile.entry(id).or_default().push((i, x.clone()));
            }
        }
    }
    type GrupyChwil = BTreeMap<usize, Vec<(pm::IdTekstu, (f64, f64, f64, f64))>>;
    let mut grupy: GrupyChwil = BTreeMap::new();
    for (tid, lista) in &chwile {
        let (i, x) = &lista[lista.len() / 2];
        let bbox = (
            pole_v(x, "x0")?
                .as_f64()
                .ok_or_else(|| traceback("TypeError", "x0 nie jest liczbą"))?,
            pole_v(x, "y0")?
                .as_f64()
                .ok_or_else(|| traceback("TypeError", "y0 nie jest liczbą"))?,
            pole_v(x, "x1")?
                .as_f64()
                .ok_or_else(|| traceback("TypeError", "x1 nie jest liczbą"))?,
            pole_v(x, "y1")?
                .as_f64()
                .ok_or_else(|| traceback("TypeError", "y1 nie jest liczbą"))?,
        );
        grupy.entry(*i).or_default().push((tid.clone(), bbox));
    }
    let mut tla: HashMap<pm::IdTekstu, pm::Tlo> = HashMap::new();
    let klucze: Vec<usize> = grupy.keys().copied().collect();
    for chunk in klucze.chunks(8) {
        let mut dane: Vec<Vec<u8>> = Vec::with_capacity(chunk.len());
        let mut indeksy: Vec<usize> = Vec::with_capacity(chunk.len());
        for i in chunk {
            if let Some(d) = jpgs.remove(i) {
                dane.push(d);
                indeksy.push(*i);
            }
        }
        if dane.is_empty() {
            continue;
        }
        let obrazy = pm::dekoduj_jpegi_wsadowo(&dane)?;
        for (img, idx) in obrazy.iter().zip(indeksy.iter()) {
            if let Some(lista) = grupy.get(idx) {
                let chwila = probki[*idx].get("t").and_then(Value::as_f64).unwrap_or(0.0);
                for (tid, bbox) in lista {
                    if let Some((r, g, b)) = pm::tlo_wokol_obraz(img, *bbox, 1.0) {
                        tla.insert(
                            tid.clone(),
                            pm::Tlo {
                                kolor: [r, g, b],
                                chwila,
                            },
                        );
                    }
                }
            }
        }
    }
    let dlugosc_val = pole_v(ustawienia, "dlugosc")?.clone();
    let dlugosc = dlugosc_val.as_f64().unwrap_or(0.0);
    let platforma: Option<&str> = match ustawienia.get("platforma") {
        Some(Value::String(s)) => Some(s.as_str()),
        _ => None,
    };
    let jezyk = ustawienia.get("jezyk").and_then(Value::as_str).unwrap_or("pl");
    let napisy = ustawienia.get("napisy").is_some_and(fjson::prawdziwa);
    let mut ust = pm::analiza(probki.as_slice(), dlugosc, hz, platforma, jezyk, Some(&tla), napisy);
    if ustawienia.get("fakty").is_some_and(fjson::prawdziwa) {
        let fobj = pole_v(ustawienia, "fakty")?;
        let plik = pole_v(fobj, "plik")?
            .as_str()
            .ok_or_else(|| traceback("TypeError", "plik faktów nie jest napisem"))?;
        let tekst = czytaj_tekst_py(Path::new(plik))?;
        let fakty = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
        ust.extend(pm::liczby_ekranu(probki.as_slice(), hz, &fakty));
    }
    let mut teksty_rodzin: IndexMap<String, Vec<String>> = IndexMap::new();
    for p in probki.iter() {
        let teksty = pole_v(p, "teksty")?
            .as_array()
            .ok_or_else(|| traceback("TypeError", "'teksty' object is not iterable"))?;
        for x in teksty {
            let family = pole_v(x, "family")?
                .as_str()
                .ok_or_else(|| traceback("TypeError", "family nie jest napisem"))?;
            let full = pole_v(x, "full")?
                .as_str()
                .ok_or_else(|| traceback("TypeError", "full nie jest napisem"))?;
            teksty_rodzin
                .entry(pierwsza_rodzina(family))
                .or_default()
                .push(full.to_owned());
        }
    }
    let brak = pole_v(czcionki, "brak")?.as_array().cloned().unwrap_or_default();
    let bledne = pole_v(czcionki, "bledne")?.as_array().cloned().unwrap_or_default();
    let mut wszystkie = brak.clone();
    for b in bledne {
        if !brak.contains(&b) {
            wszystkie.push(b);
        }
    }
    for r_val in &wszystkie {
        let r = fjson::tekst_pythona(r_val);
        let przyklad = teksty_rodzin
            .get(&r)
            .and_then(|v| v.first())
            .map(|s| skroc_znaki(s, 40))
            .unwrap_or_default();
        let mut m = Map::new();
        m.insert("kod".to_owned(), Value::String("czcionka_zastepcza".to_owned()));
        m.insert("waga".to_owned(), Value::String("blad".to_owned()));
        m.insert(
            "opis".to_owned(),
            Value::String(format!(
                "krój „{r}” niedostępny (np. „{przyklad}”): render użyje zastępczego"
            )),
        );
        m.insert(
            "poprawka".to_owned(),
            Value::String(
                "dołącz plik kroju obok strony (@font-face, lokalnie) albo użyj kroju z brand kitu".to_owned(),
            ),
        );
        m.insert("od".to_owned(), f64_value(0.0));
        m.insert("do".to_owned(), dlugosc_val.clone());
        m.insert("tekst".to_owned(), Value::String(przyklad));
        ust.push(Value::Object(m));
    }
    for e in bledy_js.iter().take(5) {
        let mut m = Map::new();
        m.insert("kod".to_owned(), Value::String("blad_js".to_owned()));
        m.insert("waga".to_owned(), Value::String("blad".to_owned()));
        m.insert(
            "opis".to_owned(),
            Value::String(format!("błąd JavaScript: {}", skroc_znaki(e, 160))),
        );
        m.insert(
            "poprawka".to_owned(),
            Value::String("napraw skrypt animacji".to_owned()),
        );
        m.insert("od".to_owned(), f64_value(0.0));
        m.insert("do".to_owned(), dlugosc_val.clone());
        ust.push(Value::Object(m));
    }
    for z in zasoby.iter().take(8) {
        let mut m = Map::new();
        m.insert("kod".to_owned(), Value::String("zasob".to_owned()));
        m.insert("waga".to_owned(), Value::String("blad".to_owned()));
        m.insert(
            "opis".to_owned(),
            Value::String(format!("nie wczytano: {}", skroc_znaki(z, 160))),
        );
        m.insert(
            "poprawka".to_owned(),
            Value::String("plik lokalnie obok strony, bez CDN".to_owned()),
        );
        m.insert("od".to_owned(), f64_value(0.0));
        m.insert("do".to_owned(), dlugosc_val.clone());
        ust.push(Value::Object(m));
    }
    pm::zastosuj_wyjatki(&mut ust, wyjatki_);
    let odcisk = pm::odcisk(anim, ustawienia)?;
    let mut ids: HashSet<pm::IdTekstu> = HashSet::new();
    for p in probki.iter() {
        let teksty = pole_v(p, "teksty")?
            .as_array()
            .ok_or_else(|| traceback("TypeError", "'teksty' object is not iterable"))?;
        for x in teksty {
            if let Some(id) = pm::IdTekstu::z_value(pole_v(x, "id")?) {
                ids.insert(id);
            }
        }
    }
    let mut raport = Map::new();
    raport.insert("plik".to_owned(), Value::String(edytor::as_posix(anim)));
    raport.insert(
        "kiedy".to_owned(),
        Value::String(chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()),
    );
    raport.insert("ustawienia".to_owned(), ustawienia.clone());
    raport.insert("odcisk".to_owned(), Value::String(odcisk));
    raport.insert(
        "rozmiar".to_owned(),
        Value::Array(vec![Value::from(rozmiar.0), Value::from(rozmiar.1)]),
    );
    let mut pokrycie = Map::new();
    pokrycie.insert("tryb".to_owned(), Value::String(tryb.to_owned()));
    pokrycie.insert("hz".to_owned(), f64_value(hz));
    pokrycie.insert("probek".to_owned(), Value::from(probki.len() as i64));
    pokrycie.insert("od".to_owned(), f64_value(0.0));
    pokrycie.insert("do".to_owned(), dlugosc_val.clone());
    pokrycie.insert("pelne".to_owned(), Value::Bool(tryb == "pelny"));
    raport_insert_pokrycie(&mut raport, pokrycie);
    raport.insert("teksty".to_owned(), Value::from(ids.len() as i64));
    raport.insert("czcionki_brak".to_owned(), Value::Array(brak));
    raport.insert("wyjatki".to_owned(), Value::Array(wyjatki_.to_vec()));
    raport.insert("ustalenia".to_owned(), Value::Array(ust.clone()));
    raport.insert("werdykt".to_owned(), pm::werdykt(&ust));
    Ok(Value::Object(raport))
}

fn raport_insert_pokrycie(raport: &mut Map<String, Value>, pokrycie: Map<String, Value>) {
    raport.insert("pokrycie".to_owned(), Value::Object(pokrycie));
}

// ---------------------------------------------------------------- CLI

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/html_wideo.json")).expect("schemat html_wideo.json"));

fn pole_opt_string(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    pola.get(klucz).and_then(Value::as_str).map(str::to_owned)
}

fn html_opts(pola: &Map<String, Value>) -> Result<Opcje, BladSkryptu> {
    let query = match pola.get("query").and_then(Value::as_str) {
        Some(q) if !q.is_empty() => {
            let mut m = Map::new();
            for (k, v) in parse_qsl_py(q, false) {
                m.insert(k, Value::String(v));
            }
            Some(m)
        }
        _ => None,
    };
    let flagi = Flagi {
        param: pole_opt_string(pola, "param"),
        jednostka: pole_opt_string(pola, "jednostka"),
        gotowe: pole_opt_string(pola, "gotowe"),
        seek: pole_opt_string(pola, "seek"),
        selektor: pole_opt_string(pola, "selektor"),
        query,
        serwer: pola.get("serwer").and_then(Value::as_bool).filter(|b| *b),
    };
    resolve_opts(pola.get("preset").and_then(Value::as_str), flagi)
}

fn raport_path(zrodlo: &str, raport: Option<&str>) -> PathBuf {
    match raport.filter(|s| !s.is_empty()) {
        Some(r) => PathBuf::from(r),
        None => rodzic_albo_kropka(&edytor::resolve_sciezki(Path::new(zrodlo))).join("pomiar.json"),
    }
}

fn cmd_aktualny(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let zrodlo = pola
        .get("zrodlo")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", system::repr_napisu("zrodlo")))?
        .to_owned();
    let raport_arg = pola.get("raport").and_then(Value::as_str);
    let rp = raport_path(&zrodlo, raport_arg);
    if !rp.is_file() {
        println!(
            "✗ brak raportu {}: jarvo skrypt html_wideo pomiar {} --dlugosc …",
            edytor::tekst_sciezki(&rp),
            zrodlo
        );
        return Ok(1);
    }
    let tekst = czytaj_tekst_py(&rp)?;
    let dane = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
    let powody = pm::aktualnosc(&edytor::resolve_sciezki(Path::new(&zrodlo)), &dane)?;
    if powody.is_empty() {
        println!("✓ raport pomiaru pełny, aktualny i bez błędów");
        Ok(0)
    } else {
        println!("✗ {}", powody.join("\n✗ "));
        Ok(1)
    }
}

fn cmd_pomiar(pola: &Map<String, Value>, o: &Opcje, size: (i64, i64)) -> Result<i32, BladSkryptu> {
    let zrodlo = pola
        .get("zrodlo")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", system::repr_napisu("zrodlo")))?
        .to_owned();
    if zrodlo.contains("://") {
        return Err(BladSkryptu::SystemExit(
            "pomiar: podaj plik .html animacji (odcisk liczymy z plików na dysku)".to_owned(),
        ));
    }
    let anim = edytor::resolve_sciezki(Path::new(&zrodlo));
    let tryb = pola.get("tryb").and_then(Value::as_str).unwrap_or("pelny");
    let hz = match tryb {
        "pelny" => 10.0,
        "szybki" => 4.0,
        other => return Err(traceback("KeyError", system::repr_napisu(other))),
    };
    let wyjatek_lista: Vec<String> = pola
        .get("wyjatek")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|v| v.as_str().unwrap_or("").to_owned()).collect())
        .unwrap_or_default();
    let wyj = pm::wyjatki(&wyjatek_lista)?;
    let fakty = if let Some(f) = pola.get("fakty").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        let sciezka = edytor::resolve_sciezki(Path::new(f));
        pm::fakty_info(Some(sciezka.as_path()))?
    } else {
        let katalog = rodzic_albo_kropka(&anim);
        let znaleziony = wl::znajdz_fakty([katalog.as_path()]);
        pm::fakty_info(znaleziony.as_deref())?
    };
    let napisy_arg = pola.get("napisy").and_then(Value::as_str).unwrap_or("auto");
    let napisy = napisy_arg == "tak" || (napisy_arg == "auto" && pm::napisy_auto(&rodzic_albo_kropka(&anim)));
    let dlugosc = pola
        .get("dlugosc")
        .and_then(Value::as_f64)
        .ok_or_else(|| traceback("KeyError", system::repr_napisu("dlugosc")))?;
    let rozmiar_arg = pola
        .get("rozmiar")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut ustawienia = Map::new();
    ustawienia.insert("dlugosc".to_owned(), f64_value(dlugosc));
    ustawienia.insert(
        "rozmiar".to_owned(),
        rozmiar_arg.clone().map_or(Value::Null, Value::String),
    );
    ustawienia.insert(
        "preset".to_owned(),
        pola.get("preset")
            .and_then(Value::as_str)
            .map_or(Value::Null, |s| Value::String(s.to_owned())),
    );
    ustawienia.insert("query".to_owned(), Value::Object(o.query.clone()));
    ustawienia.insert(
        "platforma".to_owned(),
        pola.get("platforma")
            .and_then(Value::as_str)
            .map_or(Value::Null, |s| Value::String(s.to_owned())),
    );
    ustawienia.insert(
        "jezyk".to_owned(),
        Value::String(pola.get("jezyk").and_then(Value::as_str).unwrap_or("pl").to_owned()),
    );
    if napisy {
        ustawienia.insert("napisy".to_owned(), Value::Bool(true));
    }
    if let Some(f) = fakty
        && fjson::prawdziwa(&f)
    {
        ustawienia.insert("fakty".to_owned(), f);
    }
    let ustawienia_val = Value::Object(ustawienia);
    let size_explicit = rozmiar_arg.is_some();
    let czekaj = pola.get("czekaj").and_then(Value::as_i64).unwrap_or(0);
    let mut wynik = zmierz(
        &edytor::tekst_sciezki(&anim),
        o,
        dlugosc,
        hz,
        size,
        size_explicit,
        czekaj,
    )?;
    let raport = raport_pomiaru(&anim, &mut wynik, &ustawienia_val, tryb, hz, &wyj)?;
    let out = raport_path(&zrodlo, pola.get("json").and_then(Value::as_str));
    utworz_katalogi(&out)?;
    zapisz_tekst_py(&out, &fjson::dumps(&raport, false, false, Some(1)))?;
    let md = edytor::z_nazwa(&out, &format!("{}.md", edytor::rdzen_sciezki(&out)));
    zapisz_tekst_py(&md, &pm::podsumowanie_md(&raport))?;
    let w = pole_v(&raport, "werdykt")?;
    let ok = w.get("ok").is_some_and(fjson::prawdziwa);
    let bledy = w
        .get("bledy")
        .map(fjson::tekst_pythona)
        .unwrap_or_else(|| "?".to_owned());
    let ostrzezenia = w
        .get("ostrzezenia")
        .map(fjson::tekst_pythona)
        .unwrap_or_else(|| "?".to_owned());
    let wyjatki_n = w
        .get("wyjatki")
        .map(fjson::tekst_pythona)
        .unwrap_or_else(|| "?".to_owned());
    let probek = raport
        .get("pokrycie")
        .and_then(|p| p.get("probek"))
        .map(fjson::tekst_pythona)
        .unwrap_or_else(|| "?".to_owned());
    let teksty_n = raport
        .get("teksty")
        .map(fjson::tekst_pythona)
        .unwrap_or_else(|| "?".to_owned());
    println!(
        "{} pomiar {}: błędy {bledy}, ostrzeżenia {ostrzezenia}, wyjątki {wyjatki_n} · {probek} próbek, {teksty_n} tekstów → {}",
        if ok { "✓" } else { "✗" },
        edytor::nazwa_sciezki(&anim),
        edytor::tekst_sciezki(&out)
    );
    let mut ustalenia = raport
        .get("ustalenia")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    ustalenia.sort_by(|a, b| {
        let wa = a.get("waga").and_then(Value::as_str).unwrap_or("");
        let wb = b.get("waga").and_then(Value::as_str).unwrap_or("");
        (wa != "blad").cmp(&(wb != "blad")).then_with(|| {
            let oa = a.get("od").and_then(Value::as_f64).unwrap_or(0.0);
            let ob = b.get("od").and_then(Value::as_f64).unwrap_or(0.0);
            oa.total_cmp(&ob)
        })
    });
    for u in ustalenia.iter().take(12) {
        if u.get("wyjatek").is_some_and(fjson::prawdziwa) {
            continue;
        }
        let waga = u.get("waga").and_then(Value::as_str).unwrap_or("");
        let od = u.get("od").and_then(Value::as_f64).unwrap_or(0.0);
        let do_ = u.get("do").and_then(Value::as_f64).unwrap_or(0.0);
        let kod = u.get("kod").and_then(Value::as_str).unwrap_or("");
        let opis = u.get("opis").and_then(Value::as_str).unwrap_or("");
        println!(
            "  {} {od:.1}–{do_:.1} s {kod}: {opis}",
            if waga == "blad" { "✗" } else { "⚠" }
        );
    }
    Ok(if ok { 0 } else { 1 })
}

fn cmd_lottie(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let plik = pola
        .get("plik")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", system::repr_napisu("plik")))?
        .to_owned();
    let wyjscie = pola
        .get("wyjscie")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let klatki = pola
        .get("klatki")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if wyjscie.is_none() && klatki.is_none() {
        return Err(BladSkryptu::SystemExit(
            "lottie: podaj -o film.mp4 albo --klatki 0,45,89".to_owned(),
        ));
    }
    let out_arg = pola
        .get("out")
        .and_then(Value::as_str)
        .unwrap_or("out/wideo/klatki-lottie")
        .to_owned();
    let work = if klatki.is_some() {
        PathBuf::from(&out_arg)
    } else {
        wl::katalog_roboczy("jarvo-lottie-klatki-").map_err(BladSkryptu::from)?
    };
    let src = edytor::resolve_sciezki(Path::new(&plik));
    let frames_sel = match &klatki {
        Some(k) => Some(parse_times(k)?),
        None => None,
    };
    let fps = pola.get("fps").and_then(Value::as_f64);
    let alfa = pola.get("alfa").is_some_and(fjson::prawdziwa);
    let tlo = pola.get("tlo").and_then(Value::as_str).unwrap_or("#000000").to_owned();
    let skala = pola.get("skala").and_then(Value::as_f64).unwrap_or(1.0);
    let arkusz = pola
        .get("arkusz")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let rezultat: Result<Map<String, Value>, BladSkryptu> = (|| -> Result<Map<String, Value>, BladSkryptu> {
        let (frames, labels, info) = if wyjscie.is_some() {
            wl::z_miejscem_renderu("html_wideo lottie", 2.0, || {
                lottie_render(&src, frames_sel.as_deref(), fps, &work, alfa, &tlo, skala)
            })
        } else {
            lottie_render(&src, frames_sel.as_deref(), fps, &work, alfa, &tlo, skala)
        }?;
        let mut result = Map::new();
        result.insert("klatek".to_owned(), Value::from(frames.len() as i64));
        result.insert("fps_animacji".to_owned(), pole_v(&info, "fps")?.clone());
        result.insert(
            "rozmiar".to_owned(),
            Value::Array(vec![pole_v(&info, "w")?.clone(), pole_v(&info, "h")?.clone()]),
        );
        if let Some(ark) = &arkusz {
            let (pick, lab): (Vec<PathBuf>, Vec<String>) = if klatki.is_some() {
                (frames.clone(), labels.clone())
            } else {
                let step = (frames.len() / 12).max(1);
                (
                    frames.iter().step_by(step).cloned().collect(),
                    labels.iter().step_by(step).cloned().collect(),
                )
            };
            let sciezka = sheet(&pick, &lab, Path::new(ark), 1600)?;
            result.insert("arkusz".to_owned(), Value::String(edytor::as_posix(&sciezka)));
        }
        if let Some(wyj) = &wyjscie {
            let fps_enc = match fps {
                Some(f) if f != 0.0 => f,
                _ => pole_v(&info, "fps")?.as_f64().unwrap_or(0.0),
            };
            let out_film = encode(&work, fps_enc, Path::new(wyj), alfa)?;
            result.insert("film".to_owned(), Value::String(edytor::as_posix(&out_film)));
        }
        Ok(result)
    })();
    if klatki.is_none() {
        let _ = fs::remove_dir_all(&work);
    }
    let mut result = rezultat?;
    if klatki.is_some() {
        result.insert("katalog".to_owned(), Value::String(edytor::as_posix(&work)));
    }
    println!("{}", fjson::dumps(&Value::Object(result), false, false, None));
    Ok(0)
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    if cmd == "aktualny" {
        return cmd_aktualny(&pola);
    }
    ensure_playwright()?;
    if cmd == "lottie" {
        return cmd_lottie(&pola);
    }
    let o = html_opts(&pola)?;
    let rozmiar_s = pola.get("rozmiar").and_then(Value::as_str).filter(|s| !s.is_empty());
    let size = match rozmiar_s {
        Some(s) => parse_size(s)?,
        None => (1920, 1080),
    };
    if cmd == "pomiar" {
        return cmd_pomiar(&pola, &o, size);
    }
    let zrodlo = pola
        .get("zrodlo")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", system::repr_napisu("zrodlo")))?
        .to_owned();
    let fps = pola.get("fps").and_then(Value::as_f64).unwrap_or(30.0);
    let skala = pola.get("skala").and_then(Value::as_f64).unwrap_or(1.0);
    let alfa = pola.get("alfa").is_some_and(fjson::prawdziwa);
    let czekaj = pola.get("czekaj").and_then(Value::as_i64).unwrap_or(0);
    let od = pola.get("od").and_then(Value::as_f64).unwrap_or(0.0);
    let size_explicit = rozmiar_s.is_some();
    if cmd == "klatki" {
        let czasy = pola
            .get("czasy")
            .and_then(Value::as_str)
            .ok_or_else(|| traceback("KeyError", system::repr_napisu("czasy")))?;
        let times: Vec<f64> = parse_times(czasy)?
            .into_iter()
            .map(|t| edytor::zaokraglij(od + t, 6))
            .collect();
        let names: Vec<String> = times.iter().map(|t| format!("t{t:08.3}.png")).collect();
        let out_arg = pola.get("out").and_then(Value::as_str).unwrap_or("out/wideo/klatki");
        let frames = capture(
            &zrodlo,
            &times,
            &names,
            Path::new(out_arg),
            &o,
            fps,
            size,
            size_explicit,
            skala,
            alfa,
            czekaj,
        )?;
        let mut result = Map::new();
        result.insert(
            "klatki".to_owned(),
            Value::Array(frames.iter().map(|f| Value::String(edytor::as_posix(f))).collect()),
        );
        if let Some(ark) = pola.get("arkusz").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            let labels: Vec<String> = times.iter().map(|t| format!("t={}s", edytor::py_g(*t))).collect();
            let sciezka = sheet(&frames, &labels, Path::new(ark), 1600)?;
            result.insert("arkusz".to_owned(), Value::String(edytor::as_posix(&sciezka)));
        }
        println!("{}", fjson::dumps(&Value::Object(result), false, false, None));
        return Ok(0);
    }
    if cmd == "wideo" {
        let dlugosc = pola
            .get("dlugosc")
            .and_then(Value::as_f64)
            .ok_or_else(|| traceback("KeyError", system::repr_napisu("dlugosc")))?;
        let wyjscie = pola
            .get("wyjscie")
            .and_then(Value::as_str)
            .ok_or_else(|| traceback("KeyError", system::repr_napisu("wyjscie")))?
            .to_owned();
        let arkusz = pola
            .get("arkusz")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let zostaw_klatki = pola.get("zostaw_klatki").is_some_and(fjson::prawdziwa);
        let subklatki = pola.get("subklatki").and_then(Value::as_i64).unwrap_or(1);
        let n = subklatki.max(1);
        let rownolegle = pola.get("rownolegle").and_then(Value::as_i64);
        let times: Vec<f64> = frame_times(dlugosc, fps)
            .into_iter()
            .map(|t| edytor::zaokraglij(od + t, 6))
            .collect();
        let work = wl::katalog_roboczy("jarvo-html-klatki-").map_err(BladSkryptu::from)?;
        let przegladarki = ile_przegladarek(times.len() as i64 * n, rownolegle, None, None);
        let rezultat: Result<Map<String, Value>, BladSkryptu> = (|| -> Result<Map<String, Value>, BladSkryptu> {
            let mut o = o.clone();
            let wolne = disk_usage_free(&work)?;
            if !zrzut_na_dysk(times.len() as i64 * (n + if n > 1 { 1 } else { 0 }), size, skala, wolne)? {
                o.zrzut_lekki = true;
                eprintln!(
                    "ℹ mało miejsca na dysku: klatki zwykłym zrzutem (pliki o połowę mniejsze, render ok. 3× wolniejszy)"
                );
            }
            let (frames, out_film) = wl::z_miejscem_renderu(
                "html_wideo wideo",
                2.0,
                || -> Result<(Vec<PathBuf>, PathBuf), BladSkryptu> {
                    let frames: Vec<PathBuf> = if n == 1 {
                        let names: Vec<String> = (0..times.len()).map(|i| format!("f{i:05}.png")).collect();
                        capture_rownolegle(
                            &zrodlo,
                            &times,
                            &names,
                            &work,
                            &o,
                            fps,
                            size,
                            size_explicit,
                            skala,
                            alfa,
                            czekaj,
                            przegladarki,
                        )?
                    } else {
                        let sub_times = subframe_times(&times, fps, n);
                        let names: Vec<String> = (0..sub_times.len()).map(|i| format!("s{i:06}.png")).collect();
                        let subs = capture_rownolegle(
                            &zrodlo,
                            &sub_times,
                            &names,
                            &work.join("sub"),
                            &o,
                            fps,
                            size,
                            size_explicit,
                            skala,
                            alfa,
                            czekaj,
                            przegladarki,
                        )?;
                        let mut frames2 = Vec::with_capacity(times.len());
                        for i in 0..times.len() {
                            let start = i * n as usize;
                            let end = (start + n as usize).min(subs.len());
                            let dest = work.join(format!("f{i:05}.png"));
                            frames2.push(blend(&subs[start..end], &dest, alfa)?);
                        }
                        frames2
                    };
                    let out = encode(&work, fps, Path::new(&wyjscie), alfa)?;
                    Ok((frames, out))
                },
            )?;
            let mut result = Map::new();
            result.insert("film".to_owned(), Value::String(edytor::as_posix(&out_film)));
            result.insert("klatek".to_owned(), Value::from(frames.len() as i64));
            result.insert("fps".to_owned(), f64_value(fps));
            result.insert("przegladarki".to_owned(), Value::from(przegladarki));
            if n > 1 {
                result.insert("subklatki".to_owned(), Value::from(n));
            }
            if let Some(ark) = &arkusz {
                let step = (frames.len() / 12).max(1);
                let pick: Vec<PathBuf> = frames.iter().step_by(step).cloned().collect();
                let lab: Vec<String> = times.iter().step_by(step).map(|t| format!("t={t:.2}s")).collect();
                let sciezka = sheet(&pick, &lab, Path::new(ark), 1600)?;
                result.insert("arkusz".to_owned(), Value::String(edytor::as_posix(&sciezka)));
            }
            Ok(result)
        })();
        let gotowe = rezultat.is_ok();
        if !(gotowe && zostaw_klatki) {
            let _ = fs::remove_dir_all(&work);
        }
        let mut result = rezultat?;
        if zostaw_klatki {
            result.insert("katalog_klatek".to_owned(), Value::String(edytor::as_posix(&work)));
        }
        println!("{}", fjson::dumps(&Value::Object(result), false, false, None));
        if !zrodlo.contains("://") {
            let rp = raport_path(&zrodlo, None);
            let powody = if rp.is_file() {
                let tekst = czytaj_tekst_py(&rp)?;
                let raport = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
                pm::aktualnosc(Path::new(&zrodlo), &raport)?
            } else {
                vec!["brak raportu".to_owned()]
            };
            if !powody.is_empty() {
                eprintln!(
                    "⚠ pomiar animacji przed oddaniem: {} (jarvo skrypt html_wideo pomiar {} --dlugosc {} …)",
                    powody.join("; "),
                    zrodlo,
                    edytor::py_g(dlugosc)
                );
            }
        }
        return Ok(0);
    }
    Err(traceback("KeyError", system::repr_napisu(&cmd)))
}

/// Uruchamia `jarvo skrypt html_wideo` z argumentami `argv` (bez nazwy skryptu).
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn wczytaj_rgb_czyta_jpg_i_webp_z_wymiarami_obrazu() {
        if crate::testowe::bez_ffmpeg() {
            return;
        }
        let t = crate::testowe::Katalog::nowy();
        for nazwa in ["zdjecie.jpg", "zdjecie.webp"] {
            let plik = t.sciezka().join(nazwa);
            crate::testowe::lavfi("color=red:s=30x20", &["-frames:v", "1"], &plik);
            let (w, h, rgb) = wczytaj_rgb(&plik).unwrap_or_else(|b| panic!("{nazwa}: {b:?}"));
            assert_eq!((w, h, rgb.len()), (30, 20, 30 * 20 * 3), "{nazwa}");
            assert!(rgb[0] > 200 && rgb[1] < 60 && rgb[2] < 60, "{nazwa}: {:?}", &rgb[..3]);
        }
    }
}
