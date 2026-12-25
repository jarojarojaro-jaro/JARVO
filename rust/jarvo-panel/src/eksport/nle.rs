//! Przekazanie montażu do programów montażowych z `hq/plugin/eksport_nle.py`: oś w klatkach, FCPXML 1.10,
//! OpenTimelineIO 0.17, SRT, WebVTT, rozdziały YouTube i folder przekazania z notatką.

use jarvo_wideo::edytor::KOLOR_KRZYWA_MAX;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use jarvo_fundament::json::dumps;
use jarvo_fundament::wzor_py::wzor_py;
use regex::Regex;
use serde_json::{Map, Value};

use super::edytor::{BladEdycji, Liczba, layout_clips, normalize, num_py, round_liczba};
use jarvo_wideo::edytor::is_filler;
use super::util::{
    as_posix, fnum, losowy_hex, prawda_opt, py_capitalize, py_round, py_round_int, py_strip, str_or_empty, str_py,
    tekst_sciezki,
};

pub const FORMATY: [&str; 5] = ["fcpxml", "otio", "srt", "vtt", "rozdzialy"];
const ROZDZIAL_MIN: f64 = 10.0;
const ROZDZIAL_TYTUL: usize = 68;

fn rozszerzenie(fmt: &str) -> &'static str {
    match fmt {
        "fcpxml" => ".fcpxml",
        "otio" => ".otio",
        "srt" => ".srt",
        "vtt" => ".vtt",
        "rozdzialy" => ".rozdzialy.txt",
        _ => "",
    }
}

pub fn obok_filmu(fmt: &str) -> &'static str {
    match fmt {
        "fcpxml" => ".fcpxml",
        "otio" => ".otio",
        "srt" => ".edytor.srt",
        "vtt" => ".edytor.vtt",
        "rozdzialy" => ".rozdzialy.txt",
        _ => "",
    }
}

// ------------------------------------------------------------------ ułamki czasu

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Frac {
    num: i128,
    den: i128,
}

fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    if a == 0 { 1 } else { a }
}

impl Frac {
    fn new(num: i128, den: i128) -> Self {
        if den == 0 {
            return Self { num: 0, den: 1 };
        }
        let (mut num, mut den) = if den < 0 { (-num, -den) } else { (num, den) };
        if num == 0 {
            return Self { num: 0, den: 1 };
        }
        let g = gcd(num, den);
        num /= g;
        den /= g;
        Self { num, den }
    }

    fn int(v: i64) -> Self {
        Self {
            num: i128::from(v),
            den: 1,
        }
    }

    fn is_zero(&self) -> bool {
        self.num == 0
    }

    fn to_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    fn add(self, o: Self) -> Self {
        Self::new(self.num * o.den + o.num * self.den, self.den * o.den)
    }

    fn sub(self, o: Self) -> Self {
        Self::new(self.num * o.den - o.num * self.den, self.den * o.den)
    }

    fn mul(self, o: Self) -> Self {
        Self::new(self.num * o.num, self.den * o.den)
    }

    fn div(self, o: Self) -> Self {
        Self::new(self.num * o.den, self.den * o.num)
    }

    fn ceil_i128(&self) -> i128 {
        let q = self.num.div_euclid(self.den);
        if self.num.rem_euclid(self.den) == 0 { q } else { q + 1 }
    }

    fn from_f64_exact(x: f64) -> Self {
        if !x.is_finite() || x == 0.0 {
            return Self { num: 0, den: 1 };
        }
        let bits = x.to_bits();
        let znak = if bits >> 63 != 0 { -1i128 } else { 1i128 };
        let exp_bits = ((bits >> 52) & 0x7ff) as i32;
        let frac = (bits & ((1u64 << 52) - 1)) as i128;
        let (mant, exp) = if exp_bits == 0 {
            (frac, 1 - 1023 - 52)
        } else {
            (frac | (1i128 << 52), exp_bits - 1023 - 52)
        };
        if exp >= 0 {
            Self::new(znak * mant * (1i128 << exp.min(120)), 1)
        } else {
            let shift = (-exp).min(120) as u32;
            Self::new(znak * mant, 1i128 << shift)
        }
    }

    fn limit_denominator(self, max_den: i128) -> Self {
        if self.den <= max_den {
            return self;
        }
        let (mut p0, mut q0, mut p1, mut q1) = (0i128, 1i128, 1i128, 0i128);
        let (mut n, mut d) = (self.num, self.den);
        loop {
            let a = n.div_euclid(d);
            let q2 = q0 + a * q1;
            if q2 > max_den {
                break;
            }
            let np = p0 + a * p1;
            p0 = p1;
            q0 = q1;
            p1 = np;
            q1 = q2;
            let nr = n - a * d;
            n = d;
            d = nr;
            if d == 0 {
                break;
            }
        }
        let k = (max_den - q0) / q1;
        let bound1 = Self::new(p0 + k * p1, q0 + k * q1);
        let bound2 = Self::new(p1, q1);
        let d1 = (bound1.sub(self)).to_f64().abs();
        let d2 = (bound2.sub(self)).to_f64().abs();
        if d2 <= d1 { bound2 } else { bound1 }
    }
}

fn blisko(x: f64) -> i64 {
    (x + 0.5 + 1e-9).floor() as i64
}

fn czas_frac(q: Frac) -> String {
    if q.num == 0 {
        "0s".to_owned()
    } else if q.den == 1 {
        format!("{}s", q.num)
    } else {
        format!("{}/{}s", q.num, q.den)
    }
}

fn tempo_zrodla(fps: Option<f64>, domyslne: i64) -> Frac {
    let Some(fps) = fps else {
        return Frac::int(domyslne);
    };
    if !fps.is_finite() || fps <= 0.0 {
        return Frac::int(domyslne);
    }
    for (n, d) in [(24000, 1001), (30000, 1001), (60000, 1001)] {
        let r = Frac::new(n, d);
        if (r.to_f64() - fps).abs() < 0.01 {
            return r;
        }
    }
    let zaokr = py_round_int(fps);
    if (fps - zaokr as f64).abs() < 0.01 {
        return Frac::int(zaokr);
    }
    Frac::from_f64_exact(fps).limit_denominator(1001)
}

// ------------------------------------------------------------------ oś

#[derive(Clone, Debug)]
pub struct Zrodlo {
    pub src: PathBuf,
    pub kind: &'static str,
    pub nazwa: String,
    pub wideo: bool,
    pub audio: bool,
    pub tempo: Frac,
    pub w: Option<i64>,
    pub h: Option<i64>,
    pub dlugosc: Option<f64>,
    pub hdr: Value,
    pub uzyte: f64,
}

#[derive(Clone, Debug)]
pub struct PrzejscieOs {
    pub kl: i64,
}

#[derive(Clone, Debug)]
pub struct ObrazEl {
    pub nr: String,
    pub id: Value,
    pub zrodlo_idx: usize,
    pub od: i64,
    pub do_: i64,
    pub in_: f64,
    pub out: f64,
    pub tempo: f64,
    pub glosnosc: f64,
    pub glosnosc_l: Liczba,
    pub fi: f64,
    pub fi_l: Liczba,
    pub fo: f64,
    pub fo_l: Liczba,
    pub fit: String,
    pub fx: f64,
    pub fx_l: Liczba,
    pub fy: f64,
    pub fy_l: Liczba,
    pub zoom: f64,
    pub zoom_l: Liczba,
    pub kolor: Option<Value>,
    pub nazwa: String,
    pub przejscie: Option<PrzejscieOs>,
}

#[derive(Clone, Debug)]
pub struct DzwiekEl {
    pub id: Value,
    pub zrodlo_idx: usize,
    pub od: i64,
    pub do_: i64,
    pub in_: f64,
    pub glosnosc: f64,
    pub glosnosc_l: Liczba,
    pub fi: f64,
    pub fi_l: Liczba,
    pub fo: f64,
    pub fo_l: Liczba,
    pub nazwa: String,
    pub warstwa: usize,
}

#[derive(Clone, Debug)]
pub struct Napis {
    pub od: i64,
    pub do_: i64,
    pub tekst: String,
    pub napis: bool,
    pub styl: Value,
    pub slowa: Option<Value>,
}

#[derive(Clone, Debug)]
pub struct Uwaga {
    pub kl: i64,
    pub tekst: String,
    pub zrobione: bool,
}

#[derive(Clone, Debug)]
pub struct SlowoOs {
    pub start: f64,
    pub end: f64,
    pub tekst: String,
    pub src: Option<String>,
    pub s0: f64,
    pub s1: f64,
}

#[derive(Clone, Debug)]
pub struct Rozdzial {
    pub t: i64,
    pub czas: String,
    pub tytul: String,
}

#[derive(Clone, Debug)]
pub struct Os {
    pub nazwa: String,
    pub fps: i64,
    pub w: i64,
    pub h: i64,
    pub klatki: i64,
    pub dlugosc: f64,
    pub obraz: Vec<ObrazEl>,
    pub dzwiek: Vec<DzwiekEl>,
    pub pasy_audio: usize,
    pub napisy: Vec<Napis>,
    pub uwagi: Vec<Uwaga>,
    pub slowa: Vec<SlowoOs>,
    pub zrodla: Vec<Zrodlo>,
    pub braki: Vec<String>,
    pub rozdzialy: Vec<Rozdzial>,
}

fn ile(n: usize, jeden: &str, kilka: &str, wiele: &str) -> String {
    if n == 1 {
        format!("1 {jeden}")
    } else {
        let forma = if matches!(n % 10, 2..=4) && !matches!(n % 100, 12..=14) {
            kilka
        } else {
            wiele
        };
        format!("{n} {forma}")
    }
}

fn warstwy_zakresow(zakresy: &[(i64, i64)]) -> (Vec<usize>, usize) {
    let mut idx: Vec<usize> = (0..zakresy.len()).collect();
    idx.sort_by(|a, b| {
        zakresy[*a]
            .0
            .cmp(&zakresy[*b].0)
            .then_with(|| zakresy[*a].1.cmp(&zakresy[*b].1))
    });
    let mut konce: Vec<i64> = Vec::new();
    let mut warstwy = vec![0usize; zakresy.len()];
    for i in idx {
        let (od, do_) = zakresy[i];
        let k = konce.iter().position(|e| *e <= od);
        let k = match k {
            Some(k) => k,
            None => {
                konce.push(0);
                konce.len() - 1
            }
        };
        konce[k] = do_;
        warstwy[i] = k;
    }
    (warstwy, konce.len())
}

fn dopasuj_audio(
    raw: &[Value],
    norm: &[super::edytor::AudioEl],
    resolve: &mut dyn FnMut(&str) -> Option<PathBuf>,
) -> Vec<Option<Map<String, Value>>> {
    let mut wolne: Vec<Map<String, Value>> = raw.iter().filter_map(|m| m.as_object().cloned()).collect();
    let mut out: Vec<Option<Map<String, Value>>> = Vec::with_capacity(norm.len());
    for n in norm {
        let mut best: Option<usize> = None;
        let mut roznica: Option<f64> = None;
        for (i, m) in wolne.iter().enumerate() {
            let raw_src = str_or_empty(m.get("src"));
            if resolve(&raw_src).as_ref() != Some(&n.src) {
                continue;
            }
            let m_in = match m.get("in") {
                Some(v) if super::util::prawda(v) => match super::util::float_py(v) {
                    Some(x) => x,
                    None => continue,
                },
                _ => 0.0,
            };
            if (m_in - n.in_).abs() > 1e-3 {
                continue;
            }
            let m_start = match m.get("start") {
                Some(v) if super::util::prawda(v) => match super::util::float_py(v) {
                    Some(x) => x,
                    None => continue,
                },
                _ => 0.0,
            };
            let d = (m_start - n.start).abs();
            if roznica.is_none_or(|r| d < r) {
                best = Some(i);
                roznica = Some(d);
            }
        }
        let wybrany = best.map(|i| wolne.remove(i));
        out.push(wybrany);
    }
    out
}

