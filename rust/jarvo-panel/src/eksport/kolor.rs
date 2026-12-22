//! Korekcja koloru klipu z `hq/plugin/edytor.py` (część `kolor_*`): normalizacja grade'u, tablice
//! stylów/suwaków, wypiek LUT `.cube`, funkcja punktowa (ekspozycja, balans, CDL, krzywe, odcienie, gęstość,
//! vibrance, look, ochrona skóry) i łańcuch filtrów FFmpeg z wykończeniem.

#![allow(dead_code)]

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};

use jarvo_rdzen::fundament::json::dumps;
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::system;
use regex::Regex;
use serde_json::{Map, Value};

use super::util::{f_liczba, fnum, num_val, py_round, py_round_int, tekst_sciezki};

static KATALOG_WTYCZKI: OnceLock<PathBuf> = OnceLock::new();

/// Katalog wtyczki z `router(home)` (do czasu mtime `edytor.py` i biblioteki looków); bez routera fallback repo.
pub fn ustaw_katalog_wtyczki(p: PathBuf) {
    let _ = KATALOG_WTYCZKI.set(p);
}

fn katalog_wtyczki() -> PathBuf {
    if let Some(p) = KATALOG_WTYCZKI.get() {
        return p.clone();
    }
    if let Some(v) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = system::pathlib(v.as_os_str()).join("hq").join("plugin");
        if p.is_dir() {
            return system::pathlib(p.as_os_str());
        }
    }
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("hq")
        .join("plugin");
    system::pathlib(p.as_os_str())
}

/// `_kolor_looki_wideografa` z `plugin_api.py`: dopisz looki obok `kolor.py` profilu do `JARVO_LOOKI`.
pub fn kolor_looki_wideografa(home: &Path, plugin_dir: &Path) {
    let Some(skrypt) = super::proces::wideo_skrypt(home, plugin_dir, "kolor.py") else {
        return;
    };
    let Some(rodzic) = skrypt.parent() else {
        return;
    };
    let looki = rodzic.join("looki");
    if !looki.is_dir() {
        return;
    }
    let sep = if cfg!(windows) { ';' } else { ':' };
    let obecne = std::env::var("JARVO_LOOKI").unwrap_or_default();
    let mut lista: Vec<String> = Vec::new();
    for p in obecne.split(sep) {
        if !p.is_empty() && !lista.iter().any(|x| x == p) {
            lista.push(p.to_owned());
        }
    }
    let nowy = tekst_sciezki(&looki);
    if !lista.contains(&nowy) {
        lista.push(nowy);
    }
    let sep_tekst = if cfg!(windows) { ";" } else { ":" };
    let wynik = lista.join(sep_tekst);
    if std::env::var("JARVO_LOOKI").ok().as_deref() != Some(wynik.as_str()) {
        // SAFETY: wywoływane raz przy tworzeniu routera, przed wątkami roboczymi; w Pythonie ta sama zmiana przy imporcie.
        unsafe {
            std::env::set_var("JARVO_LOOKI", wynik.as_str());
        }
    }
}

const KOLOR_LUT_N: usize = 33;
const KOLOR_WERSJA: i64 = 3;
const KOLOR_LOOK_SILA: f64 = 0.35;
const KOLOR_ODCIEN_SZER: f64 = 45.0;
const SKORA_ODCIEN: (f64, f64) = (18.0, 35.0);
const SKORA_CHROMA: f64 = 0.12;
const SKORA_JASNOSC: f64 = 0.02;
const SDR_KONIEC: &str = "format=yuv420p";
const TONEMAP: &str = "mobius:param=0.5:desat=0";
const WINIETA_ROG: f64 = 0.555;
const WINIETA_Y0: f64 = 0.42;
const WINIETA_MASKA: i64 = 128;
const POSWIATA_SKALA: i64 = 4;

static HEX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A#[0-9A-Fa-f]{6}(?:\n)?\z").expect("wzorzec HEX"));

pub fn hex_match(s: &str) -> bool {
    HEX_RE.is_match(s)
}

#[derive(Clone, Copy)]
enum StVal {
    I(i64),
    F(f64),
}

use StVal::{F as SF, I as SI};

fn styl(look: &str) -> Option<&'static [(&'static str, StVal)]> {
    match look {
        "naturalny" => Some(&[("contrast", SI(8)), ("saturation", SI(6)), ("krzywa", SF(0.5))]),
        "cieply" => Some(&[
            ("contrast", SI(10)),
            ("saturation", SI(-6)),
            ("temperature", SI(30)),
            ("krzywa", SF(0.6)),
        ]),
        "chlodny" => Some(&[("contrast", SI(6)), ("saturation", SI(-4)), ("temperature", SI(-28))]),
        "kinowy" => Some(&[
            ("contrast", SI(14)),
            ("saturation", SI(-16)),
            ("temperature", SI(10)),
            ("krzywa", SF(1.0)),
        ]),
        "zywy" => Some(&[("contrast", SI(10)), ("saturation", SI(30))]),
        "czb" => Some(&[("contrast", SI(18)), ("saturation", SI(-100)), ("krzywa", SF(0.6))]),
        "wyblakly" => Some(&[("contrast", SI(-18)), ("saturation", SI(-24)), ("lift", SF(0.07))]),
        _ => None,
    }
}

