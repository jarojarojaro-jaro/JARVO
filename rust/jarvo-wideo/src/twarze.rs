//! `twarze.py`: twarze w nagraniu (YuNet z OpenCV Zoo, MIT) — próbki z ostrością i oczami, ruch ust, tor twarzy
//! i kadr za twarzą. Detektor ONNX Runtime jest wspólny z `kolor_math::twarze`; tu są bez numpy obliczenia jakości,
//! siatki czasu, odczyt klatek z ffmpeg, pamięć `<nagranie>.twarze.json` i podkomendy `model`, `wykryj`, `usta`,
//! `ocen`, `tor`.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::json as fjson;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor;
use crate::kolor_math;
use crate::kolor_math::twarze as yunet;
use crate::py::{max_f64, min_f64, nazwa_pliku};
use crate::wideo_lib;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/twarze.json")).expect("schemat twarze.json"));

pub(crate) const CO: f64 = 0.5; // domyślnie dwie próbki na sekundę
const WERSJA: i64 = 2; // pamięć <nagranie>.twarze.json: 2 = twarze z ostrością i oczami
const USTA_CO: f64 = 0.125; // ruch ust: 8 klatek na sekundę
const SIATKA: (usize, usize) = (12, 16);

// tor twarzy i kadr za twarzą
pub(crate) const LUKA: f64 = 1.0;
const PRZY: f64 = 3.0;
#[allow(dead_code)]
const MARTWA: f64 = 0.08;
#[allow(dead_code)]
const ZAPAS: f64 = 0.9;
#[allow(dead_code)]
const PRZEJAZD: f64 = 1.0;
#[allow(dead_code)]
const KADR_Y_PION: f64 = 1.0 / 3.0;
#[allow(dead_code)]
const KADR_Y: f64 = 0.42;
#[allow(dead_code)]
const UCIETA: f64 = 0.95;

fn json_float(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn f64_array_value(v: &[f64]) -> Value {
    Value::Array(v.iter().map(|x| json_float(*x)).collect())
}

fn klucz_czasu(t: f64) -> String {
    format!("{t:.3}")
}

fn sciezka(s: &str) -> PathBuf {
    system::pathlib(OsStr::new(s))
}

fn blad_detektora(e: yunet::BladDetektora) -> BladSkryptu {
    if let Some(ogniwa) = e.lancuch {
        crate::bledy::lancuch(ogniwa)
    } else if e.typ == "SystemExit" {
        BladSkryptu::SystemExit(e.msg)
    } else {
        traceback(e.typ, e.msg)
    }
}

fn blad_cmd(args: &[String], kod: i32) -> BladSkryptu {
    let lista: Vec<String> = args.iter().map(|a| system::repr_napisu(a)).collect();
    traceback(
        "subprocess.CalledProcessError",
        format!(
            "Command '[{}]' returned non-zero exit status {}.",
            lista.join(", "),
            kod
        ),
    )
}

fn float_str(s: &str) -> Result<f64, BladSkryptu> {
    s.trim().parse::<f64>().map_err(|_| {
        traceback(
            "ValueError",
            format!("could not convert string to float: {}", system::repr_napisu(s)),
        )
    })
}

fn tekst_wymagany(pola: &Map<String, Value>, klucz: &str) -> Result<String, BladSkryptu> {
    pola.get(klucz)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| traceback("KeyError", format!("'{klucz}'")))
}

fn face_at(f: &[f64], i: usize) -> f64 {
    f.get(i).copied().unwrap_or(0.0)
}

fn sort_f64(v: &mut [f64]) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
}

fn bisect_right(v: &[f64], x: f64) -> usize {
    v.partition_point(|y| *y <= x)
}

#[allow(dead_code)]
fn bisect_left(v: &[f64], x: f64) -> usize {
    v.partition_point(|y| *y < x)
}

// ---------------------------------------------------------------- model i klatki

pub(crate) fn model() -> Result<PathBuf, BladSkryptu> {
    yunet::model().map_err(blad_detektora)
}

fn probe_wideo(src: &Path) -> Result<(i64, i64, String), BladSkryptu> {
    let p = wideo_lib::probe(src).map_err(BladSkryptu::from)?;
    let video = p.get("video").and_then(Value::as_object);
    let w = crate::int_z_value(video.and_then(|m| m.get("width")));
    let h = crate::int_z_value(video.and_then(|m| m.get("height")));
    if w == 0 || h == 0 {
        return Err(BladSkryptu::SystemExit(format!(
            "{}: brak obrazu (twarze tylko z wideo)",
            nazwa_pliku(src)
        )));
    }
    let sdr = video
        .and_then(|m| m.get("sdr"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    Ok((w, h, sdr))
}

fn pamiec_path(src: &Path) -> PathBuf {
    edytor::z_nazwa(src, &format!("{}.twarze.json", edytor::rdzen_sciezki(src)))
}

fn wczytaj_pamiec(pp: &Path) -> Result<Value, BladSkryptu> {
    let tekst = match przenosne::czytaj_tekst(pp, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(_) => return Ok(Value::Object(Map::new())),
    };
    match parsuj_json(&tekst) {
        Ok(Value::Object(m)) => Ok(Value::Object(m)),
        Ok(inne) => Err(traceback(
            "AttributeError",
            format!("'{}' object has no attribute 'get'", fjson::typ_pythona(&inne)),
        )),
        Err(_) => Ok(Value::Object(Map::new())),
    }
}

fn zapisz_pamiec(pp: &Path, pam: &Value) {
    let tekst = fjson::dumps(pam, false, false, None);
    let _ = przenosne::zapisz_platformowo(pp, &tekst);
}

fn pam_start(model_id: &str, co: f64, w: i64, h: i64) -> Value {
    let mut m = Map::new();
    m.insert("model".to_owned(), Value::String(model_id.to_owned()));
    m.insert("wersja".to_owned(), Value::Number(Number::from(WERSJA)));
    m.insert("co".to_owned(), json_float(co));
    m.insert("w".to_owned(), Value::Number(Number::from(w)));
    m.insert("h".to_owned(), Value::Number(Number::from(h)));
    m.insert("probki".to_owned(), Value::Object(Map::new()));
    Value::Object(m)
}

/// Chwile próbek odcinka na stałej siatce (wspólne dla nakładających się odcinków).
pub(crate) fn siatka(od: f64, do_: f64, co: f64) -> Vec<f64> {
    let k0 = (od / co - 1e-9).ceil() as i64;
    let k1 = (do_ / co + 1e-9).floor() as i64;
    let mut out = Vec::new();
    if k0 <= k1 {
        for k in k0..=k1 {
            out.push(edytor::zaokraglij(k as f64 * co, 3));
        }
    }
    out
}

fn chwile_z_odcinkow(odcinki: &[(f64, f64)], co: f64) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for &(od, do_) in odcinki {
        out.extend(siatka(od, do_, co));
    }
    sort_f64(&mut out);
    out.dedup();
    out
}

/// Klatki RGB w×h dla chwil siatki; jeden ffmpeg na ciąg sąsiednich chwil (fps = 1/co).
fn klatki<F>(src: &Path, chwile: &[f64], w: usize, h: usize, mut na_klatke: F) -> Result<(), BladSkryptu>
where
    F: FnMut(f64, &[u8]) -> Result<(), BladSkryptu>,
{
    let p = wideo_lib::probe(src).map_err(BladSkryptu::from)?;
    let sdr = p
        .get("video")
        .and_then(Value::as_object)
        .and_then(|m| m.get("sdr"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let mut i = 0usize;
    while i < chwile.len() {
        let mut j = i;
        let prog = if chwile.len() > 1 {
            1.5 * (chwile[1] - chwile[0])
        } else {
            1.5
        };
        while j + 1 < chwile.len() && chwile[j + 1] - chwile[j] < prog {
            j += 1;
        }
        let co = if j > i {
            (chwile[j] - chwile[i]) / (j - i) as f64
        } else {
            1.0
        };
        let n = j - i + 1;
        let vf = wideo_lib::z_sdr(&format!("fps={:.6},scale={}:{}", 1.0 / co, w, h), &sdr);
        let args: Vec<String> = vec![
            "ffmpeg".to_owned(),
            "-nostdin".to_owned(),
            "-hide_banner".to_owned(),
            "-loglevel".to_owned(),
            "error".to_owned(),
            "-ss".to_owned(),
            format!("{:.3}", chwile[i]),
            "-i".to_owned(),
            edytor::tekst_sciezki(src),
            "-vf".to_owned(),
            vf,
            "-frames:v".to_owned(),
            n.to_string(),
            "-f".to_owned(),
            "rawvideo".to_owned(),
            "-pix_fmt".to_owned(),
            "rgb24".to_owned(),
            "-".to_owned(),
        ];
        let out = Command::new(&args[0])
            .args(&args[1..])
            .output()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&args[0]))))?;
        let kod = out.status.code().unwrap_or(1);
        if !out.status.success() {
            return Err(blad_cmd(&args, kod));
        }
        let size = w * h * 3;
        let ile = out.stdout.len().checked_div(size).unwrap_or(0).min(n);
        for k in 0..ile {
            na_klatke(chwile[i + k], &out.stdout[k * size..(k + 1) * size])?;
        }
        i = j + 1;
    }
    Ok(())
}

