//! `kadry.py`: klatki do oceny okiem (vision_analyze) i cięcia ujęć — arkusz klatek z klipów, zmiany scen,
//! film-wzór (arkusze, cięcia, rytm, rozbiór ruchu) i pakiet `obejrzyj` dla gotowego filmu.
//!
//! Port 1:1 bez Pythona, PyO3 i numpy: klatki i arkusze rysowane są natywnie na surowym RGB, napisy przez
//! `ffmpeg drawtext`, JPEG przez ffmpeg.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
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
use crate::film::arkusz::zawijaj;
use crate::krytyka::{self, KatalogTymczasowyGuard, RgbImage, TekstRys};
use crate::qa_wideo;
use crate::rytm;
use crate::wideo_lib as wl;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/kadry.json")).expect("schemat kadry.json"));
static RE_PTS_TIME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"pts_time:([\d.]+)").expect("wzorzec pts_time"));
static RE_KLATKI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^klatki-\d+\.jpg$").expect("wzorzec klatki-N.jpg"));
static RE_KONIEC_ZDANIA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[.!?…]$").expect("wzorzec końca zdania"));

pub const PROG_PRZEJSCIA: f64 = 5.0;
pub const PRZERWA_KLATEK: i64 = 12;
pub const BEZ_ZMIAN: f64 = 0.5;
pub const PROG_RUCHU: i64 = 25;
pub const NA_ARKUSZ: usize = 16;
pub const OBEJRZYJ_ZAPAS: f64 = 0.5;
pub const PAUZA_LINII: f64 = 0.7;
pub const SLOW_W_LINII: usize = 12;
pub const OBEJRZYJ_KROKI: [i64; 8] = [1, 2, 3, 5, 10, 15, 30, 60];

const OBEJRZYJ_RADA: &str = "każdy arkusz przez vision_analyze obok transkrypcji: czy obraz pasuje do słów w tej chwili, hook w pierwszej klatce, napis albo logo w czerwonej ramce strefy bezpiecznej (9:16), czarna, pusta albo zamrożona klatka, tekst urwany na cięciu, ujęcie za krótkie albo za długie; błędy z `qa` poprawiasz przed oceną";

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

fn blad_sys(e: std::io::Error, p: &Path) -> BladSkryptu {
    BladSkryptu::from(Blad::systemu(e, p))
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

fn sort_float(v: &mut [f64]) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
}

fn rgb(hex: u32) -> [u8; 3] {
    [
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
    ]
}

fn pl(x: f64, miejsc: usize) -> String {
    format!("{:.*}", miejsc, x).replace('.', ",")
}

fn liczba_lub(v: &Map<String, Value>, klucz: &str, dom: f64) -> f64 {
    match v.get(klucz) {
        Some(Value::Number(n)) => n.as_f64().filter(|x| *x != 0.0).unwrap_or(dom),
        _ => dom,
    }
}

fn lista_int_repr(v: Option<&Value>) -> String {
    match v {
        Some(Value::Array(a)) => {
            let czesci: Vec<String> = a
                .iter()
                .map(|x| match x {
                    Value::Number(n) => n.to_string(),
                    inne => str_py(inne),
                })
                .collect();
            format!("[{}]", czesci.join(", "))
        }
        _ => "[]".to_owned(),
    }
}

fn str_py(v: &Value) -> String {
    fjson::tekst_pythona(v)
}

fn podpis(
    teksty: &mut Vec<TekstRys>,
    x: f64,
    y: f64,
    tekst: String,
    rozmiar: i64,
    gruby: bool,
    kolor: [u8; 3],
    tlo: [u8; 3],
    marg: (i64, i64),
) {
    teksty.push(TekstRys {
        x,
        y,
        tekst,
        rozmiar,
        gruby,
        kolor,
        tlo: Some((tlo, marg.0, marg.1)),
    });
}

// ---------------------------------------------------------------- arkusz klatek z klipów

fn contact_rows(
    videos: &[Path],
    per: i64,
    out: &Path,
    cell_w: i64,
) -> Result<PathBuf, BladSkryptu> {
    let tmp = KatalogTymczasowyGuard::nowy("jarvo-kadry-")?;
    let mut n = 0usize;
    for (vi, video) in videos.iter().enumerate() {
        let info = wl::probe(video).map_err(ff_err)?;
        let v: Map<String, Value> = info
            .get("video")
            .filter(|x| fjson::prawdziwa(x))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let ratio = liczba_lub(&v, "height", 9.0) / liczba_lub(&v, "width", 16.0);
        let cell_h = wl::even((cell_w as f64 * ratio).min(cell_w as f64 * 1.8));
        let dur = info
            .get("duration")
            .and_then(Value::as_f64)
            .filter(|x| *x != 0.0)
            .unwrap_or(1.0);
        let times: Vec<f64> = if wl::is_image(video) {
            vec![0.2]
        } else {
            (0..per)
                .map(|k| dur * (k as f64 + 0.5) / per as f64)
                .collect()
        };
        for k in 0..per {
            let t = times[(k as usize).min(times.len() - 1)];
            let label = format!("{}.{} {:.1}s", vi + 1, k + 1, t);
            let sdr = v.get("sdr").and_then(Value::as_str).unwrap_or("");
            let sdr_czesc = if sdr.is_empty() {
                String::new()
            } else {
                format!("{sdr},")
            };
            let base = format!(
                "scale={cell_w}:{cell_h}:force_original_aspect_ratio=decrease,{sdr_czesc}pad={cell_w}:{}:(ow-iw)/2:(oh-ih)/2:color=0x15171C",
                wl::even(cell_w as f64 * 1.8)
            );
            let cell = tmp.sciezka.join(format!("c{n:03}.png"));
            let mut seek: Vec<String> = Vec::new();
            if !wl::is_image(video) {
                seek.push("-ss".to_owned());
                seek.push(format!("{t:.2}"));
            }
            let mut args: Vec<String> = vec!["ffmpeg".to_owned(), "-y".to_owned()];
            args.extend(seek.clone());
            args.push("-i".to_owned());
            args.push(edytor::tekst_sciezki(video));
            args.push("-frames:v".to_owned());
            args.push("1".to_owned());
            args.push("-vf".to_owned());
            args.push(format!(
                "{base},drawtext=text='{label}'{}:x=6:y=6:fontsize=16:fontcolor=white:box=1:boxcolor=0xD62D20:boxborderw=4",
                wl::drawtext_kroj()
            ));
            args.push(edytor::tekst_sciezki(&cell));
            match wl::run(&args, None, true) {
                Ok(_) => {}
                Err(Blad::Komunikat {
                    rodzaj: Rodzaj::Runtime,
                    ..
                }) => {
                    let mut args2: Vec<String> = vec!["ffmpeg".to_owned(), "-y".to_owned()];
                    args2.extend(seek);
                    args2.push("-i".to_owned());
                    args2.push(edytor::tekst_sciezki(video));
                    args2.push("-frames:v".to_owned());
                    args2.push("1".to_owned());
                    args2.push("-vf".to_owned());
                    args2.push(base.clone());
                    args2.push(edytor::tekst_sciezki(&cell));
                    wl::run(&args2, None, true).map_err(ff_err)?;
                }
                Err(e) => return Err(BladSkryptu::from(e)),
            }
            n += 1;
        }
    }
    if let Some(par) = out.parent()
        && !par.as_os_str().is_empty()
    {
        fs::create_dir_all(par).map_err(|e| blad_sys(e, par))?;
    }
    let args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-y".to_owned(),
        "-framerate".to_owned(),
        "1".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(&tmp.sciezka.join("c%03d.png")),
        "-vf".to_owned(),
        format!("tile={per}x{}:padding=4:color=0x0B0D12", videos.len()),
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-q:v".to_owned(),
        "3".to_owned(),
        edytor::tekst_sciezki(out),
    ];
    wl::run(&args, None, true).map_err(ff_err)?;
    Ok(out.to_path_buf())
}

fn scene_changes(video: &Path, threshold: f64) -> Result<Vec<f64>, BladSkryptu> {
    let vf = format!("select='gt(scene,{})',showinfo", py_float(threshold));
    let args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(video),
        "-an".to_owned(),
        "-vf".to_owned(),
        vf,
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ];
    let out = Command::new(&args[0])
        .args(&args[1..])
        .output()
        .map_err(|e| blad_sys(e, Path::new(&args[0])))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut cuts = Vec::new();
    for m in RE_PTS_TIME.captures_iter(&stderr) {
        if let Some(x) = m.get(1)
            && let Ok(v) = x.as_str().parse::<f64>()
        {
            cuts.push(edytor::zaokraglij(v, 2));
        }
    }
    Ok(cuts)
}

// ---------------------------------------------------------------- rozbiór ruchu i siatka

fn starty_przejsc(roznice: &[f64], prog: f64, przerwa: i64) -> Vec<i64> {
    let mut starty: Vec<i64> = Vec::new();
    for i in 1..roznice.len() {
        if roznice[i] > prog
            && roznice[i - 1] <= prog
            && starty
                .last()
                .is_none_or(|&last| i as i64 - last > przerwa)
        {
            starty.push(i as i64);
        }
    }
    starty
}

fn szukaj(
    pkt: &[f64],
    krok_od: f64,
    krok_do: f64,
    tolerancja: f64,
    udzial: f64,
) -> Option<(f64, Vec<i64>, Vec<bool>)> {
    let n = pkt.len() as f64;
    let wymagane = udzial * n;
    if krok_do < krok_od {
        return None;
    }
    let j_max = edytor::zaokraglij_do_int((krok_do - 4.0) / 0.01);
    let j_min = ((edytor::zaokraglij((krok_od - 4.0) / 0.01, 6)).ceil() as i64).max(0);
    for j in (j_min..=j_max).rev() {
        let krok = 4.0 + j as f64 * 0.01;
        let mut najl: Option<(i64, f64)> = None;
        for &t0 in pkt.iter().take(3) {
            let mut ile = 0i64;
            for &x in pkt {
                let kk = edytor::zaokraglij_do_int((x - t0) / krok);
                if (x - (t0 + kk as f64 * krok)).abs() <= tolerancja {
                    ile += 1;
                }
            }
            if ile as f64 >= wymagane && najl.is_none_or(|(i, _)| ile > i) {
                najl = Some((ile, t0));
            }
        }
        if let Some((_, t0)) = najl {
            let k: Vec<i64> = pkt
                .iter()
                .map(|&x| edytor::zaokraglij_do_int((x - t0) / krok))
                .collect();
            let wew: Vec<bool> = pkt
                .iter()
                .zip(k.iter())
                .map(|(&x, &kk)| (x - (t0 + kk as f64 * krok)).abs() <= tolerancja)
                .collect();
            return Some((krok, k, wew));
        }
    }
    None
}

struct PyRandom {
    mt: [u32; 624],
    index: usize,
}

impl PyRandom {
    fn new(seed: i128) -> Self {
        let mut r = PyRandom {
            mt: [0u32; 624],
            index: 624,
        };
        let mut n = seed.unsigned_abs();
        let mut key: Vec<u32> = Vec::new();
        if n == 0 {
            key.push(0);
        } else {
            while n > 0 {
                key.push((n & 0xffff_ffff) as u32);
                n >>= 32;
            }
        }
        r.init_by_array(&key);
        r
    }

