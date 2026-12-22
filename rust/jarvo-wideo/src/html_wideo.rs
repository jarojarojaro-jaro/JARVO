//! `html_wideo.py`: animacja HTML albo Lottie → klatki, arkusz do oceny, wideo i pomiar animacji.
//!
//! Port 1:1 bez Pythona i PyO3: przeglądarka przez wspólny sterownik Node + Playwright (`przegladarka.rs`),
//! lokalny serwer HTTP na 127.0.0.1, pomiar przez `pomiar.rs`, arkusze i klatki natywnie (PNG/JPEG bez Pillow).

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{json, Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor;
use crate::jpeg;
use crate::narzedzia;
use crate::pomiar;
use crate::przegladarka::Sesja;
use crate::util;
use crate::wideo_lib as wl;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/html_wideo.json")).expect("schemat html_wideo.json"));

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
const BROWSER_ARGS: [&str; 7] = [
    "--enable-webgl",
    "--ignore-gpu-blocklist",
    "--use-angle=swiftshader",
    "--enable-unsafe-swiftshader",
    "--disable-accelerated-2d-canvas",
    "--autoplay-policy=no-user-gesture-required",
    "--allow-file-access-from-files",
];
pub(crate) const RAF2: &str = "() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))";
pub(crate) const FONTS: &str = "() => (document.fonts ? document.fonts.ready.then(() => true) : true)";
const LOTTIE_ASSET_EXT: [&str; 11] = [
    ".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".ttf", ".otf", ".ttc", ".woff", ".woff2",
];
pub(crate) const TIMEOUT_MS: i64 = 60_000;
const KROK_GOTOWOSCI_MS: i64 = 500;
const PO_BLEDZIE_JS_MS: i64 = 3_000;

struct Preset {
    nazwa: &'static str,
    seek: Option<&'static str>,
    gotowe: Option<&'static str>,
    param: Option<&'static str>,
    jednostka: Option<&'static str>,
    selektor: Option<&'static str>,
    query: &'static [(&'static str, &'static str)],
    rozmiar_js: Option<&'static str>,
    serwer: bool,
    aliasy: Option<&'static str>,
    blad_startu: Option<&'static str>,
}

const PRESETS: [Preset; 7] = [
    Preset {
        nazwa: "jarvo",
        seek: Some("async (t) => { const r = window.__seek(t); if (r instanceof Promise) await r; }"),
        gotowe: Some("window.__ready === true"),
        param: None,
        jednostka: None,
        selektor: None,
        query: &[("render", "1")],
        rozmiar_js: Some("[window.__W || 1920, window.__H || 1080]"),
        serwer: true,
        aliasy: None,
        blad_startu: None,
    },
    Preset {
        nazwa: "iart",
        seek: None,
        gotowe: Some("window.__ready === true"),
        param: Some("t"),
        jednostka: Some("s"),
        selektor: None,
        query: &[],
        rozmiar_js: None,
        serwer: false,
        aliasy: None,
        blad_startu: None,
    },
    Preset {
        nazwa: "pixel2motion",
        seek: None,
        gotowe: Some("window.__p2mReady === true"),
        param: Some("t"),
        jednostka: Some("ms"),
        selektor: Some("#logo-root"),
        query: &[],
        rozmiar_js: None,
        serwer: false,
        aliasy: None,
        blad_startu: None,
    },
    Preset {
        nazwa: "bang",
        seek: Some(BANG_SEEK),
        gotowe: Some(
            "window.OPENER && window.OPENER.ready && (!window.OPENER.clipsReady || window.OPENER.clipsReady())",
        ),
        param: None,
        jednostka: None,
        selektor: None,
        query: &[("clean", "1")],
        rozmiar_js: Some("[window.OPENER.W || 1920, window.OPENER.H || 1080]"),
        serwer: false,
        aliasy: None,
        blad_startu: None,
    },
    Preset {
        nazwa: "mg",
        seek: Some(MG_SEEK),
        gotowe: Some("window.__ready === true"),
        param: None,
        jednostka: None,
        selektor: None,
        query: &[],
        rozmiar_js: Some("[(window.DEMO || {}).width || 1920, (window.DEMO || {}).height || 1080]"),
        serwer: true,
        aliasy: Some("mg"),
        blad_startu: None,
    },
    Preset {
        nazwa: "huashu",
        seek: Some("async (t) => { if (window.prepare) await window.prepare(t); window.renderFrame(t); }"),
        gotowe: Some("window.__ready === true"),
        param: None,
        jednostka: None,
        selektor: None,
        query: &[("render", "1")],
        rozmiar_js: Some("window.__size || [1920, 1080]"),
        serwer: true,
        aliasy: None,
        blad_startu: Some("window.__bootFailed"),
    },
    Preset {
        nazwa: "livepanel",
        seek: Some("(t) => { window.seek(t); }"),
        gotowe: Some("window.__ready === true"),
        param: None,
        jednostka: None,
        selektor: None,
        query: &[("manual", "1")],
        rozmiar_js: Some(
            "[parseInt(document.getElementById('stage').style.width) || 1200, parseInt(document.getElementById('stage').style.height) || 1500]",
        ),
        serwer: false,
        aliasy: None,
        blad_startu: None,
    },
];

#[derive(Clone)]
struct Opcje {
    param: String,
    jednostka: String,
    gotowe: Option<String>,
    seek: Option<String>,
    selektor: Option<String>,
    query: Vec<(String, String)>,
    rozmiar_js: Option<String>,
    serwer: bool,
    aliasy: Option<String>,
    blad_startu: Option<String>,
    zrzut_lekki: bool,
}

impl Opcje {
    fn domyslne() -> Self {
        Opcje {
            param: "t".to_owned(),
            jednostka: "s".to_owned(),
            gotowe: None,
            seek: None,
            selektor: None,
            query: Vec::new(),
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
    query: Option<Vec<(String, String)>>,
    serwer: Option<bool>,
}

// ---------------------------------------------------------------- czyste funkcje

fn blad_ff(e: Blad) -> BladSkryptu {
    match e {
        Blad::Komunikat {
            rodzaj: jarvo_rdzen::blad::Rodzaj::Runtime,
            tekst,
        } => traceback("wideo_lib.FFError", tekst),
        inne => BladSkryptu::from(inne),
    }
}

fn sciezka(s: &str) -> PathBuf {
    system::pathlib(OsStr::new(s))
}

pub(crate) fn resolve_path(s: &str) -> PathBuf {
    let p = sciezka(s);
    match fs::canonicalize(&p) {
        Ok(c) => c,
        Err(_) => {
            let abs = if p.is_absolute() {
                p.clone()
            } else {
                std::env::current_dir().unwrap_or_default().join(&p)
            };
            system::normpath(abs.as_os_str())
        }
    }
}

fn arg_str(pola: &Map<String, Value>, k: &str) -> Option<String> {
    pola.get(k).and_then(Value::as_str).map(str::to_owned)
}

fn arg_f64(pola: &Map<String, Value>, k: &str, dom: f64) -> f64 {
    pola.get(k).and_then(Value::as_f64).unwrap_or(dom)
}

fn arg_i64(pola: &Map<String, Value>, k: &str, dom: i64) -> i64 {
    pola.get(k)
        .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|u| u as i64)))
        .unwrap_or(dom)
}

fn arg_flaga(pola: &Map<String, Value>, k: &str) -> bool {
    pola.get(k).is_some_and(fjson::prawdziwa)
}

fn int_py(s: &str) -> Result<i64, BladSkryptu> {
    let t = s.trim();
    let (znak, cyfry) = if let Some(r) = t.strip_prefix('-') {
        (-1i64, r)
    } else if let Some(r) = t.strip_prefix('+') {
        (1i64, r)
    } else {
        (1i64, t)
    };
    let mut wynik: i64 = 0;
    let mut poprzedni_podkreslnik = false;
    let mut jest_cyfra = false;
    for z in cyfry.chars() {
        if z == '_' {
            if !jest_cyfra || poprzedni_podkreslnik {
                return Err(traceback(
                    "ValueError",
                    format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
                ));
            }
            poprzedni_podkreslnik = true;
            continue;
        }
        poprzedni_podkreslnik = false;
        let Some(cyfra) = z.to_digit(10) else {
            return Err(traceback(
                "ValueError",
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            ));
        };
        jest_cyfra = true;
        wynik = wynik
            .checked_mul(10)
            .and_then(|x| x.checked_add(cyfra as i64))
            .ok_or_else(|| traceback("ValueError", "int too large"))?;
    }
    if !jest_cyfra || poprzedni_podkreslnik {
        return Err(traceback(
            "ValueError",
            format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
        ));
    }
    Ok(wynik * znak)
}

fn int_z_value(v: &Value) -> i64 {
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .unwrap_or(0),
        Value::String(s) => int_py(s).unwrap_or(0),
        Value::Bool(b) => i64::from(*b),
        _ => 0,
    }
}

fn float_py(s: &str) -> Result<f64, BladSkryptu> {
    let t = s.trim();
    if let Ok(v) = t.parse::<f64>() {
        return Ok(v);
    }
    // Python przyjmuje podkreślenia między cyframi (1_000.5).
    let bez: String = t.chars().filter(|c| *c != '_').collect();
    bez.parse::<f64>().map_err(|_| {
        traceback(
            "ValueError",
            format!("could not convert string to float: {}", system::repr_napisu(s)),
        )
    })
}

fn parse_times(text: &str) -> Result<Vec<f64>, BladSkryptu> {
    let zamienione = text.replace(';', ",");
    let mut out = Vec::new();
    for x in zamienione.split(',') {
        if x.trim().is_empty() {
            continue;
        }
        out.push(float_py(x)?);
    }
    Ok(out)
}

