//! `jarvo skrypt klipy`: długie nagranie → krótkie rolki (9:16 domyślnie, 16:9 na życzenie) jako projekty edytora HQ + MP4.
//!
//! Port 1:1 `jarvo skrypt klipy` bez Pythona i PyO3. Mowa i napisy idą przez `edytor`,
//! twarze przez natywne `twarze::wykryj`/`usta`/`ocen` (YuNet), waga akcentu przez wspólny `akcenty`,
//! a render tym samym silnikiem co `jarvo skrypt projekt render`.

use crate::krytyka::RE_PTS_TIME;
use crate::twarze::blad_cmd;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::json as fjson;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;

use crate::akcenty;
use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, Dane, ZasadyNapisy};
use crate::narzedzia;
use crate::projekt;
use crate::py::{max_f64, min_f64};
use crate::twarze;
use crate::util;
use crate::wideo_lib;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/klipy.json")).expect("schemat klipy.json"));
static RE_SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[a-z0-9][a-z0-9-]{0,39}\z").expect("wzorzec slugu"));
pub(crate) static RE_EBUR_I: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"I:\s+(-?[\d.]+) LUFS").expect("regex LUFS"));
static RE_EBUR_PK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Peak:\s+(-?[\d.]+) dBFS").expect("regex peak"));

const FORMATY: [(&str, (i64, i64)); 2] = [("9:16", (1080, 1920)), ("16:9", (1920, 1080))];
pub(crate) const FPS: i64 = 30;
const ODDECH: f64 = 0.12;
const PRZED: f64 = 0.08;
const PO: f64 = 0.25;
const LEAD: f64 = 0.35;
const TAIL: f64 = 0.45;
const OKNO: f64 = 90.0;
const WSPOLNE: f64 = 0.2;
const KADR_Y: f64 = 0.38;
const ZMIANA: usize = 3;
const BONUS: f64 = 3.0;
const ODEJSCIE: f64 = 0.35;
const LUFS: f64 = -14.0;
const SZCZYT: f64 = -1.5;
const OKNO_MOWY: f64 = 0.5;
const PRZEWAGA: f64 = 0.15;
const KILKA: f64 = 0.3;
const PUNCH: f64 = 1.12;
const AKCENT_ODSTEP: f64 = 18.0;
const AKCENT_NA_MIN: f64 = 3.0;
const AKCENT_Z: f64 = 1.0;
const AKCENT_WYNIK: f64 = 2.5;
const TRZYMAJ: (f64, f64) = (1.3, 3.5);
const OCZY: f64 = 0.75;
const OSTRA: f64 = 0.5;
const POCZATEK: f64 = 0.25;
const MRUGNIECIE: &str = "oczy zamknięte (mrugnięcie)";
const HL: &str = projekt::KARAOKE_HL;
const ZLE_STARTY: [&str; 17] = [
    "no i",
    "i ",
    "a ",
    "tak jak mówiłem",
    "wracając do",
    "jak mówiłem",
    "więc",
    "no więc",
    "no to",
    "ale ",
    "bo ",
    "czyli",
    "and ",
    "so ",
    "but ",
    "like i said",
    "anyway",
];
const TWARZE_CO: f64 = 0.5;
const TWARZE_USTA_CO: f64 = 0.125;

// ---------------------------------------------------------------- pomocnicze

fn sciezka(s: &str) -> PathBuf {
    system::pathlib(OsStr::new(s))
}

fn json_float(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn blad_sys(e: std::io::Error, p: &Path) -> BladSkryptu {
    BladSkryptu::from(Blad::systemu(e, p))
}

fn trim_ogon(s: &str, n: usize) -> String {
    let t = s.trim();
    let znaki: Vec<char> = t.chars().collect();
    if znaki.len() <= n {
        t.to_owned()
    } else {
        znaki[znaki.len() - n..].iter().collect()
    }
}

fn arg_tekst(pola: &Map<String, Value>, klucz: &str) -> Result<String, BladSkryptu> {
    pola.get(klucz)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| traceback("KeyError", format!("'{klucz}'")))
}

fn flaga(pola: &Map<String, Value>, klucz: &str) -> bool {
    pola.get(klucz).is_some_and(fjson::prawdziwa)
}

fn py_float_value(v: &Value) -> Result<f64, BladSkryptu> {
    let d = edytor::dane_z_json(v);
    edytor_float(&d)
}

fn edytor_float(d: &Dane) -> Result<f64, BladSkryptu> {
    edytor::float_z_dane(d).map_err(BladSkryptu::from)
}

fn opt_float_py(v: Option<&Value>, dom: f64) -> Result<f64, BladSkryptu> {
    match v {
        None => Ok(dom),
        Some(x) => py_float_value(x),
    }
}

fn py_str_value(v: &Value) -> String {
    fjson::tekst_pythona(v)
}

fn py_repr_value(v: &Value) -> String {
    fjson::repr_wartosci(v)
}

fn py_opt_str(v: Option<&Value>) -> String {
    match v {
        None => "None".to_owned(),
        Some(x) => py_str_value(x),
    }
}

fn dane_float_truthy(v: Option<&Dane>, dom: f64) -> f64 {
    match v {
        Some(x) if x.prawda() => edytor::float_z_dane(x).unwrap_or(dom),
        _ => dom,
    }
}

fn info_duration(info: &Dane) -> Option<f64> {
    match info.get("duration") {
        None | Some(Dane::Null) => None,
        Some(v) => edytor::float_z_dane(v).ok(),
    }
}

fn info_ma_audio(info: &Dane) -> bool {
    info.get("audio").is_some_and(Dane::prawda)
}

fn info_ma_wideo(info: &Dane) -> bool {
    info.get("video").is_some_and(Dane::prawda)
}

fn clips_ref(proj: &Dane) -> &[Dane] {
    proj.get("clips")
        .and_then(Dane::as_lista)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn obiekt_ref(v: &Value) -> Result<&Map<String, Value>, BladSkryptu> {
    v.as_object().ok_or_else(|| {
        traceback(
            "AttributeError",
            format!("'{}' object has no attribute 'get'", fjson::typ_pythona(v)),
        )
    })
}

fn elementy_sekwencji(v: Option<&Value>) -> Result<Vec<Value>, BladSkryptu> {
    match v {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => Ok(a.clone()),
        Some(Value::String(s)) if !s.is_empty() => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Some(Value::Object(m)) if !m.is_empty() => Ok(m.keys().map(|k| Value::String(k.clone())).collect()),
        Some(x) if !fjson::prawdziwa(x) => Ok(Vec::new()),
        Some(x) => Err(traceback(
            "TypeError",
            format!("'{}' object is not iterable", fjson::typ_pythona(x)),
        )),
    }
}

fn wybierz_format(plan: &Value, r: &Value) -> Value {
    let mut v = r.get("format").cloned().unwrap_or(Value::Null);
    if !fjson::prawdziwa(&v) {
        v = plan.get("format").cloned().unwrap_or(Value::Null);
    }
    if !fjson::prawdziwa(&v) {
        v = Value::String("9:16".to_owned());
    }
    v
}

fn format_rolki(fmt: &Value) -> Result<(i64, i64), BladSkryptu> {
    if let Value::String(s) = fmt {
        for (nazwa, wymiary) in FORMATY {
            if nazwa == s.as_str() {
                return Ok(wymiary);
            }
        }
    }
    Err(traceback("KeyError", py_repr_value(fmt)))
}

fn punch_akcenty(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(true)) => true,
        Some(Value::String(s)) if s.as_str() == "akcenty" => true,
        Some(Value::Number(n)) if n.as_f64() == Some(1.0) => true,
        _ => false,
    }
}

fn punch_ciecia(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::String(s)) if s.as_str() == "ciecia")
}

fn auto_kadr(st: &Map<String, Value>, s: &Map<String, Value>) -> bool {
    let auto = match st.get("kadr_auto") {
        None => true,
        Some(v) => fjson::prawdziwa(v),
    };
    auto && !s.contains_key("fx") && !s.contains_key("fy")
}

fn mmss(s: f64) -> String {
    let s = max_f64(0.0, s);
    let min = (s / 60.0).floor() as i64;
    let sek = s % 60.0;
    format!("{min:02}:{sek:04.1}")
}

fn sort_f64(v: &mut [f64]) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
}

// ---------------------------------------------------------------- typy danych

#[derive(Clone, Debug)]
struct Slowo {
    start: f64,
    end: f64,
    tekst: String,
}

#[derive(Clone, Debug)]
struct Zdanie {
    od: f64,
    do_: f64,
    tekst: String,
}

#[derive(Clone, Debug)]
struct Okno {
    n: usize,
    od: f64,
    do_: f64,
    zdan: usize,
}

#[derive(Clone, Debug)]
struct ProbkaTwarzy {
    t: f64,
    twarze: Vec<Vec<f64>>,
}

#[derive(Clone, Debug)]
struct TwarzeDane {
    w: Option<f64>,
    h: Option<f64>,
    probki: Vec<ProbkaTwarzy>,
}

#[derive(Clone, Debug)]
struct RuchUst {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    ruch: Option<f64>,
}

#[derive(Clone, Debug)]
struct ProbkaUst {
    t: f64,
    twarze: Vec<RuchUst>,
}

#[derive(Clone, Debug)]
struct UstaDane {
    probki: Vec<ProbkaUst>,
}

#[derive(Clone, Debug)]
struct Ustawienie {
    od: f64,
    x: f64,
    y: f64,
}

#[derive(Clone, Debug)]
struct ProbkaRolki {
    t_osi: f64,
    t_zrodlo: f64,
    nr: usize,
    f: Option<Vec<f64>>,
    pole: f64,
}

#[derive(Clone, Debug)]
struct Wzorzec {
    ostr: f64,
    oczy: f64,
    max: f64,
}

#[derive(Clone, Debug)]
struct SlowoRolki {
    t0: f64,
    t1: f64,
    tekst: String,
    db: Option<f64>,
}

#[derive(Clone, Debug)]
struct KontekstPlan {
    src: PathBuf,
    dur: f64,
    words: Vec<Slowo>,
    info: Dane,
}

#[derive(Clone, Debug)]
struct WynikRolki {
    n: usize,
    r: Value,
    film: PathBuf,
    dl: f64,
    ujecia: usize,
    granice: Vec<(f64, f64)>,
    okladka: Option<Dane>,
    pierwsza: Option<Dane>,
}

impl WynikRolki {
    fn z_projektu(n: usize, r: &Value, film: PathBuf, proj: &Dane) -> Self {
        let cm = |klucz: &str| proj.get("clipmaker").and_then(|cm| cm.get(klucz));
        let granice = cm("granice")
            .and_then(Dane::as_lista)
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let a = p.as_lista()?;
                Some((edytor::float_or(a.first(), 0.0), edytor::float_or(a.get(1), 0.0)))
            })
            .collect();
        WynikRolki {
            n,
            r: r.clone(),
            film,
            dl: projekt::total(proj),
            ujecia: clips_ref(proj).len(),
            granice,
            okladka: cm("okladka").cloned(),
            pierwsza: cm("pierwsza_klatka").cloned(),
        }
    }
}

struct TmpDir(PathBuf);

impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn utworz_tmp(prefix: &str) -> Result<TmpDir, BladSkryptu> {
    let base = std::env::temp_dir();
    for _ in 0..100 {
        let p = base.join(format!("{prefix}{}", edytor::losowy_hex(8)));
        match fs::create_dir(&p) {
            Ok(()) => return Ok(TmpDir(p)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(blad_sys(e, &p)),
        }
    }
    Err(BladSkryptu::SystemExit(
        "nie udało się utworzyć katalogu tymczasowego".to_owned(),
    ))
}

fn face_at(f: &[f64], i: usize) -> f64 {
    f.get(i).copied().unwrap_or(0.0)
}

fn parse_slowa_dane(words: &[Dane]) -> Result<Vec<Slowo>, BladSkryptu> {
    let mut out = Vec::with_capacity(words.len());
    for w in words {
        let l = w.as_lista().ok_or_else(|| {
            traceback(
                "TypeError",
                format!(
                    "'{}' object is not subscriptable",
                    fjson::typ_pythona(&edytor::json_z_dane(w))
                ),
            )
        })?;
        if l.len() < 3 {
            return Err(traceback("IndexError", "list index out of range"));
        }
        let start = edytor_float(&l[0])?;
        let end = edytor_float(&l[1])?;
        let tekst = l[2].tekst();
        out.push(Slowo { start, end, tekst });
    }
    Ok(out)
}

fn slowa_z_value(v: &Value) -> Result<Vec<Slowo>, BladSkryptu> {
    let arr = v.as_array().ok_or_else(|| {
        traceback(
            "TypeError",
            format!("'{}' object is not iterable", fjson::typ_pythona(v)),
        )
    })?;
    let dane: Vec<Dane> = arr.iter().map(edytor::dane_z_json).collect();
    parse_slowa_dane(&dane)
}

fn parse_twarze(v: &Value) -> Result<TwarzeDane, BladSkryptu> {
    let obj = obiekt_ref(v)?;
    let w = match obj.get("w") {
        Some(x) if fjson::prawdziwa(x) => Some(py_float_value(x)?),
        _ => None,
    };
    let h = match obj.get("h") {
        Some(x) if fjson::prawdziwa(x) => Some(py_float_value(x)?),
        _ => None,
    };
    let pv = match obj.get("probki") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(x) if !fjson::prawdziwa(x) => Vec::new(),
        Some(x) => {
            return Err(traceback(
                "TypeError",
                format!("'{}' object is not iterable", fjson::typ_pythona(x)),
            ));
        }
    };
    let mut probki = Vec::with_capacity(pv.len());
    for p in pv {
        let arr = p.as_array().ok_or_else(|| {
            traceback(
                "TypeError",
                format!("'{}' object is not subscriptable", fjson::typ_pythona(&p)),
            )
        })?;
        let t = py_float_value(
            arr.first()
                .ok_or_else(|| traceback("IndexError", "list index out of range"))?,
        )?;
        let faces_val = arr
            .get(1)
            .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
        let mut twarze = Vec::new();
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
                        nums.push(py_float_value(x)?);
                    }
                    twarze.push(nums);
                }
            }
            x if !fjson::prawdziwa(x) => {}
            x => {
                return Err(traceback(
                    "TypeError",
                    format!("'{}' object is not iterable", fjson::typ_pythona(x)),
                ));
            }
        }
        probki.push(ProbkaTwarzy { t, twarze });
    }
    Ok(TwarzeDane { w, h, probki })
}

fn parse_usta(v: &Value) -> Result<UstaDane, BladSkryptu> {
    let obj = obiekt_ref(v)?;
    let pv = match obj.get("probki") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(x) if !fjson::prawdziwa(x) => Vec::new(),
        Some(x) => {
            return Err(traceback(
                "TypeError",
                format!("'{}' object is not iterable", fjson::typ_pythona(x)),
            ));
        }
    };
    let mut probki = Vec::with_capacity(pv.len());
    for p in pv {
        let arr = p.as_array().ok_or_else(|| {
            traceback(
                "TypeError",
                format!("'{}' object is not subscriptable", fjson::typ_pythona(&p)),
            )
        })?;
        let t = py_float_value(
            arr.first()
                .ok_or_else(|| traceback("IndexError", "list index out of range"))?,
        )?;
        let faces_val = arr
            .get(1)
            .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
        let mut twarze = Vec::new();
        match faces_val {
            Value::Array(fa) => {
                for f in fa {
                    let farr = f.as_array().ok_or_else(|| {
                        traceback(
                            "TypeError",
                            format!("'{}' object is not subscriptable", fjson::typ_pythona(f)),
                        )
                    })?;
                    let x0 = py_float_value(
                        farr.first()
                            .ok_or_else(|| traceback("IndexError", "list index out of range"))?,
                    )?;
                    let y0 = py_float_value(
                        farr.get(1)
                            .ok_or_else(|| traceback("IndexError", "list index out of range"))?,
                    )?;
                    let x1 = py_float_value(
                        farr.get(2)
                            .ok_or_else(|| traceback("IndexError", "list index out of range"))?,
                    )?;
                    let y1 = py_float_value(
                        farr.get(3)
                            .ok_or_else(|| traceback("IndexError", "list index out of range"))?,
                    )?;
                    let ruch = match farr.get(4) {
                        None | Some(Value::Null) => None,
                        Some(x) => Some(py_float_value(x)?),
                    };
                    twarze.push(RuchUst { x0, y0, x1, y1, ruch });
                }
            }
            x if !fjson::prawdziwa(x) => {}
            x => {
                return Err(traceback(
                    "TypeError",
                    format!("'{}' object is not iterable", fjson::typ_pythona(x)),
                ));
            }
        }
        probki.push(ProbkaUst { t, twarze });
    }
    Ok(UstaDane { probki })
}

