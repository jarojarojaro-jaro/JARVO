//! Obliczenia koloru z `profiles/jarvo-wideo/scripts/kolor.py` (pomiar klatek, tablica 3D LUT, auto, dopasowanie
//! ujęć, nauka looku) w Ruście: klatki czyta ffmpeg (`rgb48le`), reszta liczy się natywnie, bez Pythona.

use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use jarvo_rdzen::fundament::json::{dumps, prawdziwa};
use jarvo_rdzen::system;
use serde_json::{Map, Value};

use super::py::{self, max_f64, min_f64, round_f64, round_int};
use super::{Stan, proces, tor};

const BOK: i64 = 480;
const KLATEK: usize = 6;
const EV_MAX: f64 = 0.7;
const SRODEK_MIN: f64 = 0.75;
const ZYSK_MAX: f64 = 0.15;
const KONTRAST_MAX: f64 = 0.15;
const SZAROSC_18: f64 = 0.49;
const KOLOR_LUT_N: usize = 33;

const P_PRZEPALENIA: f64 = 2.0;
const P_CZERNIE: f64 = 5.0;
const P_JASNOSC: (f64, f64) = (0.36, 0.55);
const P_NOC: (f64, f64) = (0.22, 0.55);
const P_NOC_JASNOSC: (f64, f64) = (0.06, 0.30);
const P_TWARZ: (f64, f64) = (0.40, 0.70);
const P_KONTRAST: (f64, f64) = (0.45, 0.85);
const P_DOMINANTA: f64 = 4.0;
const P_NASYCENIE: (f64, f64) = (14.0, 45.0);
const P_KOLEC: f64 = 75.0;
const P_SKORA_ODCIEN: (f64, f64) = (105.0, 138.0);
const P_SKOK_JASNOSCI: f64 = 0.12;
const P_SKOK_BARWY: f64 = 6.0;

fn f64_value(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn para(a: f64, b: f64) -> Value {
    Value::Array(vec![f64_value(a), f64_value(b)])
}

fn progi_value() -> Value {
    let mut m = Map::new();
    m.insert("przepalenia".to_owned(), f64_value(P_PRZEPALENIA));
    m.insert("czernie".to_owned(), f64_value(P_CZERNIE));
    m.insert("jasnosc".to_owned(), para(P_JASNOSC.0, P_JASNOSC.1));
    m.insert("noc".to_owned(), para(P_NOC.0, P_NOC.1));
    m.insert("noc_jasnosc".to_owned(), para(P_NOC_JASNOSC.0, P_NOC_JASNOSC.1));
    m.insert("twarz".to_owned(), para(P_TWARZ.0, P_TWARZ.1));
    m.insert("kontrast".to_owned(), para(P_KONTRAST.0, P_KONTRAST.1));
    m.insert("dominanta".to_owned(), f64_value(P_DOMINANTA));
    m.insert("nasycenie".to_owned(), para(P_NASYCENIE.0, P_NASYCENIE.1));
    m.insert("kolec".to_owned(), f64_value(P_KOLEC));
    m.insert("skora_odcien".to_owned(), para(P_SKORA_ODCIEN.0, P_SKORA_ODCIEN.1));
    m.insert("skok_jasnosci".to_owned(), f64_value(P_SKOK_JASNOSCI));
    m.insert("skok_barwy".to_owned(), f64_value(P_SKOK_BARWY));
    Value::Object(m)
}

type Twarze = Vec<Vec<[f64; 4]>>;

#[derive(Clone, Debug)]
struct Klatka {
    w: usize,
    h: usize,
    px: Vec<f32>,
}

#[derive(Clone, Debug)]
struct Skora {
    odcien: f64,
    jasnosc: f64,
    nasycenie: f64,
}

impl Skora {
    fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("odcien".to_owned(), f64_value(self.odcien));
        m.insert("jasnosc".to_owned(), f64_value(self.jasnosc));
        m.insert("nasycenie".to_owned(), f64_value(self.nasycenie));
        Value::Object(m)
    }
}

#[derive(Clone, Debug)]
struct Pomiar {
    jasnosc: f64,
    p10: f64,
    p90: f64,
    kontrast: f64,
    przepalenia: f64,
    czernie: f64,
    a: f64,
    b: f64,
    dominanta: f64,
    nasycenie: f64,
    nasycenie_p95: f64,
    skora: Option<Skora>,
    noc: bool,
    klatek: usize,
}

impl Pomiar {
    fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("jasnosc".to_owned(), f64_value(self.jasnosc));
        m.insert("p10".to_owned(), f64_value(self.p10));
        m.insert("p90".to_owned(), f64_value(self.p90));
        m.insert("kontrast".to_owned(), f64_value(self.kontrast));
        m.insert("przepalenia".to_owned(), f64_value(self.przepalenia));
        m.insert("czernie".to_owned(), f64_value(self.czernie));
        m.insert("a".to_owned(), f64_value(self.a));
        m.insert("b".to_owned(), f64_value(self.b));
        m.insert("dominanta".to_owned(), f64_value(self.dominanta));
        m.insert("nasycenie".to_owned(), f64_value(self.nasycenie));
        m.insert("nasycenie_p95".to_owned(), f64_value(self.nasycenie_p95));
        m.insert(
            "skora".to_owned(),
            match &self.skora {
                Some(s) => s.to_value(),
                None => Value::Null,
            },
        );
        m.insert("noc".to_owned(), Value::Bool(self.noc));
        m.insert("klatek".to_owned(), Value::from(self.klatek as i64));
        Value::Object(m)
    }
}

struct Info {
    duration: f64,
    w: i64,
    h: i64,
    sdr: String,
}

