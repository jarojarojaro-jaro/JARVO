//! `qa_wideo.py`: kontrola techniczna filmu przed oddaniem: jedno przejście FFmpeg, wynik w JSON i arkusz
//! klatek do oceny okiem. Port 1:1 bez Pythona, PyO3 i numpy: analiza klatek liczy się na zwykłych tablicach,
//! kolor przez `kolor_math` (natywny YuNet), arkusz przez ffmpeg (`drawbox`/`drawtext`/`tile`) jak w Pythonie.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::Blad;
use jarvo_rdzen::blad::Rodzaj;
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor;
use crate::kolor_math;
use crate::wideo_lib;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/qa_wideo.json")).expect("schemat qa_wideo.json"));
static RE_BLACK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"black_start:([\d.]+) black_end:([\d.]+) black_duration:([\d.]+)")
        .expect("regex blackdetect")
});
static RE_FREEZE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"freeze_start: ([\d.]+)|freeze_end: ([\d.]+)").expect("regex freezedetect"));
static RE_SIL_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"silence_start: ([\d.]+)").expect("regex silence_start"));
static RE_SIL_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"silence_end: ([\d.]+)").expect("regex silence_end"));
static RE_LUFS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"I:\s+(-?[\d.]+) LUFS").expect("regex LUFS"));
static RE_PEAK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Peak:\s+(-?[\d.]+|-inf) dBFS").expect("regex true peak"));
static RE_LRA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"LRA:\s+(-?[\d.]+) LU\b").expect("regex LRA"));

/// platforma: (format, maks. sekund, zalecany zakres sekund)
pub const PLATFORMS: [(&str, &str, i64, (i64, i64)); 10] = [
    ("tiktok", "9:16", 600, (15, 60)),
    ("ig-reel", "9:16", 180, (15, 60)),
    ("yt-short", "9:16", 180, (15, 60)),
    ("fb-reel", "9:16", 90, (15, 60)),
    ("ig-story", "9:16", 60, (5, 15)),
    ("li-video", "4:5", 600, (30, 90)),
    ("ig-feed", "4:5", 60, (15, 45)),
    ("x-video", "16:9", 140, (15, 45)),
    ("yt-video", "16:9", 43200, (60, 900)),
    ("kwadrat", "1:1", 600, (15, 60)),
];
pub const LUFS_OK: (f64, f64) = (-16.0, -12.0);
pub const TRUE_PEAK_MAX: f64 = -1.0;
pub const LRA_MAX: f64 = 10.0;

pub const POP_W: usize = 48;
pub const POP_H: usize = 27;
pub const KL_BOK: i64 = 480;
pub const SKOK_MIN: f64 = 1.0;
pub const SKOK_RAZY: f64 = 2.5;
pub const SKOK_PLUS: f64 = 0.3;
pub const SKOK_REGION: f64 = 1.5;
pub const SKOK_TLO: f64 = 0.15;
pub const CIECIE_UDZIAL: f64 = 0.5;
pub const STOJ_MAX: f64 = 0.05;
pub const STOJ_RAZY: f64 = 0.1;
pub const STOJ_RUCH: f64 = 0.8;
pub const DUCH_ROZNI: i16 = 80;
pub const DUCH_ZGODNE: i16 = 30;
pub const DUCH_UDZIAL: f64 = 2000.0 / (1920.0 * 1080.0);
pub const DUCH_ZASIEG: f64 = 0.1;
pub const DRG_SPOCZYNEK: f64 = 0.03;
pub const DRG_SKOK: f64 = 0.08;
pub const DRG_UDZIAL: f64 = 0.25;
pub const DRG_PRZEJSCIA: usize = 4;
pub const DRG_OKNA: usize = 6;
pub const DRG_LATKA: usize = 256;
pub const PASY_KAFEL: usize = 64;
pub const PASY_ZAKRES: (i16, i16) = (1, 12);
pub const PASY_UDZIAL: f64 = 0.03;
pub const PASY_PROBKI: usize = 40;
pub const SZEW_MIN: f64 = 0.4;
pub const SZEW_RAZY: f64 = 1.5;
pub const REGIONY: [&str; 9] = [
    "lewa góra",
    "góra",
    "prawa góra",
    "lewa",
    "środek",
    "prawa",
    "lewy dół",
    "dół",
    "prawy dół",
];

pub const KOLOR_PROBKI: usize = 24;
pub const KOLOR_CIECIE: f64 = 0.12;
pub const KOLOR_PRZEPALENIA: f64 = 2.0;
pub const KOLOR_CZERNIE: f64 = 5.0;
pub const KOLOR_SKORA_ODCIEN: (f64, f64) = (105.0, 138.0);
pub const KOLOR_SKOK_JASNOSCI: f64 = 0.12;
pub const KOLOR_SKOK_BARWY: f64 = 6.0;

pub const NAPIS_BOK: i64 = 960;
pub const NAPIS_HZ: f64 = 2.0;
pub const NAPIS_JASNY: u8 = 190;
pub const NAPIS_CIEMNY: u8 = 60;
pub const NAPIS_ODCINKI: usize = 6;
pub const NAPIS_SZER: f64 = 0.04;
pub const NAPIS_UDZIAL: f64 = 0.1;

fn ff(e: Blad) -> BladSkryptu {
    match e {
        Blad::Komunikat {
            rodzaj: Rodzaj::Runtime,
            tekst,
        } => traceback("FFError", tekst),
        inne => BladSkryptu::from(inne),
    }
}

fn f64_value(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn opt_f64_wart(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn wart_f64(v: Option<&Value>, domyslna: f64) -> f64 {
    opt_f64_wart(v).unwrap_or(domyslna)
}

fn tekst_wart(v: Option<&Value>) -> String {
    match v {
        Some(x) => fjson::tekst_pythona(x),
        None => "None".to_owned(),
    }
}

fn platforma(nazwa: &str) -> Option<(&'static str, i64, (i64, i64))> {
    PLATFORMS
        .iter()
        .find(|(n, _, _, _)| *n == nazwa)
        .map(|(_, fmt, maks, zakres)| (*fmt, *maks, *zakres))
}

fn mediana(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    let mut s = xs.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let n = s.len();
    (s[n / 2] + s[(n - 1) / 2]) / 2.0
}

/// Nazwa jak w `qa_wideo.py`.
pub fn _mediana(xs: &[f64]) -> f64 {
    mediana(xs)
}

// ---------------------------------------------------------------- kontener i przejście FFmpeg

pub fn moov_first(path: &Path) -> Result<bool, BladSkryptu> {
    let mut f = fs::File::open(path).map_err(|e| BladSkryptu::from(Blad::systemu(e, path)))?;
    let size_total = fs::metadata(path)
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, path)))?
        .len();
    let mut pos: u64 = 0;
    while pos < size_total {
        f.seek(SeekFrom::Start(pos))
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, path)))?;
        let mut head = [0u8; 16];
        let mut n = 0usize;
        while n < 16 {
            match f.read(&mut head[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(BladSkryptu::from(Blad::systemu(e, path))),
            }
        }
        if n < 8 {
            return Ok(false);
        }
        let mut size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as u64;
        let kind = &head[4..8];
        if size == 1 {
            let mut s: u64 = 0;
            for b in &head[8..n] {
                s = (s << 8) | *b as u64;
            }
            size = s;
        }
        if kind == &b"moov"[..] {
            return Ok(true);
        }
        if kind == &b"mdat"[..] {
            return Ok(false);
        }
        if size < 8 {
            return Ok(false);
        }
        pos = pos.saturating_add(size);
    }
    Ok(false)
}

#[derive(Clone, Debug)]
pub struct Analiza {
    pub czarne: Vec<(f64, f64)>,
    pub zamrozone: Vec<(f64, Option<f64>)>,
    pub cisze: Vec<(f64, Option<f64>)>,
    pub lufs: Option<f64>,
    pub true_peak: Option<f64>,
    pub lra: Option<f64>,
}

pub fn analyze(path: &Path, has_audio: bool) -> Result<Analiza, BladSkryptu> {
    let vf = "[0:v]blackdetect=d=0.4:pix_th=0.10,freezedetect=n=0.003:d=2[v]";
    let mut args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(path),
    ];
    if has_audio {
        args.push("-filter_complex".to_owned());
        args.push(format!(
            "{vf};[0:a]ebur128=peak=true,silencedetect=noise=-45dB:d=1.5[a]"
        ));
        args.push("-map".to_owned());
        args.push("[v]".to_owned());
        args.push("-map".to_owned());
        args.push("[a]".to_owned());
    } else {
        args.push("-filter_complex".to_owned());
        args.push(vf.to_owned());
        args.push("-map".to_owned());
        args.push("[v]".to_owned());
    }
    args.push("-f".to_owned());
    args.push("null".to_owned());
    args.push("-".to_owned());
    let wyjscie = Command::new("ffmpeg")
        .args(&args[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("ffmpeg"))))?;
    let log_cow = String::from_utf8_lossy(&wyjscie.stderr);
    let log: &str = log_cow.as_ref();
    let mut czarne: Vec<(f64, f64)> = Vec::new();
    for m in RE_BLACK.captures_iter(log) {
        let s = m.get(1).and_then(|x| x.as_str().parse::<f64>().ok());
        let e = m.get(2).and_then(|x| x.as_str().parse::<f64>().ok());
        if let (Some(s), Some(e)) = (s, e) {
            czarne.push((s, e));
        }
    }
    let mut starts: Vec<f64> = Vec::new();
    let mut ends: Vec<f64> = Vec::new();
    for m in RE_FREEZE.captures_iter(log) {
        if let Some(g) = m.get(1) {
            if let Ok(v) = g.as_str().parse::<f64>() {
                starts.push(v);
            }
        } else if let Some(g) = m.get(2)
            && let Ok(v) = g.as_str().parse::<f64>()
        {
            ends.push(v);
        }
    }
    let zamrozone: Vec<(f64, Option<f64>)> = starts
        .iter()
        .enumerate()
        .map(|(i, s)| (*s, ends.get(i).copied()))
        .collect();
    let mut ss: Vec<f64> = Vec::new();
    let mut se: Vec<f64> = Vec::new();
    for m in RE_SIL_START.captures_iter(log) {
        if let Some(g) = m.get(1)
            && let Ok(v) = g.as_str().parse::<f64>()
        {
            ss.push(v);
        }
    }
    for m in RE_SIL_END.captures_iter(log) {
        if let Some(g) = m.get(1)
            && let Ok(v) = g.as_str().parse::<f64>()
        {
            se.push(v);
        }
    }
    let cisze: Vec<(f64, Option<f64>)> = ss
        .iter()
        .enumerate()
        .map(|(i, s)| (*s, se.get(i).copied()))
        .collect();
    let summary = if log.contains("Summary:") {
        log.rsplit_once("Summary:").map(|(_, s)| s).unwrap_or("")
    } else {
        ""
    };
    let lufs = RE_LUFS
        .captures(summary)
        .and_then(|m| m.get(1))
        .and_then(|g| g.as_str().parse::<f64>().ok());
    let true_peak = RE_PEAK
        .captures(summary)
        .and_then(|m| m.get(1))
        .and_then(|g| {
            let s = g.as_str();
            if s == "-inf" {
                None
            } else {
                s.parse::<f64>().ok()
            }
        });
    let lra = RE_LRA
        .captures(summary)
        .and_then(|m| m.get(1))
        .and_then(|g| g.as_str().parse::<f64>().ok());
    Ok(Analiza {
        czarne,
        zamrozone,
        cisze,
        lufs,
        true_peak,
        lra,
    })
}