// ---------------------------------------------------------------- przygotuj: mowa, sceny, arkusze, zdania, okna

fn wczytaj_json(path: &Path) -> Result<Value, BladSkryptu> {
    let tekst = przenosne::czytaj_tekst(path, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
    parsuj_json(&tekst).map_err(BladSkryptu::from)
}

pub(crate) fn analiza_mowy(src: &Path, od_nowa: bool) -> Result<Value, BladSkryptu> {
    let sp = edytor::speech_path(src);
    if sp.is_file() && !od_nowa {
        let d = wczytaj_json(&sp)?;
        let obj = obiekt_ref(&d)?;
        if obj.get("words").is_some_and(fjson::prawdziwa) {
            return Ok(d);
        }
    }
    let info = util::probe_edytor(src);
    let duration = info_duration(&info);
    let args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(src),
        "-vn".to_owned(),
        "-af".to_owned(),
        format!("silencedetect=noise={}dB:d={}", edytor::SILENCE_DB, edytor::SILENCE_MIN),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ];
    let out = Command::new(&args[0])
        .args(&args[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&args[0]))))?;
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if !out.status.success() {
        return Err(BladSkryptu::SystemExit(format!(
            "ffmpeg nie przeanalizował dźwięku: {}",
            trim_ogon(&stderr, 300)
        )));
    }
    let silences_raw = edytor::parse_silences(&stderr, duration);
    let stt = edytor::stt_bin();
    let Some(stt) = stt else {
        return Err(BladSkryptu::SystemExit(
            "brak jarvo-stt (rozpoznawanie mowy): bez słów nie wybierzesz fragmentów".to_owned(),
        ));
    };
    let words_v = {
        let tmp = utworz_tmp("tmp")?;
        let out_slow = tmp.0.join("slowa.json");
        let out_stt = Command::new(&stt)
            .arg(edytor::tekst_sciezki(src))
            .arg("--json")
            .arg(edytor::tekst_sciezki(&out_slow))
            .arg("--wyrownaj")
            .output()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&stt))))?;
        let stderr_stt = String::from_utf8_lossy(&out_stt.stderr).into_owned();
        if !out_stt.status.success() || !out_slow.is_file() {
            return Err(BladSkryptu::SystemExit(format!(
                "jarvo-stt: {}",
                trim_ogon(&stderr_stt, 300)
            )));
        }
        let tekst = przenosne::czytaj_tekst(&out_slow, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
        let v = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
        let obj = obiekt_ref(&v)?;
        match obj.get("words") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a.clone(),
            Some(x) if !fjson::prawdziwa(x) => Vec::new(),
            Some(x) => {
                return Err(traceback(
                    "TypeError",
                    format!("'{}' object is not iterable", fjson::typ_pythona(x)),
                ));
            }
        }
    };
    let words: Vec<Dane> = words_v.iter().map(edytor::dane_z_json).collect();
    let silences: Vec<Dane> = silences_raw
        .iter()
        .map(|p| {
            let a = p.first().copied().unwrap_or(0.0);
            let b = p.get(1).copied().unwrap_or(0.0);
            Dane::List(vec![Dane::Float(a), Dane::Float(b)])
        })
        .collect();
    let d = edytor::speech_data(&words, &silences, duration, None, 24.0, &[]);
    let d_val = edytor::json_z_dane(&d);
    let tekst = fjson::dumps(&d_val, false, false, None);
    przenosne::zapisz_platformowo(&sp, &tekst).map_err(BladSkryptu::from)?;
    let lines = d.get("lines").and_then(Dane::as_lista).cloned().unwrap_or_default();
    if !lines.is_empty() {
        let srt = edytor::to_srt(&lines);
        przenosne::zapisz_platformowo(&edytor::auto_srt_path(src), &srt).map_err(BladSkryptu::from)?;
    }
    Ok(d_val)
}

pub(crate) fn sceny(src: &Path, prog: f64) -> Result<Vec<f64>, BladSkryptu> {
    let vf = format!(
        "scale=320:-2,select='gt(scene,{})',showinfo",
        edytor::py_float_str(prog)
    );
    let args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(src),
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
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&args[0]))))?;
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

fn arkusze(src: &Path, dur: f64, out: &Path, na_arkusz: usize, kolumny: usize) -> Result<Vec<Value>, BladSkryptu> {
    let co = max_f64(5.0, dur / 72.0);
    let n = ((dur / co) as i64).max(1);
    fs::create_dir_all(out).map_err(|e| blad_sys(e, out))?;
    let info = util::probe_edytor(src);
    let sdr = info.get("sdr").and_then(Dane::as_str).unwrap_or("").to_owned();
    let mut wynik = Vec::new();
    let na = na_arkusz as i64;
    let mut k = 0usize;
    let mut first = 0i64;
    while first < n {
        let cnt = na.min(n - first);
        let dest = out.join(format!("arkusz-{}.jpg", k + 1));
        let t0 = first as f64 * co;
        let base = format!(
            "fps=1/{:.3},scale=320:-2{}",
            co,
            if sdr.is_empty() {
                String::new()
            } else {
                format!(",{sdr}")
            }
        );
        let label = format!(
            ",drawtext=text='%{{pts\\:hms\\:{:.3}}}'{}:x=4:y=4:fontsize=16:fontcolor=white:box=1:boxcolor=black@0.7:boxborderw=3",
            t0,
            wideo_lib::drawtext_kroj()
        );
        let rows = (cnt + kolumny as i64 - 1) / kolumny as i64;
        let tile = format!(",tile={}x{}:padding=4:color=0x0B0D12", kolumny, rows);
        let cmd: Vec<String> = vec![
            "ffmpeg".to_owned(),
            "-nostdin".to_owned(),
            "-loglevel".to_owned(),
            "error".to_owned(),
            "-y".to_owned(),
            "-ss".to_owned(),
            format!("{t0:.3}"),
            "-t".to_owned(),
            format!("{:.3}", cnt as f64 * co),
            "-i".to_owned(),
            edytor::tekst_sciezki(src),
        ];
        let mut args1 = cmd.clone();
        args1.extend([
            "-vf".to_owned(),
            format!("{base}{label}{tile}"),
            "-frames:v".to_owned(),
            "1".to_owned(),
            "-q:v".to_owned(),
            "3".to_owned(),
            edytor::tekst_sciezki(&dest),
        ]);
        let r = Command::new(&args1[0])
            .args(&args1[1..])
            .output()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&args1[0]))))?;
        if !r.status.success() {
            let mut args2 = cmd.clone();
            args2.extend([
                "-vf".to_owned(),
                format!("{base}{tile}"),
                "-frames:v".to_owned(),
                "1".to_owned(),
                "-q:v".to_owned(),
                "3".to_owned(),
                edytor::tekst_sciezki(&dest),
            ]);
            let r2 = Command::new(&args2[0])
                .args(&args2[1..])
                .output()
                .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&args2[0]))))?;
            if !r2.status.success() {
                let kod = r2.status.code().unwrap_or(1);
                return Err(blad_cmd(&args2, kod));
            }
        }
        let mut obj = Map::new();
        obj.insert("plik".to_owned(), Value::String(edytor::as_posix(&dest)));
        obj.insert("od".to_owned(), json_float(edytor::zaokraglij(t0, 1)));
        obj.insert("do".to_owned(), json_float(edytor::zaokraglij(t0 + cnt as f64 * co, 1)));
        obj.insert("co_s".to_owned(), json_float(edytor::zaokraglij(co, 1)));
        wynik.push(Value::Object(obj));
        first += na;
        k += 1;
    }
    Ok(wynik)
}

fn zdania(words: &[Slowo], max_gap: f64, max_dur: f64) -> Vec<Zdanie> {
    let mut out = Vec::new();
    let mut cur: Vec<(f64, f64, String)> = Vec::new();
    let flush = |cur: &mut Vec<(f64, f64, String)>, out: &mut Vec<Zdanie>| {
        if !cur.is_empty() {
            let od = cur[0].0;
            let do_ = cur[cur.len() - 1].1;
            let tekst = cur.iter().map(|w| w.2.clone()).collect::<Vec<_>>().join(" ");
            out.push(Zdanie { od, do_, tekst });
            cur.clear();
        }
    };
    for w in words {
        let a = w.start;
        let b = w.end;
        let t = w.tekst.clone();
        if !cur.is_empty() && (a - cur[cur.len() - 1].1 > max_gap || b - cur[0].0 > max_dur) {
            flush(&mut cur, &mut out);
        }
        let tekst = if edytor::is_filler(&t) {
            "(yyy)".to_owned()
        } else {
            t.clone()
        };
        cur.push((a, b, tekst));
        if t.ends_with('.') || t.ends_with('!') || t.ends_with('?') || t.ends_with('…') {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out
}

fn okna(zd: &[Zdanie], dl: f64) -> Vec<Okno> {
    let mut out: Vec<Okno> = Vec::new();
    for z in zd {
        if out.last().is_none_or(|o| z.od - o.od >= dl) {
            out.push(Okno {
                n: out.len() + 1,
                od: z.od,
                do_: z.do_,
                zdan: 0,
            });
        }
        if let Some(last) = out.last_mut() {
            last.do_ = z.do_;
            last.zdan += 1;
        }
    }
    out
}

fn okno_value(o: &Okno) -> Value {
    let mut m = Map::new();
    m.insert("n".to_owned(), Value::Number(Number::from(o.n as i64)));
    m.insert("od".to_owned(), json_float(o.od));
    m.insert("do".to_owned(), json_float(o.do_));
    m.insert("zdan".to_owned(), Value::Number(Number::from(o.zdan as i64)));
    Value::Object(m)
}

fn cmd_przygotuj(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let nagranie = arg_tekst(pola, "nagranie")?;
    let src = edytor::resolve_sciezki(&sciezka(&nagranie));
    if !src.is_file() {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma pliku: {}",
            edytor::tekst_sciezki(&src)
        )));
    }
    let out = sciezka(pola.get("out").and_then(Value::as_str).unwrap_or("out/wideo/klipy"));
    fs::create_dir_all(&out).map_err(|e| blad_sys(e, &out))?;
    let info = util::probe_edytor(&src);
    let dur = dane_float_truthy(info.get("duration"), 0.0);
    println!(
        "▶ mowa (Parakeet, ~1–2 min na 10 min nagrania): {}, {}",
        edytor::nazwa_sciezki(&src),
        mmss(dur)
    );
    let d = analiza_mowy(&src, flaga(pola, "od_nowa"))?;
    println!("▶ cięcia ujęć i arkusze klatek");
    let cuts = sceny(&src, 0.35)?;
    let sheets = if info_ma_wideo(&info) {
        arkusze(&src, dur, &out.join("klatki"), 24, 6)?
    } else {
        Vec::new()
    };
    let words_val = d.get("words").ok_or_else(|| traceback("KeyError", "'words'"))?;
    let words_count = words_val.as_array().map(|a| a.len()).unwrap_or(0);
    let words = slowa_z_value(words_val)?;
    let zd = zdania(&words, 1.0, 25.0);
    let mut pauzy: Vec<(f64, f64)> = Vec::new();
    for s in elementy_sekwencji(d.get("silences"))? {
        let arr = s.as_array().ok_or_else(|| {
            traceback(
                "TypeError",
                format!("'{}' object is not subscriptable", fjson::typ_pythona(&s)),
            )
        })?;
        let a = py_float_value(
            arr.first()
                .ok_or_else(|| traceback("IndexError", "list index out of range"))?,
        )?;
        let b = py_float_value(
            arr.get(1)
                .ok_or_else(|| traceback("IndexError", "list index out of range"))?,
        )?;
        if b - a >= 1.5 {
            pauzy.push((a, b));
        }
    }
    let ok = okna(&zd, OKNO);
    let mut lines: Vec<String> = vec![
        format!(
            "# Transkrypcja: {} · {} · {} słów · {} cięć ujęć · {} okien",
            edytor::nazwa_sciezki(&src),
            mmss(dur),
            words_count,
            cuts.len(),
            ok.len()
        ),
        "# [od–do w ŹRÓDLE] zdanie; (yyy) = wtrącenie; (pauza N s) = cisza ≥ 1,5 s".to_owned(),
        "# ## Okno N: ~90 s; każde oceniasz 0–100 w KANDYDACI.md (master prompt, krok 1)".to_owned(),
        String::new(),
    ];
    let mut pi = 0usize;
    let mut starty: Vec<Okno> = ok.clone();
    for z in &zd {
        while pi < pauzy.len() && pauzy[pi].0 < z.od {
            lines.push(format!("      (pauza {:.1} s)", pauzy[pi].1 - pauzy[pi].0));
            pi += 1;
        }
        if let Some(pos) = starty.iter().position(|o| o.od == z.od) {
            let o = starty.remove(pos);
            if o.n > 1 {
                lines.push(String::new());
            }
            lines.push(format!("## Okno {} [{}–{}]", o.n, mmss(o.od), mmss(o.do_)));
        }
        lines.push(format!("[{}–{}] {}", mmss(z.od), mmss(z.do_), z.tekst));
    }
    let transkrypcja = out.join("transkrypcja.txt");
    let tekst_tr = format!("{}\n", lines.join("\n"));
    przenosne::zapisz_platformowo(&transkrypcja, &tekst_tr).map_err(BladSkryptu::from)?;
    let mut res = Map::new();
    res.insert("zrodlo".to_owned(), Value::String(edytor::as_posix(&src)));
    res.insert("sek".to_owned(), json_float(edytor::zaokraglij(dur, 2)));
    res.insert(
        "w".to_owned(),
        info.get("w").map(edytor::json_z_dane).unwrap_or(Value::Null),
    );
    res.insert(
        "h".to_owned(),
        info.get("h").map(edytor::json_z_dane).unwrap_or(Value::Null),
    );
    res.insert(
        "fps".to_owned(),
        info.get("fps").map(edytor::json_z_dane).unwrap_or(Value::Null),
    );
    res.insert("slowa".to_owned(), Value::Number(Number::from(words_count as i64)));
    res.insert("zdania".to_owned(), Value::Number(Number::from(zd.len() as i64)));
    res.insert("okna".to_owned(), Value::Array(ok.iter().map(okno_value).collect()));
    res.insert(
        "ciecia_ujec".to_owned(),
        Value::Array(cuts.iter().map(|t| json_float(*t)).collect()),
    );
    res.insert("arkusze".to_owned(), Value::Array(sheets.clone()));
    res.insert(
        "mowa".to_owned(),
        Value::String(edytor::as_posix(&edytor::speech_path(&src))),
    );
    res.insert(
        "transkrypcja".to_owned(),
        Value::String(edytor::as_posix(&transkrypcja)),
    );
    let analiza = out.join("analiza.json");
    let tekst_an = fjson::dumps(&Value::Object(res), false, false, Some(1));
    przenosne::zapisz_platformowo(&analiza, &tekst_an).map_err(BladSkryptu::from)?;
    println!(
        "✓ {} ({} zdań, {} okien) · {} arkuszy klatek · {}",
        edytor::tekst_sciezki(&transkrypcja),
        zd.len(),
        ok.len(),
        sheets.len(),
        edytor::tekst_sciezki(&analiza)
    );
    println!(
        "Dalej: master prompt (skill clipmaker) → plan.json → jarvo skrypt klipy sprawdz → jarvo skrypt klipy zbuduj"
    );
    Ok(0)
}

// ---------------------------------------------------------------- plan: odczyt i sprawdzenie

fn wczytaj_plan_dict(plan: Value) -> Result<Value, BladSkryptu> {
    let obj = plan.as_object().ok_or_else(|| {
        traceback(
            "TypeError",
            format!("'{}' object is not a mapping", fjson::typ_pythona(&plan)),
        )
    })?;
    let mut out = obj.clone();
    let mut styl = Map::new();
    styl.insert("napisy".to_owned(), Value::String("karaoke".to_owned()));
    styl.insert("hl".to_owned(), Value::String(HL.to_owned()));
    styl.insert("tytul".to_owned(), Value::Bool(true));
    styl.insert("tytul_s".to_owned(), json_float(3.0));
    styl.insert("tnij_pauzy".to_owned(), json_float(0.6));
    styl.insert("bez_wtracen".to_owned(), Value::Bool(true));
    styl.insert("punch".to_owned(), Value::Bool(true));
    styl.insert("kadr_auto".to_owned(), Value::Bool(true));
    styl.insert("muzyka".to_owned(), Value::Null);
    styl.insert("muzyka_glosnosc".to_owned(), json_float(0.12));
    match obj.get("styl") {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) => {
            for (k, v) in m {
                styl.insert(k.clone(), v.clone());
            }
        }
        Some(v) if !fjson::prawdziwa(v) => {}
        Some(v) => {
            return Err(traceback(
                "TypeError",
                format!("'{}' object is not a mapping", fjson::typ_pythona(v)),
            ));
        }
    }
    out.insert("styl".to_owned(), Value::Object(styl));
    Ok(Value::Object(out))
}

