//! `rytm.py`: rytm muzyki (BPM, siatka bitów, takty, drop, uderzenia perkusji) i kontrola cięć po renderze.
//!
//! Port 1:1 bez Pythona, PyO3 i numpy: obwiednia energii z ffmpeg liczy się na zwykłych tablicach,
//! progi, autokorelacja, faza, dopasowanie siatki i pasma perkusji jak w Pythonie.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, Dane};
use crate::projekt;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/rytm.json")).expect("schemat rytm.json"));
static SCHEMAT_SPRAWDZ: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/rytm-sprawdz.json")).expect("schemat rytm-sprawdz.json"));
static RE_PTS_TIME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"pts_time:([\d.]+)").expect("wzorzec pts_time"));

pub const SR: i64 = 8000;
pub const HOP: i64 = 80;
pub const ENV_SR: f64 = 100.0;
pub const TOL: f64 = 0.035;
pub const NAJ_ODSTEP: i64 = 16;

pub struct Pasmo {
    pub nazwa: &'static str,
    pub filtry: &'static [&'static str],
    pub sr: i64,
}

/// Pasma perkusji w kolejności jak w `PASMA` Pythona: stopa, werbel (ciało i trzask), talerz.
pub const PASMA: [Pasmo; 3] = [
    Pasmo {
        nazwa: "stopa",
        filtry: &["highpass=f=40,highpass=f=40,lowpass=f=160,lowpass=f=160"],
        sr: SR,
    },
    Pasmo {
        nazwa: "werbel",
        filtry: &[
            "highpass=f=150,highpass=f=150,lowpass=f=500,lowpass=f=500",
            "highpass=f=1000,highpass=f=1000,lowpass=f=3000,lowpass=f=3000",
        ],
        sr: SR,
    },
    Pasmo {
        nazwa: "talerz",
        filtry: &["highpass=f=6000,highpass=f=6000,lowpass=f=14000,lowpass=f=14000"],
        sr: 32000,
    },
];

fn f64_value(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn py_float(x: f64) -> String {
    if x.is_nan() {
        "nan".to_owned()
    } else if x.is_infinite() {
        if x > 0.0 { "inf".to_owned() } else { "-inf".to_owned() }
    } else {
        fjson::repr_float(x)
    }
}

fn sciezka(s: &str) -> PathBuf {
    system::pathlib(OsStr::new(s))
}

fn sort_float(v: &mut [f64]) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
}

fn py_slice_bounds(len: usize, start: i64, end: i64) -> (usize, usize) {
    let l = len as i64;
    let s = if start < 0 {
        (l + start).max(0)
    } else {
        start.min(l)
    };
    let e = if end < 0 {
        (l + end).max(0)
    } else {
        end.min(l)
    };
    let e = e.max(s);
    (s as usize, e as usize)
}

fn najblizszy(czasy: &[f64], t: f64) -> Option<f64> {
    let i = czasy.partition_point(|&x| x < t);
    let start = i.saturating_sub(1);
    let end = (i + 1).min(czasy.len());
    if start >= end {
        return None;
    }
    let mut best = czasy[start];
    let mut best_d = (best - t).abs();
    for &x in &czasy[start + 1..end] {
        let d = (x - t).abs();
        if d < best_d {
            best = x;
            best_d = d;
        }
    }
    Some(best)
}

// ---------------------------------------------------------------- obwiednia, uderzenia, tempo

pub fn envelope(
    path: &Path,
    start: f64,
    end: Option<f64>,
    af: Option<&str>,
    sr: i64,
) -> Result<Vec<f64>, BladSkryptu> {
    let mut cmd: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-v".to_owned(),
        "error".to_owned(),
        "-ss".to_owned(),
        py_float(start),
        "-i".to_owned(),
        edytor::tekst_sciezki(path),
    ];
    if let Some(e) = end {
        cmd.push("-t".to_owned());
        cmd.push(py_float(f64::max(0.1, e - start)));
    }
    cmd.push("-vn".to_owned());
    cmd.push("-ac".to_owned());
    cmd.push("1".to_owned());
    cmd.push("-ar".to_owned());
    cmd.push(sr.to_string());
    if let Some(f) = af {
        cmd.push("-af".to_owned());
        cmd.push(f.to_owned());
    }
    cmd.push("-f".to_owned());
    cmd.push("s16le".to_owned());
    cmd.push("-".to_owned());
    let out = Command::new(&cmd[0])
        .args(&cmd[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&cmd[0]))))?;
    let raw = out.stdout;
    if raw.len() < sr as usize {
        return Err(BladSkryptu::SystemExit(format!(
            "za mało dźwięku w {} (brak ścieżki audio?)",
            edytor::tekst_sciezki(path)
        )));
    }
    let mut pcm: Vec<i16> = Vec::with_capacity(raw.len() / 2);
    for b in raw[..raw.len() - raw.len() % 2].chunks_exact(2) {
        pcm.push(i16::from_le_bytes([b[0], b[1]]));
    }
    let hop = sr / 100;
    let hop_u = hop as usize;
    let mut out_env = Vec::new();
    if pcm.len() >= hop_u {
        let mut i = 0usize;
        while i + hop_u <= pcm.len() {
            let mut sum: i128 = 0;
            for &x in &pcm[i..i + hop_u] {
                let v = x as i128;
                sum += v * v;
            }
            out_env.push((sum as f64 / hop as f64).sqrt());
            i += hop_u;
        }
    }
    Ok(out_env)
}

pub fn onsets(env: &[f64]) -> Vec<f64> {
    let lg: Vec<f64> = env.iter().map(|&x| x.ln_1p()).collect();
    let mut out = vec![0.0; lg.len()];
    for i in 1..lg.len() {
        let start = i.saturating_sub(10);
        let n = i.min(10) as f64;
        let sum: f64 = lg[start..i].iter().sum();
        let r = sum / n;
        out[i] = (lg[i] - r).max(0.0);
    }
    out
}

pub fn tempo(on: &[f64], lo: i64, hi: i64) -> Result<f64, BladSkryptu> {
    let n = on.len();
    if n == 0 {
        return Err(traceback("ZeroDivisionError", "division by zero"));
    }
    let mean = on.iter().sum::<f64>() / n as f64;
    let x: Vec<f64> = on.iter().map(|&v| v - mean).collect();
    let mut best = -1e18f64;
    let mut best_bpm = 120.0f64;
    for bpm in lo..=hi {
        let bpm_f = bpm as f64;
        let lag = ENV_SR * 60.0 / bpm_f;
        let l0 = lag as i64;
        let frac = lag - l0 as f64;
        let mut s = 0.0f64;
        let l0u = l0.max(0) as usize;
        if n > l0u + 1 {
            for i in 0..(n - l0u - 1) {
                s += x[i] * (x[i + l0u] * (1.0 - frac) + x[i + l0u + 1] * frac);
            }
        }
        s /= f64::max(1.0, (n as i64 - l0) as f64);
        s *= 1.0 + 0.15 * (-((bpm_f - 118.0) / 30.0).powi(2)).exp();
        if s > best {
            best = s;
            best_bpm = bpm_f;
        }
    }
    let fine: Vec<f64> = (-9..=9).map(|d| best_bpm + d as f64 / 10.0).collect();
    let score = |bpm: f64| -> f64 {
        let lag = ENV_SR * 60.0 / bpm;
        let l0 = lag as i64;
        let frac = lag - l0 as f64;
        let l0u = l0.max(0) as usize;
        let mut s = 0.0f64;
        if n > l0u + 1 {
            for i in 0..(n - l0u - 1) {
                s += x[i] * (x[i + l0u] * (1.0 - frac) + x[i + l0u + 1] * frac);
            }
        }
        s
    };
    let mut best_fine = fine[0];
    let mut best_score = score(best_fine);
    for &b in &fine[1..] {
        let sc = score(b);
        if sc > best_score {
            best_score = sc;
            best_fine = b;
        }
    }
    Ok(edytor::zaokraglij(best_fine, 1))
}

