//! Logika edytora filmów z `hq/plugin/edytor.py`: normalizacja projektu, typografia, przejścia, karaoke,
//! maska sylwetek, koder H.264, polecenie eksportu ffmpeg, kopia podglądowa i eksport NLE.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write as IoWrite;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use flate2::Compression;
use flate2::write::ZlibEncoder;
use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona};
use jarvo_rdzen::system;
use regex::Regex;
use serde_json::{Map, Value};

use super::dzwiek::{
    glos_norm, glos_wejscie, rola_audio, sciszanie_graf, sciszanie_miks, sciszanie_norm,
};
use super::kolor::{kolor_lancuch, kolor_norm};
use super::proces;
use super::util::{
    f_liczba, int_py, mtime_f64, num_val, py_eq, py_g, py_round, py_round_int, py_strip,
    prawda_opt, str_or_empty, str_py, tekst_sciezki, with_name_py,
};

pub const MAX_CLIPS: usize = 200;
pub const MAX_TEXTS: usize = 60;
pub const MAX_TYPO: usize = 400;
pub const MAX_TYPO_WORDS: usize = 14;
pub const MAX_AUDIO: usize = 64;
pub const MAX_DURATION: f64 = 3.0 * 3600.0;
pub const MIN_CLIP: f64 = 0.04;
pub const CICHE_CIECIE: f64 = 0.025;
pub const ZANIK_MAX: f64 = 10.0;
const FPS_ALLOWED: [i64; 5] = [24, 25, 30, 50, 60];
const MAX_KROTSZY: f64 = 1080.0;
const PRZEJSCIE_D: f64 = 0.5;
const ROZMYCIE_PRZEJSCIA: f64 = 40.0;
const SZUM_MAX: f64 = 600.0;

const TYPO_MOTYWY: [&str; 14] = [
    "czysty",
    "kino",
    "ulica",
    "energia",
    "elegancki",
    "podcast",
    "vlog",
    "komiks",
    "magazyn",
    "tech",
    "nowoczesny",
    "retro",
    "neon",
    "show",
];
const TYPO_UKLADY: [&str; 7] = ["kolumna", "schodki", "srodek", "skos", "3d", "za", "rozrzut"];
const TYPO_WEJSCIA: [&str; 7] = ["ciecie", "pop", "kontur", "maska", "pisanie", "zjazd", "skok"];
const TYPO_WYJSCIA: [&str; 3] = ["ciecie", "zanik", "smuga"];
const TYPO_STYLE: [&str; 7] = ["wypelnij", "kontur", "3d", "blask", "tlo", "obrys", "show"];
const TYPO_KROJE: [&str; 83] = [
    "bricolage",
    "bricolageL",
    "montserrat",
    "montserratI",
    "montserratL",
    "unbounded",
    "unboundedL",
    "poppins",
    "poppinsL",
    "inter",
    "interL",
    "archivo",
    "rubik",
    "spartan",
    "kanit",
    "kanitI",
    "outfit",
    "syne",
    "raleway",
    "anton",
    "bebas",
    "barlow",
    "barlowI",
    "barlowL",
    "oswald",
    "teko",
    "fjalla",
    "staatliches",
    "shoulders",
    "saira",
    "titan",
    "baloo",
    "balooL",
    "nunito",
    "paytone",
    "dynapuff",
    "coiny",
    "grandstander",
    "playfair",
    "playfairI",
    "instrument",
    "instrumentI",
    "abril",
    "dmserif",
    "dmserifI",
    "lora",
    "bodoni",
    "cormorant",
    "cormorantI",
    "fraunces",
    "alfaslab",
    "yeseva",
    "caveat",
    "pacifico",
    "dancing",
    "lobster",
    "kaushan",
    "greatvibes",
    "amatic",
    "brush",
    "patrick",
    "graffiti",
    "shrikhand",
    "bangers",
    "neon",
    "grunge",
    "righteous",
    "bungee",
    "monoton",
    "pixel",
    "glitch",
    "bubbles",
    "russo",
    "blackops",
    "sigmar",
    "rammetto",
    "space",
    "spaceL",
    "mono",
    "audiowide",
    "chakra",
    "spaceMono",
    "majorMono",
];
const TYPO_KAMERY: [&str; 3] = ["brak", "spokojna", "dynamiczna"];
const TYPO_RUCHY: [&str; 4] = ["najazd", "odjazd", "przesuniecie", "brak"];
const TYPO_KIERUNKI: [&str; 4] = ["lewo", "prawo", "gora", "dol"];
const TYPO_KRZYWE: [&str; 2] = ["plynnie", "uderzenie"];
const TYPO_OSTROSC: [&str; 2] = ["napis", "osoba"];
const TYPO_EFEKTY: [&str; 2] = ["pierscien", "przejscie"];
const EFEKT_KIERUNKI: [&str; 2] = ["lewo", "prawo"];
const EFEKT_KOLEJNOSC: [&str; 2] = ["za-przod", "przod-za"];
const EFEKT_SLEDZ: usize = 40;
const KAMERA_Z_PRZOD: f64 = 0.8;
const KAMERA_Z_TYL: f64 = 1.3;
const KAMERA_ZMAX: f64 = 0.25;
const KAMERA_SILA_SPOKOJNA: f64 = 0.35;
const KAMERA_SILA_DYNAMICZNA: f64 = 0.6;
const KAMERA_UDERZENIE: f64 = 0.4;
const KAMERA_MIN_BLOK: f64 = 0.6;
const KAMERA_TRZYMAJ: f64 = 2.5;
const KAMERA_SKALA: f64 = 1.15;
const TYPO_LEAD: f64 = 0.03;
const PRZEJSCIA: [&str; 16] = [
    "fade",
    "fadeblack",
    "fadewhite",
    "blur",
    "zoomin",
    "pixelize",
    "slideleft",
    "slideright",
    "slideup",
    "slidedown",
    "coverleft",
    "coverright",
    "wipeleft",
    "wiperight",
    "smoothleft",
    "circleopen",
];

const VAAPI_KONIEC: &str = "format=nv12,hwupload";
const KARTA_DOMYSLNA: &str = "/dev/dri/renderD128";
const KODER_ENV: &str = "JARVO_WIDEO_KODER";
const LIMITER_EKSPORTU: &str =
    "aresample=192000,alimiter=limit=0.79:level=false,aresample=48000";

static ROBOCZE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(qa|arkusz|klatk[ai]|kandydaci|porownanie|galeria|wzor)\b|[-_](qa|arkusz|telefon|pasek)\b")
        .expect("wzorzec plików roboczych")
});
static NAZYWO_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\At_[0-9a-f]{4,32}\z").expect("wzorzec zadania"));
static EDYCJA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-edycja(?:-\d+)?\z").expect("wzorzec nazwy eksportu"));
static KARTA_VAAPI: LazyLock<Mutex<Option<Option<String>>>> = LazyLock::new(|| Mutex::new(None));

#[derive(Debug, Clone)]
pub enum BladEdycji {
    Projekt(String),
    Wartosc(String),
    Wewnetrzny(String),
    Wyjscie(String),
}

impl BladEdycji {
    pub fn komunikat(&self) -> String {
        match self {
            Self::Projekt(s) | Self::Wartosc(s) | Self::Wewnetrzny(s) | Self::Wyjscie(s) => s.clone(),
        }
    }
}

fn projekt(msg: impl Into<String>) -> BladEdycji {
    BladEdycji::Projekt(msg.into())
}

fn wartosc(msg: impl Into<String>) -> BladEdycji {
    BladEdycji::Wartosc(msg.into())
}

fn wewn(msg: impl Into<String>) -> BladEdycji {
    BladEdycji::Wewnetrzny(msg.into())
}

#[derive(Clone, Debug)]
pub struct Canvas {
    pub w: i64,
    pub h: i64,
    pub fps: i64,
}

#[derive(Clone, Debug)]
pub struct Transition {
    pub typ: String,
    pub dur: f64,
}