fn wczytaj_plan(path: &Path) -> Result<Value, BladSkryptu> {
    let tekst = przenosne::czytaj_tekst(path, Kodowanie::Utf8, 10)
        .map_err(|e| BladSkryptu::SystemExit(format!("plan.json nie czyta się: {e}")))?;
    let plan = parsuj_json(&tekst).map_err(|e| BladSkryptu::SystemExit(format!("plan.json nie czyta się: {e}")))?;
    wczytaj_plan_dict(plan)
}

fn slowa_zrodla(src: &Path) -> Result<Vec<Slowo>, BladSkryptu> {
    let sp = edytor::speech_path(src);
    if !sp.is_file() {
        return Err(BladSkryptu::SystemExit(format!(
            "brak {}: najpierw jarvo skrypt klipy przygotuj {}",
            edytor::nazwa_sciezki(&sp),
            edytor::tekst_sciezki(src)
        )));
    }
    let v = wczytaj_json(&sp)?;
    let obj = obiekt_ref(&v)?;
    let words_v = match obj.get("words") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) => a.clone(),
        Some(x) if !fjson::prawdziwa(x) => return Ok(Vec::new()),
        Some(x) => {
            return Err(traceback(
                "TypeError",
                format!("'{}' object is not iterable", fjson::typ_pythona(x)),
            ));
        }
    };
    let dane: Vec<Dane> = words_v.iter().map(edytor::dane_z_json).collect();
    parse_slowa_dane(&dane)
}

fn tokeny(tekst: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut cur = String::new();
    for c in tekst.to_lowercase().chars() {
        if c.is_alphanumeric() || c == '_' {
            cur.push(c);
        } else if !cur.is_empty() {
            if cur.chars().count() > 2 {
                out.insert(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if !cur.is_empty() && cur.chars().count() > 2 {
        out.insert(cur);
    }
    out
}

fn powtarza_mowe(tytul: &str, words: &[Slowo], od: f64, okno: f64) -> bool {
    let tt = tokeny(tytul);
    let mowa_tekst = words
        .iter()
        .filter(|w| od - 0.05 <= w.start && w.start < od + okno)
        .map(|w| w.tekst.clone())
        .collect::<Vec<_>>()
        .join(" ");
    let mowa = tokeny(&mowa_tekst);
    tt.len() >= 2 && tt.intersection(&mowa).count() as f64 / tt.len() as f64 >= 0.6
}

fn dosun(t: f64, words: &[Slowo], koniec: bool, dur: Option<f64>) -> f64 {
    let i = words.iter().position(|w| w.start + 0.01 < t && t < w.end - 0.01);
    let Some(i) = i else {
        return t;
    };
    let mid = (words[i].start + words[i].end) / 2.0;

    let nowy = if !koniec {
        let j = if mid >= t { i } else { i + 1 };
        if j >= words.len() {
            return t;
        }
        let s = words[j].start;
        let przerwa = s - if j > 0 { words[j - 1].end } else { 0.0 };
        s - min_f64(LEAD, max_f64(0.0, przerwa) / 2.0)
    } else {
        let j = if mid < t { i as isize } else { i as isize - 1 };
        if j < 0 {
            return t;
        }
        let j = j as usize;
        let e = words[j].end;
        let nastepny = if j + 1 < words.len() {
            words[j + 1].start
        } else {
            match dur {
                Some(d) if d != 0.0 => d,
                _ => e + 2.0 * TAIL,
            }
        };
        let przerwa = nastepny - e;
        e + min_f64(TAIL, max_f64(0.0, przerwa) / 2.0)
    };
    if (nowy - t).abs() > 1.5 {
        return t;
    }
    let gorna = match dur {
        Some(d) if d != 0.0 => d,
        _ => nowy,
    };
    edytor::zaokraglij(min_f64(max_f64(nowy, 0.0), gorna), 3)
}

fn granice(od: f64, do_: f64, words: &[Slowo], dur: Option<f64>) -> (f64, f64) {
    let a = dosun(od, words, false, dur);
    let b = dosun(do_, words, true, dur);
    if b - a >= 0.3 { (a, b) } else { (od, do_) }
}

fn wspolne(a: &[(f64, f64)], b: &[(f64, f64)]) -> f64 {
    let mut s = 0.0;
    for &(x1, y1) in a {
        for &(x2, y2) in b {
            s += max_f64(0.0, min_f64(y1, y2) - max_f64(x1, x2));
        }
    }
    s
}

type WynikPlanu = (Vec<String>, Vec<String>, Option<KontekstPlan>);

fn sprawdz_plan(plan: &Value) -> Result<WynikPlanu, BladSkryptu> {
    let mut bledy: Vec<String> = Vec::new();
    let mut uwagi: Vec<String> = Vec::new();
    let zrodlo_txt = match plan.get("zrodlo") {
        Some(v) if fjson::prawdziwa(v) => py_str_value(v),
        _ => String::new(),
    };
    let src = sciezka(&zrodlo_txt);
    if !src.is_file() {
        return Ok((
            vec![format!("nie ma źródła: {}", edytor::tekst_sciezki(&src))],
            Vec::new(),
            None,
        ));
    }
    let info = util::probe_edytor(&src);
    let dur = match info.get("duration") {
        Some(v) if v.prawda() => edytor::float_z_dane(v).unwrap_or(0.0),
        _ => 0.0,
    };
    let words = slowa_zrodla(&src)?;
    let rolki = elementy_sekwencji(plan.get("rolki"))?;
    let styl = match plan.get("styl") {
        Some(Value::Object(m)) => Some(m),
        None | Some(Value::Null) => None,
        Some(v) if !fjson::prawdziwa(v) => None,
        Some(v) => {
            return Err(traceback(
                "AttributeError",
                format!("'{}' object has no attribute 'get'", fjson::typ_pythona(v)),
            ));
        }
    };
    let napisy_ok = match styl.and_then(|m| m.get("napisy")) {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.as_str() == "karaoke" || s.as_str() == "zwykle",
        _ => false,
    };
    if !napisy_ok {
        bledy.push("styl.napisy: karaoke, zwykle albo null".to_owned());
    }
    let punch_ok = match styl.and_then(|m| m.get("punch")) {
        None => true,
        Some(Value::Null) | Some(Value::Bool(_)) => true,
        Some(Value::String(s)) => s.as_str() == "akcenty" || s.as_str() == "ciecia",
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x == 0.0 || x == 1.0),
        _ => false,
    };
    if !punch_ok {
        bledy.push(
            "styl.punch: true (zbliżenia na akcentach), \"ciecia\" (co drugie ujęcie po cięciu) albo false".to_owned(),
        );
    }
    if rolki.is_empty() || rolki.len() > 12 {
        bledy.push(format!("rolek: {} (dozwolone 1–12)", rolki.len()));
    }
    let mut slugi: HashSet<String> = HashSet::new();
    let mut czasy: Vec<(usize, Vec<(f64, f64)>)> = Vec::new();
    for (idx, r) in rolki.iter().enumerate() {
        let n = idx + 1;
        let r_obj = obiekt_ref(r)?;
        let tag = format!("rolka {n} ({})", py_opt_str(r_obj.get("slug")));
        let slug = match r_obj.get("slug") {
            Some(v) if fjson::prawdziwa(v) => py_str_value(v),
            _ => String::new(),
        };
        if !RE_SLUG.is_match(&slug) {
            bledy.push(format!("{tag}: slug tylko a-z, 0-9 i „-”, do 40 znaków"));
        }
        if !slugi.insert(slug.clone()) {
            bledy.push(format!("{tag}: slug się powtarza"));
        }
        let fmt_val = wybierz_format(plan, r);
        let fmt_ok = match &fmt_val {
            Value::String(s) => FORMATY.iter().any(|(k, _)| *k == s.as_str()),
            _ => false,
        };
        if !fmt_ok {
            let dozwolone = FORMATY.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(", ");
            bledy.push(format!(
                "{tag}: format {} (dozwolone: {dozwolone})",
                py_repr_value(&fmt_val)
            ));
        }
        let segs = elementy_sekwencji(r_obj.get("segmenty"))?;
        if segs.is_empty() || segs.len() > 3 {
            bledy.push(format!("{tag}: segmentów {} (dozwolone 1–3)", segs.len()));
        }
        let mut suma = 0.0f64;
        let mut prev = -1.0f64;
        let mut cz: Vec<(f64, f64)> = Vec::new();
        for s in &segs {
            let s_obj = obiekt_ref(s)?;
            let od = opt_float_py(s_obj.get("od"), -1.0)?;
            let do_ = opt_float_py(s_obj.get("do"), -1.0)?;
            if !(0.0 <= od && od < do_ && do_ <= dur + 0.05) {
                bledy.push(format!(
                    "{tag}: segment {}–{} poza nagraniem (0–{:.1} s) albo od ≥ do",
                    edytor::py_float_str(od),
                    edytor::py_float_str(do_),
                    dur
                ));
                continue;
            }
            if od < prev {
                uwagi.push(format!(
                    "{tag}: segmenty nie idą po kolei w źródle: upewnij się, że sens się nie zmienia"
                ));
            }
            prev = do_;
            suma += do_ - od;
            cz.push((od, do_));
            for k in ["fx", "fy"] {
                if let Some(v) = s_obj.get(k) {
                    let fv = py_float_value(v)?;
                    if !(0.0..=1.0).contains(&fv) {
                        bledy.push(format!("{tag}: {k}={} (0–1)", py_str_value(v)));
                    }
                }
            }
            if let Some(v) = s_obj.get("zoom") {
                let fv = py_float_value(v)?;
                if !(1.0..=3.0).contains(&fv) {
                    bledy.push(format!("{tag}: zoom={} (1–3)", py_str_value(v)));
                }
            }
            for (t, gdzie) in [(od, "początek"), (do_, "koniec")] {
                let w = words.iter().find(|w| w.start + 0.05 < t && t < w.end - 0.05);
                if let Some(w) = w {
                    let nowy = dosun(t, &words, gdzie == "koniec", Some(dur));
                    let dalej = if nowy != t {
                        format!(": zbuduj dosunie granicę do przerwy, {nowy:.2} s")
                    } else {
                        ": przesuń granicę do przerwy między słowami".to_owned()
                    };
                    uwagi.push(format!(
                        "{tag}: {gdzie} {t:.2} s tnie słowo „{}” ({:.2}–{:.2}){dalej}",
                        w.tekst, w.start, w.end
                    ));
                }
            }
        }
        czasy.push((n, cz));
        if !segs.is_empty() && bledy.is_empty() {
            if !(8.0..=90.0).contains(&suma) {
                bledy.push(format!("{tag}: długość {suma:.1} s (dozwolone 8–90, najlepiej 20–60)"));
            } else if !(20.0..=60.0).contains(&suma) {
                uwagi.push(format!("{tag}: długość {suma:.1} s poza 20–60 s"));
            }
            let s0 = obiekt_ref(&segs[0])?;
            let od0 = opt_float_py(s0.get("od"), -1.0)?;
            let do0 = opt_float_py(s0.get("do"), -1.0)?;
            let start_txt = words
                .iter()
                .filter(|w| od0 - 0.05 <= w.start && w.start < do0)
                .map(|w| w.tekst.clone())
                .collect::<Vec<_>>()
                .join(" ");
            let start_low: String = start_txt.chars().take(40).collect::<String>().to_lowercase();
            if ZLE_STARTY.iter().any(|p| start_low.starts_with(*p)) {
                let poczatek: String = start_low.chars().take(20).collect();
                uwagi.push(format!(
                    "{tag}: zaczyna się od „{poczatek}…”: hook powinien być pierwszym zdaniem"
                ));
            }
        }
        let tytul = match r_obj.get("tytul") {
            Some(v) if fjson::prawdziwa(v) => py_str_value(v),
            _ => String::new(),
        };
        if !segs.is_empty() && bledy.is_empty() && !tytul.is_empty() {
            let s0 = obiekt_ref(&segs[0])?;
            let od0 = opt_float_py(s0.get("od"), -1.0)?;
            if powtarza_mowe(&tytul, &words, od0, 4.0) {
                uwagi.push(format!(
                    "{tag}: tytuł powtarza pierwsze zdanie mówione: tekst na ekranie ma dokładać stawkę albo wywołać odbiorcę (skill hooki)"
                ));
            }
        }
        let tytul_dlugosc = tytul.chars().count();
        if tytul_dlugosc > 60 {
            bledy.push(format!("{tag}: tytuł ma {tytul_dlugosc} znaków (do 60)"));
        } else if tytul.split_whitespace().count() > 7 {
            uwagi.push(format!(
                "{tag}: tytuł ma {} słów (na ekran najlepiej ≤ 6)",
                tytul.split_whitespace().count()
            ));
        }
        let oc_opt = match r_obj.get("oceny") {
            Some(v) if fjson::prawdziwa(v) => Some(v),
            _ => None,
        };
        if let Some(oc_val) = oc_opt {
            let oc = oc_val.as_object().ok_or_else(|| {
                traceback(
                    "AttributeError",
                    format!("'{}' object has no attribute 'values'", fjson::typ_pythona(oc_val)),
                )
            })?;
            if !oc.is_empty() {
                let mut sum = 0.0f64;
                for v in oc.values() {
                    sum += py_float_value(v)?;
                }
                let sr = sum / oc.len() as f64;
                let hook = match oc.get("hook") {
                    None => 10.0,
                    Some(v) => py_float_value(v)?,
                };
                if sr < 7.0 || hook < 7.0 {
                    uwagi.push(format!(
                        "{tag}: oceny poniżej progu (średnia {sr:.1}, hook {}): master prompt mówi ≥ 7",
                        py_opt_str(oc.get("hook"))
                    ));
                }
            }
        }
    }
    for i in 0..czasy.len() {
        for j in (i + 1)..czasy.len() {
            let (na, a) = &czasy[i];
            let (nb, b) = &czasy[j];
            let krotsza = min_f64(
                a.iter().map(|(x, y)| *y - *x).sum::<f64>(),
                b.iter().map(|(x, y)| *y - *x).sum::<f64>(),
            );
            if !a.is_empty() && !b.is_empty() && krotsza > 0.0 {
                let w = wspolne(a, b) / krotsza;
                if w > WSPOLNE {
                    uwagi.push(format!(
                        "rolki {na} i {nb} dzielą {:.0}% materiału źródła (master prompt: najwyżej ~20%): zostaw mocniejszą albo napisz w KANDYDACI.md, że to wersje A/B",
                        w * 100.0
                    ));
                }
            }
        }
    }
    let konce: Vec<f64> = czasy.iter().flat_map(|(_, cz)| cz.iter().map(|(_, y)| *y)).collect();
    let poczatki: Vec<f64> = czasy.iter().flat_map(|(_, cz)| cz.iter().map(|(x, _)| *x)).collect();
    if dur >= 600.0 && czasy.len() >= 3 && !konce.is_empty() {
        let max_k = konce.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let min_p = poczatki.iter().copied().fold(f64::INFINITY, f64::min);
        let polowa = if max_k <= dur / 2.0 {
            "pierwszej"
        } else if min_p >= dur / 2.0 {
            "drugiej"
        } else {
            ""
        };
        if !polowa.is_empty() {
            uwagi.push(format!(
                "wszystkie rolki z {polowa} połowy nagrania: oceń okna z drugiej części (transkrypcja.txt, „## Okno N”) i weź z niej rolkę, jeśli któreś ma ocenę jak wybrane"
            ));
        }
    }
    Ok((bledy, uwagi, Some(KontekstPlan { src, dur, words, info })))
}

fn cmd_sprawdz(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let plan_arg = arg_tekst(pola, "plan")?;
    let plan = wczytaj_plan(&sciezka(&plan_arg))?;
    let (bledy, uwagi, _) = sprawdz_plan(&plan)?;
    for u in &uwagi {
        println!("  ⚠ {u}");
    }
    for b in &bledy {
        println!("  ✗ {b}");
    }
    println!("Plan: {} błędów, {} uwag", bledy.len(), uwagi.len());
    Ok(if bledy.is_empty() { 0 } else { 1 })
}

// ---------------------------------------------------------------- zbuduj: kadr na twarz, akcenty, projekt

fn fragmenty(od: f64, do_: f64, words: &[Slowo], prog: Option<f64>, bez_wtracen: bool) -> Vec<(f64, f64)> {
    let ws: Vec<&Slowo> = words
        .iter()
        .filter(|w| {
            let mid = (w.start + w.end) / 2.0;
            od <= mid && mid < do_ && !(bez_wtracen && edytor::is_filler(&w.tekst))
        })
        .collect();
    let prog = match prog {
        Some(p) if p != 0.0 => Some(p),
        _ => None,
    };
    let Some(prog) = prog else {
        return vec![(od, do_)];
    };
    if ws.is_empty() {
        return vec![(od, do_)];
    }
    let mut out: Vec<[f64; 2]> = vec![[max_f64(od, ws[0].start - PRZED), ws[0].end]];
    for w in ws.iter().skip(1) {
        let ostatni = out.len() - 1;
        if w.start - out[ostatni][1] > prog {
            out[ostatni][1] = min_f64(do_, out[ostatni][1] + ODDECH / 2.0);
            out.push([max_f64(od, w.start - ODDECH / 2.0), w.end]);
        } else {
            out[ostatni][1] = w.end;
        }
    }
    if let Some(last) = out.last_mut() {
        last[1] = min_f64(do_, last[1] + PO);
    }
    let mut merged: Vec<[f64; 2]> = Vec::new();
    for [a, b] in out {
        let doklej = merged.last().is_some_and(|last| b - a < 0.35 || a - last[1] < 0.05);
        if doklej {
            if let Some(last) = merged.last_mut() {
                last[1] = b;
            }
        } else {
            merged.push([a, b]);
        }
    }
    merged
        .into_iter()
        .map(|[a, b]| (edytor::zaokraglij(a, 3), edytor::zaokraglij(b, 3)))
        .collect()
}

pub(crate) fn twarze_zrodla(
    src: &Path,
    odcinki: &[(f64, f64)],
    polecenie: &str,
    chwile: Option<&[f64]>,
) -> Option<Value> {
    if odcinki.is_empty() && chwile.is_none_or(|c| c.is_empty()) {
        return None;
    }
    let wynik = if let Some(ch) = chwile.filter(|c| !c.is_empty()) {
        let ch_r: Vec<f64> = ch.iter().map(|t| edytor::zaokraglij(*t, 3)).collect();
        twarze::ocen(src, &ch_r)
    } else {
        let odc_r: Vec<(f64, f64)> = odcinki
            .iter()
            .map(|&(a, b)| (edytor::zaokraglij(a, 3), edytor::zaokraglij(b, 3)))
            .collect();
        match polecenie {
            "usta" => twarze::usta(src, &odc_r, TWARZE_USTA_CO),
            "ocen" => twarze::ocen(src, &[]),
            _ => twarze::wykryj(src, &odc_r, TWARZE_CO),
        }
    };
    match wynik {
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
            eprintln!("uwaga: wykrywanie twarzy niedostępne ({powod}); kadr z planu albo środek");
            None
        }
    }
}

fn sledz(probki: &[ProbkaTwarzy]) -> Vec<(f64, Option<Vec<f64>>, usize)> {
    let mut out: Vec<(f64, Option<Vec<f64>>, usize)> = Vec::new();
    let mut cur: Option<Vec<f64>> = None;
    let mut kand: Option<Vec<f64>> = None;
    let mut od = 0usize;
    let mut n = 0usize;
    for probka in probki {
        let t = probka.t;
        if probka.twarze.is_empty() {
            out.push((t, cur.clone(), n));
            continue;
        }
        let mut best_idx = 0usize;
        let mut best_key = f64::NEG_INFINITY;
        for (fi, f) in probka.twarze.iter().enumerate() {
            let area = (face_at(f, 2) - face_at(f, 0)) * (face_at(f, 3) - face_at(f, 1));
            let bonus = if cur
                .as_ref()
                .is_some_and(|c| twarze::ta_sama(f.as_slice(), c.as_slice()))
            {
                BONUS
            } else {
                1.0
            };
            let key = area * bonus;
            if key > best_key {
                best_key = key;
                best_idx = fi;
            }
        }
        let best = probka.twarze[best_idx].clone();
        if cur.is_none()
            || cur
                .as_ref()
                .is_some_and(|c| twarze::ta_sama(best.as_slice(), c.as_slice()))
        {
            cur = Some(best);
            kand = None;
        } else {
            if !kand
                .as_ref()
                .is_some_and(|k| twarze::ta_sama(best.as_slice(), k.as_slice()))
            {
                od = out.len();
            }
            kand = Some(best.clone());
            if out.len() + 1 - od >= ZMIANA {
                cur = Some(best.clone());
                kand = None;
                n += 1;
                for (k, x) in out.iter_mut().enumerate().skip(od) {
                    let znaleziona = probki.get(k).and_then(|p| {
                        p.twarze
                            .iter()
                            .find(|f| twarze::ta_sama(f.as_slice(), best.as_slice()))
                            .cloned()
                    });
                    x.1 = Some(znaleziona.unwrap_or_else(|| best.clone()));
                    x.2 = n;
                }
            } else {
                let nowa = probka
                    .twarze
                    .iter()
                    .find(|f| {
                        cur.as_ref()
                            .is_some_and(|c| twarze::ta_sama(f.as_slice(), c.as_slice()))
                    })
                    .cloned();
                if let Some(f) = nowa {
                    cur = Some(f);
                }
            }
        }
        out.push((t, cur.clone(), n));
    }
    out
}

fn ustawienia(slad: &[(f64, Option<Vec<f64>>, usize)], szer: f64) -> Vec<Ustawienie> {
    let mut out: Vec<Ustawienie> = Vec::new();
    let mut xs: Vec<f64> = Vec::new();
    let mut ys: Vec<f64> = Vec::new();
    let mut ost: Option<usize> = None;
    let mut daleko: Vec<(f64, f64, f64)> = Vec::new();
    for (t, f, nr) in slad {
        let Some(f) = f else {
            continue;
        };
        let (x, y) = (
            (face_at(f, 0) + face_at(f, 2)) / 2.0,
            (face_at(f, 1) + face_at(f, 3)) / 2.0,
        );
        let t = *t;
        let nr = *nr;
        if !out.is_empty() && Some(nr) != ost {
            out.push(Ustawienie { od: t, x, y });
            xs = vec![x];
            ys = vec![y];
            daleko.clear();
        } else if !out.is_empty() {
            let mut sx = xs.clone();
            sort_f64(&mut sx);
            let med = sx[sx.len() / 2];
            if (x - med).abs() > ODEJSCIE * szer {
                daleko.push((t, x, y));
                if daleko.len() >= ZMIANA {
                    out.push(Ustawienie { od: daleko[0].0, x, y });
                    xs = daleko.iter().map(|d| d.1).collect();
                    ys = daleko.iter().map(|d| d.2).collect();
                    daleko.clear();
                }
            } else {
                xs.push(x);
                ys.push(y);
                daleko.clear();
            }
        } else {
            out.push(Ustawienie { od: t, x, y });
            xs.push(x);
            ys.push(y);
            daleko.clear();
        }
        ost = Some(nr);
        if let Some(last) = out.last_mut() {
            let mut sx = xs.clone();
            sort_f64(&mut sx);
            let mut sy = ys.clone();
            sort_f64(&mut sy);
            last.x = sx[sx.len() / 2];
            last.y = sy[sy.len() / 2];
        }
    }
    if let Some(first) = out.first_mut()
        && let Some((t0, _, _)) = slad.first()
    {
        first.od = *t0;
    }
    out
}

fn kilka_osob(probki: &[ProbkaTwarzy]) -> bool {
    let mut n = 0usize;
    for p in probki {
        if p.twarze.is_empty() {
            continue;
        }
        let max_area = p
            .twarze
            .iter()
            .map(|f| (face_at(f, 2) - face_at(f, 0)) * (face_at(f, 3) - face_at(f, 1)))
            .fold(f64::NEG_INFINITY, f64::max);
        let ile = p
            .twarze
            .iter()
            .filter(|f| {
                let area = (face_at(f, 2) - face_at(f, 0)) * (face_at(f, 3) - face_at(f, 1));
                area >= 0.35 * max_area
            })
            .count();
        if ile >= 2 {
            n += 1;
        }
    }
    !probki.is_empty() && n as f64 >= KILKA * probki.len() as f64
}

fn centyl(v: &[f64], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    sort_f64(&mut s);
    let idx = ((q * (s.len() - 1) as f64 + 0.5) as i64).max(0) as usize;
    s[idx.min(s.len() - 1)]
}

type Mowiacy = (Vec<(f64, Option<usize>)>, BTreeMap<usize, (f64, f64)>);

fn mowiacy(usta: &[ProbkaUst], words: &[Slowo]) -> Mowiacy {
    let mut osoby: BTreeMap<usize, [f64; 3]> = BTreeMap::new();
    let mut ruchy: Vec<(f64, BTreeMap<usize, f64>)> = Vec::new();
    for probka in usta {
        let mut r: BTreeMap<usize, f64> = BTreeMap::new();
        for f in &probka.twarze {
            let x = (f.x0 + f.x1) / 2.0;
            let y = (f.y0 + f.y1) / 2.0;
            let fw = f.x1 - f.x0;
            let mut o_opt: Option<usize> = None;
            let mut best_d = f64::INFINITY;
            for (&k, v) in osoby.iter() {
                let d = (v[0] - x).abs() + (v[1] - y).abs();
                if d < best_d {
                    best_d = d;
                    o_opt = Some(k);
                }
            }
            let o = match o_opt {
                None => {
                    let id = osoby.len();
                    osoby.insert(id, [x, y, fw]);
                    id
                }
                Some(k) => {
                    let v = match osoby.get(&k) {
                        Some(v) => *v,
                        None => [x, y, fw],
                    };
                    if (v[0] - x).abs() > 0.6 * max_f64(fw, v[2]) || (v[1] - y).abs() > 0.6 * max_f64(fw, v[2]) {
                        let id = osoby.len();
                        osoby.insert(id, [x, y, fw]);
                        id
                    } else {
                        osoby.insert(k, [0.8 * v[0] + 0.2 * x, 0.8 * v[1] + 0.2 * y, 0.8 * v[2] + 0.2 * fw]);
                        k
                    }
                }
            };
            if let Some(ruch) = f.ruch {
                let pop = r.get(&o).copied().unwrap_or(0.0);
                let m = if ruch > pop { ruch } else { pop };
                r.insert(o, m);
            }
        }
        ruchy.push((probka.t, r));
    }
    if ruchy.is_empty() {
        return (Vec::new(), BTreeMap::new());
    }
    let t0 = ruchy[0].0;
    let t1 = ruchy[ruchy.len() - 1].0;
    let mut okna: Vec<(f64, BTreeMap<usize, f64>, bool)> = Vec::new();
    let mut k = 0i64;
    while t0 + k as f64 * OKNO_MOWY <= t1 {
        let a = t0 + k as f64 * OKNO_MOWY;
        let b = a + OKNO_MOWY;
        let w_oknie: Vec<&BTreeMap<usize, f64>> = ruchy
            .iter()
            .filter(|(t, _)| a <= *t && *t < b)
            .map(|(_, r)| r)
            .collect();
        let mut sr: BTreeMap<usize, f64> = BTreeMap::new();
        for o in osoby.keys() {
            let mut suma = 0.0;
            let mut n = 0usize;
            for r in &w_oknie {
                if let Some(v) = r.get(o) {
                    suma += *v;
                    n += 1;
                }
            }
            if n > 0 {
                sr.insert(*o, suma / n as f64);
            }
        }
        let mowa = words.iter().any(|w| w.start < b && w.end > a);
        okna.push((a, sr, mowa));
        k += 1;
    }
    let mut vals: Vec<f64> = Vec::new();
    for (_, sr, mowa) in &okna {
        if *mowa {
            vals.extend(sr.values().copied());
        }
    }
    let podloga = max_f64(1e-3, 0.25 * centyl(&vals, 0.5));
    let mut zakres: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
    for o in osoby.keys() {
        let v: Vec<f64> = okna.iter().filter_map(|(_, sr, _)| sr.get(o).copied()).collect();
        let p20 = centyl(&v, 0.2);
        let p80 = centyl(&v, 0.8);
        let spoczynek = min_f64(p20, 0.5 * p80);
        zakres.insert(*o, (spoczynek, max_f64(p80 - spoczynek, podloga)));
    }
    let mut werdykty: Vec<Option<usize>> = Vec::new();
    for (_, sr, mowa) in &okna {
        let mut norm: Vec<(f64, usize)> = sr
            .iter()
            .map(|(o, v)| {
                let z = match zakres.get(o) {
                    Some(z) => *z,
                    None => (0.0, 1.0),
                };
                (max_f64(0.0, (*v - z.0) / z.1), *o)
            })
            .collect();
        norm.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(Ordering::Equal)
                .then_with(|| b.1.cmp(&a.1))
        });
        if !*mowa || norm.is_empty() {
            werdykty.push(None);
        } else if norm.len() == 1 || (norm[0].0 - norm[1].0 >= PRZEWAGA && norm[0].0 >= 1.3 * norm[1].0) {
            werdykty.push(Some(norm[0].1));
        } else {
            werdykty.push(None);
        }
    }
    let mut out: Vec<Option<usize>> = Vec::new();
    let mut cur: Option<usize> = None;
    let mut kand: Option<usize> = None;
    let mut od = 0usize;
    for (i, &v) in werdykty.iter().enumerate() {
        if v.is_some() && v != cur {
            if v != kand {
                kand = v;
                od = i;
            }
            let count = werdykty[od..=i].iter().filter(|x| **x == v).count();
            if count >= ZMIANA || cur.is_none() {
                cur = v;
                kand = None;
                for x in out.iter_mut().skip(od) {
                    *x = cur;
                }
            }
        } else if v == cur {
            kand = None;
        }
        out.push(cur);
    }
    if !out.is_empty() && out[0].is_none() {
        let pierwszy: Option<usize> = out.iter().filter_map(|x| *x).next();
        out = out
            .into_iter()
            .map(|x| if x.is_none() { pierwszy } else { x })
            .collect();
    }
    let wynik: Vec<(f64, Option<usize>)> = okna.iter().map(|(a, _, _)| *a).zip(out.iter().copied()).collect();
    let osoby_wynik: BTreeMap<usize, (f64, f64)> = osoby.iter().map(|(k, v)| (*k, (v[0], v[1]))).collect();
    (wynik, osoby_wynik)
}