pub fn phase(on: &[f64], bpm: f64) -> f64 {
    let period = ENV_SR * 60.0 / bpm;
    let mut best = -1.0f64;
    let mut best_off = 0.0f64;
    let steps = (period as i64).max(1);
    for k in 0..steps {
        let mut s = 0.0f64;
        let mut pos = k as f64;
        while pos < on.len() as f64 {
            let i = edytor::zaokraglij_do_int(pos);
            let start = (i - 1).max(0) as usize;
            let end = (i + 2).max(0).min(on.len() as i64) as usize;
            if start < end {
                let mut m = on[start];
                for &v in &on[start + 1..end] {
                    if v > m {
                        m = v;
                    }
                }
                s += m;
            }
            pos += period;
        }
        if s > best {
            best = s;
            best_off = k as f64;
        }
    }
    best_off / ENV_SR
}

pub fn refine(on: &[f64], first: f64, period: f64, dur: f64) -> (f64, f64) {
    let mut pts: Vec<(i64, f64, f64)> = Vec::new();
    let mut k = 0i64;
    while first + k as f64 * period < dur {
        let c = edytor::zaokraglij_do_int((first + k as f64 * period) * ENV_SR);
        let start = (c - 4).max(0);
        let end = (c + 5).min(on.len() as i64);
        if start < end {
            let mut i = start;
            let mut best_v = on[start as usize];
            for j in (start + 1)..end {
                if on[j as usize] > best_v {
                    best_v = on[j as usize];
                    i = j;
                }
            }
            if on[i as usize] > 0.0 {
                pts.push((k, i as f64 / ENV_SR, on[i as usize]));
            }
        }
        k += 1;
    }
    if pts.len() < 8 {
        return (first, period);
    }
    let mut wart: Vec<f64> = pts.iter().map(|p| p.2).collect();
    sort_float(&mut wart);
    let top = wart[wart.len() / 2];
    let pts: Vec<(i64, f64)> = pts
        .into_iter()
        .filter(|p| p.2 >= top)
        .map(|p| (p.0, p.1))
        .collect();
    let n = pts.len() as f64;
    let mk = pts.iter().map(|p| p.0 as f64).sum::<f64>() / n;
    let mt = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let var = pts.iter().map(|p| (p.0 as f64 - mk).powi(2)).sum::<f64>();
    if var == 0.0 {
        return (first, period);
    }
    let per = pts
        .iter()
        .map(|p| (p.0 as f64 - mk) * (p.1 - mt))
        .sum::<f64>()
        / var;
    if (per - period).abs() > period * 0.03 {
        return (first, period);
    }
    (f64::max(0.0, mt - per * mk), per)
}

pub fn downbeat(on: &[f64], beats: &[f64]) -> Result<i64, BladSkryptu> {
    let at = |t: f64| -> f64 {
        let i = edytor::zaokraglij_do_int(t * ENV_SR);
        let start = (i - 2).max(0) as usize;
        let end = (i + 3).max(0).min(on.len() as i64) as usize;
        if start < end {
            let mut m = on[start];
            for &v in &on[start + 1..end] {
                if v > m {
                    m = v;
                }
            }
            m
        } else {
            0.0
        }
    };
    let limit = beats.len().min(4);
    if limit == 0 {
        return Err(traceback("ValueError", "max() arg is an empty sequence"));
    }
    let mut best_k = 0usize;
    let mut best_s = f64::NEG_INFINITY;
    for k in 0..limit {
        let mut s = 0.0f64;
        let mut idx = k;
        while idx < beats.len() {
            s += at(beats[idx]);
            idx += 4;
        }
        if s > best_s {
            best_s = s;
            best_k = k;
        }
    }
    Ok(best_k as i64)
}

pub fn drop(env: &[f64], bars: &[f64]) -> Option<f64> {
    if bars.len() < 5 {
        return None;
    }
    let mean = |a: f64, b: f64| -> f64 {
        let i = (a * ENV_SR) as i64;
        let j = (b * ENV_SR) as i64;
        let (s, e) = py_slice_bounds(env.len(), i, j);
        if s >= e {
            0.0
        } else {
            env[s..e].iter().sum::<f64>() / (e - s) as f64
        }
    };
    let mut best = 0.0f64;
    let mut best_t: Option<f64> = None;
    for k in 2..bars.len() - 2 {
        let before = mean(bars[k - 2], bars[k]);
        let after = mean(bars[k], bars[k + 2]);
        if before > 0.0 {
            let ratio = after / before;
            if ratio > best {
                best = ratio;
                best_t = Some(bars[k]);
            }
        }
    }
    if best >= 1.25 { best_t } else { None }
}

pub fn piki(on: &[f64], odstep: f64) -> Vec<(f64, f64)> {
    let mut dodatnie: Vec<f64> = on.iter().copied().filter(|&v| v > 0.0).collect();
    if dodatnie.is_empty() {
        return Vec::new();
    }
    sort_float(&mut dodatnie);
    let idx = (0.95 * (dodatnie.len() as f64 - 1.0)) as usize;
    let prog = 0.3 * dodatnie[idx.min(dodatnie.len() - 1)];
    let mut kand: Vec<usize> = Vec::new();
    if on.len() >= 3 {
        for i in 1..on.len() - 1 {
            if on[i] >= prog && on[i] >= on[i - 1] && on[i] > on[i + 1] {
                kand.push(i);
            }
        }
    }
    kand.sort_by(|&a, &b| on[b].partial_cmp(&on[a]).unwrap_or(Ordering::Equal));
    let d = ((odstep * ENV_SR) as i64).max(1) as usize;
    let mut zajete = vec![false; on.len()];
    let mut wybrane: Vec<usize> = Vec::new();
    for i in kand {
        if !zajete[i] {
            wybrane.push(i);
            let start = (i as i64 - d as i64 + 1).max(0) as usize;
            let end = ((i as i64 + d as i64).min(on.len() as i64)).max(0) as usize;
            for j in start..end {
                zajete[j] = true;
            }
        }
    }
    wybrane.sort_unstable();
    let mut out = Vec::with_capacity(wybrane.len());
    for i in wybrane {
        let a = on[i - 1];
        let b = on[i];
        let c = on[i + 1];
        let mian = a - 2.0 * b + c;
        let off = if mian != 0.0 {
            (0.5 * (a - c) / mian).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        out.push(((i as f64 + off) / ENV_SR, b));
    }
    out
}

#[derive(Clone, Debug)]
pub struct Uderzenie {
    pub t: f64,
    pub s: f64,
    pub k: &'static str,
}

fn uderzenie_json(u: &Uderzenie) -> Value {
    let mut m = Map::new();
    m.insert("t".to_owned(), f64_value(u.t));
    m.insert("s".to_owned(), f64_value(u.s));
    m.insert("k".to_owned(), Value::String(u.k.to_owned()));
    Value::Object(m)
}

fn gora(x: &[f64]) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    let mut s = x.to_vec();
    sort_float(&mut s);
    let idx = (0.99 * (s.len() as f64 - 1.0)) as usize;
    s[idx.min(s.len() - 1)]
}