const KOLOR_SUWAKI: [&str; 4] = ["brightness", "contrast", "saturation", "temperature"];
const KOLOR_WEJSCIA: [&str; 4] = ["rec709", "hlg", "pq", "log"];
const KOLOR_KRZYWE: [&str; 4] = ["master", "r", "g", "b"];
const KOLOR_KRZYWA_MAX: usize = 16;
const KOLOR_X: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
const KOLOR_S: [f64; 5] = [0.0, -0.04, 0.0, 0.04, 0.0];
const KOLOR_LICZBY: [(&str, f64, f64, f64); 6] = [
    ("ekspozycja", -3.0, 3.0, 0.0),
    ("odcien", -100.0, 100.0, 0.0),
    ("pivot", 0.2, 0.8, 0.5),
    ("gestosc", -100.0, 100.0, 0.0),
    ("vibrance", -100.0, 100.0, 0.0),
    ("skora", 0.0, 1.0, 0.6),
];
const KOLOR_TROJKI: [(&str, f64, f64, f64); 4] = [
    ("balans", 0.5, 2.0, 1.0),
    ("cienie", -0.2, 0.2, 0.0),
    ("srodek", 0.5, 2.0, 1.0),
    ("swiatla", 0.5, 2.0, 1.0),
];
const KOLOR_ODCIENIE: [(&str, f64); 8] = [
    ("czerwien", 0.0),
    ("pomarancz", 30.0),
    ("zolc", 60.0),
    ("zielen", 120.0),
    ("turkus", 180.0),
    ("niebieski", 225.0),
    ("fiolet", 270.0),
    ("magenta", 315.0),
];
const KOLOR_WYKONCZENIE: [(&str, f64, f64); 5] = [
    ("poswiata", 0.0, 1.0),
    ("deband", 0.0, 1.0),
    ("winieta", 0.0, 1.0),
    ("ostrosc", -1.0, 1.0),
    ("ziarno", 0.0, 1.0),
];

fn st_val(v: StVal) -> Value {
    match v {
        SI(i) => Value::from(i),
        SF(f) => fnum(f),
    }
}

fn st_f64(v: StVal) -> f64 {
    match v {
        SI(i) => i as f64,
        SF(f) => f,
    }
}

fn kolor_domyslne_map(look: &str) -> Map<String, Value> {
    let mut out = Map::new();
    if let Some(st) = styl(look) {
        for (k, v) in st {
            if KOLOR_SUWAKI.contains(k) {
                out.insert((*k).to_owned(), st_val(*v));
            }
        }
    }
    out
}

pub fn kolor_domyslne(look: &str) -> Value {
    Value::Object(kolor_domyslne_map(look))
}

fn krzywa_norm(raw: Option<&Value>) -> Option<Vec<(f64, f64)>> {
    let arr = raw?.as_array()?;
    let mut pts: Vec<(f64, f64)> = Vec::new();
    for p in arr.iter().take(KOLOR_KRZYWA_MAX) {
        let Some(p) = p.as_array() else {
            continue;
        };
        if p.len() != 2 {
            continue;
        }
        let x = py_round(num_val(Some(&p[0]), 0.0, 1.0, -1.0), 4);
        let y = py_round(num_val(Some(&p[1]), 0.0, 1.0, 0.0), 4);
        if let Some(slot) = pts.iter_mut().find(|(px, _)| *px == x) {
            slot.1 = y;
        } else {
            pts.push((x, y));
        }
    }
    pts.retain(|(x, _)| *x != -1.0);
    pts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    if pts.len() < 2 {
        return None;
    }
    let prosta = pts.iter().all(|(x, y)| (x - y).abs() < 1e-4)
        && pts.first().is_some_and(|p| p.0 == 0.0)
        && pts.last().is_some_and(|p| p.0 == 1.0);
    if prosta {
        return None;
    }
    Some(pts)
}

/// `kolor_norm(raw)` z edytora: grade w bezpiecznej postaci (kolejność kluczy jak w Pythonie).
pub fn kolor_norm(raw: &Value) -> Option<Value> {
    let raw = raw.as_object()?;
    let mut out = Map::new();
    if let Some(Value::String(s)) = raw.get("look")
        && styl(s).is_some()
    {
        out.insert("look".to_owned(), Value::String(s.clone()));
    }
    for k in KOLOR_SUWAKI {
        let v = (num_val(raw.get(k), -100.0, 100.0, 0.0) + 0.5).floor() as i64;
        if v != 0 {
            out.insert(k.to_owned(), Value::from(v));
        }
    }
    if let Some(Value::String(s)) = raw.get("wejscie")
        && KOLOR_WEJSCIA.contains(&s.as_str())
    {
        out.insert("wejscie".to_owned(), Value::String(s.clone()));
    }
    for (k, lo, hi, n) in KOLOR_LICZBY {
        let v = py_round(num_val(raw.get(k), lo, hi, n), 4);
        if v != n {
            out.insert(k.to_owned(), fnum(v));
        }
    }
    for (k, lo, hi, n) in KOLOR_TROJKI {
        if let Some(t) = raw.get(k).and_then(Value::as_array)
            && t.len() == 3
        {
            let v: Vec<f64> = t.iter().map(|x| py_round(num_val(Some(x), lo, hi, n), 4)).collect();
            if v.iter().any(|x| *x != n) {
                out.insert(k.to_owned(), Value::Array(v.into_iter().map(fnum).collect()));
            }
        }
    }
    let kr = raw.get("krzywe").and_then(Value::as_object);
    let mut krzywe = Map::new();
    for k in KOLOR_KRZYWE {
        if let Some(pts) = krzywa_norm(kr.and_then(|m| m.get(k))) {
            let arr = pts
                .into_iter()
                .map(|(x, y)| Value::Array(vec![fnum(x), fnum(y)]))
                .collect();
            krzywe.insert(k.to_owned(), Value::Array(arr));
        }
    }
    if !krzywe.is_empty() {
        out.insert("krzywe".to_owned(), Value::Object(krzywe));
    }
    let od = raw.get("odcienie").and_then(Value::as_object);
    let mut odc = Map::new();
    for (k, _) in KOLOR_ODCIENIE {
        let v = (num_val(od.and_then(|m| m.get(k)), -100.0, 100.0, 0.0) + 0.5).floor() as i64;
        if v != 0 {
            odc.insert(k.to_owned(), Value::from(v));
        }
    }
    if !odc.is_empty() {
        out.insert("odcienie".to_owned(), Value::Object(odc));
    }
    if let Some(lk) = raw.get("look").and_then(Value::as_object)
        && let Some(Value::String(nazwa)) = lk.get("nazwa")
    {
        let nazwa = jarvo_rdzen::system::py_strip(nazwa);
        if !nazwa.is_empty() {
            let s = py_round(num_val(lk.get("sila"), 0.0, 1.0, KOLOR_LOOK_SILA), 3);
            if s > 0.0 {
                let mut lm = Map::new();
                lm.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
                lm.insert("sila".to_owned(), fnum(s));
                out.insert("look".to_owned(), Value::Object(lm));
            }
        }
    }
    let wk = raw.get("wykonczenie").and_then(Value::as_object);
    let mut wyk = Map::new();
    for (k, lo, hi) in KOLOR_WYKONCZENIE {
        let v = py_round(num_val(wk.and_then(|m| m.get(k)), lo, hi, 0.0), 3);
        if v != 0.0 {
            wyk.insert(k.to_owned(), fnum(v));
        }
    }
    if !wyk.is_empty() {
        out.insert("wykonczenie".to_owned(), Value::Object(wyk));
    }
    if out.is_empty() { None } else { Some(Value::Object(out)) }
}

