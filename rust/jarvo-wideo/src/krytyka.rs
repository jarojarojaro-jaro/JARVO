//! `krytyka.py`: krytyka reżyserska gotowego filmu (telefon, pasek, martwe, puls, tempo, pętla, cięcia,
//! determinizm, ocena). Port 1:1 bez Pythona, PyO3 i numpy: klatki i arkusze rysowane są natywnie na surowym RGB,
//! a napisy przez `ffmpeg drawtext` (te same kroje z `util::czcionka_plik`); JPEG przez ffmpeg.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::Blad;
use jarvo_rdzen::blad::Rodzaj;
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, Dane};
use crate::film::arkusz::szerokosc_tekstu;
use crate::projekt;
use crate::util;
use crate::wideo_lib as wl;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/krytyka.json")).expect("schemat krytyka.json"));
static RE_SRT_CZAS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d+:\d\d:\d\d[,.]\d+)\s*-->\s*(\d+:\d\d:\d\d[,.]\d+)").expect("wzorzec czasu SRT")
});
static RE_PTS_TIME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"pts_time:([\d.]+)").expect("wzorzec pts_time"));
static RE_KONIEC_ZDANIA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[.!?…]$").expect("wzorzec końca zdania"));

pub const OSIE: [&str; 7] = ["hook", "telefon", "ruch", "roznorodnosc", "kompozycja", "marka", "dzwiek"];
pub const RUBRYKA: [(&str, i64); 10] = [
    ("hook", 8),
    ("przesl", 8),
    ("dopasow", 8),
    ("rytm", 8),
    ("napis", 8),
    ("dzwiek", 5),
    ("jakosc", 5),
    ("marka", 5),
    ("kadr", 5),
    ("cta", 5),
];
pub const RUBRYKA_INNE: [(&str, i64); 14] = [
    ("obraz", 2),
    ("ujeci", 2),
    ("tempo", 3),
    ("audio", 5),
    ("glos", 5),
    ("muzyk", 5),
    ("ostrosc", 6),
    ("kolor", 6),
    ("artefakt", 6),
    ("brand", 7),
    ("logo", 7),
    ("format", 8),
    ("stref", 8),
    ("zakoncz", 9),
];

pub const SR: i64 = 48000;
pub const CISZA_DB: f64 = -35.0;
pub const TRZASK: f64 = 3.0;
pub const ZAPAS_SLOWA: f64 = 0.04;
pub const PRZESKOK: (f64, f64) = (2.0, 12.0);
pub const KLATKA_W: i64 = 160;

const ZDARZENIE: f64 = 1.5;
const PRZESTOJ: (f64, f64) = (1.2, 2.0);
const LUKA_OBRAZU: (f64, f64) = (4.0, 6.0);
const KONIEC: f64 = 2.0;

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

fn rodzic_py(p: &Path) -> PathBuf {
    match p.parent() {
        Some(par) if par != Path::new(".") => par.to_path_buf(),
        _ => PathBuf::new(),
    }
}

fn with_suffix(p: &Path, sufiks: &str) -> PathBuf {
    let nazwa = edytor::nazwa_sciezki(p);
    let obecny = edytor::sufiks_sciezki(p);
    let nowa = if obecny.is_empty() {
        format!("{nazwa}{sufiks}")
    } else {
        format!("{}{}", &nazwa[..nazwa.len() - obecny.len()], sufiks)
    };
    edytor::z_nazwa(p, &nowa)
}

fn ff_err(e: Blad) -> BladSkryptu {
    match e {
        Blad::Komunikat {
            rodzaj: Rodzaj::Runtime,
            tekst,
        } => traceback("FFError", tekst),
        inne => BladSkryptu::from(inne),
    }
}

fn blad_sys(e: std::io::Error, p: &Path) -> BladSkryptu {
    BladSkryptu::from(Blad::systemu(e, p))
}

fn sort_float(v: &mut [f64]) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
}

fn float_z_value(v: &Value) -> Result<f64, BladSkryptu> {
    edytor::float_z_dane(&edytor::dane_z_json(v)).map_err(BladSkryptu::from)
}

fn int_z_value_py(v: &Value) -> Result<i64, BladSkryptu> {
    edytor::int_z_dane(&edytor::dane_z_json(v)).map_err(BladSkryptu::from)
}

fn str_py(v: &Value) -> String {
    fjson::tekst_pythona(v)
}

// ---------------------------------------------------------------- wspólne: raster, JPEG, napisy

#[derive(Clone, Debug)]
pub(crate) struct RgbImage {
    pub(crate) w: usize,
    pub(crate) h: usize,
    pub(crate) data: Vec<u8>,
}

fn bicubic(x: f64) -> f64 {
    let x = x.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

#[derive(Debug)]
struct Wspolczynnik {
    xmin: usize,
    ki: Vec<i64>,
}

fn wspolczynniki(in_size: usize, out_size: usize) -> Vec<Wspolczynnik> {
    let scale = in_size as f64 / out_size as f64;
    let filterscale = scale.max(1.0);
    let support = 2.0 * filterscale;
    let ss = 1.0 / filterscale;
    let mut out = Vec::with_capacity(out_size);
    for xx in 0..out_size {
        let center = (xx as f64 + 0.5) * scale;
        let mut xmin = (center - support + 0.5) as i64;
        if xmin < 0 {
            xmin = 0;
        }
        if xmin > in_size as i64 {
            xmin = in_size as i64;
        }
        let mut xmax = (center + support + 0.5) as i64;
        if xmax > in_size as i64 {
            xmax = in_size as i64;
        }
        if xmax < xmin {
            xmax = xmin;
        }
        let xmin_u = xmin as usize;
        let xmax_u = xmax as usize;
        let mut ws: Vec<f64> = Vec::with_capacity(xmax_u.saturating_sub(xmin_u));
        let mut ww = 0.0f64;
        for x in xmin_u..xmax_u {
            let arg = (x as f64 - center + 0.5) * ss;
            let w = bicubic(arg);
            ws.push(w);
            ww += w;
        }
        let mut ki = Vec::with_capacity(ws.len());
        for w in ws {
            let wn = if ww != 0.0 { w / ww } else { w };
            ki.push((wn * 4194304.0).round() as i64);
        }
        out.push(Wspolczynnik { xmin: xmin_u, ki });
    }
    out
}

fn przeskaluj_kanaly(
    data: &[u8],
    w: usize,
    h: usize,
    channels: usize,
    out_w: usize,
    out_h: usize,
) -> Vec<u8> {
    if w == out_w && h == out_h {
        return data.to_vec();
    }
    let mut cur: Vec<u8>;
    let cur_w: usize;
    let cur_h = h;
    if w != out_w {
        let cs = wspolczynniki(w, out_w);
        let mut out = vec![0u8; out_w * h * channels];
        for y in 0..h {
            let row_start = y * w * channels;
            let row = &data[row_start..row_start + w * channels];
            for (xx, c) in cs.iter().enumerate() {
                for ch in 0..channels {
                    let mut s: i64 = 1 << 21;
                    for (idx, &k) in c.ki.iter().enumerate() {
                        s += row[(c.xmin + idx) * channels + ch] as i64 * k;
                    }
                    out[(y * out_w + xx) * channels + ch] = (s >> 22).clamp(0, 255) as u8;
                }
            }
        }
        cur = out;
        cur_w = out_w;
    } else {
        cur = data.to_vec();
        cur_w = w;
    }
    if cur_h != out_h {
        let cs = wspolczynniki(cur_h, out_h);
        let mut out = vec![0u8; cur_w * out_h * channels];
        for x in 0..cur_w {
            for (yy, c) in cs.iter().enumerate() {
                for ch in 0..channels {
                    let mut s: i64 = 1 << 21;
                    for (idx, &k) in c.ki.iter().enumerate() {
                        s += cur[((c.xmin + idx) * cur_w + x) * channels + ch] as i64 * k;
                    }
                    out[(yy * cur_w + x) * channels + ch] = (s >> 22).clamp(0, 255) as u8;
                }
            }
        }
        cur = out;
    }
    cur
}

fn przeskaluj_l(data: &[u8], w: usize, h: usize) -> Vec<u8> {
    przeskaluj_kanaly(data, w, h, 1, 64, 64)
}

fn na_szary(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::with_capacity(img.w * img.h);
    for i in 0..img.w * img.h {
        let r = img.data[3 * i] as u32;
        let g = img.data[3 * i + 1] as u32;
        let b = img.data[3 * i + 2] as u32;
        out.push(((r * 19595 + g * 38470 + b * 7471 + 0x8000) >> 16) as u8);
    }
    out
}

impl RgbImage {
    pub(crate) fn nowy(w: usize, h: usize, kolor: [u8; 3]) -> Self {
        let mut data = vec![0u8; w * h * 3];
        for px in data.as_chunks_mut::<3>().0 {
            px[0] = kolor[0];
            px[1] = kolor[1];
            px[2] = kolor[2];
        }
        RgbImage { w, h, data }
    }

    pub(crate) fn z_bajtow(data: Vec<u8>, w: usize, h: usize) -> Self {
        RgbImage { w, h, data }
    }

    fn ustaw(&mut self, x: i64, y: i64, kolor: [u8; 3]) {
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
            return;
        }
        let i = ((y as usize) * self.w + x as usize) * 3;
        if i + 3 <= self.data.len() {
            self.data[i] = kolor[0];
            self.data[i + 1] = kolor[1];
            self.data[i + 2] = kolor[2];
        }
    }

    /// `ImageDraw.rectangle` (wypełnienie, oba końce włącznie, współrzędne obcięte jak w Pillow).
    pub(crate) fn prostokat(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, kolor: [u8; 3]) {
        let xa = (x0 as i64).min(x1 as i64).max(0);
        let xb = (x0 as i64).max(x1 as i64).min(self.w as i64 - 1);
        let ya = (y0 as i64).min(y1 as i64).max(0);
        let yb = (y0 as i64).max(y1 as i64).min(self.h as i64 - 1);
        if xa > xb || ya > yb {
            return;
        }
        for y in ya..=yb {
            let row = (y as usize) * self.w * 3;
            for x in xa..=xb {
                let i = row + (x as usize) * 3;
                if i + 3 <= self.data.len() {
                    self.data[i] = kolor[0];
                    self.data[i + 1] = kolor[1];
                    self.data[i + 2] = kolor[2];
                }
            }
        }
    }

    pub(crate) fn prostokat_outline(
        &mut self,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        kolor: [u8; 3],
        width: i64,
    ) {
        if width <= 0 {
            return;
        }
        let xa = (x0 as i64).min(x1 as i64);
        let xb = (x0 as i64).max(x1 as i64);
        let ya = (y0 as i64).min(y1 as i64);
        let yb = (y0 as i64).max(y1 as i64);
        for y in ya..=yb {
            for x in xa..=xb {
                if x < xa + width || x > xb - width || y < ya + width || y > yb - width {
                    self.ustaw(x, y, kolor);
                }
            }
        }
    }

    pub(crate) fn linia(
        &mut self,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        kolor: [u8; 3],
        width: i64,
    ) {
        if width <= 0 {
            return;
        }
        let x0 = x0 as i64;
        let y0 = y0 as i64;
        let x1 = x1 as i64;
        let y1 = y1 as i64;
        if x0 == x1 {
            let (ya, yb) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
            for dx in 0..width {
                for y in ya..=yb {
                    self.ustaw(x0 + dx, y, kolor);
                }
            }
            return;
        }
        if y0 == y1 {
            let (xa, xb) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
            for dy in 0..width {
                for x in xa..=xb {
                    self.ustaw(x, y0 + dy, kolor);
                }
            }
            return;
        }
        let dx = (x1 - x0).abs();
        let dy = (y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx - dy;
        let mut x = x0;
        let mut y = y0;
        loop {
            for ox in 0..width {
                for oy in 0..width {
                    self.ustaw(x + ox, y + oy, kolor);
                }
            }
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 > -dy {
                err -= dy;
                x += sx;
            }
            if e2 < dx {
                err += dx;
                y += sy;
            }
        }
    }

    pub(crate) fn wklej(&mut self, img: &RgbImage, x: i64, y: i64) {
        for row in 0..img.h {
            let dy = y + row as i64;
            if dy < 0 || dy >= self.h as i64 {
                continue;
            }
            for col in 0..img.w {
                let dx = x + col as i64;
                if dx < 0 || dx >= self.w as i64 {
                    continue;
                }
                let si = (row * img.w + col) * 3;
                let di = ((dy as usize) * self.w + dx as usize) * 3;
                if si + 3 <= img.data.len() && di + 3 <= self.data.len() {
                    self.data[di..di + 3].copy_from_slice(&img.data[si..si + 3]);
                }
            }
        }
    }

    pub(crate) fn przeskaluj(&self, out_w: usize, out_h: usize) -> RgbImage {
        let data = przeskaluj_kanaly(&self.data, self.w, self.h, 3, out_w, out_h);
        RgbImage {
            w: out_w,
            h: out_h,
            data,
        }
    }

    pub(crate) fn szary(&self) -> RgbImage {
        let l = na_szary(self);
        let mut data = vec![0u8; l.len() * 3];
        for (i, &v) in l.iter().enumerate() {
            data[3 * i] = v;
            data[3 * i + 1] = v;
            data[3 * i + 2] = v;
        }
        RgbImage {
            w: self.w,
            h: self.h,
            data,
        }
    }

    pub(crate) fn blend(&self, other: &RgbImage, alpha: f32) -> RgbImage {
        let mut data = vec![0u8; self.data.len()];
        let a = 1.0f32 - alpha;
        for i in 0..self.data.len().min(other.data.len()) {
            data[i] = (self.data[i] as f32 * a + other.data[i] as f32 * alpha) as u8;
        }
        RgbImage {
            w: self.w,
            h: self.h,
            data,
        }
    }
}

pub(crate) struct KatalogTymczasowyGuard {
    pub(crate) sciezka: PathBuf,
}

impl KatalogTymczasowyGuard {
    pub(crate) fn nowy(prefix: &str) -> Result<Self, BladSkryptu> {
        let sciezka = wl::katalog_roboczy(prefix).map_err(BladSkryptu::from)?;
        Ok(Self { sciezka })
    }
}

impl Drop for KatalogTymczasowyGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.sciezka);
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TekstRys {
    pub x: f64,
    pub y: f64,
    pub tekst: String,
    pub rozmiar: i64,
    pub gruby: bool,
    pub kolor: [u8; 3],
    pub tlo: Option<([u8; 3], i64, i64)>,
}