pub fn uderzenia_pasm(
    path: &Path,
    env: &[f64],
    start: f64,
    end: Option<f64>,
) -> Result<Vec<Uderzenie>, BladSkryptu> {
    let caly = {
        let g = gora(env);
        if g == 0.0 { 1.0 } else { g }
    };
    let mut wynik: Vec<Uderzenie> = Vec::new();
    for pasmo in &PASMA {
        let mut envs: Vec<Vec<f64>> = Vec::new();
        for &f in pasmo.filtry {
            envs.push(envelope(path, start, end, Some(f), pasmo.sr)?);
        }
        let min_gora = envs
            .iter()
            .map(|e| gora(e))
            .fold(f64::INFINITY, f64::min);
        let prog = if pasmo.nazwa == "talerz" { 0.01 } else { 0.05 };
        if min_gora < caly * prog {
            continue;
        }
        let ons: Vec<Vec<f64>> = envs.iter().map(|e| onsets(e)).collect();
        let n = ons.iter().map(|o| o.len()).min().unwrap_or(0);
        let mut on = Vec::with_capacity(n);
        for i in 0..n {
            let prod: f64 = ons.iter().map(|o| o[i]).product();
            on.push(prod.powf(1.0 / ons.len() as f64));
        }
        let gory: Vec<f64> = envs
            .iter()
            .map(|e| {
                let g = gora(e);
                if g == 0.0 { 1.0 } else { g }
            })
            .collect();
        let pk = piki(&on, if pasmo.nazwa == "talerz" { 0.05 } else { 0.08 });
        let o_max = {
            let m = pk.iter().map(|(_, v)| *v).fold(0.0f64, f64::max);
            if m == 0.0 { 1.0 } else { m }
        };
        for (t, v) in pk {
            let i = edytor::zaokraglij_do_int(t * ENV_SR).min(n as i64 - 1).max(0) as usize;
            let mut glos = f64::INFINITY;
            for (e, g) in envs.iter().zip(gory.iter()) {
                let s0 = (i as i64 - 1).max(0) as usize;
                let e0 = (i as i64 + 4).max(0).min(e.len() as i64) as usize;
                if s0 < e0 {
                    let mut mx = e[s0];
                    for &val in &e[s0 + 1..e0] {
                        if val > mx {
                            mx = val;
                        }
                    }
                    let r = mx / *g;
                    if r < glos {
                        glos = r;
                    }
                } else {
                    glos = 0.0;
                }
            }
            if glos >= 0.15 {
                let s_val = f64::min(1.0, (v / o_max * glos).sqrt());
                wynik.push(Uderzenie {
                    t: edytor::zaokraglij(start + t, 3),
                    s: edytor::zaokraglij(s_val, 2),
                    k: pasmo.nazwa,
                });
            }
        }
    }
    wynik.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(Ordering::Equal));
    Ok(wynik)
}

// ---------------------------------------------------------------- siatka

#[derive(Clone, Debug)]
pub struct Ocena {
    pub trafienia: f64,
    pub na_bitach: f64,
    pub na_polbitach: f64,
    pub stopa_na_bitach: f64,
    pub sredni_blad_ms: Option<f64>,
    pub dryf_ms: Option<f64>,
    pub ocena: &'static str,
}

impl Ocena {
    fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("trafienia".to_owned(), f64_value(self.trafienia));
        m.insert("na_bitach".to_owned(), f64_value(self.na_bitach));
        m.insert("na_polbitach".to_owned(), f64_value(self.na_polbitach));
        m.insert("stopa_na_bitach".to_owned(), f64_value(self.stopa_na_bitach));
        m.insert(
            "sredni_blad_ms".to_owned(),
            self.sredni_blad_ms.map_or(Value::Null, f64_value),
        );
        m.insert("dryf_ms".to_owned(), self.dryf_ms.map_or(Value::Null, f64_value));
        m.insert("ocena".to_owned(), Value::String(self.ocena.to_owned()));
        Value::Object(m)
    }

    fn wynik(&self) -> f64 {
        self.trafienia * (self.na_bitach + self.stopa_na_bitach) / 2.0
    }
}

pub fn ocena_siatki(
    first: f64,
    period: f64,
    dur: f64,
    uderzenia: &[Uderzenie],
    start: f64,
) -> Result<Ocena, BladSkryptu> {
    let mut mocne: Vec<f64> = uderzenia
        .iter()
        .filter(|u| (u.k == "stopa" || u.k == "werbel") && u.s >= 0.2)
        .map(|u| u.t - start)
        .collect();
    mocne.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let stopy: Vec<f64> = uderzenia
        .iter()
        .filter(|u| u.k == "stopa" && u.s >= 0.3)
        .map(|u| u.t - start)
        .collect();
    if mocne.len() < 4 {
        return Ok(Ocena {
            trafienia: 0.0,
            na_bitach: 0.0,
            na_polbitach: 0.0,
            stopa_na_bitach: 0.0,
            sredni_blad_ms: None,
            dryf_ms: None,
            ocena: "niepewna",
        });
    }
    let n_bits = ((dur - first) / period) as i64 + 1;
    let mut bity: Vec<f64> = (0..n_bits.max(0))
        .map(|k| first + k as f64 * period)
        .collect();
    let przefiltrowane: Vec<f64> = bity
        .iter()
        .copied()
        .filter(|&b| b >= mocne[0] - TOL && b <= mocne[mocne.len() - 1] + TOL)
        .collect();
    if !przefiltrowane.is_empty() {
        bity = przefiltrowane;
    }
    if bity.is_empty() {
        return Err(traceback("ZeroDivisionError", "division by zero"));
    }
    let mut bledy: Vec<(f64, f64)> = Vec::new();
    for &b in &bity {
        if let Some(u) = najblizszy(&mocne, b)
            && (u - b).abs() <= TOL
        {
            bledy.push((b, u - b));
        }
    }
    let traf = bledy.len() as f64 / bity.len() as f64;
    let mut na_bit_n = 0usize;
    for &t in &mocne {
        if let Some(nb) = najblizszy(&bity, t)
            && (nb - t).abs() <= TOL
        {
            na_bit_n += 1;
        }
    }
    let na_bit = na_bit_n as f64 / mocne.len() as f64;
    let mut polbity: Vec<f64> = bity.clone();
    polbity.extend(bity.iter().map(|&b| b + period / 2.0));
    sort_float(&mut polbity);
    let mut na_pol_n = 0usize;
    for &t in &mocne {
        if let Some(nb) = najblizszy(&polbity, t)
            && (nb - t).abs() <= TOL
        {
            na_pol_n += 1;
        }
    }
    let na_pol = na_pol_n as f64 / mocne.len() as f64;
    let stopa = if stopy.is_empty() {
        na_bit
    } else {
        let mut n = 0usize;
        for &t in &stopy {
            if let Some(nb) = najblizszy(&bity, t)
                && (nb - t).abs() <= TOL
            {
                n += 1;
            }
        }
        n as f64 / stopy.len() as f64
    };
    let sredni = if bledy.is_empty() {
        None
    } else {
        Some(bledy.iter().map(|(_, e)| e.abs()).sum::<f64>() / bledy.len() as f64 * 1000.0)
    };
    let dryf = if bledy.len() >= 4 {
        let mb = bledy.iter().map(|(b, _)| *b).sum::<f64>() / bledy.len() as f64;
        let me = bledy.iter().map(|(_, e)| *e).sum::<f64>() / bledy.len() as f64;
        let var = bledy.iter().map(|(b, _)| (b - mb).powi(2)).sum::<f64>();
        let nach = if var != 0.0 {
            bledy
                .iter()
                .map(|(b, e)| (b - mb) * (e - me))
                .sum::<f64>()
                / var
        } else {
            0.0
        };
        Some(nach.abs() * (bledy[bledy.len() - 1].0 - bledy[0].0) * 1000.0)
    } else {
        None
    };
    let sr_ms = sredni.unwrap_or(99.0);
    let ocena = if traf >= 0.85 && na_pol >= 0.85 && sr_ms <= 10.0 && dryf.unwrap_or(0.0) <= 10.0 {
        "pewna"
    } else if traf >= 0.6 && na_pol >= 0.7 && sr_ms <= 15.0 {
        "dobra"
    } else {
        "niepewna"
    };
    Ok(Ocena {
        trafienia: edytor::zaokraglij(traf, 3),
        na_bitach: edytor::zaokraglij(na_bit, 3),
        na_polbitach: edytor::zaokraglij(na_pol, 3),
        stopa_na_bitach: edytor::zaokraglij(stopa, 3),
        sredni_blad_ms: sredni.map(|v| edytor::zaokraglij(v, 1)),
        dryf_ms: dryf.map(|v| edytor::zaokraglij(v, 1)),
        ocena,
    })
}