fn parse_size(text: &str) -> Result<(i64, i64), BladSkryptu> {
    let male = text.to_lowercase();
    let (w, h) = match male.split_once('x') {
        Some((a, b)) => (a, b),
        None => (male.as_str(), ""),
    };
    Ok((int_py(w)?, int_py(h)?))
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn unquote_py(s: &str, plus: bool) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if plus && b == b'+' {
            out.push(b' ');
            i += 1;
        } else if b == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push(hi * 16 + lo);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn quote_py(s: &str, safe: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        let z = b as char;
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') || safe.as_bytes().contains(&b) {
            out.push(z);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn quote_plus_py(s: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        let z = b as char;
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') {
            out.push(z);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn parse_qsl_py(s: &str, keep_blank: bool) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for segment in s.split('&') {
        if segment.is_empty() {
            continue;
        }
        let (name, value) = match segment.split_once('=') {
            Some((a, b)) => (a, b),
            None => {
                if keep_blank {
                    (segment, "")
                } else {
                    continue;
                }
            }
        };
        if !value.is_empty() || keep_blank {
            pairs.push((unquote_py(name, true), unquote_py(value, true)));
        }
    }
    pairs
}

fn rozbij_url(s: &str) -> (String, String, String, String, String) {
    let s: String = s.chars().filter(|c| !matches!(c, '\t' | '\r' | '\n')).collect();
    let mut scheme = String::new();
    let mut rest: &str = &s;
    if let Some(pos) = rest.find(':') {
        let cand = &rest[..pos];
        let ok = !cand.is_empty()
            && cand.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && cand
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if ok {
            scheme = cand.to_ascii_lowercase();
            rest = &rest[pos + 1..];
        }
    }
    let mut netloc = String::new();
    if let Some(r) = rest.strip_prefix("//") {
        let end = r.find(['/', '?', '#']).unwrap_or(r.len());
        netloc = r[..end].to_owned();
        rest = &r[end..];
    }
    let (rest, fragment) = match rest.find('#') {
        Some(i) => (&rest[..i], rest[i + 1..].to_owned()),
        None => (rest, String::new()),
    };
    let (path, query) = match rest.find('?') {
        Some(i) => (rest[..i].to_owned(), rest[i + 1..].to_owned()),
        None => (rest.to_owned(), String::new()),
    };
    (scheme, netloc, path, query, fragment)
}

fn zloz_url(scheme: &str, netloc: &str, path: &str, query: &str, fragment: &str) -> String {
    let mut url = String::new();
    let uses_netloc = matches!(
        scheme,
        "" | "ftp" | "http" | "gopher" | "nntp" | "telnet" | "imap" | "wais" | "file" | "mms" | "https"
    );
    let mut p = path.to_owned();
    if !netloc.is_empty() || (!scheme.is_empty() && uses_netloc && !p.starts_with("//")) {
        if !p.is_empty() && !p.starts_with('/') {
            p = format!("/{p}");
        }
        url.push_str("//");
        url.push_str(netloc);
        url.push_str(&p);
    } else {
        url.push_str(&p);
    }
    if !scheme.is_empty() {
        url = format!("{scheme}:{url}");
    }
    if !query.is_empty() {
        url.push('?');
        url.push_str(query);
    }
    if !fragment.is_empty() {
        url.push('#');
        url.push_str(fragment);
    }
    url
}

pub(crate) fn path_to_uri(path: &Path) -> String {
    let abs = edytor::as_posix(path);
    let abs = if abs.starts_with('/') { abs } else { format!("/{abs}") };
    format!("file://{}", quote_py(&abs, "/"))
}

fn ustaw_w(mapa: &mut Vec<(String, String)>, klucz: String, wartosc: String) {
    if let Some(para) = mapa.iter_mut().find(|(k, _)| *k == klucz) {
        para.1 = wartosc;
    } else {
        mapa.push((klucz, wartosc));
    }
}

fn page_url(src: &str, query: &[(String, String)]) -> Result<String, BladSkryptu> {
    let base = if src.contains("://") {
        src.to_owned()
    } else {
        let path = sciezka(src);
        if !path.exists() {
            return Err(BladSkryptu::SystemExit(format!("brak pliku: {src}")));
        }
        let abs = resolve_path(src);
        path_to_uri(&abs)
    };
    let (scheme, netloc, path, istniejacy, fragment) = rozbij_url(&base);
    let mut pary = parse_qsl_py(&istniejacy, true);
    for (k, v) in query {
        ustaw_w(&mut pary, k.clone(), v.clone());
    }
    let zakodowane: Vec<String> = pary
        .iter()
        .map(|(k, v)| format!("{}={}", quote_plus_py(k), quote_plus_py(v)))
        .collect();
    Ok(zloz_url(&scheme, &netloc, &path, &zakodowane.join("&"), &fragment))
}

fn time_value(t: f64, unit: &str, fps: f64) -> String {
    if unit == "ms" {
        return format!("{}", (t * 1000.0).round_ties_even() as i64);
    }
    if unit == "klatka" {
        return format!("{}", (t * fps).round_ties_even() as i64);
    }
    let s = format!("{t:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() { "0".to_owned() } else { s.to_owned() }
}

fn frame_times(duration: f64, fps: f64) -> Vec<f64> {
    let n = ((duration * fps).round_ties_even() as i64).max(1);
    (0..n).map(|i| i as f64 / fps).collect()
}

fn subframe_times(times: &[f64], fps: f64, n: i64) -> Vec<f64> {
    let mut out = Vec::with_capacity(times.len() * n as usize);
    for t in times {
        for k in 0..n {
            out.push(t + k as f64 / (fps * n as f64));
        }
    }
    out
}

fn liczba_rdzeni() -> i64 {
    #[cfg(unix)]
    {
        // SAFETY: sysconf tylko czyta stałą systemową.
        let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
        if n > 0 { return n as i64; }
    }
    0
}

fn ile_przegladarek(klatek: i64, zadane: Option<i64>, rdzenie: Option<i64>, wolne_gb: Option<f64>) -> i64 {
    let zadane = match zadane {
        Some(z) if z != 0 => z,
        _ => {
            let rdzenie = rdzenie
                .filter(|r| *r != 0)
                .or_else(|| Some(liczba_rdzeni()).filter(|r| *r != 0))
                .unwrap_or(2);
            let wolne_gb = match wolne_gb {
                Some(w) => w,
                None => wl::wolna_pamiec().1,
            };
            4.min((rdzenie / 2).max(1)).min((wolne_gb as i64).max(1))
        }
    };
    let przez = if klatek / 24 == 0 { 1 } else { klatek / 24 };
    1.max(zadane.min(przez))
}

fn odcinki(times: &[f64], names: &[String], n: i64) -> Vec<(Vec<f64>, Vec<String>)> {
    let k = ((times.len() as i64 + n.max(1) - 1) / n.max(1)).max(1) as usize;
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < times.len() {
        let koniec = (i + k).min(times.len());
        out.push((times[i..koniec].to_vec(), names[i..koniec].to_vec()));
        i = koniec;
    }
    out
}

fn resolve_opts(preset: Option<&str>, f: Flagi) -> Result<Opcje, BladSkryptu> {
    if let Some(p) = preset
        && !PRESETS.iter().any(|x| x.nazwa == p)
    {
        let nazwy: Vec<&str> = PRESETS.iter().map(|x| x.nazwa).collect();
        return Err(BladSkryptu::SystemExit(format!(
            "nieznany preset {} ({})",
            system::repr_napisu(p),
            nazwy.join(" | ")
        )));
    }
    let mut o = Opcje::domyslne();
    if let Some(p) = preset.and_then(|p| PRESETS.iter().find(|x| x.nazwa == p)) {
        if let Some(s) = p.seek {
            o.seek = Some(s.to_owned());
        }
        if let Some(g) = p.gotowe {
            o.gotowe = Some(g.to_owned());
        }
        if let Some(x) = p.param {
            o.param = x.to_owned();
        }
        if let Some(x) = p.jednostka {
            o.jednostka = x.to_owned();
        }
        if let Some(x) = p.selektor {
            o.selektor = Some(x.to_owned());
        }
        if p.serwer {
            o.serwer = true;
        }
        if let Some(x) = p.aliasy {
            o.aliasy = Some(x.to_owned());
        }
        if let Some(x) = p.blad_startu {
            o.blad_startu = Some(x.to_owned());
        }
        if let Some(x) = p.rozmiar_js {
            o.rozmiar_js = Some(x.to_owned());
        }
        if !p.query.is_empty() {
            o.query = p
                .query
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
        }
    }
    if let Some(x) = f.param {
        o.param = x;
    }
    if let Some(x) = f.jednostka {
        o.jednostka = x;
    }
    if let Some(x) = f.gotowe {
        o.gotowe = Some(x);
    }
    if let Some(x) = f.seek {
        o.seek = Some(x);
    }
    if let Some(x) = f.selektor {
        o.selektor = Some(x);
    }
    if let Some(x) = f.serwer {
        o.serwer = x;
    }
    if let Some(q) = f.query {
        for (k, v) in q {
            ustaw_w(&mut o.query, k, v);
        }
    }
    Ok(o)
}

fn html_opts(pola: &Map<String, Value>) -> Result<Opcje, BladSkryptu> {
    let query = match arg_str(pola, "query") {
        Some(q) if !q.is_empty() => Some(parse_qsl_py(&q, false)),
        _ => None,
    };
    resolve_opts(
        arg_str(pola, "preset").as_deref(),
        Flagi {
            param: arg_str(pola, "param"),
            jednostka: arg_str(pola, "jednostka"),
            gotowe: arg_str(pola, "gotowe"),
            seek: arg_str(pola, "seek"),
            selektor: arg_str(pola, "selektor"),
            query,
            serwer: if arg_flaga(pola, "serwer") { Some(true) } else { None },
        },
    )
}

fn encode_cmd(pattern: &str, fps: f64, out: &Path, alfa: bool) -> Result<Vec<String>, BladSkryptu> {
    let mut head: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-y".to_owned(),
        "-framerate".to_owned(),
        edytor::py_g(fps),
        "-i".to_owned(),
        pattern.to_owned(),
    ];
    let ext = out
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .map(|s| format!(".{s}"))
        .unwrap_or_default();
    let out_s = edytor::tekst_sciezki(out);
    match ext.as_str() {
        ".mov" => {
            head.extend([
                "-c:v".to_owned(),
                "prores_ks".to_owned(),
                "-profile:v".to_owned(),
                if alfa { "4444" } else { "3" }.to_owned(),
                "-pix_fmt".to_owned(),
                if alfa { "yuva444p10le" } else { "yuv422p10le" }.to_owned(),
                out_s,
            ]);
            Ok(head)
        }
        ".webm" => {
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
                out_s,
            ]);
            Ok(head)
        }
        ".gif" => {
            head.extend([
                "-vf".to_owned(),
                "split[a][b];[a]palettegen=reserve_transparent=1[p];[b][p]paletteuse".to_owned(),
                out_s,
            ]);
            Ok(head)
        }
        ".mp4" => {
            if alfa {
                return Err(BladSkryptu::SystemExit(
                    "--alfa: MP4 (H.264) nie ma przezroczystości; użyj .mov (ProRes 4444) albo .webm".to_owned(),
                ));
            }
            let kod = wl::koder_wideo(18, "medium", true, None).map_err(BladSkryptu::from)?;
            let mut cmd: Vec<String> = vec!["ffmpeg".to_owned(), "-y".to_owned()];
            cmd.extend(kod.wejscie.clone());
            cmd.extend([
                "-framerate".to_owned(),
                edytor::py_g(fps),
                "-i".to_owned(),
                pattern.to_owned(),
                "-vf".to_owned(),
                kod.obraz(&format!("pad=ceil(iw/2)*2:ceil(ih/2)*2,{}", wl::TV_RANGE)),
            ]);
            cmd.extend(kod.wyjscie.clone());
            cmd.extend(["-movflags".to_owned(), "+faststart".to_owned(), out_s]);
            Ok(cmd)
        }
        inne => Err(BladSkryptu::SystemExit(format!(
            "nieobsługiwany format wyjścia {} (.mp4 | .mov | .webm | .gif)",
            system::repr_napisu(inne)
        ))),
    }
}

fn lottie_check(data: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let obj = data.as_object();
    for k in ["v", "fr", "ip", "op", "w", "h", "layers"] {
        if obj.and_then(|m| m.get(k)).is_none() {
            problems.push(format!("brak pola {}", system::repr_napisu(k)));
        }
    }
    if problems.is_empty() {
        let pole = |k: &str| obj.and_then(|m| m.get(k)).cloned().unwrap_or(Value::Null);
        if pole("layers").as_array().is_none_or(|a| a.is_empty()) {
            problems.push("pusta lista layers".to_owned());
        }
        let ip = pole("ip").as_f64().unwrap_or(0.0);
        let op = pole("op").as_f64().unwrap_or(0.0);
        if op <= ip {
            problems.push("op ≤ ip (animacja bez klatek)".to_owned());
        }
        if pole("fr").as_f64().unwrap_or(0.0) <= 0.0 {
            problems.push("fr ≤ 0".to_owned());
        }
    }
    problems
}

fn postep() -> bool {
    std::env::var("JARVO_HTML_POSTEP").ok().as_deref() == Some("1")
}

fn unikaty(lista: &[String]) -> Vec<String> {
    let mut widziane = HashSet::new();
    let mut out = Vec::new();
    for x in lista {
        if widziane.insert(x.clone()) {
            out.push(x.clone());
        }
    }
    out
}

// ---------------------------------------------------------------- przeglądarka

pub(crate) fn ensure_playwright() -> Result<String, BladSkryptu> {
    crate::projekt::ensure_playwright_komunikat("brak playwright w Pythonie")
}