fn r4(v: f64) -> f64 {
    (v * 10000.0 + 0.5).floor() / 10000.0
}

/// `kolor_tabele(raw)`: (krzywe 5-punktowe kanałów r/g/b, nasycenie).
pub fn kolor_tabele(raw: &Value) -> Option<(Map<String, Value>, f64)> {
    let norm = kolor_norm(raw)?;
    let k = norm.as_object()?;
    let ma_look_str = matches!(k.get("look"), Some(Value::String(_)));
    let ma_suwak = KOLOR_SUWAKI.iter().any(|s| k.contains_key(*s));
    if !ma_look_str && !ma_suwak {
        return None;
    }
    let look = match k.get("look") {
        Some(Value::String(s)) => s.as_str(),
        _ => "",
    };
    let st = styl(look);
    let a = st
        .and_then(|s| s.iter().find(|(n, _)| *n == "krzywa"))
        .map(|(_, v)| st_f64(*v))
        .unwrap_or(0.0);
    let lift = st
        .and_then(|s| s.iter().find(|(n, _)| *n == "lift"))
        .map(|(_, v)| st_f64(*v))
        .unwrap_or(0.0);
    let kontrast = k.get("contrast").and_then(Value::as_f64).unwrap_or(0.0);
    let kon = 1.0 + kontrast / 100.0 * 0.35;
    let piv = k.get("pivot").and_then(Value::as_f64).unwrap_or(0.5);
    let jas = k.get("brightness").and_then(Value::as_f64).unwrap_or(0.0) / 100.0 * 0.2;
    let t = k.get("temperature").and_then(Value::as_f64).unwrap_or(0.0) / 100.0;
    let zysk = [1.0 + 0.10 * t, 1.0 + 0.02 * t, 1.0 - 0.12 * t];
    let sn = k.get("saturation").and_then(Value::as_f64).unwrap_or(0.0) / 100.0;
    let mut tab = Map::new();
    for (idx, ch) in ["r", "g", "b"].iter().enumerate() {
        let mut ys = Vec::with_capacity(5);
        for (x, sx) in KOLOR_X.iter().zip(KOLOR_S.iter()) {
            let mut y = lift + (1.0 - lift) * (*x + a * *sx);
            y = (y - piv) * kon + piv + jas;
            let w = (y * zysk[idx]).clamp(0.0, 1.0);
            ys.push(fnum(r4(w)));
        }
        tab.insert((*ch).to_owned(), Value::Array(ys));
    }
    let s = r4(if sn < 0.0 { 1.0 + sn } else { 1.0 + 0.8 * sn });
    Some((tab, s))
}

pub fn kolor_macierz(s: f64) -> [[f64; 3]; 3] {
    [
        [0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s],
        [0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s],
        [0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s],
    ]
}

fn krzywa_tab(pts: &[(f64, f64)], n: usize) -> Vec<f64> {
    let xs: Vec<f64> = pts.iter().map(|p| p.0).collect();
    let ys: Vec<f64> = pts.iter().map(|p| p.1).collect();
    let m = xs.len();
    let d: Vec<f64> = (0..m - 1)
        .map(|i| (ys[i + 1] - ys[i]) / (xs[i + 1] - xs[i]).max(1e-6))
        .collect();
    let mut t = vec![0.0; m];
    t[0] = d[0];
    t[m - 1] = d[m - 2];
    for i in 1..m - 1 {
        t[i] = if d[i - 1] * d[i] <= 0.0 {
            0.0
        } else {
            (d[i - 1] + d[i]) / 2.0
        };
    }
    for i in 0..m - 1 {
        if d[i] == 0.0 {
            t[i] = 0.0;
            t[i + 1] = 0.0;
            continue;
        }
        let a = t[i] / d[i];
        let b = t[i + 1] / d[i];
        if a * a + b * b > 9.0 {
            let s = 3.0 / (a * a + b * b).sqrt();
            t[i] = s * a * d[i];
            t[i + 1] = s * b * d[i];
        }
    }
    let mut out = Vec::with_capacity(n + 1);
    let mut j = 0usize;
    for q in 0..=n {
        let x = q as f64 / n as f64;
        if x <= xs[0] || x >= xs[m - 1] {
            out.push(if x <= xs[0] { ys[0] } else { ys[m - 1] });
            continue;
        }
        while j + 1 < m && x > xs[j + 1] {
            j += 1;
        }
        let h = xs[j + 1] - xs[j];
        let u = (x - xs[j]) / h;
        let y = (1.0 + 2.0 * u) * (1.0 - u).powi(2) * ys[j]
            + u * (1.0 - u).powi(2) * h * t[j]
            + u * u * (3.0 - 2.0 * u) * ys[j + 1]
            + u * u * (u - 1.0) * h * t[j + 1];
        out.push(y.clamp(0.0, 1.0));
    }
    out
}

fn z_tabeli(tab: &[f64], v: f64) -> f64 {
    let n = tab.len() - 1;
    let x = v.clamp(0.0, 1.0) * n as f64;
    let i = x as usize;
    if i >= n {
        tab[n]
    } else {
        tab[i] + (tab[i + 1] - tab[i]) * (x - i as f64)
    }
}

fn odcinki(ys: &[f64], v: f64) -> f64 {
    let x = v.clamp(0.0, 1.0) * 4.0;
    let i = (x as usize).min(3);
    ys[i] + (ys[i + 1] - ys[i]) * (x - i as f64)
}

fn hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let c = mx - mn;
    if c <= 1e-9 || mx <= 0.0 {
        return (0.0, 0.0, mx);
    }
    let h = if mx == r {
        ((g - b) / c).rem_euclid(6.0)
    } else if mx == g {
        (b - r) / c + 2.0
    } else {
        (r - g) / c + 4.0
    };
    (h * 60.0, c / mx, mx)
}