pub fn dopasuj_siatke(
    first: f64,
    period: f64,
    uderzenia: &[Uderzenie],
    dur: f64,
    start: f64,
) -> (f64, f64) {
    let mut mocne: Vec<f64> = uderzenia
        .iter()
        .filter(|u| (u.k == "stopa" || u.k == "werbel") && u.s >= 0.3)
        .map(|u| u.t - start)
        .collect();
    mocne.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let mut f = first;
    let mut t = period;
    let mut d: Vec<f64> = mocne
        .iter()
        .filter(|&&x| x <= 20.0)
        .filter_map(|&x| {
            let k = edytor::zaokraglij_do_int((x - f) / t);
            let odch = x - f - k as f64 * t;
            if odch.abs() < t / 3.0 { Some(odch) } else { None }
        })
        .collect();
    sort_float(&mut d);
    if d.len() >= 4 {
        f += d[d.len() / 2];
    }
    for koniec in [10.0, 20.0, 40.0, 80.0, 160.0, 320.0, dur] {
        let mut pts: Vec<(i64, f64)> = Vec::new();
        for &x in &mocne {
            if x <= koniec {
                let k = edytor::zaokraglij_do_int((x - f) / t);
                if (x - f - k as f64 * t).abs() < t / 5.0 {
                    pts.push((k, x));
                }
            }
        }
        let n = pts.len();
        if n >= 6 {
            let mk = pts.iter().map(|p| p.0 as f64).sum::<f64>() / n as f64;
            let mt = pts.iter().map(|p| p.1).sum::<f64>() / n as f64;
            let var = pts.iter().map(|p| (p.0 as f64 - mk).powi(2)).sum::<f64>();
            let nowy = if var != 0.0 {
                pts.iter()
                    .map(|p| (p.0 as f64 - mk) * (p.1 - mt))
                    .sum::<f64>()
                    / var
            } else {
                t
            };
            if (nowy - t).abs() < 0.03 * t {
                f = mt - nowy * mk;
                t = nowy;
            }
        }
        if koniec >= dur {
            break;
        }
    }
    let modulo = f.rem_euclid(t);
    (modulo, t)
}

fn wybierz_siatke(
    first: f64,
    period: f64,
    dur: f64,
    uderzenia: &[Uderzenie],
    start: f64,
) -> Result<(f64, f64, Value), BladSkryptu> {
    let (f8, t8) = dopasuj_siatke(first, period / 2.0, uderzenia, dur, start);
    let mut kand: Vec<(f64, f64, f64)> = vec![(1.0, f8, 2.0 * t8), (1.0, f8 + t8, 2.0 * t8)];
    if 60.0 / t8 <= 210.0 {
        kand.push((2.0, f8, t8));
    }
    if 60.0 / (4.0 * t8) >= 55.0 {
        for j in 0..4 {
            kand.push((0.5, f8 + j as f64 * t8, 4.0 * t8));
        }
    }
    #[derive(Clone)]
    struct Kandydat {
        m: f64,
        f: f64,
        p: f64,
        oc: Ocena,
    }
    let mut oceny: Vec<Kandydat> = Vec::new();
    for (m, f, p) in kand {
        let fp = f.rem_euclid(p);
        let oc = ocena_siatki(fp, p, dur, uderzenia, start)?;
        oceny.push(Kandydat { m, f: fp, p, oc });
    }
    let mut najlepsze: Vec<Kandydat> = Vec::new();
    for m in [0.5f64, 1.0, 2.0] {
        let mut best: Option<&Kandydat> = None;
        let mut best_w = f64::NEG_INFINITY;
        for o in &oceny {
            if o.m == m {
                let w = o.oc.wynik();
                if best.is_none() || w > best_w {
                    best = Some(o);
                    best_w = w;
                }
            }
        }
        if let Some(o) = best {
            najlepsze.push(o.clone());
        }
    }
    let best_1 = najlepsze
        .iter()
        .find(|p| p.m == 1.0)
        .cloned()
        .ok_or_else(|| traceback("KeyError", "1.0"))?;
    let mut best = best_1.clone();
    let best_w = best_1.oc.wynik();
    let mut inne: Vec<Kandydat> = Vec::new();
    for o in &najlepsze {
        if o.m != 1.0 && o.oc.wynik() >= best_w + 0.2 {
            inne.push(o.clone());
        }
    }
    if !inne.is_empty() {
        let mut best_i = 0usize;
        let mut best_iw = inne[0].oc.wynik();
        for (i, o) in inne.iter().enumerate().skip(1) {
            let w = o.oc.wynik();
            if w > best_iw {
                best_iw = w;
                best_i = i;
            }
        }
        best = inne[best_i].clone();
    }
    let mut siatka = match best.oc.to_value() {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    siatka.insert("mnoznik".to_owned(), f64_value(best.m));
    let mut kandydaci = Map::new();
    let mut pary: Vec<(f64, f64)> = najlepsze
        .iter()
        .map(|o| (o.m, edytor::zaokraglij(o.oc.wynik(), 3)))
        .collect();
    pary.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
    for (m, w) in pary {
        kandydaci.insert(format!("{}x", edytor::py_g(m)), f64_value(w));
    }
    siatka.insert("kandydaci".to_owned(), Value::Object(kandydaci));
    Ok((best.f, best.p, Value::Object(siatka)))
}

fn najmocniejsze(uderzenia: &[Uderzenie], bity: &[f64], okres: f64, ile: usize) -> Vec<Value> {
    if bity.is_empty() {
        return Vec::new();
    }
    #[derive(Clone)]
    struct Kand {
        t: f64,
        s: f64,
        bit: usize,
        na_bicie: bool,
    }
    let mut kandydaci: Vec<Kand> = Vec::new();
    for u in uderzenia {
        if u.k == "stopa" && u.t >= bity[0] + 1.0 - TOL {
            if let Some(b) = najblizszy(bity, u.t) {
                let bit = bity.iter().position(|&x| x == b).unwrap_or(0);
                kandydaci.push(Kand {
                    t: u.t,
                    s: u.s,
                    bit,
                    na_bicie: (b - u.t).abs() <= TOL,
                });
            }
        }
    }
    let mut out: Vec<Kand> = Vec::new();
    for na_bicie in [true, false] {
        let mut grupa: Vec<Kand> = kandydaci
            .iter()
            .filter(|k| k.na_bicie == na_bicie)
            .cloned()
            .collect();
        grupa.sort_by(|a, b| b.s.partial_cmp(&a.s).unwrap_or(Ordering::Equal));
        for k in grupa {
            if out.len() < ile
                && out
                    .iter()
                    .all(|o| (k.t - o.t).abs() >= NAJ_ODSTEP as f64 * okres)
            {
                out.push(k);
            }
        }
    }
    out.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(Ordering::Equal));
    out.into_iter()
        .map(|k| {
            let mut m = Map::new();
            m.insert("t".to_owned(), f64_value(k.t));
            m.insert("s".to_owned(), f64_value(k.s));
            m.insert("bit".to_owned(), Value::Number(Number::from(k.bit as i64)));
            m.insert("na_bicie".to_owned(), Value::Bool(k.na_bicie));
            Value::Object(m)
        })
        .collect()
}