fn na_mowiacego(
    probki: &[ProbkaTwarzy],
    kto: &[(f64, Option<usize>)],
    osoby: &BTreeMap<usize, (f64, f64)>,
) -> Vec<ProbkaTwarzy> {
    let mut out = Vec::with_capacity(probki.len());
    for p in probki {
        let mut o_opt: Option<usize> = None;
        let mut znaleziono = false;
        for (a, o) in kto.iter().rev() {
            if *a <= p.t + 1e-6 {
                o_opt = *o;
                znaleziono = true;
                break;
            }
        }
        if !znaleziono {
            o_opt = kto.first().and_then(|x| x.1);
        }
        let Some(o) = o_opt else {
            out.push(p.clone());
            continue;
        };
        let Some(&(x, y)) = osoby.get(&o) else {
            out.push(p.clone());
            continue;
        };
        if p.twarze.is_empty() {
            out.push(p.clone());
            continue;
        }
        let mut best_idx = 0usize;
        let mut best_d = f64::INFINITY;
        for (fi, f) in p.twarze.iter().enumerate() {
            let d =
                ((face_at(f, 0) + face_at(f, 2)) / 2.0 - x).abs() + ((face_at(f, 1) + face_at(f, 3)) / 2.0 - y).abs();
            if d < best_d {
                best_d = d;
                best_idx = fi;
            }
        }
        let f = &p.twarze[best_idx];
        let cx = (face_at(f, 0) + face_at(f, 2)) / 2.0;
        let fw = face_at(f, 2) - face_at(f, 0);
        let wybrane = if (cx - x).abs() < 0.6 * fw + 0.05 {
            vec![f.clone()]
        } else {
            p.twarze.clone()
        };
        out.push(ProbkaTwarzy {
            t: p.t,
            twarze: wybrane,
        });
    }
    out
}

fn ogniskowa(x: f64, y: f64, kadr_w: i64, kadr_h: i64, zoom: f64, sw: f64, sh: f64) -> (f64, f64) {
    let k = max_f64(kadr_w as f64 * zoom / sw, kadr_h as f64 * zoom / sh);
    let iw = sw * k;
    let ih = sh * k;
    let fx = if iw - kadr_w as f64 > 1.0 {
        (x * iw - kadr_w as f64 / 2.0) / (iw - kadr_w as f64)
    } else {
        0.5
    };
    let fy = if ih - kadr_h as f64 > 1.0 {
        (y * ih - KADR_Y * kadr_h as f64) / (ih - kadr_h as f64)
    } else {
        0.5
    };
    (
        edytor::zaokraglij(min_f64(1.0, max_f64(0.0, fx)), 3),
        edytor::zaokraglij(min_f64(1.0, max_f64(0.0, fy)), 3),
    )
}