fn zrodlo_nle(
    zrodla: &mut Vec<Zrodlo>,
    info: &mut dyn FnMut(&Path) -> Value,
    fps: i64,
    src: &Path,
    kind: &'static str,
    koniec: f64,
) -> usize {
    let klucz = tekst_sciezki(src);
    if let Some(i) = zrodla.iter().position(|z| tekst_sciezki(&z.src) == klucz) {
        if koniec > zrodla[i].uzyte {
            zrodla[i].uzyte = koniec;
        }
        return i;
    }
    let mut i_val = info(src);
    if !i_val.is_object() {
        i_val = Value::Object(Map::new());
    }
    let i = i_val.as_object().unwrap();
    let wideo = (kind == "video" || kind == "image") && i.get("video").map(super::util::prawda).unwrap_or(true);
    let audio = i.get("audio").map(super::util::prawda).unwrap_or(kind == "video") && kind != "image";
    let fps_val = i.get("fps").and_then(super::util::float_py);
    let tempo = tempo_zrodla(fps_val, fps);
    let w = i.get("w").and_then(super::util::int_py).map(|v| v as i64);
    let h = i.get("h").and_then(super::util::int_py).map(|v| v as i64);
    let dlugosc = match i.get("duration") {
        Some(v) if super::util::prawda(v) => super::util::float_py(v),
        _ => None,
    };
    let hdr = i.get("hdr").cloned().unwrap_or(Value::Null);
    let nazwa_z = jarvo_fundament::sciezka::nazwa_path(src);
    zrodla.push(Zrodlo {
        src: src.to_path_buf(),
        kind,
        nazwa: nazwa_z,
        wideo,
        audio,
        tempo,
        w,
        h,
        dlugosc,
        hdr,
        uzyte: koniec,
    });
    zrodla.len() - 1
}

fn krzywe_otio(raw: &Value) -> Option<Vec<Value>> {
    let raw = raw.as_array()?;
    let mut pts: Vec<(Liczba, Liczba)> = Vec::new();
    for p in raw.iter().take(KOLOR_KRZYWA_MAX) {
        let Some(pair) = p.as_array() else {
            continue;
        };
        if pair.len() != 2 {
            continue;
        }
        let x = round_liczba(
            num_py(Some(&pair[0]), Liczba::Int(0), Liczba::Int(1), Liczba::Int(-1)),
            4,
        );
        let y = round_liczba(
            num_py(Some(&pair[1]), Liczba::Int(0), Liczba::Int(1), Liczba::Int(0)),
            4,
        );
        if let Some(slot) = pts.iter_mut().find(|(kx, _)| kx.f64() == x.f64()) {
            slot.1 = y;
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
    Some(
        pts.into_iter()
            .map(|(x, y)| Value::Array(vec![x.wartosc(), y.wartosc()]))
            .collect(),
    )
}

fn kolor_otio(raw: Option<&Value>, norm: &Value) -> Value {
    let (Some(raw_obj), Some(norm_obj)) = (raw.and_then(Value::as_object), norm.as_object()) else {
        return norm.clone();
    };
    let mut out = norm_obj.clone();
    if let Some(Value::Object(krzywe)) = out.get_mut("krzywe")
        && let Some(raw_krzywe) = raw_obj.get("krzywe").and_then(Value::as_object)
    {
        for (k, v) in krzywe.iter_mut() {
            if let Some(raw_p) = raw_krzywe.get(k)
                && let Some(punkty) = krzywe_otio(raw_p)
            {
                *v = Value::Array(punkty);
            }
        }
    }
    if let Some(Value::Object(look)) = out.get_mut("look")
        && look.contains_key("sila")
        && let Some(raw_look) = raw_obj.get("look").and_then(Value::as_object)
    {
        let s = round_liczba(
            num_py(
                raw_look.get("sila"),
                Liczba::Int(0),
                Liczba::Int(1),
                Liczba::Float(0.35),
            ),
            3,
        );
        if s.f64() > 0.0 {
            look.insert("sila".to_owned(), s.wartosc());
        }
    }
    Value::Object(out)
}

type WpisMowy = (f64, f64, f64, String);
type WpisyMowy = (Vec<WpisMowy>, Vec<f64>);

pub fn os_nle(
    projekt: &Value,
    resolve: &mut dyn FnMut(&str) -> Option<PathBuf>,
    info: &mut dyn FnMut(&Path) -> Value,
    mowa: &mut dyn FnMut(&Path) -> Option<Value>,
    nazwa: &str,
) -> Result<Os, BladEdycji> {
    let mut pamiec: HashMap<String, Option<PathBuf>> = HashMap::new();
    let mut res = |s: &str| -> Option<PathBuf> {
        if let Some(v) = pamiec.get(s) {
            return v.clone();
        }
        let v = resolve(s);
        pamiec.insert(s.to_owned(), v.clone());
        v
    };
    let p = normalize(projekt, &mut res)?;
    let fps = p.canvas.fps;
    let kl = |t: f64| -> i64 { blisko(t * fps as f64) };
    let mut braki: Vec<String> = Vec::new();
    let mut zrodla: Vec<Zrodlo> = Vec::new();
    let surowe: Vec<Value> = projekt
        .get("clips")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let layout = layout_clips(&p.clips);
    let mut obraz: Vec<ObrazEl> = Vec::new();
    for (n, (idx, t0, t1)) in layout.iter().enumerate() {
        let c = &p.clips[*idx];
        let od = kl(*t0);
        let do_ = kl(*t1);
        let r_val = surowe.get(n);
        let pusta = Map::new();
        let r = r_val.and_then(Value::as_object).unwrap_or(&pusta);
        let z_idx = zrodlo_nle(&mut zrodla, info, fps, &c.src, c.kind, c.out);
        let mut nr = format!("klip {}", n + 1);
        if prawda_opt(r.get("id")) {
            nr.push_str(&format!(" ({})", str_py(r.get("id"))));
        }
        if do_ <= od {
            braki.push(format!(
                "{} krótszy niż klatka przy {fps} kl./s: pominięty.",
                py_capitalize(&nr)
            ));
            continue;
        }
        let tr = p.przejscia.get(n).and_then(|x| x.as_ref());
        let przejscie = tr.map(|t| PrzejscieOs { kl: kl(t.d) });
        if let Some(t) = tr
            && t.typ != "fade"
        {
            braki.push(format!(
                "Przejście „{}” po: {} → cross dissolve (inne przejścia edytora nie mają wspólnego odpowiednika).",
                t.typ, nr
            ));
        }
        if c.fit == "blur" {
            braki.push(format!(
                "{}: rozmyte tło z tego samego ujęcia nie ma odpowiednika; ujęcie jest dopasowane do kadru z pasami.",
                py_capitalize(&nr)
            ));
        }
        if let Some(kolor) = &c.color {
            let wej = kolor.get("wejscie").and_then(Value::as_str).map(str::to_owned);
            let hdr = matches!(wej.as_deref(), Some("hlg" | "pq"))
                || (super::util::prawda(&zrodla[z_idx].hdr) && !matches!(wej.as_deref(), Some("rec709" | "log")));
            braki.push(format!(
                "{}: kolor z edytora jako LUT .cube w folderze przekazania{}; wykończenie (winieta, poświata, ziarno, ostrość) tylko w MP4 z edytora.",
                py_capitalize(&nr),
                if hdr {
                    " (LUT zakłada obraz Rec.709: HDR najpierw przelicz w programie)"
                } else {
                    ""
                }
            ));
        }
        if let Some(glos) = &c.voice {
            braki.push(format!(
                "{}: czysty głos ({glos}) nie przechodzi; użyj odszumiania programu (Voice Isolation).",
                py_capitalize(&nr)
            ));
        }
        let nazwa_el = if prawda_opt(r.get("label")) {
            str_py(r.get("label"))
        } else {
            zrodla[z_idx].nazwa.clone()
        };
        obraz.push(ObrazEl {
            nr,
            id: r.get("id").cloned().unwrap_or(Value::Null),
            zrodlo_idx: z_idx,
            od,
            do_,
            in_: c.in_,
            out: c.out,
            tempo: c.speed,
            glosnosc: if c.muted { 0.0 } else { c.volume },
            glosnosc_l: if c.muted { Liczba::Float(0.0) } else { c.volume_l },
            fi: c.fade_in,
            fi_l: c.fade_in_l,
            fo: c.fade_out,
            fo_l: c.fade_out_l,
            fit: c.fit.to_owned(),
            fx: c.fx,
            fx_l: c.fx_l,
            fy: c.fy,
            fy_l: c.fy_l,
            zoom: c.zoom,
            zoom_l: c.zoom_l,
            kolor: c.color.as_ref().map(|k| kolor_otio(r.get("color"), k)),
            nazwa: nazwa_el,
            przejscie,
        });
    }
    let mut klatki = kl(p.duration).max(1);
    for x in &obraz {
        klatki = klatki.max(x.do_);
    }
    for a_b in obraz.windows(2) {
        let a = &a_b[0];
        let b = &a_b[1];
        if let Some(tr) = &a.przejscie
            && a.do_ == b.od
        {
            let pol = tr.kl as f64 / 2.0 / fps as f64;
            let dl_a = zrodla[a.zrodlo_idx].dlugosc;
            let brak_zapasu =
                b.in_ - pol * b.tempo < -1e-6 || dl_a.is_some_and(|d| d != 0.0 && a.out + pol * a.tempo > d + 1e-6);
            if brak_zapasu {
                braki.push(format!(
                    "Przejście po: {} nie ma zapasu materiału za cięciem: program może je skrócić.",
                    a.nr
                ));
            }
        }
    }
    let raw_audio: Vec<Value> = projekt
        .get("audio")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let dopasowane = dopasuj_audio(&raw_audio, &p.audio, &mut res);
    let mut dzwiek: Vec<DzwiekEl> = Vec::new();
    for (m, r_opt) in p.audio.iter().zip(dopasowane.iter()) {
        let od = kl(m.start);
        let do_ = klatki.min(kl(m.start + m.out - m.in_));
        if do_ <= od {
            continue;
        }
        let z_idx = zrodlo_nle(&mut zrodla, info, fps, &m.src, "audio", m.out);
        zrodla[z_idx].audio = true;
        let r = r_opt.as_ref();
        let label = r.and_then(|x| x.get("label")).filter(|v| super::util::prawda(v));
        let nazwa_baza = if let Some(l) = label {
            str_py(Some(l))
        } else {
            zrodla[z_idx].nazwa.clone()
        };
        let id_val = r.and_then(|x| x.get("id")).cloned().unwrap_or(Value::Null);
        let mut nr = format!("audio {nazwa_baza}");
        if prawda_opt(r.and_then(|x| x.get("id"))) {
            nr.push_str(&format!(" ({})", str_py(r.and_then(|x| x.get("id")))));
        }
        if let Some(glos) = &m.voice {
            braki.push(format!(
                "{}: czysty głos ({glos}) nie przechodzi; użyj odszumiania programu.",
                py_capitalize(&nr)
            ));
        }
        dzwiek.push(DzwiekEl {
            id: id_val,
            zrodlo_idx: z_idx,
            od,
            do_,
            in_: m.in_,
            glosnosc: m.volume,
            glosnosc_l: m.volume_l,
            fi: m.fade_in,
            fi_l: m.fade_in_l,
            fo: m.fade_out,
            fo_l: m.fade_out_l,
            nazwa: nazwa_baza,
            warstwa: 0,
        });
    }
    let (warstwy, pasy_audio) = warstwy_zakresow(&dzwiek.iter().map(|x| (x.od, x.do_)).collect::<Vec<_>>());
    for (i, w) in warstwy.into_iter().enumerate() {
        dzwiek[i].warstwa = w;
    }
    let raw_texty: Vec<Value> = projekt
        .get("texts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut napisy: Vec<Napis> = Vec::new();
    for t in &p.texts {
        let pusta = Map::new();
        let raw = raw_texty.get(t.i).and_then(Value::as_object).unwrap_or(&pusta);
        let tekst_raw = str_or_empty(raw.get("text"));
        let tekst = linie_tekstu(&tekst_raw);
        let od = kl(t.start);
        let do_ = klatki.min(kl(t.end));
        if !tekst.is_empty() && do_ > od {
            napisy.push(Napis {
                od,
                do_,
                tekst,
                napis: prawda_opt(raw.get("cap")),
                styl: Value::Object(raw.clone()),
                slowa: raw.get("words").filter(|v| v.is_array()).cloned(),
            });
        }
    }
    napisy.sort_by(|a, b| a.od.cmp(&b.od).then_with(|| a.do_.cmp(&b.do_)));
    if !napisy.is_empty() {
        braki.push(
            "Napisy i teksty przechodzą jako tekst bez wyglądu z edytora (krój, obrys, tło, karaoke); dokładny wygląd ma tylko MP4 z edytora.".to_owned(),
        );
    }
    if !p.typo.bloki.is_empty() {
        let bloki = ile(p.typo.bloki.len(), "blok", "bloki", "bloków");
        braki.push(format!(
            "Typografia słowo po słowie ({bloki}) nie ma odpowiednika: wypal ją eksportem z edytora albo nałóż film z edytora na osobną ścieżkę."
        ));
    }
    let gra_audio = obraz.iter().any(|x| x.glosnosc > 0.0 && zrodla[x.zrodlo_idx].audio) || !dzwiek.is_empty();
    if gra_audio {
        braki.push(
            "Ciche cięcia (25 ms wyciszenia na twardym cięciu) i limiter sumy z eksportu MP4 nie przechodzą: głośność końcową ustaw w programie.".to_owned(),
        );
    }
    let mut uwagi: Vec<Uwaga> = Vec::new();
    if let Some(notes) = projekt.get("notes").and_then(Value::as_array) {
        for u in notes {
            let Some(u) = u.as_object() else {
                continue;
            };
            let tekst_raw = str_or_empty(u.get("text"));
            if py_strip(&tekst_raw).is_empty() {
                continue;
            }
            let t_val = match u.get("t") {
                Some(v) if super::util::prawda(v) => match super::util::float_py(v) {
                    Some(x) => x,
                    None => continue,
                },
                _ => 0.0,
            };
            let t = t_val.clamp(0.0, p.duration);
            let tekst = jarvo_fundament::system::py_split(&str_py(u.get("text")))
                .collect::<Vec<_>>()
                .join(" ");
            uwagi.push(Uwaga {
                kl: kl(t).min(klatki - 1),
                tekst,
                zrobione: prawda_opt(u.get("done")),
            });
        }
    }
    uwagi.sort_by_key(|u| u.kl);
    let mut slowa: Vec<SlowoOs> = Vec::new();
    let mut mowy: HashMap<String, WpisyMowy> = HashMap::new();
    for (idx, t0, _t1) in &layout {
        let c = &p.clips[*idx];
        if c.kind != "video" {
            continue;
        }
        let klucz = tekst_sciezki(&c.src);
        if !mowy.contains_key(&klucz) {
            let mut ws: Vec<(f64, f64, f64, String)> = Vec::new();
            if let Some(dane) = mowa(&c.src)
                && let Some(words) = dane.get("words").and_then(Value::as_array)
            {
                for w in words {
                    let Some(a) = w.as_array() else {
                        continue;
                    };
                    if a.len() < 3 {
                        continue;
                    }
                    let (Some(w0), Some(w1)) = (super::util::float_py(&a[0]), super::util::float_py(&a[1])) else {
                        continue;
                    };
                    let tekst = py_strip(&str_py(Some(&a[2]))).to_owned();
                    if !tekst.is_empty() && !is_filler(&tekst) {
                        ws.push(((w0 + w1) / 2.0, w0, w1, tekst));
                    }
                }
            }
            ws.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            let srodki: Vec<f64> = ws.iter().map(|w| w.0).collect();
            mowy.insert(klucz.clone(), (ws, srodki));
        }
        let (ws, srodki) = mowy.get(&klucz).unwrap();
        let sp = c.speed;
        let od_i = srodki.partition_point(|x| *x < c.in_);
        let do_i = srodki.partition_point(|x| *x < c.out);
        for (_s, w0, w1, tekst) in &ws[od_i..do_i] {
            slowa.push(SlowoOs {
                start: *t0 + ((*w0).max(c.in_) - c.in_) / sp,
                end: *t0 + ((*w1).min(c.out) - c.in_) / sp,
                tekst: tekst.clone(),
                src: Some(klucz.clone()),
                s0: *w0,
                s1: *w1,
            });
        }
    }
    slowa.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    let mut widziane: HashSet<String> = HashSet::new();
    braki.retain(|b| widziane.insert(b.clone()));
    let mut os = Os {
        nazwa: nazwa.to_owned(),
        fps,
        w: p.canvas.w,
        h: p.canvas.h,
        klatki,
        dlugosc: klatki as f64 / fps as f64,
        obraz,
        dzwiek,
        pasy_audio,
        napisy,
        uwagi,
        slowa,
        zrodla,
        braki,
        rozdzialy: Vec::new(),
    };
    os.rozdzialy = rozdzialy(&os);
    Ok(os)
}

fn linie_tekstu(s: &str) -> String {
    static SPLIT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\r\n|[\n\r\v\f\x1c-\x1e\x85\u{2028}\u{2029}]").expect("wzorzec linii"));
    let mut linie: Vec<String> = Vec::new();
    for x in SPLIT.split(s) {
        let t = py_strip(x);
        if !t.is_empty() {
            linie.push(t.to_owned());
        }
    }
    linie.join("\n")
}

// ------------------------------------------------------------------ rozdziały

static KONIEC_ZDANIA_OS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[.?!…]["”’)]*(?:\n)?\z"#).expect("wzorzec zdania"));
static WTRACENIA: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    "no więc wiec dobra dobrze okej ok i a ale to tak właśnie wlasnie znaczy cześć czesc hej siema witajcie słuchajcie sluchajcie teraz jakby generalnie"
        .split_whitespace()
        .collect()
});
static SPACJE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(r"\s+")).expect("wzorzec spacji"));
static TYTUL_PREFIKS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"^[-–—•*\d.:)\s]+")).expect("wzorzec prefiksu"));
static CZYSTE_PREFIKS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"^\W+")).expect("wzorzec prefiksu słowa"));
static CZYSTE_SUFIKS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"[^\w'-]+$")).expect("wzorzec sufiksu słowa"));