pub fn zones(w: i64, h: i64, platform: Option<&str>) -> Vec<(i64, i64, i64, i64)> {
    wideo_lib::strefy_ui(w, h, platform)
        .into_iter()
        .map(|(_, (x0, y0, x1, y1))| {
            (
                x0 as i64,
                y0 as i64,
                (x1 - x0) as i64,
                (y1 - y0) as i64,
            )
        })
        .collect()
}

static LICZNIK_TMP: AtomicU64 = AtomicU64::new(0);

struct KatalogTymczasowy {
    sciezka: PathBuf,
}

impl KatalogTymczasowy {
    fn nowy(prefix: &str) -> Result<Self, BladSkryptu> {
        let n = LICZNIK_TMP.fetch_add(1, Ordering::Relaxed);
        let sciezka = std::env::temp_dir().join(format!(
            "{prefix}{}-{}",
            std::process::id(),
            n
        ));
        fs::create_dir_all(&sciezka)
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, &sciezka)))?;
        Ok(Self { sciezka })
    }
}

impl Drop for KatalogTymczasowy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.sciezka);
    }
}

pub fn sheet(
    path: &Path,
    dur: f64,
    w: i64,
    h: i64,
    out: &Path,
    marks: bool,
    platform: Option<&str>,
) -> Result<PathBuf, BladSkryptu> {
    if w <= 0 || h <= 0 {
        return Err(traceback("ZeroDivisionError", "division by zero"));
    }
    let mut times: Vec<f64> = vec![
        0.0,
        0.5,
        1.5,
        dur * 0.25,
        dur * 0.5,
        dur * 0.75,
        0.0f64.max(dur - 0.5),
    ];
    times.sort_by(|a, b| a.total_cmp(b));
    times.dedup_by(|a, b| *a == *b);
    times.retain(|t| *t < dur);
    let cw: i64 = if h > w { 270 } else { 480 };
    let ch = wideo_lib::even(cw as f64 * h as f64 / w as f64);
    let mut draw = String::new();
    if marks {
        let sx = cw as f64 / w as f64;
        let sy = ch as f64 / h as f64;
        for (x, y, bw, bh) in zones(w, h, platform) {
            draw.push_str(&format!(
                ",drawbox=x={}:y={}:w={}:h={}:color=red@0.28:t=fill",
                (x as f64 * sx) as i64,
                (y as f64 * sy) as i64,
                (bw as f64 * sx) as i64,
                (bh as f64 * sy) as i64
            ));
        }
    }
    let tmp = KatalogTymczasowy::nowy("jarvo-qa-")?;
    for (i, t) in times.iter().enumerate() {
        let label = format!("{:.1}s", t);
        let base = format!("scale={cw}:{ch}{draw}");
        let cell = tmp.sciezka.join(format!("c{i:02}.png"));
        let vf = format!(
            "{base},drawtext=text='{label}'{}:x=6:y=6:fontsize=18:fontcolor=white:box=1:boxcolor=black@0.6:boxborderw=4",
            wideo_lib::drawtext_kroj()
        );
        let mut args: Vec<String> = vec![
            "ffmpeg".to_owned(),
            "-y".to_owned(),
            "-ss".to_owned(),
            format!("{:.2}", t),
            "-i".to_owned(),
            edytor::tekst_sciezki(path),
            "-frames:v".to_owned(),
            "1".to_owned(),
            "-vf".to_owned(),
            vf,
            edytor::tekst_sciezki(&cell),
        ];
        match wideo_lib::run(&args, None, true) {
            Ok(_) => {}
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Runtime,
                ..
            }) => {
                let n = args.len();
                args[n - 2] = base;
                wideo_lib::run(&args, None, true).map_err(ff)?;
            }
            Err(e) => return Err(ff(e)),
        }
    }
    if times.is_empty() {
        return Err(traceback("ZeroDivisionError", "integer division or modulo by zero"));
    }
    let cols = 4usize.min(times.len());
    let rows = (times.len() + cols - 1) / cols;
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| BladSkryptu::from(Blad::systemu(e, parent)))?;
    }
    let pattern = tmp.sciezka.join("c%02d.png");
    let args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-y".to_owned(),
        "-framerate".to_owned(),
        "1".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(&pattern),
        "-vf".to_owned(),
        format!("tile={cols}x{rows}:padding=4:color=0x0B0D12"),
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-q:v".to_owned(),
        "3".to_owned(),
        edytor::tekst_sciezki(out),
    ];
    wideo_lib::run(&args, None, true).map_err(ff)?;
    Ok(out.to_path_buf())
}

// ---------------------------------------------------------------- mrugnięcia (bez numpy)

pub fn gray_frames(path: &Path, max_frames: usize) -> Result<(Vec<Vec<u8>>, f64), BladSkryptu> {
    let info = wideo_lib::probe(path).map_err(ff)?;
    let fps_v = info
        .get("video")
        .and_then(|v| v.get("fps"))
        .and_then(Value::as_f64)
        .unwrap_or(30.0);
    let fps = if fps_v == 0.0 { 30.0 } else { fps_v };
    let args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-v".to_owned(),
        "error".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(path),
        "-frames:v".to_owned(),
        max_frames.to_string(),
        "-vf".to_owned(),
        format!("scale={POP_W}:{POP_H}:flags=area,format=gray"),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-".to_owned(),
    ];
    let wyjscie = Command::new("ffmpeg")
        .args(&args[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("ffmpeg"))))?;
    let raw = wyjscie.stdout;
    let size = POP_W * POP_H;
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + size <= raw.len() {
        out.push(raw[i..i + size].to_vec());
        i += size;
    }
    Ok((out, fps))
}

pub fn _diff(a: &[u8], b: &[u8]) -> f64 {
    if a.is_empty() {
        return 0.0;
    }
    let mut suma: u64 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        suma += (*x as i64 - *y as i64).unsigned_abs();
    }
    suma as f64 / a.len() as f64
}

pub fn single_frame_pops(frames: &[Vec<u8>], fps: f64) -> Vec<f64> {
    single_frame_pops_z(frames, fps, 14.0, 3.0)
}

pub fn single_frame_pops_z(
    frames: &[Vec<u8>],
    fps: f64,
    min_jump: f64,
    ratio: f64,
) -> Vec<f64> {
    let mut out = Vec::new();
    if frames.len() < 3 || fps == 0.0 {
        return out;
    }
    let mut prev: Option<f64> = None;
    for i in 1..(frames.len() - 1) {
        let d_in = match prev {
            Some(v) => v,
            None => _diff(&frames[i - 1], &frames[i]),
        };
        let d_out = _diff(&frames[i], &frames[i + 1]);
        prev = Some(d_out);
        let mniejsze = d_in.min(d_out);
        if mniejsze >= min_jump && _diff(&frames[i - 1], &frames[i + 1]) * ratio <= mniejsze {
            out.push(edytor::zaokraglij(i as f64 / fps, 3));
        }
    }
    out
}

// ---------------------------------------------------------------- klatki w skali szarości

#[derive(Clone, Debug)]
pub struct KlatkaSzara {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

pub struct StrumienKlatek {
    child: Child,
    stdout: ChildStdout,
    w: usize,
    h: usize,
    size: usize,
}

impl std::fmt::Debug for StrumienKlatek {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StrumienKlatek")
            .field("w", &self.w)
            .field("h", &self.h)
            .finish()
    }
}

impl Drop for StrumienKlatek {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Iterator for StrumienKlatek {
    type Item = KlatkaSzara;

    fn next(&mut self) -> Option<KlatkaSzara> {
        if self.size == 0 {
            return None;
        }
        let mut buf = vec![0u8; self.size];
        let mut n = 0usize;
        while n < self.size {
            match self.stdout.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        if n < self.size {
            return None;
        }
        Some(KlatkaSzara {
            w: self.w,
            h: self.h,
            px: buf,
        })
    }
}

pub fn _klatki(
    path: &Path,
    w: usize,
    h: usize,
    vf: &str,
    ss: Option<f64>,
    t: Option<f64>,
    max_frames: usize,
) -> Result<StrumienKlatek, BladSkryptu> {
    let mut args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-v".to_owned(),
        "error".to_owned(),
    ];
    if let Some(ss) = ss {
        args.push("-ss".to_owned());
        args.push(format!("{:.3}", ss));
    }
    args.push("-i".to_owned());
    args.push(edytor::tekst_sciezki(path));
    if let Some(t) = t {
        args.push("-t".to_owned());
        args.push(format!("{:.3}", t));
    }
    args.push("-frames:v".to_owned());
    args.push(max_frames.to_string());
    args.push("-vf".to_owned());
    args.push(format!("{vf}scale={w}:{h}:flags=area,format=gray"));
    args.push("-f".to_owned());
    args.push("rawvideo".to_owned());
    args.push("-".to_owned());
    let mut child = Command::new("ffmpeg")
        .args(&args[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("ffmpeg"))))?;
    let Some(stdout) = child.stdout.take() else {
        return Err(traceback("OSError", "brak strumienia klatek ffmpeg"));
    };
    Ok(StrumienKlatek {
        child,
        stdout,
        w,
        h,
        size: w * h,
    })
}

pub fn _rozmiar(w: i64, h: i64, bok: i64) -> (usize, usize) {
    if w <= 0 || h <= 0 {
        return (bok.max(2) as usize, 2);
    }
    if w >= h {
        let v = wideo_lib::even(bok as f64 * h as f64 / w as f64).max(2);
        (bok as usize, v as usize)
    } else {
        let v = wideo_lib::even(bok as f64 * w as f64 / h as f64).max(2);
        (v as usize, bok as usize)
    }
}

fn _regiony(diff: &[i16], w: usize, h: usize) -> Vec<f64> {
    let ys = [0usize, h / 3, 2 * h / 3, h];
    let xs = [0usize, w / 3, 2 * w / 3, w];
    let mut out = Vec::with_capacity(9);
    for r in 0..3 {
        for c in 0..3 {
            let mut suma = 0i64;
            let mut cnt = 0usize;
            for y in ys[r]..ys[r + 1] {
                for x in xs[c]..xs[c + 1] {
                    let i = y * w + x;
                    if i < diff.len() {
                        suma += diff[i] as i64;
                        cnt += 1;
                    }
                }
            }
            out.push(if cnt > 0 {
                suma as f64 / cnt as f64
            } else {
                0.0
            });
        }
    }
    out
}