fn podziel(a: f64, b: f64, ust: &[Ustawienie], words: &[Slowo]) -> Vec<(f64, f64, Option<Ustawienie>)> {
    if ust.is_empty() {
        return vec![(a, b, None)];
    }
    let mut tniemy: Vec<f64> = vec![a];
    for u in ust.iter().skip(1) {
        if a + 0.8 <= u.od && u.od <= b - 0.8 {
            let mut luki: Vec<(f64, f64)> = Vec::new();
            for para in words.windows(2) {
                let w1 = &para[0];
                let w2 = &para[1];
                let mid = (w1.end + w2.start) / 2.0;
                if (mid - u.od).abs() <= 0.75 && a + 0.8 <= w1.end && w1.end <= b - 0.8 {
                    luki.push((edytor::zaokraglij(w2.start - w1.end, 2), mid));
                }
            }
            let t = if luki.is_empty() {
                u.od
            } else {
                let mut best = luki[0];
                let mut best_key = (best.0, -(best.1 - u.od).abs());
                for &g in luki.iter().skip(1) {
                    let key = (g.0, -(g.1 - u.od).abs());
                    let greater = key.0 > best_key.0 || (key.0 == best_key.0 && key.1 > best_key.1);
                    if greater {
                        best = g;
                        best_key = key;
                    }
                }
                best.1
            };
            if t - tniemy[tniemy.len() - 1] >= 0.8 {
                tniemy.push(edytor::zaokraglij(t, 3));
            }
        }
    }
    tniemy.push(b);
    let mut out = Vec::new();
    for para in tniemy.windows(2) {
        let t0 = para[0];
        let t1 = para[1];
        let mid = (t0 + t1) / 2.0;
        let mut wybrane: Option<&Ustawienie> = None;
        for u in ust {
            if u.od <= mid {
                match wybrane {
                    None => wybrane = Some(u),
                    Some(w) if u.od > w.od => wybrane = Some(u),
                    _ => {}
                }
            }
        }
        let wybrane = match wybrane {
            Some(u) => u,
            None => &ust[0],
        };
        out.push((t0, t1, Some(wybrane.clone())));
    }
    out
}

fn slowa_rolki(clips: &[Dane], words: &[Slowo], glosy: Option<&HashMap<String, f64>>) -> Vec<SlowoRolki> {
    let mut out = Vec::new();
    let mut s = 0.0f64;
    for c in clips {
        let c_in = edytor::float_or(c.get("in"), 0.0);
        let c_out = edytor::float_or(c.get("out"), 0.0);
        for w in words {
            let mid = (w.start + w.end) / 2.0;
            if c_in <= mid && mid < c_out {
                let t0 = s + max_f64(w.start, c_in) - c_in;
                let t1 = s + min_f64(w.end, c_out) - c_in;
                let db = glosy.and_then(|g| g.get(&format!("{:.3}", w.start)).copied());
                out.push(SlowoRolki {
                    t0,
                    t1,
                    tekst: w.tekst.clone(),
                    db,
                });
            }
        }
        s += c_out - c_in;
    }
    out
}

fn akcenty(slowa: &[SlowoRolki], total: f64) -> Vec<f64> {
    let db: Vec<f64> = slowa.iter().filter_map(|w| w.db).collect();
    if db.len() < 5 {
        return Vec::new();
    }
    let z = akcenty::z_glosnosci(&db);
    let mut zi_iter = z.into_iter();
    let mut kand: Vec<(f64, f64, f64)> = Vec::new();
    for (i, w) in slowa.iter().enumerate() {
        if w.db.is_none() {
            continue;
        }
        let Some(zi) = zi_iter.next() else {
            break;
        };
        let nast = slowa.get(i + 1);
        let koniec_interp = {
            let t = w.tekst.trim_end();
            akcenty::INTERP_KONIEC.iter().any(|s| t.ends_with(*s))
        };
        let ost = koniec_interp || nast.is_none() || nast.is_some_and(|n| n.t0 - w.t1 > 0.6);
        let wyn = akcenty::wynik_slowa(&w.tekst, zi, ost);
        if zi >= AKCENT_Z && wyn >= AKCENT_WYNIK && 1.0 <= w.t0 && w.t0 <= total - TRZYMAJ.0 {
            kand.push((wyn, zi, -w.t0));
        }
    }
    let ile = 1i64.max(edytor::zaokraglij_do_int(AKCENT_NA_MIN * total / 60.0));
    kand.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(Ordering::Equal)
            .then_with(|| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal))
            .then_with(|| b.2.partial_cmp(&a.2).unwrap_or(Ordering::Equal))
    });
    let mut out: Vec<f64> = Vec::new();
    for (_, _, neg_t) in kand {
        let t = -neg_t;
        if (out.len() as i64) < ile && out.iter().all(|x| (t - *x).abs() >= AKCENT_ODSTEP) {
            out.push(t);
        }
    }
    sort_f64(&mut out);
    out
}

fn starty(clips: &[Dane]) -> (Vec<f64>, f64) {
    let mut out = Vec::with_capacity(clips.len());
    let mut s = 0.0f64;
    for c in clips {
        out.push(s);
        s += edytor::float_or(c.get("out"), 0.0) - edytor::float_or(c.get("in"), 0.0);
    }
    (out, s)
}