#[derive(Clone, Debug)]
pub struct Klip {
    pub src: PathBuf,
    pub kind: &'static str,
    pub in_: f64,
    pub out: f64,
    pub speed: f64,
    pub volume: f64,
    pub muted: bool,
    pub fit: &'static str,
    pub fx: f64,
    pub fy: f64,
    pub zoom: f64,
    pub fade_in: f64,
    pub fade_out: f64,
    pub transition: Option<Transition>,
    pub color: Option<Value>,
    pub voice: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Tekst {
    pub start: f64,
    pub end: f64,
    pub i: usize,
    pub kara: Option<Vec<(f64, f64, usize)>>,
}

#[derive(Clone, Debug)]
pub struct AudioEl {
    pub src: PathBuf,
    pub in_: f64,
    pub out: f64,
    pub start: f64,
    pub volume: f64,
    pub rola: String,
    pub voice: Option<String>,
    pub fade_in: f64,
    pub fade_out: f64,
}

#[derive(Clone, Debug)]
pub struct Przejscie {
    pub typ: String,
    pub d: f64,
}

#[derive(Clone, Debug)]
pub struct KameraPlan {
    pub styl: String,
    pub przyslona: f64,
    pub ostrosc: String,
}

#[derive(Clone, Debug)]
pub struct KameraRuch {
    pub ruch: String,
    pub sila: Option<f64>,
    pub krzywa: String,
    pub kierunek: Option<String>,
    pub slowo: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct Efekt {
    pub rodzaj: String,
    pub kierunek: String,
    pub predkosc: Option<f64>,
    pub nachylenie: Option<f64>,
    pub powtorz: Option<bool>,
    pub kolejnosc: Option<String>,
    pub sledz: Option<Vec<[f64; 3]>>,
}

#[derive(Clone, Debug)]
pub struct Slowo {
    pub t: f64,
    pub k: f64,
    pub tekst: String,
    pub waga: i64,
    pub linia: i64,
    pub glebia: Option<i64>,
    pub kolor: Option<String>,
    pub kroj: Option<String>,
    pub styl: Option<String>,
    pub plyta: Option<bool>,
    pub wejscie: Option<String>,
    pub wielkie: Option<bool>,
    pub skala: Option<f64>,
    pub z: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct Blok {
    pub id: String,
    pub start: f64,
    pub end: f64,
    pub uklad: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub rot: f64,
    pub tilt: f64,
    pub rozmiar: f64,
    pub warstwa: String,
    pub slowa: Vec<Slowo>,
    pub wejscie: Option<String>,
    pub wyjscie: Option<String>,
    pub z: Option<f64>,
    pub kamera: Option<KameraRuch>,
    pub efekt: Option<Efekt>,
}

#[derive(Clone, Debug)]
pub struct Typo {
    pub motyw: String,
    pub akcent: Option<String>,
    pub paleta: Option<Vec<String>>,
    pub odstep: Option<String>,
    pub kamera: Option<KameraPlan>,
    pub bloki: Vec<Blok>,
}

#[derive(Clone, Debug)]
pub struct Projekt {
    pub canvas: Canvas,
    pub clips: Vec<Klip>,
    pub texts: Vec<Tekst>,
    pub audio: Vec<AudioEl>,
    pub duration: f64,
    pub przejscia: Vec<Option<Przejscie>>,
    pub typo: Typo,
    pub sciszanie: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct TypoWarstwy {
    pub tyl: Option<PathBuf>,
    pub przod: Option<PathBuf>,
}

pub fn project_path(video: &Path) -> PathBuf {
    with_name_py(video, &format!("{}.edycja.json", super::util::stem_py(video)))
}

pub fn speech_path(src: &Path) -> PathBuf {
    with_name_py(src, &format!("{}.mowa.json", super::util::stem_py(src)))
}

pub fn auto_srt_path(src: &Path) -> PathBuf {
    with_name_py(src, &format!("{}.auto.srt", super::util::stem_py(src)))
}

pub fn czy_nazywo_id(s: &str) -> bool {
    NAZYWO_ID_RE.is_match(s)
}

pub fn plik_roboczy(p: &Path) -> bool {
    ROBOCZE_RE.is_match(&super::util::stem_py(p))
}

fn even(n: f64) -> i64 {
    let k = py_round_int(n);
    (k - k.rem_euclid(2)).max(2)
}

pub fn kadr_eksportu(w: i64, h: i64) -> (i64, i64) {
    let k = (MAX_KROTSZY / (w.min(h).max(1) as f64)).min(1.0);
    (
        even((w as f64 * k + 0.5).floor()),
        even((h as f64 * k + 0.5).floor()),
    )
}

pub fn zanik(x: &Map<String, Value>, d: f64) -> (f64, f64) {
    let lim = 0.0f64.max(ZANIK_MAX.min(d / 2.0));
    (
        num_val(x.get("fadeIn"), 0.0, ZANIK_MAX, 0.0).min(lim),
        num_val(x.get("fadeOut"), 0.0, ZANIK_MAX, 0.0).min(lim),
    )
}

pub fn ciche_ciecie(d: f64) -> f64 {
    CICHE_CIECIE.min(d.max(0.0) / 4.0)
}

pub fn ciagly(a: Option<&Klip>, b: Option<&Klip>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return false;
    };
    a.kind == "video"
        && b.kind == "video"
        && a.src == b.src
        && (b.in_ - a.out).abs() < 1e-3
        && a.speed == b.speed
        && !a.muted
        && !b.muted
        && a.volume == b.volume
        && a.voice == b.voice
}

pub fn ciagle_audio(a: &AudioEl, b: &AudioEl) -> bool {
    a.src == b.src
        && (b.in_ - a.out).abs() < 1e-3
        && (b.start - a.start - (a.out - a.in_)).abs() < 1e-3
        && a.volume == b.volume
        && a.voice == b.voice
}

pub fn afade(fi: f64, fo: f64, st: f64, d: f64) -> String {
    let mut out = Vec::new();
    if fi > 0.0 {
        out.push(format!(
            "afade=t=in:st={}:d={}:curve=tri",
            f_liczba(st),
            f_liczba(fi)
        ));
    }
    if fo > 0.0 {
        out.push(format!(
            "afade=t=out:st={}:d={}:curve=tri",
            f_liczba(st + d - fo),
            f_liczba(fo)
        ));
    }
    out.join(",")
}

fn bez_bool(v: Option<&Value>) -> Option<&Value> {
    match v {
        Some(Value::Bool(_)) => None,
        inne => inne,
    }
}

fn kamera_ruch_norm(raw: Option<&Value>, n_slow: usize) -> Option<KameraRuch> {
    let raw = raw?.as_object()?;
    let ruch = match raw.get("ruch") {
        Some(Value::String(s)) if TYPO_RUCHY.contains(&s.as_str()) => s.clone(),
        _ => return None,
    };
    if ruch == "brak" {
        return Some(KameraRuch {
            ruch,
            sila: None,
            krzywa: String::new(),
            kierunek: None,
            slowo: None,
        });
    }
    let sila = Some(py_round(num_val(raw.get("sila"), 0.05, 1.0, 0.5), 3));
    let krzywa = match raw.get("krzywa") {
        Some(Value::String(s)) if TYPO_KRZYWE.contains(&s.as_str()) => s.clone(),
        _ => "plynnie".to_owned(),
    };
    let kierunek = if ruch == "przesuniecie" {
        Some(
            match raw.get("kierunek") {
                Some(Value::String(s)) if TYPO_KIERUNKI.contains(&s.as_str()) => s.clone(),
                _ => "prawo".to_owned(),
            },
        )
    } else {
        None
    };
    let slowo = match raw.get("slowo") {
        Some(Value::Number(n)) if n.is_i64() || n.is_u64() => {
            let i = n.as_i64().unwrap_or(-1);
            if i >= 0 && (i as usize) < n_slow {
                Some(i as usize)
            } else {
                None
            }
        }
        _ => None,
    };
    Some(KameraRuch {
        ruch,
        sila,
        krzywa,
        kierunek,
        slowo,
    })
}

fn efekt_norm(raw: Option<&Value>) -> Option<Efekt> {
    let raw = raw?.as_object()?;
    let rodzaj = match raw.get("rodzaj") {
        Some(Value::String(s)) if TYPO_EFEKTY.contains(&s.as_str()) => s.clone(),
        _ => return None,
    };
    let pier = rodzaj == "pierscien";
    let kierunek = match raw.get("kierunek") {
        Some(Value::String(s)) if EFEKT_KIERUNKI.contains(&s.as_str()) => s.clone(),
        _ => if pier { "lewo" } else { "prawo" }.to_owned(),
    };
    let mut e = Efekt {
        rodzaj,
        kierunek,
        predkosc: None,
        nachylenie: None,
        powtorz: None,
        kolejnosc: None,
        sledz: None,
    };
    if pier {
        e.predkosc = Some(py_round(
            num_val(bez_bool(raw.get("predkosc")), 5.0, 180.0, 40.0),
            2,
        ));
        e.nachylenie = Some(py_round(
            num_val(bez_bool(raw.get("nachylenie")), -40.0, 40.0, 14.0),
            2,
        ));
        if matches!(raw.get("powtorz"), Some(Value::Bool(false))) {
            e.powtorz = Some(false);
        }
    } else {
        e.kolejnosc = Some(
            match raw.get("kolejnosc") {
                Some(Value::String(s)) if EFEKT_KOLEJNOSC.contains(&s.as_str()) => s.clone(),
                _ => "za-przod".to_owned(),
            },
        );
    }
    let mut sledz: Vec<[f64; 3]> = Vec::new();
    if let Some(arr) = raw.get("sledz").and_then(Value::as_array) {
        for q in arr {
            let Some(q) = q.as_array() else {
                continue;
            };
            if q.len() != 3 {
                continue;
            }
            let liczba = |v: &Value| matches!(v, Value::Number(n) if n.as_f64().is_some_and(f64::is_finite));
            if !q.iter().all(liczba) {
                continue;
            }
            sledz.push([
                py_round(num_val(Some(&q[0]), 0.0, MAX_DURATION, 0.0), 3),
                py_round(num_val(Some(&q[1]), -1.0, 1.0, 0.0), 4),
                py_round(num_val(Some(&q[2]), -1.0, 1.0, 0.0), 4),
            ]);
        }
    }
    if !sledz.is_empty() {
        sledz.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap_or(std::cmp::Ordering::Equal));
        sledz.truncate(EFEKT_SLEDZ);
        e.sledz = Some(sledz);
    }
    Some(e)
}

pub fn normalize_typo(raw: Option<&Value>, total: f64) -> Typo {
    let pusta = Map::new();
    let raw = raw.and_then(Value::as_object).unwrap_or(&pusta);
    let motyw = match raw.get("motyw") {
        Some(Value::String(s)) if TYPO_MOTYWY.contains(&s.as_str()) => s.clone(),
        _ => "czysty".to_owned(),
    };
    let akcent = match raw.get("akcent") {
        Some(Value::String(s)) if super::kolor::hex_match(s) => Some(s.clone()),
        _ => None,
    };
    let paleta = raw.get("paleta").and_then(Value::as_array).map(|a| {
        let mut out: Vec<String> = Vec::new();
        for x in a {
            if let Value::String(s) = x
                && super::kolor::hex_match(s)
            {
                out.push(s.to_uppercase());
                if out.len() == 4 {
                    break;
                }
            }
        }
        out
    });
    let paleta = paleta.filter(|v| !v.is_empty());
    let odstep = if matches!(raw.get("odstep"), Some(Value::String(s)) if s == "tusz") {
        Some("tusz".to_owned())
    } else {
        None
    };
    let kamera = raw.get("kamera").and_then(Value::as_object).map(|k| KameraPlan {
        styl: match k.get("styl") {
            Some(Value::String(s)) if TYPO_KAMERY.contains(&s.as_str()) => s.clone(),
            _ => "brak".to_owned(),
        },
        przyslona: py_round(num_val(k.get("przyslona"), 0.0, 1.0, 0.5), 3),
        ostrosc: match k.get("ostrosc") {
            Some(Value::String(s)) if TYPO_OSTROSC.contains(&s.as_str()) => s.clone(),
            _ => "napis".to_owned(),
        },
    });
    let mut bloki: Vec<Blok> = Vec::new();
    if let Some(arr) = raw.get("bloki").and_then(Value::as_array) {
        for b in arr.iter().take(MAX_TYPO) {
            let Some(b) = b.as_object() else {
                continue;
            };
            let Some(slowa_arr) = b.get("slowa").and_then(Value::as_array) else {
                continue;
            };
            let s = num_val(b.get("start"), 0.0, total, 0.0);
            let e = num_val(b.get("end"), 0.0, total, s);
            if e - s < MIN_CLIP {
                continue;
            }
            let mut slowa: Vec<Slowo> = Vec::new();
            for w in slowa_arr.iter().take(MAX_TYPO_WORDS) {
                let Some(w) = w.as_object() else {
                    continue;
                };
                let tekst = py_strip(&str_or_empty(w.get("tekst"))).to_owned();
                if tekst.is_empty() {
                    continue;
                }
                let t = num_val(w.get("t"), 0.0, e - s, 0.0);
                let k_val = num_val(w.get("k"), t, e - s, t);
                let waga = num_val(w.get("waga"), 0.0, 3.0, 1.0).trunc() as i64;
                let linia = num_val(
                    w.get("linia"),
                    0.0,
                    MAX_TYPO_WORDS as f64,
                    slowa.len() as f64,
                )
                .trunc() as i64;
                let glebia = match w.get("glebia") {
                    Some(v) if py_eq(v, &Value::from(1)) => Some(1),
                    Some(v) if py_eq(v, &Value::from(-1)) => Some(-1),
                    _ => None,
                };
                let kolor = match w.get("kolor") {
                    Some(Value::String(s)) if super::kolor::hex_match(s) => Some(s.clone()),
                    _ => None,
                };
                let kroj = match w.get("kroj") {
                    Some(Value::String(s)) if TYPO_KROJE.contains(&s.as_str()) => Some(s.clone()),
                    _ => None,
                };
                let styl = match w.get("styl") {
                    Some(Value::String(s)) if TYPO_STYLE.contains(&s.as_str()) => Some(s.clone()),
                    _ => None,
                };
                let plyta = if matches!(w.get("plyta"), Some(Value::Bool(true))) {
                    Some(true)
                } else {
                    None
                };
                let wejscie = match w.get("wejscie") {
                    Some(Value::String(s)) if TYPO_WEJSCIA.contains(&s.as_str()) => Some(s.clone()),
                    _ => None,
                };
                let wielkie = match w.get("wielkie") {
                    Some(Value::Bool(b)) => Some(*b),
                    _ => None,
                };
                let skala = match w.get("skala") {
                    Some(v) if !v.is_null() => {
                        Some(py_round(num_val(Some(v), 0.3, 3.0, 1.0), 3))
                    }
                    _ => None,
                };
                let z = match w.get("z") {
                    Some(v) if !v.is_null() => {
                        Some(py_round(num_val(Some(v), 0.3, 3.0, 1.0), 3))
                    }
                    _ => None,
                };
                slowa.push(Slowo {
                    t: py_round(t, 3),
                    k: py_round(k_val, 3),
                    tekst: tekst.chars().take(40).collect(),
                    waga,
                    linia,
                    glebia,
                    kolor,
                    kroj,
                    styl,
                    plyta,
                    wejscie,
                    wielkie,
                    skala,
                    z,
                });
            }
            if slowa.is_empty() {
                continue;
            }
            let id = if prawda_opt(b.get("id")) {
                str_py(b.get("id"))
            } else {
                format!("b{}", bloki.len())
            };
            let kamera_bloku = kamera_ruch_norm(b.get("kamera"), slowa.len());
            let nb = Blok {
                id: id.chars().take(32).collect(),
                start: py_round(s, 3),
                end: py_round(e, 3),
                uklad: match b.get("uklad") {
                    Some(Value::String(s)) if TYPO_UKLADY.contains(&s.as_str()) => s.clone(),
                    _ => "kolumna".to_owned(),
                },
                x: py_round(num_val(b.get("x"), 0.0, 1.0, 0.5), 4),
                y: py_round(num_val(b.get("y"), 0.0, 1.0, 0.3), 4),
                w: py_round(num_val(b.get("w"), 0.15, 1.0, 0.62), 4),
                rot: py_round(num_val(b.get("rot"), -45.0, 45.0, 0.0), 2),
                tilt: py_round(num_val(b.get("tilt"), -45.0, 45.0, 0.0), 2),
                rozmiar: py_round(num_val(b.get("rozmiar"), 0.3, 3.0, 1.0), 3),
                warstwa: if matches!(b.get("warstwa"), Some(Value::String(s)) if s == "tyl") {
                    "tyl".to_owned()
                } else {
                    "przod".to_owned()
                },
                slowa,
                wejscie: match b.get("wejscie") {
                    Some(Value::String(s)) if TYPO_WEJSCIA.contains(&s.as_str()) => Some(s.clone()),
                    _ => None,
                },
                wyjscie: match b.get("wyjscie") {
                    Some(Value::String(s)) if TYPO_WYJSCIA.contains(&s.as_str()) => Some(s.clone()),
                    _ => None,
                },
                z: match b.get("z") {
                    Some(v) if !v.is_null() => {
                        Some(py_round(num_val(Some(v), 0.3, 3.0, 1.0), 3))
                    }
                    _ => None,
                },
                kamera: kamera_bloku,
                efekt: efekt_norm(b.get("efekt")),
            };
            bloki.push(nb);
        }
    }
    bloki.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Typo {
        motyw,
        akcent,
        paleta,
        odstep,
        kamera,
        bloki,
    }
}

fn karaoke_words(t: &Map<String, Value>) -> Option<Vec<String>> {
    if !prawda_opt(t.get("hl")) {
        return None;
    }
    let words = t.get("words").and_then(Value::as_array)?;
    let text = str_or_empty(t.get("text"));
    let toks: Vec<String> = system::py_split(&text).map(str::to_owned).collect();
    if words.is_empty() || words.len() != toks.len() || words.len() > 40 {
        return None;
    }
    Some(toks)
}

fn karaoke_windows(t: &Map<String, Value>, s: f64, e: f64) -> Option<Vec<(f64, f64, usize)>> {
    karaoke_words(t)?;
    let words = t.get("words").and_then(Value::as_array)?;
    let mut starts: Vec<f64> = Vec::with_capacity(words.len());
    let mut top = 0.0f64;
    for w in words {
        let rel = match w {
            Value::Array(a) if !a.is_empty() => num_val(Some(&a[0]), 0.0, MAX_DURATION, 0.0),
            _ => 0.0,
        };
        top = top.max(rel);
        starts.push(e.min(s + top));
    }
    let mut out = Vec::new();
    for j in 0..starts.len() {
        let a = if j == 0 { s } else { starts[j] };
        let b = if j == starts.len() - 1 { e } else { starts[j + 1] };
        if b - a >= 0.001 {
            out.push((a, b, j));
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

pub fn layout_clips(clips: &[Klip]) -> Vec<(usize, f64, f64)> {
    let mut out = Vec::with_capacity(clips.len());
    let mut t = 0.0f64;
    for (i, c) in clips.iter().enumerate() {
        let d = (c.out - c.in_) / c.speed;
        out.push((i, t, t + d));
        t += d;
    }
    out
}

pub fn przejscia_osi(clips: &[Klip], fps: i64) -> Vec<Option<Przejscie>> {
    let mut out = Vec::with_capacity(clips.len());
    let dl = |c: &Klip| (c.out - c.in_) / c.speed;
    for i in 0..clips.len() {
        let tr = clips[i].transition.as_ref();
        let n = clips.get(i + 1);
        let Some(n) = n else {
            out.push(None);
            continue;
        };
        let Some(tr) = tr else {
            out.push(None);
            continue;
        };
        if !PRZEJSCIA.contains(&tr.typ.as_str()) {
            out.push(None);
            continue;
        }
        let cap = 2 * ((dl(&clips[i]).min(dl(n)) * fps as f64 / 2.0 + 1e-6).floor() as i64);
        let k = (2 * ((tr.dur * fps as f64 / 2.0 + 0.5).floor() as i64)).min(cap);
        out.push(if k >= 2 {
            Some(Przejscie {
                typ: tr.typ.clone(),
                d: k as f64 / fps as f64,
            })
        } else {
            None
        });
    }
    out
}

pub fn normalize(
    project: &Value,
    resolve: &mut dyn FnMut(&str) -> Option<PathBuf>,
) -> Result<Projekt, BladEdycji> {
    let Some(project) = project.as_object() else {
        return Err(projekt("Projekt musi być obiektem JSON."));
    };
    let pusta = Map::new();
    let cv = match project.get("canvas") {
        Some(v) if prawdziwa(v) => v.as_object().ok_or_else(|| wewn("canvas"))?,
        _ => &pusta,
    };
    let fps_raw = num_val(cv.get("fps"), 1.0, 60.0, 30.0).trunc() as i64;
    let cw = even(num_val(cv.get("w"), 16.0, 3840.0, 1920.0));
    let ch = even(num_val(cv.get("h"), 16.0, 3840.0, 1080.0));
    let (cw, ch) = kadr_eksportu(cw, ch);
    let fps = FPS_ALLOWED
        .iter()
        .copied()
        .min_by_key(|f| (*f - fps_raw).abs())
        .unwrap_or(30);
    let canvas = Canvas { w: cw, h: ch, fps };
    let mut clips: Vec<Klip> = Vec::new();
    let clips_raw: &[Value] = match project.get("clips") {
        Some(v) if prawdziwa(v) => v.as_array().ok_or_else(|| wewn("clips"))?.as_slice(),
        _ => &[],
    };
    for c in clips_raw.iter().take(MAX_CLIPS + 1) {
        if clips.len() >= MAX_CLIPS {
            return Err(projekt(format!("Najwyżej {MAX_CLIPS} klipów.")));
        }
        let pusty = Map::new();
        let c = match c {
            v if prawdziwa(v) => v.as_object().ok_or_else(|| wewn("klip"))?,
            _ => &pusty,
        };
        let src_val = c.get("src");
        let raw_src = str_or_empty(src_val);
        let path = resolve(&raw_src);
        let kind = path
            .as_ref()
            .and_then(|p| crate::media::media_kind(p));
        let Some(kind) = kind.filter(|k| *k == "video" || *k == "image") else {
            return Err(projekt(format!(
                "Klip spoza katalogów floty albo nie wideo/obraz: {}",
                tekst_pythona(src_val.unwrap_or(&Value::Null))
            )));
        };
        let path = path.unwrap();
        let a = num_val(c.get("in"), 0.0, MAX_DURATION, 0.0);
        let b = num_val(c.get("out"), 0.0, MAX_DURATION, a + 3.0);
        if b - a < MIN_CLIP {
            return Err(projekt(format!(
                "Klip krótszy niż klatka: {}",
                jarvo_rdzen::fundament::sciezka::nazwa_path(&path)
            )));
        }
        let speed = if kind == "image" {
            1.0
        } else {
            num_val(c.get("speed"), 0.25, 4.0, 1.0)
        };
        let volume = num_val(c.get("volume"), 0.0, 2.0, 1.0);
        let muted = prawda_opt(c.get("muted"));
        let fit = match c.get("fit") {
            Some(Value::String(s)) if s == "cover" || s == "blur" => {
                if s == "cover" { "cover" } else { "blur" }
            }
            _ => "contain",
        };
        let fx = num_val(c.get("fx"), 0.0, 1.0, 0.5);
        let fy = num_val(c.get("fy"), 0.0, 1.0, 0.5);
        let zoom = num_val(c.get("zoom"), 1.0, 3.0, 1.0);
        let (fi, fo) = zanik(c, (b - a) / speed);
        let transition = c.get("transition").and_then(Value::as_object).and_then(|tr| {
            let typ = match tr.get("type") {
                Some(Value::String(s)) if PRZEJSCIA.contains(&s.as_str()) => s.clone(),
                _ => return None,
            };
            Some(Transition {
                typ,
                dur: num_val(tr.get("dur"), 0.1, 3.0, PRZEJSCIE_D),
            })
        });
        let color = kolor_norm(c.get("color").unwrap_or(&Value::Null));
        let voice = if kind == "video" {
            glos_norm(c.get("voice"))
        } else {
            None
        };
        clips.push(Klip {
            src: path,
            kind,
            in_: a,
            out: b,
            speed,
            volume,
            muted,
            fit,
            fx,
            fy,
            zoom,
            fade_in: if fi != 0.0 || fo != 0.0 { fi } else { 0.0 },
            fade_out: if fi != 0.0 || fo != 0.0 { fo } else { 0.0 },
            transition,
            color,
            voice,
        });
    }
    if clips.is_empty() {
        return Err(projekt(
            "Oś czasu jest pusta: dodaj co najmniej jeden klip.",
        ));
    }
    let total: f64 = clips
        .iter()
        .map(|c| (c.out - c.in_) / c.speed)
        .sum();
    if total > MAX_DURATION {
        return Err(projekt("Film dłuższy niż 3 godziny."));
    }
    let mut texts: Vec<Tekst> = Vec::new();
    if let Some(arr) = project.get("texts") {
        if prawdziwa(arr) {
            let arr = arr.as_array().ok_or_else(|| wewn("texts"))?;
            for (i, t) in arr.iter().take(MAX_TEXTS).enumerate() {
                let Some(t) = t.as_object() else {
                    return Err(wewn("tekst"));
                };
                let s = num_val(t.get("start"), 0.0, total, 0.0);
                let e = num_val(t.get("end"), 0.0, total, s);
                if e - s >= MIN_CLIP {
                    let kara = karaoke_windows(t, s, e);
                    texts.push(Tekst {
                        start: s,
                        end: e,
                        i,
                        kara,
                    });
                }
            }
        }
    }
    let mut audio: Vec<AudioEl> = Vec::new();
    if let Some(arr) = project.get("audio") {
        if prawdziwa(arr) {
            let arr = arr.as_array().ok_or_else(|| wewn("audio"))?;
            for m in arr.iter().take(MAX_AUDIO) {
                let pusty = Map::new();
                let m = match m {
                    v if prawdziwa(v) => v.as_object().ok_or_else(|| wewn("audio"))?,
                    _ => &pusty,
                };
                let raw_src = str_or_empty(m.get("src"));
                let path = resolve(&raw_src);
                let Some(path) = path else {
                    return Err(projekt(format!(
                        "Ścieżka dźwięku spoza katalogów floty: {}",
                        tekst_pythona(m.get("src").unwrap_or(&Value::Null))
                    )));
                };
                if !matches!(crate::media::media_kind(&path), Some("audio" | "video")) {
                    return Err(projekt(format!(
                        "Ścieżka dźwięku spoza katalogów floty: {}",
                        tekst_pythona(m.get("src").unwrap_or(&Value::Null))
                    )));
                }
                let a = num_val(m.get("in"), 0.0, MAX_DURATION, 0.0);
                let mut b = num_val(m.get("out"), 0.0, MAX_DURATION, a);
                let start = num_val(m.get("start"), 0.0, total, 0.0);
                b = b.min(a + (total - start));
                if b - a >= MIN_CLIP {
                    let rola = rola_audio(&Value::Object(m.clone()), &path, b - a);
                    let voice = glos_norm(m.get("voice"));
                    let (fi, fo) = zanik(m, b - a);
                    audio.push(AudioEl {
                        src: path,
                        in_: a,
                        out: b,
                        start,
                        volume: num_val(m.get("volume"), 0.0, 2.0, 1.0),
                        rola,
                        voice,
                        fade_in: fi,
                        fade_out: fo,
                    });
                }
            }
        }
    }
    let przejscia = przejscia_osi(&clips, canvas.fps);
    let typo = normalize_typo(project.get("typo"), total);
    let sciszanie = sciszanie_norm(project.get("sciszanie"));
    Ok(Projekt {
        canvas,
        clips,
        texts,
        audio,
        duration: total,
        przejscia,
        typo,
        sciszanie,
    })
}

pub fn typo_warstwy(b: &Blok) -> Vec<&'static str> {
    if b.efekt.as_ref().is_some_and(|e| TYPO_EFEKTY.contains(&e.rodzaj.as_str())) {
        return vec!["tyl", "przod"];
    }
    let blok = if b.warstwa == "tyl" { "tyl" } else { "przod" };
    let mut ma_tyl = false;
    let mut ma_przod = false;
    for w in &b.slowa {
        let warstwa = match w.z {
            Some(z) => {
                if z.clamp(0.3, 3.0) > 1.0 {
                    "tyl"
                } else {
                    "przod"
                }
            }
            None => blok,
        };
        if warstwa == "tyl" {
            ma_tyl = true;
        } else {
            ma_przod = true;
        }
    }
    let mut out = Vec::new();
    if ma_tyl {
        out.push("tyl");
    }
    if ma_przod {
        out.push("przod");
    }
    out
}

pub fn plik_listy(p: &Path) -> String {
    format!("file '{}'", tekst_sciezki(p).replace('\'', "'\\''"))
}

pub fn typo_concat(
    segments: &[(f64, Option<PathBuf>)],
    blank: &Path,
    dest: &Path,
) -> Result<Option<PathBuf>, BladEdycji> {
    if !segments.iter().any(|(_, p)| p.is_some()) {
        return Ok(None);
    }
    let mut lines: Vec<String> = vec!["ffconcat version 1.0".to_owned()];
    for (dur, png) in segments {
        if *dur >= 0.0005 {
            lines.push(plik_listy(png.as_deref().unwrap_or(blank)));
            lines.push(format!("duration {dur:.4}"));
        }
    }
    lines.push(plik_listy(blank));
    fs::write(dest, format!("{}\n", lines.join("\n")).as_bytes())
        .map_err(|e| wewn(e.to_string()))?;
    Ok(Some(dest.to_path_buf()))
}

pub fn blank_png(path: &Path, w: i64, h: i64) -> Result<PathBuf, BladEdycji> {
    let wu = w.max(0) as u32;
    let hu = h.max(0) as u32;
    let mut raw: Vec<u8> = Vec::with_capacity((4 * wu as usize + 1) * hu as usize);
    for _ in 0..hu {
        raw.push(0);
        raw.extend(std::iter::repeat_n(0u8, 4 * wu as usize));
    }
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    enc.write_all(&raw).map_err(|e| wewn(e.to_string()))?;
    let idat = enc.finish().map_err(|e| wewn(e.to_string()))?;
    let chunk = |kind: &[u8; 4], data: &[u8]| -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + data.len());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut h = crc32fast::Hasher::new();
        h.update(kind);
        h.update(data);
        out.extend_from_slice(&h.finalize().to_be_bytes());
        out
    };
    let mut png: Vec<u8> = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&wu.to_be_bytes());
    ihdr.extend_from_slice(&hu.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    png.extend(chunk(b"IHDR", &ihdr));
    png.extend(chunk(b"IDAT", &idat));
    png.extend(chunk(b"IEND", &[]));
    fs::write(path, &png).map_err(|e| wewn(e.to_string()))?;
    Ok(path.to_path_buf())
}

pub fn karaoke_concat(
    p: &Projekt,
    pngs: &HashMap<usize, Vec<PathBuf>>,
    blank: &Path,
    dest: &Path,
) -> Result<Option<PathBuf>, BladEdycji> {
    let mut events: Vec<(f64, f64, PathBuf)> = Vec::new();
    for x in &p.texts {
        if let Some(kara) = &x.kara {
            for (a, b, j) in kara {
                let png = pngs
                    .get(&x.i)
                    .and_then(|v| v.get(*j))
                    .cloned()
                    .ok_or_else(|| wewn("IndexError"))?;
                events.push((*a, *b, png));
            }
        }
    }
    if events.is_empty() {
        return Ok(None);
    }
    events.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| tekst_sciezki(&a.2).cmp(&tekst_sciezki(&b.2)))
    });
    let mut lines: Vec<String> = vec!["ffconcat version 1.0".to_owned()];
    let mut t = 0.0f64;
    let mut_dodaj = |lines: &mut Vec<String>, path: &Path, dur: f64| {
        if dur >= 0.001 {
            lines.push(plik_listy(path));
            lines.push(format!("duration {dur:.3}"));
        }
    };
    for (a, b, png) in events {
        if b <= t {
            continue;
        }
        let a = a.max(t);
        mut_dodaj(&mut lines, blank, a - t);
        mut_dodaj(&mut lines, &png, b - a);
        t = b;
    }
    mut_dodaj(&mut lines, blank, (p.duration - t).max(0.0));
    lines.push(plik_listy(blank));
    fs::write(dest, format!("{}\n", lines.join("\n")).as_bytes())
        .map_err(|e| wewn(e.to_string()))?;
    Ok(Some(dest.to_path_buf()))
}