fn takty_info(
    env: &[f64],
    bars: &[f64],
    uderzenia: &[Uderzenie],
    start: f64,
    dur: f64,
) -> Vec<Value> {
    let mut granice: Vec<f64> = bars.to_vec();
    granice.push(start + dur);
    let mut srednie: Vec<f64> = Vec::new();
    for para in granice.windows(2) {
        let a = para[0];
        let b = para[1];
        let i = ((a - start) * ENV_SR) as i64;
        let j = ((b - start) * ENV_SR) as i64;
        let (s, e) = py_slice_bounds(env.len(), i, j);
        if s >= e {
            srednie.push(0.0);
        } else {
            srednie.push(env[s..e].iter().sum::<f64>() / (e - s) as f64);
        }
    }
    let top = {
        let m = srednie.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if m == f64::NEG_INFINITY || m == 0.0 { 1.0 } else { m }
    };
    let talerze: Vec<f64> = uderzenia
        .iter()
        .filter(|u| u.k == "talerz")
        .map(|u| u.t)
        .collect();
    let mut out = Vec::new();
    for i in 0..srednie.len() {
        let a = granice[i];
        let b = granice[i + 1];
        let e = srednie[i];
        let ile = talerze.iter().filter(|&&t| a <= t && t < b).count();
        let mut m = Map::new();
        m.insert("t".to_owned(), f64_value(a));
        m.insert("do".to_owned(), f64_value(edytor::zaokraglij(b, 3)));
        m.insert("energia".to_owned(), f64_value(edytor::zaokraglij(e / top, 2)));
        m.insert("talerze".to_owned(), Value::Number(Number::from(ile as i64)));
        out.push(Value::Object(m));
    }
    out
}

fn klasa_talerzy(n: i64) -> &'static str {
    if n >= 6 {
        "gęsto"
    } else if n <= 2 {
        "rzadko"
    } else {
        "średnio"
    }
}

pub fn opis_talerzy(info: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < info.len() {
        let mut j = i;
        while j + 1 < info.len() {
            let nj = info[j + 1].get("talerze").and_then(Value::as_i64).unwrap_or(0);
            let ni = info[i].get("talerze").and_then(Value::as_i64).unwrap_or(0);
            if klasa_talerzy(nj) == klasa_talerzy(ni) {
                j += 1;
            } else {
                break;
            }
        }
        let nr = if i == j {
            format!("takt {}", i + 1)
        } else {
            format!("takty {}–{}", i + 1, j + 1)
        };
        let t_i = info[i].get("t").and_then(Value::as_f64).unwrap_or(0.0);
        let do_j = info[j].get("do").and_then(Value::as_f64).unwrap_or(0.0);
        let n_i = info[i].get("talerze").and_then(Value::as_i64).unwrap_or(0);
        out.push(format!(
            "{nr} ({t_i:.1}–{do_j:.1} s): talerze {}",
            klasa_talerzy(n_i)
        ));
        i = j + 1;
    }
    out
}

// ---------------------------------------------------------------- analiza

struct Analiza {
    plik: String,
    bpm: f64,
    bit_s: f64,
    pierwszy_bit: Option<f64>,
    bity: Vec<f64>,
    takty: Vec<f64>,
    drop: Option<f64>,
    co_2_bity: Vec<f64>,
    dlugosc: f64,
    siatka: Value,
    uderzenia: Vec<Uderzenie>,
    najmocniejsze: Vec<Value>,
    takty_info: Vec<Value>,
}

impl Analiza {
    fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("plik".to_owned(), Value::String(self.plik.clone()));
        m.insert("bpm".to_owned(), f64_value(self.bpm));
        m.insert("bit_s".to_owned(), f64_value(self.bit_s));
        m.insert(
            "pierwszy_bit".to_owned(),
            self.pierwszy_bit.map_or(Value::Null, f64_value),
        );
        m.insert(
            "bity".to_owned(),
            Value::Array(self.bity.iter().map(|&x| f64_value(x)).collect()),
        );
        m.insert(
            "takty".to_owned(),
            Value::Array(self.takty.iter().map(|&x| f64_value(x)).collect()),
        );
        m.insert("drop".to_owned(), self.drop.map_or(Value::Null, f64_value));
        let mut c = Map::new();
        c.insert(
            "co_takt".to_owned(),
            Value::Array(self.takty.iter().map(|&x| f64_value(x)).collect()),
        );
        c.insert(
            "co_2_bity".to_owned(),
            Value::Array(self.co_2_bity.iter().map(|&x| f64_value(x)).collect()),
        );
        m.insert("ciecia".to_owned(), Value::Object(c));
        m.insert("dlugosc".to_owned(), f64_value(self.dlugosc));
        m.insert("siatka".to_owned(), self.siatka.clone());
        m.insert(
            "uderzenia".to_owned(),
            Value::Array(self.uderzenia.iter().map(uderzenie_json).collect()),
        );
        m.insert("najmocniejsze".to_owned(), Value::Array(self.najmocniejsze.clone()));
        m.insert("takty_info".to_owned(), Value::Array(self.takty_info.clone()));
        Value::Object(m)
    }
}