fn skora_waga(r: f64, g: f64, b: f64) -> f64 {
    let (h, s, v) = hsv(r, g, b);
    let d = ((h - SKORA_ODCIEN.0 + 180.0).rem_euclid(360.0) - 180.0).abs();
    if d >= SKORA_ODCIEN.1 || !(0.08 < s && s < 0.85) || v <= 0.1 {
        return 0.0;
    }
    0.5 * (1.0 + (std::f64::consts::PI * d / SKORA_ODCIEN.1).cos())
        * ((s - 0.08) / 0.1).min(1.0)
        * ((0.85 - s) / 0.15).min(1.0)
        * ((v - 0.1) / 0.1).min(1.0)
}

fn apple_log(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    fn lin(p: f64) -> f64 {
        if p >= 0.20856 {
            2f64.powf((p - 0.69336945) / 0.08550479) - 0.00964052
        } else {
            (p.max(0.0) / 47.28711236).sqrt() - 0.05641088
        }
    }
    let (a, c, e) = (lin(r), lin(g), lin(b));
    let out = [
        1.6605 * a - 0.5876 * c - 0.0728 * e,
        -0.1246 * a + 1.1329 * c - 0.0083 * e,
        -0.0182 * a - 0.1006 * c + 1.1187 * e,
    ];
    let f = |x: f64| {
        if x > 0.0 {
            (x * (1.0 + x / 256.0) / (1.0 + x)).powf(1.0 / 2.4)
        } else {
            0.0
        }
    };
    (f(out[0]), f(out[1]), f(out[2]))
}

fn kolor_looki_katalogi() -> Vec<PathBuf> {
    let plugin_dir = katalog_wtyczki();
    let mut out: Vec<PathBuf> = Vec::new();
    if let Ok(v) = std::env::var("JARVO_LOOKI") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for czesc in v.split(sep) {
            if !czesc.is_empty() {
                out.push(system::pathlib(OsStr::new(czesc)));
            }
        }
    }
    out.push(system::pathlib(plugin_dir.join("looki").as_os_str()));
    if let Some(p1) = plugin_dir.parent()
        && let Some(p2) = p1.parent()
    {
        out.push(system::pathlib(
            p2.join("profiles")
                .join("jarvo-wideo")
                .join("scripts")
                .join("looki")
                .as_os_str(),
        ));
    }
    out.into_iter().filter(|p| p.is_dir()).collect()
}

static NAZWA_LOOKU_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[a-z0-9][a-z0-9-]*\z").expect("wzorzec looku"));

pub fn kolor_look_plik(nazwa: &str) -> Option<PathBuf> {
    let p = system::pathlib(OsStr::new(nazwa));
    let suf = super::util::sufiks_py(&p).to_lowercase();
    if (suf == ".json" || suf == ".cube") && p.is_absolute() {
        return p.is_file().then_some(p);
    }
    if !NAZWA_LOOKU_RE.is_match(nazwa) {
        return None;
    }
    for d in kolor_looki_katalogi() {
        for ext in [".json", ".cube"] {
            let f = system::pathlib(d.join(format!("{nazwa}{ext}")).as_os_str());
            if f.is_file() {
                return Some(f);
            }
        }
    }
    None
}

pub fn kolor_look_domyslne(nazwa: &str) -> Value {
    let p = kolor_look_plik(nazwa);
    let mut rec: Map<String, Value> = Map::new();
    if let Some(p) = &p
        && super::util::sufiks_py(p).to_lowercase() == ".json"
        && let Ok(tekst) = fs::read_to_string(p)
        && let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&tekst)
    {
        rec = m;
    }
    let wyk = match kolor_norm(&Value::Object({
        let mut m = Map::new();
        m.insert(
            "wykonczenie".to_owned(),
            rec.get("wykonczenie").cloned().unwrap_or(Value::Null),
        );
        m
    })) {
        Some(v) => v
            .get("wykonczenie")
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new())),
        None => Value::Object(Map::new()),
    };
    let wyk = if super::util::prawda(&wyk) {
        wyk
    } else {
        Value::Object(Map::new())
    };
    let mut out = Map::new();
    out.insert(
        "sila".to_owned(),
        fnum(py_round(num_val(rec.get("sila"), 0.0, 1.0, KOLOR_LOOK_SILA), 3)),
    );
    out.insert("wykonczenie".to_owned(), wyk);
    Value::Object(out)
}

type LutKoloru = Vec<(f64, f64, f64)>;

fn kolor_cube_wczytaj(path: &Path) -> Result<(usize, LutKoloru), String> {
    let tekst = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut n = 0usize;
    let mut lut = Vec::new();
    for line in tekst.lines() {
        let s = line.trim();
        if s.starts_with("LUT_3D_SIZE") {
            let parts: Vec<&str> = s.split_whitespace().collect();
            if parts.len() < 2 {
                return Err(format!("{}: zły plik .cube (0 wierszy, rozmiar 0)", path.display()));
            }
            n = parts[1].parse().unwrap_or(0);
        } else if !s.is_empty()
            && (s.chars().next().is_some_and(|c| c.is_ascii_digit()) || s.starts_with('-') || s.starts_with('.'))
        {
            let parts: Vec<&str> = s.split_whitespace().collect();
            if parts.len() < 3 {
                return Err(format!(
                    "{}: zły plik .cube ({} wierszy, rozmiar {})",
                    path.display(),
                    lut.len(),
                    n
                ));
            }
            let r = parts[0].parse::<f64>().map_err(|e| e.to_string())?;
            let g = parts[1].parse::<f64>().map_err(|e| e.to_string())?;
            let b = parts[2].parse::<f64>().map_err(|e| e.to_string())?;
            lut.push((r, g, b));
        }
    }
    if n < 2 || lut.len() != n * n * n {
        return Err(format!(
            "{}: zły plik .cube ({} wierszy, rozmiar {})",
            path.display(),
            lut.len(),
            n
        ));
    }
    Ok((n, lut))
}