    fn init_genrand(&mut self, s: u32) {
        self.mt[0] = s;
        for i in 1..624 {
            let prev = self.mt[i - 1];
            self.mt[i] = 1812433253u32
                .wrapping_mul(prev ^ (prev >> 30))
                .wrapping_add(i as u32);
        }
    }

    fn init_by_array(&mut self, key: &[u32]) {
        self.init_genrand(19650218);
        let mut i = 1usize;
        let mut j = 0usize;
        let mut k = 624usize.max(key.len());
        while k > 0 {
            let prev = self.mt[i - 1];
            self.mt[i] = (self.mt[i] ^ (prev ^ (prev >> 30)).wrapping_mul(1664525))
                .wrapping_add(key[j])
                .wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= 624 {
                self.mt[0] = self.mt[623];
                i = 1;
            }
            if j >= key.len() {
                j = 0;
            }
            k -= 1;
        }
        let mut k = 623usize;
        while k > 0 {
            let prev = self.mt[i - 1];
            self.mt[i] = (self.mt[i] ^ (prev ^ (prev >> 30)).wrapping_mul(1566083941))
                .wrapping_sub(i as u32);
            i += 1;
            if i >= 624 {
                self.mt[0] = self.mt[623];
                i = 1;
            }
            k -= 1;
        }
        self.mt[0] = 0x80000000;
    }

    fn gen_u32(&mut self) -> u32 {
        if self.index >= 624 {
            for k in 0..624 {
                let y = (self.mt[k] & 0x80000000) | (self.mt[(k + 1) % 624] & 0x7fffffff);
                self.mt[k] = self.mt[(k + 397) % 624]
                    ^ (y >> 1)
                    ^ if y & 1 != 0 { 0x9908b0df } else { 0 };
            }
            self.index = 0;
        }
        let mut y = self.mt[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c5680;
        y ^= (y << 15) & 0xefc60000;
        y ^= y >> 18;
        y
    }

    fn getrandbits(&mut self, k: u32) -> u64 {
        if k == 0 {
            return 0;
        }
        if k <= 32 {
            return (self.gen_u32() >> (32 - k)) as u64;
        }
        let words = (k - 1) / 32 + 1;
        let mut res: u128 = 0;
        let mut shift = 0u32;
        for i in 0..words {
            let mut v = self.gen_u32() as u128;
            if i == words - 1 && k % 32 != 0 {
                v >>= 32 - (k % 32);
            }
            res |= v << shift;
            shift += 32;
        }
        res as u64
    }

    fn randbelow(&mut self, n: u64) -> u64 {
        if n == 0 {
            return 0;
        }
        let k = 64 - n.leading_zeros();
        let mut r = self.getrandbits(k);
        while r >= n {
            r = self.getrandbits(k);
        }
        r
    }

    fn randint(&mut self, a: i64, b: i64) -> i64 {
        let width = (b as i128 - a as i128 + 1) as u64;
        a + self.randbelow(width) as i64
    }
}

fn losowe_starty(los: &mut PyRandom, n: usize, od: i64, do_: i64, przerwa: i64) -> Vec<f64> {
    let mut przerwa = przerwa;
    let mut luz = do_ - od - (n as i64 - 1) * (przerwa + 1);
    if luz < 0 {
        przerwa = 0;
        luz = (do_ - od - (n as i64 - 1)).max(0);
    }
    let mut xs: Vec<i64> = (0..n).map(|_| los.randint(0, luz)).collect();
    xs.sort_unstable();
    xs.iter()
        .enumerate()
        .map(|(i, &x)| (od + x + i as i64 * (przerwa + 1)) as f64)
        .collect()
}

fn siatka(starty: &[i64], fps: f64, bpm_muzyki: Option<f64>) -> Option<Value> {
    let tolerancja = 1.5f64;
    let udzial = 0.8f64;
    let krok_min = 4.0f64;
    let przerwa = PRZERWA_KLATEK;
    let proby = 40usize;
    if starty.len() < 4 {
        return None;
    }
    let pkt: Vec<f64> = starty.iter().map(|&x| x as f64).collect();
    let maks = pkt
        .windows(2)
        .map(|w| w[1] - w[0])
        .fold(f64::NEG_INFINITY, f64::max);
    let (krok_szukany, k, wew) = szukaj(&pkt, krok_min, maks, tolerancja, udzial)?;
    let xs: Vec<f64> = k
        .iter()
        .zip(wew.iter())
        .filter(|(_, w)| **w)
        .map(|(kk, _)| *kk as f64)
        .collect();
    let ys: Vec<f64> = pkt
        .iter()
        .zip(wew.iter())
        .filter(|(_, w)| **w)
        .map(|(x, _)| *x)
        .collect();
    let mx = xs.iter().sum::<f64>() / xs.len() as f64;
    let my = ys.iter().sum::<f64>() / ys.len() as f64;
    let sxx = xs.iter().map(|x| (x - mx).powi(2)).sum::<f64>();
    let krok = if sxx != 0.0 {
        xs.iter()
            .zip(ys.iter())
            .map(|(x, y)| (x - mx) * (y - my))
            .sum::<f64>()
            / sxx
    } else {
        krok_szukany
    };
    let mut t0 = my - krok * mx;
    let kmin = *k.iter().min().unwrap_or(&0);
    let k: Vec<i64> = k.iter().map(|kk| *kk - kmin).collect();
    t0 += kmin as f64 * krok;
    let blad = xs
        .iter()
        .zip(ys.iter())
        .map(|(&x, &y)| (y - (t0 + (x - kmin as f64) * krok)).abs())
        .fold(0.0f64, f64::max);
    let przypadek = if (2.0 * tolerancja + 1.0) / krok_szukany >= 0.5 {
        1.0f64
    } else {
        let seed = pkt.len() as i128 * 1_000_003 + (pkt.iter().sum::<f64>() as i128);
        let mut los = PyRandom::new(seed);
        let mut trafione = 0usize;
        for _ in 0..proby {
            let lp = losowe_starty(
                &mut los,
                pkt.len(),
                pkt[0] as i64,
                pkt[pkt.len() - 1] as i64,
                przerwa,
            );
            let lmaks = lp
                .windows(2)
                .map(|w| w[1] - w[0])
                .fold(f64::NEG_INFINITY, f64::max);
            if szukaj(&lp, krok_szukany * 0.98, lmaks, tolerancja, udzial).is_some() {
                trafione += 1;
            }
        }
        trafione as f64 / proby as f64
    };
    let odcinki_krokach: Vec<i64> = k.windows(2).map(|w| w[1] - w[0]).collect();
    let odstajace: Vec<i64> = wew
        .iter()
        .enumerate()
        .filter(|(_, w)| !**w)
        .map(|(i, _)| i as i64)
        .collect();
    let bpm_osemka = edytor::zaokraglij(60.0 * fps / krok / 2.0, 2);
    let bpm_cwierc = edytor::zaokraglij(60.0 * fps / krok, 2);
    let mut wynik = Map::new();
    wynik.insert("t0_klatka".to_owned(), f64_value(edytor::zaokraglij(t0, 2)));
    wynik.insert(
        "t0_s".to_owned(),
        f64_value(edytor::zaokraglij(t0 / fps, 3)),
    );
    wynik.insert(
        "krok_klatek".to_owned(),
        f64_value(edytor::zaokraglij(krok, 3)),
    );
    wynik.insert(
        "krok_s".to_owned(),
        f64_value(edytor::zaokraglij(krok / fps, 4)),
    );
    wynik.insert(
        "max_blad_klatek".to_owned(),
        f64_value(edytor::zaokraglij(blad, 2)),
    );
    wynik.insert(
        "jednostki".to_owned(),
        Value::Array(k.iter().map(|&x| Value::Number(Number::from(x))).collect()),
    );
    wynik.insert(
        "odcinki_w_krokach".to_owned(),
        Value::Array(
            odcinki_krokach
                .iter()
                .map(|&x| Value::Number(Number::from(x)))
                .collect(),
        ),
    );
    wynik.insert(
        "odstajace".to_owned(),
        Value::Array(
            odstajace
                .iter()
                .map(|&x| Value::Number(Number::from(x)))
                .collect(),
        ),
    );
    wynik.insert("bpm_gdy_osemka".to_owned(), f64_value(bpm_osemka));
    wynik.insert("bpm_gdy_cwiercnuta".to_owned(), f64_value(bpm_cwierc));
    wynik.insert(
        "przypadek".to_owned(),
        f64_value(edytor::zaokraglij(przypadek, 3)),
    );
    wynik.insert("pewna".to_owned(), Value::Bool(przypadek <= 0.05));
    if let Some(bpm_m) = bpm_muzyki.filter(|b| *b != 0.0) {
        let opcje = [
            ("ósemka", bpm_osemka),
            ("ćwierćnuta", bpm_cwierc),
            ("pół taktu", bpm_cwierc * 2.0),
            ("szesnastka", bpm_osemka / 2.0),
        ];
        let mut znaleziono = false;
        for (nazwa, bpm) in opcje {
            if (bpm - bpm_m).abs() <= 0.02 * bpm_m {
                wynik.insert(
                    "krok_w_muzyce".to_owned(),
                    Value::String(format!("{nazwa} przy {} BPM", edytor::py_g(bpm_m))),
                );
                wynik.insert("pewna".to_owned(), Value::Bool(true));
                znaleziono = true;
                break;
            }
        }
        if !znaleziono {
            wynik.insert("krok_w_muzyce".to_owned(), Value::Null);
        }
    }
    Some(Value::Object(wynik))
}

fn rozmiar_analizy(w: i64, h: i64, dluzszy: i64) -> (i64, i64) {
    if w >= h {
        (dluzszy, wl::even(dluzszy as f64 * h as f64 / w as f64))
    } else {
        (wl::even(dluzszy as f64 * w as f64 / h as f64), dluzszy)
    }
}

struct Strumien {
    child: Child,
    stdout: Option<ChildStdout>,
    n: usize,
}

impl Strumien {
    fn nowy(video: &Path, w: i64, h: i64, sdr: &str, szary: bool) -> Result<Self, BladSkryptu> {
        let vf = wl::z_sdr(&format!("scale={w}:{h}"), sdr);
        let pix = if szary { "gray" } else { "rgb24" };
        let sciezka_video = edytor::tekst_sciezki(video);
        let mut child = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-nostdin",
                "-i",
                sciezka_video.as_str(),
                "-vf",
                vf.as_str(),
                "-f",
                "rawvideo",
                "-pix_fmt",
                pix,
                "-",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| blad_sys(e, Path::new("ffmpeg")))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| traceback("OSError", "brak strumienia klatek"))?;
        let n = (w as usize) * (h as usize) * if szary { 1 } else { 3 };
        Ok(Strumien {
            child,
            stdout: Some(stdout),
            n,
        })
    }

    fn nastepna(&mut self) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; self.n];
        let mut filled = 0usize;
        while filled < self.n {
            let Some(stdout) = self.stdout.as_mut() else {
                return None;
            };
            match stdout.read(&mut buf[filled..]) {
                Ok(0) => return None,
                Ok(k) => filled += k,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return None,
            }
        }
        Some(buf)
    }
}

impl Drop for Strumien {
    fn drop(&mut self) {
        self.stdout.take();
        let _ = self.child.wait();
    }
}