fn analizuj(path: &Path, start: f64, end: Option<f64>) -> Result<Analiza, BladSkryptu> {
    let env = envelope(path, start, end, None, SR)?;
    let on = onsets(&env);
    let dur = env.len() as f64 / ENV_SR;
    let mut bpm = tempo(&on, 70, 180)?;
    let mut first = phase(&on, bpm);
    let mut period = 60.0 / bpm;
    let (f2, p2) = refine(&on, first, period, dur);
    first = f2;
    period = p2;
    let uderzenia = uderzenia_pasm(path, &env, start, end)?;
    let (f3, p3, siatka) = wybierz_siatke(first, period, dur, &uderzenia, start)?;
    first = f3;
    period = p3;
    bpm = edytor::zaokraglij(60.0 / period, 1);
    let ile = ((dur - first) / period) as i64 + 1;
    let beats: Vec<f64> = (0..ile.max(0))
        .map(|k| edytor::zaokraglij(start + first + k as f64 * period, 3))
        .collect();
    let rel: Vec<f64> = beats.iter().map(|b| b - start).collect();
    let db = downbeat(&on, &rel)? as usize;
    let bars: Vec<f64> = beats
        .iter()
        .skip(db)
        .step_by(4)
        .copied()
        .collect();
    let rel_bars: Vec<f64> = bars.iter().map(|b| b - start).collect();
    let d = drop(&env, &rel_bars);
    let co_2_bity: Vec<f64> = beats
        .iter()
        .skip(db)
        .step_by(2)
        .copied()
        .collect();
    let najmocniejsze = najmocniejsze(&uderzenia, &beats, period, 3);
    let ti = takty_info(&env, &bars, &uderzenia, start, dur);
    Ok(Analiza {
        plik: edytor::as_posix(path),
        bpm,
        bit_s: edytor::zaokraglij(period, 4),
        pierwszy_bit: beats.first().copied(),
        bity: beats,
        takty: bars,
        drop: d.map(|x| edytor::zaokraglij(start + x, 3)),
        co_2_bity,
        dlugosc: edytor::zaokraglij(dur, 2),
        siatka,
        uderzenia,
        najmocniejsze,
        takty_info: ti,
    })
}

/// `analyze(path, start, end)` z `rytm.py`: wynik jako obiekt JSON.
pub fn analyze(path: &Path, start: f64, end: Option<f64>) -> Result<Value, BladSkryptu> {
    Ok(analizuj(path, start, end)?.to_value())
}

pub fn peak(path: &Path) -> Result<Value, BladSkryptu> {
    let size = fs::metadata(path)
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, path)))?
        .len();
    let env = if size != 0 {
        envelope(path, 0.0, None, None, SR)?
    } else {
        Vec::new()
    };
    if env.is_empty() {
        return Err(traceback("ValueError", "max() arg is an empty sequence"));
    }
    let mut top = 0usize;
    for i in 1..env.len() {
        if env[i] > env[top] {
            top = i;
        }
    }
    let mut start = 0usize;
    for (i, &v) in env.iter().enumerate() {
        if v >= 0.2 * env[top] {
            start = i;
            break;
        }
    }
    let mut m = Map::new();
    m.insert("plik".to_owned(), Value::String(edytor::as_posix(path)));
    m.insert("szczyt".to_owned(), f64_value(edytor::zaokraglij(top as f64 / ENV_SR, 3)));
    m.insert(
        "poczatek".to_owned(),
        f64_value(edytor::zaokraglij(start as f64 / ENV_SR, 3)),
    );
    m.insert(
        "dlugosc".to_owned(),
        f64_value(edytor::zaokraglij(env.len() as f64 / ENV_SR, 3)),
    );
    Ok(Value::Object(m))
}

// ---------------------------------------------------------------- po renderze: sprawdz

pub fn ciecia_obrazu(film: &Path, prog: f64) -> Result<Vec<f64>, BladSkryptu> {
    let vf = format!(
        "scale=320:-2,select='gt(scene,{})',showinfo",
        py_float(prog)
    );
    let cmd = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(film),
        "-an".to_owned(),
        "-vf".to_owned(),
        vf,
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ];
    let out = Command::new(&cmd[0])
        .args(&cmd[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&cmd[0]))))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut cuts = Vec::new();
    for m in RE_PTS_TIME.captures_iter(&stderr) {
        if let Some(x) = m.get(1)
            && let Ok(v) = x.as_str().parse::<f64>()
        {
            cuts.push(edytor::zaokraglij(v, 3));
        }
    }
    Ok(cuts)
}

pub fn fps_filmu(film: &Path) -> Result<f64, BladSkryptu> {
    let cmd = vec![
        "ffprobe".to_owned(),
        "-v".to_owned(),
        "error".to_owned(),
        "-select_streams".to_owned(),
        "v:0".to_owned(),
        "-show_entries".to_owned(),
        "stream=r_frame_rate".to_owned(),
        "-of".to_owned(),
        "csv=p=0".to_owned(),
        edytor::tekst_sciezki(film),
    ];
    let out = Command::new(&cmd[0])
        .args(&cmd[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&cmd[0]))))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let tekst = system::py_strip(&stdout);
    let (n_s, d_s) = match tekst.split_once('/') {
        Some((a, b)) => (a, b),
        None => (tekst, ""),
    };
    let Ok(n) = edytor::float_z_dane(&Dane::Str(n_s.to_owned())) else {
        return Ok(30.0);
    };
    let d = if d_s.is_empty() {
        1.0
    } else {
        match edytor::float_z_dane(&Dane::Str(d_s.to_owned())) {
            Ok(v) => v,
            Err(_) => return Ok(30.0),
        }
    };
    if d == 0.0 {
        return Err(traceback("ZeroDivisionError", "float division by zero"));
    }
    Ok(n / d)
}