fn kolor_cube_probka(n: usize, lut: Vec<(f64, f64, f64)>) -> impl Fn(f64, f64, f64) -> (f64, f64, f64) + Send + Sync {
    let nn = n * n;
    let m = n - 1;
    move |r: f64, g: f64, b: f64| {
        let x = r.clamp(0.0, 1.0) * m as f64;
        let y = g.clamp(0.0, 1.0) * m as f64;
        let z = b.clamp(0.0, 1.0) * m as f64;
        let i = (x as usize).min(m - 1);
        let j = (y as usize).min(m - 1);
        let k = (z as usize).min(m - 1);
        let (fx, fy, fz) = (x - i as f64, y - j as f64, z - k as f64);
        let o = i + n * j + nn * k;
        let c0 = lut[o];
        let c7 = lut[o + 1 + n + nn];
        let (a, b_, wa, wb, w0, w7) = if fx >= fy {
            if fy >= fz {
                (lut[o + 1], lut[o + 1 + n], fx - fy, fy - fz, 1.0 - fx, fz)
            } else if fx >= fz {
                (lut[o + 1], lut[o + 1 + nn], fx - fz, fz - fy, 1.0 - fx, fy)
            } else {
                (lut[o + nn], lut[o + 1 + nn], fz - fx, fx - fy, 1.0 - fz, fy)
            }
        } else if fz >= fy {
            (lut[o + nn], lut[o + n + nn], fz - fy, fy - fx, 1.0 - fz, fx)
        } else if fz >= fx {
            (lut[o + n], lut[o + n + nn], fy - fz, fz - fx, 1.0 - fy, fx)
        } else {
            (lut[o + n], lut[o + 1 + n], fy - fx, fx - fz, 1.0 - fy, fz)
        };
        let mix = |p: f64, q: f64, s: f64, t: f64| w0 * p + wa * q + wb * s + w7 * t;
        (
            mix(c0.0, a.0, b_.0, c7.0),
            mix(c0.1, a.1, b_.1, c7.1),
            mix(c0.2, a.2, b_.2, c7.2),
        )
    }
}

type FunkcjaKoloru = Box<dyn Fn(f64, f64, f64) -> (f64, f64, f64) + Send + Sync>;

fn kolor_look_fn(nazwa: &str) -> Option<FunkcjaKoloru> {
    let p = kolor_look_plik(nazwa)?;
    if super::util::sufiks_py(&p).to_lowercase() == ".cube" {
        let (n, lut) = kolor_cube_wczytaj(&p).ok()?;
        let f = kolor_cube_probka(n, lut);
        return Some(Box::new(f));
    }
    let tekst = fs::read_to_string(&p).ok()?;
    let rec: Value = serde_json::from_str(&tekst).ok()?;
    let grade = rec.get("grade").cloned().unwrap_or(Value::Null);
    let mut m = Map::new();
    if let Some(g) = grade.as_object() {
        for (k, v) in g {
            if k != "look" && k != "wykonczenie" {
                m.insert(k.clone(), v.clone());
            }
        }
    }
    let k = kolor_norm(&Value::Object(m));
    match k.as_ref().and_then(|v| v.as_object()).and_then(kolor_punkt) {
        Some(f) => Some(f),
        None => Some(Box::new(|r, g, b| (r, g, b))),
    }
}

fn trojka(k: &Map<String, Value>, klucz: &str, domyslne: [f64; 3]) -> [f64; 3] {
    match k.get(klucz).and_then(Value::as_array) {
        Some(a) if a.len() == 3 => [
            a[0].as_f64().unwrap_or(domyslne[0]),
            a[1].as_f64().unwrap_or(domyslne[1]),
            a[2].as_f64().unwrap_or(domyslne[2]),
        ],
        _ => domyslne,
    }
}