fn arkusz_klatek(
    obrazy: &[RgbImage],
    out_dir: &Path,
    nazwa: &str,
    kolumny: usize,
    tmp: &KatalogTymczasowyGuard,
    licznik: &mut usize,
) -> Result<Vec<String>, BladSkryptu> {
    let mut pliki = Vec::new();
    for (nr, part) in obrazy.chunks(NA_ARKUSZ).enumerate() {
        let cw = part[0].w;
        let ch = part[0].h;
        let cols = kolumny.min(part.len());
        let rows = (part.len() + kolumny - 1) / kolumny;
        let mut canvas = RgbImage::nowy(cols * cw, rows * ch, [0x0b, 0x0d, 0x12]);
        for (i, im) in part.iter().enumerate() {
            let x = ((i % kolumny) * cw) as i64;
            let y = ((i / kolumny) * ch) as i64;
            canvas.wklej(im, x, y);
        }
        let dest = out_dir.join(format!("{nazwa}-{}.jpg", nr + 1));
        krytyka::zapisz_jpeg(&canvas, &dest, &[], 85, tmp, licznik)?;
        pliki.push(edytor::tekst_sciezki(&dest));
    }
    Ok(pliki)
}

struct Odcinek {
    nr: i64,
    od: f64,
    do_: f64,
    sek: f64,
    a0: i64,
    b0: i64,
    ref_klatka: i64,
    ruch_proc: Option<f64>,
    ref_path: Option<String>,
}

fn wczytaj_obraz_pad(path: &Path, cw: i64, ch: i64) -> Result<RgbImage, BladSkryptu> {
    if !path.is_file() {
        return Err(blad_sys(
            std::io::Error::new(std::io::ErrorKind::NotFound, "No such file or directory"),
            path,
        ));
    }
    let vf = format!(
        "scale={cw}:{ch}:force_original_aspect_ratio=decrease:flags=bicubic,pad={cw}:{ch}:(ow-iw)/2:(oh-ih)/2:color=black"
    );
    let args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-v".to_owned(),
        "error".to_owned(),
        "-nostdin".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(path),
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-vf".to_owned(),
        vf,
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
            "OSError",
            format!("nie mogę odczytać obrazu: {}", edytor::tekst_sciezki(path)),
        ));
    }
    let oczek = (cw * ch * 3).max(0) as usize;
    if out.stdout.len() != oczek {
        return Err(traceback("OSError", "cannot identify image file"));
    }
    Ok(RgbImage::z_bajtow(out.stdout, cw as usize, ch as usize))
}

fn rozbior(
    video: &Path,
    out_dir: &Path,
    info: &Value,
    prog: f64,
    przerwa: i64,
    bpm_muzyki: Option<f64>,
) -> Result<Value, BladSkryptu> {
    let v: Map<String, Value> = info
        .get("video")
        .filter(|x| fjson::prawdziwa(x))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let w = liczba_jako_i64(&v, "width", 1920);
    let h = liczba_jako_i64(&v, "height", 1080);
    let fps = liczba_lub(&v, "fps", 30.0);
    let sdr = v.get("sdr").and_then(Value::as_str).unwrap_or("").to_owned();
    let (gw, gh) = rozmiar_bezpieczny(w, h, 192);
    let mut roznice: Vec<f64> = Vec::new();
    let mut poprz: Option<Vec<u8>> = None;
    {
        let mut strumien = Strumien::nowy(video, gw, gh, &sdr, true)?;
        while let Some(f) = strumien.nastepna() {
            if let Some(p) = &poprz {
                let mut suma: i64 = 0;
                for i in 0..f.len() {
                    suma += (f[i] as i64 - p[i] as i64).abs();
                }
                roznice.push(suma as f64 / f.len() as f64);
            }
            poprz = Some(f);
        }
    }
    let n = roznice.len() as i64 + 1;
    let starty = starty_przejsc(&roznice, prog, przerwa);
    let mut granice: Vec<i64> = vec![0];
    granice.extend(starty.iter().copied());
    granice.push(n);
    let mut odcinki: Vec<Odcinek> = Vec::new();
    for i in 0..granice.len().saturating_sub(1) {
        let a0 = granice[i] + if i > 0 { edytor::zaokraglij_do_int(0.35 * fps) } else { 0 };
        let b0 = granice[i + 1] - 2;
        odcinki.push(Odcinek {
            nr: (i + 1) as i64,
            od: edytor::zaokraglij(granice[i] as f64 / fps, 3),
            do_: edytor::zaokraglij(granice[i + 1] as f64 / fps, 3),
            sek: edytor::zaokraglij((granice[i + 1] - granice[i]) as f64 / fps, 3),
            a0,
            b0,
            ref_klatka: granice[i].max(granice[i + 1] - 3),
            ruch_proc: None,
            ref_path: None,
        });
    }
    let (mw, mh) = rozmiar_analizy(w, h, 480);
    let (pw, ph) = rozmiar_analizy(w, h, 384);
    fs::create_dir_all(out_dir.join("przejscia")).map_err(|e| blad_sys(e, &out_dir.join("przejscia")))?;
    let mut potrzebne: HashMap<i64, Vec<(usize, usize)>> = HashMap::new();
    for (t, &s0) in starty.iter().enumerate() {
        let mut f = s0 - 2;
        let mut c = 0usize;
        while f < s0 + 28 {
            if f >= 0 && f < n {
                potrzebne.entry(f).or_default().push((t, c));
            }
            c += 1;
            f += 2;
        }
    }
    let tmp = KatalogTymczasowyGuard::nowy("jarvo-rozbior-")?;
    let mut licznik = 0usize;
    let mut otwarte: HashMap<usize, (RgbImage, Vec<TekstRys>)> = HashMap::new();
    let mut arkusze_przejsc: HashMap<usize, String> = HashMap::new();
    let mut ref_nr: HashMap<i64, usize> = HashMap::new();
    for (i, o) in odcinki.iter().enumerate() {
        ref_nr.insert(o.ref_klatka, i);
    }
    let mut mapy: Vec<RgbImage> = Vec::new();
    let mut kluczowe: Vec<RgbImage> = Vec::new();
    let mut seg = 0usize;
    let mut baza: Option<Vec<u8>> = None;
    let mut mx: Vec<f32> = Vec::new();
    let mut poprz: Option<Vec<u8>> = None;
    let mut j = 0i64;
    {
        let mut strumien = Strumien::nowy(video, mw, mh, &sdr, false)?;
        while let Some(f) = strumien.nastepna() {
            while seg < odcinki.len() && j >= odcinki[seg].b0 {
                seg += 1;
                baza = None;
                mx.clear();
                poprz = None;
            }
            let aktywny = seg < odcinki.len()
                && odcinki[seg].b0 - odcinki[seg].a0 >= 4
                && j >= odcinki[seg].a0;
            if aktywny {
                if baza.is_none() {
                    baza = Some(f.clone());
                    mx = vec![0.0f32; (mw * mh) as usize];
                } else if let Some(p) = &poprz {
                    for p_idx in 0..(mw * mh) as usize {
                        let idx = 3 * p_idx;
                        let suma = ((f[idx] as i16 - p[idx] as i16).abs()
                            + (f[idx + 1] as i16 - p[idx + 1] as i16).abs()
                            + (f[idx + 2] as i16 - p[idx + 2] as i16).abs())
                            as f64;
                        let d = (suma / 3.0) as f32;
                        if d > mx[p_idx] {
                            mx[p_idx] = d;
                        }
                    }
                }
                let nr = odcinki[seg].nr;
                let a0 = odcinki[seg].a0;
                let b0 = odcinki[seg].b0;
                if j == b0 - 1 {
                    let ruch_proc = edytor::zaokraglij(
                        mx.iter().filter(|&&v| v > PROG_RUCHU as f32).count() as f64
                            / (mw * mh) as f64
                            * 100.0,
                        1,
                    );
                    odcinki[seg].ruch_proc = Some(ruch_proc);
                    let baza_b = baza.clone().unwrap_or_default();
                    let tlo = RgbImage::z_bajtow(baza_b, mw as usize, mh as usize).szary();
                    let mut czer = RgbImage::nowy(mw as usize, mh as usize, [0, 0, 0]);
                    for p_idx in 0..(mw * mh) as usize {
                        czer.data[3 * p_idx] = (mx[p_idx] * 4.0).clamp(0.0, 255.0) as u8;
                    }
                    let im = tlo.blend(&czer, 0.6f32);
                    let label = format!(
                        "odc. {} · {}–{} s · ruch {}%",
                        nr,
                        pl(a0 as f64 / fps, 2),
                        pl(b0 as f64 / fps, 2),
                        pl(ruch_proc, 1)
                    );
                    let teksty = vec![TekstRys {
                        x: 6.0,
                        y: 6.0,
                        tekst: label,
                        rozmiar: 16,
                        gruby: false,
                        kolor: rgb(0xffd84d),
                        tlo: Some((rgb(0), 3, 2)),
                    }];
                    let im2 = krytyka::z_tekstem(&im, &teksty, &tmp, &mut licznik)?;
                    mapy.push(im2);
                }
            }
            if let Some(&idx) = ref_nr.get(&j) {
                let nr = odcinki[idx].nr;
                let im = RgbImage::z_bajtow(f.clone(), mw as usize, mh as usize);
                let label = format!(
                    "odc. {} · kl. {} · {} s",
                    nr,
                    j,
                    pl(j as f64 / fps, 2)
                );
                let teksty = vec![TekstRys {
                    x: 6.0,
                    y: 6.0,
                    tekst: label,
                    rozmiar: 16,
                    gruby: false,
                    kolor: [255, 255, 255],
                    tlo: Some(([0, 0, 0], 3, 2)),
                }];
                let im2 = krytyka::z_tekstem(&im, &teksty, &tmp, &mut licznik)?;
                kluczowe.push(im2);
            }
            if let Some(potrzeb) = potrzebne.get(&j) {
                for &(t, c) in potrzeb {
                    {
                        let (sheet, teksty) = otwarte.entry(t).or_insert_with(|| {
                            (
                                RgbImage::nowy(
                                    (5 * pw) as usize,
                                    (3 * (ph + 20)) as usize,
                                    [0x0b, 0x0d, 0x12],
                                ),
                                Vec::new(),
                            )
                        });
                        let x = (c % 5) as i64 * pw;
                        let y = (c / 5) as i64 * (ph + 20);
                        let resized = RgbImage::z_bajtow(f.clone(), mw as usize, mh as usize)
                            .przeskaluj(pw as usize, ph as usize);
                        sheet.wklej(&resized, x, y + 20);
                        let delta = j - starty[t];
                        let label = format!("{:+} kl. · {} s", delta, pl(j as f64 / fps, 3));
                        let kol = if j == starty[t] {
                            rgb(0xffd84d)
                        } else {
                            [255, 255, 255]
                        };
                        podpis(
                            teksty,
                            (x + 4) as f64,
                            (y + 2) as f64,
                            label,
                            14,
                            false,
                            kol,
                            [0, 0, 0],
                            (3, 2),
                        );
                    }
                    if c == 14 || j >= n - 1 {
                        if let Some((sheet, teksty)) = otwarte.remove(&t) {
                            let dest = out_dir
                                .join("przejscia")
                                .join(format!("P{:02}.jpg", t + 1));
                            krytyka::zapisz_jpeg(&sheet, &dest, &teksty, 85, &tmp, &mut licznik)?;
                            arkusze_przejsc.insert(t, edytor::tekst_sciezki(&dest));
                        }
                    }
                }
            }
            if aktywny {
                poprz = Some(f);
            }
            j += 1;
        }
    }
    let mut pozostale: Vec<usize> = otwarte.keys().copied().collect();
    pozostale.sort_unstable();
    for t in pozostale {
        if let Some((sheet, teksty)) = otwarte.remove(&t) {
            let dest = out_dir.join("przejscia").join(format!("P{:02}.jpg", t + 1));
            krytyka::zapisz_jpeg(&sheet, &dest, &teksty, 85, &tmp, &mut licznik)?;
            arkusze_przejsc.insert(t, edytor::tekst_sciezki(&dest));
        }
    }
    // klatki kluczowe w pełnym kadrze
    let ref_dir = out_dir.join("ref");
    fs::create_dir_all(&ref_dir).map_err(|e| blad_sys(e, &ref_dir))?;
    if let Ok(rd) = fs::read_dir(&ref_dir) {
        for wpis in rd.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if nazwa.starts_with("odc") && nazwa.ends_with(".png") {
                let p = wpis.path();
                if p.is_file() {
                    let _ = fs::remove_file(&p);
                }
            }
        }
    }
    let wybor = odcinki
        .iter()
        .map(|o| format!("eq(n\\,{})", o.ref_klatka))
        .collect::<Vec<_>>()
        .join("+");
    let vf = wl::z_sdr(&format!("select='{wybor}'"), &sdr);
    let args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-y".to_owned(),
        "-nostdin".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(video),
        "-vf".to_owned(),
        vf,
        "-fps_mode".to_owned(),
        "passthrough".to_owned(),
        edytor::tekst_sciezki(&ref_dir.join("odc%02d.png")),
    ];
    match wl::run(&args, None, true) {
        Ok(_) => {}
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Runtime,
            ..
        }) => {}
        Err(e) => return Err(BladSkryptu::from(e)),
    }
    for o in &mut odcinki {
        let refp = ref_dir.join(format!("odc{:02}.png", o.nr));
        o.ref_path = if refp.exists() {
            Some(edytor::tekst_sciezki(&refp))
        } else {
            None
        };
    }
    let bez_zmian_proc = edytor::zaokraglij(
        roznice.iter().filter(|&&r| r < BEZ_ZMIAN).count() as f64
            / f64::max(1.0, roznice.len() as f64)
            * 100.0,
        1,
    );
    let przejscia: Vec<Value> = starty
        .iter()
        .enumerate()
        .map(|(t, &s0)| {
            let mut m = Map::new();
            m.insert("nr".to_owned(), Value::Number(Number::from((t + 1) as i64)));
            m.insert("klatka".to_owned(), Value::Number(Number::from(s0)));
            m.insert(
                "s".to_owned(),
                f64_value(edytor::zaokraglij(s0 as f64 / fps, 3)),
            );
            m.insert(
                "arkusz".to_owned(),
                arkusze_przejsc
                    .get(&t)
                    .map(|s| Value::String(s.clone()))
                    .unwrap_or(Value::Null),
            );
            Value::Object(m)
        })
        .collect();
    let siatka_v = siatka(&starty, fps, bpm_muzyki).unwrap_or(Value::Null);
    let odcinki_v: Vec<Value> = odcinki
        .iter()
        .map(|o| {
            let mut m = Map::new();
            m.insert("nr".to_owned(), Value::Number(Number::from(o.nr)));
            m.insert("od".to_owned(), f64_value(o.od));
            m.insert("do".to_owned(), f64_value(o.do_));
            m.insert("sek".to_owned(), f64_value(o.sek));
            m.insert(
                "ref_klatka".to_owned(),
                Value::Number(Number::from(o.ref_klatka)),
            );
            if let Some(rp) = o.ruch_proc {
                m.insert("ruch_proc".to_owned(), f64_value(rp));
                m.insert(
                    "ref".to_owned(),
                    o.ref_path
                        .as_ref()
                        .map(|s| Value::String(s.clone()))
                        .unwrap_or(Value::Null),
                );
            } else {
                m.insert(
                    "ref".to_owned(),
                    o.ref_path
                        .as_ref()
                        .map(|s| Value::String(s.clone()))
                        .unwrap_or(Value::Null),
                );
                m.insert("ruch_proc".to_owned(), Value::Null);
            }
            Value::Object(m)
        })
        .collect();
    let sr_odcinek_s = if odcinki.is_empty() {
        0.0
    } else {
        edytor::zaokraglij(
            odcinki.iter().map(|o| o.sek).sum::<f64>() / odcinki.len() as f64,
            3,
        )
    };
    let mapy_ruchu = if mapy.is_empty() {
        Vec::new()
    } else {
        arkusz_klatek(&mapy, out_dir, "ruch", 4, &tmp, &mut licznik)?
    };
    let kluczowe_v = if kluczowe.is_empty() {
        Vec::new()
    } else {
        arkusz_klatek(&kluczowe, out_dir, "kluczowe", 4, &tmp, &mut licznik)?
    };
    let mut progi = Map::new();
    progi.insert("przejscie".to_owned(), f64_value(prog));
    progi.insert(
        "przerwa_klatek".to_owned(),
        Value::Number(Number::from(przerwa)),
    );
    progi.insert(
        "ruch_piksela".to_owned(),
        Value::Number(Number::from(PROG_RUCHU)),
    );
    progi.insert("bez_zmian".to_owned(), f64_value(BEZ_ZMIAN));
    let mut wynik = Map::new();
    wynik.insert("fps".to_owned(), f64_value(fps));
    wynik.insert("klatek".to_owned(), Value::Number(Number::from(n)));
    wynik.insert(
        "kadr".to_owned(),
        Value::Array(vec![
            Value::Number(Number::from(w)),
            Value::Number(Number::from(h)),
        ]),
    );
    wynik.insert("bez_zmian_proc".to_owned(), f64_value(bez_zmian_proc));
    wynik.insert("przejscia".to_owned(), Value::Array(przejscia));
    wynik.insert("siatka".to_owned(), siatka_v);
    wynik.insert("odcinki".to_owned(), Value::Array(odcinki_v));
    wynik.insert("sr_odcinek_s".to_owned(), f64_value(sr_odcinek_s));
    wynik.insert(
        "mapy_ruchu".to_owned(),
        Value::Array(mapy_ruchu.into_iter().map(Value::String).collect()),
    );
    wynik.insert(
        "kluczowe".to_owned(),
        Value::Array(kluczowe_v.into_iter().map(Value::String).collect()),
    );
    wynik.insert("progi".to_owned(), Value::Object(progi));
    Ok(Value::Object(wynik))
}