fn info(stan: &Stan, src: &Path) -> Result<Info, String> {
    let v = super::probe_cache(stan, src).map_err(|_| "nie można odczytać pliku".to_owned())?;
    let duration = v.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    let w = super::int_z_value(v.get("w"));
    let h = super::int_z_value(v.get("h"));
    let sdr = match v.get("sdr") {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    Ok(Info {
        duration,
        w,
        h,
        sdr,
    })
}

fn brak_ffmpeg() -> String {
    "Brak ffmpeg w PATH (instalacja Jarva ma FFmpeg z manifestu, obraz Hermesa w /usr/bin).".to_owned()
}

fn ostatnie_znaki(s: &str, limit: usize) -> String {
    let znaki: Vec<char> = s.chars().collect();
    if znaki.len() <= limit {
        s.to_owned()
    } else {
        znaki[znaki.len() - limit..].iter().collect()
    }
}

/// `wl.even`: `max(2, int(round(n / 2)) * 2)`.
fn wl_even(n: f64) -> i64 {
    let r = round_int(n / 2.0).unwrap_or(0);
    (r * 2).max(2)
}

fn rozmiar(w: i64, h: i64, bok: i64) -> (usize, usize) {
    let k = bok as f64 / w.max(h) as f64;
    (
        wl_even(w as f64 * k) as usize,
        wl_even(h as f64 * k) as usize,
    )
}

fn chwile(info: &Info, od: Option<f64>, do_: Option<f64>, n: usize) -> Vec<f64> {
    let dur = info.duration;
    let a = max_f64(0.0, od.unwrap_or(0.0));
    let b = match do_ {
        Some(x) if x != 0.0 => min_f64(dur, x),
        _ => dur,
    };
    if b - a < 0.05 {
        return vec![a];
    }
    (0..n)
        .map(|i| round_f64(a + (b - a) * (i as f64 + 0.5) / n as f64, 3))
        .collect()
}

fn klatka_rgb(
    ffmpeg: &OsStr,
    plugin_dir: &Path,
    src: &Path,
    info: &Info,
    t: f64,
    wymiary: (usize, usize),
    grade: Option<&Map<String, Value>>,
) -> Result<Vec<f32>, String> {
    let (w, h) = wymiary;
    let mut czesci = vec![format!("scale={w}:{h}:flags=area")];
    if let Some(g) = grade {
        let lanc = tor::kolor_lancuch(
            &Value::Object(g.clone()),
            &info.sdr,
            w.min(h) as i64,
            "k",
            plugin_dir,
        )
        .map_err(|_| "zły grade koloru".to_owned())?;
        if !lanc.is_empty() {
            czesci.push(lanc);
        }
    }
    czesci.push("format=rgb48le".to_owned());
    let vf = czesci.join(",");
    let watki = std::env::var("JARVO_KOLOR_WATKI").unwrap_or_else(|_| "2".to_owned());
    let args: Vec<OsString> = vec![
        ffmpeg.to_owned(),
        "-nostdin".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-threads".into(),
        watki.clone().into(),
        "-filter_threads".into(),
        watki.clone().into(),
        "-filter_complex_threads".into(),
        watki.into(),
        "-ss".into(),
        format!("{t:.3}").into(),
        "-i".into(),
        py::str_sciezki(src).into(),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        vf.into(),
        "-f".into(),
        "rawvideo".into(),
        "-".into(),
    ];
    let wynik = proces::uruchom_sync(args, 120.0).map_err(|_| "ffmpeg: błąd".to_owned())?;
    let potrzebne = w * h * 6;
    if wynik.kod != 0 || wynik.out.len() < potrzebne {
        let err = proces::stderr_tekst(&wynik.err);
        let ogon = ostatnie_znaki(&err, 300);
        return Err(format!(
            "{} @ {t:.2} s: ffmpeg nie dał klatki ({ogon})",
            py::nazwa_pliku(src)
        ));
    }
    let mut px = Vec::with_capacity(w * h * 3);
    for chunk in wynik.out[..potrzebne].chunks_exact(6) {
        let r = u16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 65535.0f32;
        let g = u16::from_le_bytes([chunk[2], chunk[3]]) as f32 / 65535.0f32;
        let b = u16::from_le_bytes([chunk[4], chunk[5]]) as f32 / 65535.0f32;
        px.push(r);
        px.push(g);
        px.push(b);
    }
    Ok(px)
}

fn klatki_info(
    stan: &Stan,
    src: &Path,
    info: &Info,
    ts: &[f64],
    bok: i64,
    grade: Option<&Map<String, Value>>,
) -> Result<Vec<Klatka>, String> {
    if info.w <= 0 || info.h <= 0 {
        return Err("brak obrazu".to_owned());
    }
    let (w, h) = rozmiar(info.w, info.h, bok);
    let ffmpeg = proces::tools().ffmpeg.ok_or_else(brak_ffmpeg)?;
    let mut out = Vec::with_capacity(ts.len());
    for t in ts {
        let px = klatka_rgb(
            ffmpeg.as_os_str(),
            &stan.plugin_dir,
            src,
            info,
            *t,
            (w, h),
            grade,
        )?;
        out.push(Klatka { w, h, px });
    }
    Ok(out)
}

fn klip_src(klip: &Value) -> Result<PathBuf, String> {
    let s = klip
        .get("src")
        .and_then(Value::as_str)
        .ok_or_else(|| "brak src klipu".to_owned())?;
    Ok(system::pathlib(OsStr::new(s)))
}

type Zmierzone = (Vec<Klatka>, Option<Twarze>, Option<String>);

fn zmierz(stan: &Stan, klip: &Value, z_twarzami: bool) -> Result<Zmierzone, String> {
    let src = klip_src(klip)?;
    let info = info(stan, &src)?;
    let od = klip.get("od").and_then(Value::as_f64);
    let do_ = klip.get("do").and_then(Value::as_f64);
    let ts = chwile(&info, od, do_, KLATEK);
    let fr = klatki_info(stan, &src, &info, &ts, BOK, None)?;
    let (tw, uw) = if z_twarzami {
        twarze_z_uwaga(&fr)
    } else {
        (None, None)
    };
    Ok((fr, tw, uw))
}

/// Twarze z `twarze.py`: natywny detektor YuNet (ONNX) jest osobnym modułem (zlecony w zespol). Do czasu jego
/// dołączenia pomiar działa bez skóry, z uwagą — tak jak `kolor.py` bez onnxruntime albo modelu.
fn twarze_z_uwaga(_frames: &[Klatka]) -> (Option<Twarze>, Option<String>) {
    (
        None,
        Some("bez wykrywania twarzy (brak natywnego detektora twarzy w Ruście)".to_owned()),
    )
}

fn y_of(r: f32, g: f32, b: f32) -> f32 {
    r * 0.2126f32 + g * 0.7152f32 + b * 0.0722f32
}

fn lab_ab(r: f32, g: f32, b: f32) -> (f32, f32) {
    fn lin(v: f32) -> f32 {
        if v <= 0.04045f32 {
            v / 12.92f32
        } else {
            ((v + 0.055f32) / 1.055f32).powf(2.4f32)
        }
    }
    fn f(v: f32) -> f32 {
        if v > 0.008856f32 {
            v.cbrt()
        } else {
            7.787f32 * v + (16.0f32 / 116.0f32)
        }
    }
    let lr = lin(r);
    let lg = lin(g);
    let lb = lin(b);
    let x = (lr * 0.4124f32 + lg * 0.3576f32 + lb * 0.1805f32) / 0.95047f32;
    let y = lr * 0.2126f32 + lg * 0.7152f32 + lb * 0.0722f32;
    let z = (lr * 0.0193f32 + lg * 0.1192f32 + lb * 0.9505f32) / 1.08883f32;
    let fx = f(x);
    let fy = f(y);
    let fz = f(z);
    (500.0f32 * (fx - fy), 200.0f32 * (fy - fz))
}

fn sorted_f32(values: &[f32]) -> Vec<f32> {
    let mut v = values.to_vec();
    v.sort_unstable_by(|a, b| a.total_cmp(b));
    v
}

/// `np.percentile(..., method="linear")` na float32: różnica końców w float32, interpolacja w float64.
fn percentile_sorted(v: &[f32], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let n = v.len();
    if n == 1 {
        return v[0] as f64;
    }
    let idx = (q / 100.0) * (n - 1) as f64;
    let lo = (idx.floor() as usize).min(n - 1);
    let hi = (lo + 1).min(n - 1);
    let frac = idx - lo as f64;
    let a = v[lo];
    let diff = v[hi] - a;
    a as f64 + diff as f64 * frac
}

fn median_sorted(v: &[f32]) -> f32 {
    if v.is_empty() {
        return f32::NAN;
    }
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0f32
    }
}

const PW_BLOCKSIZE: usize = 128;

/// Suma parami jak `pairwise_sum` NumPy dla float32 (bloki 128, 8 akumulatorów, podział na pół).
fn pairwise_sum_f32(a: &[f32]) -> f32 {
    let n = a.len();
    if n < 8 {
        let mut res = 0.0f32;
        for &x in a {
            res += x;
        }
        return res;
    }
    if n <= PW_BLOCKSIZE {
        let mut r = [0.0f32; 8];
        r.copy_from_slice(&a[..8]);
        let mut i = 8usize;
        while i + 8 <= n {
            for k in 0..8 {
                r[k] += a[i + k];
            }
            i += 8;
        }
        let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        while i < n {
            res += a[i];
            i += 1;
        }
        return res;
    }
    let mut n2 = n / 2;
    n2 -= n2 % 8;
    pairwise_sum_f32(&a[..n2]) + pairwise_sum_f32(&a[n2..])
}

fn mean_f32(values: &[f32]) -> f32 {
    if values.is_empty() {
        return f32::NAN;
    }
    pairwise_sum_f32(values) / values.len() as f32
}