pub fn atempo(speed: f64) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut s = speed;
    while s > 2.0 {
        parts.push("atempo=2.0".to_owned());
        s /= 2.0;
    }
    while s < 0.5 {
        parts.push("atempo=0.5".to_owned());
        s /= 0.5;
    }
    if (s - 1.0).abs() > 1e-6 {
        parts.push(format!("atempo={s:.6}"));
    }
    parts.join(",")
}

pub fn cover_filter(w: i64, h: i64, c: &Klip) -> String {
    let (sw, sh) = if c.zoom != 1.0 {
        (
            even(w as f64 * c.zoom),
            even(h as f64 * c.zoom),
        )
    } else {
        (w, h)
    };
    format!(
        "scale={sw}:{sh}:force_original_aspect_ratio=increase,crop={w}:{h}:(iw-{w})*{}:(ih-{h})*{}",
        f_liczba(c.fx),
        f_liczba(c.fy)
    )
}

pub fn blur_filter(w: i64, h: i64, i: usize) -> String {
    let r = py_round_int(w.min(h) as f64 * 0.022).max(2);
    format!(
        "split[bg{i}][fg{i}];[bg{i}]scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},boxblur={r}:2,eq=brightness=-0.08[bb{i}];[fg{i}]scale={w}:{h}:force_original_aspect_ratio=decrease[ff{i}];[bb{i}][ff{i}]overlay=(W-w)/2:(H-h)/2"
    )
}