pub fn duch(a: &KlatkaSzara, b: &KlatkaSzara, c: &KlatkaSzara) -> bool {
    let n = a.px.len();
    let w = a.w;
    let h = a.h;
    if n == 0 || w == 0 || h == 0 || w * h != n || b.px.len() != n || c.px.len() != n {
        return false;
    }
    let prog = (DUCH_UDZIAL * n as f64).max(4.0);
    let mut plama = vec![false; n];
    let mut ac = vec![0i16; n];
    let mut plama_count = 0usize;
    for i in 0..n {
        let ai = a.px[i] as i16;
        let bi = b.px[i] as i16;
        let ci = c.px[i] as i16;
        let ab = (ai - bi).abs();
        let bc = (bi - ci).abs();
        let acv = (ai - ci).abs();
        ac[i] = acv;
        let p = ab > DUCH_ROZNI && bc > DUCH_ROZNI && acv < DUCH_ZGODNE;
        if p {
            plama_count += 1;
        }
        plama[i] = p;
    }
    if (plama_count as f64) <= prog {
        return false;
    }
    let mut rdzen_count = 0usize;
    let mut min_y = usize::MAX;
    let mut max_y = 0usize;
    let mut min_x = usize::MAX;
    let mut max_x = 0usize;
    if h >= 3 && w >= 3 {
        for y in 1..(h - 1) {
            for x in 1..(w - 1) {
                let i = y * w + x;
                if plama[i]
                    && plama[i - w]
                    && plama[i + w]
                    && plama[i - 1]
                    && plama[i + 1]
                {
                    rdzen_count += 1;
                    if y < min_y {
                        min_y = y;
                    }
                    if y > max_y {
                        max_y = y;
                    }
                    if x < min_x {
                        min_x = x;
                    }
                    if x > max_x {
                        max_x = x;
                    }
                }
            }
        }
    }
    if (rdzen_count as f64) <= prog / 2.0 {
        return false;
    }
    let r = (DUCH_ZASIEG * h.max(w) as f64) as i64;
    let y0 = (min_y as i64 - r).max(0) as usize;
    let y1 = ((max_y as i64 + r + 1).min(h as i64)).max(0) as usize;
    let x0 = (min_x as i64 - r).max(0) as usize;
    let x1 = ((max_x as i64 + r + 1).min(w as i64)).max(0) as usize;
    let mut ruch_count = 0usize;
    let mut obok_count = 0usize;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if ac[i] > DUCH_ZGODNE {
                ruch_count += 1;
                if y >= y0 && y < y1 && x >= x0 && x < x1 {
                    obok_count += 1;
                }
            }
        }
    }
    if (obok_count as f64) < prog {
        return true;
    }
    if y1 <= y0 || x1 <= x0 {
        return false;
    }
    let obok_area = (y1 - y0) * (x1 - x0);
    (obok_count as f64 / obok_area as f64) <= 2.0 * (ruch_count as f64 / n as f64)
}

#[derive(Clone, Debug)]
pub struct Zmiany {
    pub d: Vec<f64>,
    pub dr: Vec<Vec<f64>>,
    pub p: Vec<f64>,
    pub duchy: Vec<usize>,
    pub pierwsza: Option<KlatkaSzara>,
    pub ostatnia: Option<KlatkaSzara>,
    pub n: usize,
}

fn zmiany_z_iter<I: Iterator<Item = KlatkaSzara>>(iter: I) -> Zmiany {
    let mut d = vec![0.0f64];
    let mut dr = vec![vec![0.0f64; 9]];
    let mut p = vec![0.0f64];
    let mut duchy: Vec<usize> = Vec::new();
    let mut okno: Vec<KlatkaSzara> = Vec::new();
    let mut pierwsza: Option<KlatkaSzara> = None;
    let mut n = 0usize;
    for k in iter {
        if pierwsza.is_none() {
            pierwsza = Some(k.clone());
        }
        if let Some(pop) = okno.last() {
            let len = pop.px.len().min(k.px.len());
            let mut diff = Vec::with_capacity(len);
            let mut suma = 0.0f64;
            let mut zmienione = 0usize;
            for i in 0..len {
                let v = (k.px[i] as i16 - pop.px[i] as i16).abs();
                diff.push(v);
                suma += v as f64;
                if v > 24 {
                    zmienione += 1;
                }
            }
            let mean = if len > 0 { suma / len as f64 } else { 0.0 };
            d.push(mean);
            dr.push(_regiony(&diff, k.w, k.h));
            p.push(if len > 0 {
                zmienione as f64 / len as f64
            } else {
                0.0
            });
        }
        okno.push(k);
        if okno.len() > 3 {
            okno.remove(0);
        }
        if okno.len() == 3 && duch(&okno[0], &okno[1], &okno[2]) {
            duchy.push(n.saturating_sub(1));
        }
        n += 1;
    }
    let orig = duchy.clone();
    duchy = orig
        .iter()
        .copied()
        .filter(|&f| {
            !orig.iter().any(|&g| {
                let delta = (f as i64 - g as i64).abs();
                delta > 0 && delta <= 2
            })
        })
        .collect();
    d.truncate(n);
    dr.truncate(n);
    p.truncate(n);
    let ostatnia = okno.last().cloned();
    Zmiany {
        d,
        dr,
        p,
        duchy,
        pierwsza,
        ostatnia,
        n,
    }
}

pub fn zmiany(klatki: &[KlatkaSzara]) -> Zmiany {
    zmiany_z_iter(klatki.iter().cloned())
}

fn zmiany_ze_strumienia(s: &mut StrumienKlatek) -> Zmiany {
    zmiany_z_iter(s.by_ref())
}

pub fn skoki(
    d: &[f64],
    dr: &[Vec<f64>],
    p: &[f64],
    ciecia: &[i64],
    pomin: &HashSet<usize>,
) -> (Vec<(usize, Option<usize>)>, Vec<usize>) {
    let n = d.len();
    let mut out: Vec<(usize, Option<usize>)> = Vec::new();
    let mut ciete: Vec<usize> = Vec::new();
    #[derive(Clone, Copy)]
    enum Seria {
        D,
        R(usize),
    }
    for f in 1..n {
        if pomin.contains(&f) || pomin.contains(&(f - 1)) {
            continue;
        }
        let start = (f as i64 - 4).max(1) as usize;
        let end = (f + 5).min(n);
        let sasiedzi: Vec<usize> = (start..end).filter(|&j| j != f).collect();
        let med_d = mediana(
            &sasiedzi
                .iter()
                .map(|&j| d.get(j).copied().unwrap_or(0.0))
                .collect::<Vec<_>>(),
        );
        let mut seria: Option<Seria> = None;
        let mut region: Option<usize> = None;
        if d[f] > SKOK_MIN.max(SKOK_RAZY * med_d + SKOK_PLUS) {
            seria = Some(Seria::D);
        } else {
            for r in 0..9 {
                let v = dr.get(f).and_then(|x| x.get(r)).copied().unwrap_or(0.0);
                let med_r = mediana(
                    &sasiedzi
                        .iter()
                        .map(|&j| {
                            dr.get(j)
                                .and_then(|x| x.get(r))
                                .copied()
                                .unwrap_or(0.0)
                        })
                        .collect::<Vec<_>>(),
                );
                if v > SKOK_REGION.max(SKOK_RAZY * med_r + SKOK_PLUS) && d[f] <= SKOK_TLO * v {
                    seria = Some(Seria::R(r));
                    region = Some(r);
                    break;
                }
            }
        }
        let Some(seria) = seria else {
            continue;
        };
        let wartosc = |j: usize| -> f64 {
            match seria {
                Seria::D => d.get(j).copied().unwrap_or(0.0),
                Seria::R(r) => dr
                    .get(j)
                    .and_then(|x| x.get(r))
                    .copied()
                    .unwrap_or(0.0),
            }
        };
        let fv = wartosc(f);
        let mut liczba = 0usize;
        for j in (f as i64 - 2)..=(f as i64 + 2) {
            if j > 0 && (j as usize) < n && wartosc(j as usize) > 0.5 * fv {
                liczba += 1;
            }
        }
        if liczba >= 3 {
            continue;
        }
        if ciecia.iter().any(|&c| (f as i64 - c).abs() <= 1)
            || (region.is_none() && p.get(f).copied().unwrap_or(0.0) >= CIECIE_UDZIAL)
        {
            ciete.push(f);
        } else if out.last().map(|x| x.0) != Some(f - 1) {
            out.push((f, region));
        }
    }
    (out, ciete)
}

pub fn zamrozenia(d: &[f64]) -> Vec<usize> {
    let mut out = Vec::new();
    if d.len() < 3 {
        return out;
    }
    for f in 2..(d.len() - 1) {
        let m = d[f - 1].min(d[f + 1]);
        if m > STOJ_RUCH && d[f] < STOJ_MAX.max(STOJ_RAZY * m) {
            out.push(f);
        }
    }
    out
}

pub fn schody(dr: &[Vec<f64>], fps: f64) -> Vec<(usize, usize, usize)> {
    let n = dr.len();
    let okno = 8usize.max(edytor::zaokraglij_do_int(fps).max(0) as usize);
    let mut out: Vec<(usize, usize, usize)> = Vec::new();
    for r in 0..9 {
        let s: Vec<f64> = dr
            .iter()
            .map(|x| x.get(r).copied().unwrap_or(0.0))
            .collect();
        let mut f: i64 = 1;
        let mut koniec = n <= okno;
        while !koniec {
            if f + okno as i64 >= n as i64 {
                f = (n as i64 - okno as i64).max(1);
                koniec = true;
            }
            let start = f as usize;
            if start >= n {
                break;
            }
            let end = (start + okno).min(n);
            let w = &s[start..end];
            let stoi: Vec<bool> = w.iter().map(|v| *v < DRG_SPOCZYNEK).collect();
            let skacze: Vec<bool> = w.iter().map(|v| *v > DRG_SKOK).collect();
            let mut przejscia = 0usize;
            for i in 1..okno.min(skacze.len()) {
                if skacze[i] && stoi[i - 1] {
                    przejscia += 1;
                }
            }
            let mut pojedyncze = 0usize;
            for i in 0..okno.min(skacze.len()) {
                if skacze[i]
                    && !(i > 0 && skacze[i - 1])
                    && !(i + 1 < okno && i + 1 < skacze.len() && skacze[i + 1])
                {
                    pojedyncze += 1;
                }
            }
            let sum_stoi = stoi.iter().filter(|&&x| x).count();
            let sum_skacze = skacze.iter().filter(|&&x| x).count();
            if (sum_stoi as f64) >= DRG_UDZIAL * okno as f64
                && (sum_skacze as f64) >= DRG_UDZIAL * okno as f64
                && przejscia >= DRG_PRZEJSCIA
                && (pojedyncze as f64) >= 0.6 * sum_skacze as f64
            {
                let ostatni = (f + okno as i64 - 1) as usize;
                let mut scalone = false;
                if let Some(last) = out.last_mut() {
                    if last.2 == r && f <= last.1 as i64 + 1 {
                        last.1 = ostatni;
                        scalone = true;
                    }
                }
                if !scalone {
                    out.push((f as usize, ostatni, r));
                }
                f += (okno / 2) as i64;
            } else {
                f += (okno / 4).max(1) as i64;
            }
        }
    }
    out
}

// ---------------------------------------------------------------- korelacja fazowa (FFT)

#[derive(Clone, Copy, Debug)]
struct C {
    re: f64,
    im: f64,
}