fn aliasy(o: &Opcje) -> Vec<(String, PathBuf)> {
    if o.aliasy.as_deref() == Some("mg") {
        vec![
            (
                "/node_modules/".to_owned(),
                narzedzia::NODE.join("node_modules"),
            ),
            ("/assets/".to_owned(), narzedzia::MGSTYLES.join("assets")),
            ("/demos/".to_owned(), narzedzia::MGSTYLES.join("demos")),
        ]
    } else {
        Vec::new()
    }
}

pub(crate) fn oproznij_zdarzenia(sesja: &mut Sesja, errors: &mut Vec<String>, failed: &mut Vec<String>, pomiar_tryb: bool) {
    for ev in sesja.zdarzenia.drain(..) {
        let typ = ev.get("typ").and_then(Value::as_str).unwrap_or("");
        match typ {
            "pageerror" => {
                if let Some(t) = ev.get("text").and_then(Value::as_str) {
                    errors.push(t.to_owned());
                }
            }
            "response" => {
                let url = ev.get("url").and_then(Value::as_str).unwrap_or("");
                let status = ev.get("status").and_then(Value::as_i64).unwrap_or(0);
                if status >= 400 {
                    if !url.ends_with("/favicon.ico") {
                        let (_, _, path, _, _) = rozbij_url(url);
                        errors.push(format!("brak pliku {path} (HTTP {status})"));
                    }
                    if pomiar_tryb {
                        failed.push(format!("{url} (HTTP {status})"));
                    }
                }
            }
            "requestfailed" if pomiar_tryb => {
                let url = ev.get("url").and_then(Value::as_str).unwrap_or("");
                let failure = match ev.get("failure") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Null) | None => "None".to_owned(),
                    Some(inne) => fjson::tekst_pythona(inne),
                };
                failed.push(format!("{url} ({failure})"));
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn czekaj_gotowe(
    sesja: &mut Sesja,
    warunek: &str,
    errors: &mut Vec<String>,
    failed: &mut Vec<String>,
    blad_startu: Option<&str>,
    pomiar_tryb: bool,
) -> Result<(), BladSkryptu> {
    let krokow = TIMEOUT_MS / KROK_GOTOWOSCI_MS;
    let po_bledzie = PO_BLEDZIE_JS_MS / KROK_GOTOWOSCI_MS;
    let mut blad_w: Option<i64> = None;
    for n in 1..=krokow {
        if sesja.czekaj_funkcje(warunek, KROK_GOTOWOSCI_MS)? {
            oproznij_zdarzenia(sesja, errors, failed, pomiar_tryb);
            return Ok(());
        }
        oproznij_zdarzenia(sesja, errors, failed, pomiar_tryb);
        if let Some(bs) = blad_startu {
            let msg = sesja.ocen(&format!("() => {bs}"), Value::Null)?;
            oproznij_zdarzenia(sesja, errors, failed, pomiar_tryb);
            if fjson::prawdziwa(&msg) {
                let tekst: String = fjson::tekst_pythona(&msg).chars().take(400).collect();
                return Err(BladSkryptu::SystemExit(format!("strona nie wstała: {tekst}")));
            }
        }
        if blad_w.is_none() && errors.iter().any(|e| !e.starts_with("brak pliku ")) {
            blad_w = Some(n);
        }
        if n == krokow || blad_w.is_some_and(|bw| n - bw >= po_bledzie) {
            let powody = if errors.is_empty() {
                "bez błędów JS i brakujących plików".to_owned()
            } else {
                unikaty(errors)
                    .iter()
                    .map(|e| e.chars().take(200).collect::<String>())
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            let sek = n as f64 * KROK_GOTOWOSCI_MS as f64 / 1000.0;
            return Err(BladSkryptu::SystemExit(format!(
                "strona nie jest gotowa po {} s ({warunek}): {powody}",
                edytor::py_g(sek)
            )));
        }
    }
    unreachable!()
}

fn settle(
    sesja: &mut Sesja,
    o: &Opcje,
    errors: &mut Vec<String>,
    failed: &mut Vec<String>,
    pomiar_tryb: bool,
) -> Result<(), BladSkryptu> {
    if let Some(warunek) = &o.gotowe {
        czekaj_gotowe(sesja, warunek, errors, failed, o.blad_startu.as_deref(), pomiar_tryb)?;
    }
    sesja.ocen(FONTS, Value::Null)?;
    oproznij_zdarzenia(sesja, errors, failed, pomiar_tryb);
    sesja.ocen(RAF2, Value::Null)?;
    oproznij_zdarzenia(sesja, errors, failed, pomiar_tryb);
    Ok(())
}

pub(crate) fn otworz_sesje() -> Result<Sesja, BladSkryptu> {
    let exe = ensure_playwright()?;
    let env = wl::env_przegladarki(Some(&wl::env_krojow(None)?))?;
    let args: Vec<String> = BROWSER_ARGS.iter().map(|s| (*s).to_owned()).collect();
    Sesja::uruchom(&exe, &env, &args)
}

#[allow(clippy::too_many_arguments)]
fn capture(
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
    let mut errors: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    let mut serwer: Option<SerwerHttp> = None;
    let mut url_src = src.to_owned();
    if o.serwer && !src.contains("://") {
        let page_file = resolve_path(src);
        if !page_file.exists() {
            return Err(BladSkryptu::SystemExit(format!("brak pliku: {src}")));
        }
        let parent = page_file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let srv = SerwerHttp::nowy(parent, true, aliasy(o))?;
        let name = page_file
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        url_src = format!("http://127.0.0.1:{}/{}", srv.port, quote_py(&name, "/"));
        serwer = Some(srv);
    }
    let wynik = (|| -> Result<Vec<PathBuf>, BladSkryptu> {
        let mut sesja = otworz_sesje()?;
        let lekki = o.selektor.is_some() || alfa || o.zrzut_lekki;
        sesja.nowa_strona(size.0, size.1, scale, TIMEOUT_MS, !lekki)?;
        let szybki = !lekki && sesja.cdp;
        let mut frames: Vec<PathBuf> = Vec::new();
        if let Some(seek) = &o.seek {
            sesja.idz(&page_url(&url_src, &o.query)?)?;
            settle(&mut sesja, o, &mut errors, &mut failed, false)?;
            if let Some(rjs) = &o.rozmiar_js
                && !size_explicit
            {
                let w = sesja.ocen(&format!("() => {rjs}"), Value::Null)?;
                oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, false);
                let arr = w.as_array().cloned().unwrap_or_default();
                let ww = arr.first().map(int_z_value).unwrap_or(0);
                let hh = arr.get(1).map(int_z_value).unwrap_or(0);
                sesja.ustaw_viewport(ww, hh)?;
                sesja.ocen(RAF2, Value::Null)?;
                oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, false);
            }
        }
        for (t, name) in times.iter().zip(names.iter()) {
            if let Some(seek) = &o.seek {
                sesja.ocen(seek, json!(*t))?;
                oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, false);
                sesja.ocen(RAF2, Value::Null)?;
                oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, false);
            } else {
                let mut q = o.query.clone();
                ustaw_w(&mut q, o.param.clone(), time_value(*t, &o.jednostka, fps));
                sesja.idz(&page_url(&url_src, &q)?)?;
                settle(&mut sesja, o, &mut errors, &mut failed, false)?;
            }
            if wait_ms != 0 {
                sesja.czekaj_ms(wait_ms)?;
                oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, false);
            }
            let path = out_dir.join(name);
            if szybki {
                let _ = sesja.zrzut_cdp(&path)?;
            } else {
                sesja.zrzut(&path, o.selektor.as_deref(), alfa, None, None)?;
            }
            oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, false);
            frames.push(path);
            if postep() {
                println!("klatka");
                let _ = std::io::stdout().flush();
            }
        }
        sesja.zamknij();
        Ok(frames)
    })();
    drop(serwer);
    let frames = wynik?;
    for e in unikaty(&errors) {
        eprintln!("  ! strona: {}", e.chars().take(300).collect::<String>());
    }
    Ok(frames)
}

#[allow(clippy::too_many_arguments)]
fn capture_rownolegle(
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
    if kawalki.len() == 1 {
        return capture(
            src, times, names, out_dir, o, fps, size, size_explicit, scale, alfa, wait_ms,
        );
    }
    let wyniki: Vec<Result<Vec<PathBuf>, BladSkryptu>> = std::thread::scope(|s| {
        let uchwyty: Vec<_> = kawalki
            .iter()
            .map(|(t, nm)| {
                s.spawn(|| {
                    capture(
                        src,
                        t.as_slice(),
                        nm.as_slice(),
                        out_dir,
                        o,
                        fps,
                        size,
                        size_explicit,
                        scale,
                        alfa,
                        wait_ms,
                    )
                })
            })
            .collect();
        uchwyty
            .into_iter()
            .map(|u| u.join().unwrap_or_else(|_| Err(traceback("RuntimeError", "wątek padł"))))
            .collect()
    });
    let mut out = Vec::new();
    for w in wyniki {
        out.extend(w?);
    }
    Ok(out)
}

// ---------------------------------------------------------------- PNG (dekodowanie RGBA, kodowanie)

struct ObrazRgba {
    w: usize,
    h: usize,
    px: Vec<u8>,
    ma_alfe: bool,
}

fn dekoduj_png_rgba(dane: &[u8]) -> Result<ObrazRgba, BladSkryptu> {
    if dane.len() < 8 || dane[..8] != b"\x89PNG\r\n\x1a\n"[..] {
        return Err(traceback("OSError", "to nie jest PNG"));
    }
    let mut pos = 8usize;
    let mut width = 0usize;
    let mut height = 0usize;
    let mut bit_depth = 0u8;
    let mut color_type = 0u8;
    let mut idat: Vec<u8> = Vec::new();
    let mut plte: Vec<u8> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    while pos + 8 <= dane.len() {
        let len = u32::from_be_bytes([dane[pos], dane[pos + 1], dane[pos + 2], dane[pos + 3]]) as usize;
        let typ = &dane[pos + 4..pos + 8];
        let start = pos + 8;
        let end = start
            .checked_add(len)
            .ok_or_else(|| traceback("OSError", "uszkodzony PNG"))?;
        let end_crc = end
            .checked_add(4)
            .ok_or_else(|| traceback("OSError", "uszkodzony PNG"))?;
        if end_crc > dane.len() {
            return Err(traceback("OSError", "uszkodzony PNG"));
        }
        let data = &dane[start..end];
        if typ == &b"IHDR"[..] {
            if data.len() < 13 {
                return Err(traceback("OSError", "uszkodzony IHDR"));
            }
            width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
            height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;
            bit_depth = data[8];
            color_type = data[9];
            if data[10] != 0 || data[11] != 0 || data[12] != 0 {
                return Err(traceback("OSError", "nieobsługiwany PNG"));
            }
        } else if typ == &b"PLTE"[..] {
            plte = data.to_vec();
        } else if typ == &b"tRNS"[..] {
            trns = data.to_vec();
        } else if typ == &b"IDAT"[..] {
            idat.extend_from_slice(data);
        } else if typ == &b"IEND"[..] {
            break;
        }
        pos = end_crc;
    }
    if width == 0 || height == 0 || bit_depth != 8 || idat.is_empty() {
        return Err(traceback("OSError", "uszkodzony PNG"));
    }
    let channels = match color_type {
        0 => 1usize,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => return Err(traceback("OSError", "nieobsługiwany typ koloru PNG")),
    };
    let bpp = channels;
    let row_bytes = width * bpp;
    let expected = (row_bytes + 1) * height;
    let mut zlib = flate2::read::ZlibDecoder::new(&idat[..]);
    let mut raw = Vec::new();
    zlib.read_to_end(&mut raw)
        .map_err(|e| traceback("OSError", format!("zlib: {e}")))?;
    if raw.len() < expected {
        return Err(traceback("OSError", "za krótkie dane PNG"));
    }
    let mut prev = vec![0u8; row_bytes];
    let mut rgba = Vec::with_capacity(width * height * 4);
    let ma_alfe = matches!(color_type, 4 | 6) || !trns.is_empty();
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
                4 => {
                    let p = a as i32 + b as i32 - c as i32;
                    let pa = (p - a as i32).abs();
                    let pb = (p - b as i32).abs();
                    let pc = (p - c as i32).abs();
                    let pr = if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    };
                    x.wrapping_add(pr)
                }
                _ => return Err(traceback("OSError", "zły filtr PNG")),
            };
        }
        for x in 0..width {
            let o = x * bpp;
            match color_type {
                0 => {
                    let g = cur[o];
                    let a = trns.first().copied().filter(|_| g == 0).map_or(255, |_| 0);
                    rgba.extend([g, g, g, a]);
                }
                2 => {
                    let (r, g, b) = (cur[o], cur[o + 1], cur[o + 2]);
                    let a = if trns.len() >= 6
                        && u16::from_be_bytes([trns[0], trns[1]]) == r as u16
                        && u16::from_be_bytes([trns[2], trns[3]]) == g as u16
                        && u16::from_be_bytes([trns[4], trns[5]]) == b as u16
                    {
                        0
                    } else {
                        255
                    };
                    rgba.extend([r, g, b, a]);
                }
                3 => {
                    let idx = cur[o] as usize;
                    let p = idx * 3;
                    if p + 3 > plte.len() {
                        return Err(traceback("OSError", "zły indeks palety PNG"));
                    }
                    let a = trns.get(idx).copied().unwrap_or(255);
                    rgba.extend([plte[p], plte[p + 1], plte[p + 2], a]);
                }
                4 => {
                    let g = cur[o];
                    let a = cur[o + 1];
                    rgba.extend([g, g, g, a]);
                }
                6 => rgba.extend([cur[o], cur[o + 1], cur[o + 2], cur[o + 3]]),
                _ => unreachable!(),
            }
        }
        prev = cur;
    }
    Ok(ObrazRgba {
        w: width,
        h: height,
        px: rgba,
        ma_alfe,
    })
}