fn filtry_tekstu(
    tmp: &KatalogTymczasowyGuard,
    licznik: &mut usize,
    teksty: &[TekstRys],
) -> Result<Vec<String>, BladSkryptu> {
    let mut out = Vec::new();
    for t in teksty {
        if t.tekst.is_empty() {
            continue;
        }
        let plik = tmp.sciezka.join(format!("t{}.txt", *licznik));
        *licznik += 1;
        fs::write(&plik, t.tekst.as_bytes()).map_err(|e| blad_sys(e, &plik))?;
        let mut opcje: Vec<String> = Vec::new();
        opcje.push(format!(
            "textfile={}",
            wl::sciezka_filtra(&plik).map_err(BladSkryptu::from)?
        ));
        opcje.push("expansion=none".to_owned());
        if let Some(font) = util::czcionka_plik(t.gruby) {
            opcje.push(format!(
                "fontfile={}",
                wl::sciezka_filtra(&font).map_err(BladSkryptu::from)?
            ));
        }
        opcje.push(format!("fontsize={}", t.rozmiar));
        opcje.push(format!(
            "fontcolor=0x{:02X}{:02X}{:02X}",
            t.kolor[0], t.kolor[1], t.kolor[2]
        ));
        opcje.push(format!("x={}", edytor::zaokraglij_do_int(t.x)));
        opcje.push(format!("y={}", edytor::zaokraglij_do_int(t.y)));
        if let Some((tlo, bx, by)) = t.tlo {
            opcje.push("box=1".to_owned());
            opcje.push(format!(
                "boxcolor=0x{:02X}{:02X}{:02X}",
                tlo[0], tlo[1], tlo[2]
            ));
            opcje.push(format!("boxborderw={bx}|{by}"));
        }
        out.push(format!("drawtext={}", opcje.join(":")));
    }
    Ok(out)
}

fn qv_jakosci(jakosc: i64) -> &'static str {
    if jakosc >= 88 { "5" } else { "6" }
}

pub(crate) fn zapisz_jpeg(
    canvas: &RgbImage,
    dest: &Path,
    teksty: &[TekstRys],
    jakosc: i64,
    tmp: &KatalogTymczasowyGuard,
    licznik: &mut usize,
) -> Result<(), BladSkryptu> {
    let raw = tmp.sciezka.join(format!("c{}.rgb", *licznik));
    *licznik += 1;
    fs::write(&raw, &canvas.data).map_err(|e| blad_sys(e, &raw))?;
    let filtry = filtry_tekstu(tmp, licznik, teksty)?;
    let mut args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-y".to_owned(),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "rgb24".to_owned(),
        "-s".to_owned(),
        format!("{}x{}", canvas.w, canvas.h),
        "-i".to_owned(),
        edytor::tekst_sciezki(&raw),
        "-frames:v".to_owned(),
        "1".to_owned(),
    ];
    if !filtry.is_empty() {
        args.push("-vf".to_owned());
        args.push(filtry.join(","));
    }
    args.push("-q:v".to_owned());
    args.push(qv_jakosci(jakosc).to_owned());
    args.push(edytor::tekst_sciezki(dest));
    wl::run(&args, None, true).map_err(ff_err)?;
    Ok(())
}

pub(crate) fn z_tekstem(
    canvas: &RgbImage,
    teksty: &[TekstRys],
    tmp: &KatalogTymczasowyGuard,
    licznik: &mut usize,
) -> Result<RgbImage, BladSkryptu> {
    if teksty.is_empty() {
        return Ok(canvas.clone());
    }
    let raw = tmp.sciezka.join(format!("c{}.rgb", *licznik));
    *licznik += 1;
    fs::write(&raw, &canvas.data).map_err(|e| blad_sys(e, &raw))?;
    let filtry = filtry_tekstu(tmp, licznik, teksty)?;
    let args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-v".to_owned(),
        "error".to_owned(),
        "-nostdin".to_owned(),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "rgb24".to_owned(),
        "-s".to_owned(),
        format!("{}x{}", canvas.w, canvas.h),
        "-i".to_owned(),
        edytor::tekst_sciezki(&raw),
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-vf".to_owned(),
        filtry.join(","),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "rgb24".to_owned(),
        "-".to_owned(),
    ];
    let out = Command::new(&args[0])
        .args(&args[1..])
        .output()
        .map_err(|e| blad_sys(e, Path::new(&args[0])))?;
    if !out.status.success() {
        return Err(traceback(
            "FFError",
            format!(
                "ffmpeg zakończył się błędem ({}):\n{}",
                out.status.code().unwrap_or(1),
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        ));
    }
    let oczek = canvas.w * canvas.h * 3;
    if out.stdout.len() != oczek {
        return Err(traceback(
            "ValueError",
            format!("obraz ma {} bajtów zamiast {oczek}", out.stdout.len()),
        ));
    }
    Ok(RgbImage {
        w: canvas.w,
        h: canvas.h,
        data: out.stdout,
    })
}

// ---------------------------------------------------------------- rubryka i ocena

fn tlumacz_os(t: &str) -> String {
    t.chars()
        .map(|c| match c {
            'ą' => 'a',
            'ć' => 'c',
            'ę' => 'e',
            'ł' => 'l',
            'ń' => 'n',
            'ó' => 'o',
            'ś' => 's',
            'ź' => 'z',
            'ż' => 'z',
            _ => c,
        })
        .collect()
}

fn os_rubryki(os_: &Value) -> Option<usize> {
    let liczba = match os_ {
        Value::Number(n) => n.as_f64().map(|f| f as i64),
        Value::Bool(b) => Some(i64::from(*b)),
        Value::String(s) => {
            let t = system::py_strip(s);
            if !t.is_empty() && t.chars().all(|c| c.is_numeric()) {
                t.parse::<i64>().ok()
            } else {
                None
            }
        }
        _ => None,
    };
    if let Some(n) = liczba {
        return if (1..=10).contains(&n) {
            Some((n - 1) as usize)
        } else {
            None
        };
    }
    let t = str_py(os_).to_lowercase();
    let t = tlumacz_os(&t);
    for (i, (klucz, _)) in RUBRYKA.iter().enumerate() {
        if t.contains(*klucz) {
            return Some(i);
        }
    }
    for (klucz, i) in RUBRYKA_INNE {
        if t.contains(klucz) {
            return Some(i as usize);
        }
    }
    None
}

fn wynik_rubryki(k: &Map<String, Value>) -> Result<Map<String, Value>, BladSkryptu> {
    let roznice: Vec<Value> = match k.get("roznice") {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::Object(m)) => m.keys().map(|k| Value::String(k.clone())).collect(),
        Some(Value::String(s)) => s.chars().map(|c| Value::String(c.to_string())).collect(),
        Some(v) if fjson::prawdziwa(v) => {
            return Err(traceback(
                "TypeError",
                format!("'{}' object is not iterable", fjson::typ_pythona(v)),
            ));
        }
        _ => Vec::new(),
    };
    let mut wynik: i64 = 100;
    let mut nieznane: Vec<String> = Vec::new();
    let mut blok: i64 = 0;
    for r in &roznice {
        let rmap: Map<String, Value> = match r {
            Value::Object(m) => m.clone(),
            inne => {
                let mut m = Map::new();
                m.insert("os".to_owned(), inne.clone());
                m
            }
        };
        let os_val = rmap.get("os").cloned().unwrap_or(Value::String(String::new()));
        let os_str = match rmap.get("os") {
            Some(v) => str_py(v),
            None => String::new(),
        };
        let blokujaca = rmap.get("blokujaca").is_some_and(fjson::prawdziwa);
        if blokujaca || os_str.to_lowercase().contains("blok") {
            wynik -= 15;
            blok += 1;
            continue;
        }
        match os_rubryki(&os_val) {
            Some(i) => wynik -= RUBRYKA[i].1,
            None => {
                let skrocone: String = str_py(&os_val).chars().take(40).collect();
                nieznane.push(skrocone);
            }
        }
    }
    wynik = wynik.max(0);
    let podany = k.get("wynik").cloned().unwrap_or(Value::Null);
    let technika_ok = match k.get("technika_ok") {
        Some(v) => fjson::prawdziwa(v),
        None => true,
    };
    let werdykt = if blok > 0 {
        "BLOCK"
    } else if wynik >= 85 && technika_ok {
        "PASS"
    } else {
        "REVISE"
    };
    let zgodny = if !nieznane.is_empty() {
        false
    } else {
        let wynik_ok = if podany.is_null() {
            true
        } else {
            int_z_value_py(&podany)? == wynik
        };
        let werdykt_ok = match k.get("werdykt") {
            None | Some(Value::Null) => true,
            Some(Value::String(s)) => s == werdykt,
            _ => false,
        };
        wynik_ok && werdykt_ok
    };
    let mut m = Map::new();
    m.insert("wynik_z_rubryki".to_owned(), Value::Number(Number::from(wynik)));
    m.insert("wynik_podany".to_owned(), podany);
    m.insert("werdykt_z_rubryki".to_owned(), Value::String(werdykt.to_owned()));
    m.insert("roznic".to_owned(), Value::Number(Number::from(roznice.len() as i64)));
    m.insert("blokujace".to_owned(), Value::Number(Number::from(blok)));
    m.insert(
        "osie_spoza_rubryki".to_owned(),
        Value::Array(nieznane.into_iter().map(Value::String).collect()),
    );
    m.insert("zgodny".to_owned(), Value::Bool(zgodny));
    Ok(m)
}

// ---------------------------------------------------------------- ff i odczyty

struct WynikFf {
    returncode: i32,
    stdout: String,
    stderr: String,
}