fn neutralne_mask(ys: &[f32], chroma: &[f32]) -> Vec<bool> {
    let mut mask = vec![false; ys.len()];
    let mut count = 0usize;
    for (m, &y) in mask.iter_mut().zip(ys.iter()) {
        if y > 0.12f32 && y < 0.92f32 {
            *m = true;
            count += 1;
        }
    }
    if count < 100 {
        mask.fill(false);
        count = 0;
        for (m, &y) in mask.iter_mut().zip(ys.iter()) {
            if y > 0.02f32 && y < 0.98f32 {
                *m = true;
                count += 1;
            }
        }
    }
    if count == 0 {
        return mask;
    }
    let mut vals = Vec::with_capacity(count);
    for (&m, &c) in mask.iter().zip(chroma.iter()) {
        if m {
            vals.push(c);
        }
    }
    let prog = percentile_sorted(&sorted_f32(&vals), 30.0);
    for (m, &c) in mask.iter_mut().zip(chroma.iter()) {
        if *m && c as f64 > prog {
            *m = false;
        }
    }
    mask
}

fn py_slice(start: i64, stop: i64, len: usize) -> (usize, usize) {
    let l = len as i64;
    let mut s = start;
    let mut e = stop;
    if s < 0 {
        s += l;
    }
    if e < 0 {
        e += l;
    }
    let s = s.clamp(0, l) as usize;
    let e = e.clamp(0, l) as usize;
    if e < s { (s, s) } else { (s, e) }
}

fn piksele_skory(frame: &Klatka, twarze: &[[f64; 4]]) -> Option<Vec<f32>> {
    if twarze.is_empty() {
        return None;
    }
    let h = frame.h as i64;
    let w = frame.w as i64;
    let mut pixele: Vec<f32> = Vec::new();
    let mut mial = false;
    for f in twarze {
        let (x0, y0, x1, y1) = (f[0], f[1], f[2], f[3]);
        let bw = x1 - x0;
        let bh = y1 - y0;
        let a = ((x0 + 0.25 * bw) * w as f64) as i64;
        let b = ((x0 + 0.75 * bw) * w as f64) as i64;
        let c = ((y0 + 0.25 * bh) * h as f64) as i64;
        let d = ((y0 + 0.65 * bh) * h as f64) as i64;
        if b - a >= 3 && d - c >= 3 {
            mial = true;
            let (ys, ye) = py_slice(c.max(0), d.min(h), frame.h);
            let (xs, xe) = py_slice(a.max(0), b.min(w), frame.w);
            for row in ys..ye {
                for col in xs..xe {
                    let idx = (row * frame.w + col) * 3;
                    pixele.push(frame.px[idx]);
                    pixele.push(frame.px[idx + 1]);
                    pixele.push(frame.px[idx + 2]);
                }
            }
        }
    }
    if !mial {
        return None;
    }
    let mut ok: Vec<f32> = Vec::new();
    for px in pixele.chunks_exact(3) {
        let (r, g, b) = (px[0], px[1], px[2]);
        let mx = r.max(g).max(b);
        let mn = r.min(g).min(b);
        let c = mx - mn;
        let s = if mx > 0.0f32 {
            c / mx.max(1e-6f32)
        } else {
            0.0f32
        };
        let cc = c.max(1e-6f32);
        let hh = if mx == r {
            ((g - b) / cc).rem_euclid(6.0f32)
        } else if mx == g {
            (b - r) / cc + 2.0f32
        } else {
            (r - g) / cc + 4.0f32
        } * 60.0f32;
        let hh = if c > 1e-6f32 { hh } else { 0.0f32 };
        if (hh < 55.0f32 || hh > 340.0f32) && s > 0.08f32 && s < 0.8f32 && mx > 0.12f32 {
            ok.push(r);
            ok.push(g);
            ok.push(b);
        }
    }
    if ok.len() / 3 >= 30 { Some(ok) } else { None }
}

fn pomiar(frames: &[Klatka], twarze: Option<&Twarze>) -> Result<Pomiar, String> {
    let total: usize = frames.iter().map(|f| f.w * f.h).sum();
    if total == 0 {
        return Err("brak klatek".to_owned());
    }
    let mut ys = Vec::with_capacity(total);
    let mut la = Vec::with_capacity(total);
    let mut lb = Vec::with_capacity(total);
    let mut chroma = Vec::with_capacity(total);
    let mut przepal = 0usize;
    let mut czern = 0usize;
    for f in frames {
        for px in f.px.chunks_exact(3) {
            let (r, g, b) = (px[0], px[1], px[2]);
            let y = y_of(r, g, b);
            ys.push(y);
            let (a, bv) = lab_ab(r, g, b);
            la.push(a);
            lb.push(bv);
            chroma.push(a.hypot(bv));
            if r.max(g).max(b) >= 0.985f32 {
                przepal += 1;
            }
            if y <= 0.02f32 {
                czern += 1;
            }
        }
    }
    let ys_sorted = sorted_f32(&ys);
    let jasnosc = round_f64(median_sorted(&ys_sorted) as f64, 3);
    let p10 = round_f64(percentile_sorted(&ys_sorted, 10.0), 3);
    let p90 = round_f64(percentile_sorted(&ys_sorted, 90.0), 3);
    let kontrast = round_f64(p90 - p10, 3);
    let przepalenia = round_f64(przepal as f64 / total as f64 * 100.0, 2);
    let czernie = round_f64(czern as f64 / total as f64 * 100.0, 2);
    let neutral = neutralne_mask(&ys, &chroma);
    let mut wa = Vec::new();
    let mut wb = Vec::new();
    for ((&m, &av), &bv) in neutral.iter().zip(la.iter()).zip(lb.iter()) {
        if m {
            wa.push(av);
            wb.push(bv);
        }
    }
    let (a_raw, b_raw) = if wa.is_empty() {
        (0.0, 0.0)
    } else {
        (mean_f32(&wa) as f64, mean_f32(&wb) as f64)
    };
    let a_r = round_f64(a_raw, 2);
    let b_r = round_f64(b_raw, 2);
    let dominanta = round_f64(a_raw.hypot(b_raw), 2);
    let nasycenie = round_f64(mean_f32(&chroma) as f64, 1);
    let chroma_sorted = sorted_f32(&chroma);
    let nasycenie_p95 = round_f64(percentile_sorted(&chroma_sorted, 95.0), 1);

    let mut skora = None;
    if let Some(tw) = twarze {
        let mut sp: Vec<f32> = Vec::new();
        for (f, t) in frames.iter().zip(tw.iter()) {
            if let Some(pix) = piksele_skory(f, t) {
                sp.extend(pix);
            }
        }
        if !sp.is_empty() {
            let n = sp.len() / 3;
            let mut sy = Vec::with_capacity(n);
            let mut cb = Vec::with_capacity(n);
            let mut cr = Vec::with_capacity(n);
            let mut chroma_s = Vec::with_capacity(n);
            for px in sp.chunks_exact(3) {
                let (r, g, b) = (px[0], px[1], px[2]);
                let y = y_of(r, g, b);
                sy.push(y);
                cb.push((b - y) / 1.8556f32);
                cr.push((r - y) / 1.5748f32);
                let (a, bv) = lab_ab(r, g, b);
                chroma_s.push(a.hypot(bv));
            }
            let cb_med = median_sorted(&sorted_f32(&cb)) as f64;
            let cr_med = median_sorted(&sorted_f32(&cr)) as f64;
            let odcien = round_f64(cr_med.atan2(cb_med).to_degrees().rem_euclid(360.0), 1);
            let jasnosc_sk = round_f64(median_sorted(&sorted_f32(&sy)) as f64, 3);
            let nasycenie_sk = round_f64(median_sorted(&sorted_f32(&chroma_s)) as f64, 1);
            skora = Some(Skora {
                odcien,
                jasnosc: jasnosc_sk,
                nasycenie: nasycenie_sk,
            });
        }
    }
    let noc = jasnosc < P_NOC.0 && p90 < P_NOC.1;
    Ok(Pomiar {
        jasnosc,
        p10,
        p90,
        kontrast,
        przepalenia,
        czernie,
        a: a_r,
        b: b_r,
        dominanta,
        nasycenie,
        nasycenie_p95,
        skora,
        noc,
        klatek: frames.len(),
    })
}