fn tytul(s: &str, zapas: &str) -> String {
    let s = SPACJE_RE.replace_all(&s.replace('\n', " "), " ").into_owned();
    let s = py_strip(&s);
    let s = TYTUL_PREFIKS_RE.replace(s, "").into_owned();
    let s = s.replace(['"', '„', '”'], "");
    let s = py_strip(&s);
    if s.is_empty() {
        return zapas.to_owned();
    }
    let znaki: Vec<char> = s.chars().collect();
    if znaki.len() <= ROZDZIAL_TYTUL {
        s.to_owned()
    } else {
        let poczatek: String = znaki[..ROZDZIAL_TYTUL - 1].iter().collect();
        format!("{}…", py_strip(&poczatek))
    }
}

fn tytul_ze_slow(slowa: &[SlowoOs], zapas: &str) -> String {
    let mut zdanie: Vec<String> = Vec::new();
    for w in slowa.iter().take(14) {
        zdanie.push(w.tekst.clone());
        if zdanie.len() >= 3 && KONIEC_ZDANIA_OS.is_match(&w.tekst) {
            break;
        }
    }
    let czyste: Vec<String> = zdanie
        .iter()
        .map(|w| {
            let a = CZYSTE_PREFIKS_RE.replace(w, "").into_owned();
            CZYSTE_SUFIKS_RE.replace(&a, "").into_owned()
        })
        .filter(|w| !w.is_empty())
        .collect();
    let mut i = 0usize;
    while i + 2 < czyste.len() && WTRACENIA.contains(czyste[i].to_lowercase().as_str()) {
        i += 1;
    }
    let fraza = czyste[i..czyste.len().min(i + 6)].join(" ");
    if fraza.is_empty() {
        return zapas.to_owned();
    }
    let mut znaki = fraza.chars();
    let pierwszy = znaki
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_default();
    let reszta: String = znaki.collect();
    tytul(&format!("{pierwszy}{reszta}"), zapas)
}

fn czas_youtube(s: f64) -> String {
    let t = (s + 1e-6).floor().max(0.0) as i64;
    let h = t / 3600;
    let m = (t / 60) % 60;
    let sek = t % 60;
    if h > 0 {
        format!("{h}:{m:02}:{sek:02}")
    } else {
        format!("{m}:{sek:02}")
    }
}

fn uporzadkuj(surowe: Vec<(f64, String)>, dlugosc: f64) -> Vec<Rozdzial> {
    let maks = ((dlugosc - 0.5).floor() as i64).max(0);
    let mut xs: Vec<(i64, String)> = surowe
        .into_iter()
        .filter(|(t, _)| *t >= 0.0)
        .map(|(t, tyt)| (((t + 1e-6).floor() as i64).clamp(0, maks), tytul(&tyt, "Część")))
        .collect();
    xs.sort();
    let mut out: Vec<(i64, String)> = Vec::new();
    if xs.is_empty() {
        out.push((0, "Wstęp".to_owned()));
    } else if xs[0].0 <= 4 {
        out.push((0, xs[0].1.clone()));
    } else {
        out.push((0, "Wstęp".to_owned()));
        if xs[0].0 as f64 >= ROZDZIAL_MIN && dlugosc - xs[0].0 as f64 >= ROZDZIAL_MIN {
            out.push(xs[0].clone());
        }
    }
    for (s, tyt) in xs.into_iter().skip(1) {
        if s - out.last().unwrap().0 >= ROZDZIAL_MIN as i64 && dlugosc - s as f64 >= ROZDZIAL_MIN {
            out.push((s, tyt));
        }
    }
    out.into_iter()
        .map(|(s, tytul)| Rozdzial {
            t: s,
            czas: czas_youtube(s as f64),
            tytul,
        })
        .collect()
}