pub fn rozmycie_przejscia(i: usize, l: f64, f: i64, smax: f64, glowa: f64, ogon: f64) -> String {
    let mut cmds: Vec<(f64, f64)> = Vec::new();
    let mut okna: Vec<String> = Vec::new();
    let ff = f as f64;
    if glowa != 0.0 {
        let n = py_round_int(glowa * ff).max(1);
        for k in 0..=n {
            cmds.push((k as f64 / ff, smax * (1.0 - k as f64 / n as f64)));
        }
        okna.push(format!("between(t,0,{})", f_liczba(glowa)));
    }
    if ogon != 0.0 {
        let n = py_round_int(ogon * ff).max(1);
        let t0 = l - ogon;
        for k in 0..=n {
            cmds.push((t0 + k as f64 / ff, smax * k as f64 / n as f64));
        }
        okna.push(format!("between(t,{},{})", f_liczba(t0), f_liczba(l + 1.0)));
    }
    let lista = cmds
        .iter()
        .map(|(t, s)| format!("{t:.4} gblur@pb{i} sigma {s:.2}"))
        .collect::<Vec<_>>()
        .join(";");
    format!(
        ",sendcmd=c='{lista}',gblur@pb{i}=sigma=0:enable='{}'",
        okna.join("+")
    )
}

fn k3(x: Option<&Value>, d: f64) -> String {
    let val = match x {
        Some(Value::Null) | None => d,
        Some(v) => super::util::float_py(v).unwrap_or(d),
    };
    format!("{val:.3}")
}

pub fn maska_dir(video: &Path) -> PathBuf {
    with_name_py(video, &format!("{}.maska", super::util::stem_py(video)))
}

pub fn maska_klucz(raw: &Value) -> String {
    let pusta = Map::new();
    let raw = raw.as_object().unwrap_or(&pusta);
    let mut parts: Vec<String> = Vec::new();
    if let Some(clips) = raw.get("clips").and_then(Value::as_array) {
        for c in clips {
            let pusty = Map::new();
            let c = c.as_object().unwrap_or(&pusty);
            let fit = match c.get("fit") {
                Some(Value::String(s)) if s == "cover" || s == "blur" => s.as_str(),
                _ => "contain",
            };
            let kadr = if fit == "cover" {
                format!(
                    ",{},{},{}",
                    k3(c.get("fx"), 0.5),
                    k3(c.get("fy"), 0.5),
                    k3(c.get("zoom"), 1.0)
                )
            } else {
                String::new()
            };
            parts.push(format!(
                "{}|{}|{}|{}|{fit}{kadr}",
                str_py(c.get("src")),
                k3(c.get("in"), 0.0),
                k3(c.get("out"), 0.0),
                k3(c.get("speed"), 1.0)
            ));
        }
    }
    let cv = raw.get("canvas").and_then(Value::as_object);
    let int_or = |v: Option<&Value>| -> i64 {
        match v {
            Some(x) if prawdziwa(x) => int_py(x).unwrap_or(0) as i64,
            _ => 0,
        }
    };
    let w = int_or(cv.and_then(|m| m.get("w")));
    let h = int_or(cv.and_then(|m| m.get("h")));
    let fps = k3(cv.and_then(|m| m.get("fps")), 30.0);
    format!("{}#{w}x{h}@{fps}", parts.join(";"))
}