fn zastosuj_tab(tab: &[[f32; 3]], frame: &Klatka) -> Klatka {
    let n = KOLOR_LUT_N;
    let n_i = n as i32;
    let skala = (n - 1) as f32;
    let mut out = Vec::with_capacity(frame.px.len());
    for px in frame.px.chunks_exact(3) {
        let mut c = [px[0], px[1], px[2]];
        for v in &mut c {
            if *v < 0.0 {
                *v = 0.0;
            } else if *v > 1.0 {
                *v = 1.0;
            }
        }
        let x = [c[0] * skala, c[1] * skala, c[2] * skala];
        let i = [
            (x[0] as i32).min(n_i - 2),
            (x[1] as i32).min(n_i - 2),
            (x[2] as i32).min(n_i - 2),
        ];
        let f = [
            x[0] - i[0] as f32,
            x[1] - i[1] as f32,
            x[2] - i[2] as f32,
        ];
        let mut order = [0usize, 1, 2];
        order.sort_by(|&a, &b| {
            f[b].partial_cmp(&f[a])
                .unwrap_or(Ordering::Equal)
        });
        let fs = [f[order[0]], f[order[1]], f[order[2]]];
        let mut e1 = [0i32; 3];
        e1[order[0]] = 1;
        let mut e2 = e1;
        e2[order[1]] = 1;
        let idx = |v: [i32; 3]| -> usize {
            (v[2] as usize) * n * n + (v[1] as usize) * n + (v[0] as usize)
        };
        let c0 = tab[idx(i)];
        let c1 = tab[idx([i[0] + e1[0], i[1] + e1[1], i[2] + e1[2]])];
        let c2 = tab[idx([i[0] + e2[0], i[1] + e2[1], i[2] + e2[2]])];
        let c3 = tab[idx([i[0] + 1, i[1] + 1, i[2] + 1])];
        let w0 = 1.0f32 - fs[0];
        let w1 = fs[0] - fs[1];
        let w2 = fs[1] - fs[2];
        let w3 = fs[2];
        for ch in 0..3 {
            let v = ((w0 * c0[ch] + w1 * c1[ch]) + w2 * c2[ch]) + w3 * c3[ch];
            out.push(v);
        }
    }
    Klatka {
        w: frame.w,
        h: frame.h,
        px: out,
    }
}

fn po_frames(
    frames: &[Klatka],
    grade: &Value,
    plugin_dir: &Path,
) -> Result<Option<Vec<Klatka>>, String> {
    let lut = tor::kolor_lut(grade, KOLOR_LUT_N, plugin_dir)
        .map_err(|_| "zły grade koloru".to_owned())?;
    Ok(lut.map(|lut| {
        let tab: Vec<[f32; 3]> = lut
            .iter()
            .map(|&(r, g, b)| [r as f32, g as f32, b as f32])
            .collect();
        frames.iter().map(|f| zastosuj_tab(&tab, f)).collect()
    }))
}

fn pomiar_po(
    frames: &[Klatka],
    grade: &Value,
    twarze: Option<&Twarze>,
    plugin_dir: &Path,
) -> Result<Pomiar, String> {
    let zm = po_frames(frames, grade, plugin_dir)?;
    pomiar(zm.as_deref().unwrap_or(frames), twarze)
}

fn odleglosc(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo - v
    } else if v > hi {
        v - hi
    } else {
        0.0
    }
}

fn trojka_z_map(g: &Map<String, Value>, klucz: &str, domyslna: [f64; 3]) -> [f64; 3] {
    match g.get(klucz) {
        Some(Value::Array(a)) if a.len() == 3 => {
            let mut out = domyslna;
            for (o, x) in out.iter_mut().zip(a.iter()) {
                if let Some(v) = x.as_f64() {
                    *o = v;
                }
            }
            out
        }
        _ => domyslna,
    }
}

fn liczba_z_map(g: &Map<String, Value>, klucz: &str) -> f64 {
    g.get(klucz).and_then(Value::as_f64).unwrap_or(0.0)
}

fn kontrast(g: &Map<String, Value>, k: f64) -> Map<String, Value> {
    let sl = trojka_z_map(g, "swiatla", [1.0, 1.0, 1.0]);
    let of = trojka_z_map(g, "cienie", [0.0, 0.0, 0.0]);
    let sw: Vec<Value> = sl
        .iter()
        .map(|s| f64_value(round_f64(k * s, 4)))
        .collect();
    let ci: Vec<Value> = of
        .iter()
        .map(|o| f64_value(round_f64(k * o + SZAROSC_18 * (1.0 - k), 4)))
        .collect();
    let mut m = Map::new();
    m.insert("swiatla".to_owned(), Value::Array(sw));
    m.insert("cienie".to_owned(), Value::Array(ci));
    m
}

fn balans_zysk(
    frames: &[Klatka],
    grade: &Map<String, Value>,
    sila: f64,
    plugin_dir: &Path,
) -> Result<[f64; 3], String> {
    let zm = po_frames(frames, &Value::Object(grade.clone()), plugin_dir)?;
    let f = zm.as_deref().unwrap_or(frames);
    let total: usize = f.iter().map(|x| x.w * x.h).sum();
    let mut ys = Vec::with_capacity(total);
    let mut chroma = Vec::with_capacity(total);
    for frame in f {
        for px in frame.px.chunks_exact(3) {
            let (r, g, b) = (px[0], px[1], px[2]);
            ys.push(y_of(r, g, b));
            let (a, bv) = lab_ab(r, g, b);
            chroma.push(a.hypot(bv));
        }
    }
    let mask = neutralne_mask(&ys, &chroma);
    let mut ch0 = Vec::new();
    let mut ch1 = Vec::new();
    let mut ch2 = Vec::new();
    let mut idx = 0usize;
    for frame in f {
        for px in frame.px.chunks_exact(3) {
            if mask.get(idx).copied().unwrap_or(false) {
                ch0.push(px[0].powf(2.4f32));
                ch1.push(px[1].powf(2.4f32));
                ch2.push(px[2].powf(2.4f32));
            }
            idx += 1;
        }
    }
    if ch0.is_empty() {
        return Ok([1.0, 1.0, 1.0]);
    }
    let lin = [mean_f32(&ch0), mean_f32(&ch1), mean_f32(&ch2)];
    let lin1 = lin[1];
    let z = [
        lin1 / lin[0].max(1e-6f32),
        lin1 / lin[1].max(1e-6f32),
        lin1 / lin[2].max(1e-6f32),
    ];
    let denom = 0.2126f32 * z[0] + 0.7152f32 * z[1] + 0.0722f32 * z[2];
    let z = [z[0] / denom, z[1] / denom, z[2] / denom];
    let sila_f = sila as f32;
    let mut out = [0.0f64; 3];
    for i in 0..3 {
        let v = 1.0f32 + (z[i] - 1.0f32) * sila_f;
        let clamped = v
            .min(1.0f32 + ZYSK_MAX as f32)
            .max(1.0f32 - ZYSK_MAX as f32);
        out[i] = round_f64(clamped as f64, 4);
    }
    Ok(out)
}

#[derive(Clone, Copy)]
enum Liczba {
    OdlegloscSkora(f64, f64),
    OdlegloscJasnosc(f64, f64),
    Dominanta,
    Kontrast(f64, f64),
    Nasycenie(f64, f64),
    NasycenieP95,
}