fn liczba_jako_i64(v: &Map<String, Value>, klucz: &str, dom: i64) -> i64 {
    match v.get(klucz) {
        Some(Value::Number(n)) => n
            .as_f64()
            .filter(|x| *x != 0.0)
            .map(|x| x as i64)
            .unwrap_or(dom),
        _ => dom,
    }
}

fn rozmiar_bezpieczny(w: i64, h: i64, dluzszy: i64) -> (i64, i64) {
    rozmiar_analizy(w.max(1), h.max(1), dluzszy)
}

// ---------------------------------------------------------------- wzór

#[allow(clippy::too_many_arguments)]
fn reference(
    video: &Path,
    fps: f64,
    out_dir: &Path,
    per_sheet: i64,
    cols: i64,
    ruch: bool,
    prog: f64,
    przerwa: i64,
) -> Result<Value, BladSkryptu> {
    let info = wl::probe(video).map_err(ff_err)?;
    let dur = info
        .get("duration")
        .and_then(Value::as_f64)
        .filter(|x| *x != 0.0)
        .unwrap_or(0.0);
    let v: Map<String, Value> = info
        .get("video")
        .filter(|x| fjson::prawdziwa(x))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let ratio = liczba_lub(&v, "height", 9.0) / liczba_lub(&v, "width", 16.0);
    let cw = 240i64;
    let ch = wl::even(cw as f64 * ratio);
    let n = ((dur * fps) as i64).max(1);
    if per_sheet <= 0 || cols <= 0 {
        return Err(traceback("ValueError", "range() arg 3 must not be zero"));
    }
    fs::create_dir_all(out_dir).map_err(|e| blad_sys(e, out_dir))?;
    let sdr = v.get("sdr").and_then(Value::as_str).unwrap_or("");
    let mut sheets: Vec<Value> = Vec::new();
    let mut k = 0i64;
    let mut first = 0i64;
    while first < n {
        let cnt = per_sheet.min(n - first);
        let rows = (cnt + cols - 1) / cols;
        let dest = out_dir.join(format!("wzor-{}.jpg", k + 1));
        let base = wl::z_sdr(
            &format!("fps={},scale={cw}:{ch}", py_float(fps)),
            sdr,
        );
        let label = format!(
            ",drawtext=text='%{{pts\\:hms\\:{:.3}}}'{}:x=4:y=4:fontsize=14:fontcolor=white:box=1:boxcolor=black@0.7:boxborderw=3",
            first as f64 / fps,
            wl::drawtext_kroj()
        );
        let tile = format!(",tile={cols}x{rows}:padding=4:color=0x0B0D12");
        let mut args: Vec<String> = vec![
            "ffmpeg".to_owned(),
            "-y".to_owned(),
            "-ss".to_owned(),
            format!("{:.3}", first as f64 / fps),
            "-t".to_owned(),
            format!("{:.3}", cnt as f64 / fps),
            "-i".to_owned(),
            edytor::tekst_sciezki(video),
            "-vf".to_owned(),
            format!("{base}{label}{tile}"),
            "-frames:v".to_owned(),
            "1".to_owned(),
            "-q:v".to_owned(),
            "3".to_owned(),
            edytor::tekst_sciezki(&dest),
        ];
        let wynik_ff = wl::run(&args, None, true);
        match wynik_ff {
            Ok(_) => {}
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Runtime,
                ..
            }) => {
                if let Some(pos) = args.iter().position(|x| x.as_str() == "-vf") {
                    args[pos + 1] = format!("{base}{tile}");
                }
                wl::run(&args, None, true).map_err(ff_err)?;
            }
            Err(e) => return Err(BladSkryptu::from(e)),
        }
        let mut sh = Map::new();
        sh.insert("plik".to_owned(), Value::String(edytor::as_posix(&dest)));
        sh.insert(
            "od".to_owned(),
            f64_value(edytor::zaokraglij(first as f64 / fps, 2)),
        );
        sh.insert(
            "do".to_owned(),
            f64_value(edytor::zaokraglij((first + cnt) as f64 / fps, 2)),
        );
        sheets.push(Value::Object(sh));
        first += per_sheet;
        k += 1;
    }
    let ciecia = scene_changes(video, 0.35)?;
    let mut res = Map::new();
    res.insert("film".to_owned(), Value::String(edytor::as_posix(video)));
    res.insert("sek".to_owned(), f64_value(edytor::zaokraglij(dur, 2)));
    res.insert("co_s".to_owned(), f64_value(edytor::zaokraglij(1.0 / fps, 3)));
    res.insert("arkusze".to_owned(), Value::Array(sheets));
    res.insert(
        "ciecia".to_owned(),
        Value::Array(ciecia.into_iter().map(f64_value).collect()),
    );
    if info.get("audio").is_some_and(fjson::prawdziwa) {
        match rytm::analyze(video, 0.0, None) {
            Ok(rv) => {
                let mut rm = Map::new();
                for klucz in ["bpm", "pierwszy_bit", "takty", "drop"] {
                    rm.insert(
                        klucz.to_owned(),
                        rv.get(klucz).cloned().unwrap_or(Value::Null),
                    );
                }
                res.insert("rytm".to_owned(), Value::Object(rm));
            }
            Err(BladSkryptu::SystemExit(_)) | Err(BladSkryptu::SystemExitKod(_)) => {}
            Err(e) => return Err(e),
        }
    }
    if ruch && !wl::is_image(video) {
        let bpm_m = res
            .get("rytm")
            .and_then(|r| r.get("bpm"))
            .and_then(Value::as_f64);
        let rz = rozbior(video, out_dir, &info, prog, przerwa, bpm_m)?;
        if let Value::Object(m) = rz {
            for (k, v) in m {
                res.insert(k, v);
            }
        }
    }
    let wartosc = Value::Object(res);
    wl::write_json(&out_dir.join("wzor.json"), &wartosc).map_err(BladSkryptu::from)?;
    Ok(wartosc)
}