fn slowa_z_napisow(o: &Os) -> Vec<SlowoOs> {
    let mut out: Vec<SlowoOs> = Vec::new();
    for n in &o.napisy {
        if !n.napis {
            continue;
        }
        let a = n.od as f64 / o.fps as f64;
        let b = n.do_ as f64 / o.fps as f64;
        let slowa: Vec<Vec<Value>> = n
            .slowa
            .as_ref()
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|w| {
                        let w = w.as_array()?;
                        if w.len() >= 3 { Some(w.clone()) } else { None }
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !slowa.is_empty() {
            for w in slowa {
                let w0 = super::util::float_py(&w[0]).unwrap_or(0.0);
                let w1 = super::util::float_py(&w[1]).unwrap_or(0.0);
                out.push(SlowoOs {
                    start: a + w0,
                    end: a + w1,
                    tekst: str_py(Some(&w[2])),
                    src: None,
                    s0: a + w0,
                    s1: a + w1,
                });
            }
            continue;
        }
        let tok: Vec<String> = jarvo_fundament::system::py_split(&n.tekst).map(str::to_owned).collect();
        let krok = (b - a) / tok.len().max(1) as f64;
        for (i, t) in tok.into_iter().enumerate() {
            let s = a + i as f64 * krok;
            let e = a + (i + 1) as f64 * krok;
            out.push(SlowoOs {
                start: s,
                end: e,
                tekst: t,
                src: None,
                s0: s,
                s1: e,
            });
        }
    }
    out
}

pub fn rozdzialy(o: &Os) -> Vec<Rozdzial> {
    let dl = o.dlugosc;
    let slowa: Vec<SlowoOs> = if !o.slowa.is_empty() {
        o.slowa.clone()
    } else {
        slowa_z_napisow(o)
    };
    if dl < 3.0 * ROZDZIAL_MIN {
        return vec![Rozdzial {
            t: 0,
            czas: "0:00".to_owned(),
            tytul: tytul_ze_slow(&slowa, "Wstęp"),
        }];
    }
    if slowa.len() >= 6 {
        let maks_ile = if dl < 120.0 {
            3
        } else if dl < 420.0 {
            4
        } else if dl < 900.0 {
            5
        } else if dl < 1800.0 {
            6
        } else {
            8
        };
        let ile = maks_ile.min((dl / ROZDZIAL_MIN).floor() as i64);
        let mut kandydaci: Vec<(usize, f64, i64)> = Vec::new();
        for i in 1..slowa.len() {
            let a = &slowa[i - 1];
            let b = &slowa[i];
            let przerwa = b.start - a.end;
            let skok = a.src != b.src || (b.s0 - a.s1).abs() > 1.2;
            let zdanie = KONIEC_ZDANIA_OS.is_match(&a.tekst);
            if skok || zdanie || przerwa >= 0.8 {
                let wynik = if skok { 3 } else { 0 } + if zdanie { 2 } else { 0 } + if przerwa >= 0.8 { 1 } else { 0 };
                kandydaci.push((i, b.start, wynik));
            }
        }
        let mut surowe: Vec<(f64, String)> = vec![(0.0, tytul_ze_slow(&slowa[..slowa.len().min(12)], "Wstęp"))];
        let mut ostatni = 0.0f64;
        for k in 1..ile {
            let ideal = dl * k as f64 / ile as f64;
            let okno = dl / ile as f64 * 0.42;
            let ok: Vec<&(usize, f64, i64)> = kandydaci
                .iter()
                .filter(|c| c.1 >= ostatni + ROZDZIAL_MIN && c.1 <= dl - ROZDZIAL_MIN && (c.1 - ideal).abs() <= okno)
                .collect();
            let wybor: Option<(usize, f64)> = if !ok.is_empty() {
                let mut best: Option<&(usize, f64, i64)> = None;
                let mut best_score = f64::NEG_INFINITY;
                for c in ok {
                    let score = c.2 as f64 * 3.0 - (c.1 - ideal).abs() / okno.max(1.0);
                    if best.is_none() || score > best_score {
                        best = Some(c);
                        best_score = score;
                    }
                }
                best.map(|c| (c.0, c.1))
            } else {
                let j = slowa
                    .iter()
                    .enumerate()
                    .find(|(j, w)| {
                        *j > 0 && w.start >= ideal.max(ostatni + ROZDZIAL_MIN) && w.start <= dl - ROZDZIAL_MIN
                    })
                    .map(|(j, _)| j);
                j.map(|j| (j, slowa[j].start))
            };
            if let Some((j, start)) = wybor {
                let zapas = format!("Część {}", surowe.len() + 1);
                let tyt = tytul_ze_slow(&slowa[j..slowa.len().min(j + 12)], &zapas);
                surowe.push((start, tyt));
                ostatni = start;
            }
        }
        return uporzadkuj(surowe, dl);
    }
    if o.obraz.len() >= 2 {
        let surowe: Vec<(f64, String)> = o
            .obraz
            .iter()
            .take(8)
            .enumerate()
            .map(|(i, x)| {
                let tyt = if x.nazwa != o.zrodla[x.zrodlo_idx].nazwa {
                    x.nazwa.clone()
                } else if i == 0 {
                    "Wstęp".to_owned()
                } else {
                    format!("Część {}", i + 1)
                };
                (x.od as f64 / o.fps as f64, tyt)
            })
            .collect();
        return uporzadkuj(surowe, dl);
    }
    vec![Rozdzial {
        t: 0,
        czas: "0:00".to_owned(),
        tytul: "Wstęp".to_owned(),
    }]
}

pub fn rozdzialy_tekst(o: &Os) -> String {
    let mut out = String::new();
    for r in &o.rozdzialy {
        out.push_str(&format!("{} {}\n", r.czas, r.tytul));
    }
    out
}

pub fn ostrzezenie_rozdzialow(o: &Os) -> Option<String> {
    if o.rozdzialy.len() >= 3 {
        None
    } else {
        Some(
            "YouTube pokazuje rozdziały od 3 sztuk po co najmniej 10 s, a ten film ich nie mieści (rozdziały tylko informacyjnie)."
                .to_owned(),
        )
    }
}

// ------------------------------------------------------------------ XML jak ElementTree

#[derive(Clone, Debug, Default)]
struct Xml {
    tag: String,
    attrs: Vec<(String, String)>,
    text: Option<String>,
    children: Vec<Xml>,
}

impl Xml {
    fn new(tag: &str) -> Self {
        Self {
            tag: tag.to_owned(),
            attrs: Vec::new(),
            text: None,
            children: Vec::new(),
        }
    }

    fn attr(mut self, k: &str, v: impl Into<String>) -> Self {
        self.attrs.push((k.to_owned(), v.into()));
        self
    }

    fn text(mut self, t: &str) -> Self {
        self.text = Some(t.to_owned());
        self
    }

    fn add(&mut self, child: Xml) {
        self.children.push(child);
    }
}

fn xml_attrs(tag: &str, attrs: Vec<(&str, String)>) -> Xml {
    let mut x = Xml::new(tag);
    for (k, v) in attrs {
        x.attrs.push((k.to_owned(), v));
    }
    x
}

fn xml_escape_cdata(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn xml_escape_attrib(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\r', "&#13;")
        .replace('\n', "&#10;")
        .replace('\t', "&#09;")
}

fn xml_strip_ctrl(s: &str) -> String {
    s.chars()
        .filter(|c| {
            let u = *c as u32;
            !((u <= 0x08) || u == 0x0b || u == 0x0c || (0x0e..=0x1f).contains(&u))
        })
        .collect()
}

fn xml_clean(x: &mut Xml) {
    if let Some(t) = &mut x.text {
        *t = xml_strip_ctrl(t);
    }
    for (_, v) in &mut x.attrs {
        *v = xml_strip_ctrl(v);
    }
    for c in &mut x.children {
        xml_clean(c);
    }
}

fn xml_write(x: &Xml, out: &mut String, poziom: usize) {
    out.push('<');
    out.push_str(&x.tag);
    for (k, v) in &x.attrs {
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        out.push_str(&xml_escape_attrib(v));
        out.push('"');
    }
    let ma_dzieci = !x.children.is_empty();
    let ma_tekst = x.text.as_deref().is_some_and(|t| !t.is_empty());
    if !ma_dzieci && !ma_tekst {
        out.push_str(" />");
        return;
    }
    out.push('>');
    if ma_dzieci {
        let wciecie_dzieci = "  ".repeat(poziom + 1);
        let wciecie_rodzica = "  ".repeat(poziom);
        out.push('\n');
        out.push_str(&wciecie_dzieci);
        for (i, c) in x.children.iter().enumerate() {
            xml_write(c, out, poziom + 1);
            out.push('\n');
            if i + 1 == x.children.len() {
                out.push_str(&wciecie_rodzica);
            } else {
                out.push_str(&wciecie_dzieci);
            }
        }
    } else if let Some(t) = &x.text {
        out.push_str(&xml_escape_cdata(t));
    }
    out.push_str("</");
    out.push_str(&x.tag);
    out.push('>');
}

// ------------------------------------------------------------------ FCPXML 1.10

type Formaty = HashMap<(Option<Frac>, Option<i64>, Option<i64>), String>;

fn liczba_fcp(v: f64) -> String {
    if v.abs() < 5e-5 {
        return "0".to_owned();
    }
    let mut s = format!("{v:.4}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    s
}

fn decybele(glosnosc: f64) -> String {
    if glosnosc <= 0.0000158 {
        "-96dB".to_owned()
    } else {
        format!("{}dB", liczba_fcp(20.0 * glosnosc.log10()))
    }
}

fn kolor_fcp(hexa: Option<&Value>, domyslny: &str) -> String {
    let h = match hexa {
        Some(Value::String(s)) if super::kolor::hex_match(s) => s.clone(),
        _ => domyslny.to_owned(),
    };
    let kanal = |i: usize| -> f64 {
        h.get(i..i + 2)
            .and_then(|x| i64::from_str_radix(x, 16).ok())
            .unwrap_or(0) as f64
            / 255.0
    };
    format!(
        "{} {} {} 1",
        liczba_fcp(kanal(1)),
        liczba_fcp(kanal(3)),
        liczba_fcp(kanal(5))
    )
}

fn fcp_tempo(t: Frac) -> Option<&'static str> {
    let pary = [
        (Frac::new(24000, 1001), "2398"),
        (Frac::int(24), "24"),
        (Frac::int(25), "25"),
        (Frac::new(30000, 1001), "2997"),
        (Frac::int(30), "30"),
        (Frac::int(50), "50"),
        (Frac::new(60000, 1001), "5994"),
        (Frac::int(60), "60"),
    ];
    pary.iter().find(|(f, _)| *f == t).map(|(_, s)| *s)
}

fn fcp_rastr(w: i64, h: i64) -> Option<&'static str> {
    match (w, h) {
        (1920, 1080) => Some("1080p"),
        (1280, 720) => Some("720p"),
        (3840, 2160) => Some("3840x2160p"),
        _ => None,
    }
}

fn fcp_format(
    resources: &mut Xml,
    nr: &mut usize,
    formaty: &mut Formaty,
    tempo: Option<Frac>,
    w: Option<i64>,
    h: Option<i64>,
) -> String {
    let klucz = (tempo, w, h);
    if let Some(id) = formaty.get(&klucz) {
        return id.clone();
    }
    let id = format!("r{}", *nr);
    *nr += 1;
    formaty.insert(klucz, id.clone());
    let mut attrs: Vec<(&str, String)> = vec![("id", id.clone())];
    let mut nazwa: Option<String> = None;
    if let Some(t) = tempo {
        if let Some(tn) = fcp_tempo(t)
            && let (Some(w), Some(h)) = (w, h)
            && let Some(rn) = fcp_rastr(w, h)
        {
            nazwa = Some(format!("FFVideoFormat{rn}{tn}"));
        }
    } else {
        nazwa = Some("FFVideoFormatRateUndefined".to_owned());
    }
    if let Some(n) = nazwa {
        attrs.push(("name", n));
    }
    if let Some(t) = tempo {
        attrs.push(("frameDuration", czas_frac(Frac::int(1).div(t))));
    }
    if let (Some(w), Some(h)) = (w, h)
        && w != 0
        && h != 0
    {
        attrs.push(("width", w.to_string()));
        attrs.push(("height", h.to_string()));
    }
    resources.add(xml_attrs("format", attrs));
    id
}

fn file_uri(p: &Path) -> String {
    let mut p = p.to_path_buf();
    if p.is_relative()
        && let Ok(cwd) = std::env::current_dir()
    {
        p = cwd.join(p);
    }
    let s = tekst_sciezki(&p);
    let s = if cfg!(windows) { s.replace('\\', "/") } else { s };
    let sciezka = if cfg!(windows) && !s.starts_with('/') {
        format!("/{s}")
    } else {
        s
    };
    let mut out = String::from("file://");
    for b in sciezka.as_bytes() {
        let znak = *b as char;
        if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'.' | b'_' | b'~' | b'/') || (cfg!(windows) && *b == b':')
        {
            out.push(znak);
        } else {
            out.push_str(&format!("%{:02X}", *b));
        }
    }
    out
}

