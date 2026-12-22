//! Tor koloru edytora (`edytor.py` i `plugin_api.py`): `kolor_norm`, tablica 3D LUT, łańcuchy filtrów, scopes,
//! pomiar signalstats i przybliżenie dla podglądu.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use jarvo_rdzen::fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona};
use jarvo_rdzen::fundament::sciezka::{rodzic_pathlib, zlacz, zlacz_wiele};
use jarvo_rdzen::fundament::skrot::hex;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::system;
use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::proces;
use super::py::{
    self, as_posix, max_f64, min_f64, num_value, py_f, round_f64, round_int, round_liczba, stem_pythona,
    str_sciezki, suffix_pythona,
};

const KOLOR_SUWAKI: [&str; 4] = ["brightness", "contrast", "saturation", "temperature"];
const KOLOR_X: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
const KOLOR_S: [f64; 5] = [0.0, -0.04, 0.0, 0.04, 0.0];
const KOLOR_WEJSCIA: [&str; 4] = ["rec709", "hlg", "pq", "log"];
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
const KOLOR_KRZYWE: [&str; 4] = ["master", "r", "g", "b"];
const KOLOR_KRZYWA_MAX: usize = 16;
const KOLOR_ODCIENIE: [(&str, i64); 8] = [
    ("czerwien", 0),
    ("pomarancz", 30),
    ("zolc", 60),
    ("zielen", 120),
    ("turkus", 180),
    ("niebieski", 225),
    ("fiolet", 270),
    ("magenta", 315),
];
const KOLOR_ODCIEN_SZER: f64 = 45.0;
const KOLOR_WYKONCZENIE: [(&str, f64, f64); 5] = [
    ("poswiata", 0.0, 1.0),
    ("deband", 0.0, 1.0),
    ("winieta", 0.0, 1.0),
    ("ostrosc", -1.0, 1.0),
    ("ziarno", 0.0, 1.0),
];
const KOLOR_LOOK_SILA: f64 = 0.35;
const KOLOR_LUT_N: usize = 33;
const KOLOR_WERSJA: i64 = 3;
const SKORA_ODCIEN: (f64, f64) = (18.0, 35.0);
const SKORA_CHROMA: f64 = 0.12;
const SKORA_JASNOSC: f64 = 0.02;
const WINIETA_ROG: f64 = 0.555;
const WINIETA_Y0: f64 = 0.42;
const WINIETA_MASKA: i64 = 128;
const POSWIATA_SKALA: f64 = 4.0;
const SDR_KONIEC: &str = "format=yuv420p";
const TONEMAP: &str = "mobius:param=0.5:desat=0";

static STATYSTYKI_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"lavfi\.signalstats\.(YAVG|YLOW|YHIGH|SATAVG)=([\d.]+)").expect("wzorzec signalstats")
});

fn styl_krzywa_lift(nazwa: &str) -> Option<(f64, f64)> {
    match nazwa {
        "naturalny" => Some((0.5, 0.0)),
        "cieply" => Some((0.6, 0.0)),
        "chlodny" => Some((0.0, 0.0)),
        "kinowy" => Some((1.0, 0.0)),
        "zywy" => Some((0.0, 0.0)),
        "czb" => Some((0.6, 0.0)),
        "wyblakly" => Some((0.0, 0.07)),
        _ => None,
    }
}

fn r4(v: f64) -> f64 {
    (v * 10000.0 + 0.5).floor() / 10000.0
}

fn clamp01(v: f64) -> f64 {
    min_f64(1.0, max_f64(0.0, v))
}

fn krzywa_norm(raw: Option<&Value>) -> Option<Vec<(py::Liczba, py::Liczba)>> {
    let Value::Array(lista) = raw? else {
        return None;
    };
    let mut pts: Vec<(py::Liczba, py::Liczba)> = Vec::new();
    for p in lista.iter().take(KOLOR_KRZYWA_MAX) {
        let Value::Array(pair) = p else { continue };
        if pair.len() != 2 {
            continue;
        }
        let x = round_liczba(
            num_value(Some(&pair[0]), py::Liczba::Int(0), py::Liczba::Int(1), py::Liczba::Int(-1)),
            4,
        );
        let y = round_liczba(
            num_value(Some(&pair[1]), py::Liczba::Int(0), py::Liczba::Int(1), py::Liczba::Int(0)),
            4,
        );
        if let Some(pos) = pts.iter().position(|(kx, _)| kx.f64() == x.f64()) {
            pts[pos].1 = y;
        } else {
            pts.push((x, y));
        }
    }
    pts.retain(|(x, _)| x.f64() != -1.0);
    pts.sort_by(|a, b| a.0.f64().total_cmp(&b.0.f64()));
    if pts.len() < 2 {
        return None;
    }
    let prosta = pts.iter().all(|(x, y)| (x.f64() - y.f64()).abs() < 1e-4)
        && pts[0].0.f64() == 0.0
        && pts[pts.len() - 1].0.f64() == 1.0;
    if prosta {
        return None;
    }
    Some(pts)
}