// ---------------------------------------------------------------- jakość twarzy i ruch ust

fn szary(rgb: &[u8], w: usize, h: usize) -> Result<Vec<f32>, BladSkryptu> {
    let n = w * h;
    if rgb.len() < n * 3 {
        return Err(traceback(
            "ValueError",
            format!("cannot reshape array of size {} into shape ({h},{w},3)", rgb.len()),
        ));
    }
    let mut out = Vec::with_capacity(n);
    for px in rgb[..n * 3].as_chunks::<3>().0 {
        let r = px[0] as f32;
        let g = px[1] as f32;
        let b = px[2] as f32;
        out.push(r * 0.299f32 + g * 0.587f32 + b * 0.114f32);
    }
    Ok(out)
}

fn var_f32(v: &[f32]) -> f32 {
    if v.is_empty() {
        return f32::NAN;
    }
    let m = kolor_math::mean_f32(v);
    let sq: Vec<f32> = v
        .iter()
        .map(|&x| {
            let d = x - m;
            d * d
        })
        .collect();
    kolor_math::mean_f32(&sq)
}

fn std_f32(v: &[f32]) -> f32 {
    var_f32(v).sqrt()
}

fn python_slice_stop(stop: i64, len: usize) -> usize {
    let l = len as i64;
    let s = if stop < 0 { l + stop } else { stop };
    s.clamp(0, l) as usize
}

/// [ostrość, oczy otwarte] twarzy (0–1, z punktami) w klatce w skali szarości.
pub(crate) fn jakosc(f: &[f64; 15], szary: &[f32], w: usize, h: usize) -> (f64, f64) {
    let x0 = ((f[0] * w as f64) as i64).max(0).min(w as i64) as usize;
    let y0 = ((f[1] * h as f64) as i64).max(0).min(h as i64) as usize;
    let x1 = ((f[2] * w as f64).ceil() as i64).min(w as i64).max(0) as usize;
    let y1 = ((f[3] * h as f64).ceil() as i64).min(h as i64).max(0) as usize;
    if x1.saturating_sub(x0) < 5 || y1.saturating_sub(y0) < 5 {
        return (0.0, 0.0);
    }
    let tw_w = x1 - x0;
    let tw_h = y1 - y0;
    let mut tw = Vec::with_capacity(tw_w * tw_h);
    for yy in y0..y1 {
        for xx in x0..x1 {
            tw.push(szary[yy * w + xx]);
        }
    }
    let mut lap = Vec::with_capacity((tw_h - 2) * (tw_w - 2));
    for y in 1..tw_h - 1 {
        for x in 1..tw_w - 1 {
            let v = 4.0f32 * tw[y * tw_w + x]
                - tw[(y - 1) * tw_w + x]
                - tw[(y + 1) * tw_w + x]
                - tw[y * tw_w + x - 1]
                - tw[y * tw_w + x + 1];
            lap.push(v);
        }
    }
    let ostr = edytor::zaokraglij(var_f32(&lap) as f64, 1);
    let r = ((0.09 * (x1 - x0) as f64) as i64).max(2);
    let mut oczy: Vec<f64> = Vec::new();
    for (ex, ey) in [(f[5] * w as f64, f[6] * h as f64), (f[7] * w as f64, f[8] * h as f64)] {
        let exi = ex as i64;
        let eyi = ey as i64;
        let ys = (eyi - r).max(0).min(h as i64) as usize;
        let xs = (exi - r).max(0).min(w as i64) as usize;
        let ye = python_slice_stop(eyi + r + 1, h);
        let xe = python_slice_stop(exi + r + 1, w);
        if ye > ys && xe > xs {
            let mut o = Vec::with_capacity((ye - ys) * (xe - xs));
            for yy in ys..ye {
                for xx in xs..xe {
                    o.push(szary[yy * w + xx]);
                }
            }
            if !o.is_empty() {
                oczy.push(std_f32(&o) as f64);
            }
        }
    }
    let oczy_val = if oczy.is_empty() {
        0.0
    } else {
        let suma: f64 = oczy.iter().sum();
        let tw_std = std_f32(&tw) as f64;
        edytor::zaokraglij(suma / oczy.len() as f64 / (tw_std + 1.0), 3)
    };
    (ostr, oczy_val)
}