fn kolor_punkt(k: &Map<String, Value>) -> Option<FunkcjaKoloru> {
    if k.is_empty() {
        return None;
    }
    let log = matches!(k.get("wejscie"), Some(Value::String(s)) if s == "log");
    let t = k.get("odcien").and_then(Value::as_f64).unwrap_or(0.0) / 100.0;
    let bal = trojka(k, "balans", [1.0, 1.0, 1.0]);
    let ev = 2f64.powf(k.get("ekspozycja").and_then(Value::as_f64).unwrap_or(0.0));
    let zysk = [
        (ev * bal[0] * (1.0 + 0.075 * t)).powf(1.0 / 2.4),
        (ev * bal[1] * (1.0 - 0.15 * t)).powf(1.0 / 2.4),
        (ev * bal[2] * (1.0 + 0.075 * t)).powf(1.0 / 2.4),
    ];
    let lin = zysk.iter().any(|z| (z - 1.0).abs() > 1e-9);
    const KOL: f64 = 0.8;
    let ramie = [
        (zysk[0] - KOL) / (1.0 - KOL),
        (zysk[1] - KOL) / (1.0 - KOL),
        (zysk[2] - KOL) / (1.0 - KOL),
    ];
    let stare = kolor_tabele(&Value::Object(k.clone()));
    let mac = match stare.as_ref() {
        Some((_, s)) if (*s - 1.0).abs() > 1e-6 => Some(kolor_macierz(*s)),
        _ => None,
    };
    let sl = trojka(k, "swiatla", [1.0, 1.0, 1.0]);
    let of = trojka(k, "cienie", [0.0, 0.0, 0.0]);
    let pw = trojka(k, "srodek", [1.0, 1.0, 1.0]);
    let cdl = ["swiatla", "cienie", "srodek"].iter().any(|x| k.contains_key(*x));
    let mut master: Option<Vec<f64>> = None;
    let mut krr: Option<Vec<f64>> = None;
    let mut krg: Option<Vec<f64>> = None;
    let mut krb: Option<Vec<f64>> = None;
    let mut kr = false;
    if let Some(krzywe) = k.get("krzywe").and_then(Value::as_object) {
        for (klucz, cel) in [
            ("master", &mut master),
            ("r", &mut krr),
            ("g", &mut krg),
            ("b", &mut krb),
        ] {
            if let Some(arr) = krzywe.get(klucz).and_then(Value::as_array) {
                let pts: Vec<(f64, f64)> = arr
                    .iter()
                    .filter_map(|p| {
                        let p = p.as_array()?;
                        if p.len() < 2 {
                            return None;
                        }
                        Some((p[0].as_f64()?, p[1].as_f64()?))
                    })
                    .collect();
                if pts.len() >= 2 {
                    *cel = Some(krzywa_tab(&pts, 1024));
                    kr = true;
                }
            }
        }
    }
    let mut odc: Vec<(f64, f64)> = Vec::new();
    if let Some(odcienie) = k.get("odcienie").and_then(Value::as_object) {
        for (nazwa, srodek) in KOLOR_ODCIENIE {
            if let Some(v) = odcienie.get(nazwa).and_then(Value::as_f64) {
                odc.push((srodek, v / 100.0));
            }
        }
    }
    let gest = 1.0 + k.get("gestosc").and_then(Value::as_f64).unwrap_or(0.0) / 100.0;
    let vib = k.get("vibrance").and_then(Value::as_f64).unwrap_or(0.0) / 100.0;
    let lk = k.get("look").and_then(Value::as_object);
    let look = lk
        .and_then(|m| m.get("nazwa"))
        .and_then(Value::as_str)
        .and_then(kolor_look_fn);
    let sila = lk.and_then(|m| m.get("sila")).and_then(Value::as_f64).unwrap_or(0.0);
    let skora = k.get("skora").and_then(Value::as_f64).unwrap_or(0.6);
    let tworcze = cdl || kr || !odc.is_empty() || gest != 1.0 || vib != 0.0 || look.is_some();
    if !(log || lin || stare.is_some() || tworcze) {
        return None;
    }
    let tab_stare: Option<[Vec<f64>; 3]> = stare.as_ref().map(|(tab, _)| {
        let get = |ch: &str| -> Vec<f64> {
            tab.get(ch)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_f64).collect())
                .unwrap_or_default()
        };
        [get("r"), get("g"), get("b")]
    });
    let f = move |mut r: f64, mut g: f64, mut b: f64| -> (f64, f64, f64) {
        if log {
            (r, g, b) = apple_log(r, g, b);
        }
        if lin {
            let mut c = [r * zysk[0], g * zysk[1], b * zysk[2]];
            for q in 0..3 {
                if zysk[q] > 1.0 && c[q] > KOL {
                    let u = (c[q] - KOL) / (zysk[q] - KOL);
                    c[q] = KOL + (1.0 - KOL) * u * ramie[q] / (1.0 + (ramie[q] - 1.0) * u);
                }
                c[q] = c[q].clamp(0.0, 1.0);
            }
            r = c[0];
            g = c[1];
            b = c[2];
        }
        if let Some(tab) = &tab_stare {
            r = odcinki(&tab[0], r);
            g = odcinki(&tab[1], g);
            b = odcinki(&tab[2], b);
            if let Some(m) = &mac {
                let nr = (m[0][0] * r + m[0][1] * g + m[0][2] * b).clamp(0.0, 1.0);
                let ng = (m[1][0] * r + m[1][1] * g + m[1][2] * b).clamp(0.0, 1.0);
                let nb = (m[2][0] * r + m[2][1] * g + m[2][2] * b).clamp(0.0, 1.0);
                r = nr;
                g = ng;
                b = nb;
            }
        }
        if !tworcze {
            return (r, g, b);
        }
        if cdl {
            let vals = [r, g, b];
            let mut out = [0.0; 3];
            for q in 0..3 {
                out[q] = (vals[q] * sl[q] + of[q]).max(0.0).powf(pw[q]);
            }
            r = out[0];
            g = out[1];
            b = out[2];
        }
        let (r0, g0, b0) = (r, g, b);
        if let Some(m) = &master {
            r = z_tabeli(m, r);
            g = z_tabeli(m, g);
            b = z_tabeli(m, b);
        }
        if let Some(t) = &krr {
            r = z_tabeli(t, r);
        }
        if let Some(t) = &krg {
            g = z_tabeli(t, g);
        }
        if let Some(t) = &krb {
            b = z_tabeli(t, b);
        }
        if !odc.is_empty() {
            let (h, _s, _v) = hsv(r, g, b);
            let mut m = 1.0;
            for (srodek, v) in &odc {
                let d = ((h - *srodek + 180.0).rem_euclid(360.0) - 180.0).abs();
                if d < KOLOR_ODCIEN_SZER {
                    m += *v * 0.5 * (1.0 + (std::f64::consts::PI * d / KOLOR_ODCIEN_SZER).cos());
                }
            }
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let m = m.max(0.0);
            r = y + (r - y) * m;
            g = y + (g - y) * m;
            b = y + (b - y) * m;
        }
        if gest != 1.0 {
            let v = r.max(g).max(b);
            r = (v - (v - r) * gest).max(0.0);
            g = (v - (v - g) * gest).max(0.0);
            b = (v - (v - b) * gest).max(0.0);
        }
        if vib != 0.0 {
            let (_h, s, _v) = hsv(r, g, b);
            let m = 1.0 + vib * (1.0 - s.min(1.0)).powi(2) * (1.0 - 0.5 * skora_waga(r, g, b));
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            r = y + (r - y) * m;
            g = y + (g - y) * m;
            b = y + (b - y) * m;
        }
        if let Some(look) = &look {
            let (lr, lg, lb) = look(r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
            r += sila * (lr - r);
            g += sila * (lg - g);
            b += sila * (lb - b);
        }
        if skora != 0.0 {
            let sw = skora_waga(r0, g0, b0);
            if sw > 0.0 {
                let w = skora * sw;
                let v = (skora / 0.6).min(1.0) * (3.0 * sw).min(1.0);
                let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let (mut cb, mut cr) = (b - y, r - y);
                let y0 = 0.2126 * r0 + 0.7152 * g0 + 0.0722 * b0;
                let (cb0, cr0) = (b0 - y0, r0 - y0);
                let mut d = cr.atan2(cb) - cr0.atan2(cb0);
                d = (d + std::f64::consts::PI).rem_euclid(2.0 * std::f64::consts::PI) - std::f64::consts::PI;
                let (cs, sn) = ((-d * w).cos(), (-d * w).sin());
                let (ncb, ncr) = (cb * cs - cr * sn, cb * sn + cr * cs);
                cb = ncb;
                cr = ncr;
                let c = cb.hypot(cr);
                let cmax = cb0.hypot(cr0) * (1.0 + SKORA_CHROMA);
                if c > cmax {
                    let k = 1.0 - v * (1.0 - cmax / c);
                    cb *= k;
                    cr *= k;
                }
                let mut y = y;
                if y < y0 - SKORA_JASNOSC {
                    y += v * (y0 - SKORA_JASNOSC - y);
                }
                r = y + cr;
                b = y + cb;
                g = (y - 0.2126 * r - 0.0722 * b) / 0.7152;
            }
        }
        (r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0))
    };
    Some(Box::new(f))
}