fn rozetnij(clips: &mut Vec<Dane>, meta: &mut Vec<(Option<Ustawienie>, f64)>, total: f64) {
    let (st, _) = starty(clips);
    for i in 0..clips.len() {
        let c_in = edytor::float_or(clips[i].get("in"), 0.0);
        let c_out = edytor::float_or(clips[i].get("out"), 0.0);
        let s = st[i];
        if s + 0.04 < total && total < s + c_out - c_in - 0.04 {
            let t = edytor::zaokraglij(c_in + total - s, 3);
            let c = clips[i].clone();
            let mut c1 = c.clone();
            c1.set("out", Dane::Float(t));
            let mut c2 = c;
            c2.set("id", Dane::Str(projekt::new_id("c")));
            c2.set("in", Dane::Float(t));
            clips[i] = c1;
            clips.insert(i + 1, c2);
            let m = match meta.get(i) {
                Some(m) => m.clone(),
                None => (None, 1.0),
            };
            meta.insert(i + 1, m);
            return;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn przybliz(
    clips: &mut Vec<Dane>,
    meta: &mut Vec<(Option<Ustawienie>, f64)>,
    slowa: &[SlowoRolki],
    chwile: &[f64],
    kadr_w: i64,
    kadr_h: i64,
    sw: f64,
    sh: f64,
) -> Vec<(f64, f64)> {
    let luki: Vec<f64> = slowa
        .windows(2)
        .filter(|p| p[1].t0 - p[0].t1 >= 0.08)
        .map(|p| (p[0].t1 + p[1].t0) / 2.0)
        .collect();
    let mut out = Vec::new();
    for &t in chwile {
        let (st, total) = starty(clips);
        let ciecia: Vec<f64> = st.iter().skip(1).copied().collect();
        let mut pe: Option<f64> = None;
        for w in slowa {
            if w.t0 < t - 1e-6 && w.t1 <= t + 1e-6 {
                pe = Some(match pe {
                    None => w.t1,
                    Some(x) => max_f64(x, w.t1),
                });
            }
        }
        let przed: Vec<f64> = ciecia
            .iter()
            .copied()
            .filter(|g| t - 0.6 <= *g && *g <= t + 0.02)
            .collect();
        let p = if !przed.is_empty() {
            let m = przed.iter().copied().fold(f64::NEG_INFINITY, max_f64);
            max_f64(0.0, m)
        } else {
            let a = t - 0.12;
            let b = match pe {
                Some(pe) => (pe + t) / 2.0,
                None => t - 0.12,
            };
            max_f64(0.0, max_f64(a, b))
        };
        let o0 = p + TRZYMAJ.0;
        let o1 = p + TRZYMAJ.1;
        let e_found = ciecia.iter().copied().find(|g| o0 <= *g && *g <= o1);
        let mut e = match e_found {
            Some(x) => x,
            None => luki
                .iter()
                .copied()
                .find(|g| o0 <= *g && *g <= o1)
                .unwrap_or(min_f64(total, o1)),
        };
        if total - e < 0.3 {
            e = total;
        }
        rozetnij(clips, meta, p);
        rozetnij(clips, meta, e);
        let (st2, _) = starty(clips);
        for i in 0..clips.len() {
            let s = st2[i];
            let c_in = edytor::float_or(clips[i].get("in"), 0.0);
            let c_out = edytor::float_or(clips[i].get("out"), 0.0);
            if s >= p - 0.05 && s + c_out - c_in <= e + 0.05 {
                let (u, baza) = match meta.get(i) {
                    Some(m) => m.clone(),
                    None => (None, 1.0),
                };
                let zoom = edytor::zaokraglij(min_f64(3.0, baza * PUNCH), 3);
                clips[i].set("zoom", Dane::Float(zoom));
                if let Some(u) = u {
                    let (fx, fy) = ogniskowa(u.x, u.y, kadr_w, kadr_h, zoom, sw, sh);
                    clips[i].set("fx", Dane::Float(fx));
                    clips[i].set("fy", Dane::Float(fy));
                }
            }
        }
        out.push((edytor::zaokraglij(p, 2), edytor::zaokraglij(e, 2)));
    }
    out
}

fn widoczne(c: &Dane, kadr_w: i64, kadr_h: i64, sw: f64, sh: f64) -> (f64, f64, f64, f64, f64, f64) {
    let z = match c.get("zoom") {
        Some(v) if v.prawda() => edytor::float_or(Some(v), 1.0),
        _ => 1.0,
    };
    let fx = match c.get("fx") {
        Some(v) => edytor::float_or(Some(v), 0.5),
        None => 0.5,
    };
    let fy = match c.get("fy") {
        Some(v) => edytor::float_or(Some(v), 0.5),
        None => 0.5,
    };
    let k = max_f64(kadr_w as f64 * z / sw, kadr_h as f64 * z / sh);
    let iw = sw * k;
    let ih = sh * k;
    let x0 = (iw - kadr_w as f64) * fx / iw;
    let y0 = (ih - kadr_h as f64) * fy / ih;
    (x0, y0, x0 + kadr_w as f64 / iw, y0 + kadr_h as f64 / ih, iw, ih)
}

fn twarz_w_kadrze(twarze: &[Vec<f64>], okno: (f64, f64, f64, f64, f64, f64)) -> Option<Vec<f64>> {
    let (x0, y0, x1, y1) = (okno.0, okno.1, okno.2, okno.3);
    let mut best: Option<&Vec<f64>> = None;
    let mut best_area = f64::NEG_INFINITY;
    for f in twarze {
        let cx = (face_at(f, 0) + face_at(f, 2)) / 2.0;
        let cy = (face_at(f, 1) + face_at(f, 3)) / 2.0;
        if x0 <= cx && cx <= x1 && y0 <= cy && cy <= y1 {
            let area = (face_at(f, 2) - face_at(f, 0)) * (face_at(f, 3) - face_at(f, 1));
            if area > best_area {
                best_area = area;
                best = Some(f);
            }
        }
    }
    best.cloned()
}

fn frontalnosc(f: &[f64]) -> f64 {
    let d = (face_at(f, 7) - face_at(f, 5)).abs();
    if d > 1e-6 {
        let srodek = (face_at(f, 5) + face_at(f, 7)) / 2.0;
        let val = 1.0 - 2.0 * (face_at(f, 9) - srodek).abs() / d;
        edytor::zaokraglij(max_f64(0.2, val), 3)
    } else {
        0.2
    }
}

fn probki_rolki(
    clips: &[Dane],
    twarze: Option<&TwarzeDane>,
    kadr_w: i64,
    kadr_h: i64,
    sw: f64,
    sh: f64,
) -> Vec<ProbkaRolki> {
    let mut out = Vec::new();
    let mut s = 0.0f64;
    if sw == 0.0 || sh == 0.0 {
        return out;
    }
    for (i, c) in clips.iter().enumerate() {
        let okno = widoczne(c, kadr_w, kadr_h, sw, sh);
        let c_in = edytor::float_or(c.get("in"), 0.0);
        let c_out = edytor::float_or(c.get("out"), 0.0);
        if let Some(tw) = twarze {
            for p in &tw.probki {
                if c_in + 0.05 <= p.t && p.t <= c_out - 0.05 {
                    let f = twarz_w_kadrze(&p.twarze, okno);
                    let pole = match &f {
                        Some(f) => {
                            (face_at(f, 2) - face_at(f, 0)) * okno.4 * (face_at(f, 3) - face_at(f, 1)) * okno.5
                                / (kadr_w as f64 * kadr_h as f64)
                        }
                        None => 0.0,
                    };
                    out.push(ProbkaRolki {
                        t_osi: edytor::zaokraglij(s + p.t - c_in, 3),
                        t_zrodlo: p.t,
                        nr: i,
                        f,
                        pole: edytor::zaokraglij(pole, 4),
                    });
                }
            }
        }
        s += c_out - c_in;
    }
    out
}

fn wzorzec(probki: &[ProbkaRolki]) -> Wzorzec {
    let f: Vec<&Vec<f64>> = probki
        .iter()
        .filter_map(|p| p.f.as_ref().filter(|f| f.len() >= 17))
        .collect();
    let ostr_vals: Vec<f64> = f.iter().map(|x| face_at(x, 15)).collect();
    let oczy_vals: Vec<f64> = f.iter().map(|x| face_at(x, 16)).collect();
    let max_ostr = f
        .iter()
        .map(|x| face_at(x, 15))
        .fold(None, |acc: Option<f64>, v| {
            Some(match acc {
                Some(a) => max_f64(a, v),
                None => v,
            })
        })
        .unwrap_or(0.0);
    Wzorzec {
        ostr: centyl(&ostr_vals, 0.5),
        oczy: centyl(&oczy_vals, 0.5),
        max: max_ostr,
    }
}

fn slabosc(f: Option<&Vec<f64>>, wz: &Wzorzec) -> Option<String> {
    let Some(f) = f else {
        return Some("bez twarzy w kadrze".to_owned());
    };
    if f.len() >= 17 && wz.ostr != 0.0 && face_at(f, 15) < OSTRA * wz.ostr {
        return Some("twarz rozmyta".to_owned());
    }
    if f.len() >= 17 && wz.oczy != 0.0 && face_at(f, 16) < OCZY * wz.oczy {
        return Some(MRUGNIECIE.to_owned());
    }
    if frontalnosc(f) < 0.5 {
        return Some("twarz bokiem".to_owned());
    }
    None
}

fn okladka(probki: &[ProbkaRolki], wz: &Wzorzec) -> Option<ProbkaRolki> {
    let mut best: Option<&ProbkaRolki> = None;
    let mut best_wynik = f64::NEG_INFINITY;
    for p in probki {
        let Some(f) = &p.f else {
            continue;
        };
        let ostr = if f.len() >= 17 && wz.max != 0.0 {
            1.0 + min_f64(1.0, face_at(f, 15) / wz.max)
        } else {
            1.0
        };
        let kara = if slabosc(Some(f), wz).as_deref() == Some(MRUGNIECIE) {
            0.3
        } else {
            1.0
        };
        let wynik = p.pole * ostr * frontalnosc(f) * kara;
        if wynik > best_wynik {
            best_wynik = wynik;
            best = Some(p);
        }
    }
    best.cloned()
}

fn chwile_poczatku(clips: &[Dane], words: &[Slowo], od: f64) -> Vec<f64> {
    if clips.is_empty() {
        return Vec::new();
    }
    let c0 = &clips[0];
    let c_in = edytor::float_or(c0.get("in"), 0.0);
    let c_out = edytor::float_or(c0.get("out"), 0.0);
    let mut w0: Option<f64> = None;
    for w in words {
        if (w.start + w.end) / 2.0 >= c_in {
            w0 = Some(w.start);
            break;
        }
    }
    let Some(w0) = w0 else {
        return vec![c_in];
    };
    if w0 >= c_out {
        return vec![c_in];
    }
    let mut pe = 0.0f64;
    let mut pe_any = false;
    for w in words {
        if (w.start + w.end) / 2.0 < c_in && (!pe_any || w.end > pe) {
            pe = w.end;
            pe_any = true;
        }
    }
    let lo = max_f64(max_f64(od, pe + 0.02), max_f64(w0 - POCZATEK, 0.0));
    let hi = w0 - 0.03;
    let t0_base = if lo <= c_in && c_in <= hi { c_in } else { lo };
    let k = ((t0_base - lo) * FPS as f64 + 1e-6) as i64;
    let t0 = t0_base - k as f64 / FPS as f64;
    let mut out: Vec<f64> = vec![edytor::zaokraglij(c_in, 3)];
    let n = ((hi - t0) * FPS as f64 + 1e-6) as i64;
    if n >= 0 {
        for kk in 0..=n {
            out.push(edytor::zaokraglij(t0 + kk as f64 / FPS as f64, 3));
        }
    }
    sort_f64(&mut out);
    out.dedup();
    out
}

fn pierwsza_klatka(
    c0: &Dane,
    ocena: Option<&TwarzeDane>,
    wz: &Wzorzec,
    kadr_w: i64,
    kadr_h: i64,
    sw: f64,
    sh: f64,
) -> (Option<f64>, Option<String>) {
    let probki: &[ProbkaTwarzy] = match ocena {
        Some(o) => o.probki.as_slice(),
        None => &[],
    };
    if probki.is_empty() || sw == 0.0 || sh == 0.0 {
        return (None, None);
    }
    let okno = widoczne(c0, kadr_w, kadr_h, sw, sh);
    let c_in = edytor::float_or(c0.get("in"), 0.0);
    let oceny: Vec<(f64, Option<String>)> = probki
        .iter()
        .map(|p| {
            let f = twarz_w_kadrze(&p.twarze, okno);
            let sl = slabosc(f.as_ref(), wz);
            (p.t, sl)
        })
        .collect();
    let mut teraz_idx = 0usize;
    let mut best_d = f64::INFINITY;
    for (i, (t, _)) in oceny.iter().enumerate() {
        let d = (t - c_in).abs();
        if d < best_d {
            best_d = d;
            teraz_idx = i;
        }
    }
    let teraz_sl = &oceny[teraz_idx].1;
    if teraz_sl.is_none() {
        return (None, None);
    }
    let dobre: Vec<f64> = oceny.iter().filter(|(_, sl)| sl.is_none()).map(|(t, _)| *t).collect();
    if dobre.is_empty() {
        (None, teraz_sl.clone())
    } else {
        let max_t = dobre.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        (Some(edytor::zaokraglij(max_t, 3)), teraz_sl.clone())
    }
}

fn zapisz_okladke(src: &Path, c: &Dane, t: f64, kadr_w: i64, kadr_h: i64, plik: &Path) -> bool {
    let sdr = util::probe_edytor(src)
        .get("sdr")
        .and_then(Dane::as_str)
        .unwrap_or("")
        .to_owned();
    let mut vf = edytor::cover_filter(kadr_w, kadr_h, c);
    if !sdr.is_empty() {
        vf.push(',');
        vf.push_str(&sdr);
    }
    let args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
        "-ss".to_owned(),
        format!("{t:.3}"),
        "-i".to_owned(),
        edytor::tekst_sciezki(src),
        "-vf".to_owned(),
        vf,
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-q:v".to_owned(),
        "2".to_owned(),
        edytor::tekst_sciezki(plik),
    ];
    match Command::new(&args[0]).args(&args[1..]).output() {
        Ok(r) => r.status.success() && plik.is_file(),
        Err(_) => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn projekt_rolki(
    plan: &Value,
    r: &Value,
    src: &Path,
    words: &[Slowo],
    info: &Dane,
    twarze: Option<&TwarzeDane>,
    usta: Option<&UstaDane>,
    glosy: Option<&HashMap<String, f64>>,
    start: Option<f64>,
) -> Result<Dane, BladSkryptu> {
    let st = match plan.get("styl") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let fmt_val = wybierz_format(plan, r);
    let (kadr_w, kadr_h) = format_rolki(&fmt_val)?;
    let fmt = fmt_val.as_str().unwrap_or("9:16").to_owned();
    let pion = fmt == "9:16";
    let sw = match info.get("w") {
        Some(x) if x.prawda() => edytor::float_z_dane(x).map_err(BladSkryptu::from)?,
        _ => twarze.and_then(|t| t.w).unwrap_or(0.0),
    };
    let sh = match info.get("h") {
        Some(x) if x.prawda() => edytor::float_z_dane(x).map_err(BladSkryptu::from)?,
        _ => twarze.and_then(|t| t.h).unwrap_or(0.0),
    };
    let mut clips: Vec<Dane> = Vec::new();
    let mut k: usize = 0;
    let mut gr: Vec<Dane> = Vec::new();
    let mut kadr: Vec<Dane> = Vec::new();
    let mut meta: Vec<(Option<Ustawienie>, f64)> = Vec::new();
    let segs = elementy_sekwencji(r.get("segmenty"))?;
    for s in &segs {
        let s_obj = obiekt_ref(s)?;
        let od_in = py_float_value(s_obj.get("od").ok_or_else(|| traceback("KeyError", "'od'"))?)?;
        let do_in = py_float_value(s_obj.get("do").ok_or_else(|| traceback("KeyError", "'do'"))?)?;
        let dur = info_duration(info);
        let (od, do_) = granice(od_in, do_in, words, dur);
        gr.push(Dane::List(vec![Dane::Float(od), Dane::Float(do_)]));
        let auto_k = auto_kadr(&st, s_obj);
        let auto = auto_k && sw != 0.0 && sh != 0.0;
        let probki: Vec<ProbkaTwarzy> = if auto {
            twarze
                .map(|t| {
                    t.probki
                        .iter()
                        .filter(|p| od - 0.01 <= p.t && p.t <= do_ + 0.01)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let gesto: Vec<ProbkaUst> = usta
            .map(|u| {
                u.probki
                    .iter()
                    .filter(|p| od - 0.01 <= p.t && p.t <= do_ + 0.01)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let (kto, osoby) = if !probki.is_empty() && !gesto.is_empty() && kilka_osob(&probki) {
            mowiacy(&gesto, words)
        } else {
            (Vec::new(), BTreeMap::new())
        };
        let mow = kto.iter().any(|(_, o)| o.is_some());
        let probki = if mow {
            na_mowiacego(&probki, &kto, &osoby)
        } else {
            probki
        };
        let ust = if auto {
            let szer = min_f64(1.0, (kadr_w as f64 / kadr_h as f64) / (sw / sh));
            ustawienia(&sledz(&probki), szer)
        } else {
            Vec::new()
        };
        let kadr_str = if !auto_k {
            "plan"
        } else if !ust.is_empty() {
            if mow { "mowiacy" } else { "twarz" }
        } else {
            "srodek"
        };
        kadr.push(Dane::Str(kadr_str.to_owned()));
        let prog: Option<f64> = match st.get("tnij_pauzy") {
            Some(v) if fjson::prawdziwa(v) => Some(py_float_value(v)?),
            _ => None,
        };
        let bez_wtracen = match st.get("bez_wtracen") {
            None => true,
            Some(v) => fjson::prawdziwa(v),
        };
        for (a0, b0) in fragmenty(od, do_, words, prog, bez_wtracen) {
            for (a, b, u) in podziel(a0, b0, &ust, words) {
                let mut zoom = match s_obj.get("zoom") {
                    Some(v) => py_float_value(v)?,
                    None => 1.0,
                };
                meta.push((u.clone(), zoom));
                if punch_ciecia(st.get("punch")) && k % 2 == 1 {
                    zoom = min_f64(3.0, zoom * PUNCH);
                }
                let (fx, fy) = if let Some(u) = &u {
                    ogniskowa(u.x, u.y, kadr_w, kadr_h, zoom, sw, sh)
                } else {
                    let fx = match s_obj.get("fx") {
                        Some(v) => py_float_value(v)?,
                        None => 0.5,
                    };
                    let fy = match s_obj.get("fy") {
                        Some(v) => py_float_value(v)?,
                        None => {
                            if pion {
                                0.4
                            } else {
                                0.5
                            }
                        }
                    };
                    (fx, fy)
                };
                let mut c = Dane::pusty();
                c.set("id", Dane::Str(projekt::new_id("c")));
                c.set("src", Dane::Str(edytor::tekst_sciezki(src)));
                c.set("kind", Dane::Str("video".to_owned()));
                c.set("in", Dane::Float(a));
                c.set("out", Dane::Float(b));
                c.set("speed", Dane::Int(1));
                c.set("volume", Dane::Int(1));
                c.set("muted", Dane::Bool(false));
                c.set("fit", Dane::Str("cover".to_owned()));
                c.set("fx", Dane::Float(fx));
                c.set("fy", Dane::Float(fy));
                c.set("zoom", Dane::Float(edytor::zaokraglij(zoom, 3)));
                clips.push(c);
                k += 1;
            }
        }
    }
    if let Some(st_val) = start
        && !clips.is_empty()
    {
        let out0 = edytor::float_or(clips[0].get("out"), 0.0);
        if st_val < out0 - 0.3 {
            clips[0].set("in", Dane::Float(edytor::zaokraglij(st_val, 3)));
        }
    }
    let mut zbl: Vec<(f64, f64)> = Vec::new();
    if punch_akcenty(st.get("punch")) && !clips.is_empty() {
        let slowa = slowa_rolki(&clips, words, glosy);
        let total = starty(&clips).1;
        let chwile = akcenty(&slowa, total);
        zbl = przybliz(&mut clips, &mut meta, &slowa, &chwile, kadr_w, kadr_h, sw, sh);
    }
    let mut proj = Dane::pusty();
    proj.set("version", Dane::Int(1));
    proj.set("format", Dane::Str(fmt));
    proj.set(
        "canvas",
        Dane::slownik([
            ("w", Dane::Int(kadr_w)),
            ("h", Dane::Int(kadr_h)),
            ("fps", Dane::Int(FPS)),
        ]),
    );
    proj.set("clips", Dane::List(clips));
    proj.set("texts", Dane::List(Vec::new()));
    proj.set("audio", Dane::List(Vec::new()));
    let segs_dane = match r.get("segmenty") {
        Some(v) => edytor::dane_z_json(v),
        None => Dane::Null,
    };
    let zbl_dane = Dane::List(
        zbl.iter()
            .map(|(a, b)| Dane::List(vec![Dane::Float(*a), Dane::Float(*b)]))
            .collect(),
    );
    let mut clipmaker = Dane::pusty();
    clipmaker.set(
        "slug",
        match r.get("slug") {
            Some(v) if fjson::prawdziwa(v) => edytor::dane_z_json(v),
            _ => Dane::Str(String::new()),
        },
    );
    clipmaker.set("segmenty", segs_dane);
    clipmaker.set("granice", Dane::List(gr));
    clipmaker.set("kadr", Dane::List(kadr));
    clipmaker.set("zrodlo", Dane::Str(edytor::tekst_sciezki(src)));
    clipmaker.set("zblizenia", zbl_dane);
    proj.set("clipmaker", clipmaker);
    let total = projekt::total(&proj);
    let mut look = projekt::cap_default();
    look.set("size", Dane::Int(if pion { 76 } else { 60 }));
    if pion {
        look.set("y", Dane::Float(0.68));
        look.set("maxw", Dane::Float(0.74));
    } else {
        look.set("y", Dane::Float(0.86));
        look.set("maxw", Dane::Float(0.8));
    }
    look.set("style", Dane::Str("outline".to_owned()));
    look.set("bold", Dane::Bool(true));
    let napisy = st.get("napisy").cloned().unwrap_or(Value::Null);
    if matches!(&napisy, Value::String(s) if s.as_str() == "karaoke") {
        let hl = match st.get("hl") {
            Some(v) if fjson::prawdziwa(v) => edytor::dane_z_json(v),
            _ => Dane::Str(HL.to_owned()),
        };
        look.set("hl", hl);
    }
    if fjson::prawdziwa(&napisy) {
        let words_timeline = projekt::timeline_words(&proj)?;
        let timeline: Vec<Dane> = words_timeline.into_iter().map(Dane::List).collect();
        let ciecia: Vec<f64> = edytor::layout_clips(clips_ref(&proj))
            .into_iter()
            .skip(1)
            .map(|(_c, s, _e)| s)
            .collect();
        let fps = edytor::int_or(proj.get("canvas").and_then(|c| c.get("fps")), 30) as f64;
        let zasady = ZasadyNapisy {
            max_chars: if pion { 18 } else { 30 },
            max_lines: 1,
            fps,
            ciecia,
            max_gap: 0.5,
            max_dur: 2.6,
            ..ZasadyNapisy::default()
        };
        let lines = edytor::lines_from_words(&timeline, &zasady);
        let mut nowe_teksty: Vec<Dane> = Vec::new();
        for ln in &lines {
            let start = edytor::float_or(ln.get("start"), 0.0);
            if start >= total {
                continue;
            }
            let mut t = look.clone();
            t.set("id", Dane::Str(projekt::new_id("t")));
            t.set("cap", Dane::Bool(true));
            t.set("start", Dane::Float(start));
            t.set("end", Dane::Float(edytor::float_or(ln.get("end"), 0.0).min(total)));
            t.set("text", ln.get("text").cloned().unwrap_or(Dane::Null));
            if look.get("hl").is_some_and(Dane::prawda) && ln.get("words").is_some_and(Dane::prawda) {
                t.set("words", ln.get("words").cloned().unwrap_or(Dane::Null));
            }
            nowe_teksty.push(t);
        }
        if let Some(Dane::List(texts)) = proj.get_mut("texts") {
            texts.extend(nowe_teksty);
        }
    }
    if st.get("tytul").is_some_and(fjson::prawdziwa) && r.get("tytul").is_some_and(fjson::prawdziwa) {
        let tytul_s = match st.get("tytul_s") {
            Some(v) if fjson::prawdziwa(v) => py_float_value(v)?,
            _ => 3.0,
        };
        let end = min_f64(tytul_s, total);
        let tytul_txt = match r.get("tytul") {
            Some(v) => py_str_value(v),
            None => "None".to_owned(),
        };
        let hl = match st.get("hl") {
            Some(v) if fjson::prawdziwa(v) => edytor::dane_z_json(v),
            _ => Dane::Str(HL.to_owned()),
        };
        let mut title = projekt::tekst_default();
        title.set("id", Dane::Str(projekt::new_id("t")));
        title.set("start", Dane::Float(0.0));
        title.set("end", Dane::Float(end));
        title.set("text", Dane::Str(tytul_txt));
        title.set("style", Dane::Str("box".to_owned()));
        title.set("color", Dane::Str("#111111".to_owned()));
        title.set("bg", hl);
        title.set("y", Dane::Float(if pion { 0.14 } else { 0.12 }));
        title.set("size", Dane::Int(if pion { 78 } else { 64 }));
        title.set("maxw", Dane::Float(0.84));
        title.set(
            "font",
            Dane::Str("'Bricolage Grotesque', system-ui, sans-serif".to_owned()),
        );
        if let Some(Dane::List(texts)) = proj.get_mut("texts") {
            texts.push(title);
        }
    }
    if let Some(m_val) = st.get("muzyka").filter(|v| fjson::prawdziwa(v)) {
        let m_txt = py_str_value(m_val);
        let m = sciezka(&m_txt);
        if m.is_file() {
            let info_m = util::probe_edytor(&m);
            let md = match info_m.get("duration") {
                Some(v) if v.prawda() => edytor::float_z_dane(v).unwrap_or(total),
                _ => total,
            };
            let vol = match st.get("muzyka_glosnosc") {
                Some(v) if fjson::prawdziwa(v) => py_float_value(v)?,
                _ => 0.12,
            };
            let mut a = Dane::pusty();
            a.set("id", Dane::Str(projekt::new_id("a")));
            a.set("src", Dane::Str(edytor::tekst_sciezki(&edytor::resolve_sciezki(&m))));
            a.set("start", Dane::Float(0.0));
            a.set("in", Dane::Float(0.0));
            a.set("out", Dane::Float(min_f64(md, total)));
            a.set("volume", Dane::Float(vol));
            if let Some(Dane::List(audio)) = proj.get_mut("audio") {
                audio.push(a);
            }
        }
    }
    Ok(proj)
}

fn glosnosc_zrodla(src: &Path, odcinki: &[(f64, f64)], glos: &str) -> Option<(f64, f64)> {
    let odcinki: Vec<(f64, f64)> = odcinki
        .iter()
        .map(|&(a, b)| if b - a > 0.2 { (a + 0.03, b - 0.03) } else { (a, b) })
        .collect();
    if odcinki.is_empty() {
        return None;
    }
    let t0 = odcinki.iter().map(|(a, _)| *a).fold(f64::INFINITY, f64::min);
    let t1 = odcinki.iter().map(|(_, b)| *b).fold(f64::NEG_INFINITY, f64::max);
    let wybor = odcinki
        .iter()
        .map(|(a, b)| format!("between(t\\,{:.3}\\,{:.3})", a - t0, b - t0))
        .collect::<Vec<_>>()
        .join("+");
    let glos_czesc = if glos.is_empty() {
        String::new()
    } else {
        format!("{glos},")
    };
    let af = format!(
        "aselect={wybor},asetpts=N/SR/TB,{glos_czesc}aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,ebur128=peak=true"
    );
    let args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-nostats".to_owned(),
        "-ss".to_owned(),
        format!("{t0:.3}"),
        "-t".to_owned(),
        format!("{:.3}", t1 - t0),
        "-i".to_owned(),
        edytor::tekst_sciezki(src),
        "-vn".to_owned(),
        "-af".to_owned(),
        af,
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ];
    let out = Command::new(&args[0]).args(&args[1..]).output().ok()?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stderr_s: &str = stderr.as_ref();
    let summary = match stderr_s.rfind("Summary:") {
        Some(i) => &stderr_s[i..],
        None => stderr_s.get(stderr_s.len().saturating_sub(1)..).unwrap_or(""),
    };
    let i = RE_EBUR_I.captures(summary);
    let pk = RE_EBUR_PK.captures(summary);
    if !out.status.success() || i.is_none() {
        return None;
    }
    let lufs = i.and_then(|m| m.get(1)).and_then(|x| x.as_str().parse::<f64>().ok())?;
    if lufs < -69.0 {
        return None;
    }
    let szczyt = pk
        .and_then(|m| m.get(1))
        .and_then(|x| x.as_str().parse::<f64>().ok())
        .unwrap_or(0.0);
    Some((lufs, szczyt))
}

fn glosnosc_slow(src: &Path, words: &[Slowo], odcinki: &[(f64, f64)]) -> HashMap<String, f64> {
    let mut out: HashMap<String, f64> = HashMap::new();
    for &(a, b) in odcinki {
        let args: Vec<String> = vec![
            "ffmpeg".to_owned(),
            "-nostdin".to_owned(),
            "-hide_banner".to_owned(),
            "-loglevel".to_owned(),
            "error".to_owned(),
            "-ss".to_owned(),
            format!("{a:.3}"),
            "-t".to_owned(),
            format!("{:.3}", b - a),
            "-i".to_owned(),
            edytor::tekst_sciezki(src),
            "-vn".to_owned(),
            "-ac".to_owned(),
            "1".to_owned(),
            "-ar".to_owned(),
            "8000".to_owned(),
            "-f".to_owned(),
            "s16le".to_owned(),
            "-".to_owned(),
        ];
        let out_ff = match Command::new(&args[0]).args(&args[1..]).output() {
            Ok(o) => o,
            Err(_) => return HashMap::new(),
        };
        let bajty = &out_ff.stdout[..out_ff.stdout.len() / 2 * 2];
        let pcm: Vec<i16> = bajty
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        for w in words {
            let mid = (w.start + w.end) / 2.0;
            if !(a <= mid && mid < b) {
                continue;
            }
            let i = ((max_f64(w.start, a) - a) * 8000.0) as i64;
            let j = ((min_f64(w.end, b) - a) * 8000.0) as i64;
            let start = if i < 0 { 0usize } else { (i as usize).min(pcm.len()) };
            let koniec_raw = if j > i + 1 { j } else { i + 1 };
            let koniec = if koniec_raw < 0 {
                0usize
            } else {
                (koniec_raw as usize).min(pcm.len())
            };
            if start < koniec {
                let mut suma: i128 = 0;
                for &x in &pcm[start..koniec] {
                    let v = x as i128;
                    suma += v * v;
                }
                let n = (koniec - start) as f64;
                let rms = (suma as f64 / n).sqrt() / 32768.0;
                let db = 20.0 * (rms + 1e-9).log10();
                out.insert(format!("{:.3}", w.start), edytor::zaokraglij(db, 2));
            }
        }
    }
    out
}

fn wzmocnienie(lufs: f64, szczyt: f64) -> f64 {
    let db = min_f64(min_f64(LUFS - lufs, SZCZYT - szczyt), 20.0 * 2.0f64.log10());
    if db.abs() < 1.0 {
        1.0
    } else {
        edytor::zaokraglij(min_f64(2.0, max_f64(0.25, 10f64.powf(db / 20.0))), 3)
    }
}

fn odcinki_twarzy(
    plan: &Value,
    words: &[Slowo],
    info: &Dane,
    tylko: Option<&str>,
    okladki: bool,
) -> Result<Vec<(f64, f64)>, BladSkryptu> {
    let sw = dane_float_truthy(info.get("w"), 0.0);
    let sh = dane_float_truthy(info.get("h"), 0.0);
    let mut out = Vec::new();
    let rolki = elementy_sekwencji(plan.get("rolki"))?;
    let styl = match plan.get("styl") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    for r in &rolki {
        let ro = obiekt_ref(r)?;
        let fmt_val = wybierz_format(plan, r);
        let (kadr_w, kadr_h) = format_rolki(&fmt_val)?;
        let slug = match ro.get("slug") {
            Some(v) => py_str_value(v),
            None => "None".to_owned(),
        };
        if tylko.is_some_and(|t| !t.is_empty() && slug.as_str() != t) || !info_ma_wideo(info) || sw == 0.0 || sh == 0.0
        {
            continue;
        }
        if okladki {
            for (od, do_) in segmenty_od_do(r)? {
                out.push(granice(od, do_, words, info_duration(info)));
            }
            continue;
        }
        if ((kadr_w as f64 / kadr_h as f64) - (sw / sh)).abs() < 0.05 {
            continue;
        }
        let segs = elementy_sekwencji(ro.get("segmenty"))?;
        for s in &segs {
            let so = obiekt_ref(s)?;
            if auto_kadr(&styl, so) {
                let od = py_float_value(so.get("od").ok_or_else(|| traceback("KeyError", "'od'"))?)?;
                let do_ = py_float_value(so.get("do").ok_or_else(|| traceback("KeyError", "'do'"))?)?;
                out.push(granice(od, do_, words, info_duration(info)));
            }
        }
    }
    Ok(out)
}

fn segmenty_od_do(r: &Value) -> Result<Vec<(f64, f64)>, BladSkryptu> {
    let segs = elementy_sekwencji(r.get("segmenty"))?;
    let mut out = Vec::new();
    for s in &segs {
        let so = obiekt_ref(s)?;
        let od = py_float_value(so.get("od").ok_or_else(|| traceback("KeyError", "'od'"))?)?;
        let do_ = py_float_value(so.get("do").ok_or_else(|| traceback("KeyError", "'do'"))?)?;
        out.push((od, do_));
    }
    Ok(out)
}

/// Odcisk treści projektu (klipy, napisy, audio, kadr): po nim poznajemy, czy ktoś edytował rolkę w HQ.
pub(crate) fn podpis(proj: &Dane, kanon: bool) -> String {
    projekt::podpis(proj, kanon)
}

fn edytowana_recznie(film: &Path) -> Result<bool, BladSkryptu> {
    let pp = edytor::project_path(film);
    if !pp.is_file() {
        return Ok(false);
    }
    let tekst = match przenosne::czytaj_tekst(&pp, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(_) => return Ok(true),
    };
    let proj = match parsuj_json(&tekst) {
        Ok(v) => v,
        Err(_) => return Ok(true),
    };
    let obj = obiekt_ref(&proj)?;
    let dane = edytor::dane_z_json(&proj);
    let p1 = podpis(&dane, true);
    let p2 = podpis(&dane, false);
    let podpis_val = match obj.get("clipmaker") {
        Some(Value::Object(cm)) => cm.get("podpis"),
        None | Some(Value::Null) => None,
        Some(v) if !fjson::prawdziwa(v) => None,
        Some(v) => {
            return Err(traceback(
                "AttributeError",
                format!("'{}' object has no attribute 'get'", fjson::typ_pythona(v)),
            ));
        }
    };
    let zgodny = match podpis_val {
        Some(Value::String(s)) => s == &p1 || s == &p2,
        _ => false,
    };
    Ok(!zgodny)
}

fn ensure_render_env() -> Result<(), BladSkryptu> {
    if !narzedzia::node_dostepny() || narzedzia::node_z_playwrightem().is_none() {
        return Err(BladSkryptu::SystemExit(
            "render napisów potrzebuje przeglądarki: jarvo skrypt narzedzia instaluj html (albo zbuduj z --bez-renderu i wyrenderuj w edytorze HQ)".to_owned(),
        ));
    }
    narzedzia::wymagaj_przegladarki().map(|_| ())
}

fn cmd_zbuduj(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let bez_renderu = flaga(pola, "bez_renderu");
    if !bez_renderu {
        ensure_render_env()?;
    }
    let plan_arg = arg_tekst(pola, "plan")?;
    let plan = wczytaj_plan(&sciezka(&plan_arg))?;
    let (bledy, uwagi, ctx_opt) = sprawdz_plan(&plan)?;
    for u in &uwagi {
        println!("  ⚠ {u}");
    }
    if !bledy.is_empty() {
        for b in &bledy {
            println!("  ✗ {b}");
        }
        return Err(BladSkryptu::SystemExit(
            "plan ma błędy (jarvo skrypt klipy sprawdz): popraw plan.json".to_owned(),
        ));
    }
    let ctx = match ctx_opt {
        Some(c) => c,
        None => {
            return Err(BladSkryptu::SystemExit(
                "plan ma błędy (jarvo skrypt klipy sprawdz): popraw plan.json".to_owned(),
            ));
        }
    };
    let out_arg = pola.get("out").and_then(Value::as_str).unwrap_or("out/wideo/klipy");
    let out = edytor::resolve_sciezki(&sciezka(out_arg));
    fs::create_dir_all(&out).map_err(|e| blad_sys(e, &out))?;
    let nadpisz = flaga(pola, "nadpisz");
    let tylko: Option<String> = pola
        .get("tylko")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(t) = &tylko {
        let slugi: Vec<String> = elementy_sekwencji(plan.get("rolki"))?
            .iter()
            .filter_map(|r| r.get("slug").map(py_str_value))
            .collect();
        if !slugi.contains(t) {
            return Err(BladSkryptu::SystemExit(format!(
                "--tylko {t}: nie ma takiej rolki w planie (są: {})",
                slugi.join(", ")
            )));
        }
    }
    let odc = odcinki_twarzy(&plan, &ctx.words, &ctx.info, tylko.as_deref(), false)?;
    let wsz = odcinki_twarzy(&plan, &ctx.words, &ctx.info, tylko.as_deref(), true)?;
    if !wsz.is_empty() {
        let suma: f64 = wsz.iter().map(|(a, b)| b - a).sum();
        println!(
            "▶ twarze (YuNet): {} odcinków, {:.0} s źródła (kadr, okładka, pierwsza klatka)",
            wsz.len(),
            suma
        );
    }
    let wszystkie_val = twarze_zrodla(&ctx.src, &wsz, "wykryj", None);
    let wszystkie_dane = match &wszystkie_val {
        Some(v) => Some(parse_twarze(v)?),
        None => None,
    };
    let twarze_dane: Option<TwarzeDane> = match (&wszystkie_dane, &odc) {
        (Some(w), odc) if !odc.is_empty() => {
            let probki = w
                .probki
                .iter()
                .filter(|p| odc.iter().any(|(a, b)| *a - 0.01 <= p.t && p.t <= *b + 0.01))
                .cloned()
                .collect();
            Some(TwarzeDane { w: w.w, h: w.h, probki })
        }
        _ => None,
    };
    let mut kilka: Vec<(f64, f64)> = Vec::new();
    for &(a, b) in &odc {
        let probki: Vec<ProbkaTwarzy> = twarze_dane
            .as_ref()
            .map(|t| {
                t.probki
                    .iter()
                    .filter(|p| a - 0.01 <= p.t && p.t <= b + 0.01)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if kilka_osob(&probki) {
            kilka.push((a, b));
        }
    }
    if !kilka.is_empty() {
        println!(
            "▶ kto mówi (ruch ust, 8 klatek/s): {} odcinków z kilkoma osobami",
            kilka.len()
        );
    }
    let usta_val = twarze_zrodla(&ctx.src, &kilka, "usta", None);
    let usta_dane = match &usta_val {
        Some(v) => Some(parse_usta(v)?),
        None => None,
    };
    let glos_arg = pola.get("glos").and_then(Value::as_str).unwrap_or("auto").to_owned();
    let mut glos: Option<String> = None;
    let mut tlo: Option<f64> = None;
    if glos_arg != "brak" && info_ma_audio(&ctx.info) {
        let rolki_tmp = elementy_sekwencji(plan.get("rolki"))?;
        let mut seg: Vec<(f64, f64)> = Vec::new();
        for r in &rolki_tmp {
            let ro = obiekt_ref(r)?;
            if let Some(t) = &tylko {
                let slug = match ro.get("slug") {
                    Some(v) => py_str_value(v),
                    None => "None".to_owned(),
                };
                if slug.as_str() != t.as_str() {
                    continue;
                }
            }
            seg.extend(segmenty_od_do(r)?);
        }
        if !seg.is_empty() {
            let min_x = seg.iter().map(|(x, _)| *x).fold(f64::INFINITY, f64::min);
            let max_y = seg.iter().map(|(_, y)| *y).fold(f64::NEG_INFINITY, f64::max);
            let od = max_f64(0.0, min_x - 30.0);
            let d = max_y - od + 30.0;
            let cmd = edytor::szum_cmd(&ctx.src, "ffmpeg", od, d);
            let mut tlo_wynik: Option<f64> = None;
            if let Ok(r) = Command::new(&cmd[0]).args(&cmd[1..]).output()
                && r.status.success()
            {
                let stderr = String::from_utf8_lossy(&r.stderr);
                tlo_wynik = edytor::szum_z_logu(&stderr);
            }
            tlo = tlo_wynik;
            let g = if glos_arg == "auto" {
                edytor::glos_auto(tlo)
            } else {
                glos_arg.clone()
            };
            glos = if g.is_empty() { None } else { Some(g.clone()) };
            println!(
                "▶ czysty głos: {}{}",
                g,
                match tlo {
                    Some(x) => format!(" (tło nagrania {:.0} dB)", x),
                    None => String::new(),
                }
            );
        }
    }
    let rolki = elementy_sekwencji(plan.get("rolki"))?;
    let mut wyniki: Vec<WynikRolki> = Vec::new();
    for (idx, r) in rolki.iter().enumerate() {
        let n = idx + 1;
        let ro = obiekt_ref(r)?;
        let slug_raw = ro.get("slug").ok_or_else(|| traceback("KeyError", "'slug'"))?;
        let slug = py_str_value(slug_raw);
        let film = out.join(format!("klip-{n}-{slug}.mp4"));
        if tylko.as_ref().is_some_and(|t| *t != slug) {
            // KLIPY.md opisuje wszystkie zbudowane rolki, więc pozostałe bierzemy z ich zapisanych projektów.
            if edytor::project_path(&film).is_file() {
                wyniki.push(WynikRolki::z_projektu(n, r, film.clone(), &projekt::load(&film)?));
            }
            continue;
        }
        if edytowana_recznie(&film)? && !nadpisz {
            return Err(BladSkryptu::SystemExit(format!(
                "{}: projekt zmieniono po zbudowaniu (np. w edytorze HQ). Poprawiaj go przez jarvo skrypt projekt (kadr, usun, napisy…) albo zbuduj z --nadpisz, jeśli te zmiany mają zniknąć",
                edytor::nazwa_sciezki(&film)
            )));
        }
        let punch_styl = plan.get("styl").and_then(Value::as_object).and_then(|m| m.get("punch"));
        let glosy: Option<HashMap<String, f64>> = if punch_akcenty(punch_styl) && info_ma_audio(&ctx.info) {
            let mut odcinki: Vec<(f64, f64)> = Vec::new();
            for (od, do_) in segmenty_od_do(r)? {
                odcinki.push(granice(od, do_, &ctx.words, Some(ctx.dur)));
            }
            Some(glosnosc_slow(&ctx.src, &ctx.words, &odcinki))
        } else {
            None
        };
        let mut proj = projekt_rolki(
            &plan,
            r,
            &ctx.src,
            &ctx.words,
            &ctx.info,
            twarze_dane.as_ref(),
            usta_dane.as_ref(),
            glosy.as_ref(),
            None,
        )?;
        let kadr_w = edytor::int_or(proj.get("canvas").and_then(|c| c.get("w")), 1920);
        let kadr_h = edytor::int_or(proj.get("canvas").and_then(|c| c.get("h")), 1080);
        let sw = dane_float_truthy(ctx.info.get("w"), 0.0);
        let sh = dane_float_truthy(ctx.info.get("h"), 0.0);
        let wz = wzorzec(&probki_rolki(
            clips_ref(&proj),
            wszystkie_dane.as_ref(),
            kadr_w,
            kadr_h,
            sw,
            sh,
        ));
        if wszystkie_dane.is_some() && !clips_ref(&proj).is_empty() {
            let granice0 = proj
                .get("clipmaker")
                .and_then(|m| m.get("granice"))
                .and_then(Dane::as_lista)
                .and_then(|l| l.first())
                .and_then(Dane::as_lista)
                .and_then(|p| p.first())
                .map(|x| edytor::float_or(Some(x), 0.0))
                .unwrap_or(0.0);
            let clips_snapshot: Vec<Dane> = clips_ref(&proj).to_vec();
            let ch = chwile_poczatku(&clips_snapshot, &ctx.words, granice0);
            let stary = edytor::float_or(clips_snapshot[0].get("in"), 0.0);
            let ocena_val = if !ch.is_empty() {
                twarze_zrodla(&ctx.src, &[], "ocen", Some(ch.as_slice()))
            } else {
                None
            };
            let ocena_dane = match &ocena_val {
                Some(v) => Some(parse_twarze(v)?),
                None => None,
            };
            let (start, slaba) = pierwsza_klatka(&clips_snapshot[0], ocena_dane.as_ref(), &wz, kadr_w, kadr_h, sw, sh);
            if let Some(st_val) = start {
                proj = projekt_rolki(
                    &plan,
                    r,
                    &ctx.src,
                    &ctx.words,
                    &ctx.info,
                    twarze_dane.as_ref(),
                    usta_dane.as_ref(),
                    glosy.as_ref(),
                    Some(st_val),
                )?;
                let mut pk = Dane::pusty();
                pk.set("przesuniecie", Dane::Float(edytor::zaokraglij(st_val - stary, 3)));
                pk.set(
                    "bylo",
                    match slaba {
                        Some(s) => Dane::Str(s),
                        None => Dane::Null,
                    },
                );
                if let Some(cm) = proj.get_mut("clipmaker") {
                    cm.set("pierwsza_klatka", pk);
                }
            } else if let Some(s) = slaba {
                let mut pk = Dane::pusty();
                pk.set("uwaga", Dane::Str(s));
                if let Some(cm) = proj.get_mut("clipmaker") {
                    cm.set("pierwsza_klatka", pk);
                }
            }
        }
        let probki_cover = probki_rolki(clips_ref(&proj), wszystkie_dane.as_ref(), kadr_w, kadr_h, sw, sh);
        let ok = okladka(&probki_cover, &wz);
        let plik_okl = edytor::z_nazwa(&film, &format!("{}-okladka.jpg", edytor::rdzen_sciezki(&film)));
        if let Some(okp) = ok {
            let zapisano = {
                let clips_now = clips_ref(&proj);
                clips_now
                    .get(okp.nr)
                    .is_some_and(|c| zapisz_okladke(&ctx.src, c, okp.t_zrodlo, kadr_w, kadr_h, &plik_okl))
            };
            if zapisano {
                let mut ok_d = Dane::pusty();
                ok_d.set("t", Dane::Float(okp.t_osi));
                ok_d.set("plik", Dane::Str(edytor::nazwa_sciezki(&plik_okl)));
                if let Some(cm) = proj.get_mut("clipmaker") {
                    cm.set("okladka", ok_d);
                }
            }
        }
        if let Some(g) = &glos
            && let Some(Dane::List(clips)) = proj.get_mut("clips")
        {
            for c in clips.iter_mut() {
                c.set("voice", Dane::Str(g.clone()));
            }
        }
        let gl = if info_ma_audio(&ctx.info) {
            let odcinki: Vec<(f64, f64)> = clips_ref(&proj)
                .iter()
                .map(|c| (edytor::float_or(c.get("in"), 0.0), edytor::float_or(c.get("out"), 0.0)))
                .collect();
            let filtr = edytor::glos_filter(glos.as_deref(), tlo);
            glosnosc_zrodla(&ctx.src, &odcinki, &filtr)
        } else {
            None
        };
        if let Some((lufs, szczyt)) = gl {
            let v = wzmocnienie(lufs, szczyt);
            if let Some(Dane::List(clips)) = proj.get_mut("clips") {
                for c in clips.iter_mut() {
                    c.set("volume", Dane::Float(v));
                }
            }
            let mut gl_d = Dane::pusty();
            gl_d.set("lufs", Dane::Float(lufs));
            gl_d.set("szczyt", Dane::Float(szczyt));
            gl_d.set("volume", Dane::Float(v));
            if let Some(cm) = proj.get_mut("clipmaker") {
                cm.set("glosnosc", gl_d);
            }
        }
        let _ = edytor::normalize(&proj, &mut |s: &str| projekt::resolve(s)).map_err(BladSkryptu::from)?;
        let pod = podpis(&proj, true);
        if let Some(cm) = proj.get_mut("clipmaker") {
            cm.set("podpis", Dane::Str(pod));
        }
        projekt::save(&film, &mut proj)?;
        let dl = projekt::total(&proj);
        let film_name = edytor::nazwa_sciezki(&film);
        let ujecia = clips_ref(&proj).len();
        let napisy_ile = proj
            .get("texts")
            .and_then(Dane::as_lista)
            .map(|ts| ts.iter().filter(|t| t.get("cap").is_some_and(Dane::prawda)).count())
            .unwrap_or(0);
        let kadr_txt = proj
            .get("clipmaker")
            .and_then(|cm| cm.get("kadr"))
            .and_then(Dane::as_lista)
            .map(|l| l.iter().map(Dane::tekst).collect::<Vec<_>>().join(", "))
            .unwrap_or_default();
        let mut linia =
            format!("▶ rolka {n}: {film_name} · {ujecia} ujęć · {dl:.1} s · {napisy_ile} napisów · kadr: {kadr_txt}");
        if let Some((lufs, _)) = gl {
            let vol = proj
                .get("clipmaker")
                .and_then(|cm| cm.get("glosnosc"))
                .and_then(|g| g.get("volume"))
                .map(|v| edytor::float_or(Some(v), 1.0))
                .unwrap_or(1.0);
            linia.push_str(&format!(" · głośność {lufs:.1} LUFS → ×{}", edytor::py_float_str(vol)));
        }
        if let Some(cm) = proj.get("clipmaker") {
            if let Some(zbl) = cm.get("zblizenia").and_then(Dane::as_lista)
                && !zbl.is_empty()
            {
                let zbl_txt = zbl
                    .iter()
                    .filter_map(|p| {
                        let l = p.as_lista()?;
                        Some(format!(
                            "{:.1}–{:.1} s",
                            edytor::float_or(l.first(), 0.0),
                            edytor::float_or(l.get(1), 0.0)
                        ))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                linia.push_str(&format!(" · zbliżenia {zbl_txt}"));
            }
            if let Some(ok_d) = cm.get("okladka")
                && ok_d.prawda()
            {
                let t_ok = ok_d.get("t").map(|v| edytor::float_or(Some(v), 0.0)).unwrap_or(0.0);
                linia.push_str(&format!(" · okładka {t_ok:.1} s"));
            }
        }
        println!("{linia}");
        let pk_opt = proj.get("clipmaker").and_then(|cm| cm.get("pierwsza_klatka")).cloned();
        if let Some(pk) = pk_opt {
            if pk.get("bylo").is_some_and(Dane::prawda) {
                let przes = pk
                    .get("przesuniecie")
                    .map(|v| edytor::float_or(Some(v), 0.0))
                    .unwrap_or(0.0);
                println!(
                    "  pierwsza klatka przesunięta o {:+.2} s ({})",
                    przes,
                    edytor::tekst_opcji(pk.get("bylo"))
                );
            } else if pk.get("uwaga").is_some_and(Dane::prawda) {
                println!(
                    "  ⚠ pierwsza klatka: {}; przesuń początek segmentu (słowo wcześniej albo później)",
                    edytor::tekst_opcji(pk.get("uwaga"))
                );
            }
        }
        if !bez_renderu {
            let out_s = edytor::tekst_sciezki(&film);
            if projekt::cmd_render(&film, Some(out_s.as_str()))? != 0 {
                return Err(BladSkryptu::SystemExit(format!("render {film_name} nie wyszedł")));
            }
        }
        wyniki.push(WynikRolki::z_projektu(n, r, film, &proj));
    }
    pisz_klipy_md(&plan, &wyniki, &out, &ctx)?;
    println!("✓ {}", edytor::tekst_sciezki(&out.join("KLIPY.md")));
    Ok(0)
}

fn tytul_rolki(r: &Value) -> String {
    match r.get("tytul") {
        Some(v) if fjson::prawdziwa(v) => py_str_value(v),
        _ => match r.get("slug") {
            Some(v) => py_str_value(v),
            None => "None".to_owned(),
        },
    }
}

fn wartosc_lub_dash(v: Option<&Value>) -> String {
    match v {
        Some(x) if fjson::prawdziwa(x) => py_str_value(x),
        _ => "–".to_owned(),
    }
}

fn pisz_klipy_md(_plan: &Value, wyniki: &[WynikRolki], out: &Path, ctx: &KontekstPlan) -> Result<(), BladSkryptu> {
    let src = &ctx.src;
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("# Rolki z nagrania {}", edytor::nazwa_sciezki(src)));
    lines.push(String::new());
    lines.push(format!(
        "Źródło: `{}` ({}). Każdą rolkę otwierasz w HQ („✎ Edytuj”): cięcia, kadr, napisy i tytuł są edytowalne, eksport robi nową wersję obok.",
        edytor::tekst_sciezki(src),
        mmss(ctx.dur)
    ));
    lines.push(String::new());
    lines.push("| # | Rolka | Długość | Fragmenty źródła | Ocena | Plik |".to_owned());
    lines.push("|---|---|---|---|---|---|".to_owned());
    for w in wyniki {
        let oc = match w.r.get("oceny") {
            Some(Value::Object(m)) if !m.is_empty() => Some(m),
            Some(v) if fjson::prawdziwa(v) && v.as_object().is_none() => {
                return Err(traceback(
                    "AttributeError",
                    format!("'{}' object has no attribute 'values'", fjson::typ_pythona(v)),
                ));
            }
            _ => None,
        };
        let sr = if let Some(oc) = oc {
            let mut sum = 0.0f64;
            for v in oc.values() {
                sum += py_float_value(v)?;
            }
            format!("{:.1}", sum / oc.len() as f64)
        } else {
            "–".to_owned()
        };
        let segs = w
            .granice
            .iter()
            .map(|(od, do_)| format!("{}–{}", mmss(*od), mmss(*do_)))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "| {} | {} | {:.0} s | {} | {} | `{}` |",
            w.n,
            tytul_rolki(&w.r),
            w.dl,
            segs,
            sr,
            edytor::nazwa_sciezki(&w.film)
        ));
    }
    for w in wyniki {
        let r = &w.r;
        lines.push(String::new());
        lines.push(format!("## {}. {}", w.n, tytul_rolki(r)));
        lines.push(String::new());
        lines.push(format!(
            "- plik: `{}` (projekt: `{}`), {} ujęć, {:.1} s",
            edytor::nazwa_sciezki(&w.film),
            edytor::nazwa_sciezki(&edytor::project_path(&w.film)),
            w.ujecia,
            w.dl
        ));
        lines.push(format!(
            "- hook: {} (taktyka), dlaczego: {}",
            wartosc_lub_dash(r.get("taktyka")),
            wartosc_lub_dash(r.get("dlaczego"))
        ));
        lines.push(format!("- opis: {}", wartosc_lub_dash(r.get("opis"))));
        let hashtagi = match r.get("hashtagi") {
            Some(Value::Array(a)) if !a.is_empty() => {
                let mut czesci: Vec<&str> = Vec::with_capacity(a.len());
                for (i, v) in a.iter().enumerate() {
                    match v {
                        Value::String(s) => czesci.push(s.as_str()),
                        _ => {
                            return Err(traceback(
                                "TypeError",
                                format!(
                                    "sequence item {i}: expected str instance, {} found",
                                    fjson::typ_pythona(v)
                                ),
                            ));
                        }
                    }
                }
                czesci.join(" ")
            }
            Some(Value::String(s)) if !s.is_empty() => s.chars().map(|c| c.to_string()).collect::<Vec<_>>().join(" "),
            Some(Value::Object(m)) if !m.is_empty() => m.keys().cloned().collect::<Vec<_>>().join(" "),
            Some(v) if fjson::prawdziwa(v) => {
                return Err(traceback("TypeError", "can only join an iterable"));
            }
            _ => "–".to_owned(),
        };
        lines.push(format!("- hashtagi: {hashtagi}"));
        if let Some(Value::Object(oc)) = r.get("oceny")
            && !oc.is_empty()
        {
            let czesci = oc
                .iter()
                .map(|(k, v)| format!("{k} {}", py_str_value(v)))
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!("- oceny: {czesci}"));
        }
        if let Some(ok_d) = &w.okladka
            && ok_d.prawda()
        {
            let plik = ok_d.get("plik").map(Dane::tekst).unwrap_or_default();
            let t_ok = ok_d.get("t").map(|v| edytor::float_or(Some(v), 0.0)).unwrap_or(0.0);
            lines.push(format!(
                    "- okładka: `{plik}` (klatka z {t_ok:.1} s rolki: duża, ostra twarz; na TikToku i w Reels wybierz tę chwilę jako okładkę albo wgraj plik)"
                ));
        }
        if let Some(pk) = &w.pierwsza {
            if pk.get("bylo").is_some_and(Dane::prawda) {
                let przes = pk
                    .get("przesuniecie")
                    .map(|v| edytor::float_or(Some(v), 0.0))
                    .unwrap_or(0.0);
                lines.push(format!(
                    "- pierwsza klatka: przesunięta o {:+.2} s, bo była: {}",
                    przes,
                    edytor::tekst_opcji(pk.get("bylo"))
                ));
            } else if pk.get("uwaga").is_some_and(Dane::prawda) {
                lines.push(format!(
                    "- ⚠ pierwsza klatka: {} (przesuń początek segmentu w planie)",
                    edytor::tekst_opcji(pk.get("uwaga"))
                ));
            }
        }
    }
    let tekst = format!("{}\n", lines.join("\n"));
    przenosne::zapisz_platformowo(&out.join("KLIPY.md"), &tekst).map_err(BladSkryptu::from)?;
    Ok(())
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    match cmd.as_str() {
        "przygotuj" => cmd_przygotuj(&pola),
        "sprawdz" => cmd_sprawdz(&pola),
        "zbuduj" => cmd_zbuduj(&pola),
        _ => Err(traceback("KeyError", format!("'{cmd}'"))),
    }
}

/// Uruchamia `jarvo skrypt klipy` z argumentami `argv` (bez nazwy skryptu).
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::{Katalog, lavfi, w_osobnym_procesie};
    use serde_json::json;

    #[test]
    fn zbudowanie_jednej_rolki_zostawia_opis_drugiej() {
        if crate::testowe::bez_ffmpeg() {
            return;
        }
        let t = Katalog::nowy();
        // Katalog modeli jest plikiem, więc wykrywanie twarzy odpada od razu i nic nie pobiera z sieci.
        let bez_modelu = t.sciezka().join("modele");
        fs::write(&bez_modelu, "").unwrap();
        if w_osobnym_procesie(
            "klipy::testy::zbudowanie_jednej_rolki_zostawia_opis_drugiej",
            &[("JARVO_MODELS_DIR", bez_modelu.as_os_str())],
        )
        .is_some()
        {
            return;
        }
        let nagranie = t.sciezka().join("nagranie.mp4");
        lavfi("testsrc=s=320x180:r=10:d=22", &["-preset", "ultrafast"], &nagranie);
        let slowa: Vec<Value> = (0..40)
            .map(|i| json!([i as f64 * 0.5 + 0.1, i as f64 * 0.5 + 0.4, format!("słowo{i}")]))
            .collect();
        fs::write(edytor::speech_path(&nagranie), json!({ "words": slowa }).to_string()).unwrap();
        let plan = t.sciezka().join("plan.json");
        let tresc = json!({
            "zrodlo": nagranie,
            "rolki": [
                {"slug": "pierwsza", "tytul": "Poranna kawa", "opis": "Opis pierwszej", "segmenty": [{"od": 0.0, "do": 9.0}]},
                {"slug": "druga", "tytul": "Wieczorny spacer", "opis": "Opis drugiej", "segmenty": [{"od": 10.0, "do": 19.0}]},
            ],
        });
        fs::write(&plan, tresc.to_string()).unwrap();
        let out = t.sciezka().join("klipy");
        let zbuduj = |tylko: Option<&str>| {
            let pola = json!({"plan": plan, "out": out, "bez_renderu": true, "tylko": tylko});
            cmd_zbuduj(pola.as_object().unwrap())
        };
        zbuduj(None).unwrap();
        let calosc = fs::read_to_string(out.join("KLIPY.md")).unwrap();
        assert!(
            calosc.contains("Opis pierwszej") && calosc.contains("Opis drugiej"),
            "{calosc}"
        );
        zbuduj(Some("druga")).unwrap();
        assert_eq!(fs::read_to_string(out.join("KLIPY.md")).unwrap(), calosc);

        let Err(BladSkryptu::SystemExit(blad)) = zbuduj(Some("trzecia")) else {
            panic!("nieznana rolka przeszła bez błędu");
        };
        assert!(blad.contains("pierwsza, druga"), "{blad}");
        assert_eq!(fs::read_to_string(out.join("KLIPY.md")).unwrap(), calosc);
    }
}