// ---------------------------------------------------------------- obejrzyj: gotowy film

fn ciecia_filmu(
    film: &Path,
    prog: f64,
    dlugosc: f64,
) -> Result<(Vec<f64>, Vec<f64>, String), BladSkryptu> {
    let mut ciecia = scene_changes(film, prog)?;
    let mut z_projektu: Vec<f64> = Vec::new();
    let mut skad = "zmiany obrazu".to_owned();
    let pp = edytor::z_nazwa(
        film,
        &format!("{}.edycja.json", edytor::rdzen_sciezki(film)),
    );
    if pp.is_file() {
        let proj_val = match przenosne::czytaj_tekst(&pp, Kodowanie::Utf8, 10)
            .ok()
            .and_then(|t| parsuj_json(&t).ok())
        {
            Some(v) => v,
            None => Value::Object(Map::new()),
        };
        if proj_val.is_object() {
            let proj_dane = edytor::dane_z_json(&proj_val);
            if proj_dane.get("clips").is_some_and(Dane::prawda) {
                let dl_proj = projekt_total(&proj_dane);
                if (dl_proj - dlugosc).abs() <= 0.15 {
                    let (l, _) = krytyka::ciecia_projektu(&proj_dane)?;
                    for c in &l {
                        let t = c
                            .get("t")
                            .and_then(Value::as_f64)
                            .ok_or_else(|| traceback("KeyError", "'t'"))?;
                        z_projektu.push(t);
                    }
                    let mut wszystkie = z_projektu.clone();
                    for c in &ciecia {
                        if z_projektu.iter().all(|p| (*c - *p).abs() > 0.1) {
                            wszystkie.push(*c);
                        }
                    }
                    sort_float(&mut wszystkie);
                    ciecia = wszystkie;
                    skad = format!(
                        "projekt {} i zmiany obrazu",
                        edytor::nazwa_sciezki(&pp)
                    );
                }
            }
        }
    }
    Ok((ciecia, z_projektu, skad))
}

fn projekt_total(proj: &Dane) -> f64 {
    let lay = edytor::layout_clips(
        proj.get("clips")
            .and_then(Dane::as_lista)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
    );
    lay.last().map_or(0.0, |x| x.2)
}

fn krok_obejrzenia(dur: f64) -> f64 {
    let cel = 30.0f64;
    for k in OBEJRZYJ_KROKI {
        if dur / k as f64 <= cel {
            return k as f64;
        }
    }
    OBEJRZYJ_KROKI[OBEJRZYJ_KROKI.len() - 1] as f64
}

fn chwile_obejrzenia(dur: f64, ciecia: &[f64], co: f64, fps: f64) -> Vec<Map<String, Value>> {
    let fps = if fps == 0.0 { 30.0 } else { fps };
    let kl = 1.0 / fps;
    let koniec = f64::max(0.0, dur - kl);
    let mut ciecia_set: Vec<f64> = ciecia
        .iter()
        .filter(|&&c| kl <= c && c < koniec)
        .map(|&c| edytor::zaokraglij(c, 3))
        .collect();
    sort_float(&mut ciecia_set);
    ciecia_set.dedup_by(|a, b| *a == *b);
    let ile = ((koniec / co + 1e-9) as i64) + 1;
    let mut rowne: Vec<f64> = (0..ile.max(0))
        .map(|i| edytor::zaokraglij(i as f64 * co, 3))
        .collect();
    if let Some(&last) = rowne.last()
        && koniec - last > co / 2.0
    {
        rowne.push(edytor::zaokraglij(koniec, 3));
    }
    let zapas = OBEJRZYJ_ZAPAS.min(co / 2.0);
    let mut out: Vec<Map<String, Value>> = Vec::new();
    let pierwsza = rowne.first().copied().unwrap_or(0.0);
    let ostatnia = rowne.last().copied().unwrap_or(0.0);
    for &t in &rowne {
        if t == pierwsza
            || t == ostatnia
            || !ciecia_set.iter().any(|c| (t - c).abs() < zapas)
        {
            let mut m = Map::new();
            m.insert("t".to_owned(), f64_value(t));
            m.insert("rodzaj".to_owned(), Value::String("co".to_owned()));
            out.push(m);
        }
    }
    for &c in &ciecia_set {
        let mut m = Map::new();
        m.insert("t".to_owned(), f64_value(c));
        m.insert("rodzaj".to_owned(), Value::String("cięcie".to_owned()));
        out.push(m);
    }
    out.sort_by(|a, b| {
        let ta = a.get("t").and_then(Value::as_f64).unwrap_or(0.0);
        let tb = b.get("t").and_then(Value::as_f64).unwrap_or(0.0);
        ta.partial_cmp(&tb).unwrap_or(Ordering::Equal)
    });
    out
}

fn klatki_filmu(
    film: &Path,
    czasy: &[f64],
    szer: i64,
    sdr: &str,
    katalog: &Path,
) -> Result<Vec<Option<PathBuf>>, BladSkryptu> {
    fs::create_dir_all(katalog).map_err(|e| blad_sys(e, katalog))?;
    let mut out = Vec::new();
    for (i, &t) in czasy.iter().enumerate() {
        let p = katalog.join(format!("k{i:03}.png"));
        for ss in [t, f64::max(0.0, t - 0.5)] {
            let args: Vec<String> = vec![
                "ffmpeg".to_owned(),
                "-y".to_owned(),
                "-ss".to_owned(),
                format!("{ss:.3}"),
                "-i".to_owned(),
                edytor::tekst_sciezki(film),
                "-frames:v".to_owned(),
                "1".to_owned(),
                "-vf".to_owned(),
                wl::z_sdr(&format!("scale={szer}:-2"), sdr),
                edytor::tekst_sciezki(&p),
            ];
            match wl::run(&args, None, true) {
                Ok(_) => {}
                Err(Blad::Komunikat {
                    rodzaj: Rodzaj::Runtime,
                    ..
                }) => continue,
                Err(e) => return Err(BladSkryptu::from(e)),
            }
            if p.is_file() {
                break;
            }
        }
        out.push(if p.is_file() { Some(p) } else { None });
    }
    Ok(out)
}

fn nazwy_bazowe(stem: &str) -> Vec<String> {
    let czesci: Vec<&str> = stem.split('.').collect();
    let mut out = Vec::new();
    for i in (1..=czesci.len()).rev() {
        out.push(czesci[..i].join("."));
    }
    out
}

fn linie_mowy(slowa: &[(f64, f64, String)], ciecia: &[f64]) -> Vec<(f64, f64, String)> {
    let mut posortowane = slowa.to_vec();
    posortowane.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(Ordering::Equal)
            .then(a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal))
            .then(a.2.cmp(&b.2))
    });
    let mut out: Vec<(f64, f64, String)> = Vec::new();
    let mut akt: Vec<(f64, f64, String)> = Vec::new();
    for (a, b, t) in posortowane {
        if let Some((pa, pb, pt)) = akt.last().cloned() {
            if a - pb > PAUZA_LINII
                || RE_KONIEC_ZDANIA.is_match(&pt)
                || akt.len() >= SLOW_W_LINII
                || ciecia
                    .iter()
                    .any(|&c| (pa + pb) / 2.0 < c && c <= (a + b) / 2.0)
            {
                let start = akt[0].0;
                let tekst = akt
                    .iter()
                    .map(|w| w.2.clone())
                    .collect::<Vec<_>>()
                    .join(" ");
                out.push((start, pb, tekst));
                akt.clear();
            }
        }
        akt.push((a, b, t));
    }
    if !akt.is_empty() {
        let start = akt[0].0;
        let koniec = akt[akt.len() - 1].1;
        let tekst = akt
            .iter()
            .map(|w| w.2.clone())
            .collect::<Vec<_>>()
            .join(" ");
        out.push((start, koniec, tekst));
    }
    out
}

fn mowa_filmu(
    film: &Path,
    plik_arg: Option<&Path>,
    transkrybuj: bool,
    ciecia: &[f64],
) -> Result<(Vec<(f64, f64, String)>, Vec<(f64, f64, String)>, String), BladSkryptu> {
    let mut plik: Option<PathBuf> = plik_arg.map(Path::to_path_buf);
    if plik.is_none() {
        for b in nazwy_bazowe(&edytor::rdzen_sciezki(film)) {
            for ext in [".slowa.json", ".mowa.json", ".srt"] {
                let p = edytor::z_nazwa(film, &format!("{b}{ext}"));
                if p.is_file() {
                    plik = Some(p);
                    break;
                }
            }
            if plik.is_some() {
                break;
            }
        }
    }
    if let Some(p) = &plik {
        let wcz = krytyka::wczytaj_mowe(p)?;
        let mut dane: Vec<(f64, f64, String)> = Vec::new();
        for (a, b, t) in wcz {
            let s = system::py_strip(&t);
            if !s.is_empty() {
                dane.push((a, b, s.to_owned()));
            }
        }
        if edytor::sufiks_sciezki(p).to_lowercase() == ".srt" {
            let slowa: Vec<(f64, f64, String)> = wl::words_from_lines(&dane)
                .into_iter()
                .map(|w| (w.start, w.end, w.text))
                .collect();
            return Ok((slowa, dane, edytor::nazwa_sciezki(p)));
        }
        let linie = linie_mowy(&dane, ciecia);
        return Ok((dane, linie, edytor::nazwa_sciezki(p)));
    }
    if !transkrybuj {
        return Ok((Vec::new(), Vec::new(), "bez transkrypcji".to_owned()));
    }
    match wl::transcribe_words(film) {
        Ok(words) => {
            let slowa: Vec<(f64, f64, String)> = words
                .into_iter()
                .map(|w| (w.start, w.end, w.text))
                .collect();
            let linie = linie_mowy(&slowa, ciecia);
            Ok((
                slowa,
                linie,
                "transkrypcja Parakeet (jarvo-stt)".to_owned(),
            ))
        }
        Err(e) => match BladSkryptu::from(e) {
            BladSkryptu::SystemExit(tekst) => {
                let pierwsza = tekst.trim().lines().next().unwrap_or("").to_owned();
                Ok((
                    Vec::new(),
                    Vec::new(),
                    format!("bez transkrypcji ({pierwsza})"),
                ))
            }
            BladSkryptu::SystemExitKod(kod) => Ok((
                Vec::new(),
                Vec::new(),
                format!("bez transkrypcji ({kod})"),
            )),
            inne => Err(inne),
        },
    }
}