pub fn maska_indeks(video: &Path, raw: &Value) -> Option<Map<String, Value>> {
    let tekst = fs::read_to_string(maska_dir(video).join("indeks.json")).ok()?;
    let idx: Value = serde_json::from_str(&tekst).ok()?;
    let idx = idx.as_object()?.clone();
    let klucz = idx.get("klucz").cloned().unwrap_or(Value::Null);
    if klucz != Value::String(maska_klucz(raw)) {
        return None;
    }
    let cv = raw.get("canvas").and_then(Value::as_object);
    if k3(idx.get("fps"), 0.0) != k3(cv.and_then(|m| m.get("fps")), 30.0) {
        return None;
    }
    Some(idx)
}

pub fn maska_concat(
    video: &Path,
    raw: &Value,
    p: &Projekt,
    tmpdir: &Path,
) -> Result<Option<PathBuf>, BladEdycji> {
    let tyl: Vec<&Blok> = p
        .typo
        .bloki
        .iter()
        .filter(|b| typo_warstwy(b).contains(&"tyl"))
        .collect();
    if tyl.is_empty() {
        return Ok(None);
    }
    let Some(idx) = maska_indeks(video, raw) else {
        return Ok(None);
    };
    let f = p.canvas.fps as f64;
    let d = maska_dir(video);
    let jest: HashSet<i64> = idx
        .get("klatki")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let n = py_round_int(p.duration * f).max(1);
    let mut w = vec![false; n as usize];
    for b in tyl {
        let start = ((b.start * f) as i64).max(0);
        let end = (py_round_int(b.end * f) + 1).min(n);
        for k in start..end {
            if k < 0 || k >= n {
                continue;
            }
            w[k as usize] = jest.contains(&k) && d.join(format!("k{k:06}.png")).is_file();
        }
    }
    if !w.iter().any(|x| *x) {
        return Ok(None);
    }
    let mut segs: Vec<(f64, Option<PathBuf>)> = Vec::new();
    for (k, on) in w.iter().enumerate() {
        let png = if *on {
            Some(d.join(format!("k{k:06}.png")))
        } else {
            None
        };
        if let Some(last) = segs.last_mut()
            && png.is_none()
            && last.1.is_none()
        {
            last.0 += 1.0 / f;
        } else {
            segs.push((1.0 / f, png));
        }
    }
    let int_or = |v: Option<&Value>, dom: i64| -> i64 {
        match v {
            Some(x) if prawdziwa(x) => int_py(x).unwrap_or(dom) as i64,
            _ => dom,
        }
    };
    let bw = int_or(idx.get("w"), 32);
    let bh = int_or(idx.get("h"), 32);
    let blank = blank_png(&tmpdir.join("maska-pusta.png"), bw, bh)?;
    typo_concat(&segs, &blank, &tmpdir.join("maska.ffconcat"))
}

pub fn xfade_graph(tr: &[Option<Przejscie>], dlug: &[f64], f: i64) -> Vec<String> {
    let mut grupy: Vec<Vec<usize>> = Vec::new();
    if dlug.is_empty() {
        return Vec::new();
    }
    grupy.push(vec![0]);
    for i in 1..dlug.len() {
        if tr.get(i - 1).is_some_and(|x| x.is_some()) {
            grupy.push(vec![i]);
        } else if let Some(last) = grupy.last_mut() {
            last.push(i);
        }
    }
    let mut graph: Vec<String> = Vec::new();
    let mut cur: Option<(String, String)> = None;
    let mut cur_len = 0.0f64;
    for (g, idx) in grupy.iter().enumerate() {
        let (lv, la) = if idx.len() == 1 {
            (format!("v{}", idx[0]), format!("a{}", idx[0]))
        } else {
            let wejscia: String = idx
                .iter()
                .map(|i| format!("[v{i}][a{i}]"))
                .collect::<Vec<_>>()
                .join("");
            graph.push(format!(
                "{wejscia}concat=n={}:v=1:a=1[gq{g}][ga{g}]",
                idx.len()
            ));
            graph.push(format!("[gq{g}]fps={f}[gv{g}]"));
            (format!("gv{g}"), format!("ga{g}"))
        };
        let glen: f64 = idx.iter().map(|i| dlug[*i]).sum();
        let Some((cur_v, cur_a)) = cur.clone() else {
            cur = Some((lv, la));
            cur_len = glen;
            continue;
        };
        let t = tr[idx[0] - 1].as_ref().expect("przejście na granicy grup");
        let (ov, oa) = if g == grupy.len() - 1 {
            ("vc".to_owned(), "ac".to_owned())
        } else {
            (format!("xv{g}"), format!("xa{g}"))
        };
        let typ = if t.typ == "blur" { "fade" } else { t.typ.as_str() };
        graph.push(format!(
            "[{cur_v}][{lv}]xfade=transition={typ}:duration={}:offset={}[{ov}]",
            f_liczba(t.d),
            f_liczba(cur_len - t.d)
        ));
        graph.push(format!(
            "[{cur_a}][{la}]acrossfade=d={}:c1=tri:c2=tri[{oa}]",
            f_liczba(t.d)
        ));
        cur = Some((ov, oa));
        cur_len = cur_len + glen - t.d;
    }
    graph
}

// ------------------------------------------------------------------ kamera typografii

#[derive(Clone, Debug)]
struct OdcinekKamery {
    a: f64,
    b: f64,
    c: f64,
    krzywa: String,
    s0: (f64, f64, f64),
    s1: (f64, f64, f64),
}

fn kamera_z(b: &Blok) -> f64 {
    b.z.unwrap_or(if b.warstwa == "tyl" {
        KAMERA_Z_TYL
    } else {
        KAMERA_Z_PRZOD
    })
}

#[derive(Clone, Debug)]
struct StanKamery {
    wcisnieta: bool,
    od: f64,
    spokoj: i64,
}

fn kamera_auto(b: &Blok, styl: &str, stan: &mut StanKamery) -> Option<KameraRuch> {
    if b.end - b.start < KAMERA_MIN_BLOK {
        return None;
    }
    let sila = if styl == "dynamiczna" {
        KAMERA_SILA_DYNAMICZNA
    } else {
        KAMERA_SILA_SPOKOJNA
    };
    let hit = b.slowa.iter().position(|w| w.waga == 3);
    if b.warstwa == "tyl" {
        return Some(KameraRuch {
            ruch: "najazd".to_owned(),
            sila: Some(sila),
            krzywa: "plynnie".to_owned(),
            kierunek: None,
            slowo: None,
        });
    }
    if stan.wcisnieta {
        if styl == "dynamiczna" || b.start - stan.od >= KAMERA_TRZYMAJ {
            return Some(KameraRuch {
                ruch: "odjazd".to_owned(),
                sila: Some(sila),
                krzywa: "plynnie".to_owned(),
                kierunek: None,
                slowo: None,
            });
        }
        return None;
    }
    if let Some(hit) = hit {
        return Some(if styl == "dynamiczna" {
            KameraRuch {
                ruch: "najazd".to_owned(),
                sila: Some(sila),
                krzywa: "uderzenie".to_owned(),
                kierunek: None,
                slowo: Some(hit),
            }
        } else {
            KameraRuch {
                ruch: "najazd".to_owned(),
                sila: Some(sila),
                krzywa: "plynnie".to_owned(),
                kierunek: None,
                slowo: None,
            }
        });
    }
    stan.spokoj += 1;
    if styl == "dynamiczna" || stan.spokoj % 3 == 0 {
        Some(KameraRuch {
            ruch: "przesuniecie".to_owned(),
            sila: Some(sila),
            krzywa: "plynnie".to_owned(),
            kierunek: Some(if b.x >= 0.5 { "prawo" } else { "lewo" }.to_owned()),
            slowo: None,
        })
    } else {
        None
    }
}