impl C {
    fn nowy(re: f64, im: f64) -> Self {
        Self { re, im }
    }
    fn add(self, o: Self) -> Self {
        Self::nowy(self.re + o.re, self.im + o.im)
    }
    fn sub(self, o: Self) -> Self {
        Self::nowy(self.re - o.re, self.im - o.im)
    }
    fn mul(self, o: Self) -> Self {
        Self::nowy(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
    fn conj(self) -> Self {
        Self::nowy(self.re, -self.im)
    }
    fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }
    fn scale(self, s: f64) -> Self {
        Self::nowy(self.re * s, self.im * s)
    }
}

fn fft_radix2(a: &mut [C], inverse: bool) {
    let n = a.len();
    if n <= 1 {
        return;
    }
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            a.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= n {
        let ang = 2.0 * std::f64::consts::PI / len as f64 * if inverse { 1.0 } else { -1.0 };
        let wlen = C::nowy(ang.cos(), ang.sin());
        let mut i = 0usize;
        while i < n {
            let mut w = C::nowy(1.0, 0.0);
            for k in 0..(len / 2) {
                let u = a[i + k];
                let v = a[i + k + len / 2].mul(w);
                a[i + k] = u.add(v);
                a[i + k + len / 2] = u.sub(v);
                w = w.mul(wlen);
            }
            i += len;
        }
        len <<= 1;
    }
    if inverse {
        let skala = 1.0 / n as f64;
        for x in a.iter_mut() {
            *x = x.scale(skala);
        }
    }
}

fn nastepna_potega2(x: usize) -> usize {
    let mut p = 1usize;
    while p < x {
        p <<= 1;
    }
    if p == 0 { 1 } else { p }
}

struct PlanBluestein {
    n: usize,
    m: usize,
    chirp: Vec<C>,
    b_fft: Vec<C>,
}

impl PlanBluestein {
    fn nowy(n: usize) -> Self {
        if n == 0 {
            return Self {
                n: 0,
                m: 0,
                chirp: Vec::new(),
                b_fft: Vec::new(),
            };
        }
        let m = nastepna_potega2((2 * n).saturating_sub(1).max(1));
        let mut chirp = Vec::with_capacity(n);
        for k in 0..n {
            let ang = -std::f64::consts::PI * (k as f64) * (k as f64) / n as f64;
            chirp.push(C::nowy(ang.cos(), ang.sin()));
        }
        let mut b = vec![C::nowy(0.0, 0.0); m];
        b[0] = C::nowy(1.0, 0.0);
        for k in 1..n {
            let w = chirp[k].conj();
            b[k] = w;
            if m > k {
                b[m - k] = w;
            }
        }
        fft_radix2(&mut b, false);
        Self {
            n,
            m,
            chirp,
            b_fft: b,
        }
    }

    fn fft(&self, dane: &mut [C], inverse: bool) {
        if self.n == 0 || self.m == 0 {
            return;
        }
        if inverse {
            for x in dane.iter_mut().take(self.n) {
                *x = x.conj();
            }
            self.fft(dane, false);
            let skala = 1.0 / self.n as f64;
            for x in dane.iter_mut().take(self.n) {
                *x = x.conj().scale(skala);
            }
            return;
        }
        let mut a = vec![C::nowy(0.0, 0.0); self.m];
        for k in 0..self.n {
            a[k] = dane[k].mul(self.chirp[k]);
        }
        fft_radix2(&mut a, false);
        for k in 0..self.m {
            a[k] = a[k].mul(self.b_fft[k]);
        }
        fft_radix2(&mut a, true);
        for k in 0..self.n {
            dane[k] = a[k].mul(self.chirp[k]);
        }
    }
}

fn fft2(dane: &mut [C], h: usize, w: usize, inverse: bool) {
    if h == 0 || w == 0 {
        return;
    }
    let plan_w = PlanBluestein::nowy(w);
    let plan_h = PlanBluestein::nowy(h);
    for y in 0..h {
        let row = &mut dane[y * w..(y + 1) * w];
        plan_w.fft(row, inverse);
    }
    let mut col = vec![C::nowy(0.0, 0.0); h];
    for x in 0..w {
        for y in 0..h {
            col[y] = dane[y * w + x];
        }
        plan_h.fft(&mut col, inverse);
        for y in 0..h {
            dane[y * w + x] = col[y];
        }
    }
}

fn hanning(n: usize) -> Vec<f64> {
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![1.0];
    }
    (0..n)
        .map(|i| {
            let ang = 2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64;
            0.5 - 0.5 * ang.cos()
        })
        .collect()
}

fn dokladnie(i: usize, n: usize, wartosc: impl Fn(usize) -> f64) -> f64 {
    if n == 0 {
        return 0.0;
    }
    let lo = wartosc((i + n - 1) % n);
    let mid = wartosc(i % n);
    let hi = wartosc((i + 1) % n);
    let mian = lo - 2.0 * mid + hi;
    let sub = if mian != 0.0 {
        0.5 * (lo - hi) / mian
    } else {
        0.0
    };
    let v = i as f64 + sub;
    let nf = n as f64;
    if v > nf / 2.0 { v - nf } else { v }
}

pub fn przesuniecie(a: &[f32], b: &[f32], h: usize, w: usize) -> (f64, f64) {
    if h == 0 || w == 0 {
        return (0.0, 0.0);
    }
    let n = h * w;
    let hy = hanning(h);
    let hx = hanning(w);
    let mut fa = vec![C::nowy(0.0, 0.0); n];
    let mut fb = vec![C::nowy(0.0, 0.0); n];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let okno = hy[y] * hx[x];
            let av = if i < a.len() { a[i] as f64 } else { 0.0 };
            let bv = if i < b.len() { b[i] as f64 } else { 0.0 };
            fa[i] = C::nowy(av * okno, 0.0);
            fb[i] = C::nowy(bv * okno, 0.0);
        }
    }
    fft2(&mut fa, h, w, false);
    fft2(&mut fb, h, w, false);
    let mut r = vec![C::nowy(0.0, 0.0); n];
    for i in 0..n {
        let prod = fb[i].mul(fa[i].conj());
        let abs = prod.abs() + 1e-9;
        r[i] = C::nowy(prod.re / abs, prod.im / abs);
    }
    fft2(&mut r, h, w, true);
    let mut real = vec![0.0f64; n];
    for i in 0..n {
        real[i] = r[i].re;
    }
    let mut best = f64::NEG_INFINITY;
    let mut py = 0usize;
    let mut px = 0usize;
    for y in 0..h {
        for x in 0..w {
            let v = real[y * w + x];
            if v > best {
                best = v;
                py = y;
                px = x;
            }
        }
    }
    (
        dokladnie(py, h, |yy| real[yy * w + px]),
        dokladnie(px, w, |xx| real[py * w + xx]),
    )
}

// ---------------------------------------------------------------- drgania, pasy, szew

pub fn drgania(
    path: &Path,
    w: i64,
    h: i64,
    fps: f64,
    kandydaci: &[(usize, usize, usize)],
) -> Result<Vec<(usize, usize, Vec<String>)>, BladSkryptu> {
    let mut posortowane: Vec<(usize, usize, usize)> = kandydaci.to_vec();
    posortowane.sort();
    struct Grupa {
        f0: usize,
        f1: usize,
        regiony: Vec<usize>,
    }
    let mut grupy: Vec<Grupa> = Vec::new();
    for (f0, f1, r) in posortowane {
        let mut dolaczyl = false;
        if let Some(last) = grupy.last_mut() {
            if f0 <= last.f1 {
                last.f1 = last.f1.max(f1);
                last.regiony.push(r);
                dolaczyl = true;
            }
        }
        if !dolaczyl {
            grupy.push(Grupa {
                f0,
                f1,
                regiony: vec![r],
            });
        }
    }
    let lw = DRG_LATKA.min((w / 3).max(0) as usize);
    let lh = DRG_LATKA.min((h / 3).max(0) as usize);
    let mut out: Vec<(usize, usize, Vec<String>)> = Vec::new();
    for g in grupy.iter().take(DRG_OKNA) {
        let ss = 0.0f64.max((g.f0 as f64 - 1.0) / fps);
        let t = (g.f1 as f64 - g.f0 as f64 + 2.0) / fps;
        let strum = _klatki(
            path,
            w.max(1) as usize,
            h.max(1) as usize,
            "",
            Some(ss),
            Some(t),
            36000,
        )?;
        let klatki: Vec<KlatkaSzara> = strum.collect();
        if klatki.len() < 6 || lw == 0 || lh == 0 {
            continue;
        }
        let mut potw: Vec<String> = Vec::new();
        let mut regiony = g.regiony.clone();
        regiony.sort_unstable();
        regiony.dedup();
        for r in regiony {
            let cy = ((2 * (r / 3) as i64 + 1) * h) / 6;
            let cx = ((2 * (r % 3) as i64 + 1) * w) / 6;
            let y0 = (cy - lh as i64 / 2).max(0) as usize;
            let x0 = (cx - lw as i64 / 2).max(0) as usize;
            let mut latki: Vec<Vec<f32>> = Vec::with_capacity(klatki.len());
            for k in &klatki {
                let mut latka = Vec::with_capacity(lh * lw);
                for yy in 0..lh {
                    let sy = y0 + yy;
                    if sy >= k.h {
                        latka.extend(std::iter::repeat_n(0.0f32, lw));
                        continue;
                    }
                    for xx in 0..lw {
                        let sx = x0 + xx;
                        let v = if sx < k.w {
                            k.px[sy * k.w + sx] as f32
                        } else {
                            0.0
                        };
                        latka.push(v);
                    }
                }
                latki.push(latka);
            }
            let kroki: Vec<(f64, f64)> = latki
                .windows(2)
                .map(|w| przesuniecie(&w[0], &w[1], lh, lw))
                .collect();
            let dlug: Vec<f64> = kroki
                .iter()
                .map(|(dy, dx)| (*dy * *dy + *dx * *dx).sqrt())
                .collect();
            if dlug.is_empty() {
                continue;
            }
            let sum_dy: f64 = kroki.iter().map(|(dy, _)| *dy).sum();
            let sum_dx: f64 = kroki.iter().map(|(_, dx)| *dx).sum();
            let suma = (sum_dy * sum_dy + sum_dx * sum_dx).sqrt();
            let calkowite = dlug
                .iter()
                .filter(|&&v| (v - edytor::zaokraglij_do_int(v) as f64).abs() < 0.15)
                .count();
            let stoi = dlug.iter().filter(|&&v| v < 0.15).count();
            let max_d = dlug.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            let suma_dlug: f64 = dlug.iter().copied().sum();
            if suma >= 2.0
                && max_d < 1.6
                && suma_dlug / (dlug.len() as f64) < 1.0
                && (calkowite as f64) >= 0.85 * dlug.len() as f64
                && (stoi as f64) >= DRG_UDZIAL * dlug.len() as f64
                && dlug.len() - stoi >= 2
            {
                potw.push(REGIONY[r].to_owned());
            }
        }
        if !potw.is_empty() {
            out.push((g.f0, g.f1, potw));
        }
    }
    Ok(out)
}

pub fn pasy_klatki(k: &KlatkaSzara) -> f64 {
    let s = PASY_KAFEL;
    let h = (k.h / s) * s;
    let w = (k.w / s) * s;
    if h == 0 || w == 0 || k.px.len() < k.w * k.h {
        return 0.0;
    }
    let bh = h / s;
    let bw = w / s;
    let cell_count = (s * (s - 1)) as f64;
    let mut pas_count = 0usize;
    for by in 0..bh {
        for bx in 0..bw {
            let mut min_v = 255i16;
            let mut max_v = 0i16;
            let mut dx_ge2 = 0usize;
            let mut dy_ge2 = 0usize;
            let mut dx_gt0 = 0usize;
            let mut dy_gt0 = 0usize;
            let mut row_sum = vec![0.0f64; s];
            let mut col_sum = vec![0.0f64; s];
            for ty in 0..s {
                let y = by * s + ty;
                let row_base = y * k.w + bx * s;
                for tx in 0..s {
                    let v = k.px[row_base + tx] as i16;
                    if v < min_v {
                        min_v = v;
                    }
                    if v > max_v {
                        max_v = v;
                    }
                    row_sum[ty] += v as f64;
                    col_sum[tx] += v as f64;
                    if tx + 1 < s {
                        let d = (k.px[row_base + tx + 1] as i16 - v).abs();
                        if d >= 2 {
                            dx_ge2 += 1;
                        }
                        if d > 0 {
                            dx_gt0 += 1;
                        }
                    }
                    if ty + 1 < s {
                        let d = (k.px[row_base + k.w + tx] as i16 - v).abs();
                        if d >= 2 {
                            dy_ge2 += 1;
                        }
                        if d > 0 {
                            dy_gt0 += 1;
                        }
                    }
                }
            }
            let zakres = (max_v - min_v) as f64;
            let duze = dx_ge2 as f64 / cell_count + dy_ge2 as f64 / cell_count;
            let niezerowe = (dx_gt0 as f64 / cell_count + dy_gt0 as f64 / cell_count) / 2.0;
            let mut rmin = f64::INFINITY;
            let mut rmax = f64::NEG_INFINITY;
            for v in &row_sum {
                let m = *v / s as f64;
                if m < rmin {
                    rmin = m;
                }
                if m > rmax {
                    rmax = m;
                }
            }
            let mut cmin = f64::INFINITY;
            let mut cmax = f64::NEG_INFINITY;
            for v in &col_sum {
                let m = *v / s as f64;
                if m < cmin {
                    cmin = m;
                }
                if m > cmax {
                    cmax = m;
                }
            }
            let profil = (rmax - rmin).max(cmax - cmin);
            if zakres >= PASY_ZAKRES.0 as f64
                && zakres <= PASY_ZAKRES.1 as f64
                && duze < 0.002
                && niezerowe > 0.0
                && niezerowe <= 0.08
                && profil >= 0.5
            {
                pas_count += 1;
            }
        }
    }
    pas_count as f64 * (s * s) as f64 / (k.w * k.h) as f64
}