impl Liczba {
    fn wartosc(self, m: &Pomiar) -> f64 {
        match self {
            Self::OdlegloscSkora(lo, hi) => {
                let v = m.skora.as_ref().map_or(0.0, |s| s.jasnosc);
                odleglosc(v, lo, hi)
            }
            Self::OdlegloscJasnosc(lo, hi) => odleglosc(m.jasnosc, lo, hi),
            Self::Dominanta => m.dominanta,
            Self::Kontrast(lo, hi) => odleglosc(m.kontrast, lo, hi),
            Self::Nasycenie(lo, hi) => odleglosc(m.nasycenie, lo, hi),
            Self::NasycenieP95 => m.nasycenie_p95,
        }
    }
}

#[derive(Clone, Copy)]
enum Lepiej {
    MaleRuchy,
    Balans,
    Gestosc,
    Kolc,
}

impl Lepiej {
    fn wartosc(self, przed: f64, po: f64) -> bool {
        match self {
            Self::MaleRuchy => po < przed - 0.005,
            Self::Balans => po < przed - 1.0,
            Self::Gestosc => po < przed - 0.3,
            Self::Kolc => po < przed - 1.0,
        }
    }
}

struct AutoStan<'a> {
    g: Map<String, Value>,
    m: Pomiar,
    kroki: Vec<Value>,
    frames: &'a [Klatka],
    twarze: Option<&'a Twarze>,
    plugin_dir: &'a Path,
}

impl AutoStan<'_> {
    fn probuj(
        &mut self,
        nazwa: &str,
        zmiana: Map<String, Value>,
        liczba: Liczba,
        lepiej: Lepiej,
    ) -> Result<(), String> {
        let mut polacz = self.g.clone();
        for (k, v) in &zmiana {
            polacz.insert(k.clone(), v.clone());
        }
        let nowy = tor::kolor_norm(&Value::Object(polacz)).unwrap_or_default();
        let mn = pomiar_po(
            self.frames,
            &Value::Object(nowy.clone()),
            self.twarze,
            self.plugin_dir,
        )?;
        let skora_ok = match (&self.m.skora, &mn.skora) {
            (Some(a), Some(b)) => {
                odleglosc(b.odcien, P_SKORA_ODCIEN.0, P_SKORA_ODCIEN.1)
                    <= odleglosc(a.odcien, P_SKORA_ODCIEN.0, P_SKORA_ODCIEN.1) + 1.0
            }
            _ => true,
        };
        let przed = liczba.wartosc(&self.m);
        let po = liczba.wartosc(&mn);
        let ok = lepiej.wartosc(przed, po)
            && skora_ok
            && mn.przepalenia <= self.m.przepalenia + 1.0
            && mn.czernie <= self.m.czernie + 1.0;
        let mut krok = Map::new();
        krok.insert("krok".to_owned(), Value::String(nazwa.to_owned()));
        krok.insert("zmiana".to_owned(), Value::Object(zmiana));
        krok.insert("przed".to_owned(), f64_value(przed));
        krok.insert("po".to_owned(), f64_value(po));
        krok.insert(
            "decyzja".to_owned(),
            Value::String(if ok { "zostaje" } else { "wraca" }.to_owned()),
        );
        self.kroki.push(Value::Object(krok));
        if ok {
            self.g = nowy;
            self.m = mn;
        }
        Ok(())
    }
}

struct WynikAuto {
    grade: Map<String, Value>,
    przed: Pomiar,
    po: Pomiar,
    kroki: Vec<Value>,
}

fn auto(
    frames: &[Klatka],
    twarze: Option<&Twarze>,
    baza: &Map<String, Value>,
    plugin_dir: &Path,
) -> Result<WynikAuto, String> {
    let g = tor::kolor_norm(&Value::Object(baza.clone())).unwrap_or_default();
    let m0 = pomiar_po(frames, &Value::Object(g.clone()), twarze, plugin_dir)?;
    let noc = m0.noc;
    let mut st = AutoStan {
        g,
        m: m0.clone(),
        kroki: Vec::new(),
        frames,
        twarze,
        plugin_dir,
    };

    let skora_obecna = st.m.skora.is_some();
    if skora_obecna {
        let (lo, hi) = P_TWARZ;
        let refv = st.m.skora.as_ref().map_or(0.0, |s| s.jasnosc);
        let cel = if refv < lo { lo + 0.04 } else { hi - 0.04 };
        if odleglosc(refv, lo, hi) > 0.0 && refv > 0.01 {
            let mut ev = max_f64(-EV_MAX, min_f64(EV_MAX, 2.4 * (cel / refv).log2()));
            if ev > 0.0 && st.m.p90 > 0.0 {
                ev = min_f64(ev, max_f64(0.0, 2.4 * (0.95 / st.m.p90).log2()) + 0.3);
            }
            if ev.abs() >= 0.05 {
                let stary = liczba_z_map(&st.g, "ekspozycja");
                let zm = round_f64(stary + ev, 2);
                let mut zmiana = Map::new();
                zmiana.insert("ekspozycja".to_owned(), f64_value(zm));
                st.probuj(
                    "ekspozycja",
                    zmiana,
                    Liczba::OdlegloscSkora(lo, hi),
                    Lepiej::MaleRuchy,
                )?;
            }
        }
    } else {
        let (lo, hi) = if noc { P_NOC_JASNOSC } else { P_JASNOSC };
        let refv = st.m.jasnosc;
        let cel = if refv < lo { lo + 0.02 } else { hi - 0.02 };
        if odleglosc(refv, lo, hi) > 0.0 && refv > 0.01 {
            let mut ev = max_f64(-EV_MAX, min_f64(EV_MAX, 2.4 * (cel / refv).log2()));
            if ev > 0.0 && st.m.p90 > 0.0 {
                ev = min_f64(ev, max_f64(0.0, 2.4 * (0.95 / st.m.p90).log2()) + 0.3);
            }
            if ev.abs() >= 0.05 {
                let stary = liczba_z_map(&st.g, "ekspozycja");
                let zm = round_f64(stary + ev, 2);
                let mut zmiana = Map::new();
                zmiana.insert("ekspozycja".to_owned(), f64_value(zm));
                st.probuj(
                    "ekspozycja",
                    zmiana,
                    Liczba::OdlegloscJasnosc(lo, hi),
                    Lepiej::MaleRuchy,
                )?;
            }
        }
    }

    if let Some(sk) = st.m.skora.as_ref().map(|s| s.jasnosc)
        && sk > 0.02
        && sk < P_TWARZ.0
    {
        let (lo, hi) = P_TWARZ;
        let p = max_f64(SRODEK_MIN, (lo + 0.02).ln() / sk.ln());
        let stary = trojka_z_map(&st.g, "srodek", [1.0, 1.0, 1.0]);
        let nowe: Vec<Value> = stary
            .iter()
            .map(|s| f64_value(round_f64(s * p, 4)))
            .collect();
        let mut zmiana = Map::new();
        zmiana.insert("srodek".to_owned(), Value::Array(nowe));
        st.probuj(
            "srodek",
            zmiana,
            Liczba::OdlegloscSkora(lo, hi),
            Lepiej::MaleRuchy,
        )?;
    }

    if st.m.dominanta > P_DOMINANTA && !noc {
        let cieplo = st.m.b > 4.0 && st.m.b > 2.0 * st.m.a.abs();
        let sila = if cieplo { 0.3 } else { 0.7 };
        let z = balans_zysk(frames, &st.g, sila, plugin_dir)?;
        let stary = trojka_z_map(&st.g, "balans", [1.0, 1.0, 1.0]);
        let nowe: Vec<Value> = stary
            .iter()
            .zip(z.iter())
            .map(|(a, b)| f64_value(round_f64(*a * *b, 4)))
            .collect();
        let mut zmiana = Map::new();
        zmiana.insert("balans".to_owned(), Value::Array(nowe));
        st.probuj("balans", zmiana, Liczba::Dominanta, Lepiej::Balans)?;
    }

    if !noc && st.m.kontrast < P_KONTRAST.0 {
        let k = min_f64(1.0 + KONTRAST_MAX, 0.55 / max_f64(st.m.kontrast, 0.1));
        let zmiana = kontrast(&st.g, k);
        st.probuj(
            "kontrast",
            zmiana,
            Liczba::Kontrast(P_KONTRAST.0, P_KONTRAST.1),
            Lepiej::MaleRuchy,
        )?;
    }

    if st.m.nasycenie < P_NASYCENIE.0 && !noc {
        let mut zmiana = Map::new();
        zmiana.insert("gestosc".to_owned(), Value::from(10i64));
        st.probuj(
            "gestosc",
            zmiana,
            Liczba::Nasycenie(P_NASYCENIE.0, P_NASYCENIE.1),
            Lepiej::Gestosc,
        )?;
    } else if st.m.nasycenie_p95 > P_KOLEC {
        let mut zmiana = Map::new();
        zmiana.insert("gestosc".to_owned(), Value::from(-10i64));
        st.probuj(
            "gestosc",
            zmiana,
            Liczba::NasycenieP95,
            Lepiej::Kolc,
        )?;
    }

    Ok(WynikAuto {
        grade: st.g,
        przed: m0,
        po: st.m,
        kroki: st.kroki,
    })
}