fn fcp_zasob(
    resources: &mut Xml,
    nr: &mut usize,
    zasoby_plikow: &mut HashMap<String, String>,
    formaty: &mut Formaty,
    z: &Zrodlo,
) -> String {
    let klucz = tekst_sciezki(&z.src);
    if let Some(id) = zasoby_plikow.get(&klucz) {
        return id.clone();
    }
    let id = format!("r{}", *nr);
    *nr += 1;
    zasoby_plikow.insert(klucz, id.clone());
    let r = z.tempo;
    let dl = match z.dlugosc {
        Some(d) if d != 0.0 => d,
        _ => z.uzyte,
    };
    let duration = if z.kind == "image" {
        "0s".to_owned()
    } else {
        let ceil = (dl * r.to_f64() - 1e-6).ceil() as i128;
        czas_frac(Frac::new(ceil, 1).div(r))
    };
    let mut attrs: Vec<(&str, String)> = vec![
        ("id", id.clone()),
        ("name", z.nazwa.clone()),
        ("start", "0s".to_owned()),
        ("duration", duration),
    ];
    if z.wideo {
        attrs.push(("hasVideo", "1".to_owned()));
        attrs.push((
            "format",
            fcp_format(
                resources,
                nr,
                formaty,
                if z.kind == "image" { None } else { Some(r) },
                z.w,
                z.h,
            ),
        ));
    }
    if z.audio {
        attrs.push(("hasAudio", "1".to_owned()));
        attrs.push(("audioSources", "1".to_owned()));
        attrs.push(("audioChannels", "2".to_owned()));
        attrs.push(("audioRate", "48000".to_owned()));
    }
    let mut el = xml_attrs("asset", attrs);
    el.add(xml_attrs(
        "media-rep",
        vec![("kind", "original-media".to_owned()), ("src", file_uri(&z.src))],
    ));
    resources.add(el);
    id
}

fn fcp_efekt(
    resources: &mut Xml,
    nr: &mut usize,
    efekty: &mut HashMap<String, String>,
    nazwa: &str,
    uid: &str,
) -> String {
    if let Some(id) = efekty.get(uid) {
        return id.clone();
    }
    let id = format!("r{}", *nr);
    *nr += 1;
    efekty.insert(uid.to_owned(), id.clone());
    resources.add(xml_attrs(
        "effect",
        vec![("id", id.clone()), ("name", nazwa.to_owned()), ("uid", uid.to_owned())],
    ));
    id
}

fn fcp_glosnosc(el: &mut Xml, glosnosc: f64, fi: f64, fo: f64, fps: i64) {
    let fi_k = blisko(fi * fps as f64);
    let fo_k = blisko(fo * fps as f64);
    if (glosnosc - 1.0).abs() < 1e-6 && fi_k == 0 && fo_k == 0 {
        return;
    }
    let mut v = Xml::new("adjust-volume").attr("amount", decybele(glosnosc));
    if fi_k != 0 || fo_k != 0 {
        let mut par = Xml::new("param").attr("name", "amount");
        if fi_k != 0 {
            par.add(
                Xml::new("fadeIn")
                    .attr("type", "linear")
                    .attr("duration", czas_frac(Frac::new(fi_k as i128, fps as i128))),
            );
        }
        if fo_k != 0 {
            par.add(
                Xml::new("fadeOut")
                    .attr("type", "linear")
                    .attr("duration", czas_frac(Frac::new(fo_k as i128, fps as i128))),
            );
        }
        v.add(par);
    }
    el.add(v);
}

fn fcp_kadr(el: &mut Xml, x: &ObrazEl, z: &Zrodlo, w: i64, h: i64) {
    if x.fit != "cover" {
        return;
    }
    el.add(Xml::new("adjust-conform").attr("type", "fill"));
    let zz = x.zoom;
    let sw = z.w.filter(|v| *v != 0).unwrap_or(w);
    let sh = z.h.filter(|v| *v != 0).unwrap_or(h);
    let k = (w as f64 / sw as f64).max(h as f64 / sh as f64) * zz;
    let px = (0.5 - x.fx) * (sw as f64 * k - w as f64);
    let py = (0.5 - x.fy) * (sh as f64 * k - h as f64);
    if (zz - 1.0).abs() > 1e-6 || px.abs() > 0.5 || py.abs() > 0.5 {
        el.add(
            Xml::new("adjust-transform")
                .attr(
                    "position",
                    format!(
                        "{} {}",
                        liczba_fcp(px / h as f64 * 100.0),
                        liczba_fcp(-py / h as f64 * 100.0)
                    ),
                )
                .attr("scale", format!("{} {}", liczba_fcp(zz), liczba_fcp(zz))),
        );
    }
}

fn fcp_tekst(el: &mut Xml, styl: &mut usize, tekst: &str, rozmiar: f64, kolor: Option<&Value>) {
    let sid = format!("ts{}", *styl);
    *styl += 1;
    let mut t = Xml::new("text");
    t.add(Xml::new("text-style").attr("ref", sid.clone()).text(tekst));
    el.add(t);
    let mut d = Xml::new("text-style-def").attr("id", sid);
    d.add(
        Xml::new("text-style")
            .attr("font", "Helvetica")
            .attr("fontSize", liczba_fcp(rozmiar))
            .attr("fontFace", "Bold")
            .attr("fontColor", kolor_fcp(kolor, "#FFFFFF"))
            .attr("alignment", "center"),
    );
    el.add(d);
}

fn frac_max(a: Frac, b: Frac) -> Frac {
    if a.num * b.den >= b.num * a.den { a } else { b }
}

struct SpineItem {
    xml: Xml,
    od: i64,
    do_: i64,
    start: Frac,
    zaczep: Vec<Xml>,
    znaczniki: Vec<Xml>,
}

enum OrderEntry {
    Element(usize),
    Other(Xml),
}

fn fcp_zaczep(elementy: &[Option<SpineItem>], klatka: i64, fps: i64) -> (usize, Frac) {
    let idx = elementy
        .iter()
        .position(|e| e.as_ref().is_some_and(|x| x.do_ > klatka))
        .or_else(|| elementy.iter().rposition(|e| e.is_some()))
        .unwrap_or(0);
    let item = elementy[idx].as_ref().unwrap();
    let off = item.start.add(Frac::new((klatka - item.od) as i128, fps as i128));
    (idx, off)
}