fn kamera_ruchy(typo: &Typo) -> Vec<(&Blok, KameraRuch)> {
    let styl = typo.kamera.as_ref().map(|k| k.styl.as_str());
    let mut indeksy: Vec<usize> = (0..typo.bloki.len()).collect();
    indeksy.sort_by(|a, b| {
        typo.bloki[*a]
            .start
            .partial_cmp(&typo.bloki[*b].start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut out: Vec<(&Blok, KameraRuch)> = Vec::new();
    let mut stan = StanKamery {
        wcisnieta: false,
        od: 0.0,
        spokoj: 0,
    };
    for i in indeksy {
        let b = &typo.bloki[i];
        let mut r = b.kamera.clone();
        if r.is_none()
            && let Some(styl) = styl
            && (styl == "spokojna" || styl == "dynamiczna")
        {
            r = kamera_auto(b, styl, &mut stan);
        }
        let Some(r) = r else {
            continue;
        };
        if r.ruch == "brak" {
            continue;
        }
        if r.ruch == "najazd" && !stan.wcisnieta {
            stan.od = b.start;
        }
        let stary = stan.wcisnieta;
        stan.wcisnieta = r.ruch == "najazd" || (stary && r.ruch == "przesuniecie");
        out.push((b, r));
    }
    out
}

fn kamera_krzywa(krzywa: &str, p: f64) -> f64 {
    let p = p.clamp(0.0, 1.0);
    if krzywa == "uderzenie" {
        1.0 - (1.0 - p).powi(3)
    } else {
        p * p * (3.0 - 2.0 * p)
    }
}

fn kamera_stan(odc: &[OdcinekKamery], t: f64) -> (f64, f64, f64) {
    let mut stan = (0.0f64, 0.0f64, 0.0f64);
    for o in odc {
        if t < o.a {
            break;
        }
        let p = if o.b <= o.a {
            1.0
        } else {
            (t.min(o.c) - o.a) / (o.b - o.a)
        };
        let e = kamera_krzywa(&o.krzywa, p);
        stan = (
            stan.0 + (o.s1.0 - o.s0.0) * e,
            stan.1 + (o.s1.1 - o.s0.1) * e,
            stan.2 + (o.s1.2 - o.s0.2) * e,
        );
    }
    stan
}

fn kamera_odcinki(typo: &Typo) -> Vec<OdcinekKamery> {
    let mut odc: Vec<OdcinekKamery> = Vec::new();
    for (b, r) in kamera_ruchy(typo) {
        let mut a = b.start;
        if let Some(slowo) = r.slowo
            && slowo < b.slowa.len()
        {
            a += (b.slowa[slowo].t - TYPO_LEAD).max(0.0);
        }
        if let Some(last) = odc.last() {
            a = a.max(last.a);
        }
        let mut koniec = if r.krzywa == "uderzenie" {
            (a + KAMERA_UDERZENIE).min(b.end)
        } else {
            b.end
        };
        koniec = koniec.max(a + 0.1);
        if let Some(last) = odc.last_mut() {
            last.c = last.b.min(a);
        }
        let (mut z0, mut x0, mut y0) = kamera_stan(&odc, a);
        let sila = r.sila.unwrap_or(0.5);
        let dz = 0.04 + 0.12 * sila;
        let dp = 0.015 + 0.05 * sila;
        let (z1, mut x1, mut y1) = if r.ruch == "najazd" {
            (
                KAMERA_ZMAX
                    .min(z0 + dz)
                    .min(z0.max(kamera_z(b) * (1.0 - 1.0 / KAMERA_SKALA))),
                x0 + (b.x - 0.5) * dz * 0.5,
                y0 + (b.y - 0.5) * dz * 0.5,
            )
        } else if r.ruch == "odjazd" {
            if z0 < dz / 2.0 {
                z0 = KAMERA_ZMAX.min(z0 + dz);
            }
            (0.0, 0.0, 0.0)
        } else {
            let k = r.kierunek.as_deref().unwrap_or("prawo");
            let x1 = if k == "prawo" {
                dp
            } else if k == "lewo" {
                -dp
            } else {
                x0
            };
            let y1 = if k == "dol" {
                dp
            } else if k == "gora" {
                -dp
            } else {
                y0
            };
            let z1 = z0
                .max(2.0 * x1.abs() + 0.01)
                .max(2.0 * y1.abs() + 0.01)
                .min(KAMERA_ZMAX);
            (z1, x1, y1)
        };
        x1 = x1.clamp(-z1 / 2.0, z1 / 2.0);
        y1 = y1.clamp(-z1 / 2.0, z1 / 2.0);
        x0 = x0.clamp(-z0 / 2.0, z0 / 2.0);
        y0 = y0.clamp(-z0 / 2.0, z0 / 2.0);
        odc.push(OdcinekKamery {
            a: py_round(a, 4),
            b: py_round(koniec, 4),
            c: py_round(koniec, 4),
            krzywa: r.krzywa.clone(),
            s0: (py_round(z0, 5), py_round(x0, 5), py_round(y0, 5)),
            s1: (py_round(z1, 5), py_round(x1, 5), py_round(y1, 5)),
        });
    }
    odc
}

fn lin_kamery(wsp: (f64, f64, f64), s: (f64, f64, f64)) -> f64 {
    wsp.0 * s.0 + wsp.1 * s.1 + wsp.2 * s.2
}

fn kamera_suma(odc: &[OdcinekKamery], wsp: (f64, f64, f64), f: f64) -> String {
    let mut czesci: Vec<String> = Vec::new();
    let mut przed = 0.0f64;
    for o in odc {
        let aa = o.a * f - 0.5;
        let skok = lin_kamery(wsp, o.s0) - przed;
        if skok.abs() > 1e-6 {
            czesci.push(format!("{skok:.6}*gte(in,{aa:.3})"));
        }
        let d = lin_kamery(wsp, o.s1) - lin_kamery(wsp, o.s0);
        if o.b > o.a && d.abs() > 1e-6 {
            let p = format!(
                "clip((min(in,{:.3})-{aa:.3})/{:.3},0,1)",
                o.c * f - 0.5,
                (o.b - o.a) * f
            );
            let e = if o.krzywa == "uderzenie" {
                format!("(st(0,1-{p});1-ld(0)*ld(0)*ld(0))")
            } else {
                format!("(st(0,{p});ld(0)*ld(0)*(3-2*ld(0)))")
            };
            czesci.push(format!("{d:.6}*{e}"));
        }
        let p = if o.b <= o.a {
            1.0
        } else {
            (o.c - o.a) / (o.b - o.a)
        };
        przed = lin_kamery(wsp, o.s0) + d * kamera_krzywa(&o.krzywa, p);
    }
    if czesci.is_empty() {
        "0".to_owned()
    } else {
        czesci.join("+")
    }
}

fn kamera_filter(typo: &Typo, f: f64) -> String {
    let odc = kamera_odcinki(typo);
    if odc.is_empty() {
        return String::new();
    }
    let mut okna: Vec<(f64, f64)> = Vec::new();
    let mut od: Option<f64> = None;
    for (i, o) in odc.iter().enumerate() {
        let start = od.unwrap_or(o.a);
        let nast = odc.get(i + 1).map(|x| x.a);
        let st = kamera_stan(&odc, o.c);
        let stoi = st.0.abs().max(st.1.abs()).max(st.2.abs()) < 1e-5;
        if stoi && nast.is_none_or(|n| n > o.c) {
            okna.push((start, o.c));
            od = None;
        } else {
            od = Some(start);
        }
    }
    if let Some(a) = od {
        okna.push((a, MAX_DURATION));
    }
    let xl = kamera_suma(&odc, (0.5, 1.0, 0.0), f);
    let xp = kamera_suma(&odc, (-0.5, 1.0, 0.0), f);
    let yg = kamera_suma(&odc, (0.5, 0.0, 1.0), f);
    let yd = kamera_suma(&odc, (-0.5, 0.0, 1.0), f);
    let enable = okna
        .iter()
        .map(|(a, b)| {
            format!(
                "between(t,{},{})",
                f_liczba((*a - 1.0 / f).max(0.0)),
                f_liczba(*b + 1.0 / f)
            )
        })
        .collect::<Vec<_>>()
        .join("+");
    format!(
        "perspective=x0='W*({xl})':y0='H*({yg})':x1='W*(1+{xp})':y1='H*({yg})':x2='W*({xl})':y2='H*(1+{yd})':x3='W*(1+{xp})':y3='H*(1+{yd})':interpolation=linear:eval=frame:enable='{enable}'"
    )
}

// ------------------------------------------------------------------ koder H.264

#[derive(Clone, Debug)]
pub struct Koder {
    pub rodzaj: &'static str,
    pub wejscie: Vec<String>,
    pub wyjscie: Vec<String>,
    pub koniec: &'static str,
}

impl Koder {
    pub fn obraz(&self, lancuch: &str) -> String {
        let mut czesci: Vec<&str> = Vec::new();
        if !lancuch.is_empty() {
            czesci.push(lancuch);
        }
        if !self.koniec.is_empty() {
            czesci.push(self.koniec);
        }
        czesci.join(",")
    }
}

pub fn karty_vaapi() -> Vec<String> {
    let Ok(entries) = fs::read_dir("/dev/dri") else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for e in entries.flatten() {
        let nazwa = e.file_name();
        if nazwa.to_string_lossy().starts_with("renderD") {
            out.push(tekst_sciezki(&e.path()));
        }
    }
    out.sort();
    out
}

fn vaapi_qp(crf: i64, preset: &str) -> i64 {
    crf + match preset {
        "medium" => 2,
        "veryfast" => 4,
        "ultrafast" => 0,
        _ => 0,
    }
}

fn przeplywnosc(w: i64, h: i64) -> (f64, f64) {
    let k = ((w * h).max(1) as f64 / (1920.0 * 1080.0)).powf(0.75);
    (
        py_round((10.0 * k).clamp(2.0, 40.0), 1),
        py_round((12.0 * k).clamp(2.0, 40.0), 1),
    )
}

fn vaapi_wyjscie(
    crf: i64,
    preset: &str,
    limity: bool,
    wymiar: Option<(i64, i64)>,
) -> Vec<String> {
    let mut out: Vec<String> = vec!["-c:v".to_owned(), "h264_vaapi".to_owned()];
    if let Some((w, h)) = wymiar
        && preset != "ultrafast"
    {
        let (cel, szczyt) = przeplywnosc(w, h);
        out.extend([
            "-rc_mode".to_owned(),
            "VBR".to_owned(),
            "-b:v".to_owned(),
            format!("{}M", py_g(cel)),
            "-maxrate".to_owned(),
            format!("{}M", py_g(szczyt)),
            "-bufsize".to_owned(),
            format!("{}M", py_g(2.0 * szczyt)),
        ]);
    } else {
        out.extend([
            "-rc_mode".to_owned(),
            "CQP".to_owned(),
            "-qp".to_owned(),
            vaapi_qp(crf, preset).to_string(),
        ]);
    }
    if limity {
        out.extend(["-filter_threads".to_owned(), "2".to_owned()]);
    }
    out
}

pub fn karta_vaapi() -> Option<String> {
    let mut cache = KARTA_VAAPI.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = cache.as_ref() {
        return v.clone();
    }
    let wynik = (|| {
        let ffmpeg = tools().ffmpeg?;
        for karta in karty_vaapi() {
            let mut args: Vec<String> = vec![
                ffmpeg.clone(),
                "-nostdin".to_owned(),
                "-hide_banner".to_owned(),
                "-loglevel".to_owned(),
                "error".to_owned(),
                "-vaapi_device".to_owned(),
                karta.clone(),
                "-f".to_owned(),
                "lavfi".to_owned(),
                "-i".to_owned(),
                "color=c=black:s=64x64:r=30:d=0.1".to_owned(),
                "-vf".to_owned(),
                VAAPI_KONIEC.to_owned(),
            ];
            args.extend(vaapi_wyjscie(18, "medium", true, Some((1080, 1920))));
            args.extend(["-f".to_owned(), "null".to_owned(), "-".to_owned()]);
            if let Ok((0, _, _)) = proces::uruchom_capture(&args, Some(30.0)) {
                return Some(karta);
            }
        }
        None
    })();
    *cache = Some(wynik.clone());
    wynik
}

pub fn koder_wideo(
    crf: i64,
    preset: &str,
    limity: bool,
    wymiar: Option<(i64, i64)>,
) -> Result<Koder, BladEdycji> {
    let surowy = std::env::var(KODER_ENV).unwrap_or_default();
    let tryb = if surowy.is_empty() {
        "auto".to_owned()
    } else {
        surowy.trim().to_lowercase()
    };
    if !matches!(tryb.as_str(), "auto" | "vaapi" | "cpu") {
        return Err(BladEdycji::Wyjscie(format!(
            "{KODER_ENV}={}: dozwolone auto | vaapi | cpu",
            super::util::repr_str_py(&tryb)
        )));
    }
    let karta = match tryb.as_str() {
        "auto" => karta_vaapi(),
        "vaapi" => Some(
            karty_vaapi()
                .into_iter()
                .next()
                .unwrap_or_else(|| KARTA_DOMYSLNA.to_owned()),
        ),
        _ => None,
    };
    if let Some(karta) = karta {
        return Ok(Koder {
            rodzaj: "vaapi",
            wejscie: vec!["-vaapi_device".to_owned(), karta],
            wyjscie: vaapi_wyjscie(crf, preset, limity, wymiar),
            koniec: VAAPI_KONIEC,
        });
    }
    let szczyt = if wymiar.is_some() && preset != "ultrafast" {
        let (w, h) = wymiar.unwrap();
        przeplywnosc(w, h).1
    } else {
        0.0
    };
    let mut wyjscie: Vec<String> = vec![
        "-c:v".to_owned(),
        "libx264".to_owned(),
        "-preset".to_owned(),
        preset.to_owned(),
        "-crf".to_owned(),
        crf.to_string(),
        "-pix_fmt".to_owned(),
        "yuv420p".to_owned(),
    ];
    if szczyt != 0.0 {
        wyjscie.extend([
            "-maxrate".to_owned(),
            format!("{}M", py_g(szczyt)),
            "-bufsize".to_owned(),
            format!("{}M", py_g(2.0 * szczyt)),
        ]);
    }
    if limity {
        let watki = std::env::var("JARVO_WIDEO_WATKI").unwrap_or_else(|_| "2".to_owned());
        wyjscie.extend([
            "-threads".to_owned(),
            watki,
            "-filter_threads".to_owned(),
            "2".to_owned(),
            "-x264-params".to_owned(),
            "rc-lookahead=10".to_owned(),
        ]);
    }
    Ok(Koder {
        rodzaj: "cpu",
        wejscie: Vec::new(),
        wyjscie,
        koniec: "",
    })
}

pub fn build_command(
    p: &Projekt,
    has_audio: &HashMap<String, bool>,
    text_pngs: &[PathBuf],
    out: &Path,
    ffmpeg: &str,
    karaoke: Option<&Path>,
    typo: Option<&TypoWarstwy>,
    maska: Option<&Path>,
    sdr: &HashMap<String, String>,
    szum: &HashMap<String, f64>,
) -> Result<Vec<String>, BladEdycji> {
    let w = p.canvas.w;
    let h = p.canvas.h;
    let f = p.canvas.fps;
    let kod = koder_wideo(20, "veryfast", false, Some((w, h)))?;
    let mut args: Vec<String> = vec![
        ffmpeg.to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-y".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-progress".to_owned(),
        "pipe:1".to_owned(),
        "-nostats".to_owned(),
    ];
    args.extend(kod.wejscie.iter().cloned());
    let mut graph: Vec<String> = Vec::new();
    let mut n: i64 = 0;
    let mut seg_labels: Vec<String> = Vec::new();
    let tr = &p.przejscia;
    let jest_tr = tr.iter().any(|x| x.is_some());
    let smax = py_round_int(w.min(h) as f64 / ROZMYCIE_PRZEJSCIA).max(2) as f64;
    let mut dlug: Vec<f64> = Vec::new();
    let mut mowa_klipow = false;
    for (i, c) in p.clips.iter().enumerate() {
        let sp = c.speed;
        let pre = if i > 0 {
            tr.get(i - 1)
                .and_then(|x| x.as_ref())
                .map(|t| t.d / 2.0)
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let post = tr
            .get(i)
            .and_then(|x| x.as_ref())
            .map(|t| t.d / 2.0)
            .unwrap_or(0.0);
        let l = (c.out - c.in_) / sp + pre + post;
        dlug.push(l);
        let src_str = tekst_sciezki(&c.src);
        let mut brak = 0.0f64;
        if c.kind == "image" {
            args.extend([
                "-loop".to_owned(),
                "1".to_owned(),
                "-framerate".to_owned(),
                f.to_string(),
                "-t".to_owned(),
                f_liczba(l),
                "-i".to_owned(),
                src_str.clone(),
            ]);
        } else {
            let mut od = c.in_ - pre * sp;
            brak = (-od / sp).max(0.0);
            od = od.max(0.0);
            args.extend([
                "-ss".to_owned(),
                f_liczba(od),
                "-t".to_owned(),
                f_liczba(c.out + post * sp - od),
                "-i".to_owned(),
                src_str.clone(),
            ]);
        }
        let vi = n;
        n += 1;
        let fit = if c.fit == "cover" {
            cover_filter(w, h, c)
        } else if c.fit == "blur" {
            blur_filter(w, h, i)
        } else {
            format!(
                "scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black"
            )
        };
        let glowa = if i > 0 {
            tr.get(i - 1)
                .and_then(|x| x.as_ref())
                .filter(|t| t.typ == "blur")
                .map(|t| t.d)
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let ogon = tr
            .get(i)
            .and_then(|x| x.as_ref())
            .filter(|t| t.typ == "blur")
            .map(|t| t.d)
            .unwrap_or(0.0);
        let sdr_val = if c.kind == "video" {
            sdr.get(&src_str).map(String::as_str).unwrap_or("")
        } else {
            ""
        };
        let kol = kolor_lancuch(c.color.as_ref(), sdr_val, w.min(h), &format!("k{i}"))
            .map_err(BladEdycji::Wartosc)?;
        let mut v_chain = format!(
            "[{vi}:v]setpts=(PTS-STARTPTS)/{},fps={f},{fit}",
            f_liczba(sp)
        );
        if !kol.is_empty() {
            v_chain.push(',');
            v_chain.push_str(&kol);
        }
        v_chain.push_str(",setsar=1,format=yuv420p,");
        if brak > 1e-4 {
            v_chain.push_str(&format!(
                "tpad=start_mode=clone:start_duration={},",
                f_liczba(brak)
            ));
        }
        v_chain.push_str(&format!(
            "tpad=stop_mode=clone:stop_duration={},trim=duration={},setpts=PTS-STARTPTS",
            f_liczba(post + 1.0),
            f_liczba(l)
        ));
        if glowa != 0.0 || ogon != 0.0 {
            v_chain.push_str(&rozmycie_przejscia(i, l, f, smax, glowa, ogon));
        }
        if jest_tr {
            v_chain.push_str(&format!(",fps={f}"));
        }
        v_chain.push_str(&format!("[v{i}]"));
        graph.push(v_chain);
        let ma_audio = c.kind == "video"
            && !c.muted
            && has_audio.get(&src_str).copied().unwrap_or(false)
            && c.volume > 0.0;
        if ma_audio {
            let mut ai = vi;
            let mut glos = String::new();
            mowa_klipow = true;
            if let Some(voice) = c.voice.as_deref() {
                let od0 = (c.in_ - pre * sp).max(0.0);
                let (wej, g) = glos_wejscie(
                    od0,
                    c.out + post * sp - od0,
                    Some(voice),
                    szum.get(&src_str).copied(),
                );
                args.extend(wej);
                args.push("-i".to_owned());
                args.push(src_str.clone());
                ai = n;
                n += 1;
                glos = g;
            }
            let mut chain_parts: Vec<String> = vec!["asetpts=PTS-STARTPTS".to_owned()];
            if !glos.is_empty() {
                chain_parts.push(glos.clone());
            }
            let at = atempo(sp);
            if !at.is_empty() {
                chain_parts.push(at);
            }
            if c.volume != 1.0 {
                chain_parts.push(format!("volume={}", f_liczba(c.volume)));
            }
            let chain = chain_parts.join(",");
            let mut a_chain = format!(
                "[{ai}:a]{chain},aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,"
            );
            if brak > 1e-4 {
                a_chain.push_str(&format!(
                    "adelay={}:all=1,",
                    py_round_int(brak * 1000.0)
                ));
            }
            a_chain.push_str(&format!(
                "apad,atrim=duration={},asetpts=PTS-STARTPTS",
                f_liczba(l)
            ));
            let prev = if i > 0 { Some(&p.clips[i - 1]) } else { None };
            let next = p.clips.get(i + 1);
            let fi = if c.fade_in != 0.0 {
                c.fade_in
            } else if pre != 0.0 || ciagly(prev, Some(c)) {
                0.0
            } else {
                ciche_ciecie(l - pre - post)
            };
            let fo = if c.fade_out != 0.0 {
                c.fade_out
            } else if post != 0.0 || ciagly(Some(c), next) {
                0.0
            } else {
                ciche_ciecie(l - pre - post)
            };
            let zan = afade(fi, fo, pre, l - pre - post);
            if !zan.is_empty() {
                a_chain.push(',');
                a_chain.push_str(&zan);
            }
            a_chain.push_str(&format!("[a{i}]"));
            graph.push(a_chain);
        } else {
            graph.push(format!(
                "anullsrc=r=48000:cl=stereo,atrim=duration={},aformat=sample_fmts=fltp[a{i}]",
                f_liczba(l)
            ));
        }
        seg_labels.push(format!("[v{i}][a{i}]"));
    }
    if !jest_tr {
        graph.push(format!(
            "{}concat=n={}:v=1:a=1[vc][ac]",
            seg_labels.join(""),
            p.clips.len()
        ));
    } else {
        graph.extend(xfade_graph(tr, &dlug, f));
    }
    let mut vlast = "vc".to_owned();
    let mut osoba: Option<&str> = None;
    let kam = kamera_filter(&p.typo, f as f64);
    if !kam.is_empty() {
        graph.push(format!("[vc]{kam}[vkam]"));
        vlast = "vkam".to_owned();
    }
    if maska.is_some() && typo.and_then(|t| t.tyl.as_ref()).is_some() {
        graph.push(format!("[{vlast}]split[vcm][vco]"));
        vlast = "vcm".to_owned();
        osoba = Some("vco");
    }
    for warstwa in ["tyl", "przod"] {
        let lista = typo.and_then(|t| {
            if warstwa == "tyl" {
                t.tyl.as_ref()
            } else {
                t.przod.as_ref()
            }
        });
        let Some(lista) = lista else {
            continue;
        };
        args.extend([
            "-reinit_filter".to_owned(),
            "0".to_owned(),
            "-f".to_owned(),
            "concat".to_owned(),
            "-safe".to_owned(),
            "0".to_owned(),
            "-i".to_owned(),
            tekst_sciezki(lista),
        ]);
        let yi = n;
        n += 1;
        graph.push(format!("[{yi}:v]format=yuva420p,fps={f}[ty{warstwa}]"));
        graph.push(format!(
            "[{vlast}][ty{warstwa}]overlay=0:0:format=yuv420:eof_action=pass[vy{warstwa}]"
        ));
        vlast = format!("vy{warstwa}");
        if warstwa == "tyl"
            && let Some(os) = osoba
            && let Some(mp) = maska
        {
            args.extend([
                "-reinit_filter".to_owned(),
                "0".to_owned(),
                "-f".to_owned(),
                "concat".to_owned(),
                "-safe".to_owned(),
                "0".to_owned(),
                "-i".to_owned(),
                tekst_sciezki(mp),
            ]);
            let mi = n;
            n += 1;
            let kam_czesc = if !kam.is_empty() {
                format!(",{kam}")
            } else {
                String::new()
            };
            graph.push(format!(
                "[{mi}:v]scale={w}:{h}:flags=bicubic,format=rgba,alphaextract,fps={f}{kam_czesc}[mka]"
            ));
            graph.push(format!(
                "[{os}]format=rgba[osb];[osb][mka]alphamerge[osa]"
            ));
            graph.push(format!(
                "[{vlast}][osa]overlay=0:0:format=yuv420:eof_action=pass[vos]"
            ));
            vlast = "vos".to_owned();
        }
    }
    for (k, (t, png)) in p.texts.iter().zip(text_pngs.iter()).enumerate() {
        if t.kara.is_some() && karaoke.is_some() {
            continue;
        }
        args.push("-i".to_owned());
        args.push(tekst_sciezki(png));
        let ti = n;
        n += 1;
        graph.push(format!(
            "[{vlast}][{ti}:v]overlay=0:0:format=auto:enable='between(t,{},{})'[vt{k}]",
            f_liczba(t.start),
            f_liczba(t.end)
        ));
        vlast = format!("vt{k}");
    }
    if let Some(kar) = karaoke {
        args.extend([
            "-reinit_filter".to_owned(),
            "0".to_owned(),
            "-f".to_owned(),
            "concat".to_owned(),
            "-safe".to_owned(),
            "0".to_owned(),
            "-i".to_owned(),
            tekst_sciezki(kar),
        ]);
        let ki = n;
        n += 1;
        graph.push(format!("[{ki}:v]format=yuva420p,fps={f}[kl]"));
        graph.push(format!(
            "[{vlast}][kl]overlay=0:0:format=yuv420:eof_action=pass[vk]"
        ));
        vlast = "vk".to_owned();
    }
    let mut alast = "ac".to_owned();
    if !p.audio.is_empty() {
        let mut mix: Vec<String> = vec!["[ac]".to_owned()];
        for (k, m) in p.audio.iter().enumerate() {
            let src_str = tekst_sciezki(&m.src);
            let mut glos = String::new();
            if let Some(voice) = m.voice.as_deref() {
                let (wej, g) = glos_wejscie(
                    m.in_,
                    m.out - m.in_,
                    Some(voice),
                    szum.get(&src_str).copied(),
                );
                glos = format!("{g},atrim=duration={}", f_liczba(m.out - m.in_));
                args.extend(wej);
                args.push("-i".to_owned());
                args.push(src_str.clone());
            } else {
                args.extend([
                    "-ss".to_owned(),
                    f_liczba(m.in_),
                    "-t".to_owned(),
                    f_liczba(m.out - m.in_),
                    "-i".to_owned(),
                    src_str.clone(),
                ]);
            }
            let mi = n;
            n += 1;
            let ms = py_round_int(m.start * 1000.0);
            let mik = ciche_ciecie(m.out - m.in_);
            let dalej = p.audio.iter().any(|x| ciagle_audio(m, x));
            let dalszy = p.audio.iter().any(|x| ciagle_audio(x, m));
            let fi = if m.fade_in != 0.0 {
                m.fade_in
            } else if m.in_ > 0.001 && !dalszy {
                mik
            } else {
                0.0
            };
            let fo = if m.fade_out != 0.0 {
                m.fade_out
            } else if dalej {
                0.0
            } else {
                mik
            };
            let zan = afade(fi, fo, 0.0, m.out - m.in_);
            let mut a = format!("[{mi}:a]asetpts=PTS-STARTPTS,");
            if !glos.is_empty() {
                a.push_str(&glos);
                a.push(',');
            }
            a.push_str(&format!(
                "volume={},aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,",
                f_liczba(m.volume)
            ));
            if !zan.is_empty() {
                a.push_str(&zan);
                a.push(',');
            }
            a.push_str(&format!("adelay={ms}|{ms}[m{k}]"));
            graph.push(a);
            mix.push(format!("[m{k}]"));
        }
        if let Some((role, mowa)) = sciszanie_graf(p, mowa_klipow) {
            let db = p.sciszanie.unwrap_or(14.0);
            mix = sciszanie_miks(&mut graph, &role, &mowa, db);
        }
        graph.push(format!(
            "{}amix=inputs={}:duration=first:normalize=0,{LIMITER_EKSPORTU}[amx]",
            mix.join(""),
            mix.len()
        ));
        alast = "amx".to_owned();
    }
    if !kod.koniec.is_empty() {
        graph.push(format!("[{vlast}]{}[vkod]", kod.obraz("")));
        vlast = "vkod".to_owned();
    }
    args.extend([
        "-filter_complex".to_owned(),
        graph.join(";"),
        "-map".to_owned(),
        format!("[{vlast}]"),
        "-map".to_owned(),
        format!("[{alast}]"),
        "-t".to_owned(),
        f_liczba(p.duration),
        "-r".to_owned(),
        f.to_string(),
    ]);
    args.extend(kod.wyjscie.iter().cloned());
    args.extend(
        ["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"]
            .iter()
            .map(|s| (*s).to_owned()),
    );
    args.push(tekst_sciezki(out));
    Ok(args)
}

pub fn export_name(video: &Path) -> Result<PathBuf, BladEdycji> {
    let stem = EDYCJA_RE.replace(&super::util::stem_py(video), "").into_owned();
    for k in 1..1000 {
        let nazwa = if k == 1 {
            format!("{stem}-edycja.mp4")
        } else {
            format!("{stem}-edycja-{k}.mp4")
        };
        let cand = with_name_py(video, &nazwa);
        if !cand.exists() {
            return Ok(cand);
        }
    }
    Err(projekt("Za dużo wersji tego filmu w katalogu."))
}

pub fn parse_progress(chunk: &str) -> Option<f64> {
    let mut val: Option<f64> = None;
    for line in chunk.lines() {
        let (k, v) = line.split_once('=').unwrap_or((line, ""));
        if k == "out_time_us" || k == "out_time_ms" {
            let v = py_strip(v);
            let bez_minus = v.strip_prefix('-').unwrap_or(v);
            if !bez_minus.is_empty() && bez_minus.chars().all(|c| c.is_ascii_digit()) {
                let n: i128 = v.parse().unwrap_or(0);
                val = Some((n as f64 / 1e6).max(0.0));
            }
        }
    }
    val
}

fn sha1_hex(dane: &[u8]) -> String {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let dl = dane.len();
    let mut wiadomo = dane.to_vec();
    wiadomo.push(0x80);
    while wiadomo.len() % 64 != 56 {
        wiadomo.push(0);
    }
    wiadomo.extend_from_slice(&((dl as u64) * 8).to_be_bytes());
    for blok in wiadomo.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                blok[4 * i],
                blok[4 * i + 1],
                blok[4 * i + 2],
                blok[4 * i + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = if i < 20 {
                ((b & c) | ((!b) & d), 0x5A82_7999u32)
            } else if i < 40 {
                (b ^ c ^ d, 0x6ED9_EBA1)
            } else if i < 60 {
                ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC)
            } else {
                (b ^ c ^ d, 0xCA62_C1D6)
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = String::with_capacity(40);
    for v in h {
        out.push_str(&format!("{v:08x}"));
    }
    out
}

pub fn proxy_key(src: &Path, sdr: &str) -> Result<String, BladEdycji> {
    let meta = fs::metadata(src).map_err(|e| wewn(e.to_string()))?;
    let mtime = mtime_f64(&meta) as i64;
    let tekst = format!(
        "{}|{}|{}{}",
        tekst_sciezki(src),
        meta.len(),
        mtime,
        if !sdr.is_empty() { "|sdr" } else { "" }
    );
    Ok(sha1_hex(tekst.as_bytes()).chars().take(20).collect())
}

pub fn proxy_command(src: &Path, out: &Path, ffmpeg: &str, sdr: &str) -> Vec<String> {
    let sdr_czesc = if sdr.is_empty() {
        String::new()
    } else {
        format!("{sdr},")
    };
    vec![
        ffmpeg.to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-y".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-i".to_owned(),
        tekst_sciezki(src),
        "-vf".to_owned(),
        format!("scale=-2:'min(540,ih)':flags=bilinear,{sdr_czesc}format=yuv420p"),
        "-c:v".to_owned(),
        "libvpx-vp9".to_owned(),
        "-deadline".to_owned(),
        "realtime".to_owned(),
        "-cpu-used".to_owned(),
        "8".to_owned(),
        "-row-mt".to_owned(),
        "1".to_owned(),
        "-b:v".to_owned(),
        "1200k".to_owned(),
        "-g".to_owned(),
        "15".to_owned(),
        "-c:a".to_owned(),
        "libopus".to_owned(),
        "-b:a".to_owned(),
        "96k".to_owned(),
        "-ac".to_owned(),
        "2".to_owned(),
        "-f".to_owned(),
        "webm".to_owned(),
        tekst_sciezki(out),
    ]
}

#[derive(Clone, Debug, Default)]
pub struct Narzedzia {
    pub ffmpeg: Option<String>,
    pub ffprobe: Option<String>,
    pub stt: Option<String>,
}

pub fn stt_bin() -> Option<String> {
    if let Ok(env) = std::env::var("JARVO_STT_BIN")
        && !env.is_empty()
    {
        return if Path::new(&env).exists() {
            Some(env)
        } else {
            None
        };
    }
    system::ktory(std::ffi::OsStr::new("jarvo-stt"), None)
        .map(|p| p.to_string_lossy().into_owned())
}

pub fn tools() -> Narzedzia {
    let which = |n: &str| {
        system::ktory(std::ffi::OsStr::new(n), None).map(|p| p.to_string_lossy().into_owned())
    };
    Narzedzia {
        ffmpeg: which("ffmpeg"),
        ffprobe: which("ffprobe"),
        stt: stt_bin(),
    }
}

pub fn zapisz_eksport(katalog: &Path, czesc: &Path, pid: Option<i64>) -> Result<(), BladEdycji> {
    let mut m = Map::new();
    m.insert(
        "pid".to_owned(),
        Value::from(pid.unwrap_or_else(|| std::process::id() as i64)),
    );
    m.insert("czesc".to_owned(), Value::String(tekst_sciezki(czesc)));
    let tekst = jarvo_rdzen::fundament::json::dumps(&Value::Object(m), false, false, None);
    fs::write(katalog.join("eksport.json"), tekst.as_bytes())
        .map_err(|e| wewn(e.to_string()))?;
    Ok(())
}

pub fn sprzataj_porzucone_eksporty(baza: &Path, pid: Option<i64>) -> Vec<PathBuf> {
    let pid = pid.unwrap_or_else(|| std::process::id() as i64);
    let mut usuniete: Vec<PathBuf> = Vec::new();
    let Ok(entries) = fs::read_dir(baza) else {
        return usuniete;
    };
    let mut znaczniki: Vec<PathBuf> = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            let marker = p.join("eksport.json");
            if marker.is_file() {
                znaczniki.push(marker);
            }
        }
    }
    znaczniki.sort_by_key(|p| tekst_sciezki(p));
    for znacznik in znaczniki {
        let Ok(tekst) = fs::read_to_string(&znacznik) else {
            continue;
        };
        let Ok(dane) = serde_json::from_str::<Value>(&tekst) else {
            continue;
        };
        let Some(obj) = dane.as_object() else {
            continue;
        };
        if obj
            .get("pid")
            .is_some_and(|p| py_eq(p, &Value::from(pid)))
        {
            continue;
        }
        let czesc = PathBuf::from(str_or_empty(obj.get("czesc")));
        let nazwa = jarvo_rdzen::fundament::sciezka::nazwa_path(&czesc);
        if nazwa.starts_with('.') && nazwa.ends_with(".part.mp4") && czesc.is_file() {
            if fs::remove_file(&czesc).is_err() {
                continue;
            }
            usuniete.push(czesc);
        }
        if let Some(rodzic) = znacznik.parent() {
            super::util::usun_katalog(rodzic);
            usuniete.push(rodzic.to_path_buf());
        }
    }
    usuniete
}

pub fn zakres_strony(proj: &Value, c: &Value) -> Option<(f64, f64)> {
    let zk = proj.get("zKodu").and_then(Value::as_object)?;
    let strona = zk.get("strona").and_then(Value::as_object)?;
    let plik = strona.get("plik")?;
    if !prawdziwa(plik) {
        return None;
    }
    if c.get("kind").and_then(Value::as_str) != Some("video") {
        return None;
    }
    let uj = zk.get("ujecia").and_then(Value::as_object)?;
    let klucz = str_py(c.get("src"));
    let start_val = uj.get(&klucz)?;
    let in_v = c.get("in")?;
    let out_v = c.get("out")?;
    let od = super::util::float_py(start_val)? + super::util::float_py(in_v)?;
    let out = super::util::float_py(out_v)?;
    let in_ = super::util::float_py(in_v)?;
    Some((py_round(od, 3), py_round(od + out - in_, 3)))
}