fn linspace_idx(start: f64, stop: f64, num: usize, limit: usize) -> Vec<usize> {
    let mut out = Vec::with_capacity(num);
    if num == 0 {
        return out;
    }
    let div = (num - 1) as f64;
    let step = if div != 0.0 { (stop - start) / div } else { 0.0 };
    for i in 0..num {
        let val = if i + 1 == num { stop } else { start + i as f64 * step };
        let rounded = val.round_ties_even();
        let idx = if rounded.is_nan() { 0 } else { rounded as i64 };
        let gora = (limit as i64) - 1;
        out.push(idx.clamp(0, gora.max(0)) as usize);
    }
    out
}

fn obszar(szary: &[f32], w: usize, h: usize, x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<f32> {
    let ys = linspace_idx(y0, y1, SIATKA.0, h);
    let xs = linspace_idx(x0, x1, SIATKA.1, w);
    let mut o = Vec::with_capacity(ys.len() * xs.len());
    for &yy in &ys {
        for &xx in &xs {
            o.push(szary[yy * w + xx]);
        }
    }
    let mean = kolor_math::mean_f32(&o);
    let sd = std_f32(&o);
    let denom = sd + 8.0f32;
    o.into_iter().map(|v| (v - mean) / denom).collect()
}

/// Twarz (0–1, z punktami) → (obszar ust i szczęki, obszar oczu i nosa) w znormalizowanej jasności.
pub(crate) fn obszary(f: &[f64; 15], szary: &[f32], w: usize, h: usize) -> (Vec<f32>, Vec<f32>) {
    let wf = w as f64;
    let hf = h as f64;
    let ex1 = f[5] * wf;
    let ey1 = f[6] * hf;
    let ex2 = f[7] * wf;
    let ey2 = f[8] * hf;
    let ny = f[10] * hf;
    let mx1 = f[11] * wf;
    let my1 = f[12] * hf;
    let mx2 = f[13] * wf;
    let my2 = f[14] * hf;
    let fw = (f[2] - f[0]) * wf;
    let mw = max_f64((mx2 - mx1).abs(), 0.25 * fw);
    let mx = (mx1 + mx2) / 2.0;
    let my = (my1 + my2) / 2.0;
    let usta = obszar(szary, w, h, mx - 0.8 * mw, my - 0.5 * mw, mx + 0.8 * mw, my + 0.9 * mw);
    let oczy = obszar(
        szary,
        w,
        h,
        min_f64(ex1, ex2) - 0.2 * mw,
        min_f64(ey1, ey2) - 0.3 * mw,
        max_f64(ex1, ex2) + 0.2 * mw,
        ny,
    );
    (usta, oczy)
}

fn mean_abs_diff_f32(a: &[f32], b: &[f32]) -> f32 {
    let mut d = Vec::with_capacity(a.len().min(b.len()));
    for (x, y) in a.iter().zip(b.iter()) {
        d.push((*x - *y).abs());
    }
    kolor_math::mean_f32(&d)
}

struct Poprz {
    f: [f64; 15],
    u: Vec<f32>,
    o: Vec<f32>,
}

/// Chwila → twarze [x0, y0, x1, y1, ruch]; ruch z poprzednią klatką ciągu (ta sama twarz = najbliższy środek).
fn ruch_ust(
    det: &yunet::Detektor,
    src: &Path,
    chwile: &[f64],
    w: usize,
    h: usize,
) -> Result<Map<String, Value>, BladSkryptu> {
    let mut out = Map::new();
    let mut poprz: Vec<Poprz> = Vec::new();
    let mut ost: Option<f64> = None;
    klatki(src, chwile, w, h, |t: f64, rgb: &[u8]| -> Result<(), BladSkryptu> {
        if ost.is_none_or(|o| t - o > 1.5 * USTA_CO) {
            poprz.clear();
        }
        ost = Some(t);
        let sz = szary(rgb, w, h)?;
        let twarze = det.twarze_rgb(rgb, w, h).map_err(blad_detektora)?;
        let mut teraz: Vec<Poprz> = Vec::new();
        let mut wynik: Vec<Value> = Vec::new();
        for f in twarze {
            let (u, o) = obszary(&f, &sz, w, h);
            let cx = (f[0] + f[2]) / 2.0;
            let fw = f[2] - f[0];
            let mut para_idx: Option<usize> = None;
            let mut best_d = f64::INFINITY;
            for (idx, p) in poprz.iter().enumerate() {
                let pcx = (p.f[0] + p.f[2]) / 2.0;
                let d = (pcx - cx).abs();
                if d < best_d {
                    best_d = d;
                    para_idx = Some(idx);
                }
            }
            let mut ruch: Option<f64> = None;
            if let Some(idx) = para_idx {
                let p = &poprz[idx];
                let pcx = (p.f[0] + p.f[2]) / 2.0;
                if (pcx - cx).abs() < 0.5 * fw {
                    let mu = mean_abs_diff_f32(&u, &p.u);
                    let mo = mean_abs_diff_f32(&o, &p.o);
                    let d = mu - 0.5f32 * mo;
                    ruch = Some(edytor::zaokraglij(max_f64(0.0, d as f64), 4));
                }
            }
            wynik.push(Value::Array(vec![
                json_float(f[0]),
                json_float(f[1]),
                json_float(f[2]),
                json_float(f[3]),
                match ruch {
                    Some(x) => json_float(x),
                    None => Value::Null,
                },
            ]));
            teraz.push(Poprz { f, u, o });
        }
        poprz = teraz;
        out.insert(klucz_czasu(t), Value::Array(wynik));
        Ok(())
    })?;
    Ok(out)
}

// ---------------------------------------------------------------- podkomendy: wykryj, usta, ocen

/// Twarze z jakością w próbkach co `co` s odcinków źródła (pamięć `<nagranie>.twarze.json` obok nagrania).
pub(crate) fn wykryj(src: &Path, odcinki: &[(f64, f64)], co: f64) -> Result<Value, BladSkryptu> {
    let (w_src, h_src, _sdr) = probe_wideo(src)?;
    let (w, h) = yunet::rozmiar(w_src as usize, h_src as usize);
    let pp = pamiec_path(src);
    let mut pam = wczytaj_pamiec(&pp)?;
    let model_id = &yunet::MODEL_SHA256[..12];
    let pasuje = pam.get("model").and_then(Value::as_str) == Some(model_id)
        && pam.get("co").and_then(Value::as_f64) == Some(co)
        && pam.get("w").and_then(Value::as_f64) == Some(w_src as f64)
        && pam.get("h").and_then(Value::as_f64) == Some(h_src as f64)
        && pam.get("wersja").and_then(Value::as_f64) == Some(WERSJA as f64);
    if !pasuje {
        pam = pam_start(model_id, co, w_src, h_src);
    }
    let chwile = chwile_z_odcinkow(odcinki, co);
    let brak: Vec<f64> = {
        let probki = pam
            .get("probki")
            .and_then(Value::as_object)
            .ok_or_else(|| traceback("KeyError", "'probki'"))?;
        chwile
            .iter()
            .copied()
            .filter(|t| !probki.contains_key(&klucz_czasu(*t)))
            .collect()
    };
    if !brak.is_empty() {
        let det = yunet::Detektor::nowy().map_err(blad_detektora)?;
        {
            let probki = pam
                .get_mut("probki")
                .and_then(Value::as_object_mut)
                .ok_or_else(|| traceback("KeyError", "'probki'"))?;
            klatki(src, &brak, w, h, |t: f64, rgb: &[u8]| -> Result<(), BladSkryptu> {
                let sz = szary(rgb, w, h)?;
                let twarze = det.twarze_rgb(rgb, w, h).map_err(blad_detektora)?;
                let mut faces: Vec<Value> = Vec::with_capacity(twarze.len());
                for f in &twarze {
                    let (ostr, oczy) = jakosc(f, &sz, w, h);
                    let mut arr: Vec<f64> = f.to_vec();
                    arr.push(ostr);
                    arr.push(oczy);
                    faces.push(f64_array_value(&arr));
                }
                probki.insert(klucz_czasu(t), Value::Array(faces));
                Ok(())
            })?;
        }
        zapisz_pamiec(&pp, &pam);
    }
    let mut samples: Vec<Value> = Vec::new();
    for t in &chwile {
        let key = klucz_czasu(*t);
        if let Some(faces) = pam.get("probki").and_then(Value::as_object).and_then(|p| p.get(&key)) {
            samples.push(Value::Array(vec![json_float(*t), faces.clone()]));
        }
    }
    let mut out = Map::new();
    out.insert("w".to_owned(), Value::Number(Number::from(w_src)));
    out.insert("h".to_owned(), Value::Number(Number::from(h_src)));
    out.insert("co".to_owned(), json_float(co));
    out.insert("probki".to_owned(), Value::Array(samples));
    Ok(Value::Object(out))
}

/// Ruch ust każdej twarzy w odcinkach źródła (gęste próbki co `co` s).
pub(crate) fn usta(src: &Path, odcinki: &[(f64, f64)], co: f64) -> Result<Value, BladSkryptu> {
    let (w_src, h_src, _sdr) = probe_wideo(src)?;
    let (w, h) = yunet::rozmiar(w_src as usize, h_src as usize);
    let pp = pamiec_path(src);
    let mut pam = wczytaj_pamiec(&pp)?;
    let model_id = &yunet::MODEL_SHA256[..12];
    let pasuje = pam.get("model").and_then(Value::as_str) == Some(model_id)
        && pam.get("w").and_then(Value::as_f64) == Some(w_src as f64)
        && pam.get("h").and_then(Value::as_f64) == Some(h_src as f64)
        && pam.get("wersja").and_then(Value::as_f64) == Some(WERSJA as f64);
    if !pasuje {
        pam = pam_start(model_id, CO, w_src, h_src);
    }
    let usta_co_ok = pam
        .get("usta")
        .and_then(Value::as_object)
        .and_then(|u| u.get("co"))
        .and_then(Value::as_f64)
        == Some(co);
    if !usta_co_ok {
        let mut u = Map::new();
        u.insert("co".to_owned(), json_float(co));
        u.insert("probki".to_owned(), Value::Object(Map::new()));
        if let Some(obj) = pam.as_object_mut() {
            obj.insert("usta".to_owned(), Value::Object(u));
        }
    }
    let mut nowe: Vec<(String, Value)> = Vec::new();
    let mut det: Option<yunet::Detektor> = None;
    for &(od, do_) in odcinki {
        let chwile = siatka(max_f64(0.0, od - co), do_, co);
        let wszystkie = {
            let zapis = pam
                .get("usta")
                .and_then(Value::as_object)
                .and_then(|u| u.get("probki"))
                .and_then(Value::as_object)
                .ok_or_else(|| traceback("KeyError", "'probki'"))?;
            chwile.iter().skip(1).all(|t| zapis.contains_key(&klucz_czasu(*t)))
        };
        if wszystkie {
            continue;
        }
        if det.is_none() {
            det = Some(yunet::Detektor::nowy().map_err(blad_detektora)?);
        }
        let det_ref = match det.as_ref() {
            Some(d) => d,
            None => return Err(traceback("RuntimeError", "brak detektora")),
        };
        let wynik = ruch_ust(det_ref, src, &chwile, w, h)?;
        for (k, v) in wynik {
            nowe.push((k, v));
        }
    }
    if !nowe.is_empty() {
        if let Some(zapis) = pam
            .get_mut("usta")
            .and_then(Value::as_object_mut)
            .and_then(|u| u.get_mut("probki"))
            .and_then(Value::as_object_mut)
        {
            for (k, v) in nowe {
                zapis.insert(k, v);
            }
        }
        zapisz_pamiec(&pp, &pam);
    }
    let chwile = chwile_z_odcinkow(odcinki, co);
    let mut samples: Vec<Value> = Vec::new();
    for t in &chwile {
        let key = klucz_czasu(*t);
        if let Some(v) = pam
            .get("usta")
            .and_then(Value::as_object)
            .and_then(|u| u.get("probki"))
            .and_then(Value::as_object)
            .and_then(|z| z.get(&key))
        {
            samples.push(Value::Array(vec![json_float(*t), v.clone()]));
        }
    }
    let mut out = Map::new();
    out.insert("w".to_owned(), Value::Number(Number::from(w_src)));
    out.insert("h".to_owned(), Value::Number(Number::from(h_src)));
    out.insert("co".to_owned(), json_float(co));
    out.insert("probki".to_owned(), Value::Array(samples));
    Ok(Value::Object(out))
}

/// Twarze z jakością w dokładnych chwilach (bez pamięci).
pub(crate) fn ocen(src: &Path, chwile: &[f64]) -> Result<Value, BladSkryptu> {
    let (w_src, h_src, sdr) = probe_wideo(src)?;
    let (w, h) = yunet::rozmiar(w_src as usize, h_src as usize);
    let det = yunet::Detektor::nowy().map_err(blad_detektora)?;
    let mut ch = chwile.to_vec();
    sort_f64(&mut ch);
    let mut out_samples: Vec<Value> = Vec::new();
    let size = w * h * 3;
    for t in ch {
        let vf = wideo_lib::z_sdr(&format!("scale={w}:{h}"), &sdr);
        let args: Vec<String> = vec![
            "ffmpeg".to_owned(),
            "-nostdin".to_owned(),
            "-hide_banner".to_owned(),
            "-loglevel".to_owned(),
            "error".to_owned(),
            "-ss".to_owned(),
            format!("{t:.3}"),
            "-i".to_owned(),
            edytor::tekst_sciezki(src),
            "-vf".to_owned(),
            vf,
            "-frames:v".to_owned(),
            "1".to_owned(),
            "-f".to_owned(),
            "rawvideo".to_owned(),
            "-pix_fmt".to_owned(),
            "rgb24".to_owned(),
            "-".to_owned(),
        ];
        let out = Command::new(&args[0])
            .args(&args[1..])
            .output()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&args[0]))))?;
        let kod = out.status.code().unwrap_or(1);
        if !out.status.success() {
            return Err(blad_cmd(&args, kod));
        }
        if out.stdout.len() < size {
            continue;
        }
        let rgb = &out.stdout[..size];
        let sz = szary(rgb, w, h)?;
        let twarze = det.twarze_rgb(rgb, w, h).map_err(blad_detektora)?;
        let mut faces: Vec<Value> = Vec::with_capacity(twarze.len());
        for f in &twarze {
            let (ostr, oczy) = jakosc(f, &sz, w, h);
            let mut arr: Vec<f64> = f.to_vec();
            arr.push(ostr);
            arr.push(oczy);
            faces.push(f64_array_value(&arr));
        }
        out_samples.push(Value::Array(vec![json_float(t), Value::Array(faces)]));
    }
    let mut out = Map::new();
    out.insert("w".to_owned(), Value::Number(Number::from(w_src)));
    out.insert("h".to_owned(), Value::Number(Number::from(h_src)));
    out.insert("probki".to_owned(), Value::Array(out_samples));
    Ok(Value::Object(out))
}