pub fn pasy(
    path: &Path,
    w: i64,
    h: i64,
    dur: f64,
) -> Result<Vec<(f64, f64)>, BladSkryptu> {
    let co = 1.0f64.max(dur / PASY_PROBKI as f64);
    let vf = format!("fps=1/{},", edytor::py_g(co));
    let strum = _klatki(path, w.max(1) as usize, h.max(1) as usize, &vf, None, None, PASY_PROBKI)?;
    let mut out = Vec::new();
    for (i, k) in strum.enumerate() {
        let u = pasy_klatki(&k);
        if u > PASY_UDZIAL {
            out.push((
                edytor::zaokraglij(i as f64 * co, 1),
                edytor::zaokraglij(u, 3),
            ));
        }
    }
    Ok(out)
}

fn konce_d(d: &[f64]) -> Vec<f64> {
    let mut xs = Vec::new();
    let end1 = 11.min(d.len());
    if 1 < end1 {
        xs.extend_from_slice(&d[1..end1]);
    }
    let start2 = d.len().saturating_sub(10);
    xs.extend_from_slice(&d[start2..]);
    xs
}

pub fn szew(z: &Zmiany) -> (f64, f64) {
    let (Some(pierwsza), Some(ostatnia)) = (z.pierwsza.as_ref(), z.ostatnia.as_ref()) else {
        return (0.0, 0.0);
    };
    let n = pierwsza.px.len().min(ostatnia.px.len());
    let mut suma: u64 = 0;
    for i in 0..n {
        suma += (pierwsza.px[i] as i16 - ostatnia.px[i] as i16)
            .unsigned_abs() as u64;
    }
    let zmiana = if n > 0 { suma as f64 / n as f64 } else { 0.0 };
    let med = mediana(&konce_d(&z.d));
    (
        edytor::zaokraglij(zmiana, 3),
        edytor::zaokraglij(SZEW_MIN.max(SZEW_RAZY * med), 3),
    )
}

pub fn _czasy(klatki: &[usize], fps: f64) -> String {
    let mut out = klatki
        .iter()
        .take(8)
        .map(|f| format!("{:.2}", *f as f64 / fps))
        .collect::<Vec<_>>()
        .join(", ");
    if klatki.len() > 8 {
        out.push_str(" …");
    }
    out
}

pub fn kontrola_klatek(
    path: &Path,
    w: i64,
    h: i64,
    fps: f64,
    dur: f64,
    z_kodu: bool,
    petla: bool,
    ciecia: &[(f64, f64)],
    nagranie: bool,
) -> Result<(Vec<String>, Vec<String>, Map<String, Value>), BladSkryptu> {
    let mut errors: Vec<String> = Vec::new();
    let mut warns: Vec<String> = Vec::new();
    let (aw, ah) = _rozmiar(w, h, KL_BOK);
    let mut strum = _klatki(path, aw, ah, "", None, None, 36000)?;
    let mut z = zmiany_ze_strumienia(&mut strum);
    if z.n < 3 {
        return Ok((errors, warns, Map::new()));
    }
    let mut deklarowane: Vec<i64> = Vec::new();
    for (a, b) in ciecia {
        let start = (a * fps) as i64;
        let end = (b * fps) as i64;
        if end >= start {
            for f in start..=end {
                deklarowane.push(f);
            }
        }
    }
    z.duchy
        .retain(|&f| !deklarowane.iter().any(|&c| (f as i64 - c).abs() <= 1));
    let drg = drgania(path, w, h, fps, &schody(&z.dr, fps))?;
    let mut pomin: HashSet<usize> = HashSet::new();
    for &f in &z.duchy {
        pomin.insert(f);
        pomin.insert(f + 1);
    }
    for (f0, f1, _) in &drg {
        for f in *f0..=*f1 {
            pomin.insert(f);
        }
    }
    let (sk, ciete) = skoki(&z.d, &z.dr, &z.p, &deklarowane, &pomin);
    let stoj = zamrozenia(&z.d);
    let ps = pasy(path, w, h, dur)?;
    if !z.duchy.is_empty() && nagranie {
        warns.push(format!(
            "pojedyncza klatka inna niż sąsiednie ({}×, s: {}): w nagraniu to zwykle klatka przejścia między ujęciami materiału; obejrzyj te chwile (`krytyka.py ciecia --czasy`)",
            z.duchy.len(),
            _czasy(&z.duchy, fps)
        ));
    } else if !z.duchy.is_empty() {
        errors.push(format!(
            "duch: pojedyncza klatka z plamą, której nie ma w sąsiednich ({}×, s: {}): zgubiony stan, zła klatka renderu albo słowo napisów na 1 klatkę; obejrzyj `html_wideo.py klatki --czasy` wokół tych chwil",
            z.duchy.len(),
            _czasy(&z.duchy, fps)
        ));
    }
    if !stoj.is_empty() {
        let dodatek = if z_kodu {
            "; w filmie z kodu każda klatka jest renderem, więc to błąd seek albo kolejności klatek"
        } else {
            "; regularnie co kilka klatek = zmiana fps (np. 25 → 30), wtedy film w fps materiału"
        };
        let msg = format!(
            "zamrożona klatka w ruchu ({}×, s: {}): klatka powtórzona, ruch się zacina{}",
            stoj.len(),
            _czasy(&stoj, fps),
            dodatek
        );
        if z_kodu {
            errors.push(msg);
        } else {
            warns.push(msg);
        }
    }
    if !sk.is_empty() {
        let opis = sk
            .iter()
            .take(8)
            .map(|(f, r)| {
                let mut s = format!("{:.2}", *f as f64 / fps);
                if let Some(r) = r {
                    s.push_str(&format!(" ({})", REGIONY[*r]));
                }
                s
            })
            .collect::<Vec<_>>()
            .join(", ");
        let ellipsis = if sk.len() > 8 { " …" } else { "" };
        warns.push(format!(
            "skok w 1–2 klatkach, którego nie tłumaczy ruch ({}×, s: {}{}): element przeskakuje zamiast wejść; jeśli to zamierzone cięcie, podaj `--ciecia`",
            sk.len(),
            opis,
            ellipsis
        ));
    }
    for (f0, f1, reg) in &drg {
        let gdzie = if reg.len() == 9 {
            "cały kadr".to_owned()
        } else {
            reg.join(", ")
        };
        warns.push(format!(
            "drgania {:.1}–{:.1} s ({gdzie}): powolny ruch idzie schodkami całych pikseli; przesuwaj przez transform (ułamki piksela), nie top/left, albo przyspiesz ruch",
            (*f0 as f64 - 1.0) / fps,
            *f1 as f64 / fps
        ));
    }
    let prog_pasy = if dur >= 4.0 { 2 } else { 1 };
    if ps.len() >= prog_pasy {
        let sek = ps
            .iter()
            .take(6)
            .map(|(t, _)| format!("{:.0}", *t))
            .collect::<Vec<_>>()
            .join(", ");
        let max_u = ps.iter().map(|(_, u)| *u).fold(0.0f64, f64::max);
        let max_p = format!("{}%", edytor::zaokraglij_do_int(max_u * 100.0));
        warns.push(format!(
            "pasy na gładkim przejściu (s: {sek}; do {max_p} kadru): dodaj ziarno 1–2% albo zmień przejście kolorów"
        ));
    }
    let mut metryki = Map::new();
    metryki.insert("skoki".to_owned(), Value::from(sk.len() as i64));
    metryki.insert("ciecia".to_owned(), Value::from(ciete.len() as i64));
    metryki.insert("zamrozenia".to_owned(), Value::from(stoj.len() as i64));
    metryki.insert("duchy".to_owned(), Value::from(z.duchy.len() as i64));
    metryki.insert("drgania".to_owned(), Value::from(drg.len() as i64));
    metryki.insert("pasy".to_owned(), Value::from(ps.len() as i64));
    if petla {
        let (zmiana, prog) = szew(&z);
        metryki.insert("szew".to_owned(), f64_value(zmiana));
        if zmiana > prog {
            errors.push(format!(
                "szew pętli: ostatnia → pierwsza klatka zmienia {} (próg {}, krok ruchu na końcach): pętla przeskoczy; koniec ma wracać do stanu z początku",
                edytor::py_float_str(zmiana),
                edytor::py_float_str(prog)
            ));
        } else if zmiana < STOJ_MAX && mediana(&konce_d(&z.d)) > STOJ_RUCH {
            warns.push(
                "szew pętli: ostatnia klatka = pierwsza, w pętli ta klatka zagra dwa razy (zacięcie); zakończ klatkę przed powrotem do stanu początkowego"
                    .to_owned(),
            );
        }
    }
    Ok((errors, warns, metryki))
}

// ---------------------------------------------------------------- kolor

fn mini_klatka(f: &kolor_math::Klatka) -> Vec<f32> {
    let step_y = (f.h / 18).max(1);
    let step_x = (f.w / 32).max(1);
    let mut out = Vec::new();
    let mut y = 0usize;
    while y < f.h {
        let mut x = 0usize;
        while x < f.w {
            let i = (y * f.w + x) * 3;
            let r = f.px[i];
            let g = f.px[i + 1];
            let b = f.px[i + 2];
            out.push((r + g + b) / 3.0f32);
            x += step_x;
        }
        y += step_y;
    }
    out
}

fn roznica_miniatur(a: &[f32], b: &[f32]) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    let mut suma = 0.0f64;
    for i in 0..n {
        suma += (a[i] - b[i]).abs() as f64;
    }
    suma / n as f64
}