struct DopasujStan<'a> {
    g: Map<String, Value>,
    m: Pomiar,
    kroki: Vec<Value>,
    frames: &'a [Klatka],
    twarze: Option<&'a Twarze>,
    plugin_dir: &'a Path,
}

impl DopasujStan<'_> {
    fn probuj(
        &mut self,
        nazwa: &str,
        zmiana: Map<String, Value>,
        liczba: &dyn Fn(&Pomiar) -> f64,
    ) -> Result<(), String> {
        let mut polacz = self.g.clone();
        for (k, v) in &zmiana {
            polacz.insert(k.clone(), v.clone());
        }
        let nowy = tor::kolor_norm(&Value::Object(polacz)).unwrap_or_default();
        let mn = pomiar_po(
            self.frames,
            &Value::Object(nowy.clone()),
            self.twarze,
            self.plugin_dir,
        )?;
        let przed = liczba(&self.m);
        let po = liczba(&mn);
        let ok = po < przed - 1e-3 && mn.przepalenia <= self.m.przepalenia + 1.0;
        let mut krok = Map::new();
        krok.insert("krok".to_owned(), Value::String(nazwa.to_owned()));
        krok.insert("zmiana".to_owned(), Value::Object(zmiana));
        krok.insert("przed".to_owned(), f64_value(round_f64(przed, 3)));
        krok.insert("po".to_owned(), f64_value(round_f64(po, 3)));
        krok.insert(
            "decyzja".to_owned(),
            Value::String(if ok { "zostaje" } else { "wraca" }.to_owned()),
        );
        self.kroki.push(Value::Object(krok));
        if ok {
            self.g = nowy;
            self.m = mn;
        }
        Ok(())
    }
}

struct WynikDopasuj {
    grade: Map<String, Value>,
    wzor: Pomiar,
    przed: Pomiar,
    po: Pomiar,
    kroki: Vec<Value>,
}

impl WynikDopasuj {
    fn to_map(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("grade".to_owned(), Value::Object(self.grade.clone()));
        m.insert("wzor".to_owned(), self.wzor.to_value());
        m.insert("przed".to_owned(), self.przed.to_value());
        m.insert("po".to_owned(), self.po.to_value());
        m.insert("kroki".to_owned(), Value::Array(self.kroki.clone()));
        m
    }
}

fn dopasuj(
    wzor: &Pomiar,
    frames: &[Klatka],
    twarze: Option<&Twarze>,
    baza: &Map<String, Value>,
    sila: f64,
    plugin_dir: &Path,
) -> Result<WynikDopasuj, String> {
    let g = tor::kolor_norm(&Value::Object(baza.clone())).unwrap_or_default();
    let m0 = pomiar_po(frames, &Value::Object(g.clone()), twarze, plugin_dir)?;
    let mut st = DopasujStan {
        g,
        m: m0.clone(),
        kroki: Vec::new(),
        frames,
        twarze,
        plugin_dir,
    };
    let sk = wzor.skora.is_some() && st.m.skora.is_some();
    let ref_val = |x: &Pomiar| -> f64 {
        if sk {
            x.skora.as_ref().map_or(x.jasnosc, |s| s.jasnosc)
        } else {
            x.jasnosc
        }
    };
    if ref_val(&st.m) > 0.01 && ref_val(wzor) > 0.01 {
        let ev = max_f64(
            -EV_MAX,
            min_f64(
                EV_MAX,
                sila * 2.4 * (ref_val(wzor) / ref_val(&st.m)).log2(),
            ),
        );
        if ev.abs() >= 0.05 {
            let stary = liczba_z_map(&st.g, "ekspozycja");
            let zm = round_f64(stary + ev, 2);
            let mut zmiana = Map::new();
            zmiana.insert("ekspozycja".to_owned(), f64_value(zm));
            let rw = ref_val(wzor);
            st.probuj("ekspozycja", zmiana, &|x| (ref_val(x) - rw).abs())?;
        }
    }
    let da = wzor.a - st.m.a;
    let db = wzor.b - st.m.b;
    if da.hypot(db) > 1.5 {
        let z = [
            min_f64(
                1.0 + ZYSK_MAX,
                max_f64(1.0 - ZYSK_MAX, 1.0 + sila * (0.006 * db + 0.003 * da)),
            ),
            min_f64(
                1.0 + ZYSK_MAX,
                max_f64(1.0 - ZYSK_MAX, 1.0 - sila * 0.006 * da),
            ),
            min_f64(
                1.0 + ZYSK_MAX,
                max_f64(1.0 - ZYSK_MAX, 1.0 - sila * (0.009 * db)),
            ),
        ];
        let stary = trojka_z_map(&st.g, "balans", [1.0, 1.0, 1.0]);
        let nowe: Vec<Value> = stary
            .iter()
            .zip(z.iter())
            .map(|(a, b)| f64_value(round_f64(*a * *b, 4)))
            .collect();
        let mut zmiana = Map::new();
        zmiana.insert("balans".to_owned(), Value::Array(nowe));
        let wa = wzor.a;
        let wb = wzor.b;
        st.probuj("balans", zmiana, &|x| (wa - x.a).hypot(wb - x.b))?;
    }
    if st.m.kontrast > 0.05 && (wzor.kontrast - st.m.kontrast).abs() > 0.03 {
        let k = max_f64(
            1.0 - KONTRAST_MAX,
            min_f64(
                1.0 + KONTRAST_MAX,
                (wzor.kontrast / st.m.kontrast).powf(sila),
            ),
        );
        let zmiana = kontrast(&st.g, k);
        let wk = wzor.kontrast;
        st.probuj("kontrast", zmiana, &|x| (wk - x.kontrast).abs())?;
    }
    if st.m.nasycenie > 1.0 && (wzor.nasycenie - st.m.nasycenie).abs() > 1.5 {
        let d = round_int(sila * (wzor.nasycenie / st.m.nasycenie - 1.0) * 100.0)
            .unwrap_or(0)
            .clamp(-20, 20);
        if d != 0 {
            let stary_g = liczba_z_map(&st.g, "gestosc");
            let nowa = (stary_g + d as f64) as i64;
            let mut zmiana = Map::new();
            zmiana.insert("gestosc".to_owned(), Value::from(nowa));
            let wn = wzor.nasycenie;
            st.probuj("gestosc", zmiana, &|x| (wn - x.nasycenie).abs())?;
        }
    }
    Ok(WynikDopasuj {
        grade: st.g,
        wzor: wzor.clone(),
        przed: m0,
        po: st.m,
        kroki: st.kroki,
    })
}

struct WzorStat {
    q: [f64; 7],
    cienie: [f64; 2],
    swiatla: [f64; 2],
    chroma: f64,
}