pub fn kolor_lut(raw: &Value, n: usize) -> Option<Vec<(f64, f64, f64)>> {
    let norm = kolor_norm(raw)?;
    let f = kolor_punkt(norm.as_object()?)?;
    let s: Vec<f64> = (0..n).map(|i| i as f64 / (n - 1) as f64).collect();
    let mut out = Vec::with_capacity(n * n * n);
    for &b in &s {
        for &g in &s {
            for &r in &s {
                out.push(f(r, g, b));
            }
        }
    }
    Some(out)
}

pub fn kolor_cube_tekst(lut: &[(f64, f64, f64)], n: usize, tytul: &str) -> String {
    let mut out = format!("TITLE \"{tytul}\"\nLUT_3D_SIZE {n}\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n");
    for (r, g, b) in lut {
        out.push_str(&format!("{r:.6} {g:.6} {b:.6}\n"));
    }
    out
}

fn mtime_ns_meta(meta: &fs::Metadata) -> i128 {
    match meta.modified() {
        Ok(t) => match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        },
        Err(_) => 0,
    }
}

fn silnik_mtime_ns(plugin_dir: &Path) -> i128 {
    let mut kandydaci = vec![plugin_dir.join("edytor.py")];
    if let Some(v) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        kandydaci.push(
            system::pathlib(v.as_os_str())
                .join("hq")
                .join("plugin")
                .join("edytor.py"),
        );
    }
    kandydaci.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("hq")
            .join("plugin")
            .join("edytor.py"),
    );
    for p in kandydaci {
        if let Ok(m) = fs::metadata(&p) {
            return mtime_ns_meta(&m);
        }
    }
    0
}

pub fn kolor_klucz(raw: &Value) -> Option<String> {
    let norm = kolor_norm(raw)?;
    let mut k = norm.as_object()?.clone();
    k.remove("wykonczenie");
    let lk = k.get("look").and_then(Value::as_object);
    let p = lk
        .and_then(|m| m.get("nazwa"))
        .and_then(Value::as_str)
        .and_then(kolor_look_plik);
    let znacznik = match &p {
        Some(p) => {
            let meta = fs::metadata(p).ok()?;
            Value::Array(vec![
                Value::String(tekst_sciezki(p)),
                Value::from(mtime_ns_meta(&meta) as i64),
                Value::from(meta.len()),
            ])
        }
        None => Value::Null,
    };
    let silnik = silnik_mtime_ns(&katalog_wtyczki()) as i64;
    let wartosc = Value::Array(vec![
        Value::from(KOLOR_WERSJA),
        Value::from(silnik),
        Value::Object(k),
        znacznik,
    ]);
    let tekst = dumps(&wartosc, true, true, None);
    let hex = sha256_hex(tekst.as_bytes());
    Some(hex.chars().take(20).collect())
}

pub fn kolor_lut_plik(raw: &Value, katalog: Option<&Path>) -> Option<PathBuf> {
    let klucz = kolor_klucz(raw)?;
    let d = katalog
        .map(|p| system::pathlib(p.as_os_str()))
        .unwrap_or_else(|| {
            std::env::var_os("JARVO_KOLOR_CACHE")
                .filter(|v| !v.is_empty())
                .map(|v| system::pathlib(v.as_os_str()))
                .unwrap_or_else(|| {
                    system::pathlib(super::util::tempdir().join("jarvo-kolor").as_os_str())
                })
        });
    let p = d.join(format!("{klucz}.cube"));
    if p.is_file() {
        return Some(p);
    }
    let lut = kolor_lut(raw, KOLOR_LUT_N)?;
    let _ = fs::create_dir_all(&d);
    let stem = super::util::stem_py(&p);
    let tmp = d.join(format!("{stem}.{}.tmp", std::process::id()));
    let tekst = kolor_cube_tekst(&lut, KOLOR_LUT_N, &klucz);
    if fs::write(&tmp, tekst.as_bytes()).is_err() {
        let _ = fs::remove_file(&tmp);
        return None;
    }
    if super::util::zamien(&tmp, &p).is_err() {
        let _ = fs::remove_file(&tmp);
        return None;
    }
    Some(p)
}

#[derive(Clone, Debug)]
pub struct HdrOpis {
    pub rodzaj: String,
    pub tonemap: bool,
    pub trc: String,
    pub prim: String,
    pub mat: String,
    pub range: String,
    pub uwaga: Option<String>,
}

pub fn sdr_filter(h: Option<&HdrOpis>) -> String {
    let Some(h) = h else {
        return String::new();
    };
    let wej = format!(
        "zscale=tin={}:pin={}:min={}:rin={}:t=linear:npl=100,format=gbrpf32le,zscale=p=bt709",
        h.trc, h.prim, h.mat, h.range
    );
    let mapa = if h.tonemap {
        format!(",tonemap=tonemap={TONEMAP}")
    } else {
        String::new()
    };
    format!("{wej}{mapa},zscale=t=bt709:m=bt709:r=tv,{SDR_KONIEC}")
}

pub fn sdr_16bit(sdr: &str) -> String {
    if let Some(poczatek) = sdr.strip_suffix(SDR_KONIEC) {
        format!("{poczatek}format=yuv444p16le")
    } else {
        sdr.to_owned()
    }
}