pub fn kontrola_koloru(
    path: &Path,
    dur: f64,
    ciecia: &[(f64, f64)],
) -> Result<(Vec<String>, Vec<String>, Map<String, Value>), BladSkryptu> {
    let mut warns: Vec<String> = Vec::new();
    let n = (KOLOR_PROBKI as i64).min(dur as i64 + 1).max(2) as usize;
    let ts: Vec<f64> = (0..n)
        .map(|i| edytor::zaokraglij(dur * (i as f64 + 0.5) / n as f64, 3))
        .collect();
    let stan = crate::Stan {
        plugin_dir: crate::util::kontekst_edytora().katalog,
    };
    let info = match kolor_math::info(&stan, path) {
        Ok(i) => i,
        Err(BladSkryptu::SystemExit(msg)) => {
            return Ok((
                Vec::new(),
                vec![format!("kontrola koloru pominięta: {msg}")],
                Map::new(),
            ));
        }
        Err(e) => return Err(e),
    };
    let fr = match kolor_math::klatki_info(&stan, path, &info, &ts, 320, None) {
        Ok(f) => f,
        Err(BladSkryptu::SystemExit(msg)) => {
            return Ok((
                Vec::new(),
                vec![format!("kontrola koloru pominięta: {msg}")],
                Map::new(),
            ));
        }
        Err(e) => return Err(e),
    };
    let (tw, uwaga) = kolor_math::twarze_z_uwaga(&fr, false);
    if let Some(u) = &uwaga {
        warns.push(format!("kolor: skóra niezmierzona, {u}"));
    }
    let calosc = kolor_math::pomiar(&fr, tw.as_ref()).map_err(|e| traceback("ValueError", e))?;
    if calosc.przepalenia > KOLOR_PRZEPALENIA {
        warns.push(format!(
            "kolor: przepalenia {:.1}% kadru (próg {}%): światła bez rysunku; ekspozycja w dół albo miękkie światła (kolor.py auto)",
            calosc.przepalenia,
            edytor::py_g(KOLOR_PRZEPALENIA)
        ));
    }
    if calosc.czernie > KOLOR_CZERNIE && !calosc.noc {
        warns.push(format!(
            "kolor: zalane czernie {:.1}% kadru (próg {}%): cienie bez rysunku; unieś czerń krzywą albo ekspozycją",
            calosc.czernie,
            edytor::py_g(KOLOR_CZERNIE)
        ));
    }
    if let Some(sk) = calosc.skora.as_ref() {
        if !(KOLOR_SKORA_ODCIEN.0 <= sk.odcien && sk.odcien <= KOLOR_SKORA_ODCIEN.1) {
            warns.push(format!(
                "kolor: skóra {:.0}° na wektoroskopie (zakres {}…{}°, linia skóry 123°): balans albo look przesuwa skórę",
                sk.odcien,
                edytor::py_g(KOLOR_SKORA_ODCIEN.0),
                edytor::py_g(KOLOR_SKORA_ODCIEN.1)
            ));
        }
    }
    let mut granice: Vec<f64> = ciecia.iter().map(|&(t, _)| t).collect();
    if granice.is_empty() {
        let mini: Vec<Vec<f32>> = fr.iter().map(mini_klatka).collect();
        for i in 0..fr.len().saturating_sub(1) {
            if roznica_miniatur(&mini[i + 1], &mini[i]) > KOLOR_CIECIE {
                granice.push((ts[i] + ts[i + 1]) / 2.0);
            }
        }
    }
    let mut grupy: Vec<Vec<usize>> = vec![Vec::new()];
    for (i, &t) in ts.iter().enumerate() {
        if i > 0 && granice.iter().any(|&g| ts[i - 1] < g && g <= t) {
            grupy.push(Vec::new());
        }
        if let Some(last) = grupy.last_mut() {
            last.push(i);
        }
    }
    let mut ujecia: Vec<kolor_math::Pomiar> = Vec::new();
    for g in grupy.iter().filter(|g| !g.is_empty()) {
        let fr_g: Vec<kolor_math::Klatka> = g.iter().map(|&i| fr[i].clone()).collect();
        let tw_g: Option<kolor_math::Twarze> = tw.as_ref().map(|t| {
            g.iter()
                .map(|&i| t.get(i).cloned().unwrap_or_default())
                .collect()
        });
        let p = kolor_math::pomiar(&fr_g, tw_g.as_ref()).map_err(|e| traceback("ValueError", e))?;
        ujecia.push(p);
    }
    let mut skoki_lista: Vec<String> = Vec::new();
    for i in 0..ujecia.len().saturating_sub(1) {
        let a = &ujecia[i];
        let b = &ujecia[i + 1];
        let Some(g) = grupy.get(i + 1) else {
            continue;
        };
        let dj = (b.jasnosc - a.jasnosc).abs();
        let db = (b.a - a.a).hypot(b.b - a.b);
        if dj > KOLOR_SKOK_JASNOSCI || db > KOLOR_SKOK_BARWY {
            let t = g.first().map(|&i| ts[i]).unwrap_or(0.0);
            skoki_lista.push(format!("{:.1} s (jasność {:.2}, barwa {:.1})", t, dj, db));
        }
    }
    if !skoki_lista.is_empty() {
        let lista = skoki_lista
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        warns.push(format!(
            "kolor: skok między sąsiednimi ujęciami ({}×: {lista}; progi jasność {}, barwa {}): dopasuj ujęcia do ujęcia bohatera (kolor.py dopasuj), chyba że zmiana sceny jest zamierzona",
            skoki_lista.len(),
            edytor::py_g(KOLOR_SKOK_JASNOSCI),
            edytor::py_g(KOLOR_SKOK_BARWY)
        ));
    }
    let mut metryki = Map::new();
    metryki.insert("jasnosc".to_owned(), f64_value(calosc.jasnosc));
    metryki.insert("przepalenia".to_owned(), f64_value(calosc.przepalenia));
    metryki.insert("czernie".to_owned(), f64_value(calosc.czernie));
    metryki.insert("dominanta".to_owned(), f64_value(calosc.dominanta));
    metryki.insert("nasycenie".to_owned(), f64_value(calosc.nasycenie));
    metryki.insert(
        "skora".to_owned(),
        calosc
            .skora
            .as_ref()
            .map(|s| f64_value(s.odcien))
            .unwrap_or(Value::Null),
    );
    metryki.insert("skora_zmierzona".to_owned(), Value::Bool(uwaga.is_none()));
    metryki.insert("ujecia".to_owned(), Value::from(ujecia.len() as i64));
    metryki.insert("skoki".to_owned(), Value::from(skoki_lista.len() as i64));
    if uwaga.is_none() {
        metryki.insert("twarz".to_owned(), Value::Bool(tw.is_some()));
    }
    Ok((Vec::new(), warns, metryki))
}

// ---------------------------------------------------------------- cięcia, projekt z kodu, napisy

pub fn ciecia_z_argumentu(s: Option<&str>) -> Result<Vec<(f64, f64)>, BladSkryptu> {
    fn float_arg(s: &str) -> Result<f64, BladSkryptu> {
        let t = system::py_strip(s);
        if let Ok(v) = t.parse::<f64>() {
            return Ok(v);
        }
        Err(traceback(
            "ValueError",
            format!(
                "could not convert string to float: {}",
                system::repr_napisu(s)
            ),
        ))
    }
    let mut out = Vec::new();
    if let Some(s) = s {
        for kawalek in s.split(',') {
            if !kawalek.trim().is_empty() {
                let (a, b) = match kawalek.split_once('-') {
                    Some((a, b)) => (a, b),
                    None => (kawalek, ""),
                };
                let av = float_arg(a)?;
                let bv = if b.is_empty() { av } else { float_arg(b)? };
                out.push((av, bv));
            }
        }
    }
    Ok(out)
}

pub fn wymagaj_numpy(_skrypt: &str) {}

pub fn numpy_jest() -> bool {
    true
}

fn mtime(path: &Path) -> Result<f64, BladSkryptu> {
    let meta = fs::metadata(path).map_err(|e| BladSkryptu::from(Blad::systemu(e, path)))?;
    let czas = meta
        .modified()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, path)))?;
    Ok(match czas.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    })
}

pub fn projekt_z_kodu(
    path: &Path,
    dur: f64,
    wymagany: bool,
) -> Result<(Vec<String>, Vec<String>), BladSkryptu> {
    let mut errors: Vec<String> = Vec::new();
    let mut warns: Vec<String> = Vec::new();
    let pp = edytor::project_path(path);
    let nazwa_pp = edytor::nazwa_sciezki(&pp);
    let nazwa_filmu = edytor::nazwa_sciezki(path);
    let tekst = match przenosne::czytaj_tekst(&pp, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(Blad::System {
            zrodlo,
            ..
        }) if zrodlo.kind() == std::io::ErrorKind::NotFound => {
            if wymagany {
                errors.push(format!(
                    "film z kodu bez projektu edytora ({nazwa_pp}): projekt.py z-kodu {nazwa_filmu} --obraz <czysty obraz> … --render, inaczej właściciel nie poprawi go w edytorze HQ"
                ));
            }
            return Ok((errors, warns));
        }
        Err(e) => {
            return Ok((
                vec![format!("projekt edytora {nazwa_pp} nieczytelny: {e}")],
                warns,
            ));
        }
    };
    let proj = match parsuj_json(&tekst) {
        Ok(v) => v,
        Err(e) => {
            return Ok((
                vec![format!("projekt edytora {nazwa_pp} nieczytelny: {e}")],
                warns,
            ));
        }
    };
    let ma_zkodu = proj
        .as_object()
        .is_some_and(|m| m.contains_key("zKodu"));
    if !ma_zkodu {
        if wymagany {
            errors.push(format!(
                "{nazwa_pp} nie jest projektem filmu z kodu (brak zKodu): projekt.py z-kodu {nazwa_filmu} … --nadpisz"
            ));
        }
        return Ok((errors, warns));
    }
    let mut pliki: HashSet<String> = HashSet::new();
    for k in ["clips", "audio"] {
        if let Some(arr) = proj.get(k).and_then(Value::as_array) {
            for x in arr {
                if let Some(src) = x.get("src").filter(|v| fjson::prawdziwa(v)) {
                    pliki.insert(fjson::tekst_pythona(src));
                }
            }
        }
    }
    let mut brak: Vec<String> = pliki
        .iter()
        .filter(|f| !Path::new(f.as_str()).is_file())
        .map(|f| edytor::nazwa_sciezki(Path::new(f.as_str())))
        .collect();
    brak.sort();
    if !brak.is_empty() {
        let lista = brak.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
        errors.push(format!(
            "projekt edytora wskazuje pliki, których nie ma ({lista}): edytor go nie otworzy"
        ));
    }
    let mut os_ = 0.0f64;
    if let Some(clips) = proj.get("clips").and_then(Value::as_array) {
        for c in clips {
            let out = wart_f64(c.get("out"), 0.0);
            let inp = wart_f64(c.get("in"), 0.0);
            let speed = match c.get("speed") {
                Some(v) if fjson::prawdziwa(v) => wart_f64(Some(v), 1.0),
                _ => 1.0,
            };
            os_ += (out - inp) / speed;
        }
    }
    if (os_ - dur).abs() > 0.1 {
        errors.push(format!(
            "film ({dur:.2} s) nie jest renderem projektu ({os_:.2} s): projekt.py render {nazwa_filmu} --out {nazwa_filmu}"
        ));
    } else if mtime(&pp)? > mtime(path)? + 1.0 {
        warns.push(format!(
            "projekt zmieniony po renderze filmu: projekt.py render {nazwa_filmu} --out {nazwa_filmu}"
        ));
    }
    Ok((errors, warns))
}