pub fn fcpxml(o: &Os) -> Result<String, BladEdycji> {
    let fps = o.fps;
    let w = o.w;
    let h = o.h;
    let kl = |n: i64| Frac::new(n as i128, fps as i128);
    let mut resources = Xml::new("resources");
    let mut nr: usize = 1;
    let mut formaty: Formaty = HashMap::new();
    let format_sekwencji = fcp_format(
        &mut resources,
        &mut nr,
        &mut formaty,
        Some(Frac::int(fps)),
        Some(w),
        Some(h),
    );
    let mut zasoby_plikow: HashMap<String, String> = HashMap::new();
    let mut efekty: HashMap<String, String> = HashMap::new();
    let mut spine = Xml::new("spine");
    let mut elementy: Vec<Option<SpineItem>> = Vec::new();
    let mut order: Vec<OrderEntry> = Vec::new();
    let mut kursor = 0i64;
    for (i, x) in o.obraz.iter().enumerate() {
        if x.od > kursor {
            let g = xml_attrs(
                "gap",
                vec![
                    ("name", "Gap".to_owned()),
                    ("offset", czas_frac(kl(kursor))),
                    ("start", czas_frac(kl(kursor))),
                    ("duration", czas_frac(kl(x.od - kursor))),
                ],
            );
            let idx = elementy.len();
            elementy.push(Some(SpineItem {
                xml: g,
                od: kursor,
                do_: x.od,
                start: kl(kursor),
                zaczep: Vec::new(),
                znaczniki: Vec::new(),
            }));
            order.push(OrderEntry::Element(idx));
        }
        let pop = if i > 0 { Some(&o.obraz[i - 1]) } else { None };
        if let Some(pop) = pop
            && let Some(tr) = &pop.przejscie
            && pop.do_ == x.od
        {
            let n = tr.kl;
            let cref = fcp_efekt(
                &mut resources,
                &mut nr,
                &mut efekty,
                "Cross Dissolve",
                "FxPlug:4731E73A-8DAC-4113-9A30-AE85B1761265",
            );
            let mut trans = xml_attrs(
                "transition",
                vec![
                    ("name", "Cross Dissolve".to_owned()),
                    ("offset", czas_frac(kl(x.od - n / 2))),
                    ("duration", czas_frac(kl(n))),
                ],
            );
            trans.add(xml_attrs(
                "filter-video",
                vec![("ref", cref), ("name", "Cross Dissolve".to_owned())],
            ));
            order.push(OrderEntry::Other(trans));
        }
        let z = &o.zrodla[x.zrodlo_idx];
        let dl = x.do_ - x.od;
        let mut start = if z.kind != "image" {
            Frac::int(blisko(x.in_ * z.tempo.to_f64())).div(z.tempo)
        } else {
            Frac::int(0)
        };
        let mut mapa: Option<Vec<(String, String)>> = None;
        if z.kind != "image" && (x.tempo - 1.0).abs() > 1e-6 {
            let s = Frac::from_f64_exact(x.tempo).limit_denominator(1000);
            let wart = start.div(s).mul(Frac::int(fps)).to_f64();
            start = Frac::new(blisko(wart) as i128, fps as i128);
            let dl_z = match z.dlugosc {
                Some(d) if d != 0.0 => d,
                _ => z.uzyte,
            };
            let inner = Frac::new((dl_z * 1000.0).ceil() as i128, 1000);
            let val = inner.div(s).mul(Frac::int(fps));
            let koniec_pliku = Frac::new(val.ceil_i128(), fps as i128);
            let ostatni = frac_max(koniec_pliku, start.add(kl(dl)));
            mapa = Some(vec![
                ("0s".to_owned(), "0s".to_owned()),
                (czas_frac(ostatni), czas_frac(ostatni.mul(s))),
            ]);
        }
        let zref = fcp_zasob(&mut resources, &mut nr, &mut zasoby_plikow, &mut formaty, z);
        let mut attrs: Vec<(&str, String)> = vec![
            ("ref", zref),
            ("offset", czas_frac(kl(x.od))),
            ("name", x.nazwa.clone()),
            ("duration", czas_frac(kl(dl))),
        ];
        if !start.is_zero() {
            attrs.push(("start", czas_frac(start)));
        }
        if z.audio && z.wideo && x.glosnosc <= 0.0 {
            attrs.push(("srcEnable", "video".to_owned()));
        }
        let tag = if z.kind == "image" { "video" } else { "asset-clip" };
        let mut el = xml_attrs(tag, attrs);
        if let Some(pary) = mapa {
            let mut tm = Xml::new("timeMap");
            for (t, v) in pary {
                tm.add(
                    Xml::new("timept")
                        .attr("time", t)
                        .attr("value", v)
                        .attr("interp", "linear"),
                );
            }
            el.add(tm);
        }
        fcp_kadr(&mut el, x, z, w, h);
        if z.audio && x.glosnosc > 0.0 {
            fcp_glosnosc(&mut el, x.glosnosc, x.fi, x.fo, fps);
        }
        let idx = elementy.len();
        elementy.push(Some(SpineItem {
            xml: el,
            od: x.od,
            do_: x.do_,
            start,
            zaczep: Vec::new(),
            znaczniki: Vec::new(),
        }));
        order.push(OrderEntry::Element(idx));
        kursor = x.do_;
    }
    if kursor < o.klatki {
        let g = xml_attrs(
            "gap",
            vec![
                ("name", "Gap".to_owned()),
                ("offset", czas_frac(kl(kursor))),
                ("start", czas_frac(kl(kursor))),
                ("duration", czas_frac(kl(o.klatki - kursor))),
            ],
        );
        let idx = elementy.len();
        elementy.push(Some(SpineItem {
            xml: g,
            od: kursor,
            do_: o.klatki,
            start: kl(kursor),
            zaczep: Vec::new(),
            znaczniki: Vec::new(),
        }));
        order.push(OrderEntry::Element(idx));
    }
    for x in &o.dzwiek {
        let (idx, off) = fcp_zaczep(&elementy, x.od, fps);
        let z = &o.zrodla[x.zrodlo_idx];
        let zref = fcp_zasob(&mut resources, &mut nr, &mut zasoby_plikow, &mut formaty, z);
        let mut attrs: Vec<(&str, String)> = vec![
            ("ref", zref),
            ("lane", format!("{}", -(x.warstwa as i64 + 1))),
            ("offset", czas_frac(off)),
            ("name", x.nazwa.clone()),
            ("duration", czas_frac(kl(x.do_ - x.od))),
        ];
        let start = Frac::int(blisko(x.in_ * z.tempo.to_f64())).div(z.tempo);
        if !start.is_zero() {
            attrs.push(("start", czas_frac(start)));
        }
        if z.wideo {
            attrs.push(("srcEnable", "audio".to_owned()));
        }
        let mut el = xml_attrs("asset-clip", attrs);
        fcp_glosnosc(&mut el, x.glosnosc, x.fi, x.fo, fps);
        if let Some(item) = elementy[idx].as_mut() {
            item.zaczep.push(el);
        }
    }
    let napisy_idx: Vec<usize> = o
        .napisy
        .iter()
        .enumerate()
        .filter(|(_, n)| n.napis)
        .map(|(i, _)| i)
        .collect();
    let tytuly_idx: Vec<usize> = o
        .napisy
        .iter()
        .enumerate()
        .filter(|(_, n)| !n.napis)
        .map(|(i, _)| i)
        .collect();
    let (warstwy_napisow, pasy_napisow) = warstwy_zakresow(
        &napisy_idx
            .iter()
            .map(|i| (o.napisy[*i].od, o.napisy[*i].do_))
            .collect::<Vec<_>>(),
    );
    let (warstwy_tytulow, _) = warstwy_zakresow(
        &tytuly_idx
            .iter()
            .map(|i| (o.napisy[*i].od, o.napisy[*i].do_))
            .collect::<Vec<_>>(),
    );
    let mut styl: usize = 1;
    let skala = w.min(h) as f64 / 1080.0;
    for (pos, i) in napisy_idx.iter().enumerate() {
        let n = &o.napisy[*i];
        let (idx, off) = fcp_zaczep(&elementy, n.od, fps);
        let mut el = xml_attrs(
            "caption",
            vec![
                ("lane", format!("{}", warstwy_napisow[pos] as i64 + 1)),
                ("offset", czas_frac(off)),
                ("name", n.tekst.chars().take(60).collect::<String>()),
                ("duration", czas_frac(kl(n.do_ - n.od))),
                ("role", "iTT?captionFormat=ITT.pl".to_owned()),
            ],
        );
        fcp_tekst(&mut el, &mut styl, &n.tekst, 58.0 * skala, n.styl.get("color"));
        if let Some(item) = elementy[idx].as_mut() {
            item.zaczep.push(el);
        }
    }
    for (pos, i) in tytuly_idx.iter().enumerate() {
        let n = &o.napisy[*i];
        let (idx, off) = fcp_zaczep(&elementy, n.od, fps);
        let tref = fcp_efekt(
            &mut resources,
            &mut nr,
            &mut efekty,
            "Basic Title",
            ".../Titles.localized/Bumper:Opener.localized/Basic Title.localized/Basic Title.moti",
        );
        let mut el = xml_attrs(
            "title",
            vec![
                ("ref", tref),
                (
                    "lane",
                    format!("{}", pasy_napisow as i64 + warstwy_tytulow[pos] as i64 + 1),
                ),
                ("offset", czas_frac(off)),
                ("name", n.tekst.chars().take(60).collect::<String>()),
                ("duration", czas_frac(kl(n.do_ - n.od))),
            ],
        );
        let rozmiar = match n.styl.get("size") {
            Some(v) if super::util::prawda(v) => super::util::float_py(v).map(|x| x * skala).unwrap_or(72.0 * skala),
            _ => 72.0 * skala,
        };
        fcp_tekst(&mut el, &mut styl, &n.tekst, rozmiar, n.styl.get("color"));
        if let Some(item) = elementy[idx].as_mut() {
            item.zaczep.push(el);
        }
    }
    let jedna = czas_frac(kl(1));
    for u in &o.uwagi {
        let (idx, off) = fcp_zaczep(&elementy, u.kl, fps);
        let marker = xml_attrs(
            "marker",
            vec![
                ("start", czas_frac(off)),
                ("duration", jedna.clone()),
                ("value", u.tekst.chars().take(200).collect::<String>()),
                ("completed", if u.zrobione { "1" } else { "0" }.to_owned()),
            ],
        );
        if let Some(item) = elementy[idx].as_mut() {
            item.znaczniki.push(marker);
        }
    }
    for r in &o.rozdzialy {
        let klatka = (r.t * fps).min(o.klatki - 1);
        let (idx, off) = fcp_zaczep(&elementy, klatka, fps);
        let marker = xml_attrs(
            "chapter-marker",
            vec![
                ("start", czas_frac(off)),
                ("duration", jedna.clone()),
                ("value", r.tytul.clone()),
                ("posterOffset", "0s".to_owned()),
            ],
        );
        if let Some(item) = elementy[idx].as_mut() {
            item.znaczniki.push(marker);
        }
    }
    for entry in order {
        match entry {
            OrderEntry::Other(x) => spine.add(x),
            OrderEntry::Element(i) => {
                if let Some(mut item) = elementy[i].take() {
                    let zaczep = std::mem::take(&mut item.zaczep);
                    for z in zaczep {
                        item.xml.add(z);
                    }
                    let znaczniki = std::mem::take(&mut item.znaczniki);
                    for z in znaczniki {
                        item.xml.add(z);
                    }
                    spine.add(item.xml);
                }
            }
        }
    }
    let mut sequence = xml_attrs(
        "sequence",
        vec![
            ("format", format_sekwencji),
            ("duration", czas_frac(kl(o.klatki))),
            ("tcStart", "0s".to_owned()),
            ("tcFormat", "NDF".to_owned()),
            ("audioLayout", "stereo".to_owned()),
            ("audioRate", "48k".to_owned()),
        ],
    );
    sequence.add(spine);
    let mut project = Xml::new("project").attr("name", o.nazwa.clone());
    project.add(sequence);
    let mut event = Xml::new("event").attr("name", o.nazwa.clone());
    event.add(project);
    let mut library = Xml::new("library");
    library.add(event);
    let mut doc = Xml::new("fcpxml").attr("version", "1.10");
    doc.add(resources);
    doc.add(library);
    xml_clean(&mut doc);
    let mut out = String::new();
    xml_write(&doc, &mut out, 0);
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE fcpxml>\n\n{out}\n"
    ))
}

// ------------------------------------------------------------------ OpenTimelineIO 0.17

fn otio_rt(wartosc: f64, tempo: f64) -> Value {
    let mut m = Map::new();
    m.insert("OTIO_SCHEMA".to_owned(), Value::String("RationalTime.1".to_owned()));
    m.insert("rate".to_owned(), fnum(tempo));
    m.insert("value".to_owned(), fnum(wartosc));
    Value::Object(m)
}

fn otio_tr(start: f64, dlugosc: f64, tempo: f64) -> Value {
    let mut m = Map::new();
    m.insert("OTIO_SCHEMA".to_owned(), Value::String("TimeRange.1".to_owned()));
    m.insert("duration".to_owned(), otio_rt(dlugosc, tempo));
    m.insert("start_time".to_owned(), otio_rt(start, tempo));
    Value::Object(m)
}

fn otio_luka(klatki: i64, fps: i64) -> Value {
    let mut m = Map::new();
    m.insert("OTIO_SCHEMA".to_owned(), Value::String("Gap.1".to_owned()));
    m.insert("metadata".to_owned(), Value::Object(Map::new()));
    m.insert("name".to_owned(), Value::String(String::new()));
    m.insert("source_range".to_owned(), otio_tr(0.0, klatki as f64, fps as f64));
    m.insert("effects".to_owned(), Value::Array(Vec::new()));
    m.insert("markers".to_owned(), Value::Array(Vec::new()));
    m.insert("enabled".to_owned(), Value::Bool(true));
    Value::Object(m)
}

fn otio_przejscie(n: i64, fps: i64) -> Value {
    let mut m = Map::new();
    m.insert("OTIO_SCHEMA".to_owned(), Value::String("Transition.1".to_owned()));
    m.insert("metadata".to_owned(), Value::Object(Map::new()));
    m.insert("name".to_owned(), Value::String("Cross Dissolve".to_owned()));
    m.insert("transition_type".to_owned(), Value::String("SMPTE_Dissolve".to_owned()));
    m.insert("in_offset".to_owned(), otio_rt((n / 2) as f64, fps as f64));
    m.insert("out_offset".to_owned(), otio_rt((n - n / 2) as f64, fps as f64));
    Value::Object(m)
}

fn otio_sciezka(nazwa: &str, rodzaj: &str, dzieci: Vec<Value>) -> Value {
    let mut m = Map::new();
    m.insert("OTIO_SCHEMA".to_owned(), Value::String("Track.1".to_owned()));
    m.insert("metadata".to_owned(), Value::Object(Map::new()));
    m.insert("name".to_owned(), Value::String(nazwa.to_owned()));
    m.insert("source_range".to_owned(), Value::Null);
    m.insert("effects".to_owned(), Value::Array(Vec::new()));
    m.insert("markers".to_owned(), Value::Array(Vec::new()));
    m.insert("enabled".to_owned(), Value::Bool(true));
    m.insert("children".to_owned(), Value::Array(dzieci));
    m.insert("kind".to_owned(), Value::String(rodzaj.to_owned()));
    Value::Object(m)
}