fn ff(args: &[String]) -> Result<WynikFf, BladSkryptu> {
    let ffmpeg = wl::need("ffmpeg").map_err(BladSkryptu::from)?;
    let mut cmd: Vec<String> = vec![
        ffmpeg,
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
    ];
    cmd.extend(args.iter().cloned());
    let out = Command::new(&cmd[0])
        .args(&cmd[1..])
        .output()
        .map_err(|e| blad_sys(e, Path::new(&cmd[0])))?;
    Ok(WynikFf {
        returncode: out.status.code().unwrap_or(1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

pub(crate) fn eval_fps(film: &Path) -> Result<f64, BladSkryptu> {
    let p = wl::probe(film).map_err(ff_err)?;
    let fps = p
        .get("video")
        .filter(|v| fjson::prawdziwa(v))
        .and_then(|v| v.get("fps"))
        .filter(|x| fjson::prawdziwa(x))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    if fps == 0.0 { Ok(30.0) } else { Ok(fps) }
}

pub(crate) fn pcm(film: &Path) -> Result<Vec<i16>, BladSkryptu> {
    let ffmpeg = wl::need("ffmpeg").map_err(BladSkryptu::from)?;
    let args: Vec<String> = vec![
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(film),
        "-vn".to_owned(),
        "-ac".to_owned(),
        "1".to_owned(),
        "-ar".to_owned(),
        SR.to_string(),
        "-f".to_owned(),
        "s16le".to_owned(),
        "-".to_owned(),
    ];
    let out = Command::new(&ffmpeg)
        .args(&args)
        .output()
        .map_err(|e| blad_sys(e, Path::new(&ffmpeg)))?;
    let n = out.stdout.len() / 2;
    let mut v = Vec::with_capacity(n);
    for i in 0..n {
        let b = &out.stdout[i * 2..i * 2 + 2];
        v.push(i16::from_le_bytes([b[0], b[1]]));
    }
    Ok(v)
}

pub(crate) fn db(a: &[i16], t0: f64, t1: f64) -> f64 {
    let i0 = ((t0 * SR as f64) as i64).max(0);
    let i1 = ((t1 * SR as f64) as i64).min(a.len() as i64);
    if i1 <= i0 {
        return -120.0;
    }
    let mut sum: i128 = 0;
    for &v in &a[i0 as usize..i1 as usize] {
        let x = v as i128;
        sum += x * x;
    }
    let mean = sum as f64 / (i1 - i0) as f64;
    let rms = mean.sqrt();
    let v = (rms / 32768.0).max(1e-6);
    edytor::zaokraglij(20.0 * v.log10(), 1)
}

pub(crate) fn trzask(a: &[i16], t: f64, blisko: f64, okno: f64) -> Dane {
    let c = edytor::zaokraglij_do_int(t * SR as f64);
    let b = (blisko * SR as f64) as i64;
    let w = (okno * SR as f64) as i64;
    let lo = 1i64.max(c - w);
    let hi = (a.len() as i64).min(c + w);
    if hi - lo < 8 * b || !(lo <= c && c <= hi) {
        return Dane::slownik([
            ("skok", Dane::Float(0.0)),
            ("krotnosc", Dane::Float(0.0)),
            ("trzask", Dane::Bool(false)),
        ]);
    }
    let start = lo.max(c - b);
    let end = hi.min(c + b);
    let mut skok = 0i32;
    if start < end {
        for i in start..end {
            let d = (i32::from(a[i as usize]) - i32::from(a[(i - 1) as usize])).abs();
            if d > skok {
                skok = d;
            }
        }
    }
    let mut tlo: Vec<i32> = Vec::new();
    if lo < hi {
        for i in (lo..hi).step_by(2) {
            if (i - c).abs() > 2 * b {
                let d = (i32::from(a[i as usize]) - i32::from(a[(i - 1) as usize])).abs();
                tlo.push(d);
            }
        }
    }
    tlo.sort_unstable();
    let p99 = if tlo.is_empty() {
        0
    } else {
        let idx = (((tlo.len() as f64) * 0.99) as usize).min(tlo.len() - 1);
        tlo[idx]
    };
    let k = skok as f64 / p99.max(30) as f64;
    let skok_f = edytor::zaokraglij(skok as f64 / 32768.0, 3);
    let krot_f = edytor::zaokraglij(k, 1);
    let czy_trzask = k >= TRZASK && skok as f64 >= 0.05 * 32768.0;
    Dane::slownik([
        ("skok", Dane::Float(skok_f)),
        ("krotnosc", Dane::Float(krot_f)),
        ("trzask", Dane::Bool(czy_trzask)),
    ])
}

fn parsuj_ppm(dane: &[u8]) -> Option<RgbImage> {
    fn skip_ws(d: &[u8], i: &mut usize) {
        while *i < d.len() {
            let c = d[*i];
            if c == b'#' {
                while *i < d.len() && d[*i] != b'\n' && d[*i] != b'\r' {
                    *i += 1;
                }
            } else if c.is_ascii_whitespace() {
                *i += 1;
            } else {
                break;
            }
        }
    }
    fn token(d: &[u8], i: &mut usize) -> Option<String> {
        skip_ws(d, i);
        let start = *i;
        while *i < d.len() && !d[*i].is_ascii_whitespace() && d[*i] != b'#' {
            *i += 1;
        }
        if *i == start {
            return None;
        }
        std::str::from_utf8(&d[start..*i]).ok().map(str::to_owned)
    }
    let mut i = 0usize;
    skip_ws(dane, &mut i);
    if token(dane, &mut i)? != "P6" {
        return None;
    }
    let w: usize = token(dane, &mut i)?.parse().ok()?;
    let h: usize = token(dane, &mut i)?.parse().ok()?;
    let maxval: usize = token(dane, &mut i)?.parse().ok()?;
    if w == 0 || h == 0 || maxval != 255 {
        return None;
    }
    if i >= dane.len() || !dane[i].is_ascii_whitespace() {
        return None;
    }
    if dane[i] == b'\r' && i + 1 < dane.len() && dane[i + 1] == b'\n' {
        i += 2;
    } else {
        i += 1;
    }
    let size = w.checked_mul(h)?.checked_mul(3)?;
    if dane.len().saturating_sub(i) < size {
        return None;
    }
    Some(RgbImage {
        w,
        h,
        data: dane[i..i + size].to_vec(),
    })
}

pub(crate) fn klatka(film: &Path, t: f64, szer: i64) -> Result<Option<RgbImage>, BladSkryptu> {
    let ffmpeg = wl::need("ffmpeg").map_err(BladSkryptu::from)?;
    let args: Vec<String> = vec![
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-ss".to_owned(),
        format!("{:.4}", f64::max(0.0, t)),
        "-i".to_owned(),
        edytor::tekst_sciezki(film),
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-vf".to_owned(),
        format!("scale={szer}:-2"),
        "-f".to_owned(),
        "image2pipe".to_owned(),
        "-vcodec".to_owned(),
        "ppm".to_owned(),
        "-".to_owned(),
    ];
    let out = Command::new(&ffmpeg)
        .args(&args)
        .output()
        .map_err(|e| blad_sys(e, Path::new(&ffmpeg)))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Ok(None);
    }
    match parsuj_ppm(&out.stdout) {
        Some(img) => Ok(Some(img)),
        None => Err(traceback("OSError", "cannot identify image file")),
    }
}

pub(crate) fn roznica(a: &RgbImage, b: &RgbImage) -> f64 {
    let pa = przeskaluj_l(&na_szary(a), a.w, a.h);
    let pb = przeskaluj_l(&na_szary(b), b.w, b.h);
    let mut suma: i64 = 0;
    for (&x, &y) in pa.iter().zip(pb.iter()) {
        suma += (x as i64 - y as i64).abs();
    }
    edytor::zaokraglij(suma as f64 / pa.len() as f64, 2)
}

pub(crate) fn wczytaj_mowe(plik: &Path) -> Result<Vec<(f64, f64, String)>, BladSkryptu> {
    let tekst = przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10)?;
    let mut out: Vec<(f64, f64, String)> = Vec::new();
    if edytor::sufiks_sciezki(plik).to_lowercase() == ".srt" {
        fn sek(s: &str) -> Result<f64, BladSkryptu> {
            let s = s.replace('.', ",");
            let czesci: Vec<&str> = s.split(':').collect();
            if czesci.len() != 3 {
                return Err(traceback(
                    "ValueError",
                    "not enough values to unpack (expected 3)",
                ));
            }
            let h: i64 = czesci[0]
                .parse()
                .map_err(|_| traceback("ValueError", "invalid literal for int()"))?;
            let m: i64 = czesci[1]
                .parse()
                .map_err(|_| traceback("ValueError", "invalid literal for int()"))?;
            let r: Vec<&str> = czesci[2].split(',').collect();
            let s2: i64 = r[0]
                .parse()
                .map_err(|_| traceback("ValueError", "invalid literal for int()"))?;
            let ms_raw = r.get(1).copied().unwrap_or("0");
            let mut ms_chars: Vec<char> = ms_raw.chars().collect();
            while ms_chars.len() < 3 {
                ms_chars.push('0');
            }
            ms_chars.truncate(3);
            let ms_padded: String = ms_chars.into_iter().collect();
            let ms: i64 = ms_padded
                .parse()
                .map_err(|_| traceback("ValueError", "invalid literal for int()"))?;
            Ok((h * 3600 + m * 60 + s2) as f64 + ms as f64 / 1000.0)
        }
        let mut czesci: Vec<String> = Vec::new();
        let mut last = 0usize;
        for caps in RE_SRT_CZAS.captures_iter(&tekst) {
            if let Some(m) = caps.get(0) {
                czesci.push(tekst[last..m.start()].to_owned());
                czesci.push(caps.get(1).map(|x| x.as_str().to_owned()).unwrap_or_default());
                czesci.push(caps.get(2).map(|x| x.as_str().to_owned()).unwrap_or_default());
                last = m.end();
            }
        }
        czesci.push(tekst[last..].to_owned());
        let mut i = 1usize;
        while i + 2 < czesci.len() {
            let blok = system::py_strip(&czesci[i + 2]);
            let mut linie: Vec<String> = blok
                .lines()
                .map(|ln| system::py_strip(ln).to_owned())
                .collect();
            if i + 3 < czesci.len()
                && linie
                    .last()
                    .is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_numeric()))
            {
                linie.pop();
            }
            let tekst_linii = linie
                .into_iter()
                .filter(|ln| !ln.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            out.push((sek(&czesci[i])?, sek(&czesci[i + 1])?, tekst_linii));
            i += 3;
        }
        return Ok(out);
    }
    let dane = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
    let lista: Vec<Value> = match &dane {
        Value::Object(m) => {
            let mut znaleziona: Option<Vec<Value>> = None;
            for k in ["slowa", "words", "segments"] {
                if let Some(Value::Array(a)) = m.get(k) {
                    znaleziona = Some(a.clone());
                    break;
                }
            }
            znaleziona.unwrap_or_default()
        }
        Value::Array(a) => a.clone(),
        Value::Null | Value::String(_) => Vec::new(),
        Value::Bool(false) => Vec::new(),
        Value::Number(n) if n.as_f64() == Some(0.0) => Vec::new(),
        Value::Number(_) | Value::Bool(true) => {
            return Err(traceback(
                "TypeError",
                format!("'{}' object is not iterable", fjson::typ_pythona(&dane)),
            ));
        }
    };
    for w in &lista {
        match w {
            Value::Array(a) => {
                if a.len() >= 2 {
                    let av = float_z_value(&a[0])?;
                    let bv = float_z_value(&a[1])?;
                    let txt = if a.len() > 2 {
                        str_py(&a[2])
                    } else {
                        String::new()
                    };
                    out.push((av, bv, txt));
                }
            }
            Value::Object(o) => {
                let a = match o.get("start") {
                    Some(v) => Some(v),
                    None => o.get("od"),
                };
                let b = match o.get("end") {
                    Some(v) => Some(v),
                    None => o.get("do"),
                };
                if let (Some(av), Some(bv)) = (a, b)
                    && !av.is_null()
                    && !bv.is_null()
                {
                    let txt_val = match o.get("text") {
                        Some(v) => v.clone(),
                        None => o
                            .get("tekst")
                            .cloned()
                            .unwrap_or_else(|| Value::String(String::new())),
                    };
                    out.push((float_z_value(av)?, float_z_value(bv)?, str_py(&txt_val)));
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

pub(crate) fn mowa_z_pliku(plik: &Path) -> Result<Vec<(f64, f64)>, BladSkryptu> {
    let mut slowa = wczytaj_mowe(plik)?;
    slowa.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(Ordering::Equal)
            .then(a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal))
            .then(a.2.cmp(&b.2))
    });
    let mut scalone: Vec<[f64; 2]> = Vec::new();
    for (a, b, _) in slowa {
        if let Some(last) = scalone.last_mut()
            && a - last[1] < 0.25
        {
            if b > last[1] {
                last[1] = b;
            }
        } else {
            scalone.push([a, b]);
        }
    }
    Ok(scalone.into_iter().map(|p| (p[0], p[1])).collect())
}

fn tempo_z(d: &[f64], fps: f64, mowa: &[(f64, f64)]) -> Value {
    let krok = 1.0 / fps;
    let dlugosc = d.len() as f64 * krok;
    let zdarzenia: Vec<f64> = d
        .iter()
        .enumerate()
        .filter(|(_, v)| **v >= ZDARZENIE)
        .map(|(i, _)| edytor::zaokraglij((i as f64 + 1.0) * krok, 2))
        .collect();
    let zd: HashSet<i64> = zdarzenia
        .iter()
        .map(|&t| edytor::zaokraglij_do_int(t * fps))
        .collect();
    let mowi = |t: f64| mowa.iter().any(|&(a, b)| a <= t && t <= b);
    let mut przestoje: Vec<Value> = Vec::new();
    let mut start: Option<f64> = None;
    let n = edytor::zaokraglij_do_int(dlugosc * fps);
    for i in 0..(n + 2) {
        let t = i as f64 * krok;
        let spokoj = i <= n && !zd.contains(&i) && !mowi(t);
        if spokoj {
            if start.is_none() {
                start = Some(t);
            }
        } else if let Some(st) = start.take() {
            let koniec = t.min(dlugosc);
            let dl = koniec - st;
            let na_koncu = koniec >= dlugosc - krok && dl <= KONIEC;
            if dl >= PRZESTOJ.0 && !na_koncu {
                let poziom = if dl >= PRZESTOJ.1 {
                    "błąd"
                } else {
                    "ostrzeżenie"
                };
                let mut m = Map::new();
                m.insert("od".to_owned(), f64_value(edytor::zaokraglij(st, 1)));
                m.insert("do".to_owned(), f64_value(edytor::zaokraglij(koniec, 1)));
                m.insert("sek".to_owned(), f64_value(edytor::zaokraglij(dl, 1)));
                m.insert("poziom".to_owned(), Value::String(poziom.to_owned()));
                przestoje.push(Value::Object(m));
            }
        }
    }
    let mut luki: Vec<Value> = Vec::new();
    let mut prev = 0.0f64;
    let mut punkty = zdarzenia.clone();
    punkty.push(dlugosc);
    for t in punkty {
        let dl = t - prev;
        if dl > LUKA_OBRAZU.0 && !(t >= dlugosc && dl <= KONIEC) {
            let poziom = if dl > LUKA_OBRAZU.1 {
                "błąd"
            } else {
                "ostrzeżenie"
            };
            let mut m = Map::new();
            m.insert("od".to_owned(), f64_value(edytor::zaokraglij(prev, 1)));
            m.insert("do".to_owned(), f64_value(edytor::zaokraglij(t, 1)));
            m.insert("sek".to_owned(), f64_value(edytor::zaokraglij(dl, 1)));
            m.insert("poziom".to_owned(), Value::String(poziom.to_owned()));
            luki.push(Value::Object(m));
        }
        prev = t;
    }
    let mowa_s: f64 = mowa
        .iter()
        .filter(|&&(a, _)| a < dlugosc)
        .map(|&(a, b)| b.min(dlugosc) - a)
        .sum();
    let nowe = zd.iter().filter(|i| !zd.contains(&(**i - 1))).count();
    let ok = !przestoje
        .iter()
        .chain(luki.iter())
        .any(|m| m.get("poziom").and_then(Value::as_str) == Some("błąd"));
    let mut wynik = Map::new();
    wynik.insert("dlugosc_s".to_owned(), f64_value(edytor::zaokraglij(dlugosc, 1)));
    wynik.insert(
        "udzial_mowy".to_owned(),
        f64_value(edytor::zaokraglij(mowa_s / f64::max(dlugosc, 0.1), 2)),
    );
    wynik.insert(
        "nowe_rzeczy_na_10s".to_owned(),
        f64_value(edytor::zaokraglij(
            nowe as f64 / f64::max(dlugosc, 0.1) * 10.0,
            1,
        )),
    );
    wynik.insert("przestoje".to_owned(), Value::Array(przestoje));
    wynik.insert("luki_obrazu".to_owned(), Value::Array(luki));
    wynik.insert("ok".to_owned(), Value::Bool(ok));
    wynik.insert(
        "zasada".to_owned(),
        Value::String(
            "nigdy ≥ 2 s bez mowy i bez nowej rzeczy; pod mową nowa rzecz co ≤ 6 s (cel: co 2 s)"
                .to_owned(),
        ),
    );
    Value::Object(wynik)
}

fn roznice(film: &Path, fps: f64) -> Result<Vec<f64>, BladSkryptu> {
    let ffmpeg = wl::need("ffmpeg").map_err(BladSkryptu::from)?;
    let args: Vec<String> = vec![
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(film),
        "-vf".to_owned(),
        format!("fps={},scale=64:64,format=gray", py_float(fps)),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-".to_owned(),
    ];
    let out = Command::new(&ffmpeg)
        .args(&args)
        .output()
        .map_err(|e| blad_sys(e, Path::new(&ffmpeg)))?;
    let raw = out.stdout;
    let k = 64 * 64;
    let mut frames: Vec<&[u8]> = Vec::new();
    let mut i = 0usize;
    while i + k <= raw.len() {
        frames.push(&raw[i..i + k]);
        i += k;
    }
    let mut wynik = Vec::new();
    for i in 1..frames.len() {
        let mut suma: i64 = 0;
        for (&a, &b) in frames[i - 1].iter().zip(frames[i].iter()) {
            suma += (a as i64 - b as i64).abs();
        }
        wynik.push(suma as f64 / k as f64);
    }
    Ok(wynik)
}

// ---------------------------------------------------------------- podkomendy

fn telefon(film: &Path, out: &Path) -> Result<Value, BladSkryptu> {
    let dur = wl::duration(film).map_err(ff_err)?;
    let dur_i = dur as i64;
    let rows = if dur_i <= 0 { 1 } else { (dur_i + 4) / 5 };
    let args: Vec<String> = vec![
        "-i".to_owned(),
        edytor::tekst_sciezki(film),
        "-vf".to_owned(),
        format!("fps=1,scale=360:-2,tile=5x{rows}:padding=6:color=0x202020"),
        "-frames:v".to_owned(),
        "1".to_owned(),
        edytor::tekst_sciezki(out),
    ];
    let r = ff(&args)?;
    if r.returncode != 0 {
        let stderr: String = system::py_strip(&r.stderr).chars().take(300).collect();
        return Err(BladSkryptu::SystemExit(format!("✗ ffmpeg: {stderr}")));
    }
    let mut m = Map::new();
    m.insert("arkusz".to_owned(), Value::String(edytor::as_posix(out)));
    m.insert("klatek".to_owned(), Value::Number(Number::from(dur_i)));
    m.insert(
        "pytanie".to_owned(),
        Value::String("czy każdy tekst da się przeczytać na tym rozmiarze?".to_owned()),
    );
    Ok(Value::Object(m))
}

fn pasek(film: &Path, t: f64, n: i64, out: &Path) -> Result<Value, BladSkryptu> {
    let fps = eval_fps(film)?;
    let start = f64::max(0.0, t - (n as f64 / 2.0) / fps);
    let args: Vec<String> = vec![
        "-ss".to_owned(),
        format!("{start:.3}"),
        "-i".to_owned(),
        edytor::tekst_sciezki(film),
        "-vf".to_owned(),
        format!("scale=320:-2,tile={n}x1:padding=4:color=0x202020"),
        "-frames:v".to_owned(),
        "1".to_owned(),
        edytor::tekst_sciezki(out),
    ];
    let r = ff(&args)?;
    if r.returncode != 0 {
        let stderr: String = system::py_strip(&r.stderr).chars().take(300).collect();
        return Err(BladSkryptu::SystemExit(format!("✗ ffmpeg: {stderr}")));
    }
    let mut m = Map::new();
    m.insert("pasek".to_owned(), Value::String(edytor::as_posix(out)));
    m.insert("od".to_owned(), f64_value(edytor::zaokraglij(start, 3)));
    m.insert("klatek".to_owned(), Value::Number(Number::from(n)));
    m.insert(
        "szukaj".to_owned(),
        Value::String(
            "wyskoki (pop), nachodzący tekst, przejazd bez wyhamowania, zła strona ruchu".to_owned(),
        ),
    );
    Ok(Value::Object(m))
}

fn roboczy(o: Option<&str>, film: &Path, nazwa: &str) -> Result<PathBuf, BladSkryptu> {
    let out = match o.filter(|s| !s.is_empty()) {
        Some(s) => sciezka(s),
        None => rodzic_py(film)
            .join("qa")
            .join(format!("{}-{nazwa}", edytor::rdzen_sciezki(film))),
    };
    if let Some(par) = out.parent()
        && !par.as_os_str().is_empty()
    {
        fs::create_dir_all(par).map_err(|e| blad_sys(e, par))?;
    }
    Ok(out)
}

fn martwe(film: &Path, prog: f64) -> Result<Value, BladSkryptu> {
    let d = roznice(film, 5.0)?;
    let mut odc: Vec<Map<String, Value>> = Vec::new();
    let mut start: Option<usize> = None;
    for i in 0..=d.len() {
        let v = if i < d.len() { d[i] } else { 99.0 };
        if v < 0.6 {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(st) = start.take() {
            let dl = (i - st) as f64 / 5.0;
            if dl >= prog {
                let mut m = Map::new();
                m.insert("od".to_owned(), f64_value(edytor::zaokraglij(st as f64 / 5.0, 2)));
                m.insert("do".to_owned(), f64_value(edytor::zaokraglij(i as f64 / 5.0, 2)));
                m.insert("sek".to_owned(), f64_value(edytor::zaokraglij(dl, 2)));
                odc.push(m);
            }
        }
    }
    let dur = d.len() as f64 / 5.0;
    let odc: Vec<Map<String, Value>> = odc
        .into_iter()
        .filter(|o| {
            let do_ = o.get("do").and_then(Value::as_f64).unwrap_or(0.0);
            let sek = o.get("sek").and_then(Value::as_f64).unwrap_or(0.0);
            !(do_ >= dur - 0.3 && sek <= 2.5)
        })
        .collect();
    let ok = odc.is_empty();
    let mut m = Map::new();
    m.insert(
        "martwe".to_owned(),
        Value::Array(odc.into_iter().map(Value::Object).collect()),
    );
    m.insert("prog_s".to_owned(), f64_value(prog));
    m.insert("ok".to_owned(), Value::Bool(ok));
    Ok(Value::Object(m))
}

fn puls(film: &Path, prog: f64, min_s: f64) -> Result<Value, BladSkryptu> {
    let d = roznice(film, 5.0)?;
    let fps = 5.0f64;
    let n = (d.len() as f64 / fps) as i64;
    let mut sek: Vec<f64> = Vec::new();
    for i in 0..n.max(0) {
        let a = ((i as f64 * fps) as usize).min(d.len());
        let b = (((i + 1) as f64 * fps) as usize).min(d.len());
        let kaw = if a < b { &d[a..b] } else { &d[0..0] };
        let sr = if kaw.is_empty() {
            0.0
        } else {
            kaw.iter().sum::<f64>() / kaw.len() as f64
        };
        sek.push(sr);
    }
    let mut wolne: Vec<Map<String, Value>> = Vec::new();
    let mut start: Option<i64> = None;
    for i in 0..=sek.len() {
        let v = if i < sek.len() { sek[i] } else { 99.0 };
        if v < prog {
            if start.is_none() {
                start = Some(i as i64);
            }
        } else if let Some(st) = start.take() {
            if (i as i64 - st) as f64 >= min_s {
                let st_u = st as usize;
                let sr = if st_u < i {
                    sek[st_u..i].iter().sum::<f64>() / (i - st_u) as f64
                } else {
                    0.0
                };
                let mut m = Map::new();
                m.insert("od".to_owned(), Value::Number(Number::from(st)));
                m.insert("do".to_owned(), Value::Number(Number::from(i as i64)));
                m.insert("sek".to_owned(), Value::Number(Number::from(i as i64 - st)));
                m.insert("srednio".to_owned(), f64_value(edytor::zaokraglij(sr, 2)));
                wolne.push(m);
            }
        }
    }
    let suma: i64 = wolne
        .iter()
        .map(|w| w.get("sek").and_then(Value::as_i64).unwrap_or(0))
        .sum();
    let udzial = suma as f64 / f64::max(1.0, n as f64);
    let mut m = Map::new();
    m.insert("dlugosc_s".to_owned(), Value::Number(Number::from(n)));
    m.insert(
        "wolne".to_owned(),
        Value::Array(wolne.into_iter().map(Value::Object).collect()),
    );
    m.insert("wolne_s".to_owned(), Value::Number(Number::from(suma)));
    m.insert("udzial_wolnych".to_owned(), f64_value(edytor::zaokraglij(udzial, 2)));
    m.insert("ok".to_owned(), Value::Bool(udzial <= 0.25));
    m.insert("prog".to_owned(), f64_value(prog));
    m.insert("min_s".to_owned(), f64_value(min_s));
    Ok(Value::Object(m))
}

fn tempo(film: &Path, mowa: Option<&Path>) -> Result<Value, BladSkryptu> {
    let plik = match mowa {
        Some(p) => Some(p.to_path_buf()),
        None => {
            let p = with_suffix(film, ".srt");
            if p.exists() { Some(p) } else { None }
        }
    };
    let d = roznice(film, 10.0)?;
    let odcinki = match &plik {
        Some(p) => mowa_z_pliku(p)?,
        None => Vec::new(),
    };
    let r = tempo_z(&d, 10.0, &odcinki);
    let mut m = match r {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    m.insert(
        "mowa".to_owned(),
        Value::String(match &plik {
            Some(p) => edytor::tekst_sciezki(p),
            None => "brak (film bez lektora albo podaj --mowa)".to_owned(),
        }),
    );
    Ok(Value::Object(m))
}

fn petla(film: &Path, out: Option<&Path>) -> Result<Value, BladSkryptu> {
    let tmp = KatalogTymczasowyGuard::nowy("tmp")?;
    let a = tmp.sciezka.join("a.gray");
    let b = tmp.sciezka.join("b.gray");
    let args1: Vec<String> = vec![
        "-i".to_owned(),
        edytor::tekst_sciezki(film),
        "-vf".to_owned(),
        "scale=96:96,format=gray".to_owned(),
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        edytor::tekst_sciezki(&a),
    ];
    let _ = ff(&args1)?;
    let args2: Vec<String> = vec![
        "-sseof".to_owned(),
        "-0.2".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(film),
        "-vf".to_owned(),
        "scale=96:96,format=gray".to_owned(),
        "-update".to_owned(),
        "1".to_owned(),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        edytor::tekst_sciezki(&b),
    ];
    let _ = ff(&args2)?;
    let pa = fs::read(&a).map_err(|e| blad_sys(e, &a))?;
    let pb = fs::read(&b).map_err(|e| blad_sys(e, &b))?;
    let mut suma: i64 = 0;
    for (&x, &y) in pa.iter().zip(pb.iter()) {
        suma += (x as i64 - y as i64).abs();
    }
    let diff = suma as f64 / f64::max(1.0, pa.len() as f64);
    let mut m = Map::new();
    m.insert("roznica_szwu".to_owned(), f64_value(edytor::zaokraglij(diff, 2)));
    m.insert("ok".to_owned(), Value::Bool(diff < 4.0));
    m.insert(
        "uwaga".to_owned(),
        Value::String(
            "ostatnia klatka = pierwsza (także pozycja i prędkość kursora); różnica < 4 = szew niewidoczny"
                .to_owned(),
        ),
    );
    if let Some(o) = out {
        let args3: Vec<String> = vec![
            "-stream_loop".to_owned(),
            "1".to_owned(),
            "-i".to_owned(),
            edytor::tekst_sciezki(film),
            "-c".to_owned(),
            "copy".to_owned(),
            edytor::tekst_sciezki(o),
        ];
        let _ = ff(&args3)?;
        m.insert("podglad".to_owned(), Value::String(edytor::tekst_sciezki(o)));
    }
    Ok(Value::Object(m))
}

// ---------------------------------------------------------------- cięcia: wspólne funkcje

fn unpack_word(v: &Value) -> Result<(f64, f64, Value), BladSkryptu> {
    match v {
        Value::Array(a) => {
            if a.len() < 3 {
                return Err(traceback(
                    "ValueError",
                    format!("not enough values to unpack (expected 3, got {})", a.len()),
                ));
            }
            if a.len() > 3 {
                return Err(traceback("ValueError", "too many values to unpack (expected 3)"));
            }
            let w0 = float_z_value(&a[0])?;
            let w1 = float_z_value(&a[1])?;
            Ok((w0, w1, a[2].clone()))
        }
        inne => Err(traceback(
            "TypeError",
            format!("cannot unpack non-iterable {} object", fjson::typ_pythona(inne)),
        )),
    }
}

pub(crate) fn slowa_na_granicy(
    slowa: &[Value],
    e: f64,
    strona: &str,
) -> Result<Vec<Value>, BladSkryptu> {
    let mut out = Vec::new();
    for w in slowa {
        let (w0, w1, txt) = unpack_word(w)?;
        let rodzaj = if w0 + ZAPAS_SLOWA < e && e < w1 - ZAPAS_SLOWA {
            "przeciete"
        } else if (e - w0).abs().min((e - w1).abs()) < ZAPAS_SLOWA {
            "ciasno"
        } else {
            continue;
        };
        let mut m = Map::new();
        m.insert("slowo".to_owned(), Value::String(str_py(&txt)));
        m.insert(
            "zrodlo".to_owned(),
            Value::Array(vec![
                f64_value(edytor::zaokraglij(w0, 3)),
                f64_value(edytor::zaokraglij(w1, 3)),
            ]),
        );
        m.insert("granica".to_owned(), f64_value(edytor::zaokraglij(e, 3)));
        m.insert("strona".to_owned(), Value::String(strona.to_owned()));
        m.insert("rodzaj".to_owned(), Value::String(rodzaj.to_owned()));
        out.push(Value::Object(m));
    }
    Ok(out)
}

fn slowa_klipu(c: &Dane, cache: &mut HashMap<String, Value>) -> Result<Vec<Value>, BladSkryptu> {
    let src = match c.get("src") {
        Some(v) if v.prawda() => v.tekst(),
        _ => String::new(),
    };
    if !cache.contains_key(&src) {
        let p = edytor::speech_path(Path::new(&src));
        let mut words = Value::Array(Vec::new());
        if let Ok(tekst) = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)
            && let Ok(v) = parsuj_json(&tekst)
            && let Value::Object(o) = &v
            && let Some(w) = o.get("words")
            && fjson::prawdziwa(w)
        {
            words = w.clone();
        }
        cache.insert(src.clone(), words);
    }
    let kind = c
        .get("kind")
        .cloned()
        .unwrap_or(Dane::Str("video".to_owned()));
    let kind_ok = matches!(&kind, Dane::Str(s) if s == "video");
    let muted = c.get("muted").is_some_and(Dane::prawda);
    if !kind_ok || muted {
        return Ok(Vec::new());
    }
    match cache.get(&src) {
        Some(Value::Array(a)) => Ok(a.clone()),
        Some(v) if !fjson::prawdziwa(v) => Ok(Vec::new()),
        Some(v) => Err(traceback(
            "TypeError",
            format!("'{}' object is not iterable", fjson::typ_pythona(v)),
        )),
        None => Ok(Vec::new()),
    }
}

fn domyslne_klipu(c: &Dane) -> Dane {
    let mut d = c.clone();
    if let Dane::Dict(m) = &mut d {
        let kind = m
            .get("kind")
            .cloned()
            .unwrap_or(Dane::Str("video".to_owned()));
        let speed = match m.get("speed") {
            Some(v) if v.prawda() => v.clone(),
            _ => Dane::Int(1),
        };
        let volume = m.get("volume").cloned().unwrap_or(Dane::Int(1));
        m.insert("kind".to_owned(), kind);
        m.insert("speed".to_owned(), speed);
        m.insert("volume".to_owned(), volume);
    }
    d
}

pub(crate) fn ciecia_projektu(proj: &Dane) -> Result<(Vec<Map<String, Value>>, Vec<Value>), BladSkryptu> {
    let proj_map = proj.jako_dict().ok_or_else(|| {
        traceback(
            "AttributeError",
            format!("'{}' object has no attribute 'get'", typ_dane(proj)),
        )
    })?;
    let clips_src: Vec<Dane> = match proj_map.get("clips") {
        Some(v) if v.prawda() => match v.as_lista() {
            Some(l) => l.clone(),
            None => {
                return Err(traceback(
                    "TypeError",
                    format!("'{}' object is not iterable", typ_dane(v)),
                ));
            }
        },
        _ => Vec::new(),
    };
    let mut clips: Vec<Dane> = Vec::with_capacity(clips_src.len());
    for c in &clips_src {
        let mut m = match c {
            Dane::Dict(m) => m.clone(),
            inne => {
                return Err(traceback(
                    "TypeError",
                    format!("'{}' object is not a mapping", typ_dane(inne)),
                ));
            }
        };
        let in_v = match m.get("in") {
            Some(v) => edytor::float_z_dane(v).map_err(BladSkryptu::from)?,
            None => 0.0,
        };
        let out_v = match m.get("out") {
            Some(v) => edytor::float_z_dane(v).map_err(BladSkryptu::from)?,
            None => 0.0,
        };
        m.insert("in".to_owned(), Dane::Float(in_v));
        m.insert("out".to_owned(), Dane::Float(out_v));
        clips.push(Dane::Dict(m));
    }
    let lay = edytor::layout_clips(&clips);
    let canvas_val = proj_map.get("canvas");
    let fps_raw = match canvas_val {
        Some(v) if v.prawda() => match v {
            Dane::Dict(m) => m.get("fps").cloned().unwrap_or(Dane::Null),
            inne => {
                return Err(traceback(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_dane(inne)),
                ));
            }
        },
        _ => Dane::Null,
    };
    let fps_d = if fps_raw.prawda() {
        fps_raw
    } else {
        Dane::Int(30)
    };
    let fps_i = edytor::int_z_dane(&fps_d).map_err(BladSkryptu::from)?;
    let prz = edytor::przejscia_osi(&clips, fps_i);
    let mut mowa: HashMap<String, Value> = HashMap::new();
    let mut na_osi: Vec<Value> = Vec::new();
    for (c, s0, _e) in &lay {
        let sp_v = match c.get("speed") {
            Some(v) if v.prawda() => v.clone(),
            _ => Dane::Int(1),
        };
        let sp = edytor::float_z_dane(&sp_v).map_err(BladSkryptu::from)?;
        let in_c = match c.get("in") {
            Some(v) => edytor::float_z_dane(v).map_err(BladSkryptu::from)?,
            None => 0.0,
        };
        let out_c = match c.get("out") {
            Some(v) => edytor::float_z_dane(v).map_err(BladSkryptu::from)?,
            None => 0.0,
        };
        let words = slowa_klipu(c, &mut mowa)?;
        for w in &words {
            let (w0, w1, txt) = unpack_word(w)?;
            if w1 > in_c && w0 < out_c {
                let a = edytor::zaokraglij(*s0 + (w0.max(in_c) - in_c) / sp, 3);
                let b = edytor::zaokraglij(*s0 + (w1.min(out_c) - in_c) / sp, 3);
                na_osi.push(Value::Array(vec![f64_value(a), f64_value(b), txt]));
            }
        }
    }
    let mut lista: Vec<Map<String, Value>> = Vec::new();
    for i in 0..lay.len().saturating_sub(1) {
        let (a, _, t) = &lay[i];
        let b = &lay[i + 1].0;
        let prz_i = prz.get(i).cloned().flatten();
        if prz_i.is_none() && edytor::ciagly(Some(&domyslne_klipu(a)), Some(&domyslne_klipu(b))) {
            continue;
        }
        let out_a = match a.get("out") {
            Some(v) => edytor::float_z_dane(v).map_err(BladSkryptu::from)?,
            None => 0.0,
        };
        let in_b = match b.get("in") {
            Some(v) => edytor::float_z_dane(v).map_err(BladSkryptu::from)?,
            None => 0.0,
        };
        let slowa_a = slowa_klipu(a, &mut mowa)?;
        let slowa_b = slowa_klipu(b, &mut mowa)?;
        let mut slowa_granicy = slowa_na_granicy(&slowa_a, out_a, "koniec klipu")?;
        slowa_granicy.extend(slowa_na_granicy(&slowa_b, in_b, "początek klipu")?);
        let mut m = Map::new();
        m.insert("t".to_owned(), f64_value(edytor::zaokraglij(*t, 3)));
        m.insert(
            "przed".to_owned(),
            a.get("id").map(edytor::json_z_dane).unwrap_or(Value::Null),
        );
        m.insert(
            "za".to_owned(),
            b.get("id").map(edytor::json_z_dane).unwrap_or(Value::Null),
        );
        m.insert(
            "przejscie".to_owned(),
            prz_i
                .as_ref()
                .map(edytor::json_z_dane)
                .unwrap_or(Value::Null),
        );
        m.insert("slowa".to_owned(), Value::Array(slowa_granicy));
        lista.push(m);
    }
    Ok((lista, na_osi))
}

fn typ_dane(v: &Dane) -> &'static str {
    match v {
        Dane::Null => "NoneType",
        Dane::Bool(_) => "bool",
        Dane::Int(_) => "int",
        Dane::Float(_) => "float",
        Dane::Str(_) => "str",
        Dane::Path(_) => "PosixPath",
        Dane::List(_) => "list",
        Dane::Tuple(_) => "tuple",
        Dane::Dict(_) => "dict",
    }
}

pub(crate) fn sceny(film: &Path, prog: f64) -> Result<Vec<f64>, BladSkryptu> {
    let ffmpeg = wl::need("ffmpeg").map_err(BladSkryptu::from)?;
    let vf = format!(
        "select='gt(scene,{})',showinfo",
        py_float(prog)
    );
    let args: Vec<String> = vec![
        "-hide_banner".to_owned(),
        "-nostdin".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(film),
        "-an".to_owned(),
        "-vf".to_owned(),
        vf,
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ];
    let out = Command::new(&ffmpeg)
        .args(&args)
        .output()
        .map_err(|e| blad_sys(e, Path::new(&ffmpeg)))?;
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

// ---------------------------------------------------------------- rysowanie cięcia

fn lista_tekstow(c: &Map<String, Value>, klucz: &str) -> Vec<String> {
    match c.get(klucz) {
        Some(Value::Array(a)) => a.iter().map(str_py).collect(),
        _ => Vec::new(),
    }
}

fn dopisz_liste(c: &mut Map<String, Value>, klucz: &str, tekst: String) {
    match c.get_mut(klucz) {
        Some(Value::Array(a)) => a.push(Value::String(tekst)),
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn obraz_ciecia(
    film: &Path,
    a: &[i16],
    c: &Map<String, Value>,
    okno: f64,
    fps: f64,
    dl: f64,
    slowa: &[Value],
    out: &Path,
    naglowek: &str,
    tmp: &KatalogTymczasowyGuard,
    licznik: &mut usize,
) -> Result<Map<String, Value>, BladSkryptu> {
    let t = c
        .get("t")
        .and_then(Value::as_f64)
        .ok_or_else(|| traceback("KeyError", "'t'"))?;
    let kl = 1.0 / fps;
    let gran = |x: f64| -> f64 { x.max(0.0).min(f64::max(0.0, dl - kl)) };
    let czasy = [
        t - okno,
        t - 2.0 * okno / 3.0,
        t - okno / 3.0,
        t - kl,
        t,
        t + okno / 3.0,
        t + 2.0 * okno / 3.0,
        t + okno - kl,
    ];
    let mut klatki: Vec<Option<RgbImage>> = Vec::with_capacity(8);
    for &x in &czasy {
        klatki.push(klatka(film, gran(x) - kl / 2.0, KLATKA_W)?);
    }
    let przed2 = klatka(film, gran(t - 2.0 * kl) - kl / 2.0, KLATKA_W)?;
    let (ww, wh) = klatki
        .iter()
        .find_map(|k| k.as_ref().map(|im| (im.w, im.h)))
        .unwrap_or((KLATKA_W as usize, 90));
    let pusta = RgbImage::nowy(ww, wh, [40, 40, 40]);
    let klatki: Vec<RgbImage> = klatki
        .into_iter()
        .map(|k| k.unwrap_or_else(|| pusta.clone()))
        .collect();
    let skok = roznica(&klatki[3], &klatki[4]);
    let tlo = przed2
        .as_ref()
        .map_or(0.0, |p| roznica(p, &klatki[3]));

    let pad = 12i64;
    let gap = 6i64;
    let cut = 22i64;
    let w_img = pad * 2 + 8 * ww as i64 + 6 * gap + cut;
    let h_f = wh as i64 + 18;
    let h_fala = 150i64;
    let h_sl = 48i64;
    let y_f = 40i64;
    let y_w = 40 + h_f + 10;
    let y_s = y_w + h_fala + 6;
    let problemy = lista_tekstow(c, "problemy");
    let uwagi = lista_tekstow(c, "uwagi");
    let mut wszystkie = problemy.clone();
    wszystkie.extend(uwagi.iter().cloned());
    let h = y_s + h_sl + 10 + 18 * (wszystkie.len().max(1) as i64) + 10;
    let mut img = RgbImage::nowy(w_img as usize, h as usize, [24, 24, 28]);
    let mut teksty: Vec<TekstRys> = Vec::new();
    let kolor = if !problemy.is_empty() {
        [235, 80, 70]
    } else if !uwagi.is_empty() {
        [240, 180, 60]
    } else {
        [90, 200, 120]
    };
    teksty.push(TekstRys {
        x: pad as f64,
        y: 10.0,
        tekst: naglowek.to_owned(),
        rozmiar: 18,
        gruby: false,
        kolor: [240, 240, 240],
        tlo: None,
    });
    let stan = if !problemy.is_empty() {
        "PROBLEM"
    } else if !uwagi.is_empty() {
        "UWAGA"
    } else {
        "OK"
    };
    let szer_stan = szerokosc_tekstu(stan, 18, false);
    teksty.push(TekstRys {
        x: w_img as f64 - pad as f64 - szer_stan,
        y: 10.0,
        tekst: stan.to_owned(),
        rozmiar: 18,
        gruby: false,
        kolor,
        tlo: None,
    });
    let mut x = pad;
    for (i, k) in klatki.iter().enumerate() {
        if i == 4 {
            img.prostokat(
                (x - gap + 4) as f64,
                (y_f - 4) as f64,
                (x - gap + cut - 4) as f64,
                (y_f + wh as i64 + 4) as f64,
                [220, 50, 50],
            );
            x += cut - gap;
        }
        img.wklej(k, x, y_f);
        let rel = czasy[i] - t;
        let znak = if rel >= 0.0 { "+" } else { "−" };
        teksty.push(TekstRys {
            x: x as f64,
            y: (y_f + wh as i64 + 3) as f64,
            tekst: format!("{znak}{:.2} s", rel.abs()),
            rozmiar: 11,
            gruby: false,
            kolor: [170, 170, 170],
            tlo: None,
        });
        x += ww as i64 + gap;
    }

    // fala
    let t0 = t - okno;
    let t1 = t + okno;
    let x_f = |tt: f64| -> f64 {
        pad as f64 + (tt - t0) / (t1 - t0) * (w_img - 2 * pad) as f64
    };
    img.prostokat(
        pad as f64,
        y_w as f64,
        (w_img - pad) as f64,
        (y_w + h_fala) as f64,
        [32, 34, 42],
    );
    let srodek = y_w as f64 + h_fala as f64 / 2.0;
    let pol = h_fala as f64 / 2.0 - 4.0;
    if !a.is_empty() {
        let krok = 0.01f64;
        let mut tt = t0;
        while tt < t1 {
            if tt >= 0.0
                && tt + krok <= a.len() as f64 / SR as f64
                && db(a, tt, tt + krok) < CISZA_DB
            {
                img.prostokat(
                    x_f(tt),
                    y_w as f64,
                    x_f(tt + krok),
                    (y_w + h_fala) as f64,
                    [48, 48, 66],
                );
            }
            tt += krok;
        }
        let szer = (w_img - 2 * pad) as usize;
        for px in 0..szer {
            let i0 = ((t0 + px as f64 / szer as f64 * (t1 - t0)) * SR as f64) as i64;
            let i1 = ((t0 + (px + 1) as f64 / szer as f64 * (t1 - t0)) * SR as f64) as i64;
            let start = i0.max(0) as usize;
            let end = i1.min(a.len() as i64).max(0) as usize;
            if start < end && start < a.len() {
                let kaw = &a[start..end.min(a.len())];
                let mut mx = kaw[0];
                let mut mn = kaw[0];
                for &v in &kaw[1..] {
                    if v > mx {
                        mx = v;
                    }
                    if v < mn {
                        mn = v;
                    }
                }
                let y1 = srodek - mx as f64 / 32768.0 * pol;
                let y2 = srodek - mn as f64 / 32768.0 * pol;
                img.linia(
                    (pad + px as i64) as f64,
                    y1,
                    (pad + px as i64) as f64,
                    y2,
                    [110, 200, 255],
                    1,
                );
            }
        }
    }
    if let Some(Value::Object(p)) = c.get("przejscie").filter(|v| fjson::prawdziwa(v)) {
        let pd = p.get("d").and_then(Value::as_f64).unwrap_or(0.0);
        let typ = p.get("type").map(str_py).unwrap_or_default();
        img.prostokat_outline(
            x_f(t - pd / 2.0),
            y_w as f64,
            x_f(t + pd / 2.0),
            (y_w + h_fala) as f64,
            [120, 140, 255],
            2,
        );
        teksty.push(TekstRys {
            x: x_f(t + pd / 2.0) + 4.0,
            y: (y_w + 4) as f64,
            tekst: format!("przejście {typ} {pd:.2} s"),
            rozmiar: 11,
            gruby: false,
            kolor: [150, 165, 255],
            tlo: None,
        });
    }
    let mut k = -((okno / 0.5).floor()) * 0.5;
    while k <= okno + 1e-6 {
        img.linia(
            x_f(t + k),
            (y_w + h_fala - 6) as f64,
            x_f(t + k),
            (y_w + h_fala) as f64,
            [140, 140, 140],
            1,
        );
        teksty.push(TekstRys {
            x: x_f(t + k) + 2.0,
            y: (y_w + h_fala - 18) as f64,
            tekst: format!("{k:+.1}"),
            rozmiar: 11,
            gruby: false,
            kolor: [140, 140, 140],
            tlo: None,
        });
        k += 0.5;
    }
    img.linia(
        x_f(t),
        (y_w - 2) as f64,
        x_f(t),
        (y_s + h_sl) as f64,
        [230, 50, 50],
        2,
    );

    // słowa
    let mut zle: HashSet<String> = HashSet::new();
    if let Some(Value::Array(sl)) = c.get("slowa") {
        for s in sl {
            if let Value::Object(m) = s
                && m.get("rodzaj").and_then(Value::as_str) == Some("przeciete")
                && let Some(Value::String(slowo)) = m.get("slowo")
            {
                zle.insert(slowo.clone());
            }
        }
    }
    let mut widoczne: Vec<(f64, f64, Value)> = Vec::new();
    for w in slowa {
        let (w0, w1, txt) = unpack_word(w)?;
        if w1 > t0 && w0 < t1 {
            widoczne.push((w0, w1, txt));
        }
    }
    for (i, (w0, w1, txt)) in widoczne.iter().enumerate() {
        let y = y_s + (i as i64 % 2) * 22;
        let txt_s = str_py(txt);
        let kol = if zle.contains(&txt_s) && *w0 <= t && t <= *w1 + 0.05 {
            [235, 80, 70]
        } else {
            [210, 210, 210]
        };
        img.prostokat(
            (pad as f64).max(x_f(*w0)),
            y as f64,
            ((w_img - pad) as f64).min(x_f(*w1)),
            (y + 3) as f64,
            kol,
        );
        teksty.push(TekstRys {
            x: (pad as f64).max(x_f(*w0)),
            y: (y + 5) as f64,
            tekst: txt_s,
            rozmiar: 13,
            gruby: false,
            kolor: kol,
            tlo: None,
        });
    }
    if widoczne.is_empty() {
        teksty.push(TekstRys {
            x: pad as f64,
            y: (y_s + 10) as f64,
            tekst: "brak słów (analiza mowy: --projekt z mową źródeł albo --slowa)".to_owned(),
            rozmiar: 11,
            gruby: false,
            kolor: [120, 120, 120],
            tlo: None,
        });
    }
    let mut y = y_s + h_sl + 10;
    let uwagi_do_rysowania: Vec<String> = if wszystkie.is_empty() {
        vec!["bez uwag z pomiarów: sprawdź obraz okiem".to_owned()]
    } else {
        wszystkie
    };
    for u in uwagi_do_rysowania {
        let kolor_u = if problemy.iter().any(|p| p == &u) {
            [235, 80, 70]
        } else if !uwagi.is_empty() {
            [240, 180, 60]
        } else {
            [90, 200, 120]
        };
        teksty.push(TekstRys {
            x: pad as f64,
            y: y as f64,
            tekst: u,
            rozmiar: 13,
            gruby: false,
            kolor: kolor_u,
            tlo: None,
        });
        y += 18;
    }
    if let Some(par) = out.parent()
        && !par.as_os_str().is_empty()
    {
        fs::create_dir_all(par).map_err(|e| blad_sys(e, par))?;
    }
    zapisz_jpeg(&img, out, &teksty, 85, tmp, licznik)?;
    let mut m = Map::new();
    m.insert("skok_obrazu".to_owned(), f64_value(skok));
    m.insert("tlo_obrazu".to_owned(), f64_value(tlo));
    Ok(m)
}

fn wczytaj_slowa(plik: &Path) -> Result<Vec<Value>, BladSkryptu> {
    let mut out = Vec::new();
    for (a, b, t) in wczytaj_mowe(plik)? {
        if !t.is_empty() {
            out.push(Value::Array(vec![
                f64_value(a),
                f64_value(b),
                Value::String(t),
            ]));
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn ciecia(
    film: &Path,
    katalog: &Path,
    czasy: Option<&[f64]>,
    projekt_arg: Option<&Path>,
    slowa_plik: Option<&Path>,
    okno: f64,
    tylko: Option<&[i64]>,
    prog_sceny: f64,
) -> Result<Value, BladSkryptu> {
    let dl = wl::duration(film).map_err(ff_err)?;
    let fps = eval_fps(film)?;
    let mut slowa: Vec<Value> = Vec::new();
    let mut uwaga_filmu: Option<String> = None;
    let mut info: Option<String> = None;
    let mut projekt: Option<PathBuf> = projekt_arg.map(Path::to_path_buf);
    if czasy.is_none_or(|c| c.is_empty())
        && projekt.is_none()
        && edytor::z_nazwa(
            film,
            &format!("{}.edycja.json", edytor::rdzen_sciezki(film)),
        )
        .is_file()
    {
        projekt = Some(film.to_path_buf());
    }
    let mut lista: Vec<Map<String, Value>> = Vec::new();
    let zrodlo: &str;
    if let Some(czasy) = czasy_niepuste(czasy) {
        let mut posortowane = czasy.to_vec();
        sort_float(&mut posortowane);
        for t in posortowane {
            let mut m = Map::new();
            m.insert("t".to_owned(), f64_value(edytor::zaokraglij(t, 3)));
            lista.push(m);
        }
        zrodlo = "--czasy";
    } else if let Some(proj_path) = projekt {
        let pp = if edytor::nazwa_sciezki(&proj_path).ends_with(".edycja.json") {
            proj_path.clone()
        } else {
            edytor::project_path(&proj_path)
        };
        if !pp.is_file() {
            return Err(BladSkryptu::SystemExit(format!(
                "✗ nie ma projektu: {}",
                edytor::tekst_sciezki(&pp)
            )));
        }
        let tekst = przenosne::czytaj_tekst(&pp, Kodowanie::Utf8, 10)?;
        let proj_val = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
        if !proj_val.is_object() {
            return Err(traceback(
                "AttributeError",
                format!(
                    "'{}' object has no attribute 'get'",
                    fjson::typ_pythona(&proj_val)
                ),
            ));
        }
        let proj_dane = edytor::dane_z_json(&proj_val);
        let (l, na_osi) = ciecia_projektu(&proj_dane)?;
        lista = l;
        slowa = na_osi;
        zrodlo = "projekt";
        let dl_proj = if proj_dane.get("clips").is_some_and(Dane::prawda) {
            projekt::total(&proj_dane)
        } else {
            0.0
        };
        if dl_proj != 0.0 && (dl_proj - dl).abs() > 0.15 {
            uwaga_filmu = Some(format!(
                "film trwa {:.2} s, a projekt {:.2} s: wyrenderuj projekt ponownie albo podaj właściwy film",
                dl, dl_proj
            ));
        }
    } else {
        let cuts = sceny(film, prog_sceny)?;
        for t in cuts {
            let mut m = Map::new();
            m.insert("t".to_owned(), f64_value(t));
            lista.push(m);
        }
        zrodlo = "zmiany ujęcia w obrazie";
        info = Some(
            "filtr scene widzi zmiany ujęcia, nie cięcia w tym samym ujęciu (montaż mowy): takie podaj przez --czasy (lista „ciecia” z montaz.py) albo --projekt".to_owned(),
        );
    }
    if let Some(sp) = slowa_plik {
        slowa = wczytaj_slowa(sp)?;
    }
    let a = pcm(film)?;
    fs::create_dir_all(katalog).map_err(|e| blad_sys(e, katalog))?;
    let tmp = KatalogTymczasowyGuard::nowy("jarvo-krytyka-")?;
    let mut licznik = 0usize;
    let mut wyniki: Vec<Value> = Vec::new();
    let liczba_ciec = lista.len();
    for (idx, mut c) in lista.into_iter().enumerate() {
        let nr = (idx + 1) as i64;
        if let Some(t) = tylko
            && !t.is_empty()
            && !t.contains(&nr)
        {
            continue;
        }
        let t = c
            .get("t")
            .and_then(Value::as_f64)
            .ok_or_else(|| traceback("KeyError", "'t'"))?;
        c.insert("nr".to_owned(), Value::Number(Number::from(nr)));
        c.insert("problemy".to_owned(), Value::Array(Vec::new()));
        c.insert("uwagi".to_owned(), Value::Array(Vec::new()));
        if !c.contains_key("slowa") {
            c.insert("slowa".to_owned(), Value::Array(Vec::new()));
        }
        let ma_przejscie = c.get("przejscie").is_some_and(fjson::prawdziwa);
        if !ma_przejscie && !a.is_empty() {
            let dz = trzask(&a, t, 0.02, 1.0);
            let dz_val = edytor::json_z_dane(&dz);
            let skok_f = dz_val.get("skok").and_then(Value::as_f64).unwrap_or(0.0);
            let krot_f = dz_val
                .get("krotnosc")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let czy = dz_val.get("trzask").is_some_and(fjson::prawdziwa);
            let glos = db(&a, t - 0.03, t + 0.03);
            c.insert("dzwiek".to_owned(), dz_val);
            c.insert("glosnosc_db".to_owned(), f64_value(glos));
            if czy {
                dopisz_liste(
                    &mut c,
                    "problemy",
                    format!(
                        "trzask na cięciu: skok fali {} = {}× zwykłego (krótki zanik dźwięku na cięciu: eksport edytora robi go sam, montaz.py też)",
                        py_float(skok_f),
                        py_float(krot_f)
                    ),
                );
            }
        }
        let slowa_c = match c.get("slowa") {
            Some(Value::Array(arr)) => arr.clone(),
            _ => Vec::new(),
        };
        for s in &slowa_c {
            let Some(m) = s.as_object() else { continue };
            let slowo = m.get("slowo").map(str_py).unwrap_or_default();
            let strona = m.get("strona").map(str_py).unwrap_or_default();
            let zrodlo_v = m
                .get("zrodlo")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let z0 = zrodlo_v.first().and_then(Value::as_f64).unwrap_or(0.0);
            let z1 = zrodlo_v.get(1).and_then(Value::as_f64).unwrap_or(0.0);
            let granica = m.get("granica").and_then(Value::as_f64).unwrap_or(0.0);
            let gdzie = format!(
                "„{slowo}” ({strona}, źródło {z0:.2}–{z1:.2} s, granica {granica:.2} s)"
            );
            if m.get("rodzaj").and_then(Value::as_str) == Some("przeciete") {
                dopisz_liste(
                    &mut c,
                    "problemy",
                    format!(
                        "cięcie w pół słowa {gdzie}: przesuń granicę klipu za koniec słowa albo przed jego początek"
                    ),
                );
            } else {
                dopisz_liste(
                    &mut c,
                    "uwagi",
                    format!(
                        "cięcie tuż przy słowie {gdzie}: posłuchaj, czy nie ucina końcówki; zapas 40–200 ms"
                    ),
                );
            }
        }
        if slowa_plik.is_some() {
            for w in &slowa {
                let (w0, w1, txt) = unpack_word(w)?;
                if w0 + ZAPAS_SLOWA < t && t < w1 - ZAPAS_SLOWA {
                    dopisz_liste(
                        &mut c,
                        "uwagi",
                        format!(
                            "słowo „{}” trwa przez cięcie ({:.2}–{:.2} s): posłuchaj, czy nie w pół słowa",
                            str_py(&txt),
                            w0,
                            w1
                        ),
                    );
                }
            }
        }
        let glos_c = c
            .get("glosnosc_db")
            .and_then(Value::as_f64)
            .unwrap_or(-120.0);
        if slowa.is_empty()
            && !ma_przejscie
            && glos_c > -30.0
            && db(&a, t - 0.06, t - 0.01) > -30.0
            && db(&a, t + 0.01, t + 0.06) > -30.0
        {
            dopisz_liste(
                &mut c,
                "uwagi",
                format!(
                    "cięcie w głośnym dźwięku ({} dB po obu stronach), bez analizy mowy: posłuchaj, czy nie w pół słowa",
                    py_float(glos_c)
                ),
            );
        }
        let obraz = katalog.join(format!("ciecie-{:02}-{:.2}s.jpg", nr, t));
        let naglowek = {
            let mut s = format!("Cięcie {}/{} · {:.2} s", nr, liczba_ciec, t);
            if let Some(przed) = c.get("przed").filter(|v| fjson::prawdziwa(v)) {
                let za = c.get("za").map(str_py).unwrap_or_else(|| "None".to_owned());
                s.push_str(&format!(" · {} → {za}", str_py(przed)));
            }
            s
        };
        let mut m = obraz_ciecia(
            film,
            &a,
            &c,
            okno,
            fps,
            dl,
            &slowa,
            &obraz,
            &naglowek,
            &tmp,
            &mut licznik,
        )?;
        let mut skok = m.get("skok_obrazu").and_then(Value::as_f64).unwrap_or(0.0);
        let tlo = m.get("tlo_obrazu").and_then(Value::as_f64).unwrap_or(0.0);
        if !ma_przejscie
            && PRZESKOK.0 <= skok
            && skok < PRZESKOK.1
            && skok >= 2.5 * f64::max(tlo, 0.5)
        {
            dopisz_liste(
                &mut c,
                "uwagi",
                format!(
                    "przeskok: ten sam kadr po obu stronach (różnica {}): przybliżenie drugiej części (projekt.py kadr <id> --wypelnij --zoom 1.15) albo przebitka",
                    py_float(skok)
                ),
            );
            m = obraz_ciecia(
                film,
                &a,
                &c,
                okno,
                fps,
                dl,
                &slowa,
                &obraz,
                &naglowek,
                &tmp,
                &mut licznik,
            )?;
            skok = m.get("skok_obrazu").and_then(Value::as_f64).unwrap_or(0.0);
        }
        for (k, v) in m {
            c.insert(k, v);
        }
        c.insert(
            "obraz".to_owned(),
            Value::String(edytor::tekst_sciezki(&obraz)),
        );
        let rodzaj = if ma_przejscie {
            "przejście"
        } else if skok < PRZESKOK.0 {
            "ten sam obraz"
        } else if c
            .get("uwagi")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|u| str_py(u).starts_with("przeskok")))
        {
            "przeskok"
        } else {
            "zmiana ujęcia"
        };
        c.insert("rodzaj".to_owned(), Value::String(rodzaj.to_owned()));
        wyniki.push(Value::Object(c));
    }
    let problemy: i64 = wyniki
        .iter()
        .map(|c| {
            c.get("problemy")
                .and_then(Value::as_array)
                .map_or(0, |a| a.len() as i64)
        })
        .sum();
    let uwagi: i64 = wyniki
        .iter()
        .map(|c| {
            c.get("uwagi")
                .and_then(Value::as_array)
                .map_or(0, |a| a.len() as i64)
        })
        .sum();
    let mut out = Map::new();
    out.insert("film".to_owned(), Value::String(edytor::as_posix(film)));
    out.insert("zrodlo_ciec".to_owned(), Value::String(zrodlo.to_owned()));
    out.insert("ciec".to_owned(), Value::Number(Number::from(liczba_ciec as i64)));
    out.insert("katalog".to_owned(), Value::String(edytor::as_posix(katalog)));
    out.insert("ciecia".to_owned(), Value::Array(wyniki));
    out.insert("problemy".to_owned(), Value::Number(Number::from(problemy)));
    out.insert("uwagi".to_owned(), Value::Number(Number::from(uwagi)));
    if let Some(u) = &uwaga_filmu {
        out.insert("uwaga".to_owned(), Value::String(u.clone()));
    }
    if let Some(i) = info {
        out.insert("info".to_owned(), Value::String(i));
    }
    out.insert("ok".to_owned(), Value::Bool(problemy == 0 && uwaga_filmu.is_none()));
    out.insert(
        "obejrzyj".to_owned(),
        Value::String(
            "każdy obraz przez vision_analyze: przeskok w pół gestu, czarna albo pusta klatka, tekst zasłonięty albo urwany na cięciu, kolec fali na czerwonej linii (trzask), słowo przecięte linią".to_owned(),
        ),
    );
    Ok(Value::Object(out))
}

fn czasy_niepuste(czasy: Option<&[f64]>) -> Option<&[f64]> {
    czasy.filter(|c| !c.is_empty())
}

// ---------------------------------------------------------------- determinizm

fn sys_executable() -> String {
    if let Ok(py) = std::env::var("JARVO_HERMES_PYTHON")
        && !py.is_empty()
    {
        return py;
    }
    let nazwa = if cfg!(windows) { "python" } else { "python3" };
    system::ktory(OsStr::new(nazwa), None)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| nazwa.to_owned())
}

fn here() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(repo)
            .join("profiles")
            .join("jarvo-wideo")
            .join("scripts");
        if p.is_dir() {
            return edytor::resolve_sciezki(&p);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            let p = korzen
                .join("profiles")
                .join("jarvo-wideo")
                .join("scripts");
            if p.is_dir() {
                return edytor::resolve_sciezki(&p);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            let p = korzen
                .join("profiles")
                .join("jarvo-wideo")
                .join("scripts");
            if p.is_dir() {
                return edytor::resolve_sciezki(&p);
            }
        }
    }
    edytor::resolve_sciezki(Path::new("profiles/jarvo-wideo/scripts"))
}

fn ostatnie_znaki(tekst: &str, ile: usize) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let start = znaki_len(znaki.len(), ile);
    znaki[start..].iter().collect()
}

fn znaki_len(len: usize, ile: usize) -> usize {
    len.saturating_sub(ile)
}

fn determinizm(src: &str, czasy: &str, preset: &str) -> Result<Value, BladSkryptu> {
    let mut hashes: Vec<Vec<String>> = Vec::new();
    for _ in 0..2 {
        let tmp = KatalogTymczasowyGuard::nowy("tmp")?;
        let html = here().join("html_wideo.py");
        let out = Command::new(sys_executable())
            .arg(&html)
            .arg("klatki")
            .arg(src)
            .arg("--czasy")
            .arg(czasy)
            .arg("--preset")
            .arg(preset)
            .arg("--out")
            .arg(&tmp.sciezka)
            .output()
            .map_err(|e| blad_sys(e, Path::new("python3")))?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        let kod = out.status.code().unwrap_or(1);
        if kod != 0 {
            let wybrane = if !stderr.is_empty() { stderr } else { stdout };
            let ogon = ostatnie_znaki(system::py_strip(&wybrane), 400);
            return Err(BladSkryptu::SystemExit(format!("✗ html_wideo: {ogon}")));
        }
        let mut pliki: Vec<PathBuf> = Vec::new();
        if let Ok(rd) = fs::read_dir(&tmp.sciezka) {
            for wpis in rd.flatten() {
                let nazwa = wpis.file_name().to_string_lossy().into_owned();
                if nazwa.ends_with(".png") {
                    pliki.push(wpis.path());
                }
            }
        }
        pliki.sort();
        let mut h_lista = Vec::new();
        for p in pliki {
            let dane = fs::read(&p).map_err(|e| blad_sys(e, &p))?;
            let hex = edytor::sha256_hex(&dane);
            h_lista.push(hex.chars().take(16).collect());
        }
        hashes.push(h_lista);
    }
    let czasy_lista: Vec<&str> = czasy.split(',').collect();
    let mut rozne: Vec<String> = Vec::new();
    if hashes.len() >= 2 {
        let n = czasy_lista
            .len()
            .min(hashes[0].len())
            .min(hashes[1].len());
        for i in 0..n {
            if hashes[0][i] != hashes[1][i] {
                rozne.push(czasy_lista[i].to_owned());
            }
        }
    }
    let ok = rozne.is_empty() && hashes.first().is_some_and(|h| !h.is_empty());
    let mut m = Map::new();
    m.insert(
        "czasy".to_owned(),
        Value::Array(czasy_lista.into_iter().map(|s| Value::String(s.to_owned())).collect()),
    );
    m.insert("ok".to_owned(), Value::Bool(ok));
    m.insert(
        "rozne_klatki".to_owned(),
        Value::Array(rozne.into_iter().map(Value::String).collect()),
    );
    m.insert(
        "uwaga".to_owned(),
        Value::String(
            "różnica = Math.random bez ziarna, zegar, stan między klatkami albo animacja CSS".to_owned(),
        ),
    );
    Ok(Value::Object(m))
}

// ---------------------------------------------------------------- ocena

fn ocena(plik: &Path) -> Result<Value, BladSkryptu> {
    let tekst = przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10)?;
    let k_val = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
    let k = k_val.as_object().ok_or_else(|| {
        traceback(
            "AttributeError",
            format!(
                "'{}' object has no attribute 'get'",
                fjson::typ_pythona(&k_val)
            ),
        )
    })?;
    let osie: Map<String, Value> = match k.get("osie") {
        Some(v) if fjson::prawdziwa(v) => match v {
            Value::Object(m) => m.clone(),
            Value::Array(_) | Value::String(_) => {
                return Err(traceback(
                    "AttributeError",
                    format!("'{}' object has no attribute 'items'", fjson::typ_pythona(v)),
                ));
            }
            inne => {
                return Err(traceback(
                    "TypeError",
                    format!("'{}' object is not iterable", fjson::typ_pythona(inne)),
                ));
            }
        },
        _ => Map::new(),
    };
    let mut brak: Vec<String> = Vec::new();
    for o in OSIE {
        if !osie.contains_key(o) {
            brak.push(o.to_owned());
        }
    }
    let mut slabe = Map::new();
    for (o, v) in &osie {
        let liczba = match v {
            Value::Number(n) => n.as_f64(),
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        };
        if let Some(x) = liczba
            && x < 8.0
        {
            slabe.insert(o.clone(), v.clone());
        }
    }
    let problemy: Vec<Value> = match k.get("problemy") {
        Some(Value::Array(a)) => a.clone(),
        Some(v) if fjson::prawdziwa(v) => match v {
            Value::Object(m) => m.keys().map(|k| Value::String(k.clone())).collect(),
            Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
            inne => {
                return Err(traceback(
                    "TypeError",
                    format!("'{}' object is not iterable", fjson::typ_pythona(inne)),
                ));
            }
        },
        _ => Vec::new(),
    };
    let bez_czasu = problemy
        .iter()
        .filter(|p| {
            !p.is_object()
                || p.as_object()
                    .is_some_and(|m| !m.contains_key("t"))
        })
        .count();
    let ok = brak.is_empty() && slabe.is_empty() && bez_czasu == 0;
    let mut r = Map::new();
    r.insert(
        "runda".to_owned(),
        k.get("runda").cloned().unwrap_or(Value::Null),
    );
    r.insert("ok".to_owned(), Value::Bool(ok));
    r.insert(
        "brak_osi".to_owned(),
        Value::Array(brak.into_iter().map(Value::String).collect()),
    );
    r.insert("ponizej_8".to_owned(), Value::Object(slabe));
    r.insert(
        "problemy_bez_czasu".to_owned(),
        Value::Number(Number::from(bez_czasu as i64)),
    );
    r.insert(
        "dalej".to_owned(),
        Value::String(
            if ok {
                "PASS pętli: wszystkie osie ≥ 8"
            } else {
                "popraw 3 najgorsze problemy, render tylko tych sekund, nowa runda"
            }
            .to_owned(),
        ),
    );
    if k.contains_key("roznice") || k.contains_key("wynik") {
        let rub = wynik_rubryki(k)?;
        let zgodny = rub.get("zgodny").is_some_and(fjson::prawdziwa);
        let wynik_z = rub
            .get("wynik_z_rubryki")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let werdykt = rub
            .get("werdykt_z_rubryki")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let osie_poza: Vec<String> = rub
            .get("osie_spoza_rubryki")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(str_py).collect())
            .unwrap_or_default();
        for (key, val) in rub {
            r.insert(key, val);
        }
        if !zgodny {
            r.insert("ok".to_owned(), Value::Bool(false));
            let mut dalej = format!(
                "wpisz w kontrola.json wynik {wynik_z} i werdykt {werdykt} z rubryki"
            );
            if !osie_poza.is_empty() {
                dalej.push_str(&format!(
                    ", a osie {} nazwij jak w rubryce",
                    osie_poza.join(", ")
                ));
            }
            r.insert("dalej".to_owned(), Value::String(dalej));
        }
    }
    Ok(Value::Object(r))
}

// ---------------------------------------------------------------- main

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
    let json = pola.get("json").is_some_and(fjson::prawdziwa);
    if cmd != "determinizm" {
        let target = if cmd == "ocena" {
            pola.get("plik").and_then(Value::as_str).unwrap_or("")
        } else {
            pola.get("film").and_then(Value::as_str).unwrap_or("")
        };
        if !sciezka(target).exists() {
            eprintln!("✗ brak pliku");
            return Ok(2);
        }
    }
    let r = match cmd.as_str() {
        "telefon" => {
            let f = sciezka(pola.get("film").and_then(Value::as_str).unwrap_or(""));
            let o = pola.get("o").and_then(Value::as_str);
            let out = roboczy(o, &f, "telefon.jpg")?;
            telefon(&f, &out)?
        }
        "pasek" => {
            let f = sciezka(pola.get("film").and_then(Value::as_str).unwrap_or(""));
            let t = pola
                .get("t")
                .and_then(Value::as_f64)
                .ok_or_else(|| traceback("KeyError", "'t'"))?;
            let n = pola.get("klatek").and_then(Value::as_i64).unwrap_or(12);
            let o = pola.get("o").and_then(Value::as_str);
            let out = roboczy(o, &f, &format!("pasek-{}.jpg", edytor::py_g(t)))?;
            pasek(&f, t, n, &out)?
        }
        "martwe" => {
            let f = sciezka(pola.get("film").and_then(Value::as_str).unwrap_or(""));
            let prog = pola.get("prog").and_then(Value::as_f64).unwrap_or(2.5);
            martwe(&f, prog)?
        }
        "puls" => {
            let f = sciezka(pola.get("film").and_then(Value::as_str).unwrap_or(""));
            let prog = pola.get("prog").and_then(Value::as_f64).unwrap_or(3.0);
            let min_s = pola.get("min").and_then(Value::as_f64).unwrap_or(1.5);
            puls(&f, prog, min_s)?
        }
        "tempo" => {
            let f = sciezka(pola.get("film").and_then(Value::as_str).unwrap_or(""));
            let mowa = pola
                .get("mowa")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(sciezka);
            tempo(&f, mowa.as_deref())?
        }
        "petla" => {
            let f = sciezka(pola.get("film").and_then(Value::as_str).unwrap_or(""));
            let o = pola
                .get("o")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(sciezka);
            petla(&f, o.as_deref())?
        }
        "ciecia" => {
            let f = sciezka(pola.get("film").and_then(Value::as_str).unwrap_or(""));
            let o = pola
                .get("o")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(sciezka);
            let katalog = o.unwrap_or_else(|| {
                edytor::z_nazwa(&f, &format!("{}-ciecia", edytor::rdzen_sciezki(&f)))
            });
            let czasy_arg = pola
                .get("czasy")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let czasy: Option<Vec<f64>> = match czasy_arg {
                Some(s) => {
                    let mut v = Vec::new();
                    for x in s.split(',') {
                        if !system::py_strip(x).is_empty() {
                            v.push(float_z_value(&Value::String(x.to_owned()))?);
                        }
                    }
                    Some(v)
                }
                None => None,
            };
            let projekt = pola
                .get("projekt")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(sciezka);
            let slowa_plik = pola
                .get("slowa")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(sciezka);
            let okno_arg = pola.get("okno").and_then(Value::as_f64).unwrap_or(1.5);
            let okno = okno_arg.min(5.0).max(0.3);
            let tylko_arg = pola
                .get("tylko")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let tylko: Option<Vec<i64>> = match tylko_arg {
                Some(s) => {
                    let mut v = Vec::new();
                    for x in s.split(',') {
                        v.push(int_z_value_py(&Value::String(x.to_owned()))?);
                    }
                    Some(v)
                }
                None => None,
            };
            let prog_sceny = pola.get("prog_sceny").and_then(Value::as_f64).unwrap_or(0.3);
            ciecia(
                &f,
                &katalog,
                czasy.as_deref(),
                projekt.as_deref(),
                slowa_plik.as_deref(),
                okno,
                tylko.as_deref(),
                prog_sceny,
            )?
        }
        "determinizm" => {
            let zrodlo = pola
                .get("zrodlo")
                .and_then(Value::as_str)
                .ok_or_else(|| traceback("KeyError", "'zrodlo'"))?
                .to_owned();
            let czasy = pola
                .get("czasy")
                .and_then(Value::as_str)
                .ok_or_else(|| traceback("KeyError", "'czasy'"))?
                .to_owned();
            let preset = pola
                .get("preset")
                .and_then(Value::as_str)
                .unwrap_or("jarvo")
                .to_owned();
            determinizm(&zrodlo, &czasy, &preset)?
        }
        "ocena" => {
            let p = sciezka(pola.get("plik").and_then(Value::as_str).unwrap_or(""));
            ocena(&p)?
        }
        inne => {
            return Err(traceback("KeyError", format!("'{inne}'")));
        }
    };
    if json {
        println!("{}", fjson::dumps(&r, false, false, None));
    } else {
        println!("{}", fjson::dumps(&r, false, false, Some(2)));
    }
    let ok = r.get("ok").map_or(true, fjson::prawdziwa);
    Ok(if ok { 0 } else { 1 })
}

/// Uruchamia `krytyka.py` z argumentami `argv` (bez nazwy skryptu).
pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