fn wzor_stat(frames: &[Klatka]) -> Result<WzorStat, String> {
    let total: usize = frames.iter().map(|f| f.w * f.h).sum();
    if total == 0 {
        return Err("brak klatek".to_owned());
    }
    let mut ys = Vec::with_capacity(total);
    let mut la = Vec::with_capacity(total);
    let mut lb = Vec::with_capacity(total);
    let mut chroma = Vec::with_capacity(total);
    for frame in frames {
        for px in frame.px.chunks_exact(3) {
            let (r, g, b) = (px[0], px[1], px[2]);
            ys.push(y_of(r, g, b));
            let (a, bv) = lab_ab(r, g, b);
            la.push(a);
            lb.push(bv);
            chroma.push(a.hypot(bv));
        }
    }
    let ys_sorted = sorted_f32(&ys);
    let qs = [1.0, 10.0, 25.0, 50.0, 75.0, 90.0, 99.0];
    let mut q = [0.0f64; 7];
    for (i, kv) in qs.iter().enumerate() {
        q[i] = percentile_sorted(&ys_sorted, *kv);
    }
    let band = |lo: f32, hi: f32| -> [f64; 2] {
        let mut mask = vec![false; total];
        let mut count = 0usize;
        for (m, &y) in mask.iter_mut().zip(ys.iter()) {
            if y >= lo && y < hi {
                *m = true;
                count += 1;
            }
        }
        if count > 50 {
            let mut vals = Vec::with_capacity(count);
            for (&m, &c) in mask.iter().zip(chroma.iter()) {
                if m {
                    vals.push(c);
                }
            }
            let prog = percentile_sorted(&sorted_f32(&vals), 30.0);
            for (m, &c) in mask.iter_mut().zip(chroma.iter()) {
                if *m && c as f64 > prog {
                    *m = false;
                }
            }
        }
        let mut wa = Vec::new();
        let mut wb = Vec::new();
        for ((&m, &av), &bv) in mask.iter().zip(la.iter()).zip(lb.iter()) {
            if m {
                wa.push(av);
                wb.push(bv);
            }
        }
        if wa.len() > 15 {
            [mean_f32(&wa) as f64, mean_f32(&wb) as f64]
        } else {
            [0.0, 0.0]
        }
    };
    let cienie = band(0.0f32, 0.3f32);
    let swiatla = band(0.7f32, 1.01f32);
    Ok(WzorStat {
        q,
        cienie,
        swiatla,
        chroma: mean_f32(&chroma) as f64,
    })
}

fn lab_na_rgb(l: f64, a: f64, b: f64) -> [f64; 3] {
    let fy = (l + 16.0) / 116.0;
    let fx = fy + a / 500.0;
    let fz = fy - b / 200.0;
    let xyz = [
        {
            let t = fx;
            let t3 = t * t * t;
            (if t3 > 0.008856 {
                t3
            } else {
                (t - 16.0 / 116.0) / 7.787
            }) * 0.95047
        },
        {
            let t = fy;
            let t3 = t * t * t;
            if t3 > 0.008856 {
                t3
            } else {
                (t - 16.0 / 116.0) / 7.787
            }
        },
        {
            let t = fz;
            let t3 = t * t * t;
            (if t3 > 0.008856 {
                t3
            } else {
                (t - 16.0 / 116.0) / 7.787
            }) * 1.08883
        },
    ];
    let m = [
        [3.2406, -1.5372, -0.4986],
        [-0.9689, 1.8758, 0.0415],
        [0.0557, -0.2040, 1.0570],
    ];
    let lin = [
        m[0][0] * xyz[0] + m[0][1] * xyz[1] + m[0][2] * xyz[2],
        m[1][0] * xyz[0] + m[1][1] * xyz[1] + m[1][2] * xyz[2],
        m[2][0] * xyz[0] + m[2][1] * xyz[1] + m[2][2] * xyz[2],
    ];
    let f = |v: f64| -> f64 {
        let w = if v > 0.0031308 {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        } else {
            12.92 * v
        };
        max_f64(0.0, w)
    };
    [f(lin[0]), f(lin[1]), f(lin[2])]
}

fn naucz_przepis(
    wzor: &[Klatka],
    zrodlo: Option<&[Klatka]>,
    plugin_dir: &Path,
) -> Result<Map<String, Value>, String> {
    let w = wzor_stat(wzor)?;
    let z = match zrodlo {
        Some(f) if !f.is_empty() => Some(wzor_stat(f)?),
        _ => None,
    };
    let mut g = Map::new();
    for (klucz, l) in [("cienie", 20.0), ("swiatla", 80.0)] {
        let wb = if klucz == "cienie" { w.cienie } else { w.swiatla };
        let zb = match &z {
            Some(z) => {
                if klucz == "cienie" {
                    z.cienie
                } else {
                    z.swiatla
                }
            }
            None => [0.0, 0.0],
        };
        let da = wb[0] - zb[0];
        let db = wb[1] - zb[1];
        let cel = lab_na_rgb(l, da, db);
        let zero = lab_na_rgb(l, 0.0, 0.0);
        let vals: Vec<Value> = if klucz == "cienie" {
            cel.iter()
                .zip(zero.iter())
                .map(|(c, n)| {
                    f64_value(round_f64(
                        max_f64(-0.03, min_f64(0.03, *c - *n)),
                        4,
                    ))
                })
                .collect()
        } else {
            cel.iter()
                .zip(zero.iter())
                .map(|(c, n)| {
                    f64_value(round_f64(
                        max_f64(0.92, min_f64(1.08, *c / max_f64(*n, 1e-3))),
                        4,
                    ))
                })
                .collect()
        };
        g.insert(klucz.to_owned(), Value::Array(vals));
    }
    let ratio = if let Some(z) = &z {
        let xs = &z.q;
        let ys = &w.q;
        let mut pts: Vec<Value> = Vec::new();
        let pierwszy = min_f64(0.08, max_f64(0.0, ys[0] - xs[0]));
        pts.push(Value::Array(vec![f64_value(0.0), f64_value(pierwszy)]));
        for (&x, &y) in xs[1..6].iter().zip(ys[1..6].iter()) {
            if x > 0.03 && x < 0.97 {
                let y2 = round_f64(x + max_f64(-0.15, min_f64(0.15, y - x)), 4);
                pts.push(Value::Array(vec![
                    f64_value(round_f64(x, 4)),
                    f64_value(y2),
                ]));
            }
        }
        let ostatni = round_f64(max_f64(0.85, min_f64(1.0, 1.0 - (xs[6] - ys[6]))), 4);
        pts.push(Value::Array(vec![f64_value(1.0), f64_value(ostatni)]));
        let mut kr = Map::new();
        kr.insert("master".to_owned(), Value::Array(pts));
        g.insert("krzywe".to_owned(), Value::Object(kr));
        w.chroma / max_f64(z.chroma, 1.0)
    } else {
        let czern = w.q[0];
        let biel = w.q[6];
        let pts = vec![
            Value::Array(vec![
                f64_value(0.0),
                f64_value(round_f64(min_f64(0.12, max_f64(0.0, czern)), 4)),
            ]),
            Value::Array(vec![f64_value(0.5), f64_value(0.5)]),
            Value::Array(vec![
                f64_value(1.0),
                f64_value(round_f64(max_f64(0.85, min_f64(1.0, biel)), 4)),
            ]),
        ];
        let mut kr = Map::new();
        kr.insert("master".to_owned(), Value::Array(pts));
        g.insert("krzywe".to_owned(), Value::Object(kr));
        w.chroma / 22.0
    };
    let gest = round_int((ratio - 1.0) * 60.0)
        .unwrap_or(0)
        .clamp(-30, 30);
    g.insert("gestosc".to_owned(), Value::from(gest));
    g.insert("skora".to_owned(), f64_value(0.6));
    Ok(tor::kolor_norm(&Value::Object(g)).unwrap_or_default())
}