struct DoOtio<'a> {
    nazwa: &'a str,
    z: &'a Zrodlo,
    in_: f64,
    od: i64,
    do_: i64,
    tempo: f64,
    glosnosc: Liczba,
    fi: Liczba,
    fo: Liczba,
    fit: &'a str,
    fx: Liczba,
    fy: Liczba,
    zoom: Liczba,
    kolor: Option<&'a Value>,
    id: &'a Value,
}

fn otio_klip(k: &DoOtio, fps: i64, dzwiek: bool) -> Value {
    let z = k.z;
    let mut start = k.in_ * fps as f64;
    if z.tempo == Frac::int(fps) && (k.tempo - 1.0).abs() < 1e-6 {
        start = blisko(start) as f64;
    }
    let mut efekty: Vec<Value> = Vec::new();
    if (k.tempo - 1.0).abs() > 1e-6 {
        let mut e = Map::new();
        e.insert("OTIO_SCHEMA".to_owned(), Value::String("LinearTimeWarp.1".to_owned()));
        e.insert("metadata".to_owned(), Value::Object(Map::new()));
        e.insert("name".to_owned(), Value::String("tempo".to_owned()));
        e.insert("effect_name".to_owned(), Value::String("LinearTimeWarp".to_owned()));
        e.insert("time_scalar".to_owned(), fnum(k.tempo));
        efekty.push(Value::Object(e));
    }
    let dostepne = if z.kind == "image" {
        Value::Null
    } else {
        let dl = match z.dlugosc {
            Some(d) if d != 0.0 => d,
            _ => z.uzyte,
        };
        otio_tr(0.0, py_round(dl * fps as f64, 6), fps as f64)
    };
    let mut meta = Map::new();
    meta.insert("glosnosc".to_owned(), k.glosnosc.wartosc());
    meta.insert("narastanie".to_owned(), k.fi.wartosc());
    meta.insert("wyciszanie".to_owned(), k.fo.wartosc());
    if !dzwiek {
        let mut kadr = Map::new();
        kadr.insert("fit".to_owned(), Value::String(k.fit.to_owned()));
        kadr.insert("fx".to_owned(), k.fx.wartosc());
        kadr.insert("fy".to_owned(), k.fy.wartosc());
        kadr.insert("zoom".to_owned(), k.zoom.wartosc());
        meta.insert("kadr".to_owned(), Value::Object(kadr));
        if let Some(kolor) = k.kolor {
            meta.insert("kolor".to_owned(), kolor.clone());
        }
    }
    if super::util::prawda(k.id) {
        meta.insert("id".to_owned(), k.id.clone());
    }
    let mut jmeta = Map::new();
    jmeta.insert("jarvo".to_owned(), Value::Object(meta));
    let mut media = Map::new();
    media.insert(
        "OTIO_SCHEMA".to_owned(),
        Value::String("ExternalReference.1".to_owned()),
    );
    media.insert("metadata".to_owned(), Value::Object(Map::new()));
    media.insert("name".to_owned(), Value::String(z.nazwa.clone()));
    media.insert("available_range".to_owned(), dostepne);
    media.insert("available_image_bounds".to_owned(), Value::Null);
    media.insert("target_url".to_owned(), Value::String(file_uri(&z.src)));
    let mut refs = Map::new();
    refs.insert("DEFAULT_MEDIA".to_owned(), Value::Object(media));
    let mut m = Map::new();
    m.insert("OTIO_SCHEMA".to_owned(), Value::String("Clip.2".to_owned()));
    m.insert("metadata".to_owned(), Value::Object(jmeta));
    m.insert("name".to_owned(), Value::String(k.nazwa.to_owned()));
    m.insert(
        "source_range".to_owned(),
        otio_tr(
            if z.kind == "image" { 0.0 } else { start },
            (k.do_ - k.od) as f64,
            fps as f64,
        ),
    );
    m.insert("effects".to_owned(), Value::Array(efekty));
    m.insert("markers".to_owned(), Value::Array(Vec::new()));
    m.insert("enabled".to_owned(), Value::Bool(true));
    m.insert("media_references".to_owned(), Value::Object(refs));
    m.insert(
        "active_media_reference_key".to_owned(),
        Value::String("DEFAULT_MEDIA".to_owned()),
    );
    Value::Object(m)
}

fn otio_znacznik(nazwa: &str, od: i64, dl: i64, kolor: &str, meta: Value) -> Value {
    let mut jmeta = Map::new();
    jmeta.insert("jarvo".to_owned(), meta);
    let mut m = Map::new();
    m.insert("OTIO_SCHEMA".to_owned(), Value::String("Marker.2".to_owned()));
    m.insert("metadata".to_owned(), Value::Object(jmeta));
    m.insert("name".to_owned(), Value::String(nazwa.to_owned()));
    m.insert("comment".to_owned(), Value::String(String::new()));
    m.insert("color".to_owned(), Value::String(kolor.to_owned()));
    m.insert("marked_range".to_owned(), otio_tr(od as f64, dl.max(1) as f64, 0.0));
    // tempo nadpisywane przez wywołującego (fps)
    Value::Object(m)
}

fn otio_znacznik_fps(nazwa: &str, od: i64, dl: i64, kolor: &str, meta: Value, fps: i64) -> Value {
    let mut v = otio_znacznik(nazwa, od, dl, kolor, meta);
    if let Some(m) = v.as_object_mut() {
        m.insert(
            "marked_range".to_owned(),
            otio_tr(od as f64, dl.max(1) as f64, fps as f64),
        );
    }
    v
}

pub fn otio(o: &Os) -> Value {
    let fps = o.fps;
    let mut v1: Vec<Value> = Vec::new();
    let mut a1: Vec<Value> = Vec::new();
    let mut kursor = 0i64;
    for (i, x) in o.obraz.iter().enumerate() {
        if x.od > kursor {
            v1.push(otio_luka(x.od - kursor, fps));
            a1.push(otio_luka(x.od - kursor, fps));
        }
        let pop = if i > 0 { Some(&o.obraz[i - 1]) } else { None };
        let z = &o.zrodla[x.zrodlo_idx];
        let slychac = z.audio && x.glosnosc > 0.0;
        if let Some(pop) = pop
            && let Some(tr) = &pop.przejscie
            && pop.do_ == x.od
        {
            v1.push(otio_przejscie(tr.kl, fps));
            let ostatni_klip = a1.last().and_then(|c| c.get("OTIO_SCHEMA")).and_then(Value::as_str) == Some("Clip.2");
            if slychac && ostatni_klip {
                a1.push(otio_przejscie(tr.kl, fps));
            }
        }
        let do_otio = DoOtio {
            nazwa: &x.nazwa,
            z,
            in_: x.in_,
            od: x.od,
            do_: x.do_,
            tempo: x.tempo,
            glosnosc: x.glosnosc_l,
            fi: x.fi_l,
            fo: x.fo_l,
            fit: &x.fit,
            fx: x.fx_l,
            fy: x.fy_l,
            zoom: x.zoom_l,
            kolor: x.kolor.as_ref(),
            id: &x.id,
        };
        v1.push(otio_klip(&do_otio, fps, false));
        if slychac {
            a1.push(otio_klip(&do_otio, fps, true));
        } else {
            a1.push(otio_luka(x.do_ - x.od, fps));
        }
        kursor = x.do_;
    }
    let mut sciezki: Vec<Value> = vec![otio_sciezka("V1", "Video", v1)];
    if a1
        .iter()
        .any(|c| c.get("OTIO_SCHEMA").and_then(Value::as_str) == Some("Clip.2"))
    {
        sciezki.push(otio_sciezka("A1 dźwięk obrazu", "Audio", a1));
    }
    for k in 0..o.pasy_audio {
        let mut dzieci: Vec<Value> = Vec::new();
        let mut kursor = 0i64;
        let mut el: Vec<&DzwiekEl> = o.dzwiek.iter().filter(|x| x.warstwa == k).collect();
        el.sort_by_key(|x| x.od);
        for x in el {
            if x.od > kursor {
                dzieci.push(otio_luka(x.od - kursor, fps));
            }
            let z = &o.zrodla[x.zrodlo_idx];
            let do_otio = DoOtio {
                nazwa: &x.nazwa,
                z,
                in_: x.in_,
                od: x.od,
                do_: x.do_,
                tempo: 1.0,
                glosnosc: x.glosnosc_l,
                fi: x.fi_l,
                fo: x.fo_l,
                fit: "contain",
                fx: Liczba::Float(0.5),
                fy: Liczba::Float(0.5),
                zoom: Liczba::Float(1.0),
                kolor: None,
                id: &x.id,
            };
            dzieci.push(otio_klip(&do_otio, fps, true));
            kursor = x.do_;
        }
        let nazwa = format!("A{}", sciezki.len());
        sciezki.push(otio_sciezka(&nazwa, "Audio", dzieci));
    }
    let mut znaczniki: Vec<Value> = Vec::new();
    for u in &o.uwagi {
        let mut meta = Map::new();
        meta.insert("uwaga".to_owned(), Value::Bool(true));
        znaczniki.push(otio_znacznik_fps(
            &u.tekst.chars().take(200).collect::<String>(),
            u.kl,
            1,
            if u.zrobione { "GREEN" } else { "RED" },
            Value::Object(meta),
            fps,
        ));
    }
    for r in &o.rozdzialy {
        let mut meta = Map::new();
        meta.insert("rozdzial".to_owned(), Value::Bool(true));
        znaczniki.push(otio_znacznik_fps(
            &r.tytul,
            (r.t * fps).min(o.klatki - 1),
            1,
            "BLUE",
            Value::Object(meta),
            fps,
        ));
    }
    for n in &o.napisy {
        let mut meta = Map::new();
        meta.insert(if n.napis { "napis" } else { "tekst" }.to_owned(), Value::Bool(true));
        znaczniki.push(otio_znacznik_fps(
            &n.tekst,
            n.od,
            n.do_ - n.od,
            if n.napis { "YELLOW" } else { "CYAN" },
            Value::Object(meta),
            fps,
        ));
    }
    let mut jmeta = Map::new();
    jmeta.insert("w".to_owned(), Value::from(o.w));
    jmeta.insert("h".to_owned(), Value::from(o.h));
    jmeta.insert("fps".to_owned(), Value::from(fps));
    let mut meta = Map::new();
    meta.insert("jarvo".to_owned(), Value::Object(jmeta));
    let mut tracks = Map::new();
    tracks.insert("OTIO_SCHEMA".to_owned(), Value::String("Stack.1".to_owned()));
    tracks.insert("metadata".to_owned(), Value::Object(Map::new()));
    tracks.insert("name".to_owned(), Value::String("tracks".to_owned()));
    tracks.insert("source_range".to_owned(), Value::Null);
    tracks.insert("effects".to_owned(), Value::Array(Vec::new()));
    tracks.insert("markers".to_owned(), Value::Array(znaczniki));
    tracks.insert("enabled".to_owned(), Value::Bool(true));
    tracks.insert("children".to_owned(), Value::Array(sciezki));
    let mut m = Map::new();
    m.insert("OTIO_SCHEMA".to_owned(), Value::String("Timeline.1".to_owned()));
    m.insert("metadata".to_owned(), Value::Object(meta));
    m.insert("name".to_owned(), Value::String(o.nazwa.clone()));
    m.insert("global_start_time".to_owned(), otio_rt(0.0, fps as f64));
    m.insert("tracks".to_owned(), Value::Object(tracks));
    Value::Object(m)
}