pub fn pasy_tekstu(k: &KlatkaSzara) -> Vec<(i64, i64, i64, i64)> {
    let h = k.h;
    let w = k.w;
    if h == 0 || w == 0 || k.px.len() < w * h {
        return Vec::new();
    }
    let n = w * h;
    let ciemny: Vec<bool> = k.px.iter().take(n).map(|&v| v <= NAPIS_CIEMNY).collect();
    let mut obok = vec![false; n];
    for y in 0..h {
        for x in 0..w {
            if !ciemny[y * w + x] {
                continue;
            }
            for d in 0i64..=2 {
                for (dy, dx) in [(0i64, d), (0, -d), (d, 0), (-d, 0)] {
                    let yy = y as i64 + dy;
                    let xx = x as i64 + dx;
                    if yy >= 0 && yy < h as i64 && xx >= 0 && xx < w as i64 {
                        obok[yy as usize * w + xx as usize] = true;
                    }
                }
            }
        }
    }
    let zn: Vec<bool> = (0..n)
        .map(|i| k.px[i] >= NAPIS_JASNY && obok[i])
        .collect();
    let mut wiersze: Vec<usize> = Vec::new();
    for y in 0..h {
        let row = &zn[y * w..(y + 1) * w];
        let mut suma = 0usize;
        let mut odcinki = 0usize;
        for x in 0..w {
            if row[x] {
                suma += 1;
                if x > 0 && !row[x - 1] {
                    odcinki += 1;
                }
            }
        }
        if (suma as f64) >= (NAPIS_SZER * w as f64).max(4.0) && odcinki >= NAPIS_ODCINKI {
            wiersze.push(y);
        }
    }
    let mut out: Vec<(i64, i64, i64, i64)> = Vec::new();
    if wiersze.is_empty() {
        return out;
    }
    let mut grupy: Vec<(usize, usize)> = Vec::new();
    let mut start = wiersze[0];
    let mut prev = wiersze[0];
    for &y in wiersze.iter().skip(1) {
        if y - prev > 3 {
            grupy.push((start, prev));
            start = y;
        }
        prev = y;
    }
    grupy.push((start, prev));
    for (g0, g1) in grupy {
        let y0 = g0 as i64;
        let y1 = g1 as i64 + 1;
        if ((y1 - y0) as f64) < (0.008 * h as f64).max(3.0) {
            continue;
        }
        let mut xs: Vec<i64> = Vec::new();
        for x in 0..w {
            let mut ma = false;
            for y in g0..=g1 {
                if zn[y * w + x] {
                    ma = true;
                    break;
                }
            }
            if ma {
                xs.push(x as i64);
            }
        }
        if xs.is_empty() {
            continue;
        }
        let x0 = percentyl(&xs, 2.0) as i64;
        let x1 = percentyl(&xs, 98.0) as i64 + 1;
        if (x1 - x0) as f64 >= 0.12 * w as f64 {
            out.push((x0, y0, x1, y1));
        }
    }
    out
}

fn percentyl(xs: &[i64], q: f64) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    if xs.len() == 1 {
        return xs[0] as f64;
    }
    let idx = (q / 100.0) * (xs.len() - 1) as f64;
    let lo = (idx.floor() as usize).min(xs.len() - 1);
    let hi = (lo + 1).min(xs.len() - 1);
    let frac = idx - lo as f64;
    xs[lo] as f64 + (xs[hi] - xs[lo]) as f64 * frac
}

pub fn _pokrycie(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)) -> f64 {
    let ix = a.2.min(b.2) - a.0.max(b.0);
    let iy = a.3.min(b.3) - a.1.max(b.1);
    let pole = (a.2 - a.0) * (a.3 - a.1);
    if ix > 0.0 && iy > 0.0 && pole > 0.0 {
        ix * iy / pole
    } else {
        0.0
    }
}

fn unikalne_chwile(vals: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut widziane: HashSet<u64> = HashSet::new();
    let mut out: Vec<f64> = Vec::new();
    for v in vals {
        if widziane.insert(v.to_bits()) {
            out.push(v);
        }
    }
    out.sort_by(|a, b| a.total_cmp(b));
    out
}

pub fn napisy_w_strefach(
    path: &Path,
    w: i64,
    h: i64,
    platform: Option<&str>,
) -> Result<(Vec<String>, Map<String, Value>), BladSkryptu> {
    let strefy = wideo_lib::strefy_ui(w, h, platform);
    if strefy.is_empty() {
        return Ok((Vec::new(), Map::new()));
    }
    let (fw, fh) = _rozmiar(w, h, NAPIS_BOK);
    let sx = w as f64 / fw as f64;
    let sy = h as f64 / fh as f64;
    let vf = format!("fps={},", edytor::py_float_str(NAPIS_HZ));
    let mut pasy: Vec<(f64, f64, f64, f64, f64)> = Vec::new();
    let mut n = 0usize;
    for (i, k) in _klatki(path, fw, fh, &vf, None, None, 36000)?.enumerate() {
        n += 1;
        for (x0, y0, x1, y1) in pasy_tekstu(&k) {
            pasy.push((
                i as f64 / NAPIS_HZ,
                x0 as f64 * sx,
                y0 as f64 * sy,
                x1 as f64 * sx,
                y1 as f64 * sy,
            ));
        }
    }
    let mut met = Map::new();
    met.insert("probek".to_owned(), Value::from(n as i64));
    let chwile_tekstu = unikalne_chwile(pasy.iter().map(|p| p.0));
    met.insert(
        "z_tekstem".to_owned(),
        Value::from(chwile_tekstu.len() as i64),
    );
    if !pasy.is_empty() {
        let y0 = edytor::zaokraglij_do_int(mediana(
            &pasy.iter().map(|p| p.2).collect::<Vec<_>>(),
        ));
        let y1 = edytor::zaokraglij_do_int(mediana(
            &pasy.iter().map(|p| p.4).collect::<Vec<_>>(),
        ));
        met.insert(
            "y".to_owned(),
            Value::Array(vec![Value::from(y0), Value::from(y1)]),
        );
    }
    let mut zgl: Vec<String> = Vec::new();
    for (nr, (nazwa, (zx0, zy0, zx1, zy1))) in strefy.iter().enumerate() {
        let trafione: Vec<&(f64, f64, f64, f64, f64)> = pasy
            .iter()
            .filter(|p| {
                let p = *p;
                _pokrycie((p.1, p.2, p.3, p.4), (*zx0, *zy0, *zx1, *zy1)) >= 0.1
            })
            .collect();
        let chwile = unikalne_chwile(trafione.iter().map(|p| (*p).0));
        if (chwile.len() as f64) < (NAPIS_UDZIAL * n as f64).max(2.0) {
            continue;
        }
        let y0 = edytor::zaokraglij_do_int(mediana(
            &trafione.iter().map(|p| (*p).2).collect::<Vec<_>>(),
        ));
        let y1 = edytor::zaokraglij_do_int(mediana(
            &trafione.iter().map(|p| (*p).4).collect::<Vec<_>>(),
        ));
        let granica = match nr {
            0 => format!("y {}", edytor::zaokraglij_do_int(*zy1)),
            1 => format!("y {}", edytor::zaokraglij_do_int(*zy0)),
            2 => format!("x {}", edytor::zaokraglij_do_int(*zx1)),
            3 => format!("x {}", edytor::zaokraglij_do_int(*zx0)),
            _ => String::new(),
        };
        let s = chwile
            .iter()
            .take(6)
            .map(|t| format!("{:.1}", t))
            .collect::<Vec<_>>()
            .join(", ");
        let ellipsis = if chwile.len() > 6 { " …" } else { "" };
        let plat = platform.filter(|p| !p.is_empty()).unwrap_or("tiktok");
        zgl.push(format!(
            "napis w strefie interfejsu {plat} ({nazwa}): tekst na y {y0}–{y1} px, granica strefy {granica} px, w {} z {n} próbek (s: {s}{ellipsis}); napisy nad strefą dają `ciecie.py projekt --napisy` i `napisy.py --wypal`",
            chwile.len()
        ));
    }
    Ok((zgl, met))
}

/// Nazwa z zlecenia; port `napisy_w_strefach`.
pub fn napisy_pod_ui(
    path: &Path,
    w: i64,
    h: i64,
    platform: Option<&str>,
) -> Result<(Vec<String>, Map<String, Value>), BladSkryptu> {
    napisy_w_strefach(path, w, h, platform)
}

// ---------------------------------------------------------------- check i CLI