fn png_chunk(typ: &[u8; 4], dane: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(dane.len() + 12);
    out.extend((dane.len() as u32).to_be_bytes());
    out.extend(typ);
    out.extend(dane);
    let mut crc = flate2::Crc::new();
    crc.update(typ);
    crc.update(dane);
    out.extend(crc.sum().to_be_bytes());
    out
}

fn koduj_png(px: &[u8], w: usize, h: usize, alfa: bool) -> Vec<u8> {
    let kanaly = if alfa { 4 } else { 3 };
    let mut surowe = Vec::with_capacity((w * kanaly + 1) * h);
    for y in 0..h {
        surowe.push(0);
        for x in 0..w {
            let i = (y * w + x) * 4;
            surowe.extend_from_slice(&px[i..i + kanaly]);
        }
    }
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    let _ = enc.write_all(&surowe);
    let skompresowane = enc.finish().unwrap_or_default();
    let mut out = Vec::new();
    out.extend(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::new();
    ihdr.extend((w as u32).to_be_bytes());
    ihdr.extend((h as u32).to_be_bytes());
    ihdr.extend([8, if alfa { 6 } else { 2 }, 0, 0, 0]);
    out.extend(png_chunk(b"IHDR", &ihdr));
    out.extend(png_chunk(b"IDAT", &skompresowane));
    out.extend(png_chunk(b"IEND", &[]));
    out
}

// ---------------------------------------------------------------- serwer HTTP

struct KonfigSerwera {
    root: PathBuf,
    lib_root: Option<PathBuf>,
    jarvo_root: Option<PathBuf>,
    kroje_root: Option<PathBuf>,
    huashu_root: Option<PathBuf>,
    silnikjava_root: Option<PathBuf>,
    malarz_root: Option<PathBuf>,
    alias: Vec<(String, PathBuf)>,
}

struct SerwerHttp {
    port: u16,
    stop: Arc<AtomicBool>,
    watek: Option<JoinHandle<()>>,
}

impl SerwerHttp {
    fn nowy(root: PathBuf, lib: bool, alias: Vec<(String, PathBuf)>) -> Result<Self, BladSkryptu> {
        let cfg = if lib {
            KonfigSerwera {
                root: root.clone(),
                lib_root: Some(narzedzia::NODE.join("node_modules")),
                jarvo_root: Some(narzedzia::sync_jarvo_js()?),
                kroje_root: util::kroje_dir(),
                huashu_root: Some(narzedzia::HUASHU.join("scripts").join("engine")),
                silnikjava_root: Some(narzedzia::SILNIKJAVA.clone()),
                malarz_root: Some(narzedzia::MALARZ.clone()),
                alias,
            }
        } else {
            KonfigSerwera {
                root: root.clone(),
                lib_root: None,
                jarvo_root: None,
                kroje_root: None,
                huashu_root: None,
                silnikjava_root: None,
                malarz_root: None,
                alias,
            }
        };
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("127.0.0.1"))))?;
        let port = listener
            .local_addr()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("127.0.0.1"))))?
            .port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let cfg = Arc::new(cfg);
        let watek = std::thread::spawn(move || {
            for strumien in listener.incoming() {
                if stop2.load(Ordering::Relaxed) {
                    break;
                }
                if let Ok(mut s) = strumien {
                    let cfg = cfg.clone();
                    std::thread::spawn(move || {
                        let _ = obsluz_http(&mut s, &cfg);
                    });
                }
            }
        });
        Ok(SerwerHttp {
            port,
            stop,
            watek: Some(watek),
        })
    }
}

impl Drop for SerwerHttp {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(w) = self.watek.take() {
            let _ = w.join();
        }
    }
}

fn mime_dla(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "wasm" => "application/wasm",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/vnd.microsoft.icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "wav" => "audio/x-wav",
        "mp3" => "audio/mpeg",
        "txt" | "md" | "csv" => "text/plain",
        "xml" => "application/xml",
        _ => "application/octet-stream",
    }
}

fn bezpieczny_join(root: &Path, rel: &str) -> PathBuf {
    let mut p = root.to_path_buf();
    for cz in rel.split('/') {
        if cz.is_empty() || cz == "." {
            continue;
        }
        if cz == ".." {
            p.pop();
        } else {
            p.push(cz);
        }
    }
    if p.starts_with(root) {
        p
    } else {
        root.join("__poza_lib__")
    }
}

fn przetlumacz(sciezka_url: &str, cfg: &KonfigSerwera) -> PathBuf {
    let clean = unquote_py(sciezka_url, false);
    if let Some(lib_root) = &cfg.lib_root
        && let Some(rel0) = clean.strip_prefix("/_lib/")
    {
        let (root, rel) = if let Some(r) = rel0.strip_prefix("jarvo/") {
            (cfg.jarvo_root.clone().unwrap_or_else(|| lib_root.clone()), r)
        } else if let Some(r) = rel0.strip_prefix("kroje/") {
            (cfg.kroje_root.clone().unwrap_or_else(|| lib_root.clone()), r)
        } else if let Some(r) = rel0.strip_prefix("huashu/") {
            (cfg.huashu_root.clone().unwrap_or_else(|| lib_root.clone()), r)
        } else if let Some(r) = rel0.strip_prefix("silnikjava/") {
            (cfg.silnikjava_root.clone().unwrap_or_else(|| lib_root.clone()), r)
        } else if let Some(r) = rel0.strip_prefix("malarz/") {
            (cfg.malarz_root.clone().unwrap_or_else(|| lib_root.clone()), r)
        } else {
            (lib_root.clone(), rel0)
        };
        return bezpieczny_join(&root, rel);
    }
    for (prefiks, katalog) in &cfg.alias {
        if let Some(rel) = clean.strip_prefix(prefiks.as_str()) {
            return bezpieczny_join(katalog, rel);
        }
    }
    bezpieczny_join(&cfg.root, clean.trim_start_matches('/'))
}

fn obsluz_http(s: &mut TcpStream, cfg: &KonfigSerwera) -> std::io::Result<()> {
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = s.read(&mut tmp)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.windows(2).any(|w| w == b"\n\n") || buf.len() > 65536 {
            break;
        }
    }
    let tekst = String::from_utf8_lossy(&buf);
    let pierwsza = tekst.lines().next().unwrap_or("");
    let mut czesci = pierwsza.split_whitespace();
    let metoda = czesci.next().unwrap_or("");
    let cel = czesci.next().unwrap_or("/");
    let (sciezka_url, _) = match cel.split_once('?') {
        Some((a, b)) => (a, b),
        None => (cel, ""),
    };
    let mut path = przetlumacz(sciezka_url, cfg);
    if path.is_dir() {
        path = path.join("index.html");
    }
    let dane = fs::read(&path);
    let (status, cialo, typ) = match dane {
        Ok(d) => ("200 OK", d, mime_dla(&path)),
        Err(_) => ("404 Not Found", b"File not found".to_vec(), "text/plain"),
    };
    let naglowek = format!(
        "HTTP/1.0 {status}\r\nContent-Type: {typ}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        cialo.len()
    );
    s.write_all(naglowek.as_bytes())?;
    if metoda != "HEAD" {
        s.write_all(&cialo)?;
    }
    let _ = s.flush();
    Ok(())
}

// ---------------------------------------------------------------- arkusze i blend

#[allow(clippy::too_many_arguments)]
fn drawtext_filtr(
    font: &Path,
    plik_tekstu: &Path,
    rozmiar: i64,
    x: i64,
    y: i64,
) -> Result<String, BladSkryptu> {
    let sf = wl::sciezka_filtra(font).map_err(BladSkryptu::from)?;
    let st = wl::sciezka_filtra(plik_tekstu).map_err(BladSkryptu::from)?;
    Ok(format!(
        "drawtext=fontfile={sf}:textfile={st}:expansion=none:fontsize={rozmiar}:fontcolor=0xFFFFFF:x={x}:y={y}"
    ))
}

fn rysuj_etykiety(
    rgb: &mut [u8],
    w: usize,
    h: usize,
    etykiety: &[(i64, i64, String)],
    tmp: &Path,
) -> Result<(), BladSkryptu> {
    if etykiety.is_empty() {
        return Ok(());
    }
    let font = tmp.join("aileron-regular.ttf");
    if !font.is_file() {
        fs::write(&font, include_bytes_aileron()).map_err(|e| BladSkryptu::from(Blad::systemu(e, &font)))?;
    }
    let mut filtry: Vec<String> = Vec::new();
    for (i, (x, y, tekst)) in etykiety.iter().enumerate() {
        let plik = tmp.join(format!("etykieta-{i}.txt"));
        fs::write(&plik, tekst.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, &plik)))?;
        filtry.push(drawtext_filtr(&font, &plik, 10, *x, *y)?);
    }
    let raw = tmp.join("sheet-in.rgb");
    fs::write(&raw, rgb).map_err(|e| BladSkryptu::from(Blad::systemu(e, &raw)))?;
    let mut cmd: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-y".to_owned(),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "rgb24".to_owned(),
        "-s".to_owned(),
        format!("{w}x{h}"),
        "-i".to_owned(),
        edytor::tekst_sciezki(&raw),
        "-vf".to_owned(),
        filtry.join(","),
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "rgb24".to_owned(),
        "pipe:1".to_owned(),
    ];
    let wyjscie = Command::new(&cmd[0])
        .args(&cmd[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("ffmpeg"))))?;
    cmd.clear();
    if !wyjscie.status.success() || wyjscie.stdout.len() < w * h * 3 {
        return Err(traceback(
            "wideo_lib.FFError",
            format!(
                "ffmpeg zakończył się błędem ({}):\n{}",
                wyjscie.status.code().unwrap_or(1),
                String::from_utf8_lossy(&wyjscie.stderr)
            ),
        ));
    }
    rgb.copy_from_slice(&wyjscie.stdout[..w * h * 3]);
    Ok(())
}

fn include_bytes_aileron() -> &'static [u8] {
    include_bytes!("assets/aileron-regular.ttf")
}