fn slowa_przy_klatkach(
    klatki: &[Map<String, Value>],
    slowa: &[(f64, f64, String)],
) -> Vec<String> {
    let mut granice: Vec<f64> = Vec::new();
    for para in klatki.windows(2) {
        let p = &para[0];
        let k = &para[1];
        let tp = p.get("t").and_then(Value::as_f64).unwrap_or(0.0);
        let tk = k.get("t").and_then(Value::as_f64).unwrap_or(0.0);
        if k.get("rodzaj").and_then(Value::as_str) == Some("cięcie") {
            granice.push(tk);
        } else {
            granice.push((tp + tk) / 2.0);
        }
    }
    let mut grupy: Vec<Vec<String>> = vec![Vec::new(); klatki.len()];
    let mut posortowane = slowa.to_vec();
    posortowane.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(Ordering::Equal)
            .then(a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal))
            .then(a.2.cmp(&b.2))
    });
    for (a, b, t) in posortowane {
        let center = (a + b) / 2.0;
        let idx = granice.partition_point(|&x| x <= center);
        if let Some(g) = grupy.get_mut(idx) {
            g.push(t);
        }
    }
    grupy.into_iter().map(|g| g.join(" ")).collect()
}

fn mmss(t: f64) -> String {
    let r = edytor::zaokraglij(t, 1);
    let m = (r / 60.0).floor();
    let s = r - m * 60.0;
    format!("{}:{:04.1}", m as i64, s).replace('.', ",")
}

fn tekst_transkrypcji(
    film: &str,
    skad: &str,
    linie: &[(f64, f64, String)],
    ciecia: &[f64],
) -> String {
    let mut wpisy: Vec<(f64, i64, String)> = Vec::new();
    for (a, b, t) in linie {
        wpisy.push((*a, 1, format!("{}-{}  {}", mmss(*a), mmss(*b), t)));
    }
    for c in ciecia {
        wpisy.push((*c, 0, format!("| cięcie {}", mmss(*c))));
    }
    wpisy.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(Ordering::Equal)
            .then(a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
    });
    let mut linie_out = vec![format!(
        "# {film}: transkrypcja ({skad}), linii {}, cięć {}",
        linie.len(),
        ciecia.len()
    )];
    for w in wpisy {
        linie_out.push(w.2);
    }
    let mut s = linie_out.join("\n");
    s.push('\n');
    s
}

#[allow(clippy::too_many_arguments)]
fn arkusze_obejrzenia(
    klatki: &mut [Map<String, Value>],
    obrazy: &[Option<PathBuf>],
    podpisy: Option<&[String]>,
    film: &Path,
    info: &Value,
    platforma: Option<&str>,
    out_dir: &Path,
) -> Result<Vec<Value>, BladSkryptu> {
    let v = info
        .get("video")
        .and_then(Value::as_object)
        .ok_or_else(|| traceback("KeyError", "'video'"))?;
    let w = v
        .get("width")
        .and_then(Value::as_i64)
        .ok_or_else(|| traceback("KeyError", "'width'"))?;
    let h = v
        .get("height")
        .and_then(Value::as_i64)
        .ok_or_else(|| traceback("KeyError", "'height'"))?;
    let dur = info
        .get("duration")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let (cw, na) = if h > w {
        (240i64, 12usize)
    } else {
        (320i64, 16usize)
    };
    let ch = wl::even(cw as f64 * h as f64 / w as f64);
    let kol = 4i64;
    let g = 8i64;
    let gora = 30i64;
    let lh = 17i64;
    let linii = if podpisy.is_some() { 3i64 } else { 0i64 };
    let pod = linii * lh + if linii > 0 { 6 } else { 0 };
    let strefy = wl::strefy_ui(w, h, platforma);
    let bezp = if strefy.is_empty() {
        None
    } else {
        let (_, gora_s) = &strefy[0];
        let (_, dol_s) = &strefy[1];
        let (_, lewo_s) = &strefy[2];
        let (_, prawo_s) = &strefy[3];
        let y0 = gora_s.3;
        let y1 = dol_s.1;
        let xl = lewo_s.2;
        let xr = prawo_s.0;
        Some((
            xl * cw as f64 / w as f64,
            y0 * ch as f64 / h as f64,
            xr * cw as f64 / w as f64 - 1.0,
            y1 * ch as f64 / h as f64 - 1.0,
        ))
    };
    let tmp = KatalogTymczasowyGuard::nowy("jarvo-arkusze-")?;
    let mut licznik = 0usize;
    let mut wynik: Vec<Value> = Vec::new();
    let mut nr = 1i64;
    let mut od = 0usize;
    while od < klatki.len() {
        let koniec = (od + na).min(klatki.len());
        let czesc: Vec<usize> = (od..koniec).collect();
        let rzedy = (czesc.len() as i64 + kol - 1) / kol;
        let w_ark = kol * (cw + g) + g;
        let h_ark = gora + rzedy * (ch + pod + g) + g;
        let mut canvas = RgbImage::nowy(w_ark as usize, h_ark as usize, [0x0b, 0x0d, 0x12]);
        let mut teksty: Vec<TekstRys> = Vec::new();
        let t0 = klatki[czesc[0]]
            .get("t")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let t1 = klatki[czesc[czesc.len() - 1]]
            .get("t")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        teksty.push(TekstRys {
            x: g as f64,
            y: 6.0,
            tekst: format!(
                "{} · {} s · {}×{} · klatki {}-{} z {} · {}-{} s",
                edytor::nazwa_sciezki(film),
                pl(dur, 1),
                w,
                h,
                od + 1,
                czesc[czesc.len() - 1] + 1,
                klatki.len(),
                pl(t0, 2),
                pl(t1, 2)
            ),
            rozmiar: 16,
            gruby: true,
            kolor: rgb(0xe6e6e6),
            tlo: None,
        });
        for (j, &i) in czesc.iter().enumerate() {
            let x = g + (j as i64 % kol) * (cw + g);
            let y = gora + (j as i64 / kol) * (ch + pod + g);
            if let Some(obraz) = obrazy.get(i).and_then(|o| o.as_ref()) {
                let im = wczytaj_obraz_pad(obraz, cw, ch)?;
                canvas.wklej(&im, x, y);
            } else {
                canvas.prostokat(
                    x as f64,
                    y as f64,
                    (x + cw - 1) as f64,
                    (y + ch - 1) as f64,
                    rgb(0x262a33),
                );
                teksty.push(TekstRys {
                    x: (x + 8) as f64,
                    y: (y + ch / 2) as f64,
                    tekst: "brak klatki".to_owned(),
                    rozmiar: 14,
                    gruby: false,
                    kolor: rgb(0xa7adb8),
                    tlo: None,
                });
            }
            if let Some((bx0, by0, bx1, by1)) = bezp {
                canvas.prostokat_outline(
                    x as f64 + bx0,
                    y as f64 + by0,
                    x as f64 + bx1,
                    y as f64 + by1,
                    rgb(0xff3b30),
                    1,
                );
            }
            let k = &klatki[i];
            let ciecie = k.get("rodzaj").and_then(Value::as_str) == Some("cięcie");
            let tk = k.get("t").and_then(Value::as_f64).unwrap_or(0.0);
            let label = format!(
                "{}{} s",
                if ciecie { "cięcie " } else { "" },
                pl(tk, 2)
            );
            podpis(
                &mut teksty,
                (x + 5) as f64,
                (y + 4) as f64,
                label,
                15,
                true,
                [255, 255, 255],
                if ciecie { rgb(0xd62d20) } else { [0, 0, 0] },
                (3, 2),
            );
            if let Some(podpisy) = podpisy {
                let surowy = podpisy.get(i).map(String::as_str).unwrap_or("");
                let tresc = if surowy.is_empty() { "·" } else { surowy };
                let linie = zawijaj(tresc, 14, false, (cw - 4) as f64, linii as usize);
                let kolor_p = if surowy.is_empty() {
                    rgb(0x6b717c)
                } else {
                    rgb(0xd8d8d8)
                };
                for (li, ln) in linie.iter().enumerate() {
                    teksty.push(TekstRys {
                        x: (x + 2) as f64,
                        y: (y + ch + 4 + li as i64 * lh) as f64,
                        tekst: ln.clone(),
                        rozmiar: 14,
                        gruby: false,
                        kolor: kolor_p,
                        tlo: None,
                    });
                }
            }
        }
        let dest = out_dir.join(format!("klatki-{nr}.jpg"));
        krytyka::zapisz_jpeg(&canvas, &dest, &teksty, 85, &tmp, &mut licznik)?;
        let mut w_map = Map::new();
        w_map.insert("plik".to_owned(), Value::String(edytor::tekst_sciezki(&dest)));
        w_map.insert("od".to_owned(), f64_value(t0));
        w_map.insert("do".to_owned(), f64_value(t1));
        wynik.push(Value::Object(w_map));
        for (j, &i) in czesc.iter().enumerate() {
            if let Some(m) = klatki.get_mut(i) {
                m.insert(
                    "arkusz".to_owned(),
                    Value::String(edytor::tekst_sciezki(&dest)),
                );
                m.insert("nr".to_owned(), Value::Number(Number::from((j + 1) as i64)));
            }
        }
        nr += 1;
        od = koniec;
    }
    Ok(wynik)
}

struct QaOpcje {
    platforma: Option<String>,
    format: Option<String>,
    lektor: bool,
    z_kodu: bool,
    nagranie: bool,
}