pub(super) fn kolor_norm(raw: &Value) -> Option<Map<String, Value>> {
    let Value::Object(raw) = raw else {
        return None;
    };
    let mut out = Map::new();
    if let Some(Value::String(s)) = raw.get("look")
        && styl_krzywa_lift(s).is_some()
    {
        out.insert("look".to_owned(), Value::String(s.clone()));
    }
    for k in KOLOR_SUWAKI {
        let l = num_value(
            raw.get(k),
            py::Liczba::Int(-100),
            py::Liczba::Int(100),
            py::Liczba::Int(0),
        );
        let v = (l.f64() + 0.5).floor() as i64;
        if v != 0 {
            out.insert(k.to_owned(), Value::from(v));
        }
    }
    if let Some(Value::String(w)) = raw.get("wejscie")
        && KOLOR_WEJSCIA.contains(&w.as_str())
    {
        out.insert("wejscie".to_owned(), Value::String(w.clone()));
    }
    for (k, lo, hi, n) in KOLOR_LICZBY {
        let l = num_value(
            raw.get(k),
            py::Liczba::Float(lo),
            py::Liczba::Float(hi),
            py::Liczba::Float(n),
        );
        let v = round_liczba(l, 4);
        if v.f64() != n {
            out.insert(k.to_owned(), v.wartosc());
        }
    }
    for (k, lo, hi, n) in KOLOR_TROJKI {
        let Some(Value::Array(arr)) = raw.get(k) else {
            continue;
        };
        if arr.len() != 3 {
            continue;
        }
        let mut vals = Vec::with_capacity(3);
        let mut rozne = false;
        for x in arr {
            let l = num_value(
                Some(x),
                py::Liczba::Float(lo),
                py::Liczba::Float(hi),
                py::Liczba::Float(n),
            );
            let v = round_liczba(l, 4);
            if v.f64() != n {
                rozne = true;
            }
            vals.push(v.wartosc());
        }
        if rozne {
            out.insert(k.to_owned(), Value::Array(vals));
        }
    }
    let pusta = Map::new();
    let kr = raw
        .get("krzywe")
        .and_then(Value::as_object)
        .unwrap_or(&pusta);
    let mut krzywe = Map::new();
    for k in KOLOR_KRZYWE {
        if let Some(p) = kr.get(k)
            && let Some(punkty) = krzywa_norm(Some(p))
        {
            let lista: Vec<Value> = punkty
                .iter()
                .map(|(x, y)| Value::Array(vec![x.wartosc(), y.wartosc()]))
                .collect();
            krzywe.insert(k.to_owned(), Value::Array(lista));
        }
    }
    if !krzywe.is_empty() {
        out.insert("krzywe".to_owned(), Value::Object(krzywe));
    }
    let od = raw
        .get("odcienie")
        .and_then(Value::as_object)
        .unwrap_or(&pusta);
    let mut odcienie = Map::new();
    for (k, _) in KOLOR_ODCIENIE {
        let l = num_value(
            od.get(k),
            py::Liczba::Int(-100),
            py::Liczba::Int(100),
            py::Liczba::Int(0),
        );
        let v = (l.f64() + 0.5).floor() as i64;
        if v != 0 {
            odcienie.insert(k.to_owned(), Value::from(v));
        }
    }
    if !odcienie.is_empty() {
        out.insert("odcienie".to_owned(), Value::Object(odcienie));
    }
    if let Some(lk) = raw.get("look").and_then(Value::as_object)
        && let Some(Value::String(nazwa)) = lk.get("nazwa")
    {
        let nazwa = system::py_strip(nazwa);
        if !nazwa.is_empty() {
            let l = num_value(
                lk.get("sila"),
                py::Liczba::Int(0),
                py::Liczba::Int(1),
                py::Liczba::Float(KOLOR_LOOK_SILA),
            );
            let s = round_liczba(l, 3);
            if s.f64() > 0.0 {
                let mut m = Map::new();
                m.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
                m.insert("sila".to_owned(), s.wartosc());
                out.insert("look".to_owned(), Value::Object(m));
            }
        }
    }
    let wk = raw
        .get("wykonczenie")
        .and_then(Value::as_object)
        .unwrap_or(&pusta);
    let mut wykonczenie = Map::new();
    for (k, lo, hi) in KOLOR_WYKONCZENIE {
        let l = num_value(
            wk.get(k),
            py::Liczba::Float(lo),
            py::Liczba::Float(hi),
            py::Liczba::Int(0),
        );
        let v = round_liczba(l, 3);
        if v.f64() != 0.0 {
            wykonczenie.insert(k.to_owned(), v.wartosc());
        }
    }
    if !wykonczenie.is_empty() {
        out.insert("wykonczenie".to_owned(), Value::Object(wykonczenie));
    }
    if out.is_empty() { None } else { Some(out) }
}

fn kolor_looki_katalogi(plugin_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(env) = std::env::var("JARVO_LOOKI") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for czesc in env.split(sep) {
            if !czesc.is_empty() {
                out.push(system::pathlib(OsStr::new(czesc)));
            }
        }
    }
    out.push(zlacz(plugin_dir, "looki"));
    if let Some(p1) = plugin_dir.parent()
        && let Some(p2) = p1.parent()
    {
        out.push(zlacz_wiele(
            &system::pathlib(p2.as_os_str()),
            &["profiles", "jarvo-wideo", "scripts", "looki"],
        ));
    }
    out.into_iter().filter(|p| p.is_dir()).collect()
}

fn poprawna_nazwa_looku(nazwa: &str) -> bool {
    let mut znaki = nazwa.chars();
    match znaki.next() {
        Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit() => {}
        _ => return false,
    }
    znaki.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub(super) fn look_plik(plugin_dir: &Path, nazwa: &str) -> Option<PathBuf> {
    kolor_look_plik(plugin_dir, nazwa)
}

fn kolor_look_plik(plugin_dir: &Path, nazwa: &str) -> Option<PathBuf> {
    let p = system::pathlib(OsStr::new(nazwa));
    let suf = suffix_pythona(&p).to_lowercase();
    if (suf == ".json" || suf == ".cube") && p.is_absolute() {
        return if p.is_file() { Some(p) } else { None };
    }
    if !poprawna_nazwa_looku(nazwa) {
        return None;
    }
    for d in kolor_looki_katalogi(plugin_dir) {
        for ext in [".json", ".cube"] {
            let k = zlacz(&d, &format!("{nazwa}{ext}"));
            if k.is_file() {
                return Some(k);
            }
        }
    }
    None
}

fn kolor_look_domyslne(plugin_dir: &Path, nazwa: &str) -> Result<Map<String, Value>, ()> {
    let p = kolor_look_plik(plugin_dir, nazwa);
    let mut rec = Map::new();
    if let Some(p) = p
        && suffix_pythona(&p).to_lowercase() == ".json"
    {
        match std::fs::read_to_string(&p) {
            Ok(t) => match py::parsuj_json_tekst(&t) {
                Some(Value::Object(m)) => rec = m,
                Some(_) => return Err(()),
                None => rec = Map::new(),
            },
            Err(_) => rec = Map::new(),
        }
    }
    let sila = round_liczba(
        num_value(
            rec.get("sila"),
            py::Liczba::Int(0),
            py::Liczba::Int(1),
            py::Liczba::Float(KOLOR_LOOK_SILA),
        ),
        3,
    );
    let mut wej = Map::new();
    wej.insert(
        "wykonczenie".to_owned(),
        rec.get("wykonczenie").cloned().unwrap_or(Value::Null),
    );
    let wyk = match kolor_norm(&Value::Object(wej)) {
        Some(g) => g.get("wykonczenie").cloned().unwrap_or(Value::Object(Map::new())),
        None => Value::Object(Map::new()),
    };
    let wyk = if prawdziwa(&wyk) {
        wyk
    } else {
        Value::Object(Map::new())
    };
    let mut out = Map::new();
    out.insert("sila".to_owned(), sila.wartosc());
    out.insert("wykonczenie".to_owned(), wyk);
    Ok(out)
}

pub(super) fn kolor_looki_wlasne(jarvo_dir: &Path) -> PathBuf {
    let baza = match proces::var_os_niepuste("JARVO_WIDEO_CACHE") {
        Some(v) => system::pathlib(&v),
        None => zlacz_wiele(jarvo_dir, &["cache", "wideo"]),
    };
    zlacz(&baza, "looki")
}

fn kolor_looki(plugin_dir: &Path, jarvo_dir: &Path) -> Result<Vec<Value>, ()> {
    let wlasne = kolor_looki_wlasne(jarvo_dir);
    let mut out = Vec::new();
    let mut byly: HashSet<PathBuf> = HashSet::new();
    let mut dirs = kolor_looki_katalogi(plugin_dir);
    dirs.push(wlasne.clone());
    for d in dirs {
        if !d.is_dir() {
            continue;
        }
        let mut pliki: Vec<PathBuf> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let nazwa = e.file_name();
                if nazwa.to_string_lossy().ends_with(".json") {
                    pliki.push(e.path());
                }
            }
        }
        pliki.sort();
        for p in pliki {
            let res = system::realpath(p.as_os_str())
                .map(|r| system::pathlib(r.as_os_str()))
                .unwrap_or_else(|_| system::pathlib(p.as_os_str()));
            if !byly.insert(res) {
                continue;
            }
            let Ok(tekst) = std::fs::read_to_string(&p) else {
                continue;
            };
            let Some(Value::Object(rec)) = py::parsuj_json_tekst(&tekst) else {
                continue;
            };
            if !matches!(rec.get("grade"), Some(Value::Object(_))) {
                continue;
            }
            let stem = stem_pythona(&p);
            let nazwa = if kolor_look_plik(plugin_dir, &stem).as_deref() == Some(p.as_path()) {
                stem.clone()
            } else {
                as_posix(&p)
            };
            let do_czego = match rec.get("do_czego") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => String::new(),
            };
            let dom = kolor_look_domyslne(plugin_dir, &nazwa)?;
            let mut wpis = Map::new();
            wpis.insert("nazwa".to_owned(), Value::String(nazwa));
            wpis.insert("etykieta".to_owned(), Value::String(stem));
            wpis.insert("do_czego".to_owned(), Value::String(do_czego));
            for (k, v) in dom {
                wpis.insert(k, v);
            }
            wpis.insert(
                "wlasny".to_owned(),
                Value::Bool(system::pathlib(d.as_os_str()) == system::pathlib(wlasne.as_os_str())),
            );
            out.push(Value::Object(wpis));
        }
    }
    Ok(out)
}