fn wklej_rzad(canvas: &mut [u8], cw: usize, x0: usize, y0: usize, obraz: &[u8], iw: usize, ih: usize) {
    for y in 0..ih {
        for x in 0..iw {
            let sx = (y * iw + x) * 3;
            let dx = ((y0 + y) * cw + (x0 + x)) * 3;
            if dx + 3 <= canvas.len() && sx + 3 <= obraz.len() {
                canvas[dx..dx + 3].copy_from_slice(&obraz[sx..sx + 3]);
            }
        }
    }
}

fn sheet(frames: &[PathBuf], labels: &[String], out: &Path, width: usize) -> Result<PathBuf, BladSkryptu> {
    let mut ims: Vec<ObrazRgba> = Vec::new();
    for f in frames {
        let dane = fs::read(f).map_err(|e| BladSkryptu::from(Blad::systemu(e, f)))?;
        let mut im = dekoduj_png_rgba(&dane)?;
        if im.ma_alfe {
            for px in im.px.chunks_mut(4) {
                let a = px[3] as u32;
                for c in 0..3 {
                    let fg = px[c] as u32;
                    px[c] = ((fg * a + 128 * (255 - a) + 127) / 255) as u8;
                }
                px[3] = 255;
            }
        }
        ims.push(im);
    }
    let n = ims.len();
    if n == 0 {
        return Ok(out.to_path_buf());
    }
    let first = &ims[0];
    let cols = n.min(if first.w >= first.h { 4 } else { 6 });
    let rows = n.div_ceil(cols);
    let cw = width / cols;
    let ch = (((cw as f64) * first.h as f64 / first.w as f64) as i64).max(1) as usize;
    let lab = 24usize;
    let w_kan = cw * cols;
    let h_kan = (ch + lab) * rows;
    let mut canvas = vec![0u8; w_kan * h_kan * 3];
    for px in canvas.chunks_mut(3) {
        px.copy_from_slice(&[0x1c, 0x1c, 0x1c]);
    }
    let wagi_x = pomiar::wspolczynniki(first.w, cw);
    let wagi_y = pomiar::wspolczynniki(first.h, ch);
    let mut etykiety: Vec<(i64, i64, String)> = Vec::new();
    for (i, im) in ims.iter().enumerate() {
        let mut tmp = vec![0u8; cw * im.h * 3];
        for y in 0..im.h {
            for (xx, wagi) in wagi_x.iter().enumerate() {
                let (mut r, mut g, mut b) = (0.0f64, 0.0f64, 0.0f64);
                for &(sx, w) in wagi {
                    let idx = (y * im.w + sx) * 4;
                    r += im.px[idx] as f64 * w;
                    g += im.px[idx + 1] as f64 * w;
                    b += im.px[idx + 2] as f64 * w;
                }
                let o = (y * cw + xx) * 3;
                tmp[o] = pomiar::clip8(r);
                tmp[o + 1] = pomiar::clip8(g);
                tmp[o + 2] = pomiar::clip8(b);
            }
        }
        let mut maly = vec![0u8; cw * ch * 3];
        for (yy, wagi) in wagi_y.iter().enumerate() {
            for x in 0..cw {
                let (mut r, mut g, mut b) = (0.0f64, 0.0f64, 0.0f64);
                for &(sy, w) in wagi {
                    let idx = (sy * cw + x) * 3;
                    r += tmp[idx] as f64 * w;
                    g += tmp[idx + 1] as f64 * w;
                    b += tmp[idx + 2] as f64 * w;
                }
                let o = (yy * cw + x) * 3;
                maly[o] = pomiar::clip8(r);
                maly[o + 1] = pomiar::clip8(g);
                maly[o + 2] = pomiar::clip8(b);
            }
        }
        let x = (i % cols) * cw;
        let y = (i / cols) * (ch + lab);
        wklej_rzad(&mut canvas, w_kan, x, y + lab, &maly, cw, ch);
        if let Some(label) = labels.get(i) {
            etykiety.push(((x + 6) as i64, (y + 5) as i64, label.clone()));
        }
    }
    if !etykiety.is_empty() {
        let tmp = wl::katalog_roboczy("jarvo-sheet-").map_err(BladSkryptu::from)?;
        let wynik = rysuj_etykiety(&mut canvas, w_kan, h_kan, &etykiety, &tmp);
        let _ = fs::remove_dir_all(&tmp);
        wynik?;
    }
    if let Some(par) = out.parent()
        && !par.as_os_str().is_empty()
    {
        fs::create_dir_all(par).map_err(|e| BladSkryptu::from(Blad::systemu(e, par)))?;
    }
    jpeg::zapisz_jpeg(&canvas, w_kan, h_kan, out, 88)?;
    Ok(out.to_path_buf())
}

fn blend(paths: &[PathBuf], out: &Path, alfa: bool) -> Result<PathBuf, BladSkryptu> {
    let mut acc: Vec<f32> = Vec::new();
    let mut wymiary = (0usize, 0usize);
    for p in paths {
        let dane = fs::read(p).map_err(|e| BladSkryptu::from(Blad::systemu(e, p)))?;
        let im = dekoduj_png_rgba(&dane)?;
        wymiary = (im.w, im.h);
        if acc.is_empty() {
            acc = vec![0.0; im.px.len()];
        }
        for (a, &v) in acc.iter_mut().zip(im.px.iter()) {
            *a += v as f32;
        }
    }
    let n = paths.len().max(1) as f32;
    let mut wyj: Vec<u8> = acc
        .iter()
        .map(|&v| {
            let x = v / n + 0.5;
            x.clamp(0.0, 255.0) as u8
        })
        .collect();
    if !alfa {
        let mut rgb = Vec::with_capacity(wyj.len() / 4 * 3);
        for px in wyj.chunks(4) {
            rgb.extend_from_slice(&px[..3]);
        }
        wyj = rgb;
    }
    let dane = koduj_png(&wyj, wymiary.0, wymiary.1, alfa);
    fs::write(out, &dane).map_err(|e| BladSkryptu::from(Blad::systemu(e, out)))?;
    Ok(out.to_path_buf())
}


// ---------------------------------------------------------------- Lottie (Skottie z oficjalnego playera)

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

struct SprzatajDir {
    path: PathBuf,
    trzymaj: bool,
}

impl Drop for SprzatajDir {
    fn drop(&mut self) {
        if !self.trzymaj {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn lottie_render(
    src: &Path,
    frames_sel: Option<&[f64]>,
    fps_out: Option<f64>,
    out_dir: &Path,
    alfa: bool,
    bg: &str,
    scale: f64,
) -> Result<(Vec<PathBuf>, Vec<String>, Value), BladSkryptu> {
    let ck = narzedzia::canvaskit_dir();
    if !ck.join("canvaskit.js").exists() {
        return Err(BladSkryptu::SystemExit(
            "brak playera Lottie (canvaskit): python3 $HERMES_HOME/scripts/narzedzia.py instaluj lottie".to_owned(),
        ));
    }
    let tekst = przenosne::czytaj_tekst(src, Kodowanie::Utf8, 10)?;
    let data = parsuj_json(&tekst)?;
    let problems = lottie_check(&data);
    if !problems.is_empty() {
        return Err(BladSkryptu::SystemExit(format!(
            "{}: {}",
            edytor::tekst_sciezki(src),
            problems.join("; ")
        )));
    }
    let scene = src.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let src_name = src
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut assets: Vec<String> = Vec::new();
    if let Ok(rd) = fs::read_dir(&scene) {
        for wpis in rd.flatten() {
            let p = wpis.path();
            if !p.is_file() {
                continue;
            }
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if nazwa == src_name || nazwa == "controls.json" {
                continue;
            }
            let sufiks = p
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                .unwrap_or_default();
            if LOTTIE_ASSET_EXT.contains(&sufiks.as_str()) {
                assets.push(nazwa);
            }
        }
    }
    assets.sort();
    let tmp = wl::katalog_roboczy("jarvo-lottie-").map_err(BladSkryptu::from)?;
    let _sprzataj = SprzatajDir {
        path: tmp.clone(),
        trzymaj: false,
    };
    let html = LOTTIE_PAGE
        .replace("__BG__", if alfa { "transparent" } else { bg })
        .replace(
            "__NAME__",
            &fjson::dumps(&Value::String(src_name), true, false, None),
        )
        .replace(
            "__ASSETS__",
            &fjson::dumps(
                &Value::Array(assets.iter().map(|a| Value::String(a.clone())).collect()),
                true,
                false,
                None,
            ),
        )
        .replace("__SCALE__", &edytor::py_g(scale));
    let index = tmp.join("index.html");
    fs::write(&index, html.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, &index)))?;
    let httpd = SerwerHttp::nowy(
        tmp.clone(),
        false,
        vec![
            ("/ck/".to_owned(), ck.clone()),
            ("/scene/".to_owned(), scene.clone()),
        ],
    )?;
    let url = format!("http://127.0.0.1:{}/index.html", httpd.port);
    fs::create_dir_all(out_dir).map_err(|e| BladSkryptu::from(Blad::systemu(e, out_dir)))?;
    let mut errors: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    let wynik = (|| -> Result<(Vec<PathBuf>, Vec<String>, Value), BladSkryptu> {
        let mut sesja = otworz_sesje()?;
        sesja.nowa_strona(64, 64, 1.0, TIMEOUT_MS, false)?;
        sesja.idz(&url)?;
        if !sesja.czekaj_funkcje("window.__ready === true || !!window.__error", TIMEOUT_MS)? {
            return Err(traceback(
                "TimeoutError",
                format!("Timeout {TIMEOUT_MS}ms exceeded."),
            ));
        }
        oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, false);
        let err = sesja.ocen("() => window.__error || null", Value::Null)?;
        if fjson::prawdziwa(&err) {
            return Err(BladSkryptu::SystemExit(format!(
                "Skottie: {}",
                fjson::tekst_pythona(&err)
            )));
        }
        let info = sesja.ocen("() => window.__lottie", Value::Null)?;
        let info_w = int_z_value(info.get("w").unwrap_or(&Value::Null));
        let info_h = int_z_value(info.get("h").unwrap_or(&Value::Null));
        sesja.ustaw_viewport(info_w, info_h)?;
        let info_fps = info.get("fps").and_then(Value::as_f64).unwrap_or(0.0);
        let info_frames = info.get("frames").and_then(Value::as_f64).unwrap_or(0.0);
        let sel: Vec<f64> = match frames_sel {
            Some(s) => s.to_vec(),
            None => {
                let fps = fps_out.unwrap_or(info_fps);
                let n = ((info_frames * fps / info_fps).round_ties_even() as i64).max(1);
                (0..n).map(|i| i as f64 * info_fps / fps).collect()
            }
        };
        let mut paths = Vec::new();
        let mut labels = Vec::new();
        for (i, f) in sel.iter().enumerate() {
            sesja.ocen("(f) => window.__seek(f)", json!(*f))?;
            let path = out_dir.join(format!("f{i:05}.png"));
            sesja.zrzut(&path, Some("#c"), alfa, None, None)?;
            paths.push(path);
            labels.push(format!("klatka {}", edytor::py_g(*f)));
        }
        oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, false);
        sesja.zamknij();
        Ok((paths, labels, info))
    })();
    drop(httpd);
    let (paths, labels, info) = wynik?;
    for e in unikaty(&errors) {
        eprintln!("  ! błąd JS: {}", e.chars().take(300).collect::<String>());
    }
    Ok((paths, labels, info))
}

// ---------------------------------------------------------------- pomiar animacji (DOM + klatki)