pub fn kolor_wejscie(raw: &Value, sdr: &str) -> String {
    let wej = kolor_norm(raw)
        .and_then(|v| v.get("wejscie").cloned())
        .and_then(|v| v.as_str().map(str::to_owned));
    match wej.as_deref() {
        Some("rec709") | Some("log") => String::new(),
        Some("hlg") if sdr.is_empty() => sdr_filter(Some(&HdrOpis {
            rodzaj: "hlg".to_owned(),
            tonemap: true,
            trc: "arib-std-b67".to_owned(),
            prim: "bt2020".to_owned(),
            mat: "bt2020nc".to_owned(),
            range: "tv".to_owned(),
            uwaga: None,
        })),
        Some("pq") if sdr.is_empty() => sdr_filter(Some(&HdrOpis {
            rodzaj: "pq".to_owned(),
            tonemap: true,
            trc: "smpte2084".to_owned(),
            prim: "bt2020".to_owned(),
            mat: "bt2020nc".to_owned(),
            range: "tv".to_owned(),
            uwaga: None,
        })),
        _ => sdr.to_owned(),
    }
}

pub fn kolor_wykonczenie(wyk: Option<&Value>, etykieta: &str, bok: i64) -> String {
    let pusta = Map::new();
    let w = wyk.and_then(Value::as_object).unwrap_or(&pusta);
    let e = etykieta;
    let liczba = |k: &str| w.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let mut out: Vec<String> = Vec::new();
    let ostrosc = liczba("ostrosc");
    if ostrosc > 0.0 {
        out.push(format!("cas=strength={}", f_liczba(0.6 * ostrosc)));
    } else if ostrosc < 0.0 {
        out.push(format!("gblur=sigma={}", f_liczba(-ostrosc * bok as f64 / 540.0)));
    }
    let winieta = liczba("winieta");
    if winieta != 0.0 {
        let k = WINIETA_ROG * winieta;
        let d = "hypot(2*(X+0.5)/W-1,((Y+0.5)/H-0.42)/0.58)/sqrt(2)";
        let m = format!("65535*(1-{}*pow(min(1,{d}),2.5))", f_liczba(k));
        let n = WINIETA_MASKA;
        out.push(format!(
            "split[{e}w0][{e}w1];[{e}w1]trim=end_frame=1,split[{e}w7][{e}w8];[{e}w7]scale={n}:{n}:flags=neighbor,\
format=gbrp16le,geq=r='{m}':g='{m}':b='{m}'[{e}w2];[{e}w2][{e}w8]scale2ref=flags=bilinear[{e}w3][{e}w4];\
[{e}w4]nullsink;[{e}w3]format=gbrp16le[{e}w5];[{e}w0]format=gbrp16le[{e}w6];\
[{e}w6][{e}w5]blend=all_mode=multiply"
        ));
    }
    let poswiata = liczba("poswiata");
    if poswiata != 0.0 {
        let s = POSWIATA_SKALA;
        let op = poswiata;
        out.push(format!(
            "split[{e}p0][{e}p1];[{e}p1]colorlevels=rimin=0.75:gimin=0.75:bimin=0.75,scale=iw/{s}:ih/{s}:flags=area,\
format=gbrp16le,gblur=sigma={},colorchannelmixer=rr={}:gg={}:bb={}[{e}p2];[{e}p2][{e}p0]scale2ref=flags=bilinear[{e}p3][{e}p4];\
[{e}p3]format=gbrp16le[{e}p5];[{e}p4]format=gbrp16le[{e}p6];[{e}p6][{e}p5]blend=all_mode=screen",
            f_liczba(bok as f64 / 16.0 / s as f64),
            f_liczba(op),
            f_liczba(op),
            f_liczba(op)
        ));
    }
    let deband = liczba("deband");
    if deband != 0.0 {
        let op = deband;
        out.push(format!(
            "split[{e}d0][{e}d1];[{e}d1]deband=1thr=0.015:2thr=0.015:3thr=0.015:range=16:blur=1,format=gbrp16le[{e}d2];\
[{e}d0]format=gbrp16le[{e}d3];[{e}d3][{e}d2]mix=inputs=2:weights='{} {}'",
            f_liczba(1.0 - op),
            f_liczba(op)
        ));
    }
    let ziarno = liczba("ziarno");
    if ziarno != 0.0 {
        out.push(format!(
            "gblur=sigma=0.4,format=yuv444p16le,noise=c0s={}:c0f=t",
            py_round_int(ziarno * 14.0).max(1)
        ));
    }
    out.join(",")
}

fn sciezka_filtra(p: &Path) -> Result<String, String> {
    let s = if cfg!(windows) {
        super::util::as_posix(p)
    } else {
        jarvo_rdzen::fundament::sciezka::tekst_sciezki(p)
    };
    if s.contains('\'') {
        return Err(format!("apostrof w ścieżce: {s}"));
    }
    Ok(format!("'{}'", s.replace(':', "\\:")))
}

pub fn kolor_filter(raw: &Value, etykieta: &str, bok: i64) -> Result<String, String> {
    let norm = kolor_norm(raw);
    let Some(norm) = norm else {
        return Ok(String::new());
    };
    let lut = kolor_lut_plik(&norm, None);
    let wyk = kolor_wykonczenie(norm.get("wykonczenie"), etykieta, bok);
    if lut.is_none() && wyk.is_empty() {
        return Ok(String::new());
    }
    let mut czesci: Vec<String> = Vec::new();
    czesci.push("format=gbrp16le".to_owned());
    if let Some(l) = lut {
        let sf = sciezka_filtra(&l)?;
        czesci.push(format!("lut3d=file={sf}:interp=tetrahedral"));
    }
    if !wyk.is_empty() {
        czesci.push(wyk);
    }
    Ok(czesci.join(","))
}

pub fn kolor_lancuch(raw: Option<&Value>, sdr: &str, bok: i64, etykieta: &str) -> Result<String, String> {
    let pusty = Value::Null;
    let raw = raw.unwrap_or(&pusty);
    let mut hd = kolor_wejscie(raw, sdr);
    let kol = kolor_filter(raw, etykieta, bok)?;
    if !kol.is_empty() && !hd.is_empty() {
        hd = sdr_16bit(&hd);
    }
    let mut out: Vec<String> = Vec::new();
    if !hd.is_empty() {
        out.push(hd);
    }
    if !kol.is_empty() {
        out.push(kol);
    }
    Ok(out.join(","))
}