/// `wykryj` natywnie; błąd albo brak modelu = `None` z uwagą na stderr (kadr wraca do stałego `--x`).
#[allow(dead_code)]
pub(crate) fn wykryj_gdzies(src: &Path, odcinki: &[(f64, f64)], co: f64) -> Option<Value> {
    match wykryj(src, odcinki, co) {
        Ok(v) => Some(v),
        Err(blad) => {
            let powod = match blad {
                BladSkryptu::SystemExit(s) => s,
                BladSkryptu::SystemExitKod(k) => k.to_string(),
                BladSkryptu::Traceback { tekst, .. } => tekst,
                BladSkryptu::Lancuch(ogniwa) => ogniwa
                    .iter()
                    .map(|(typ, tekst)| format!("{typ}: {tekst}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            eprintln!("uwaga: wykrywanie twarzy niedostępne ({powod}); kadr ze stałego --x");
            None
        }
    }
}

// ---------------------------------------------------------------- tor twarzy i kadr za twarzą

fn pole_face(f: &[f64]) -> f64 {
    max_f64(0.0, face_at(f, 2) - face_at(f, 0)) * max_f64(0.0, face_at(f, 3) - face_at(f, 1))
}

/// Ta sama twarz w dwóch próbkach: środki bliżej niż 0,6 szerokości większej z nich.
pub(crate) fn ta_sama(a: &[f64], b: &[f64]) -> bool {
    let dx = (face_at(a, 0) + face_at(a, 2) - face_at(b, 0) - face_at(b, 2)) / 2.0;
    let dy = (face_at(a, 1) + face_at(a, 3) - face_at(b, 1) - face_at(b, 3)) / 2.0;
    (dx * dx + dy * dy).sqrt() < 0.6 * max_f64(face_at(a, 2) - face_at(a, 0), face_at(b, 2) - face_at(b, 0))
}

#[derive(Clone, Debug)]
pub(crate) struct TorPunkt {
    pub(crate) t: f64,
    pub(crate) f: Option<[f64; 4]>,
    pub(crate) z_wykrycia: bool,
}

fn value_float(v: &Value) -> Result<f64, BladSkryptu> {
    let d = edytor::dane_z_json(v);
    edytor::float_z_dane(&d).map_err(BladSkryptu::from)
}

fn twarze_z_probki(p: &Value) -> Result<(f64, Vec<Vec<f64>>), BladSkryptu> {
    let arr = p.as_array().ok_or_else(|| {
        traceback(
            "TypeError",
            format!("'{}' object is not subscriptable", fjson::typ_pythona(p)),
        )
    })?;
    let t = value_float(
        arr.first()
            .ok_or_else(|| traceback("IndexError", "list index out of range"))?,
    )?;
    let faces_val = arr
        .get(1)
        .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
    let mut faces = Vec::new();
    match faces_val {
        Value::Array(fa) => {
            for f in fa {
                let farr = f.as_array().ok_or_else(|| {
                    traceback(
                        "TypeError",
                        format!("'{}' object is not subscriptable", fjson::typ_pythona(f)),
                    )
                })?;
                let mut nums = Vec::with_capacity(farr.len());
                for x in farr {
                    nums.push(value_float(x)?);
                }
                faces.push(nums);
            }
        }
        v if !fjson::prawdziwa(v) => {}
        v => {
            return Err(traceback(
                "TypeError",
                format!("'{}' object is not iterable", fjson::typ_pythona(v)),
            ));
        }
    }
    Ok((t, faces))
}

/// Próbki `wykryj` → tor jednej twarzy [t, [x0,y0,x1,y1] albo None, z wykrycia].
pub(crate) fn tor(probki: &[Value], granice: &[f64], co: f64, luka: f64) -> Result<Vec<TorPunkt>, BladSkryptu> {
    let mut gr = granice.to_vec();
    sort_f64(&mut gr);
    let ujecie = |t: f64| bisect_right(&gr, t + 1e-6);
    let mut out: Vec<TorPunkt> = Vec::new();
    let mut cur: Option<[f64; 4]> = None;
    let mut uj: Option<usize> = None;
    for p in probki {
        let (t, twarze) = twarze_z_probki(p)?;
        let teraz_uj = ujecie(t);
        if uj != Some(teraz_uj) {
            cur = None;
            uj = Some(teraz_uj);
        }
        if !twarze.is_empty() {
            let mut best_idx = 0usize;
            let mut best_key = f64::NEG_INFINITY;
            for (idx, f) in twarze.iter().enumerate() {
                let bonus = if cur.as_ref().is_some_and(|c| ta_sama(f, c)) {
                    PRZY
                } else {
                    1.0
                };
                let key = pole_face(f) * face_at(f, 4) * bonus;
                if key > best_key {
                    best_key = key;
                    best_idx = idx;
                }
            }
            let f = &twarze[best_idx];
            cur = Some([
                edytor::zaokraglij(face_at(f, 0), 4),
                edytor::zaokraglij(face_at(f, 1), 4),
                edytor::zaokraglij(face_at(f, 2), 4),
                edytor::zaokraglij(face_at(f, 3), 4),
            ]);
            out.push(TorPunkt {
                t,
                f: cur,
                z_wykrycia: true,
            });
        } else {
            out.push(TorPunkt {
                t,
                f: None,
                z_wykrycia: false,
            });
        }
    }
    let mut ost: Option<usize> = None;
    for k in 0..out.len() {
        let f_cur = match out[k].f {
            Some(f) => f,
            None => continue,
        };
        if let Some(o) = ost
            && k > o + 1
            && (k - o - 1) as f64 * co <= luka + 1e-6
            && ujecie(out[k].t) == ujecie(out[o].t)
        {
            let a = out[o].f.unwrap_or([0.0; 4]);
            let ta = out[o].t;
            let t = out[k].t;
            for p in &mut out[(o + 1)..k] {
                let u = (p.t - ta) / (t - ta);
                p.f = Some([
                    edytor::zaokraglij(a[0] + (f_cur[0] - a[0]) * u, 4),
                    edytor::zaokraglij(a[1] + (f_cur[1] - a[1]) * u, 4),
                    edytor::zaokraglij(a[2] + (f_cur[2] - a[2]) * u, 4),
                    edytor::zaokraglij(a[3] + (f_cur[3] - a[3]) * u, 4),
                ]);
            }
        }
        ost = Some(k);
    }
    Ok(out)
}

fn tor_json(punkty: &[TorPunkt]) -> Value {
    Value::Array(
        punkty
            .iter()
            .map(|p| {
                Value::Array(vec![
                    json_float(p.t),
                    match p.f {
                        Some(f) => f64_array_value(&f),
                        None => Value::Null,
                    },
                    Value::Bool(p.z_wykrycia),
                ])
            })
            .collect(),
    )
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct UstawienieKadru {
    pub(crate) od: f64,
    pub(crate) do_: f64,
    pub(crate) lewa: i64,
    pub(crate) gora: i64,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct KluczKadru {
    pub(crate) t: f64,
    pub(crate) x: i64,
    pub(crate) y: i64,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct KawalekKadru {
    pub(crate) od: f64,
    pub(crate) w: i64,
    pub(crate) h: i64,
    pub(crate) zoom: f64,
    pub(crate) klucze: Vec<KluczKadru>,
}

/// Kadr o proporcjach w:h: największy mieszczący się w źródle kadr_w×kadr_h, pomniejszony `zoom` razy (boki parzyste).
#[allow(dead_code)]
pub(crate) fn okno(kadr_w: i64, kadr_h: i64, w: i64, h: i64, zoom: f64) -> (i64, i64) {
    let k = min_f64(kadr_w as f64 / w as f64, kadr_h as f64 / h as f64) / max_f64(1.0, zoom);
    let cw = ((w as f64 * k) as i64 / 2 * 2).max(2);
    let ch = ((h as f64 * k) as i64 / 2 * 2).max(2);
    (cw, ch)
}

#[allow(dead_code)]
fn polozenie(lo: f64, hi: f64, chce: f64, dl: f64, bok: f64) -> f64 {
    let a = hi - dl;
    let b = lo;
    let p = min_f64(max_f64(chce, min_f64(a, b)), max_f64(a, b));
    min_f64(max_f64(p, 0.0), max_f64(0.0, bok - dl))
}

#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
fn zamknij_grupe(
    out: &mut Vec<UstawienieKadru>,
    g: &[(f64, f64, f64, f64, f64)],
    m: &[f64; 8],
    cw: i64,
    ch: i64,
    kadr_w: i64,
    kadr_h: i64,
    ky: f64,
) {
    let (Some(pierwsza), Some(ostatnia)) = (g.first(), g.last()) else {
        return;
    };
    let fx = (m[0] + m[1]) / 2.0;
    let fy = (m[2] + m[3]) / 2.0;
    let lewa = edytor::zaokraglij_do_int(polozenie(m[4], m[5], fx - cw as f64 / 2.0, cw as f64, kadr_w as f64));
    let gora = edytor::zaokraglij_do_int(polozenie(m[6], m[7], fy - ky * ch as f64, ch as f64, kadr_h as f64));
    out.push(UstawienieKadru {
        od: pierwsza.0,
        do_: ostatnia.0,
        lewa,
        gora,
    });
}

/// Ramki twarzy [(t, x0, y0, x1, y1)] w px → ustawienia kadru [(t od, t do, lewa, góra)].
#[allow(dead_code)]
pub(crate) fn ustawienia(
    ramki: &[(f64, f64, f64, f64, f64)],
    cw: i64,
    ch: i64,
    kadr_w: i64,
    kadr_h: i64,
    ky: f64,
) -> Vec<UstawienieKadru> {
    let mut out: Vec<UstawienieKadru> = Vec::new();
    let mut g: Vec<(f64, f64, f64, f64, f64)> = Vec::new();
    let mut m: [f64; 8] = [0.0; 8];
    for r in ramki {
        let cx = (r.1 + r.3) / 2.0;
        let cy = (r.2 + r.4) / 2.0;
        let n = if g.is_empty() {
            [cx, cx, cy, cy, r.1, r.3, r.2, r.4]
        } else {
            [
                min_f64(m[0], cx),
                max_f64(m[1], cx),
                min_f64(m[2], cy),
                max_f64(m[3], cy),
                min_f64(m[4], r.1),
                max_f64(m[5], r.3),
                min_f64(m[6], r.2),
                max_f64(m[7], r.4),
            ]
        };
        if !g.is_empty()
            && (n[1] - n[0] > 2.0 * MARTWA * cw as f64
                || n[3] - n[2] > 2.0 * MARTWA * ch as f64
                || n[5] - n[4] > ZAPAS * cw as f64
                || n[7] - n[6] > ZAPAS * ch as f64)
        {
            zamknij_grupe(&mut out, &g, &m, cw, ch, kadr_w, kadr_h, ky);
            g = vec![*r];
            m = [cx, cx, cy, cy, r.1, r.3, r.2, r.4];
        } else {
            g.push(*r);
            m = n;
        }
    }
    if !g.is_empty() {
        zamknij_grupe(&mut out, &g, &m, cw, ch, kadr_w, kadr_h, ky);
    }
    out
}

/// Tor twarzy → kawałki kadru między cięciami (ujęć i z edl.json).
#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
pub(crate) fn droga(
    tor_: &[TorPunkt],
    kadr_w: i64,
    kadr_h: i64,
    w: i64,
    h: i64,
    dlugosc: f64,
    sceny: &[f64],
    ciecia: &[f64],
    zoom: f64,
    x: f64,
) -> Vec<KawalekKadru> {
    let ky = if h > w { KADR_Y_PION } else { KADR_Y };
    let mut sc = sceny.to_vec();
    sort_f64(&mut sc);
    let mut ct = ciecia.to_vec();
    sort_f64(&mut ct);
    let mut granice: Vec<f64> = sc
        .iter()
        .chain(ct.iter())
        .copied()
        .filter(|t| *t > 0.0 && *t < dlugosc)
        .map(|t| edytor::zaokraglij(t, 3))
        .collect();
    sort_f64(&mut granice);
    granice.dedup();
    let ramki: Vec<(f64, f64, f64, f64, f64)> = tor_
        .iter()
        .filter_map(|p| {
            p.f.map(|f| {
                (
                    p.t,
                    f[0] * kadr_w as f64,
                    f[1] * kadr_h as f64,
                    f[2] * kadr_w as f64,
                    f[3] * kadr_h as f64,
                )
            })
        })
        .collect();
    let czasy: Vec<f64> = ramki.iter().map(|r| r.0).collect();
    let mut punkty: Vec<f64> = vec![0.0];
    punkty.extend(&granice);
    punkty.push(dlugosc);
    let mut out: Vec<KawalekKadru> = Vec::new();
    let mut ogn: Option<(f64, f64)> = None;
    let mut ogn_uj: Option<usize> = None;
    for para in punkty.windows(2) {
        let a = para[0];
        let b = para[1];
        let z = if zoom > 1.0 && bisect_right(&ct, a + 1e-6) % 2 == 1 {
            zoom
        } else {
            1.0
        };
        let (cw, ch) = okno(kadr_w, kadr_h, w, h, z);
        let uj = bisect_right(&sc, a + 1e-6);
        let lo = bisect_left(&czasy, a - 1e-6);
        let hi = bisect_left(&czasy, b - 1e-6).min(ramki.len());
        let rk: Vec<(f64, f64, f64, f64, f64)> = if lo < hi { ramki[lo..hi].to_vec() } else { Vec::new() };
        let mut ust = ustawienia(&rk, cw, ch, kadr_w, kadr_h, ky);
        if ust.is_empty() {
            if let Some((fx, fy)) = ogn
                && ogn_uj == Some(uj)
            {
                let lewa = edytor::zaokraglij_do_int(polozenie(fx, fx, fx - cw as f64 / 2.0, cw as f64, kadr_w as f64));
                let gora = edytor::zaokraglij_do_int(polozenie(fy, fy, fy - ky * ch as f64, ch as f64, kadr_h as f64));
                ust = vec![UstawienieKadru {
                    od: a,
                    do_: a,
                    lewa,
                    gora,
                }];
            } else {
                let xx = min_f64(1.0, max_f64(0.0, x));
                let lewa = edytor::zaokraglij_do_int((kadr_w - cw) as f64 * xx);
                let gora = edytor::zaokraglij_do_int((kadr_h - ch) as f64 / 2.0);
                ust = vec![UstawienieKadru {
                    od: a,
                    do_: a,
                    lewa,
                    gora,
                }];
            }
        } else if let Some(o) = ust.last() {
            ogn = Some((o.lewa as f64 + cw as f64 / 2.0, o.gora as f64 + ky * ch as f64));
            ogn_uj = Some(uj);
        }
        let mut klucze = vec![KluczKadru {
            t: edytor::zaokraglij(a, 3),
            x: ust[0].lewa,
            y: ust[0].gora,
        }];
        for i in 0..ust.len().saturating_sub(1) {
            let p = &ust[i];
            let n = &ust[i + 1];
            if p.lewa == n.lewa && p.gora == n.gora {
                continue;
            }
            let od = edytor::zaokraglij(max_f64(p.do_, n.od - PRZEJAZD), 3);
            if let Some(last) = klucze.last()
                && od > last.t
            {
                klucze.push(KluczKadru {
                    t: od,
                    x: p.lewa,
                    y: p.gora,
                });
            }
            klucze.push(KluczKadru {
                t: edytor::zaokraglij(n.od, 3),
                x: n.lewa,
                y: n.gora,
            });
        }
        out.push(KawalekKadru {
            od: edytor::zaokraglij(a, 3),
            w: cw,
            h: ch,
            zoom: z,
            klucze,
        });
    }
    out
}

#[allow(dead_code)]
fn gladko(u: f64) -> f64 {
    let u = min_f64(1.0, max_f64(0.0, u));
    u * u * (3.0 - 2.0 * u)
}

/// Kadr w chwili t: (lewa, góra, szerokość, wysokość) w px źródła, tak jak policzy go ffmpeg z `polecenia`.
#[allow(dead_code)]
pub(crate) fn pozycja(kawalki: &[KawalekKadru], t: f64) -> Result<(f64, f64, i64, i64), BladSkryptu> {
    if kawalki.is_empty() {
        return Err(traceback("IndexError", "list index out of range"));
    }
    let ods: Vec<f64> = kawalki.iter().map(|k| k.od).collect();
    let idx = bisect_right(&ods, t + 1e-9).saturating_sub(1);
    let k = &kawalki[idx];
    if k.klucze.is_empty() {
        return Err(traceback("IndexError", "list index out of range"));
    }
    let ts: Vec<f64> = k.klucze.iter().map(|c| c.t).collect();
    let i = bisect_right(&ts, t + 1e-9).saturating_sub(1);
    if i + 1 >= k.klucze.len() {
        let kl = &k.klucze[i];
        return Ok((kl.x as f64, kl.y as f64, k.w, k.h));
    }
    let (t0, x0, y0) = (k.klucze[i].t, k.klucze[i].x, k.klucze[i].y);
    let (t1, x1, y1) = (k.klucze[i + 1].t, k.klucze[i + 1].x, k.klucze[i + 1].y);
    let s = gladko((t - t0) / (t1 - t0));
    Ok((
        x0 as f64 + (x1 - x0) as f64 * s,
        y0 as f64 + (y1 - y0) as f64 * s,
        k.w,
        k.h,
    ))
}

/// Plik ffmpeg `sendcmd` dla filtra crop.
#[allow(dead_code)]
pub(crate) fn polecenia(kawalki: &[KawalekKadru]) -> String {
    let mut linie: Vec<String> = Vec::new();
    for k in kawalki {
        for (i, kl) in k.klucze.iter().enumerate() {
            let (ex, ey) = if i + 1 < k.klucze.len() {
                let n = &k.klucze[i + 1];
                let t0 = kl.t;
                let t1 = n.t;
                let x0 = kl.x;
                let y0 = kl.y;
                let x1 = n.x;
                let y1 = n.y;
                let s = format!("clip((t-{t0:.3})/{:.3},0,1)", t1 - t0);
                let g = format!("{s}*{s}*(3-2*{s})");
                let ex = if x1 != x0 {
                    format!("{x0}+({})*{g}", x1 - x0)
                } else {
                    format!("{x0}")
                };
                let ey = if y1 != y0 {
                    format!("{y0}+({})*{g}", y1 - y0)
                } else {
                    format!("{y0}")
                };
                (ex, ey)
            } else {
                (format!("{}", kl.x), format!("{}", kl.y))
            };
            let rozm = if i == 0 {
                format!("crop w {}, crop h {}, ", k.w, k.h)
            } else {
                String::new()
            };
            linie.push(format!("{:.3} {rozm}crop x '{ex}', crop y '{ey}';", kl.t));
        }
    }
    format!("{}\n", linie.join("\n"))
}

/// Filtry kadru przed skalowaniem: sendcmd z pliku `polecenia` i crop od pierwszego klucza, za nim `null`.
#[allow(dead_code)]
pub(crate) fn filtr_kadru(kawalki: &[KawalekKadru], plik: &str) -> Result<String, BladSkryptu> {
    let k0 = kawalki
        .first()
        .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
    let kl0 = k0
        .klucze
        .first()
        .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
    Ok(format!(
        "sendcmd=f={plik},crop=w={}:h={}:x={}:y={},null",
        k0.w, k0.h, kl0.x, kl0.y
    ))
}

/// (próbki z wykrytą twarzą, z nich twarz ucięta przez kadr).
#[allow(dead_code)]
pub(crate) fn ucieta<F>(tor_: &[TorPunkt], kadr: F, kadr_w: i64, kadr_h: i64) -> (usize, usize)
where
    F: Fn(f64) -> (f64, f64, f64, f64),
{
    let mut n = 0usize;
    let mut zle = 0usize;
    for p in tor_ {
        if !p.z_wykrycia {
            continue;
        }
        let Some(f) = p.f else {
            continue;
        };
        let x0 = f[0] * kadr_w as f64;
        let y0 = f[1] * kadr_h as f64;
        let x1 = f[2] * kadr_w as f64;
        let y1 = f[3] * kadr_h as f64;
        let (lw, gr, cw, ch) = kadr(p.t);
        let wsp =
            max_f64(0.0, min_f64(x1, lw + cw) - max_f64(x0, lw)) * max_f64(0.0, min_f64(y1, gr + ch) - max_f64(y0, gr));
        n += 1;
        if wsp < UCIETA * max_f64(1e-9, (x1 - x0) * (y1 - y0)) {
            zle += 1;
        }
    }
    (n, zle)
}

// ---------------------------------------------------------------- argumenty i podkomendy

fn odcinki_arg(s: &str) -> Result<Vec<(f64, f64)>, BladSkryptu> {
    let mut out = Vec::new();
    for kaw in s.split(',') {
        let kaw = kaw.trim();
        let (a, b) = match kaw.split_once('-') {
            Some((a, b)) => (a, b),
            None => (kaw, ""),
        };
        if !a.is_empty() && !b.is_empty() {
            let fa = float_str(a)?;
            let fb = float_str(b)?;
            if fb > fa && fa >= 0.0 {
                out.push((fa, fb));
            }
        }
    }
    if out.is_empty() {
        return Err(BladSkryptu::SystemExit(
            "--odcinki: od-do[,od-do…] w sekundach źródła".to_owned(),
        ));
    }
    Ok(out)
}

fn cmd_tor(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let nagranie = tekst_wymagany(pola, "nagranie")?;
    let src = edytor::resolve_sciezki(&sciezka(&nagranie));
    let dl = wideo_lib::duration(&src).map_err(BladSkryptu::from)?;
    let d = wykryj(&src, &[(0.0, dl)], CO)?;
    let sceny = crate::klipy::sceny(&src, 0.35)?;
    let ciecia_str = pola.get("ciecia").and_then(Value::as_str).unwrap_or("");
    let mut ciecia: Vec<f64> = Vec::new();
    for x in ciecia_str.split(',') {
        if !x.trim().is_empty() {
            ciecia.push(float_str(x)?);
        }
    }
    let probki = d.get("probki").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut granice = sceny.clone();
    granice.extend(ciecia);
    let co = d.get("co").and_then(Value::as_f64).unwrap_or(CO);
    let punkty = tor(&probki, &granice, co, LUKA)?;
    let mut out = Map::new();
    out.insert("w".to_owned(), d.get("w").cloned().unwrap_or(Value::Null));
    out.insert("h".to_owned(), d.get("h").cloned().unwrap_or(Value::Null));
    out.insert("co".to_owned(), d.get("co").cloned().unwrap_or(Value::Null));
    out.insert(
        "sceny".to_owned(),
        Value::Array(sceny.iter().map(|t| json_float(*t)).collect()),
    );
    out.insert("tor".to_owned(), tor_json(&punkty));
    println!("{}", fjson::dumps(&Value::Object(out), false, false, None));
    Ok(0)
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    match cmd.as_str() {
        "model" => {
            let p = model()?;
            println!("{}", edytor::tekst_sciezki(&p));
            Ok(0)
        }
        "wykryj" => {
            let nagranie = tekst_wymagany(&pola, "nagranie")?;
            let src = edytor::resolve_sciezki(&sciezka(&nagranie));
            let odcinki = odcinki_arg(&tekst_wymagany(&pola, "odcinki")?)?;
            let co = pola.get("co").and_then(Value::as_f64).unwrap_or(CO);
            let v = wykryj(&src, &odcinki, 0.04f64.max(co))?;
            println!("{}", fjson::dumps(&v, false, false, None));
            Ok(0)
        }
        "usta" => {
            let nagranie = tekst_wymagany(&pola, "nagranie")?;
            let src = edytor::resolve_sciezki(&sciezka(&nagranie));
            let odcinki = odcinki_arg(&tekst_wymagany(&pola, "odcinki")?)?;
            let co = pola.get("co").and_then(Value::as_f64).unwrap_or(USTA_CO);
            let v = usta(&src, &odcinki, 0.04f64.max(co))?;
            println!("{}", fjson::dumps(&v, false, false, None));
            Ok(0)
        }
        "ocen" => {
            let nagranie = tekst_wymagany(&pola, "nagranie")?;
            let src = edytor::resolve_sciezki(&sciezka(&nagranie));
            let chwile_str = tekst_wymagany(&pola, "chwile")?;
            let mut chwile: Vec<f64> = Vec::new();
            for x in chwile_str.split(',') {
                if !x.trim().is_empty() {
                    chwile.push(float_str(x)?);
                }
            }
            let v = ocen(&src, &chwile)?;
            println!("{}", fjson::dumps(&v, false, false, None));
            Ok(0)
        }
        "tor" => cmd_tor(&pola),
        _ => Err(traceback("KeyError", format!("'{cmd}'"))),
    }
}

/// Uruchamia `twarze.py` z argumentami `argv` (bez nazwy skryptu).
pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