struct WynikPomiaru {
    probki: Vec<Value>,
    jpgs: HashMap<usize, Vec<u8>>,
    czcionki: Value,
    bledy_js: Vec<String>,
    zasoby: Vec<String>,
    rozmiar: [i64; 2],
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
    let mut errors: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    let mut serwer: Option<SerwerHttp> = None;
    let mut url_src = src.to_owned();
    if o.serwer && !src.contains("://") {
        let page_file = resolve_path(src);
        if !page_file.exists() {
            return Err(BladSkryptu::SystemExit(format!("brak pliku: {src}")));
        }
        let parent = page_file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let srv = SerwerHttp::nowy(parent, true, aliasy(o))?;
        let name = page_file
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        url_src = format!("http://127.0.0.1:{}/{}", srv.port, quote_py(&name, "/"));
        serwer = Some(srv);
    }
    let tmp = wl::katalog_roboczy("jarvo-html-pomiar-").map_err(BladSkryptu::from)?;
    let _sprzataj = SprzatajDir {
        path: tmp.clone(),
        trzymaj: false,
    };
    let ile = ((dlugosc * hz + 1e-9).floor() as i64).max(1);
    let times: Vec<f64> = (0..ile).map(|i| i as f64 / hz).collect();
    let wynik = (|| -> Result<WynikPomiaru, BladSkryptu> {
        let mut sesja = otworz_sesje()?;
        sesja.nowa_strona(size.0, size.1, 1.0, TIMEOUT_MS, false)?;
        let mut viewport = size;
        let mut probki: Vec<Value> = Vec::new();
        let mut jpgs: HashMap<usize, Vec<u8>> = HashMap::new();
        let mut prev: Option<Vec<u8>> = None;
        let mut miniatury: Vec<Vec<u8>> = Vec::new();
        let mut rodziny: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        if let Some(seek) = &o.seek {
            sesja.idz(&page_url(&url_src, &o.query)?)?;
            settle(&mut sesja, o, &mut errors, &mut failed, true)?;
            if let Some(rjs) = &o.rozmiar_js
                && !size_explicit
            {
                let w = sesja.ocen(&format!("() => {rjs}"), Value::Null)?;
                oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, true);
                let arr = w.as_array().cloned().unwrap_or_default();
                let ww = arr.first().map(int_z_value).unwrap_or(0);
                let hh = arr.get(1).map(int_z_value).unwrap_or(0);
                sesja.ustaw_viewport(ww, hh)?;
                viewport = (ww, hh);
                sesja.ocen(RAF2, Value::Null)?;
                oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, true);
            }
        }
        let jpg_path = tmp.join("klatka.jpg");
        for t in &times {
            if let Some(seek) = &o.seek {
                sesja.ocen(seek, json!(*t))?;
                oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, true);
                sesja.ocen(RAF2, Value::Null)?;
            } else {
                let mut q = o.query.clone();
                ustaw_w(&mut q, o.param.clone(), time_value(*t, &o.jednostka, 30.0));
                sesja.idz(&page_url(&url_src, &q)?)?;
                settle(&mut sesja, o, &mut errors, &mut failed, true)?;
            }
            if wait_ms != 0 {
                sesja.czekaj_ms(wait_ms)?;
            }
            oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, true);
            let d = sesja.ocen(pomiar::SONDA_JS, Value::Null)?;
            oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, true);
            sesja.zrzut(&jpg_path, None, false, Some("jpeg"), Some(60))?;
            oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, true);
            let jpg = fs::read(&jpg_path).map_err(|e| BladSkryptu::from(Blad::systemu(e, &jpg_path)))?;
            let (luma, zmiana, ruch, prev_nowy) = pomiar::luma_i_zmiana(&jpg, prev.as_deref())?;
            prev = Some(prev_nowy.clone());
            miniatury.push(prev_nowy);
            if let Some(teksty) = d.get("teksty").and_then(Value::as_array) {
                for x in teksty {
                    let family = x.get("family").and_then(Value::as_str).unwrap_or("");
                    let first = family
                        .split(',')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .trim_matches(|c| c == '\'' || c == '"');
                    if !first.is_empty() && !pomiar::GENERYCZNE.iter().any(|g| *g == first.to_lowercase().as_str()) {
                        rodziny.insert(first.to_owned());
                    }
                }
            }
            let obiekt = pomiar::obiekt_glowny(&jpg)?;
            let mut m = Map::new();
            m.insert(
                "t".to_owned(),
                Number::from_f64(edytor::zaokraglij(*t, 4)).map_or(Value::Null, Value::Number),
            );
            m.insert("W".to_owned(), d.get("W").cloned().unwrap_or(Value::Null));
            m.insert("H".to_owned(), d.get("H").cloned().unwrap_or(Value::Null));
            m.insert("teksty".to_owned(), d.get("teksty").cloned().unwrap_or(Value::Null));
            m.insert(
                "luma".to_owned(),
                Number::from_f64(edytor::zaokraglij(luma, 4)).map_or(Value::Null, Value::Number),
            );
            m.insert(
                "zmiana".to_owned(),
                match zmiana {
                    Some(z) => Number::from_f64(edytor::zaokraglij(z, 5)).map_or(Value::Null, Value::Number),
                    None => Value::Null,
                },
            );
            m.insert(
                "ruch".to_owned(),
                match ruch {
                    Some(r) => Number::from_f64(edytor::zaokraglij(r, 4)).map_or(Value::Null, Value::Number),
                    None => Value::Null,
                },
            );
            m.insert(
                "obiekt".to_owned(),
                Number::from_f64(obiekt).map_or(Value::Null, Value::Number),
            );
            probki.push(Value::Object(m));
            let ma_teksty = d.get("teksty").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
            if ma_teksty {
                jpgs.insert(probki.len() - 1, jpg);
            }
        }
        let ruchy = pomiar::ruch_kadru(&miniatury);
        for (p, r) in probki.iter_mut().zip(ruchy.iter()) {
            if let (Some(po), Some(pr)) = (p.as_object_mut(), r.as_object()) {
                for (k, v) in pr {
                    po.insert(k.clone(), v.clone());
                }
            }
        }
        let rodziny_vec: Vec<Value> = rodziny.iter().map(|r| Value::String(r.clone())).collect();
        let czcionki = sesja.ocen(pomiar::CZCIONKI_JS, Value::Array(rodziny_vec))?;
        oproznij_zdarzenia(&mut sesja, &mut errors, &mut failed, true);
        sesja.zamknij();
        let bledy_js: Vec<String> = unikaty(&errors)
            .into_iter()
            .filter(|e| !e.starts_with("brak pliku "))
            .collect();
        let zasoby: Vec<String> = unikaty(&failed)
            .into_iter()
            .filter(|f| {
                !f.split(" (")
                    .next()
                    .unwrap_or("")
                    .ends_with("/favicon.ico")
            })
            .collect();
        Ok(WynikPomiaru {
            probki,
            jpgs,
            czcionki,
            bledy_js,
            zasoby,
            rozmiar: [viewport.0, viewport.1],
        })
    })();
    drop(serwer);
    wynik
}