fn liczba_jak_float(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

pub fn czasy_planu(dane: &Value) -> Result<Vec<f64>, BladSkryptu> {
    if let Value::Object(m) = dane {
        for k in ["ciecia", "cuts", "cues", "zdarzenia", "co_takt"] {
            if let Some(v) = m.get(k) {
                return czasy_planu(v);
            }
        }
        for v in m.values() {
            if v.is_array() {
                return czasy_planu(v);
            }
        }
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    match dane {
        Value::Array(a) => {
            for x in a {
                if let Some(v) = liczba_jak_float(x) {
                    out.push(v);
                } else if let Value::Object(o) = x {
                    if matches!(o.get("na_bit"), Some(Value::Bool(false))) {
                        continue;
                    }
                    for k in ["t", "czas", "start", "at"] {
                        if let Some(t) = o.get(k).and_then(liczba_jak_float) {
                            out.push(t);
                            break;
                        }
                    }
                }
            }
        }
        Value::Null | Value::String(_) => {}
        Value::Bool(false) => {}
        Value::Number(n) if n.as_f64() == Some(0.0) => {}
        Value::Number(_) | Value::Bool(true) => {
            return Err(traceback(
                "TypeError",
                format!("'{}' object is not iterable", fjson::typ_pythona(dane)),
            ));
        }
        Value::Object(_) => {}
    }
    sort_float(&mut out);
    Ok(out)
}

pub fn czasy_projektu(sciezka: &Path) -> Result<Vec<f64>, BladSkryptu> {
    let proj = if edytor::nazwa_sciezki(sciezka).ends_with(".edycja.json") {
        let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 10)?;
        let v = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
        edytor::dane_z_json(&v)
    } else {
        projekt::load(sciezka)?
    };
    let clips_d = proj
        .get("clips")
        .ok_or_else(|| traceback("KeyError", "'clips'"))?;
    let clips = clips_d
        .as_lista()
        .ok_or_else(|| traceback("TypeError", "clips nie jest listą"))?;
    let lay = projekt::layout(clips);
    let mut out: Vec<f64> = Vec::new();
    for (i, (_, s, _)) in lay.iter().enumerate() {
        if i > 0 {
            out.push(edytor::zaokraglij(*s, 3));
        }
    }
    Ok(out)
}

fn sprawdz(
    film: &Path,
    czasy: &[f64],
    fps: f64,
    start: f64,
    end: Option<f64>,
) -> Result<Value, BladSkryptu> {
    let a = analizuj(film, start, end)?;
    let bity = &a.bity;
    let okres = a.bit_s;
    let mut polbity: Vec<f64> = bity.clone();
    polbity.extend(bity.iter().map(|&b| b + okres / 2.0));
    sort_float(&mut polbity);
    let mut mocne: Vec<f64> = a
        .uderzenia
        .iter()
        .filter(|u| (u.k == "stopa" || u.k == "werbel") && u.s >= 0.3)
        .map(|u| u.t)
        .collect();
    sort_float(&mut mocne);
    let mut wiersze: Vec<Value> = Vec::new();
    let mut popraw = 0i64;
    let mut blisko: Vec<f64> = Vec::new();
    for &t in czasy {
        if t < start || end.is_some_and(|e| t > e) {
            continue;
        }
        let Some(b) = najblizszy(bity, t) else {
            return Err(traceback("TypeError", "brak bitów"));
        };
        let mut cel = b;
        let mut gdzie = "bit";
        if let Some(u) = najblizszy(&mocne, t)
            && (u - t).abs() < (t - b).abs()
        {
            cel = u;
            gdzie = "uderzenie";
        }
        if let Some(pb) = najblizszy(&polbity, t)
            && (t - cel).abs() * fps > 1.5
            && (t - pb).abs() * fps <= 1.5
        {
            cel = pb;
            gdzie = "pół bitu";
        }
        let kl = (t - cel).abs() * fps;
        let ocena = if kl <= 1.5 {
            "idealnie"
        } else if kl <= 3.0 {
            "dobrze"
        } else {
            "popraw"
        };
        if ocena == "popraw" {
            popraw += 1;
        }
        let blad_ms = edytor::zaokraglij((t - cel) * 1000.0, 1);
        let bit_blad_ms = edytor::zaokraglij((t - b) * 1000.0, 1);
        if (bit_blad_ms / 1000.0).abs() < okres / 4.0 {
            blisko.push(bit_blad_ms / 1000.0);
        }
        let mut w = Map::new();
        w.insert("t".to_owned(), f64_value(t));
        w.insert("cel".to_owned(), f64_value(edytor::zaokraglij(cel, 3)));
        w.insert("do".to_owned(), Value::String(gdzie.to_owned()));
        w.insert("blad_ms".to_owned(), f64_value(blad_ms));
        w.insert("blad_kl".to_owned(), f64_value(edytor::zaokraglij(kl, 2)));
        w.insert("bit_blad_ms".to_owned(), f64_value(bit_blad_ms));
        w.insert("ocena".to_owned(), Value::String(ocena.to_owned()));
        wiersze.push(Value::Object(w));
    }
    let mut wspolne: Option<f64> = None;
    if blisko.len() >= 3 {
        let sr = blisko.iter().sum::<f64>() / blisko.len() as f64;
        let odch = (blisko.iter().map(|e| (e - sr).powi(2)).sum::<f64>() / blisko.len() as f64).sqrt();
        let jeden_znak = blisko.iter().all(|&e| e > 0.0) || blisko.iter().all(|&e| e < 0.0);
        if jeden_znak && sr.abs() * fps >= 1.0 && odch * fps <= 0.5 {
            wspolne = Some(edytor::zaokraglij(sr * 1000.0, 1));
        }
    }
    let mut m = Map::new();
    m.insert("film".to_owned(), Value::String(edytor::as_posix(film)));
    m.insert("fps".to_owned(), f64_value(edytor::zaokraglij(fps, 3)));
    m.insert("bpm".to_owned(), f64_value(a.bpm));
    m.insert("siatka".to_owned(), a.siatka.clone());
    m.insert("ciecia".to_owned(), Value::Array(wiersze));
    m.insert("popraw".to_owned(), Value::Number(Number::from(popraw)));
    m.insert(
        "wspolne_przesuniecie_ms".to_owned(),
        wspolne.map_or(Value::Null, f64_value),
    );
    Ok(Value::Object(m))
}

fn main_sprawdz(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT_SPRAWDZ, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let film_s = pola
        .get("film")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'film'"))?
        .to_owned();
    let film = sciezka(&film_s);
    let plan = pola
        .get("plan")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let projekt_arg = pola
        .get("projekt")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let ciecia_arg = pola
        .get("ciecia")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let fps_arg = pola.get("fps").and_then(Value::as_f64);
    let od = pola.get("od").and_then(Value::as_f64).unwrap_or(0.0);
    let do_arg = pola.get("do").and_then(Value::as_f64);
    let json_arg = pola
        .get("json")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let (czasy, skad): (Vec<f64>, &str) = if let Some(plan) = plan {
        let p = sciezka(&plan);
        let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?;
        let v = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
        (czasy_planu(&v)?, "plan")
    } else if let Some(projekt_arg) = projekt_arg {
        (czasy_projektu(&sciezka(&projekt_arg))?, "projekt")
    } else if let Some(ciecia_arg) = ciecia_arg {
        let mut v = Vec::new();
        for x in ciecia_arg.split(',') {
            if !system::py_strip(x).is_empty() {
                let f = edytor::float_z_dane(&Dane::Str(x.to_owned()))
                    .map_err(BladSkryptu::from)?;
                v.push(f);
            }
        }
        sort_float(&mut v);
        (v, "lista")
    } else {
        (ciecia_obrazu(&film, 0.3)?, "obraz")
    };
    if czasy.is_empty() {
        return Err(BladSkryptu::SystemExit(
            "brak cięć do sprawdzenia (w obrazie nie wykryto zmian scen: podaj --plan, --projekt albo --ciecia)"
                .to_owned(),
        ));
    }
    let fps = match fps_arg {
        Some(v) if v != 0.0 => v,
        _ => fps_filmu(&film)?,
    };
    let mut r = sprawdz(&film, &czasy, fps, od, do_arg)?;
    if let Value::Object(m) = &mut r {
        m.insert("zrodlo_ciec".to_owned(), Value::String(skad.to_owned()));
    }
    if let Some(j) = json_arg {
        let p = sciezka(&j);
        if let Some(par) = p.parent()
            && !par.as_os_str().is_empty()
        {
            fs::create_dir_all(par).map_err(|e| BladSkryptu::from(Blad::systemu(e, par)))?;
        }
        let tekst = fjson::dumps(&r, false, false, Some(1));
        fs::write(&p, tekst.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, &p)))?;
    }
    let siatka = r.get("siatka").and_then(Value::as_object);
    let ocena = siatka
        .and_then(|s| s.get("ocena"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let traf = siatka
        .and_then(|s| s.get("trafienia"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let na_bit = siatka
        .and_then(|s| s.get("na_bitach"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let bpm = r.get("bpm").and_then(Value::as_f64).unwrap_or(0.0);
    let fps_out = r.get("fps").and_then(Value::as_f64).unwrap_or(0.0);
    let ciecia_arr = r.get("ciecia").and_then(Value::as_array).cloned().unwrap_or_default();
    println!(
        "{}: {} BPM, siatka {} (bity z uderzeniem {:.0}%, uderzenia na bitach {:.0}%) · cięcia: {} ({}) · {} kl./s",
        edytor::nazwa_sciezki(&film),
        py_float(bpm),
        ocena,
        traf * 100.0,
        na_bit * 100.0,
        ciecia_arr.len(),
        skad,
        edytor::py_g(fps_out)
    );
    if ocena == "niepewna" {
        println!("⚠ siatka niepewna (mowa, swobodne tempo albo brak perkusji): wynik orientacyjny, sprawdź uchem");
    }
    for w in &ciecia_arr {
        let t = w.get("t").and_then(Value::as_f64).unwrap_or(0.0);
        let do_ = w.get("do").and_then(Value::as_str).unwrap_or("");
        let cel = w.get("cel").and_then(Value::as_f64).unwrap_or(0.0);
        let blad_ms = w.get("blad_ms").and_then(Value::as_f64).unwrap_or(0.0);
        let blad_kl = w.get("blad_kl").and_then(Value::as_f64).unwrap_or(0.0);
        let oc = w.get("ocena").and_then(Value::as_str).unwrap_or("");
        let znak = match oc {
            "idealnie" => "✓",
            "dobrze" => "·",
            "popraw" => "✗",
            _ => "?",
        };
        println!(
            "  {} {:7.3} s → {} {:.3} s: {:+.0} ms ({:.1} kl.) {}",
            znak, t, do_, cel, blad_ms, blad_kl, oc
        );
    }
    if let Some(ms) = r.get("wspolne_przesuniecie_ms").and_then(Value::as_f64) {
        println!(
            "⚠ wszystkie cięcia przesunięte o {:+.0} ms względem bitów: to przesunięcie dźwięku przy kodowaniu, nie błędy cięć. Przesuń całą muzykę (i efekty) o {:.0} ms {}, nie poprawiaj cięć po kolei.",
            ms,
            ms.abs(),
            if ms < 0.0 { "wcześniej" } else { "później" }
        );
    }
    let popraw = r.get("popraw").and_then(Value::as_i64).unwrap_or(0);
    if popraw > 0 {
        println!("Do poprawy: {popraw} (ponad 3 klatki od bitu)");
    } else {
        println!("Wszystkie cięcia w bicie (≤ 3 klatki).");
    }
    Ok(if popraw > 0 { 1 } else { 0 })
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    if argv.first().map(String::as_str) == Some("sprawdz") {
        return main_sprawdz(&argv[1..]);
    }
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let pliki: Vec<String> = pola
        .get("plik")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let szczyt = pola.get("szczyt").is_some_and(fjson::prawdziwa);
    let od = pola.get("od").and_then(Value::as_f64).unwrap_or(0.0);
    let do_arg = pola.get("do").and_then(Value::as_f64);
    let json_arg = pola
        .get("json")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if szczyt {
        let mut res: Vec<Value> = Vec::new();
        for f in &pliki {
            let p = sciezka(f);
            let r = peak(&p)?;
            let szczyt_v = r.get("szczyt").and_then(Value::as_f64).unwrap_or(0.0);
            let poczatek_v = r.get("poczatek").and_then(Value::as_f64).unwrap_or(0.0);
            let dlugosc_v = r.get("dlugosc").and_then(Value::as_f64).unwrap_or(0.0);
            println!(
                "{}: szczyt {:.3} s (początek {:.3} s, długość {:.2} s) → start efektu = chwila zdarzenia − {:.3} s",
                edytor::nazwa_sciezki(&p),
                szczyt_v,
                poczatek_v,
                dlugosc_v,
                szczyt_v
            );
            res.push(r);
        }
        if let Some(j) = json_arg {
            let p = sciezka(&j);
            let tekst = fjson::dumps(&Value::Array(res), false, false, Some(1));
            fs::write(&p, tekst.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, &p)))?;
        }
        return Ok(0);
    }
    let Some(pierwszy) = pliki.first() else {
        return Err(traceback("IndexError", "list index out of range"));
    };
    let p = sciezka(pierwszy);
    let a = analizuj(&p, od, do_arg)?;
    let r = a.to_value();
    if let Some(j) = json_arg {
        let jp = sciezka(&j);
        if let Some(par) = jp.parent()
            && !par.as_os_str().is_empty()
        {
            fs::create_dir_all(par).map_err(|e| BladSkryptu::from(Blad::systemu(e, par)))?;
        }
        let tekst = fjson::dumps(&r, false, false, Some(1));
        fs::write(&jp, tekst.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, &jp)))?;
    }
    let bars = {
        let mut s = a
            .takty
            .iter()
            .take(12)
            .map(|t| format!("{t:.2}"))
            .collect::<Vec<_>>()
            .join(", ");
        if a.takty.len() > 12 {
            s.push_str(" …");
        }
        s
    };
    let pierwszy_bit = a.pierwszy_bit.ok_or_else(|| {
        traceback(
            "TypeError",
            "unsupported format string passed to NoneType.__format__",
        )
    })?;
    println!(
        "{}: {} BPM (bit co {:.3} s), pierwszy bit {:.2} s",
        edytor::nazwa_sciezki(&p),
        py_float(a.bpm),
        a.bit_s,
        pierwszy_bit
    );
    println!("Takty (tu cięcia): {bars}");
    if let Some(d) = a.drop {
        println!("Drop: {:.2} s (tu najmocniejsza scena)", d);
    } else {
        println!("Drop: nie wykryto wyraźnego");
    }
    let s = &a.siatka;
    let ocena = s.get("ocena").and_then(Value::as_str).unwrap_or("");
    let traf = s.get("trafienia").and_then(Value::as_f64).unwrap_or(0.0);
    let na_bit = s.get("na_bitach").and_then(Value::as_f64).unwrap_or(0.0);
    let sredni = s.get("sredni_blad_ms").and_then(Value::as_f64);
    let mnoznik = s.get("mnoznik").and_then(Value::as_f64).unwrap_or(1.0);
    let mut linia = format!(
        "Siatka: {} (bity z uderzeniem {:.0}%, uderzenia na bitach {:.0}%",
        ocena,
        traf * 100.0,
        na_bit * 100.0
    );
    if let Some(sr) = sredni {
        linia.push_str(&format!(", średni błąd {sr:.0} ms"));
    }
    if mnoznik != 1.0 {
        linia.push_str(&format!(
            ", tempo ×{} względem pierwszego pomiaru",
            edytor::py_g(mnoznik)
        ));
    }
    linia.push(')');
    println!("{linia}");
    let ile: Vec<(String, usize)> = PASMA
        .iter()
        .map(|p| {
            (
                p.nazwa.to_owned(),
                a.uderzenia.iter().filter(|u| u.k == p.nazwa).count(),
            )
        })
        .collect();
    println!(
        "Uderzenia: {}",
        ile.iter()
            .map(|(k, n)| format!("{k} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if !a.najmocniejsze.is_empty() {
        let czesci: Vec<String> = a
            .najmocniejsze
            .iter()
            .map(|o| {
                let t = o.get("t").and_then(Value::as_f64).unwrap_or(0.0);
                let na_bicie = o.get("na_bicie").is_some_and(fjson::prawdziwa);
                format!(
                    "{:.2} s{}",
                    t,
                    if na_bicie { "" } else { " (między bitami)" }
                )
            })
            .collect();
        println!(
            "Najmocniejsze (tylko tu uderzenie całego kadru): {}",
            czesci.join(", ")
        );
    }
    let talerz = ile
        .iter()
        .find(|(k, _)| k.as_str() == "talerz")
        .map(|(_, n)| *n)
        .unwrap_or(0);
    if talerz > 0 {
        let linie = opis_talerzy(&a.takty_info);
        for l in linie.iter().take(6) {
            println!("  {l}");
        }
        if linie.len() > 6 {
            println!(
                "  … i {} kolejnych odcinków (pełna lista: --json, klucz takty_info)",
                linie.len() - 6
            );
        }
    }
    Ok(0)
}

/// Uruchamia `rytm.py` z argumentami `argv` (bez nazwy skryptu).
pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