fn obejrzyj(
    film: &Path,
    out_dir: &Path,
    co: Option<f64>,
    prog: f64,
    mowa: Option<&Path>,
    transkrybuj: bool,
    qa_opcje: Option<&QaOpcje>,
) -> Result<Value, BladSkryptu> {
    let info = wl::probe(film).map_err(ff_err)?;
    let v = info
        .get("video")
        .filter(|x| fjson::prawdziwa(x))
        .and_then(Value::as_object)
        .cloned()
        .ok_or_else(|| {
            BladSkryptu::SystemExit(format!("{}: brak obrazu", edytor::nazwa_sciezki(film)))
        })?;
    let dur = info
        .get("duration")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let fps = v
        .get("fps")
        .and_then(Value::as_f64)
        .filter(|x| *x != 0.0)
        .unwrap_or(30.0);
    let w = v
        .get("width")
        .and_then(Value::as_i64)
        .ok_or_else(|| traceback("KeyError", "'width'"))?;
    let h = v
        .get("height")
        .and_then(Value::as_i64)
        .ok_or_else(|| traceback("KeyError", "'height'"))?;
    let sdr = v.get("sdr").and_then(Value::as_str).unwrap_or("").to_owned();
    let (ciecia, z_projektu, ciecia_z) = ciecia_filmu(film, prog, dur)?;
    let krok = match co {
        Some(c) if c != 0.0 => c,
        _ => krok_obejrzenia(dur),
    };
    let mut klatki = chwile_obejrzenia(dur, &ciecia, krok, fps);
    let audio = info.get("audio").is_some_and(fjson::prawdziwa);
    let (slowa, linie, mut skad) = mowa_filmu(film, mowa, transkrybuj && audio, &ciecia)?;
    if !audio && linie.is_empty() {
        skad = "film bez dźwięku".to_owned();
    }
    fs::create_dir_all(out_dir).map_err(|e| blad_sys(e, out_dir))?;
    if let Ok(rd) = fs::read_dir(out_dir) {
        for wpis in rd.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if RE_KLATKI.is_match(&nazwa) {
                let p = wpis.path();
                if p.is_file() {
                    fs::remove_file(&p).map_err(|e| blad_sys(e, &p))?;
                }
            }
        }
    }
    let work = wl::katalog_roboczy("jarvo-obejrzyj-").map_err(BladSkryptu::from)?;
    let podpisy: Option<Vec<String>> = if !slowa.is_empty() {
        Some(slowa_przy_klatkach(&klatki, &slowa))
    } else {
        None
    };
    let wynik_ark = (|| -> Result<Vec<Value>, BladSkryptu> {
        let szer = if h > w { 240i64 } else { 320i64 };
        let czasy: Vec<f64> = klatki
            .iter()
            .map(|k| k.get("t").and_then(Value::as_f64).unwrap_or(0.0))
            .collect();
        let obrazy = klatki_filmu(film, &czasy, szer, &sdr, &work)?;
        arkusze_obejrzenia(
            &mut klatki,
            &obrazy,
            podpisy.as_deref(),
            film,
            &info,
            qa_opcje.and_then(|q| q.platforma.as_deref()),
            out_dir,
        )
    })();
    let _ = fs::remove_dir_all(&work);
    let arkusze = wynik_ark?;
    if let Some(podpisy) = &podpisy {
        for (k, s) in klatki.iter_mut().zip(podpisy.iter()) {
            k.insert("slowa".to_owned(), Value::String(s.clone()));
        }
    } else {
        for k in klatki.iter_mut() {
            k.insert("slowa".to_owned(), Value::Null);
        }
    }
    let txt = out_dir.join("transkrypcja.txt");
    if !linie.is_empty() {
        let tekst = tekst_transkrypcji(&edytor::nazwa_sciezki(film), &skad, &linie, &ciecia);
        przenosne::zapisz_platformowo(&txt, &tekst).map_err(BladSkryptu::from)?;
    } else if txt.exists() {
        fs::remove_file(&txt).map_err(|e| blad_sys(e, &txt))?;
    }
    let wynik_qa = if let Some(q) = qa_opcje {
        let z_lektorem = q.lektor || !slowa.is_empty();
        let ciecia_proj: Vec<(f64, f64)> = z_projektu.iter().map(|&t| (t, t)).collect();
        Some(qa_wideo::check(
            film,
            q.platforma.as_deref(),
            q.format.as_deref(),
            z_lektorem,
            None,
            q.z_kodu,
            false,
            &ciecia_proj,
            q.nagranie,
        )?)
    } else {
        None
    };
    let linie_v: Vec<Value> = linie
        .iter()
        .map(|(a, b, t)| {
            Value::Array(vec![
                f64_value(edytor::zaokraglij(*a, 2)),
                f64_value(edytor::zaokraglij(*b, 2)),
                Value::String(t.clone()),
            ])
        })
        .collect();
    let mut trans = Map::new();
    trans.insert("zrodlo".to_owned(), Value::String(skad));
    trans.insert(
        "plik".to_owned(),
        if linie.is_empty() {
            Value::Null
        } else {
            Value::String(edytor::as_posix(&txt))
        },
    );
    trans.insert("linie".to_owned(), Value::Array(linie_v));
    let mut res = Map::new();
    res.insert("film".to_owned(), Value::String(edytor::as_posix(film)));
    res.insert("sek".to_owned(), f64_value(edytor::zaokraglij(dur, 2)));
    res.insert(
        "kadr".to_owned(),
        Value::Array(vec![
            Value::Number(Number::from(w)),
            Value::Number(Number::from(h)),
        ]),
    );
    res.insert("fps".to_owned(), f64_value(fps));
    res.insert("co_s".to_owned(), f64_value(krok));
    res.insert(
        "ciecia".to_owned(),
        Value::Array(ciecia.iter().map(|&t| f64_value(t)).collect()),
    );
    res.insert(
        "ciecia_z".to_owned(),
        Value::Array(z_projektu.iter().map(|&t| f64_value(t)).collect()),
    );
    res.insert("arkusze".to_owned(), Value::Array(arkusze));
    res.insert(
        "klatki".to_owned(),
        Value::Array(klatki.into_iter().map(Value::Object).collect()),
    );
    res.insert("transkrypcja".to_owned(), Value::Object(trans));
    res.insert(
        "qa".to_owned(),
        wynik_qa.unwrap_or(Value::Null),
    );
    res.insert("obejrzyj".to_owned(), Value::String(OBEJRZYJ_RADA.to_owned()));
    let wartosc = Value::Object(res);
    wl::write_json(&out_dir.join("obejrzyj.json"), &wartosc).map_err(BladSkryptu::from)?;
    Ok(wartosc)
}