fn raport_pomiaru(
    anim: &Path,
    wynik: &WynikPomiaru,
    ustawienia: &Value,
    tryb: &str,
    hz: f64,
    wyjatki_: &[Value],
) -> Result<Value, BladSkryptu> {
    let probki = &wynik.probki;
    let dlugosc = ustawienia.get("dlugosc").and_then(Value::as_f64).unwrap_or(0.0);
    let mut chwile: Vec<(pomiar::IdTekstu, Vec<(usize, Value)>)> = Vec::new();
    for (i, p) in probki.iter().enumerate() {
        let teksty = p.get("teksty").and_then(Value::as_array).cloned().unwrap_or_default();
        for x in teksty {
            let a = x.get("a").and_then(Value::as_f64).unwrap_or(0.0);
            let seen = x.get("seen").and_then(Value::as_str).unwrap_or("").chars().count();
            let full = x.get("full").and_then(Value::as_str).unwrap_or("").chars().count();
            if a >= 0.6 && seen as f64 >= full as f64 * 0.98 && wynik.jpgs.contains_key(&i) {
                let id = pomiar::IdTekstu::z_value(x.get("id").unwrap_or(&Value::Null));
                if let Some(id) = id {
                    if let Some(para) = chwile.iter_mut().find(|(k, _)| *k == id) {
                        para.1.push((i, x));
                    } else {
                        chwile.push((id, vec![(i, x)]));
                    }
                }
            }
        }
    }
    let mut tla: HashMap<pomiar::IdTekstu, pomiar::Tlo> = HashMap::new();
    for (tid, lista) in chwile {
        let (i, x) = &lista[lista.len() / 2];
        let bbox = (
            x.get("x0").and_then(Value::as_f64).unwrap_or(0.0),
            x.get("y0").and_then(Value::as_f64).unwrap_or(0.0),
            x.get("x1").and_then(Value::as_f64).unwrap_or(0.0),
            x.get("y1").and_then(Value::as_f64).unwrap_or(0.0),
        );
        let Some(jpg) = wynik.jpgs.get(i) else { continue };
        let bg = pomiar::tlo_wokol(jpg, bbox, 1.0)?;
        if let Some((r, g, b)) = bg {
            let chwila = probki[*i].get("t").and_then(Value::as_f64).unwrap_or(0.0);
            tla.insert(tid, pomiar::Tlo { kolor: [r, g, b], chwila });
        }
    }
    let platforma = ustawienia.get("platforma").and_then(Value::as_str);
    let jezyk = ustawienia.get("jezyk").and_then(Value::as_str).unwrap_or("pl");
    let napisy = ustawienia.get("napisy").is_some_and(fjson::prawdziwa);
    let mut ust = pomiar::analiza(probki, dlugosc, hz, platforma, jezyk, Some(&tla), napisy);
    if let Some(fakty) = ustawienia.get("fakty").filter(|v| fjson::prawdziwa(v)) {
        let plik = fakty.get("plik").and_then(Value::as_str).unwrap_or("");
        let tekst = przenosne::czytaj_tekst(Path::new(plik), Kodowanie::Utf8, 10)?;
        let fakty_json = parsuj_json(&tekst)?;
        ust.extend(pomiar::liczby_ekranu(probki, hz, &fakty_json));
    }
    let mut teksty_rodzin: HashMap<String, String> = HashMap::new();
    for p in probki {
        if let Some(teksty) = p.get("teksty").and_then(Value::as_array) {
            for x in teksty {
                let family = x.get("family").and_then(Value::as_str).unwrap_or("");
                let first = family
                    .split(',')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches(|c| c == '\'' || c == '"')
                    .to_owned();
                let full = x.get("full").and_then(Value::as_str).unwrap_or("").to_owned();
                teksty_rodzin.entry(first).or_insert(full);
            }
        }
    }
    let czcionki = &wynik.czcionki;
    let brak: Vec<String> = czcionki
        .get("brak")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let bledne: Vec<String> = czcionki
        .get("bledne")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let mut lista_czcionek = brak.clone();
    for b in bledne {
        if !brak.contains(&b) {
            lista_czcionek.push(b);
        }
    }
    for r in lista_czcionek {
        let przyklad: String = teksty_rodzin
            .get(&r)
            .cloned()
            .unwrap_or_default()
            .chars()
            .take(40)
            .collect();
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
        m.insert("od".to_owned(), Number::from_f64(0.0).map_or(Value::Null, Value::Number));
        m.insert(
            "do".to_owned(),
            Number::from_f64(dlugosc).map_or(Value::Null, Value::Number),
        );
        m.insert("tekst".to_owned(), Value::String(przyklad));
        ust.push(Value::Object(m));
    }
    for e in wynik.bledy_js.iter().take(5) {
        let mut m = Map::new();
        m.insert("kod".to_owned(), Value::String("blad_js".to_owned()));
        m.insert("waga".to_owned(), Value::String("blad".to_owned()));
        m.insert(
            "opis".to_owned(),
            Value::String(format!("błąd JavaScript: {}", e.chars().take(160).collect::<String>())),
        );
        m.insert("poprawka".to_owned(), Value::String("napraw skrypt animacji".to_owned()));
        m.insert("od".to_owned(), Number::from_f64(0.0).map_or(Value::Null, Value::Number));
        m.insert(
            "do".to_owned(),
            Number::from_f64(dlugosc).map_or(Value::Null, Value::Number),
        );
        ust.push(Value::Object(m));
    }
    for z in wynik.zasoby.iter().take(8) {
        let mut m = Map::new();
        m.insert("kod".to_owned(), Value::String("zasob".to_owned()));
        m.insert("waga".to_owned(), Value::String("blad".to_owned()));
        m.insert(
            "opis".to_owned(),
            Value::String(format!("nie wczytano: {}", z.chars().take(160).collect::<String>())),
        );
        m.insert(
            "poprawka".to_owned(),
            Value::String("plik lokalnie obok strony, bez CDN".to_owned()),
        );
        m.insert("od".to_owned(), Number::from_f64(0.0).map_or(Value::Null, Value::Number));
        m.insert(
            "do".to_owned(),
            Number::from_f64(dlugosc).map_or(Value::Null, Value::Number),
        );
        ust.push(Value::Object(m));
    }
    pomiar::zastosuj_wyjatki(&mut ust, wyjatki_);
    let (rok, mies, dzien, godz, min, sek) = edytor::czas_lokalny(edytor::czas_teraz());
    let kiedy = format!("{rok:04}-{mies:02}-{dzien:02}T{godz:02}:{min:02}:{sek:02}");
    let odcisk = pomiar::odcisk(anim, ustawienia)?;
    let teksty_unikalne: HashSet<pomiar::IdTekstu> = probki
        .iter()
        .flat_map(|p| {
            p.get("teksty")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|x| pomiar::IdTekstu::z_value(x.get("id").unwrap_or(&Value::Null)))
        .collect();
    let mut pokrycie = Map::new();
    pokrycie.insert("tryb".to_owned(), Value::String(tryb.to_owned()));
    pokrycie.insert("hz".to_owned(), Number::from_f64(hz).map_or(Value::Null, Value::Number));
    pokrycie.insert("probek".to_owned(), Value::from(probki.len() as i64));
    pokrycie.insert("od".to_owned(), Number::from_f64(0.0).map_or(Value::Null, Value::Number));
    pokrycie.insert(
        "do".to_owned(),
        Number::from_f64(dlugosc).map_or(Value::Null, Value::Number),
    );
    pokrycie.insert("pelne".to_owned(), Value::Bool(tryb == "pelny"));
    let werdykt = pomiar::werdykt(&ust);
    let mut raport = Map::new();
    raport.insert("plik".to_owned(), Value::String(edytor::as_posix(anim)));
    raport.insert("kiedy".to_owned(), Value::String(kiedy));
    raport.insert("ustawienia".to_owned(), ustawienia.clone());
    raport.insert("odcisk".to_owned(), Value::String(odcisk));
    raport.insert(
        "rozmiar".to_owned(),
        Value::Array(vec![Value::from(wynik.rozmiar[0]), Value::from(wynik.rozmiar[1])]),
    );
    raport.insert("pokrycie".to_owned(), Value::Object(pokrycie));
    raport.insert("teksty".to_owned(), Value::from(teksty_unikalne.len() as i64));
    raport.insert(
        "czcionki_brak".to_owned(),
        Value::Array(brak.into_iter().map(Value::String).collect()),
    );
    raport.insert("wyjatki".to_owned(), Value::Array(wyjatki_.to_vec()));
    raport.insert("ustalenia".to_owned(), Value::Array(ust));
    raport.insert("werdykt".to_owned(), werdykt);
    Ok(Value::Object(raport))
}

// ---------------------------------------------------------------- CLI

fn raport_path(zrodlo: &str, raport: Option<&str>) -> PathBuf {
    match raport.filter(|s| !s.is_empty()) {
        Some(r) => sciezka(r),
        None => resolve_path(zrodlo)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("pomiar.json"),
    }
}

fn cmd_pomiar(pola: &Map<String, Value>, o: &Opcje, size: (i64, i64)) -> Result<i32, BladSkryptu> {
    let zrodlo = arg_str(pola, "zrodlo").unwrap_or_default();
    if zrodlo.contains("://") {
        return Err(BladSkryptu::SystemExit(
            "pomiar: podaj plik .html animacji (odcisk liczymy z plików na dysku)".to_owned(),
        ));
    }
    let anim = resolve_path(&zrodlo);
    let tryb = arg_str(pola, "tryb").unwrap_or_else(|| "pelny".to_owned());
    let hz = if tryb == "szybki" { 4.0 } else { 10.0 };
    let wyjatek_list: Vec<String> = pola
        .get("wyjatek")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let wyj = pomiar::wyjatki(&wyjatek_list)?;
    let rodzic = anim.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let fakty_sciezka = match arg_str(pola, "fakty").filter(|s| !s.is_empty()) {
        Some(f) => Some(resolve_path(&f)),
        None => wl::znajdz_fakty([rodzic.clone()]),
    };
    let fakty = pomiar::fakty_info(fakty_sciezka.as_deref())?;
    let napisy_arg = arg_str(pola, "napisy").unwrap_or_else(|| "auto".to_owned());
    let napisy = napisy_arg == "tak" || (napisy_arg == "auto" && pomiar::napisy_auto(&rodzic));
    let dlugosc = arg_f64(pola, "dlugosc", 0.0);
    let mut ustawienia = Map::new();
    ustawienia.insert(
        "dlugosc".to_owned(),
        Number::from_f64(dlugosc).map_or(Value::Null, Value::Number),
    );
    ustawienia.insert(
        "rozmiar".to_owned(),
        match arg_str(pola, "rozmiar").filter(|s| !s.is_empty()) {
            Some(r) => Value::String(r),
            None => Value::Null,
        },
    );
    ustawienia.insert(
        "preset".to_owned(),
        match arg_str(pola, "preset") {
            Some(p) => Value::String(p),
            None => Value::Null,
        },
    );
    let mut qmap = Map::new();
    for (k, v) in &o.query {
        qmap.insert(k.clone(), Value::String(v.clone()));
    }
    ustawienia.insert("query".to_owned(), Value::Object(qmap));
    ustawienia.insert(
        "platforma".to_owned(),
        match arg_str(pola, "platforma") {
            Some(p) => Value::String(p),
            None => Value::Null,
        },
    );
    ustawienia.insert(
        "jezyk".to_owned(),
        Value::String(arg_str(pola, "jezyk").unwrap_or_else(|| "pl".to_owned())),
    );
    if napisy {
        ustawienia.insert("napisy".to_owned(), Value::Bool(true));
    }
    if let Some(f) = &fakty {
        ustawienia.insert("fakty".to_owned(), f.clone());
    }
    let ustawienia = Value::Object(ustawienia);
    let rozmiar_arg = arg_str(pola, "rozmiar").filter(|s| !s.is_empty());
    let wynik = zmierz(
        &anim,
        o,
        dlugosc,
        hz,
        size,
        rozmiar_arg.is_some(),
        arg_i64(pola, "czekaj", 0),
    )?;
    let raport = raport_pomiaru(&anim, &wynik, &ustawienia, &tryb, hz, &wyj)?;
    let out = raport_path(&zrodlo, arg_str(pola, "json").as_deref());
    if let Some(par) = out.parent()
        && !par.as_os_str().is_empty()
    {
        fs::create_dir_all(par).map_err(|e| BladSkryptu::from(Blad::systemu(e, par)))?;
    }
    let tekst = fjson::dumps(&raport, false, false, Some(1));
    fs::write(&out, tekst.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, &out)))?;
    let md = out.with_extension("md");
    let md_tekst = pomiar::podsumowanie_md(&raport);
    fs::write(&md, md_tekst.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, &md)))?;
    let w = raport.get("werdykt").cloned().unwrap_or(Value::Null);
    let ok = w.get("ok").is_some_and(fjson::prawdziwa);
    let nazwa = anim.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    println!(
        "{} pomiar {nazwa}: błędy {}, ostrzeżenia {}, wyjątki {} · {} próbek, {} tekstów → {}",
        if ok { "✓" } else { "✗" },
        w.get("bledy").map(fjson::tekst_pythona).unwrap_or_else(|| "?".to_owned()),
        w.get("ostrzezenia").map(fjson::tekst_pythona).unwrap_or_else(|| "?".to_owned()),
        w.get("wyjatki").map(fjson::tekst_pythona).unwrap_or_else(|| "?".to_owned()),
        raport
            .get("pokrycie")
            .and_then(|p| p.get("probek"))
            .map(fjson::tekst_pythona)
            .unwrap_or_default(),
        raport.get("teksty").map(fjson::tekst_pythona).unwrap_or_default(),
        edytor::tekst_sciezki(&out)
    );
    let mut ustalenia: Vec<Value> = raport
        .get("ustalenia")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    ustalenia.sort_by(|a, b| {
        let ka = (
            a.get("waga").and_then(Value::as_str) != Some("blad"),
            a.get("od").and_then(Value::as_f64).unwrap_or(0.0),
        );
        let kb = (
            b.get("waga").and_then(Value::as_str) != Some("blad"),
            b.get("od").and_then(Value::as_f64).unwrap_or(0.0),
        );
        ka.0.cmp(&kb.0)
            .then_with(|| ka.1.partial_cmp(&kb.1).unwrap_or(std::cmp::Ordering::Equal))
    });
    for u in ustalenia.iter().take(12) {
        if u.get("wyjatek").is_some_and(fjson::prawdziwa) {
            continue;
        }
        let waga = u.get("waga").and_then(Value::as_str).unwrap_or("");
        println!(
            "  {} {:.1}–{:.1} s {}: {}",
            if waga == "blad" { "✗" } else { "⚠" },
            u.get("od").and_then(Value::as_f64).unwrap_or(0.0),
            u.get("do").and_then(Value::as_f64).unwrap_or(0.0),
            u.get("kod").and_then(Value::as_str).unwrap_or(""),
            u.get("opis").and_then(Value::as_str).unwrap_or("")
        );
    }
    Ok(if ok { 0 } else { 1 })
}

fn cmd_aktualny(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let zrodlo = arg_str(pola, "zrodlo").unwrap_or_default();
    let rp = raport_path(&zrodlo, arg_str(pola, "raport").as_deref());
    if !rp.is_file() {
        println!(
            "✗ brak raportu {}: html_wideo.py pomiar {zrodlo} --dlugosc …",
            edytor::tekst_sciezki(&rp)
        );
        return Ok(1);
    }
    let tekst = przenosne::czytaj_tekst(&rp, Kodowanie::Utf8, 10)?;
    let raport = parsuj_json(&tekst)?;
    let powody = pomiar::aktualnosc(&resolve_path(&zrodlo), &raport)?;
    if powody.is_empty() {
        println!("✓ raport pomiaru pełny, aktualny i bez błędów");
        Ok(0)
    } else {
        println!("✗ {}", powody.join("\n✗ "));
        Ok(1)
    }
}