pub(super) fn kolor_looki_lista(plugin_dir: &Path, jarvo_dir: &Path) -> Result<Vec<Value>, ()> {
    kolor_looki(plugin_dir, jarvo_dir)
}

pub(super) fn kolor_grade(
    raw: Option<&Value>,
    plugin_dir: &Path,
    jarvo_dir: &Path,
) -> Result<Option<Map<String, Value>>, ()> {
    let null = Value::Null;
    let Some(mut g) = kolor_norm(raw.unwrap_or(&null)) else {
        return Ok(None);
    };
    let nazwa = g
        .get("look")
        .and_then(Value::as_object)
        .and_then(|m| m.get("nazwa"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    if let Some(nazwa) = nazwa
        && system::isabs(OsStr::new(&nazwa))
    {
        let p = kolor_look_plik(plugin_dir, &nazwa);
        let mut dozwolone: HashSet<PathBuf> = HashSet::new();
        let mut dirs = kolor_looki_katalogi(plugin_dir);
        dirs.push(kolor_looki_wlasne(jarvo_dir));
        for d in dirs {
            if d.is_dir()
                && let Ok(r) = system::realpath(d.as_os_str())
            {
                dozwolone.insert(system::pathlib(r.as_os_str()));
            }
        }
        let ok = match p {
            Some(path) => match system::realpath(path.as_os_str()) {
                Ok(rp) => {
                    let rp = system::pathlib(rp.as_os_str());
                    dozwolone.contains(&rodzic_pathlib(&rp))
                }
                Err(_) => false,
            },
            None => false,
        };
        if !ok {
            let _ = g.remove("look");
            if g.is_empty() {
                return Ok(None);
            }
        }
    }
    Ok(Some(g))
}

#[derive(Clone, Copy)]
struct Tabele {
    r: [f64; 5],
    g: [f64; 5],
    b: [f64; 5],
}

fn kolor_tabele(k: &Map<String, Value>) -> Option<(Tabele, f64)> {
    let ma_look = matches!(k.get("look"), Some(Value::String(_)));
    let ma_suwak = KOLOR_SUWAKI.iter().any(|s| k.contains_key(*s));
    if !(ma_look || ma_suwak) {
        return None;
    }
    let (a, lift) = match k.get("look") {
        Some(Value::String(s)) => styl_krzywa_lift(s).unwrap_or((0.0, 0.0)),
        _ => (0.0, 0.0),
    };
    let kon = 1.0 + k.get("contrast").and_then(Value::as_f64).unwrap_or(0.0) / 100.0 * 0.35;
    let piv = k.get("pivot").and_then(Value::as_f64).unwrap_or(0.5);
    let jas = k.get("brightness").and_then(Value::as_f64).unwrap_or(0.0) / 100.0 * 0.2;
    let t = k.get("temperature").and_then(Value::as_f64).unwrap_or(0.0) / 100.0;
    let zysk = [1.0 + 0.10 * t, 1.0 + 0.02 * t, 1.0 - 0.12 * t];
    let sn = k.get("saturation").and_then(Value::as_f64).unwrap_or(0.0) / 100.0;
    let kanal = |z: f64| -> [f64; 5] {
        let mut ys = [0.0; 5];
        for i in 0..5 {
            let y = lift + (1.0 - lift) * (KOLOR_X[i] + a * KOLOR_S[i]);
            let y = (y - piv) * kon + piv + jas;
            ys[i] = r4(clamp01(y * z));
        }
        ys
    };
    let tab = Tabele {
        r: kanal(zysk[0]),
        g: kanal(zysk[1]),
        b: kanal(zysk[2]),
    };
    let s = r4(if sn < 0.0 { 1.0 + sn } else { 1.0 + 0.8 * sn });
    Some((tab, s))
}

fn kolor_macierz(s: f64) -> [[f64; 3]; 3] {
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
    if m < 2 {
        return vec![0.0; n + 1];
    }
    let d: Vec<f64> = (0..m - 1)
        .map(|i| (ys[i + 1] - ys[i]) / max_f64(xs[i + 1] - xs[i], 1e-6))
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
        if x <= xs[0] {
            out.push(ys[0]);
            continue;
        }
        if x >= xs[m - 1] {
            out.push(ys[m - 1]);
            continue;
        }
        while x > xs[j + 1] {
            j += 1;
        }
        let h = xs[j + 1] - xs[j];
        let u = (x - xs[j]) / h;
        let y = (1.0 + 2.0 * u) * (1.0 - u).powi(2) * ys[j]
            + u * (1.0 - u).powi(2) * h * t[j]
            + u * u * (3.0 - 2.0 * u) * ys[j + 1]
            + u * u * (u - 1.0) * h * t[j + 1];
        out.push(clamp01(y));
    }
    out
}

fn z_tabeli(tab: &[f64], v: f64) -> f64 {
    let n = tab.len().saturating_sub(1);
    if n == 0 {
        return 0.0;
    }
    let x = clamp01(v) * n as f64;
    let i = x as usize;
    if i >= n {
        tab[n]
    } else {
        tab[i] + (tab[i + 1] - tab[i]) * (x - i as f64)
    }
}

fn odcinki(ys: &[f64; 5], v: f64) -> f64 {
    let x = clamp01(v) * 4.0;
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
    if d >= SKORA_ODCIEN.1 || !(s > 0.08 && s < 0.85) || v <= 0.1 {
        return 0.0;
    }
    0.5 * (1.0 + (std::f64::consts::PI * d / SKORA_ODCIEN.1).cos())
        * min_f64(1.0, (s - 0.08) / 0.1)
        * min_f64(1.0, (0.85 - s) / 0.15)
        * min_f64(1.0, (v - 0.1) / 0.1)
}

fn apple_log(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    fn lin(p: f64) -> f64 {
        if p >= 0.20856 {
            2f64.powf((p - 0.69336945) / 0.08550479) - 0.00964052
        } else {
            (max_f64(p, 0.0) / 47.28711236).sqrt() - 0.05641088
        }
    }
    let a = lin(r);
    let c = lin(g);
    let e = lin(b);
    let out = [
        1.6605 * a - 0.5876 * c - 0.0728 * e,
        -0.1246 * a + 1.1329 * c - 0.0083 * e,
        -0.0182 * a - 0.1006 * c + 1.1187 * e,
    ];
    let f = |x: f64| -> f64 {
        if x > 0.0 {
            (max_f64(0.0, x * (1.0 + x / 256.0) / (1.0 + x))).powf(1.0 / 2.4)
        } else {
            0.0
        }
    };
    (f(out[0]), f(out[1]), f(out[2]))
}

fn kolor_cube_wczytaj(path: &Path) -> Result<(usize, Vec<(f64, f64, f64)>), ()> {
    let bajty = std::fs::read(path).map_err(|_| ())?;
    let tekst = String::from_utf8_lossy(&bajty);
    let mut n = 0usize;
    let mut lut = Vec::new();
    for line in py::linie_py(&tekst) {
        let s = system::py_strip(line);
        if s.starts_with("LUT_3D_SIZE") {
            let czesci: Vec<&str> = s.split_whitespace().collect();
            let token = *czesci.get(1).ok_or(())?;
            n = parsuj::<usize>(token).ok_or(())?;
        } else if let Some(pierwszy) = s.chars().next()
            && (pierwszy.is_ascii_digit() || pierwszy == '-' || pierwszy == '.')
        {
            let czesci: Vec<&str> = s.split_whitespace().take(3).collect();
            if czesci.len() < 3 {
                return Err(());
            }
            let r = parsuj::<f64>(czesci[0]).ok_or(())?;
            let g = parsuj::<f64>(czesci[1]).ok_or(())?;
            let b = parsuj::<f64>(czesci[2]).ok_or(())?;
            lut.push((r, g, b));
        }
    }
    if n < 2 || n.checked_mul(n).and_then(|x| x.checked_mul(n)) != Some(lut.len()) {
        return Err(());
    }
    Ok((n, lut))
}

enum LookFn {
    Cube { n: usize, lut: Vec<(f64, f64, f64)> },
    Punkt(Box<Punkt>),
    Identity,
}

impl LookFn {
    fn eval(&self, r: f64, g: f64, b: f64) -> Result<(f64, f64, f64), ()> {
        match self {
            Self::Identity => Ok((r, g, b)),
            Self::Punkt(p) => p.f(r, g, b),
            Self::Cube { n, lut } => {
                let n = *n;
                let nn = n * n;
                let m = n - 1;
                let x = clamp01(r) * m as f64;
                let y = clamp01(g) * m as f64;
                let z = clamp01(b) * m as f64;
                let i = (x as usize).min(m - 1);
                let j = (y as usize).min(m - 1);
                let k = (z as usize).min(m - 1);
                let fx = x - i as f64;
                let fy = y - j as f64;
                let fz = z - k as f64;
                let o = i + n * j + nn * k;
                let get = |idx: usize| -> Result<(f64, f64, f64), ()> { lut.get(idx).copied().ok_or(()) };
                let c0 = get(o)?;
                let c7 = get(o + 1 + n + nn)?;
                let (a, b_, wa, wb, w0, w7) = if fx >= fy {
                    if fy >= fz {
                        (get(o + 1)?, get(o + 1 + n)?, fx - fy, fy - fz, 1.0 - fx, fz)
                    } else if fx >= fz {
                        (get(o + 1)?, get(o + 1 + nn)?, fx - fz, fz - fy, 1.0 - fx, fy)
                    } else {
                        (get(o + nn)?, get(o + 1 + nn)?, fz - fx, fx - fy, 1.0 - fz, fy)
                    }
                } else if fz >= fy {
                    (get(o + nn)?, get(o + n + nn)?, fz - fy, fy - fx, 1.0 - fz, fx)
                } else if fz >= fx {
                    (get(o + n)?, get(o + n + nn)?, fy - fz, fz - fx, 1.0 - fy, fx)
                } else {
                    (get(o + n)?, get(o + 1 + n)?, fy - fx, fx - fz, 1.0 - fy, fz)
                };
                Ok((
                    w0 * c0.0 + wa * a.0 + wb * b_.0 + w7 * c7.0,
                    w0 * c0.1 + wa * a.1 + wb * b_.1 + w7 * c7.1,
                    w0 * c0.2 + wa * a.2 + wb * b_.2 + w7 * c7.2,
                ))
            }
        }
    }
}

fn look_fn_plik(path: &Path, plugin_dir: &Path) -> Result<LookFn, ()> {
    if suffix_pythona(path).to_lowercase() == ".cube" {
        let (n, lut) = kolor_cube_wczytaj(path)?;
        return Ok(LookFn::Cube { n, lut });
    }
    let tekst = std::fs::read_to_string(path).map_err(|_| ())?;
    let val = py::parsuj_json_tekst(&tekst).ok_or(())?;
    let rec = val.as_object().ok_or(())?;
    let pusta = Map::new();
    let grade = match rec.get("grade") {
        Some(v) if prawdziwa(v) => v.as_object().ok_or(())?,
        _ => &pusta,
    };
    let mut filtered = Map::new();
    for (k, v) in grade {
        if k != "look" && k != "wykonczenie" {
            filtered.insert(k.clone(), v.clone());
        }
    }
    let k = kolor_norm(&Value::Object(filtered));
    match kolor_punkt(k.as_ref(), plugin_dir)? {
        Some(p) => Ok(LookFn::Punkt(Box::new(p))),
        None => Ok(LookFn::Identity),
    }
}

fn trojka(v: Option<&Value>, domyslna: [f64; 3]) -> [f64; 3] {
    let Some(Value::Array(a)) = v else {
        return domyslna;
    };
    if a.len() != 3 {
        return domyslna;
    }
    let mut out = domyslna;
    for i in 0..3 {
        if let Some(x) = a[i].as_f64() {
            out[i] = x;
        }
    }
    out
}

fn punkty_z_value(v: &Value) -> Vec<(f64, f64)> {
    let Value::Array(lista) = v else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for p in lista {
        if let Value::Array(pair) = p
            && pair.len() == 2
            && let (Some(x), Some(y)) = (pair[0].as_f64(), pair[1].as_f64())
        {
            out.push((x, y));
        }
    }
    out
}

struct Punkt {
    log: bool,
    zysk: [f64; 3],
    lin: bool,
    ramie: [f64; 3],
    stare: Option<(Tabele, f64)>,
    mac: Option<[[f64; 3]; 3]>,
    sl: [f64; 3],
    of: [f64; 3],
    pw: [f64; 3],
    cdl: bool,
    master: Option<Vec<f64>>,
    krr: Option<Vec<f64>>,
    krg: Option<Vec<f64>>,
    krb: Option<Vec<f64>>,
    odc: Vec<(f64, f64)>,
    gest: f64,
    vib: f64,
    look: Option<LookFn>,
    sila: f64,
    skora: f64,
    tworcze: bool,
}

impl Punkt {
    fn f(&self, r: f64, g: f64, b: f64) -> Result<(f64, f64, f64), ()> {
        let (mut r, mut g, mut b) = (r, g, b);
        if self.log {
            let (nr, ng, nb) = apple_log(r, g, b);
            r = nr;
            g = ng;
            b = nb;
        }
        if self.lin {
            let mut c = [r * self.zysk[0], g * self.zysk[1], b * self.zysk[2]];
            for q in 0..3 {
                if self.zysk[q] > 1.0 && c[q] > 0.8 {
                    let u = (c[q] - 0.8) / (self.zysk[q] - 0.8);
                    c[q] = 0.8 + (1.0 - 0.8) * u * self.ramie[q] / (1.0 + (self.ramie[q] - 1.0) * u);
                }
            }
            r = clamp01(c[0]);
            g = clamp01(c[1]);
            b = clamp01(c[2]);
        }
        if let Some((tab, _)) = &self.stare {
            r = odcinki(&tab.r, r);
            g = odcinki(&tab.g, g);
            b = odcinki(&tab.b, b);
            if let Some(mac) = &self.mac {
                let nr = clamp01(mac[0][0] * r + mac[0][1] * g + mac[0][2] * b);
                let ng = clamp01(mac[1][0] * r + mac[1][1] * g + mac[1][2] * b);
                let nb = clamp01(mac[2][0] * r + mac[2][1] * g + mac[2][2] * b);
                r = nr;
                g = ng;
                b = nb;
            }
        }
        if !self.tworcze {
            return Ok((r, g, b));
        }
        if self.cdl {
            r = max_f64(0.0, r * self.sl[0] + self.of[0]).powf(self.pw[0]);
            g = max_f64(0.0, g * self.sl[1] + self.of[1]).powf(self.pw[1]);
            b = max_f64(0.0, b * self.sl[2] + self.of[2]).powf(self.pw[2]);
        }
        let (r0, g0, b0) = (r, g, b);
        if let Some(master) = &self.master {
            r = z_tabeli(master, r);
            g = z_tabeli(master, g);
            b = z_tabeli(master, b);
        }
        if let Some(krr) = &self.krr {
            r = z_tabeli(krr, r);
        }
        if let Some(krg) = &self.krg {
            g = z_tabeli(krg, g);
        }
        if let Some(krb) = &self.krb {
            b = z_tabeli(krb, b);
        }
        if !self.odc.is_empty() {
            let (h, _s, _v) = hsv(r, g, b);
            let mut m = 1.0;
            for (srodek, v) in &self.odc {
                let d = ((h - srodek + 180.0).rem_euclid(360.0) - 180.0).abs();
                if d < KOLOR_ODCIEN_SZER {
                    m += v * 0.5 * (1.0 + (std::f64::consts::PI * d / KOLOR_ODCIEN_SZER).cos());
                }
            }
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let m = max_f64(0.0, m);
            r = y + (r - y) * m;
            g = y + (g - y) * m;
            b = y + (b - y) * m;
        }
        if self.gest != 1.0 {
            let v = r.max(g).max(b);
            r = max_f64(0.0, v - (v - r) * self.gest);
            g = max_f64(0.0, v - (v - g) * self.gest);
            b = max_f64(0.0, v - (v - b) * self.gest);
        }
        if self.vib != 0.0 {
            let (_h, s, _v) = hsv(r, g, b);
            let m = 1.0
                + self.vib
                    * (1.0 - min_f64(1.0, s)).powi(2)
                    * (1.0 - 0.5 * skora_waga(r, g, b));
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            r = y + (r - y) * m;
            g = y + (g - y) * m;
            b = y + (b - y) * m;
        }
        if let Some(look) = &self.look {
            let (lr, lg, lb) = look.eval(clamp01(r), clamp01(g), clamp01(b))?;
            r += self.sila * (lr - r);
            g += self.sila * (lg - g);
            b += self.sila * (lb - b);
        }
        if self.skora != 0.0 {
            let sw = skora_waga(r0, g0, b0);
            if sw > 0.0 {
                let w = self.skora * sw;
                let v = min_f64(1.0, self.skora / 0.6) * min_f64(1.0, 3.0 * sw);
                let mut y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let mut cb = b - y;
                let mut cr = r - y;
                let y0 = 0.2126 * r0 + 0.7152 * g0 + 0.0722 * b0;
                let cb0 = b0 - y0;
                let cr0 = r0 - y0;
                let mut d = cr.atan2(cb) - cr0.atan2(cb0);
                d = (d + std::f64::consts::PI).rem_euclid(2.0 * std::f64::consts::PI) - std::f64::consts::PI;
                let cs = (-d * w).cos();
                let sn = (-d * w).sin();
                let cb2 = cb * cs - cr * sn;
                let cr2 = cb * sn + cr * cs;
                cb = cb2;
                cr = cr2;
                let c = cb.hypot(cr);
                let cmax = cb0.hypot(cr0) * (1.0 + SKORA_CHROMA);
                if c > cmax {
                    let k = 1.0 - v * (1.0 - cmax / c);
                    cb *= k;
                    cr *= k;
                }
                if y < y0 - SKORA_JASNOSC {
                    y += v * (y0 - SKORA_JASNOSC - y);
                }
                r = y + cr;
                b = y + cb;
                g = (y - 0.2126 * r - 0.0722 * b) / 0.7152;
            }
        }
        Ok((clamp01(r), clamp01(g), clamp01(b)))
    }
}

fn kolor_punkt(k: Option<&Map<String, Value>>, plugin_dir: &Path) -> Result<Option<Punkt>, ()> {
    let Some(k) = k else {
        return Ok(None);
    };
    if k.is_empty() {
        return Ok(None);
    }
    let log = matches!(k.get("wejscie"), Some(Value::String(s)) if s == "log");
    let t = k.get("odcien").and_then(Value::as_f64).unwrap_or(0.0) / 100.0;
    let bal = trojka(k.get("balans"), [1.0, 1.0, 1.0]);
    let ev = 2f64.powf(k.get("ekspozycja").and_then(Value::as_f64).unwrap_or(0.0));
    let zysk = [
        (ev * bal[0] * (1.0 + 0.075 * t)).powf(1.0 / 2.4),
        (ev * bal[1] * (1.0 - 0.15 * t)).powf(1.0 / 2.4),
        (ev * bal[2] * (1.0 + 0.075 * t)).powf(1.0 / 2.4),
    ];
    let lin = zysk.iter().any(|z| (z - 1.0).abs() > 1e-9);
    let kol = 0.8;
    let ramie = [
        (zysk[0] - kol) / (1.0 - kol),
        (zysk[1] - kol) / (1.0 - kol),
        (zysk[2] - kol) / (1.0 - kol),
    ];
    let stare = kolor_tabele(k);
    let mac = stare
        .as_ref()
        .filter(|(_, s)| (*s - 1.0).abs() > 1e-6)
        .map(|(_, s)| kolor_macierz(*s));
    let sl = trojka(k.get("swiatla"), [1.0, 1.0, 1.0]);
    let of = trojka(k.get("cienie"), [0.0, 0.0, 0.0]);
    let pw = trojka(k.get("srodek"), [1.0, 1.0, 1.0]);
    let cdl = k.contains_key("swiatla") || k.contains_key("cienie") || k.contains_key("srodek");
    let mut master = None;
    let mut krr = None;
    let mut krg = None;
    let mut krb = None;
    if let Some(Value::Object(kr)) = k.get("krzywe") {
        for (c, p) in kr {
            let punkty = punkty_z_value(p);
            let tab = krzywa_tab(&punkty, 1024);
            match c.as_str() {
                "master" => master = Some(tab),
                "r" => krr = Some(tab),
                "g" => krg = Some(tab),
                "b" => krb = Some(tab),
                _ => {}
            }
        }
    }
    let mut odc = Vec::new();
    if let Some(Value::Object(od)) = k.get("odcienie") {
        for (x, v) in od {
            if let Some((_, srodek)) = KOLOR_ODCIENIE.iter().find(|(n, _)| *n == x.as_str()) {
                odc.push((*srodek as f64, v.as_f64().unwrap_or(0.0) / 100.0));
            }
        }
    }
    let gest = 1.0 + k.get("gestosc").and_then(Value::as_f64).unwrap_or(0.0) / 100.0;
    let vib = k.get("vibrance").and_then(Value::as_f64).unwrap_or(0.0) / 100.0;
    let lk = k.get("look").and_then(Value::as_object);
    let (look, sila) = match lk {
        Some(lkm) => {
            let nazwa = lkm.get("nazwa").and_then(Value::as_str);
            let sila = lkm.get("sila").and_then(Value::as_f64).unwrap_or(0.0);
            let lf = match nazwa {
                Some(n) => match kolor_look_plik(plugin_dir, n) {
                    Some(p) => Some(look_fn_plik(&p, plugin_dir)?),
                    None => None,
                },
                None => None,
            };
            (lf, sila)
        }
        None => (None, 0.0),
    };
    let skora = k.get("skora").and_then(Value::as_f64).unwrap_or(0.6);
    let tworcze = cdl
        || master.is_some()
        || krr.is_some()
        || krg.is_some()
        || krb.is_some()
        || !odc.is_empty()
        || gest != 1.0
        || vib != 0.0
        || look.is_some();
    if !(log || lin || stare.is_some() || tworcze) {
        return Ok(None);
    }
    Ok(Some(Punkt {
        log,
        zysk,
        lin,
        ramie,
        stare,
        mac,
        sl,
        of,
        pw,
        cdl,
        master,
        krr,
        krg,
        krb,
        odc,
        gest,
        vib,
        look,
        sila,
        skora,
        tworcze,
    }))
}

fn kolor_lut(raw: &Value, n: usize, plugin_dir: &Path) -> Result<Option<Vec<(f64, f64, f64)>>, ()> {
    let k = kolor_norm(raw);
    let Some(punkt) = kolor_punkt(k.as_ref(), plugin_dir)? else {
        return Ok(None);
    };
    let s: Vec<f64> = (0..n).map(|i| i as f64 / (n - 1) as f64).collect();
    let mut out = Vec::with_capacity(n * n * n);
    for b in &s {
        for g in &s {
            for r in &s {
                out.push(punkt.f(*r, *g, *b)?);
            }
        }
    }
    Ok(Some(out))
}

fn silnik_mtime_ns(plugin_dir: &Path) -> i128 {
    let mut kandydaci = vec![zlacz(plugin_dir, "edytor.py")];
    if let Some(v) = proces::var_os_niepuste("JARVO_REPO") {
        kandydaci.push(zlacz_wiele(&system::pathlib(&v), &["hq", "plugin", "edytor.py"]));
    }
    kandydaci.push(zlacz_wiele(
        Path::new(env!("CARGO_MANIFEST_DIR")),
        &["..", "..", "hq", "plugin", "edytor.py"],
    ));
    for p in kandydaci {
        if let Ok(m) = std::fs::metadata(&p) {
            return py::mtime_ns(&m);
        }
    }
    0
}

fn kolor_klucz(raw: &Value, plugin_dir: &Path) -> Result<Option<String>, ()> {
    let Some(mut k) = kolor_norm(raw) else {
        return Ok(None);
    };
    let _ = k.remove("wykonczenie");
    let p = k
        .get("look")
        .and_then(Value::as_object)
        .and_then(|m| m.get("nazwa"))
        .and_then(Value::as_str)
        .and_then(|n| kolor_look_plik(plugin_dir, n));
    let znacznik = match p {
        Some(path) => {
            let meta = std::fs::metadata(&path).map_err(|_| ())?;
            Value::Array(vec![
                Value::String(str_sciezki(&path)),
                Value::from(py::mtime_ns(&meta) as i64),
                Value::from(meta.len()),
            ])
        }
        None => Value::Null,
    };
    let silnik = silnik_mtime_ns(plugin_dir) as i64;
    let tab = Value::Array(vec![
        Value::from(KOLOR_WERSJA),
        Value::from(silnik),
        Value::Object(k),
        znacznik,
    ]);
    let tekst = dumps(&tab, true, true, None);
    let hash = Sha256::digest(tekst.as_bytes());
    let h = hex(&hash);
    Ok(Some(h[..20].to_owned()))
}

fn kolor_cube_tekst(lut: &[(f64, f64, f64)], n: usize, tytul: &str) -> String {
    let mut out = format!("TITLE \"{tytul}\"\nLUT_3D_SIZE {n}\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n");
    for (r, g, b) in lut {
        let _ = writeln!(out, "{r:.6} {g:.6} {b:.6}");
    }
    out
}

fn kolor_lut_plik(raw: &Value, plugin_dir: &Path) -> Result<Option<PathBuf>, ()> {
    let Some(klucz) = kolor_klucz(raw, plugin_dir)? else {
        return Ok(None);
    };
    let d = match proces::var_os_niepuste("JARVO_KOLOR_CACHE") {
        Some(v) => system::pathlib(&v),
        None => zlacz(&py::tempdir(), "jarvo-kolor"),
    };
    let p = zlacz(&d, &format!("{klucz}.cube"));
    if p.is_file() {
        return Ok(Some(p));
    }
    let Some(lut) = kolor_lut(raw, KOLOR_LUT_N, plugin_dir)? else {
        return Ok(None);
    };
    std::fs::create_dir_all(&d).map_err(|_| ())?;
    let stem = stem_pythona(&p);
    let tmp = zlacz(&py::rodzic(&p), &format!("{stem}.{}.tmp", std::process::id()));
    let tekst = kolor_cube_tekst(&lut, KOLOR_LUT_N, &klucz);
    std::fs::write(&tmp, tekst.as_bytes()).map_err(|_| ())?;
    przenosne::zamien(&tmp, &p).map_err(|_| ())?;
    Ok(Some(p))
}

fn sciezka_filtra(p: &Path) -> Result<String, ()> {
    let s = if cfg!(windows) {
        as_posix(p)
    } else {
        str_sciezki(p)
    };
    if s.contains('\'') {
        return Err(());
    }
    Ok(format!("'{}'", s.replace(':', "\\:")))
}

fn kolor_wykonczenie(wyk: Option<&Map<String, Value>>, etykieta: &str, bok: i64) -> String {
    let f = |k: &str| -> f64 {
        wyk.and_then(|m| m.get(k))
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
    };
    let e = etykieta;
    let mut out: Vec<String> = Vec::new();
    let ostrosc = f("ostrosc");
    if ostrosc > 0.0 {
        out.push(format!("cas=strength={}", py_f(0.6 * ostrosc)));
    } else if ostrosc < 0.0 {
        out.push(format!("gblur=sigma={}", py_f(-ostrosc * bok as f64 / 540.0)));
    }
    let winieta = f("winieta");
    if winieta != 0.0 {
        let k = WINIETA_ROG * winieta;
        let d = format!(
            "hypot(2*(X+0.5)/W-1,((Y+0.5)/H-{WINIETA_Y0})/{})/sqrt(2)",
            1.0 - WINIETA_Y0
        );
        let m = format!("65535*(1-{}*pow(min(1,{d}),2.5))", py_f(k));
        let n = WINIETA_MASKA;
        out.push(format!(
            "split[{e}w0][{e}w1];[{e}w1]trim=end_frame=1,split[{e}w7][{e}w8];[{e}w7]scale={n}:{n}:flags=neighbor,format=gbrp16le,geq=r='{m}':g='{m}':b='{m}'[{e}w2];[{e}w2][{e}w8]scale2ref=flags=bilinear[{e}w3][{e}w4];[{e}w4]nullsink;[{e}w3]format=gbrp16le[{e}w5];[{e}w0]format=gbrp16le[{e}w6];[{e}w6][{e}w5]blend=all_mode=multiply"
        ));
    }
    let poswiata = f("poswiata");
    if poswiata != 0.0 {
        let s = POSWIATA_SKALA;
        out.push(format!(
            "split[{e}p0][{e}p1];[{e}p1]colorlevels=rimin=0.75:gimin=0.75:bimin=0.75,scale=iw/{s}:ih/{s}:flags=area,format=gbrp16le,gblur=sigma={},colorchannelmixer=rr={}:gg={}:bb={}[{e}p2];[{e}p2][{e}p0]scale2ref=flags=bilinear[{e}p3][{e}p4];[{e}p3]format=gbrp16le[{e}p5];[{e}p4]format=gbrp16le[{e}p6];[{e}p6][{e}p5]blend=all_mode=screen",
            py_f(bok as f64 / 16.0 / s),
            py_f(poswiata),
            py_f(poswiata),
            py_f(poswiata)
        ));
    }
    let deband = f("deband");
    if deband != 0.0 {
        out.push(format!(
            "split[{e}d0][{e}d1];[{e}d1]deband=1thr=0.015:2thr=0.015:3thr=0.015:range=16:blur=1,format=gbrp16le[{e}d2];[{e}d0]format=gbrp16le[{e}d3];[{e}d3][{e}d2]mix=inputs=2:weights='{} {}'",
            py_f(1.0 - deband),
            py_f(deband)
        ));
    }
    let ziarno = f("ziarno");
    if ziarno != 0.0 {
        let r = round_int(ziarno * 14.0).unwrap_or(0);
        let n = if r > 1 { r } else { 1 };
        out.push(format!(
            "gblur=sigma=0.4,format=yuv444p16le,noise=c0s={n}:c0f=t"
        ));
    }
    out.join(",")
}

fn kolor_filter(raw: &Value, etykieta: &str, bok: i64, plugin_dir: &Path) -> Result<String, ()> {
    let Some(k) = kolor_norm(raw) else {
        return Ok(String::new());
    };
    let k_val = Value::Object(k.clone());
    let lut = kolor_lut_plik(&k_val, plugin_dir)?;
    let wyk = kolor_wykonczenie(k.get("wykonczenie").and_then(Value::as_object), etykieta, bok);
    if lut.is_none() && wyk.is_empty() {
        return Ok(String::new());
    }
    let mut czesci: Vec<String> = vec!["format=gbrp16le".to_owned()];
    if let Some(p) = lut {
        let sc = sciezka_filtra(&p)?;
        czesci.push(format!("lut3d=file={sc}:interp=tetrahedral"));
    }
    if !wyk.is_empty() {
        czesci.push(wyk);
    }
    Ok(czesci.join(","))
}

fn sdr_filter_tonemap(trc: &str) -> String {
    format!(
        "zscale=tin={trc}:pin=bt2020:min=bt2020nc:rin=tv:t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap={TONEMAP},zscale=t=bt709:m=bt709:r=tv,{SDR_KONIEC}"
    )
}

pub(super) fn kolor_wejscie(raw: &Value, sdr: &str) -> String {
    let w = kolor_norm(raw)
        .and_then(|m| m.get("wejscie").cloned())
        .and_then(|v| v.as_str().map(str::to_owned));
    match w.as_deref() {
        Some("rec709" | "log") => String::new(),
        Some("hlg") if sdr.is_empty() => sdr_filter_tonemap("arib-std-b67"),
        Some("pq") if sdr.is_empty() => sdr_filter_tonemap("smpte2084"),
        _ => sdr.to_owned(),
    }
}

fn sdr_16bit(sdr: &str) -> String {
    match sdr.strip_suffix(SDR_KONIEC) {
        Some(prefix) => format!("{prefix}format=yuv444p16le"),
        None => sdr.to_owned(),
    }
}

pub(super) fn kolor_lancuch(
    raw: &Value,
    sdr: &str,
    bok: i64,
    etykieta: &str,
    plugin_dir: &Path,
) -> Result<String, ()> {
    let mut hd = kolor_wejscie(raw, sdr);
    let kol = kolor_filter(raw, etykieta, bok, plugin_dir)?;
    if !kol.is_empty() && !hd.is_empty() {
        hd = sdr_16bit(&hd);
    }
    let mut czesci = Vec::new();
    if !hd.is_empty() {
        czesci.push(hd);
    }
    if !kol.is_empty() {
        czesci.push(kol);
    }
    Ok(czesci.join(","))
}

pub(super) fn kolor_scopes_vf(raw: &Value, sdr: &str, plugin_dir: &Path) -> Result<String, ()> {
    let g = kolor_lancuch(raw, sdr, 360, "k", plugin_dir)?;
    let g = if g.is_empty() { String::new() } else { format!(",{g}") };
    Ok(format!(
        "scale=-2:360:flags=area{g},format=gbrp,split=4[o][a][b][c];[o]scale=640:360:force_original_aspect_ratio=decrease,pad=640:360:(ow-iw)/2:(oh-ih)/2[o2];[a]format=yuv444p,waveform=components=1:graticule=green:flags=numbers+dots:intensity=0.2,scale=640:360[w];[b]waveform=display=parade:components=7:graticule=green:flags=numbers:intensity=0.2:bgopacity=0,scale=640:360[p];[c]format=yuv444p,vectorscope=mode=color3:graticule=color:flags=name,scale=360:360,pad=640:360:140:0[v];[o2][w][p][v]xstack=inputs=4:layout=0_0|w0_0|0_h0|w0_h0"
    ))
}

pub(super) fn kolor_pomiar_cmd(
    src: &Path,
    a: f64,
    b: f64,
    ffmpeg: &OsStr,
    sdr: &str,
) -> Vec<std::ffi::OsString> {
    if crate::media::media_kind(src) == Some("image") {
        return vec![
            ffmpeg.to_owned(),
            "-nostdin".into(),
            "-hide_banner".into(),
            "-nostats".into(),
            "-loglevel".into(),
            "info".into(),
            "-i".into(),
            str_sciezki(src).into(),
            "-vf".into(),
            "scale=320:-2,signalstats,metadata=print".into(),
            "-frames:v".into(),
            "1".into(),
            "-f".into(),
            "null".into(),
            "-".into(),
        ];
    }
    let d = max_f64(0.1, b - a);
    let fps = min_f64(4.0, max_f64(0.5, 12.0 / d));
    let sdr_czesc = if sdr.is_empty() {
        String::new()
    } else {
        format!("{sdr},")
    };
    let vf = format!("fps={fps:.3},scale=320:-2,{sdr_czesc}signalstats,metadata=print");
    vec![
        ffmpeg.to_owned(),
        "-nostdin".into(),
        "-hide_banner".into(),
        "-nostats".into(),
        "-loglevel".into(),
        "info".into(),
        "-ss".into(),
        py_f(a).into(),
        "-t".into(),
        py_f(d).into(),
        "-i".into(),
        str_sciezki(src).into(),
        "-vf".into(),
        vf.into(),
        "-an".into(),
        "-f".into(),
        "null".into(),
        "-".into(),
    ]
}

pub(super) fn kolor_z_pomiaru(log: &str) -> Result<Option<Map<String, Value>>, ()> {
    let mut yavg = Vec::new();
    let mut ylow = Vec::new();
    let mut yhigh = Vec::new();
    let mut satavg = Vec::new();
    for m in STATYSTYKI_RE.captures_iter(log) {
        let klucz = m.get(1).map(|x| x.as_str()).unwrap_or("");
        let wartosc = m.get(2).map(|x| x.as_str()).unwrap_or("");
        let x = parsuj::<f64>(wartosc).ok_or(())?;
        match klucz {
            "YAVG" => yavg.push(x),
            "YLOW" => ylow.push(x),
            "YHIGH" => yhigh.push(x),
            "SATAVG" => satavg.push(x),
            _ => {}
        }
    }
    if yavg.is_empty() || ylow.is_empty() || yhigh.is_empty() || satavg.is_empty() {
        return Ok(None);
    }
    let srednia = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let yavg = srednia(&yavg);
    let ylow = srednia(&ylow);
    let yhigh = srednia(&yhigh);
    let sat = srednia(&satavg);
    let y = (yavg - 16.0) / 219.0;
    let zakres = (yhigh - ylow) / 219.0;
    let jas = if y < 0.40 {
        let r = round_int((0.45 - y) / 0.2 * 100.0).map_err(|_| ())?;
        if r < 30 { r } else { 30 }
    } else if y > 0.62 {
        let r = round_int((0.58 - y) / 0.2 * 100.0).map_err(|_| ())?;
        if r > -15 { r } else { -15 }
    } else {
        0
    };
    let kon = if zakres < 0.55 {
        let r = round_int((0.62 / max_f64(zakres, 0.2) - 1.0) / 0.35 * 100.0).map_err(|_| ())?;
        if r < 30 { r } else { 30 }
    } else {
        0
    };
    let nas = if sat < 14.0 {
        15
    } else if sat > 55.0 {
        -10
    } else {
        0
    };
    let mut kol = Map::new();
    kol.insert("brightness".to_owned(), Value::from(jas));
    kol.insert("contrast".to_owned(), Value::from(kon));
    kol.insert("saturation".to_owned(), Value::from(nas));
    let color = match kolor_norm(&Value::Object(kol)) {
        Some(m) => Value::Object(m),
        None => Value::Null,
    };
    let liczba_json = |x: f64| -> Value {
        serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
    };
    let mut pomiar = Map::new();
    pomiar.insert("jasnosc".to_owned(), liczba_json(round_f64(y, 3)));
    pomiar.insert("rozpietosc".to_owned(), liczba_json(round_f64(zakres, 3)));
    pomiar.insert("nasycenie".to_owned(), liczba_json(round_f64(sat, 1)));
    let mut out = Map::new();
    out.insert("color".to_owned(), color);
    out.insert("pomiar".to_owned(), Value::Object(pomiar));
    Ok(Some(out))
}

pub(super) fn kolor_przyblizenie(raw: &Value, plugin_dir: &Path) -> Result<Option<Value>, ()> {
    const N: usize = 9;
    let Some(lut) = kolor_lut(raw, N, plugin_dir)? else {
        return Ok(None);
    };
    let os_: Vec<(f64, f64, f64)> = (0..N).map(|i| lut[i + N * i + N * N * i]).collect();
    let kr: Vec<Vec<f64>> = (0..3)
        .map(|q| {
            os_.iter()
                .map(|p| {
                    let v = match q {
                        0 => p.0,
                        1 => p.1,
                        _ => p.2,
                    };
                    round_f64(v, 4)
                })
                .collect()
        })
        .collect();
    let krzywa = |tab: &[f64], v: f64| -> f64 {
        let x = v * (N - 1) as f64;
        let i = (x as usize).min(N - 2);
        tab[i] + (tab[i + 1] - tab[i]) * (x - i as f64)
    };
    let mut licz = 0.0;
    let mut mian = 0.0;
    for b in 0..N {
        for g in 0..N {
            for r in 0..N {
                let wartosci = [r, g, b];
                let mut c = [0.0; 3];
                for q in 0..3 {
                    c[q] = krzywa(&kr[q], wartosci[q] as f64 / (N - 1) as f64);
                }
                let y = 0.213 * c[0] + 0.715 * c[1] + 0.072 * c[2];
                let cel = lut[r + N * g + N * N * b];
                let cele = [cel.0, cel.1, cel.2];
                let mut suma_licz = 0.0;
                let mut suma_mian = 0.0;
                for q in 0..3 {
                    suma_licz += (cele[q] - y) * (c[q] - y);
                    suma_mian += (c[q] - y) * (c[q] - y);
                }
                licz += suma_licz;
                mian += suma_mian;
            }
        }
    }
    let s = if mian > 1e-9 {
        min_f64(2.5, max_f64(0.0, licz / mian))
    } else {
        1.0
    };
    let tab = |q: usize| -> Value {
        Value::Array(
            kr[q]
                .iter()
                .map(|x| serde_json::Number::from_f64(*x).map_or(Value::Null, Value::Number))
                .collect(),
        )
    };
    let mut out = Map::new();
    out.insert("r".to_owned(), tab(0));
    out.insert("g".to_owned(), tab(1));
    out.insert("b".to_owned(), tab(2));
    out.insert(
        "s".to_owned(),
        serde_json::Number::from_f64(round_f64(s, 4)).map_or(Value::Null, Value::Number),
    );
    Ok(Some(Value::Object(out)))
}

pub(super) fn kolor_looki_wideografa(home: &Path, plugin_dir: &Path) {
    let Some(skrypt) = proces::wideo_skrypt(home, plugin_dir, "kolor.py") else {
        return;
    };
    let looki = zlacz(&rodzic_pathlib(&skrypt), "looki");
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
    let nowy = str_sciezki(&looki);
    if !lista.iter().any(|x| *x == nowy) {
        lista.push(nowy);
    }
    let wynik = lista.join(sep);
    if std::env::var("JARVO_LOOKI").ok().as_deref() != Some(wynik.as_str()) {
        // SAFETY: wywoływane raz przy tworzeniu routera, przed wątkami roboczymi; w Pythonie ta sama zmiana przy imporcie modułu.
        unsafe {
            std::env::set_var("JARVO_LOOKI", wynik.as_str());
        }
    }
}