fn streszczenie_obejrzenia(r: &Value) -> Result<String, BladSkryptu> {
    let obj = r.as_object().ok_or_else(|| {
        traceback(
            "AttributeError",
            format!("'{}' object has no attribute 'get'", fjson::typ_pythona(r)),
        )
    })?;
    let film = obj.get("film").and_then(Value::as_str).unwrap_or("");
    let film_name = edytor::nazwa_sciezki(Path::new(film));
    let sek = obj.get("sek").and_then(Value::as_f64).unwrap_or(0.0);
    let kadr = obj.get("kadr").and_then(Value::as_array).cloned().unwrap_or_default();
    let k0 = kadr.first().and_then(Value::as_i64).unwrap_or(0);
    let k1 = kadr.get(1).and_then(Value::as_i64).unwrap_or(0);
    let fps = obj.get("fps").and_then(Value::as_f64).unwrap_or(0.0);
    let co_s = obj.get("co_s").and_then(Value::as_f64).unwrap_or(0.0);
    let ciecia = obj.get("ciecia").and_then(Value::as_array).cloned().unwrap_or_default();
    let ciecia_z = obj.get("ciecia_z").and_then(Value::as_str).unwrap_or("");
    let klatki = obj.get("klatki").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out: Vec<String> = vec![format!(
        "Film {film_name}: {} s, {k0}×{k1}, {} kl./s; cięć {} ({ciecia_z}), klatek {} (co {} s i na każdym cięciu)",
        pl(sek, 1),
        edytor::py_g(fps),
        ciecia.len(),
        klatki.len(),
        edytor::py_g(co_s)
    )];
    if let Some(arkusze) = obj.get("arkusze").and_then(Value::as_array) {
        for a in arkusze {
            let plik = a.get("plik").and_then(Value::as_str).unwrap_or("");
            let od = a.get("od").and_then(Value::as_f64).unwrap_or(0.0);
            let do_ = a.get("do").and_then(Value::as_f64).unwrap_or(0.0);
            out.push(format!(
                "  arkusz: {plik}  ({}-{} s)",
                pl(od, 2),
                pl(do_, 2)
            ));
        }
    }
    let trans = obj.get("transkrypcja").and_then(Value::as_object);
    let plik_txt = trans
        .and_then(|t| t.get("plik"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let zrodlo = trans
        .and_then(|t| t.get("zrodlo"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let linie_len = trans
        .and_then(|t| t.get("linie"))
        .and_then(Value::as_array)
        .map_or(0, |a| a.len());
    out.push(format!(
        "  transkrypcja: {}  ({zrodlo}, linii {linie_len})",
        plik_txt.unwrap_or("brak")
    ));
    if let Some(plik) = plik_txt
        && linie_len <= 40
    {
        let tekst = przenosne::czytaj_tekst(Path::new(plik), Kodowanie::Utf8, 10)?;
        for ln in tekst.lines().skip(1) {
            out.push(format!("    {ln}"));
        }
    }
    if let Some(q) = obj.get("qa").filter(|v| fjson::prawdziwa(v)) {
        let ok = q.get("ok").is_some_and(fjson::prawdziwa);
        let metryki = q
            .get("metryki")
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        out.push(format!(
            "  qa_wideo: {}  {}",
            if ok { "✓ bez błędów" } else { "✗ są błędy" },
            fjson::dumps(&metryki, false, false, None)
        ));
        if let Some(bledy) = q.get("bledy").and_then(Value::as_array) {
            for e in bledy {
                out.push(format!("   ✗ {}", str_py(e)));
            }
        }
        if let Some(ostrzezenia) = q.get("ostrzezenia").and_then(Value::as_array) {
            for w in ostrzezenia {
                out.push(format!("   ! {}", str_py(w)));
            }
        }
    }
    out.push(format!(
        "→ {}",
        obj.get("obejrzyj").map(str_py).unwrap_or_default()
    ));
    Ok(out.join("\n"))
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
    wl::need("ffmpeg").map_err(BladSkryptu::from)?;
    match cmd.as_str() {
        "obejrzyj" => {
            let film_s = pola.get("plik").and_then(Value::as_str).unwrap_or("");
            let film = sciezka(film_s);
            if !film.is_file() {
                return Err(BladSkryptu::SystemExit(format!(
                    "Brak pliku: {}",
                    edytor::tekst_sciezki(&film)
                )));
            }
            let mowa = pola
                .get("mowa")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(sciezka);
            if let Some(m) = &mowa
                && !m.is_file()
            {
                return Err(BladSkryptu::SystemExit(format!(
                    "Brak pliku: {}",
                    edytor::tekst_sciezki(m)
                )));
            }
            let bez_mowy = pola.get("bez_mowy").is_some_and(fjson::prawdziwa);
            let bez_qa = pola.get("bez_qa").is_some_and(fjson::prawdziwa);
            let qa_opcje = if bez_qa {
                None
            } else {
                Some(QaOpcje {
                    platforma: pola
                        .get("platforma")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    format: pola
                        .get("format")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    lektor: pola.get("lektor").is_some_and(fjson::prawdziwa),
                    z_kodu: pola.get("z_kodu").is_some_and(fjson::prawdziwa),
                    nagranie: pola.get("nagranie").is_some_and(fjson::prawdziwa),
                })
            };
            let out_dir = match pola
                .get("o")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                Some(o) => sciezka(o),
                None => rodzic_py(&film)
                    .join("qa")
                    .join(format!("{}-obejrzyj", edytor::rdzen_sciezki(&film))),
            };
            let co = pola
                .get("co")
                .and_then(Value::as_f64)
                .filter(|c| *c > 0.0);
            let prog = pola.get("prog").and_then(Value::as_f64).unwrap_or(0.35);
            let r = obejrzyj(
                &film,
                &out_dir,
                co,
                prog,
                mowa.as_deref(),
                !bez_mowy,
                qa_opcje.as_ref(),
            )?;
            if let Some(kontrola) = pola
                .get("kontrola")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                if let Some(q) = r.get("qa").filter(|v| fjson::prawdziwa(v)) {
                    wl::dopisz_kontrole(&sciezka(kontrola), "qa", q)
                        .map_err(BladSkryptu::from)?;
                }
            }
            let json = pola.get("json").is_some_and(fjson::prawdziwa);
            if json {
                println!("{}", fjson::dumps(&r, false, false, Some(1)));
            } else {
                println!("{}", streszczenie_obejrzenia(&r)?);
            }
            let ok = match r.get("qa") {
                Some(q) if fjson::prawdziwa(q) => q.get("ok").is_some_and(fjson::prawdziwa),
                _ => true,
            };
            Ok(if ok { 0 } else { 1 })
        }
        "arkusz" => {
            let vids: Vec<PathBuf> = pola
                .get("pliki")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(sciezka)
                        .collect()
                })
                .unwrap_or_default();
            let missing: Vec<String> = vids
                .iter()
                .filter(|p| !p.exists())
                .map(|p| edytor::tekst_sciezki(p))
                .collect();
            if !missing.is_empty() {
                return Err(BladSkryptu::SystemExit(format!(
                    "Brak plików: {}",
                    missing.join(", ")
                )));
            }
            let out = match pola
                .get("o")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                Some(o) => sciezka(o),
                None => {
                    let pierwszy = vids.first().cloned().unwrap_or_default();
                    PathBuf::from(format!("{}.arkusz.jpg", edytor::rdzen_sciezki(&pierwszy)))
                }
            };
            let klatek = pola.get("klatek").and_then(Value::as_i64).unwrap_or(4);
            let per = klatek.clamp(1, 8);
            let out = contact_rows(&vids, per, &out, 240)?;
            let lista: Vec<String> = vids
                .iter()
                .enumerate()
                .map(|(i, p)| format!("{}={}", i + 1, edytor::nazwa_sciezki(p)))
                .collect();
            println!(
                "Arkusz: {}  (rząd N = klip N: {})",
                edytor::tekst_sciezki(&out),
                lista.join(", ")
            );
            Ok(0)
        }
        "wzor" => {
            let plik = pola.get("plik").and_then(Value::as_str).unwrap_or("");
            let bez_ruchu = pola.get("bez_ruchu").is_some_and(fjson::prawdziwa);
            let ruch = !bez_ruchu;
            let fps_arg = pola.get("fps").and_then(Value::as_f64).unwrap_or(2.0);
            let fps = fps_arg.min(10.0).max(0.25);
            let o = pola
                .get("o")
                .and_then(Value::as_str)
                .unwrap_or("out/wideo/wzor");
            let prog = pola
                .get("prog")
                .and_then(Value::as_f64)
                .unwrap_or(PROG_PRZEJSCIA);
            let przerwa = pola
                .get("przerwa")
                .and_then(Value::as_i64)
                .unwrap_or(PRZERWA_KLATEK)
                .max(1);
            let r = reference(
                &sciezka(plik),
                fps,
                &sciezka(o),
                40,
                8,
                ruch,
                prog,
                przerwa,
            )?;
            let sek = r.get("sek").and_then(Value::as_f64).unwrap_or(0.0);
            let arkusze = r
                .get("arkusze")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let ciecia = r
                .get("ciecia")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let co_s = r.get("co_s").and_then(Value::as_f64).unwrap_or(0.0);
            println!(
                "Wzór {} s: {} arkuszy (klatka co {} s), {} cięć",
                py_float(sek),
                arkusze.len(),
                py_float(co_s),
                ciecia.len()
            );
            for sh in &arkusze {
                println!(
                    "  {}  ({}–{} s)",
                    sh.get("plik").and_then(Value::as_str).unwrap_or(""),
                    py_float(sh.get("od").and_then(Value::as_f64).unwrap_or(0.0)),
                    py_float(sh.get("do").and_then(Value::as_f64).unwrap_or(0.0))
                );
            }
            if let Some(rytm_v) = r.get("rytm").filter(|v| fjson::prawdziwa(v)) {
                let bpm = rytm_v.get("bpm").and_then(Value::as_f64).unwrap_or(0.0);
                let drop_v = rytm_v.get("drop").cloned().unwrap_or(Value::Null);
                println!(
                    "  rytm: {} BPM, drop {} s",
                    py_float(bpm),
                    str_py(&drop_v)
                );
            }
            if let Some(przejscia) = r.get("przejscia").and_then(Value::as_array) {
                let starty: Vec<String> = przejscia
                    .iter()
                    .take(12)
                    .map(|p| edytor::py_g(p.get("s").and_then(Value::as_f64).unwrap_or(0.0)))
                    .collect();
                let mut linia = format!(
                    "  przejścia: {} (starty: {}{} s), średni odcinek {} s, sąsiednie klatki bez zmiany: {}%",
                    przejscia.len(),
                    starty.join(", "),
                    if przejscia.len() > 12 { " …" } else { "" },
                    py_float(r.get("sr_odcinek_s").and_then(Value::as_f64).unwrap_or(0.0)),
                    py_float(r.get("bez_zmian_proc").and_then(Value::as_f64).unwrap_or(0.0))
                );
                let sg = r.get("siatka").filter(|v| fjson::prawdziwa(v));
                if let Some(Value::Object(sg)) = sg {
                    let krok_kl = sg.get("krok_klatek").and_then(Value::as_f64).unwrap_or(0.0);
                    let krok_s = sg.get("krok_s").and_then(Value::as_f64).unwrap_or(0.0);
                    let bpm_o = sg.get("bpm_gdy_osemka").and_then(Value::as_f64).unwrap_or(0.0);
                    let bpm_c = sg.get("bpm_gdy_cwiercnuta").and_then(Value::as_f64).unwrap_or(0.0);
                    let max_b = sg.get("max_blad_klatek").and_then(Value::as_f64).unwrap_or(0.0);
                    let odc = lista_int_repr(sg.get("odcinki_w_krokach"));
                    let odst = match sg.get("odstajace") {
                        Some(Value::Array(a)) if a.is_empty() => "brak".to_owned(),
                        Some(v) => str_py(v),
                        None => "brak".to_owned(),
                    };
                    linia.push_str(&format!(
                        "\n  siatka: krok {} kl. = {} s (ósemka przy {} BPM albo ćwierćnuta przy {}), błąd do {} kl., odcinki w krokach {odc}, odstające starty: {odst}",
                        py_float(krok_kl),
                        py_float(krok_s),
                        py_float(bpm_o),
                        py_float(bpm_c),
                        py_float(max_b)
                    ));
                    if sg.contains_key("krok_w_muzyce") {
                        let km = sg.get("krok_w_muzyce").cloned().unwrap_or(Value::Null);
                        let disp = if fjson::prawdziwa(&km) {
                            str_py(&km)
                        } else {
                            "nie pasuje do tempa".to_owned()
                        };
                        linia.push_str(&format!("; w muzyce: {disp}"));
                    }
                    if !sg.get("pewna").is_some_and(fjson::prawdziwa) {
                        let proc = edytor::zaokraglij_do_int(
                            sg.get("przypadek").and_then(Value::as_f64).unwrap_or(0.0) * 100.0,
                        );
                        linia.push_str(&format!(
                            "; NIEPEWNA: losowe starty dają taki krok w {proc}% prób, tempo bierz z muzyki (rytm.py), nie z tej siatki"
                        ));
                    }
                } else if przejscia.len() >= 4 {
                    linia.push_str(
                        "\n  siatka: starty nie leżą na wspólnej siatce (montaż nie do bitu albo próg za niski)",
                    );
                }
                println!("{linia}");
                let mut ruchy: Vec<f64> = Vec::new();
                if let Some(odcinki) = r.get("odcinki").and_then(Value::as_array) {
                    for o in odcinki {
                        if let Some(v) = o.get("ruch_proc").filter(|v| !v.is_null()) {
                            if let Some(f) = v.as_f64() {
                                ruchy.push(f);
                            }
                        }
                    }
                }
                let mapy: Vec<String> = r
                    .get("mapy_ruchu")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(str_py).collect())
                    .unwrap_or_default();
                let mapy_disp = if mapy.is_empty() {
                    "brak (odcinki za krótkie)".to_owned()
                } else {
                    mapy.join(", ")
                };
                let mut linia_map = format!("  mapa ruchu: {mapy_disp}");
                if !ruchy.is_empty() {
                    let mn = ruchy.iter().copied().fold(f64::INFINITY, f64::min);
                    let mx = ruchy.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    linia_map.push_str(&format!(
                        " (rusza się {}–{}% kadru)",
                        py_float(mn),
                        py_float(mx)
                    ));
                }
                println!("{linia_map}");
                let kluczowe: Vec<String> = r
                    .get("kluczowe")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(str_py).collect())
                    .unwrap_or_default();
                let refdir = edytor::tekst_sciezki(&sciezka(o).join("ref"));
                println!(
                    "  klatki kluczowe: {}; pełny kadr w {refdir}/",
                    kluczowe.join(", ")
                );
                if !przejscia.is_empty() {
                    let pdir = edytor::tekst_sciezki(&sciezka(o).join("przejscia"));
                    println!("  przejścia klatka po klatce: {pdir}/P01.jpg …");
                }
            } else if !bez_ruchu {
                // W Ruście rozbiór ruchu działa natywnie (bez numpy/Pillow).
            }
            let wzor_path = edytor::tekst_sciezki(&sciezka(o).join("wzor.json"));
            println!(
                "  → {wzor_path}: rozpisz mapę bitów (przejścia, kamera, kolory, fonty) i przenieś na produkt"
            );
            Ok(0)
        }
        _ => {
            // sceny
            let plik = pola.get("plik").and_then(Value::as_str).unwrap_or("");
            let prog = pola.get("prog").and_then(Value::as_f64).unwrap_or(0.35);
            let cuts = scene_changes(&sciezka(plik), prog)?;
            let dur = wl::duration(&sciezka(plik)).map_err(ff_err)?;
            let mut bounds: Vec<f64> = vec![0.0];
            bounds.extend(cuts.iter().copied());
            bounds.push(edytor::zaokraglij(dur, 2));
            let mut shots: Vec<Value> = Vec::new();
            for i in 0..bounds.len().saturating_sub(1) {
                if bounds[i + 1] - bounds[i] > 0.05 {
                    let mut m = Map::new();
                    m.insert("nr".to_owned(), Value::Number(Number::from((i + 1) as i64)));
                    m.insert("od".to_owned(), f64_value(bounds[i]));
                    m.insert("do".to_owned(), f64_value(bounds[i + 1]));
                    m.insert(
                        "sek".to_owned(),
                        f64_value(edytor::zaokraglij(bounds[i + 1] - bounds[i], 2)),
                    );
                    shots.push(Value::Object(m));
                }
            }
            let json = pola.get("json").is_some_and(fjson::prawdziwa);
            if json {
                let mut m = Map::new();
                m.insert(
                    "ciecia".to_owned(),
                    Value::Array(cuts.into_iter().map(f64_value).collect()),
                );
                m.insert("ujecia".to_owned(), Value::Array(shots));
                println!("{}", fjson::dumps(&Value::Object(m), false, false, Some(1)));
            } else {
                for sh in &shots {
                    let nr = sh.get("nr").and_then(Value::as_i64).unwrap_or(0);
                    let od = sh.get("od").and_then(Value::as_f64).unwrap_or(0.0);
                    let do_ = sh.get("do").and_then(Value::as_f64).unwrap_or(0.0);
                    let sek = sh.get("sek").and_then(Value::as_f64).unwrap_or(0.0);
                    println!(
                        "{nr:>3}. {od:>7.2}–{do_:<7.2} ({} s)",
                        py_float(sek)
                    );
                }
            }
            Ok(0)
        }
    }
}

/// Uruchamia `kadry.py` z argumentami `argv` (bez nazwy skryptu).
pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(BladSkryptu::Traceback { typ, tekst }) if typ == "FFError" => {
            eprintln!("✗ {tekst}");
            1
        }
        Err(blad) => wypisz_blad(&blad),
    }
}