#[allow(clippy::too_many_arguments)]
pub fn check(
    path: &Path,
    platform: Option<&str>,
    fmt: Option<&str>,
    voiced: bool,
    arkusz: Option<&Path>,
    z_kodu: bool,
    petla: bool,
    ciecia: &[(f64, f64)],
    nagranie: bool,
) -> Result<Value, BladSkryptu> {
    let mut errors: Vec<String> = Vec::new();
    let mut warns: Vec<String> = Vec::new();
    let info = wideo_lib::probe(path).map_err(ff)?;
    let v = info.get("video").cloned().unwrap_or(Value::Null);
    let a = info.get("audio").cloned().unwrap_or(Value::Null);
    let dur = info.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    if !fjson::prawdziwa(&v) {
        let mut m = Map::new();
        m.insert("plik".to_owned(), Value::String(edytor::as_posix(path)));
        m.insert("ok".to_owned(), Value::Bool(false));
        m.insert(
            "bledy".to_owned(),
            Value::Array(vec![Value::String("brak ścieżki wideo".to_owned())]),
        );
        m.insert("ostrzezenia".to_owned(), Value::Array(Vec::new()));
        return Ok(Value::Object(m));
    }
    let mut fmt_own = fmt.filter(|s| !s.is_empty()).map(str::to_owned);
    if let Some(pl) = platform.filter(|s| !s.is_empty()) {
        let (pf, max_s, (lo, hi)) =
            platforma(pl).ok_or_else(|| traceback("KeyError", format!("'{pl}'")))?;
        if fmt_own.is_none() {
            fmt_own = Some(pf.to_owned());
        }
        if dur > max_s as f64 {
            errors.push(format!("{pl}: {:.1} s > limit {max_s} s", dur));
        } else if !(dur >= lo as f64 && dur <= hi as f64) {
            warns.push(format!(
                "{pl}: {:.1} s poza zalecanym zakresem {lo}–{hi} s",
                dur
            ));
        }
    }
    if let Some(f) = fmt_own.as_deref() {
        let (tw, th) = wideo_lib::parse_format(f)?;
        let vw = crate::int_z_value(v.get("width"));
        let vh = crate::int_z_value(v.get("height"));
        if (vw, vh) != (tw, th) {
            if vw * th == vh * tw {
                warns.push(format!(
                    "rozdzielczość {vw}×{vh} (proporcje dobre, docelowo {tw}×{th})"
                ));
            } else {
                errors.push(format!(
                    "rozdzielczość {vw}×{vh}, format {f} wymaga {tw}×{th}"
                ));
            }
        }
    }
    let codec = v.get("codec").cloned().unwrap_or(Value::Null);
    if codec.as_str() != Some("h264") {
        errors.push(format!(
            "kodek wideo {} (platformy: H.264)",
            fjson::tekst_pythona(&codec)
        ));
    }
    if v.get("pix_fmt").and_then(Value::as_str) != Some("yuv420p") {
        errors.push(format!(
            "pix_fmt {} (wymagane yuv420p, inaczej część telefonów nie odtworzy)",
            tekst_wart(v.get("pix_fmt"))
        ));
    }
    if let Some(h) = v.get("hdr").filter(|x| fjson::prawdziwa(x)) {
        errors.push(format!(
            "film w HDR ({}): platformy i telefony pokażą go inaczej niż w podglądzie; przelicz na zwykły obraz (eksport edytora HQ, projekt.py render, montaz.py robią to same)",
            fjson::tekst_pythona(h)
        ));
    }
    let fps_val = v.get("fps").cloned().unwrap_or(Value::Null);
    let fps_num = fps_val.as_f64().unwrap_or(0.0);
    let fps_ef = if fps_num == 0.0 { 0.0 } else { fps_num };
    if !(fps_ef >= 23.9 && fps_ef <= 60.1) {
        warns.push(format!(
            "fps {} (zalecane 24–60, standard 30)",
            fjson::tekst_pythona(&fps_val)
        ));
    }
    let ma_audio = fjson::prawdziwa(&a);
    if !ma_audio {
        let msg = "brak ścieżki audio (platformy wyciszają albo odrzucają)".to_owned();
        if voiced {
            errors.push(msg);
        } else {
            warns.push(msg);
        }
    } else if a.get("codec").and_then(Value::as_str) != Some("aac") {
        warns.push(format!(
            "kodek audio {} (zalecany AAC)",
            tekst_wart(a.get("codec"))
        ));
    }
    let suf = edytor::sufiks_sciezki(path).to_lowercase();
    if [".mp4", ".mov", ".m4v"].contains(&suf.as_str()) && !moov_first(path)? {
        warns.push("brak faststart (moov na końcu): dodaj -movflags +faststart".to_owned());
    }
    let an = analyze(path, ma_audio)?;
    if ma_audio && let Some(lufs) = an.lufs {
        if !(lufs >= LUFS_OK.0 && lufs <= LUFS_OK.1) {
            let msg = format!(
                "głośność {} LUFS (cel −14, zakres {}…{}): montaz.py glosnosc",
                edytor::py_float_str(lufs),
                edytor::py_float_str(LUFS_OK.0),
                edytor::py_float_str(LUFS_OK.1)
            );
            if lufs < -20.0 || lufs > -10.0 {
                errors.push(msg);
            } else {
                warns.push(msg);
            }
        }
        if let Some(tp) = an.true_peak
            && tp > TRUE_PEAK_MAX
        {
            warns.push(format!(
                "true peak {} dBFS > {} (przester na telefonie)",
                edytor::py_float_str(tp),
                edytor::py_float_str(TRUE_PEAK_MAX)
            ));
        }
        if let Some(lra) = an.lra
            && lra > LRA_MAX
            && dur >= 10.0
        {
            warns.push(format!(
                "rozpiętość głośności {} LU > {} (cel 4–10): ciche i głośne części do wyrównania (głośność ścieżek, montaz.py glosnosc)",
                edytor::py_float_str(lra),
                edytor::py_g(LRA_MAX)
            ));
        }
    }
    for (s, e) in &an.czarne {
        if *s < 0.3 {
            errors.push(format!(
                "czarny początek {:.1}–{:.1} s: pierwsza klatka to miniatura i hook",
                s, e
            ));
        } else if *e - *s >= 0.8 && *e < dur - 0.3 {
            warns.push(format!("czarne klatki {:.1}–{:.1} s", s, e));
        }
    }
    for (s, e) in &an.zamrozone {
        let do_ = match e {
            Some(x) if *x != 0.0 => format!(" do {:.1} s", x),
            _ => String::new(),
        };
        warns.push(format!(
            "zamrożony obraz od {:.1} s{} (statyczna scena > 2 s nuży)",
            s, do_
        ));
    }
    let mut klatki = Map::new();
    let mut kolory = Map::new();
    let mut napisy = Map::new();
    if numpy_jest() {
        let w = crate::int_z_value(v.get("width"));
        let h = crate::int_z_value(v.get("height"));
        let fps = if fps_num != 0.0 { fps_num } else { 30.0 };
        let (e_, w_, m) =
            kontrola_klatek(path, w, h, fps, dur, z_kodu, petla, ciecia, nagranie)?;
        errors.extend(e_);
        warns.extend(w_);
        klatki = m;
        let (e_, w_, m) = kontrola_koloru(path, dur, ciecia)?;
        errors.extend(e_);
        warns.extend(w_);
        kolory = m;
        let (zgl, m) = napisy_w_strefach(path, w, h, platform)?;
        if platform.filter(|s| !s.is_empty()).is_some() {
            errors.extend(zgl);
        } else {
            warns.extend(zgl);
        }
        napisy = m;
    } else {
        let (frames, fps) = gray_frames(path, 36000)?;
        let pops = single_frame_pops(&frames, fps);
        if !pops.is_empty() {
            let shown = format!(
                "{}{}",
                pops.iter()
                    .take(8)
                    .map(|t| format!("{:.2}", t))
                    .collect::<Vec<_>>()
                    .join(", "),
                if pops.len() > 8 { " …" } else { "" }
            );
            let msg = format!(
                "pojedyncze klatki inne niż sąsiednie ({}×, s: {shown}): obejrzyj `html_wideo.py klatki --czasy` wokół tych chwil",
                pops.len()
            );
            if pops.len() > 3 {
                errors.push(msg);
            } else {
                warns.push(msg);
            }
        }
        warns.push(
            "kontrola klatek (skoki, zamrożenia, duchy, drgania, pasy, szew pętli) pominięta: ten Python nie ma numpy; uruchom qa_wideo.py wprost z Pythonem narzędzi (JARVO_TOOLS_PYTHON)"
                .to_owned(),
        );
    }
    if voiced {
        for (s, e) in &an.cisze {
            let koniec = match e {
                Some(x) if *x != 0.0 => *x,
                _ => dur,
            };
            if koniec - *s >= 2.0 {
                warns.push(format!(
                    "cisza {:.1}–{:.1} s w filmie z lektorem",
                    s, koniec
                ));
            }
        }
    }
    let (e_, w_) = projekt_z_kodu(path, dur, z_kodu)?;
    errors.extend(e_);
    warns.extend(w_);
    let mut met = Map::new();
    met.insert(
        "sek".to_owned(),
        f64_value(edytor::zaokraglij(dur, 2)),
    );
    met.insert(
        "rozdzielczosc".to_owned(),
        Value::String(format!(
            "{}x{}",
            tekst_wart(v.get("width")),
            tekst_wart(v.get("height"))
        )),
    );
    met.insert("fps".to_owned(), fps_val.clone());
    met.insert(
        "wideo".to_owned(),
        v.get("codec").cloned().unwrap_or(Value::Null),
    );
    met.insert(
        "audio".to_owned(),
        if ma_audio {
            a.get("codec").cloned().unwrap_or(Value::Null)
        } else {
            Value::Null
        },
    );
    let size = info.get("size").and_then(Value::as_f64).unwrap_or(0.0);
    met.insert(
        "mb".to_owned(),
        f64_value(edytor::zaokraglij(size / 1048576.0, 2)),
    );
    met.insert(
        "lufs".to_owned(),
        an.lufs.map(f64_value).unwrap_or(Value::Null),
    );
    met.insert(
        "true_peak".to_owned(),
        an.true_peak.map(f64_value).unwrap_or(Value::Null),
    );
    met.insert(
        "lra".to_owned(),
        an.lra.map(f64_value).unwrap_or(Value::Null),
    );
    if !klatki.is_empty() {
        met.insert("klatki".to_owned(), Value::Object(klatki));
    }
    if !kolory.is_empty() {
        met.insert("kolor".to_owned(), Value::Object(kolory));
    }
    if !napisy.is_empty() {
        met.insert("napisy".to_owned(), Value::Object(napisy));
    }
    let mut res = Map::new();
    res.insert("plik".to_owned(), Value::String(edytor::as_posix(path)));
    res.insert("ok".to_owned(), Value::Bool(errors.is_empty()));
    res.insert(
        "bledy".to_owned(),
        Value::Array(errors.iter().cloned().map(Value::String).collect()),
    );
    res.insert(
        "ostrzezenia".to_owned(),
        Value::Array(warns.iter().cloned().map(Value::String).collect()),
    );
    res.insert("metryki".to_owned(), Value::Object(met));
    if let Some(ark) = arkusz {
        let w = crate::int_z_value(v.get("width"));
        let h = crate::int_z_value(v.get("height"));
        let p = sheet(path, dur, w, h, ark, true, platform)?;
        res.insert("arkusz".to_owned(), Value::String(edytor::tekst_sciezki(&p)));
    }
    Ok(Value::Object(res))
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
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
    let platforma_arg = pola
        .get("platforma")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let format_arg = pola.get("format").and_then(Value::as_str).map(str::to_owned);
    let lektor = pola.get("lektor").is_some_and(fjson::prawdziwa);
    let z_kodu = pola.get("z_kodu").is_some_and(fjson::prawdziwa);
    let petla = pola.get("petla").is_some_and(fjson::prawdziwa);
    let nagranie = pola.get("nagranie").is_some_and(fjson::prawdziwa);
    let ciecia_arg = pola.get("ciecia").and_then(Value::as_str).map(str::to_owned);
    let arkusz_arg = pola
        .get("arkusz")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let json = pola.get("json").is_some_and(fjson::prawdziwa);
    let kontrola_arg = pola
        .get("kontrola")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    wideo_lib::need("ffmpeg")?;
    wymagaj_numpy("qa_wideo.py");
    let ciecia = ciecia_z_argumentu(ciecia_arg.as_deref())?;
    let mut results: Vec<Value> = Vec::new();
    for f in &pliki {
        let p = system::pathlib(OsStr::new(f.as_str()));
        let ark = if let Some(a) = arkusz_arg.as_deref() {
            let mut pth = PathBuf::from(a);
            if pliki.len() > 1 {
                let stem = edytor::rdzen_sciezki(&system::pathlib(OsStr::new(f.as_str())));
                pth = pth.join(format!("qa-{stem}.jpg"));
            }
            Some(pth)
        } else {
            None
        };
        results.push(check(
            &p,
            platforma_arg.as_deref(),
            format_arg.as_deref(),
            lektor,
            ark.as_deref(),
            z_kodu,
            petla,
            &ciecia,
            nagranie,
        )?);
    }
    if let Some(k) = kontrola_arg.as_deref() {
        let wartosc = if results.len() > 1 {
            Value::Array(results.clone())
        } else {
            results.first().cloned().unwrap_or(Value::Null)
        };
        wideo_lib::dopisz_kontrole(&system::pathlib(OsStr::new(k)), "qa", &wartosc)?;
    }
    let wynik = if results.len() > 1 {
        Value::Array(results.clone())
    } else {
        results.first().cloned().unwrap_or(Value::Null)
    };
    if json {
        println!("{}", fjson::dumps(&wynik, false, false, Some(1)));
    } else {
        for r in &results {
            let ok = r.get("ok").is_some_and(fjson::prawdziwa);
            let plik = r.get("plik").and_then(Value::as_str).unwrap_or("");
            let met = r
                .get("metryki")
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new()));
            println!(
                "{} {}  {}",
                if ok { "✓" } else { "✗" },
                plik,
                fjson::dumps(&met, false, false, None)
            );
            if let Some(bledy) = r.get("bledy").and_then(Value::as_array) {
                for e in bledy {
                    println!("   ✗ {}", e.as_str().unwrap_or(""));
                }
            }
            if let Some(ostrz) = r.get("ostrzezenia").and_then(Value::as_array) {
                for w in ostrz {
                    println!("   ! {}", w.as_str().unwrap_or(""));
                }
            }
            if let Some(a) = r.get("arkusz").and_then(Value::as_str) {
                println!("   arkusz: {a}");
            }
        }
    }
    Ok(if results
        .iter()
        .all(|r| r.get("ok").is_some_and(fjson::prawdziwa))
    {
        0
    } else {
        1
    })
}

/// Uruchamia `qa_wideo.py` z argumentami `argv` (bez nazwy skryptu).
pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