fn wypiecz_looki(kat: &Path, plugin_dir: &Path) -> Result<(), String> {
    let rd = std::fs::read_dir(kat).map_err(|e| e.to_string())?;
    let mut pliki: Vec<PathBuf> = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("json") {
            pliki.push(p);
        }
    }
    pliki.sort();
    for p in pliki {
        let tekst = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
        let val = py::parsuj_json_tekst(&tekst).ok_or_else(|| "zły JSON looku".to_owned())?;
        let rec = val
            .as_object()
            .ok_or_else(|| "look to nie obiekt".to_owned())?;
        let mut g = Map::new();
        if let Some(grade) = rec.get("grade")
            && prawdziwa(grade)
        {
            let gm = grade
                .as_object()
                .ok_or_else(|| "grade to nie obiekt".to_owned())?;
            for (k, v) in gm {
                if k != "look" && k != "wykonczenie" {
                    g.insert(k.clone(), v.clone());
                }
            }
        }
        let lut = match tor::kolor_lut(&Value::Object(g), KOLOR_LUT_N, plugin_dir)
            .map_err(|_| "zły grade w looku".to_owned())?
        {
            Some(l) => l,
            None => {
                let mut out = Vec::with_capacity(KOLOR_LUT_N * KOLOR_LUT_N * KOLOR_LUT_N);
                for bi in 0..KOLOR_LUT_N {
                    let b = bi as f64 / (KOLOR_LUT_N - 1) as f64;
                    for gi in 0..KOLOR_LUT_N {
                        let gg = gi as f64 / (KOLOR_LUT_N - 1) as f64;
                        for ri in 0..KOLOR_LUT_N {
                            let r = ri as f64 / (KOLOR_LUT_N - 1) as f64;
                            out.push((r, gg, b));
                        }
                    }
                }
                out
            }
        };
        let cube = p.with_extension("cube");
        let tytul = py::stem_pythona(&p);
        let tekst_cube = tor::kolor_cube_tekst(&lut, KOLOR_LUT_N, &tytul);
        std::fs::write(&cube, tekst_cube.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn zaokragl_3(x: f64) -> f64 {
    format!("{x:.3}").parse::<f64>().map_or(x, |v| v)
}

fn klip_zaokraglony(klip: &Value) -> Value {
    let mut m = klip.as_object().cloned().unwrap_or_default();
    for k in ["od", "do"] {
        if let Some(x) = m.get(k).and_then(Value::as_f64) {
            m.insert(k.to_owned(), f64_value(zaokragl_3(x)));
        }
    }
    Value::Object(m)
}

pub(super) fn wykonaj_zadanie(stan: &Stan, zad: &Value) -> Result<Value, String> {
    let mut wynik = Map::new();
    wynik.insert("progi".to_owned(), progi_value());
    let rodzaj = zad.get("rodzaj").and_then(Value::as_str).unwrap_or("");
    if rodzaj == "pomiar" {
        let klip = zad.get("klip").ok_or_else(|| "brak klipu".to_owned())?;
        let (fr, tw, uw) = zmierz(stan, klip, true)?;
        let przed = pomiar(&fr, tw.as_ref())?;
        let grade = klip.get("grade").cloned().unwrap_or(Value::Null);
        let po = pomiar_po(&fr, &grade, tw.as_ref(), &stan.plugin_dir)?;
        wynik.insert("przed".to_owned(), przed.to_value());
        wynik.insert("po".to_owned(), po.to_value());
        wynik.insert(
            "skora_uwaga".to_owned(),
            match uw {
                Some(s) => Value::String(s),
                None => Value::Null,
            },
        );
        if let Some(sas) = zad.get("sasiad")
            && prawdziwa(sas)
        {
            let (fs, tws, _) = zmierz(stan, sas, true)?;
            let grade_s = sas.get("grade").cloned().unwrap_or(Value::Null);
            let ms = pomiar_po(&fs, &grade_s, tws.as_ref(), &stan.plugin_dir)?;
            wynik.insert("sasiad".to_owned(), ms.to_value());
        }
    } else {
        let wzor_klip = zad.get("wzor").ok_or_else(|| "brak wzorca".to_owned())?;
        let (fr, tw, _) = zmierz(stan, wzor_klip, true)?;
        let grade_w = wzor_klip.get("grade").cloned().unwrap_or(Value::Null);
        let wzor = pomiar_po(&fr, &grade_w, tw.as_ref(), &stan.plugin_dir)?;
        wynik.insert("wzor".to_owned(), wzor.to_value());
        let sila = zad.get("sila").and_then(Value::as_f64).unwrap_or(0.7);
        let mut ujecia = Vec::new();
        if let Some(Value::Array(lista)) = zad.get("ujecia") {
            for u in lista {
                let id = u
                    .get("id")
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new()));
                let (fu, tu, _) = zmierz(stan, u, true)?;
                let baza = match u.get("grade") {
                    Some(v) => tor::kolor_norm(v).unwrap_or_default(),
                    None => Map::new(),
                };
                let dop = dopasuj(&wzor, &fu, tu.as_ref(), &baza, sila, &stan.plugin_dir)?;
                let mut wpis = Map::new();
                wpis.insert("id".to_owned(), id);
                for (k, v) in dop.to_map() {
                    wpis.insert(k, v);
                }
                ujecia.push(Value::Object(wpis));
            }
        }
        wynik.insert("ujecia".to_owned(), Value::Array(ujecia));
    }
    Ok(Value::Object(wynik))
}

pub(super) fn auto_klip(
    stan: &Stan,
    klip: &Value,
    baza: &Map<String, Value>,
) -> Result<Value, String> {
    let klip = klip_zaokraglony(klip);
    let (fr, tw, uw) = zmierz(stan, &klip, true)?;
    let w = auto(&fr, tw.as_ref(), baza, &stan.plugin_dir)?;
    let color = match tor::kolor_norm(&Value::Object(w.grade)) {
        Some(m) => Value::Object(m),
        None => Value::Null,
    };
    let mut out = Map::new();
    out.insert("color".to_owned(), color);
    out.insert("przed".to_owned(), w.przed.to_value());
    out.insert("po".to_owned(), w.po.to_value());
    out.insert("kroki".to_owned(), Value::Array(w.kroki));
    out.insert(
        "skora_uwaga".to_owned(),
        match uw {
            Some(s) => Value::String(s),
            None => Value::Null,
        },
    );
    out.insert("droga".to_owned(), Value::String("kolor.py".to_owned()));
    Ok(Value::Object(out))
}

pub(super) fn naucz_klip(
    stan: &Stan,
    klip: &Value,
    kat: &Path,
    nazwa: &str,
) -> Result<(), String> {
    let src = klip_src(klip)?;
    let info = info(stan, &src)?;
    let od = klip
        .get("od")
        .and_then(Value::as_f64)
        .map(zaokragl_3);
    let do_ = klip
        .get("do")
        .and_then(Value::as_f64)
        .map(zaokragl_3);
    let ts = chwile(&info, od, do_, KLATEK);
    let fr = klatki_info(stan, &src, &info, &ts, BOK, None)?;
    let g = naucz_przepis(&fr, None, &stan.plugin_dir)?;
    let mut rec = Map::new();
    rec.insert(
        "do_czego".to_owned(),
        Value::String(format!("nauczony z {}", py::nazwa_pliku(&src))),
    );
    rec.insert("grade".to_owned(), Value::Object(g));
    let tekst = dumps(&Value::Object(rec), false, false, Some(1));
    let plik = kat.join(format!("{nazwa}.json"));
    std::fs::write(&plik, tekst.as_bytes()).map_err(|e| e.to_string())?;
    wypiecz_looki(kat, &stan.plugin_dir)?;
    Ok(())
}