// ------------------------------------------------------------------ SRT, VTT

fn linie_napisow(o: &Os) -> Vec<&Napis> {
    let cap: Vec<&Napis> = o.napisy.iter().filter(|n| n.napis).collect();
    if cap.is_empty() { o.napisy.iter().collect() } else { cap }
}

fn znacznik_czasu(klatka: i64, fps: i64, sep: &str) -> String {
    let ms = py_round_int(klatka as f64 * 1000.0 / fps as f64);
    format!(
        "{:02}:{:02}:{:02}{sep}{:03}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        ms % 1000
    )
}

pub fn srt(o: &Os) -> String {
    let mut out = String::new();
    for (i, n) in linie_napisow(o).into_iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            znacznik_czasu(n.od, o.fps, ","),
            znacznik_czasu(n.do_, o.fps, ","),
            n.tekst.replace("-->", "→")
        ));
    }
    out
}

pub fn vtt(o: &Os) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for n in linie_napisow(o) {
        let tekst = n.tekst.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        out.push_str(&format!(
            "{} --> {}\n{}\n\n",
            znacznik_czasu(n.od, o.fps, "."),
            znacznik_czasu(n.do_, o.fps, "."),
            tekst
        ));
    }
    out
}

// ------------------------------------------------------------------ zapis i folder przekazania

pub fn tresc(o: &Os, fmt: &str) -> Result<String, BladEdycji> {
    match fmt {
        "fcpxml" => fcpxml(o),
        "otio" => Ok(format!("{}\n", dumps(&otio(o), false, false, Some(2)))),
        "srt" => Ok(srt(o)),
        "vtt" => Ok(vtt(o)),
        "rozdzialy" => Ok(rozdzialy_tekst(o)),
        _ => Err(BladEdycji::Wartosc(format!(
            "Nieznany format: {fmt} (jest: fcpxml, otio, srt, vtt, rozdzialy)"
        ))),
    }
}

pub fn zapisz(o: &Os, fmt: &str, cel: &Path) -> Result<PathBuf, BladEdycji> {
    if let Some(rodzic) = cel.parent()
        && !rodzic.as_os_str().is_empty()
    {
        fs::create_dir_all(rodzic).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
    }
    let tekst = tresc(o, fmt)?;
    let nazwa = jarvo_fundament::sciezka::nazwa_path(cel);
    let tmp = super::util::with_name_py(cel, &format!(".{nazwa}.{}.{}.part", std::process::id(), losowy_hex(4)));
    fs::write(&tmp, tekst.as_bytes()).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        BladEdycji::Wewnetrzny(e.to_string())
    })?;
    if let Err(e) = jarvo_wideo::edytor::zamien(&tmp, cel) {
        let _ = fs::remove_file(&tmp);
        return Err(BladEdycji::Wewnetrzny(e.to_string()));
    }
    Ok(cel.to_path_buf())
}

fn copy2(src: &Path, dst: &Path) -> Result<(), BladEdycji> {
    fs::copy(src, dst).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
    let meta = fs::metadata(src).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
    let f = fs::OpenOptions::new()
        .write(true)
        .open(dst)
        .map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
    let mut czasy = fs::FileTimes::new();
    if let Ok(m) = meta.modified() {
        czasy = czasy.set_modified(m);
    }
    if let Ok(a) = meta.accessed() {
        czasy = czasy.set_accessed(a);
    }
    f.set_times(czasy).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
    Ok(())
}

fn z_kopiami(o: &Os, media: &Path) -> Result<Os, BladEdycji> {
    fs::create_dir_all(media).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
    let mut nazwy: HashSet<String> = HashSet::new();
    let mut nowe_zrodla: Vec<Zrodlo> = Vec::new();
    for z in &o.zrodla {
        let mut nazwa = z.nazwa.clone();
        let mut k = 1;
        while nazwy.contains(&nazwa.to_lowercase()) {
            k += 1;
            nazwa = format!("{k}-{}", z.nazwa);
        }
        nazwy.insert(nazwa.to_lowercase());
        let cel = media.join(&nazwa);
        let sz = fs::metadata(&z.src).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
        let sc = if cel.is_file() { fs::metadata(&cel).ok() } else { None };
        let taka_sama = sc
            .as_ref()
            .is_some_and(|sc| sc.len() == sz.len() && super::util::mtime_ns(sc) == super::util::mtime_ns(&sz));
        if !taka_sama {
            let _ = fs::remove_file(&cel);
            if fs::hard_link(&z.src, &cel).is_err() {
                copy2(&z.src, &cel)?;
            }
        }
        let mut nz = z.clone();
        nz.src = cel;
        nowe_zrodla.push(nz);
    }
    let mut out = o.clone();
    out.zrodla = nowe_zrodla;
    Ok(out)
}

pub fn notatka(o: &Os, pliki: &[String], kopie: bool, luty: &[String]) -> String {
    let total = py_round_int(o.dlugosc);
    let m = total / 60;
    let s = total % 60;
    let mut linie: Vec<String> = vec![
        format!(
            "Przekazanie montażu „{}”: {}×{}, {} kl./s, {m}:{s:02}, {}, {} dźwięku, {}.",
            o.nazwa,
            o.w,
            o.h,
            o.fps,
            ile(o.obraz.len(), "klip", "klipy", "klipów"),
            ile(o.dzwiek.len(), "element", "elementy", "elementów"),
            ile(
                o.napisy.len(),
                "napis lub tekst",
                "napisy i teksty",
                "napisów i tekstów"
            )
        ),
        String::new(),
        "Pliki".to_owned(),
    ];
    let opis: [(&str, &str); 5] = [
        (
            ".fcpxml",
            "DaVinci Resolve (File › Import › Timeline) i Final Cut Pro (File › Import › XML)",
        ),
        (
            ".otio",
            "DaVinci Resolve, Premiere Pro (File › Import) i inne programy z OpenTimelineIO",
        ),
        (".srt", "napisy (Resolve: File › Import › Subtitle, Premiere: Captions)"),
        (".vtt", "napisy WebVTT (strony, YouTube)"),
        (".rozdzialy.txt", "rozdziały do opisu filmu na YouTube"),
    ];
    for p in pliki {
        let klucz = opis.iter().find(|(k, _)| p.ends_with(*k));
        if let Some((_, tekst)) = klucz {
            linie.push(format!("- {p}: {tekst}"));
        } else {
            linie.push(format!("- {p}"));
        }
    }
    if !luty.is_empty() {
        for x in luty {
            linie.push(format!("- {x}"));
        }
    }
    linie.push(if kopie {
        "- media/: kopie materiału, do których odwołują się osie".to_owned()
    } else {
        "- media zostają w swoich katalogach (lista niżej); przenosząc folder, użyj Relink w programie".to_owned()
    });
    linie.push(String::new());
    linie.push(
        "Przechodzi 1:1: cięcia co do klatki, tempo klipów, kolejność i przejścia (cross dissolve), głośność i zaniki dźwięku (FCPXML), ścieżki audio w osobnych pasach, napisy z czasami, uwagi jako znaczniki, rozdziały YouTube."
            .to_owned(),
    );
    linie.push(String::new());
    linie.push("Nie przechodzi 1:1".to_owned());
    let mut braki = o.braki.clone();
    let zmiany = o
        .obraz
        .iter()
        .map(|x| (x.glosnosc, x.fi, x.fo))
        .chain(o.dzwiek.iter().map(|x| (x.glosnosc, x.fi, x.fo)))
        .any(|(g, fi, fo)| (g - 1.0).abs() > 1e-6 || fi != 0.0 || fo != 0.0);
    if zmiany {
        braki.push(
            "OTIO zapisuje głośność, zaniki i kadr tylko w metadata.jarvo (programy ich nie czytają); z nimi przenosi FCPXML."
                .to_owned(),
        );
    }
    if let Some(ost) = ostrzezenie_rozdzialow(o) {
        braki.push(ost);
    }
    if braki.is_empty() {
        linie.push("- nic".to_owned());
    } else {
        for b in braki {
            linie.push(format!("- {b}"));
        }
    }
    linie.push(String::new());
    linie.push("Media".to_owned());
    for z in &o.zrodla {
        linie.push(format!("- {}", tekst_sciezki(&z.src)));
    }
    format!("{}\n", linie.join("\n"))
}

pub fn folder_przekazania(o: &Os, katalog: &Path, kopie: bool) -> Result<Vec<String>, BladEdycji> {
    fs::create_dir_all(katalog).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
    let o = if kopie {
        z_kopiami(o, &katalog.join("media"))?
    } else {
        o.clone()
    };
    let mut pliki: Vec<String> = Vec::new();
    for fmt in FORMATY {
        if (fmt == "srt" || fmt == "vtt") && o.napisy.is_empty() {
            continue;
        }
        let nazwa = format!("{}{}", o.nazwa, rozszerzenie(fmt));
        let cel = katalog.join(&nazwa);
        zapisz(&o, fmt, &cel)?;
        pliki.push(nazwa);
    }
    let mut luty: Vec<String> = Vec::new();
    let mut klucze: HashMap<String, Option<String>> = HashMap::new();
    for x in &o.obraz {
        let Some(kolor) = &x.kolor else {
            continue;
        };
        let klucz = dumps(kolor, true, true, None);
        if !klucze.contains_key(&klucz) {
            let p = super::kolor::kolor_lut_plik(kolor).map_err(BladEdycji::Wartosc)?;
            klucze.insert(klucz.clone(), None);
            if let Some(p) = p {
                let count = klucze.values().filter(|v| v.is_some()).count() + 1;
                let rel = format!("lut/kolor-{count}.cube");
                let cel = katalog.join("lut").join(format!("kolor-{count}.cube"));
                if let Some(rodzic) = cel.parent() {
                    fs::create_dir_all(rodzic).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
                }
                fs::copy(&p, &cel).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
                klucze.insert(klucz.clone(), Some(rel));
            }
        }
        if let Some(Some(rel)) = klucze.get(&klucz) {
            luty.push(format!(
                "{rel}: kolor {} (Resolve: strona Color, LUT; Premiere: Lumetri › Creative)",
                x.nr
            ));
        }
    }
    let mut luty_pliki: Vec<String> = klucze.values().filter_map(|v| v.clone()).collect();
    luty_pliki.sort();
    let mut nowe = pliki.clone();
    nowe.extend(luty_pliki);
    let mut stare: Vec<PathBuf> = Vec::new();
    for fmt in FORMATY {
        stare.push(katalog.join(format!("{}{}", o.nazwa, rozszerzenie(fmt))));
    }
    let lut_dir = katalog.join("lut");
    if let Ok(entries) = fs::read_dir(&lut_dir) {
        for e in entries.flatten() {
            let nazwa = e.file_name().to_string_lossy().into_owned();
            if nazwa.starts_with("kolor-") && nazwa.ends_with(".cube") {
                stare.push(e.path());
            }
        }
    }
    for p in stare {
        if p.is_file() {
            let rel = p.strip_prefix(katalog).map(as_posix).unwrap_or_default();
            if !nowe.contains(&rel) {
                fs::remove_file(&p).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
            }
        }
    }
    let notatka_tekst = notatka(&o, &pliki, kopie, &luty);
    fs::write(katalog.join("NOTATKA.txt"), notatka_tekst.as_bytes())
        .map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
    let n_pliki = pliki.len();
    let mut out = pliki;
    out.push("NOTATKA.txt".to_owned());
    out.extend(nowe[n_pliki..].iter().cloned());
    Ok(out)
}