fn cmd_klatki(pola: &Map<String, Value>, o: &Opcje, size: (i64, i64)) -> Result<i32, BladSkryptu> {
    let zrodlo = arg_str(pola, "zrodlo").unwrap_or_default();
    let od = arg_f64(pola, "od", 0.0);
    let czasy = parse_times(&arg_str(pola, "czasy").unwrap_or_default())?;
    let times: Vec<f64> = czasy.iter().map(|t| edytor::zaokraglij(od + t, 6)).collect();
    let names: Vec<String> = times.iter().map(|t| format!("t{t:08.3}.png")).collect();
    let out = arg_str(pola, "out").unwrap_or_else(|| "out/wideo/klatki".to_owned());
    let rozmiar_arg = arg_str(pola, "rozmiar").filter(|s| !s.is_empty());
    let frames = capture(
        &zrodlo,
        &times,
        &names,
        &sciezka(&out),
        o,
        arg_f64(pola, "fps", 30.0),
        size,
        rozmiar_arg.is_some(),
        arg_f64(pola, "skala", 1.0),
        arg_flaga(pola, "alfa"),
        arg_i64(pola, "czekaj", 0),
    )?;
    let mut result = Map::new();
    result.insert(
        "klatki".to_owned(),
        Value::Array(
            frames
                .iter()
                .map(|f| Value::String(edytor::as_posix(f)))
                .collect(),
        ),
    );
    if let Some(ark) = arg_str(pola, "arkusz") {
        let labels: Vec<String> = times.iter().map(|t| format!("t={}s", edytor::py_g(*t))).collect();
        let p = sheet(&frames, &labels, &sciezka(&ark), 1600)?;
        result.insert("arkusz".to_owned(), Value::String(edytor::as_posix(&p)));
    }
    println!("{}", fjson::dumps(&Value::Object(result), false, false, None));
    Ok(0)
}

fn wolne_dysku(p: &Path) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else {
            return 0;
        };
        // SAFETY: poprawny wskaźnik C; statvfs wypełnia strukturę.
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } == 0 {
            (st.f_bavail as u64).saturating_mul(st.f_frsize as u64)
        } else {
            0
        }
    }
    #[cfg(not(unix))]
    {
        let _ = p;
        1 << 60
    }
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

fn encode(frames_dir: &Path, fps: f64, out: &Path, alfa: bool) -> Result<PathBuf, BladSkryptu> {
    if let Some(par) = out.parent()
        && !par.as_os_str().is_empty()
    {
        fs::create_dir_all(par).map_err(|e| BladSkryptu::from(Blad::systemu(e, par)))?;
    }
    let pattern = edytor::tekst_sciezki(&frames_dir.join("f%05d.png"));
    let cmd = encode_cmd(&pattern, fps, out, alfa)?;
    wl::run(&cmd, None, true).map_err(blad_ff)?;
    Ok(out.to_path_buf())
}

fn cmd_wideo(pola: &Map<String, Value>, o: &Opcje, size: (i64, i64)) -> Result<i32, BladSkryptu> {
    let zrodlo = arg_str(pola, "zrodlo").unwrap_or_default();
    let od = arg_f64(pola, "od", 0.0);
    let dlugosc = arg_f64(pola, "dlugosc", 0.0);
    let fps = arg_f64(pola, "fps", 30.0);
    let skala = arg_f64(pola, "skala", 1.0);
    let czekaj = arg_i64(pola, "czekaj", 0);
    let alfa = arg_flaga(pola, "alfa");
    let zostaw = arg_flaga(pola, "zostaw_klatki");
    let n = arg_i64(pola, "subklatki", 1).max(1);
    let rownolegle = pola
        .get("rownolegle")
        .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|u| u as i64)));
    let wyjscie = arg_str(pola, "wyjscie").unwrap_or_default();
    let rozmiar_arg = arg_str(pola, "rozmiar").filter(|s| !s.is_empty());
    let times: Vec<f64> = frame_times(dlugosc, fps)
        .into_iter()
        .map(|t| edytor::zaokraglij(od + t, 6))
        .collect();
    let work = wl::katalog_roboczy("jarvo-html-klatki-").map_err(BladSkryptu::from)?;
    let mut sprzataj = SprzatajDir {
        path: work.clone(),
        trzymaj: false,
    };
    let przegladarki = ile_przegladarek(times.len() as i64 * n, rownolegle, None, None);
    let mut o2 = o.clone();
    let wynik_wideo = (|| -> Result<(Vec<PathBuf>, PathBuf, Option<String>), BladSkryptu> {
        if !zrzut_na_dysk(
            times.len() as i64 * (n + i64::from(n > 1)),
            size,
            skala,
            wolne_dysku(&work),
        )? {
            o2.zrzut_lekki = true;
            eprintln!(
                "ℹ mało miejsca na dysku: klatki zwykłym zrzutem (pliki o połowę mniejsze, render ok. 3× wolniejszy)"
            );
        }
        wl::z_miejscem_renderu(
            "html_wideo wideo",
            2.0,
            || -> Result<(Vec<PathBuf>, PathBuf, Option<String>), BladSkryptu> {
                let names: Vec<String> = (0..times.len()).map(|i| format!("f{i:05}.png")).collect();
                let frames = if n == 1 {
                    capture_rownolegle(
                        &zrodlo,
                        &times,
                        &names,
                        &work,
                        &o2,
                        fps,
                        size,
                        rozmiar_arg.is_some(),
                        skala,
                        alfa,
                        czekaj,
                        przegladarki,
                    )?
                } else {
                    let sub_times = subframe_times(&times, fps, n);
                    let sub_names: Vec<String> =
                        (0..sub_times.len()).map(|i| format!("s{i:06}.png")).collect();
                    let subs = capture_rownolegle(
                        &zrodlo,
                        &sub_times,
                        &sub_names,
                        &work.join("sub"),
                        &o2,
                        fps,
                        size,
                        rozmiar_arg.is_some(),
                        skala,
                        alfa,
                        czekaj,
                        przegladarki,
                    )?;
                    let mut fr = Vec::new();
                    for i in 0..times.len() {
                        fr.push(blend(
                            &subs[i * n as usize..(i + 1) * n as usize],
                            &work.join(format!("f{i:05}.png")),
                            alfa,
                        )?);
                    }
                    fr
                };
                let out = encode(&work, fps, &sciezka(&wyjscie), alfa)?;
                let arkusz = if let Some(ark) = arg_str(pola, "arkusz") {
                    let step = (frames.len() / 12).max(1);
                    let pick: Vec<PathBuf> = frames.iter().step_by(step).cloned().collect();
                    let lab: Vec<String> = times.iter().step_by(step).map(|t| format!("t={t:.2}s")).collect();
                    Some(edytor::as_posix(&sheet(&pick, &lab, &sciezka(&ark), 1600)?))
                } else {
                    None
                };
                Ok((frames, out, arkusz))
            },
        )
    })();
    let (frames, out, arkusz) = wynik_wideo?;
    let mut result = Map::new();
    result.insert("film".to_owned(), Value::String(edytor::as_posix(&out)));
    result.insert("klatek".to_owned(), Value::from(frames.len() as i64));
    result.insert("fps".to_owned(), Number::from_f64(fps).map_or(Value::Null, Value::Number));
    result.insert("przegladarki".to_owned(), Value::from(przegladarki));
    if n > 1 {
        result.insert("subklatki".to_owned(), Value::from(n));
    }
    if let Some(a) = arkusz {
        result.insert("arkusz".to_owned(), Value::String(a));
    }
    if zostaw {
        sprzataj.trzymaj = true;
        result.insert(
            "katalog_klatek".to_owned(),
            Value::String(edytor::as_posix(&work)),
        );
    }
    println!("{}", fjson::dumps(&Value::Object(result), false, false, None));
    if !zrodlo.contains("://") {
        let rp = raport_path(&zrodlo, None);
        let powody = if rp.is_file() {
            let tekst = przenosne::czytaj_tekst(&rp, Kodowanie::Utf8, 10)?;
            let raport = parsuj_json(&tekst)?;
            pomiar::aktualnosc(&sciezka(&zrodlo), &raport)?
        } else {
            vec!["brak raportu".to_owned()]
        };
        if !powody.is_empty() {
            eprintln!(
                "⚠ pomiar animacji przed oddaniem: {} (html_wideo.py pomiar {zrodlo} --dlugosc {} …)",
                powody.join("; "),
                edytor::py_g(dlugosc)
            );
        }
    }
    Ok(0)
}

fn cmd_lottie(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let wyjscie = arg_str(pola, "wyjscie").filter(|s| !s.is_empty());
    let klatki = arg_str(pola, "klatki").filter(|s| !s.is_empty());
    if wyjscie.is_none() && klatki.is_none() {
        return Err(BladSkryptu::SystemExit(
            "lottie: podaj -o film.mp4 albo --klatki 0,45,89".to_owned(),
        ));
    }
    let plik = arg_str(pola, "plik").unwrap_or_default();
    let out = arg_str(pola, "out").unwrap_or_else(|| "out/wideo/klatki-lottie".to_owned());
    let alfa = arg_flaga(pola, "alfa");
    let tlo = arg_str(pola, "tlo").unwrap_or_else(|| "#000000".to_owned());
    let skala = arg_f64(pola, "skala", 1.0);
    let fps_arg = pola.get("fps").and_then(Value::as_f64);
    let work = if klatki.is_some() {
        sciezka(&out)
    } else {
        wl::katalog_roboczy("jarvo-lottie-klatki-").map_err(BladSkryptu::from)?
    };
    let mut sprzataj = SprzatajDir {
        path: work.clone(),
        trzymaj: klatki.is_some(),
    };
    let frames_sel = match &klatki {
        Some(k) => Some(parse_times(k)?),
        None => None,
    };
    let src = resolve_path(&plik);
    let wynik = (|| -> Result<(Vec<PathBuf>, Vec<String>, Value), BladSkryptu> {
        let uruchom = || lottie_render(&src, frames_sel.as_deref(), fps_arg, &work, alfa, &tlo, skala);
        if wyjscie.is_some() {
            wl::z_miejscem_renderu("html_wideo lottie", 2.0, uruchom)
        } else {
            uruchom()
        }
    })();
    let (frames, labels, info) = wynik?;
    let mut result = Map::new();
    result.insert("klatek".to_owned(), Value::from(frames.len() as i64));
    result.insert(
        "fps_animacji".to_owned(),
        info.get("fps").cloned().unwrap_or(Value::Null),
    );
    result.insert(
        "rozmiar".to_owned(),
        Value::Array(vec![
            info.get("w").cloned().unwrap_or(Value::Null),
            info.get("h").cloned().unwrap_or(Value::Null),
        ]),
    );
    if let Some(ark) = arg_str(pola, "arkusz") {
        let step = (frames.len() / 12).max(1);
        let pick: Vec<PathBuf> = if klatki.is_some() {
            frames.clone()
        } else {
            frames.iter().step_by(step).cloned().collect()
        };
        let lab: Vec<String> = if klatki.is_some() {
            labels.clone()
        } else {
            labels.iter().step_by(step).cloned().collect()
        };
        let p = sheet(&pick, &lab, &sciezka(&ark), 1600)?;
        result.insert("arkusz".to_owned(), Value::String(edytor::as_posix(&p)));
    }
    if let Some(w) = &wyjscie {
        let info_fps = info.get("fps").and_then(Value::as_f64).unwrap_or(0.0);
        let fps_out = fps_arg.unwrap_or(info_fps);
        let out_path = encode(&work, fps_out, &sciezka(w), alfa)?;
        result.insert("film".to_owned(), Value::String(edytor::as_posix(&out_path)));
    }
    if klatki.is_some() {
        result.insert("katalog".to_owned(), Value::String(edytor::as_posix(&work)));
    }
    sprzataj.trzymaj = klatki.is_some();
    println!("{}", fjson::dumps(&Value::Object(result), false, false, None));
    Ok(0)
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola
        .get("cmd")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'cmd'"))?
        .to_owned();
    if cmd == "aktualny" {
        return cmd_aktualny(&pola);
    }
    ensure_playwright()?;
    if cmd == "lottie" {
        return cmd_lottie(&pola);
    }
    let o = html_opts(&pola)?;
    let size = match arg_str(&pola, "rozmiar").filter(|s| !s.is_empty()) {
        Some(r) => parse_size(&r)?,
        None => (1920, 1080),
    };
    match cmd.as_str() {
        "pomiar" => cmd_pomiar(&pola, &o, size),
        "klatki" => cmd_klatki(&pola, &o, size),
        "wideo" => cmd_wideo(&pola, &o, size),
        inne => Err(traceback("KeyError", format!("'{inne}'"))),
    }
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
