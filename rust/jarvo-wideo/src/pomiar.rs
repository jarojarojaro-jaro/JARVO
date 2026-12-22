//! `pomiar.py`: pomiar animacji HTML z DOM i klatek (dla `html_wideo.py pomiar` i `aktualny`) — twarde
//! ustalenia przed renderem. Port 1:1 bez Pythona i PyO3. Klatki JPEG/PNG z bajtów są dekodowane natywnie:
//! PNG własnym dekoderem (zlib z `flate2`), JPEG przez `ffmpeg -f image2pipe -vcodec mjpeg`; skalowanie do
//! miniatur 96 px robi bicubic jak Pillow (domyślny filtr `Image.resize`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json as fjson;
use jarvo_fundament::system;

use crate::bledy::{BladSkryptu, traceback};
use crate::edytor;
use crate::wideo_lib;

pub const STATYKA_PROG: f64 = 0.06;
pub const CZERN_PROG: f64 = 0.035;
pub const OBIEKT_PUSTY: f64 = 0.15;
pub const SPOKOJ: f64 = 0.006;
pub const NOWE_UJECIE: f64 = 0.25;
pub const UDERZENIE: f64 = 0.4;
pub const ODDECH: f64 = 0.8;
pub const PRZEJSCIE: f64 = 1.2;
pub const NA_SOBIE: f64 = 0.3;
pub const TRWALE: f64 = 0.3;
pub const LEKTOR_OBOK: [&str; 4] = ["os_czasu.json", "*.slowa.json", "*.srt", "lektor*.wav"];
pub const KAWALEK_SLOW: usize = 5;
pub const KAWALEK_PRZERWA: f64 = 0.35;
pub const NARAZ_SLOW: usize = 10;
pub const NARAZ_Z_UI: usize = 14;
pub const SLOW_NA_5S: usize = 10;
pub const TEKST_UDZIAL: f64 = 0.8;
pub const PRZERWA_OD_TEKSTU: f64 = 1.5;
pub const TEKST_PREDKOSC: i64 = 1200;
pub const GENERYCZNE: [&str; 17] = [
    "serif",
    "sans-serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "ui-serif",
    "ui-sans-serif",
    "ui-monospace",
    "ui-rounded",
    "emoji",
    "math",
    "fangsong",
    "inherit",
    "initial",
    "-apple-system",
    "blinkmacsystemfont",
];
pub const POMIN_W_ODCISKU: [&str; 6] = ["out", "node_modules", ".git", "__pycache__", "klatki", "render"];
pub const WYJSCIA_EXT: [&str; 5] = [".mp4", ".mov", ".webm", ".gif", ".mkv"];
pub const LICZBA_WIDOCZNA: f64 = 0.5;

/// Sonda w przeglądarce: bloki tekstu, widoczna część, granice glifów, krycie, kolor, cień/obrys, rozmiar, krój.
pub const SONDA_JS: &str = r#"() => {
  const W = innerWidth, H = innerHeight;
  const ids = window.__jarvoPomiar || (window.__jarvoPomiar = { m: new WeakMap(), n: 0 });
  const blocks = new Map();
  const opac = (el) => { let o = 1; for (let e = el; e && e.nodeType === 1; e = e.parentElement) {
    const s = getComputedStyle(e); if (s.display === "none" || s.visibility === "hidden") return 0; o *= parseFloat(s.opacity || "1"); } return o; };
  const blockOf = (el) => { for (let e = el; e && e !== document.body; e = e.parentElement) {
    const d = getComputedStyle(e).display; if (!/^inline/.test(d) && d !== "contents") return e; } return document.body; };
  // okno przycinające: część wspólna przodków z overflow ≠ visible, mniejszych niż kadr (kadr przycina sam: poza kadrem)
  const clips = new Map();
  const clipOf = (el) => { if (clips.has(el)) return clips.get(el);
    let c = null;
    for (let e = el; e && e !== document.body && e !== document.documentElement; e = e.parentElement) {
      const s = getComputedStyle(e), ox = s.overflowX !== "visible", oy = s.overflowY !== "visible";
      if (!ox && !oy) continue;
      const r = e.getBoundingClientRect();
      if (r.left <= 0 && r.top <= 0 && r.right >= W && r.bottom >= H) continue;
      const q = { l: ox ? r.left : -1e9, t: oy ? r.top : -1e9, r: ox ? r.right : 1e9, b: oy ? r.bottom : 1e9 };
      c = c ? { l: Math.max(c.l, q.l), t: Math.max(c.t, q.t), r: Math.min(c.r, q.r), b: Math.min(c.b, q.b) } : q;
    }
    clips.set(el, c); return c; };
  const przytnij = (q, c) => { if (!c) return q;
    const l = Math.max(q.left, c.l), t = Math.max(q.top, c.t), r = Math.min(q.right, c.r), b = Math.min(q.bottom, c.b);
    return { left: l, top: t, right: r, bottom: b, width: r - l, height: b - t }; };
  const tw = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let n = tw.nextNode(); n; n = tw.nextNode()) {
    const txt = n.nodeValue.replace(/\s+/g, " ");
    if (!n.parentElement || /^(SCRIPT|STYLE|NOSCRIPT|TEMPLATE)$/.test(n.parentElement.tagName)) continue;
    if (!txt.trim()) {                     // spacja między słowami w osobnych spanach (typografia słowo po słowie)
      const x = blocks.get(ids.m.get(blockOf(n.parentElement)));
      if (x && txt) { if (!x.full.endsWith(" ")) x.full += " "; if (x.seen && !x.seen.endsWith(" ")) x.seen += " "; }
      continue;
    }
    const b = blockOf(n.parentElement);
    if (!ids.m.has(b)) ids.m.set(b, ++ids.n);
    const id = ids.m.get(b);
    const r = document.createRange(); r.selectNodeContents(n);
    const okno = clipOf(n.parentElement);
    let ciety = false;
    const rects = [];
    for (const q0 of r.getClientRects()) {
      if (q0.width <= 0.5 || q0.height <= 0.5) continue;
      const q = przytnij(q0, okno);
      if (q.width < q0.width - 0.5 || q.height < q0.height - 0.5) ciety = true;
      if (q.width >= q0.width * 0.5 && q.height >= q0.height * 0.5) rects.push(q);   // ucięty o ponad połowę: nieczytelny
    }
    const a = opac(n.parentElement);
    let x = blocks.get(id);
    if (!x) { const s = getComputedStyle(n.parentElement);
      x = { id, full: "", seen: "", a: 0, x0: 1e9, y0: 1e9, x1: -1e9, y1: -1e9, color: s.color, size: parseFloat(s.fontSize),
            weight: parseInt(s.fontWeight, 10) || 400, family: s.fontFamily, shadow: s.textShadow !== "none" ? s.textShadow : "",
            stroke: parseFloat(s.webkitTextStrokeWidth || "0") > 0 ? s.webkitTextStrokeColor : "",
            ui: !!n.parentElement.closest("[data-ui]") };
      blocks.set(id, x); }
    x.full += txt;
    if (ciety) x.okno = true;
    if (a >= 0.5 && rects.length) {
      x.seen += txt; x.a = Math.max(x.a, a);
      for (const q of rects) { x.x0 = Math.min(x.x0, q.left); x.y0 = Math.min(x.y0, q.top); x.x1 = Math.max(x.x1, q.right); x.y1 = Math.max(x.y1, q.bottom); }
    }
  }
  const teksty = [...blocks.values()].filter((x) => x.seen.trim()).map((x) => ({ ...x, full: x.full.trim(), seen: x.seen.trim() }));
  // tekst rysowany na kanwie/WebGL: animacja podaje go sama (kontrakt HTML, window.__teksty)
  if (typeof window.__teksty === "function") {
    try {
      for (const q of (window.__teksty() || [])) {
        if (!q || !String(q.tekst || "").trim() || !(q.w > 0) || !(q.h > 0)) continue;
        const full = String(q.tekst).trim();
        teksty.push({ id: "c:" + (q.id || full), full, seen: String(q.widoczny ?? full).trim(), a: q.krycie ?? 1,
          x0: q.x, y0: q.y, x1: q.x + q.w, y1: q.y + q.h, color: q.kolor || "rgb(255, 255, 255)", size: q.rozmiar || 40,
          weight: q.waga || 700, family: q.font || "system-ui", shadow: q.cien || "", stroke: q.obrys || "", ui: !!q.ui });
      }
    } catch (e) { /* błąd w __teksty nie zatrzymuje pomiaru; zobaczy go blad_js w konsoli */ }
  }
  return { W, H, teksty };
}"#;

/// Krój dostępny? Szerokość próbki w kroju z rezerwą A i B; ta sama co samej rezerwy = przeglądarka go nie ma.
pub const CZCIONKI_JS: &str = r#"(rodziny) => {
  const c = document.createElement("canvas").getContext("2d"), probka = "Zażółć gęślą jaźń 0123 WMwmil";
  const w = (f) => { c.font = `48px ${f}`; return c.measureText(probka).width; };
  const bledne = [...(document.fonts || [])].filter((f) => f.status === "error").map((f) => f.family.replace(/["']/g, ""));
  return { brak: rodziny.filter((r) => w(`"${r}", monospace`) === w("monospace") && w(`"${r}", serif`) === w("serif")), bledne };
}"#;

pub type Kolor = (f64, f64, f64, f64);
pub type Prostokat = (f64, f64, f64, f64);

/// Identyfikator tekstu z sondy: liczba z DOM albo napis (np. `c:...` z `__teksty`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum IdTekstu {
    Liczba(i64),
    Tekst(String),
}

impl IdTekstu {
    pub fn z_value(v: &Value) -> Option<Self> {
        match v {
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Some(IdTekstu::Liczba(i))
                } else if let Some(u) = n.as_u64() {
                    Some(IdTekstu::Liczba(u as i64))
                } else {
                    Some(IdTekstu::Tekst(fjson::tekst_pythona(v)))
                }
            }
            Value::String(s) => Some(IdTekstu::Tekst(s.clone())),
            _ => Some(IdTekstu::Tekst(fjson::tekst_pythona(v))),
        }
    }
}

/// Tło pod tekstem zmierzone na klatce (kolor RGB i chwila).
#[derive(Clone, Debug)]
pub struct Tlo {
    pub kolor: [f64; 3],
    pub chwila: f64,
}

/// Zdekodowany obraz RGB (8 bit na kanał).
#[derive(Clone, Debug)]
pub struct ObrazRgb {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

pub static SLOWO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\w\d]+(?:[-'’.,][\w\d]+)*").expect("regex słowa"));
static RE_SLOWA_CZYTANIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\w\d]+(?:[-'’][\w\d]+)*").expect("regex czas czytania"));
static RE_BIALE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("regex białych"));
static RE_HEX_CSS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\s*#([0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})\s*\z").expect("regex hex css"));
static RE_RGB_CSS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:\s*[,/]\s*([\d.]+%?))?").expect("regex rgb css")
});

fn f64_value(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn pole_f64(x: &Value, klucz: &str) -> Option<f64> {
    match x.get(klucz) {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn pole_f64_wymagane(x: &Value, klucz: &str) -> f64 {
    pole_f64(x, klucz).unwrap_or(0.0)
}

fn pole_tekst(x: &Value, klucz: &str) -> String {
    x.get(klucz).and_then(Value::as_str).unwrap_or("").to_owned()
}

fn pole_prawda(x: &Value, klucz: &str) -> bool {
    x.get(klucz).is_some_and(fjson::prawdziwa)
}

fn teksty_p(probka: &Value) -> &[Value] {
    match probka.get("teksty") {
        Some(Value::Array(a)) => a.as_slice(),
        _ => &[],
    }
}

fn id_tekstu(x: &Value) -> IdTekstu {
    x.get("id")
        .and_then(IdTekstu::z_value)
        .unwrap_or_else(|| IdTekstu::Tekst(String::new()))
}

fn id_tekstu_tekst(v: Option<&Value>) -> String {
    v.map(fjson::tekst_pythona).unwrap_or_else(|| "None".to_owned())
}

fn skroc(tekst: &str, maks: usize) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    if znaki.len() <= maks {
        tekst.to_owned()
    } else {
        let mut s: String = znaki_bierz(&znaki, maks.saturating_sub(3));
        s.push('…');
        s
    }
}

fn znaki_bierz(znaki: &[char], ile: usize) -> String {
    znaki.iter().take(ile).collect()
}

fn mediana_f64(xs: &mut [f64]) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    xs.sort_by(|a, b| a.total_cmp(b));
    let n = xs.len();
    (xs[n / 2] + xs[(n - 1) / 2]) / 2.0
}

fn procent0(x: f64) -> String {
    format!("{}%", edytor::zaokraglij_do_int(x * 100.0))
}

// ---------------------------------------------------------------- czyste funkcje

pub fn czas_czytania(tekst: &str, jezyk: &str) -> f64 {
    let slowa = RE_SLOWA_CZYTANIE.find_iter(tekst).count();
    if slowa == 0 {
        return 0.0;
    }
    let tempo = if jezyk.starts_with("en") { 3.3 } else { 3.0 };
    let minimum: f64 = if slowa == 1 { 0.5 } else { 0.8 };
    edytor::zaokraglij(minimum.max(0.4 + slowa as f64 / tempo), 2)
}

pub fn czas_wygodny(tekst: &str) -> f64 {
    let znaki = RE_BIALE.replace_all(tekst, "").chars().count();
    if znaki == 0 {
        0.0
    } else {
        edytor::zaokraglij(znaki as f64 / 15.0 + 1.5, 2)
    }
}

pub fn kolor_css(s: &str) -> Option<Kolor> {
    if let Some(m) = RE_HEX_CSS.captures(s) {
        let x0 = m.get(1)?.as_str();
        let x = if x0.len() == 3 {
            let mut out = String::with_capacity(6);
            for c in x0.chars() {
                out.push(c);
                out.push(c);
            }
            out
        } else {
            x0.to_owned()
        };
        let r = u8::from_str_radix(&x[0..2], 16).ok()? as f64;
        let g = u8::from_str_radix(&x[2..4], 16).ok()? as f64;
        let b = u8::from_str_radix(&x[4..6], 16).ok()? as f64;
        let a = if x.len() == 8 {
            u8::from_str_radix(&x[6..8], 16).ok()? as f64 / 255.0
        } else {
            1.0
        };
        return Some((r, g, b, a));
    }
    let m = RE_RGB_CSS.captures(s)?;
    let r = m.get(1)?.as_str().parse::<f64>().ok()?;
    let g = m.get(2)?.as_str().parse::<f64>().ok()?;
    let b = m.get(3)?.as_str().parse::<f64>().ok()?;
    let alfa = match m.get(4) {
        None => 1.0,
        Some(a) => {
            let s = a.as_str();
            if let Some(proc) = s.strip_suffix('%') {
                proc.parse::<f64>().ok()? / 100.0
            } else {
                s.parse::<f64>().ok()?
            }
        }
    };
    Some((r, g, b, alfa))
}

pub fn luminancja(rgb: &[f64]) -> f64 {
    fn k(c: f64) -> f64 {
        let c = c / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    let r = rgb.first().copied().unwrap_or(0.0);
    let g = rgb.get(1).copied().unwrap_or(0.0);
    let b = rgb.get(2).copied().unwrap_or(0.0);
    0.2126 * k(r) + 0.7152 * k(g) + 0.0722 * k(b)
}

pub fn kontrast(a: &[f64], b: &[f64]) -> f64 {
    let la = luminancja(a);
    let lb = luminancja(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    edytor::zaokraglij((hi + 0.05) / (lo + 0.05), 2)
}

pub fn nalozony(fg: &[f64], bg: &[f64]) -> (f64, f64, f64) {
    let a = fg.get(3).copied().unwrap_or(1.0);
    let f = |i: usize| fg.get(i).copied().unwrap_or(0.0) * a + bg.get(i).copied().unwrap_or(0.0) * (1.0 - a);
    (f(0), f(1), f(2))
}

pub fn strefy(w: i64, h: i64, platforma: Option<&str>) -> Vec<(String, Prostokat)> {
    let pion = wideo_lib::strefy_ui(w, h, platforma);
    if !pion.is_empty() {
        return pion;
    }
    let wf = w as f64;
    let hf = h as f64;
    vec![
        ("margines kadru".to_owned(), (0.0, 0.0, wf, hf * 0.08)),
        ("margines kadru".to_owned(), (0.0, hf * 0.92, wf, hf)),
        ("margines kadru".to_owned(), (0.0, 0.0, wf * 0.06, hf)),
        ("margines kadru".to_owned(), (wf * 0.94, 0.0, wf, hf)),
    ]
}

pub fn _przeciecie(a: Prostokat, b: Prostokat) -> f64 {
    let w = a.2.min(b.2) - a.0.max(b.0);
    let h = a.3.min(b.3) - a.1.max(b.1);
    w.max(0.0) * h.max(0.0)
}

pub fn _ustalenie(
    kod: &str,
    waga: &str,
    opis: impl Into<String>,
    poprawka: impl Into<String>,
    t0: f64,
    t1: f64,
    extra: Vec<(&str, Value)>,
) -> Value {
    let mut m = Map::new();
    m.insert("kod".to_owned(), Value::String(kod.to_owned()));
    m.insert("waga".to_owned(), Value::String(waga.to_owned()));
    m.insert("opis".to_owned(), Value::String(opis.into()));
    m.insert("poprawka".to_owned(), Value::String(poprawka.into()));
    m.insert("od".to_owned(), f64_value(edytor::zaokraglij(t0, 2)));
    m.insert("do".to_owned(), f64_value(edytor::zaokraglij(t1, 2)));
    for (k, v) in extra {
        m.insert(k.to_owned(), v);
    }
    Value::Object(m)
}

fn pasuje_wzorzec(nazwa: &str, wzorzec: &str) -> bool {
    let nb: Vec<char> = nazwa.chars().collect();
    let wb: Vec<char> = wzorzec.chars().collect();
    let (mut n, mut w) = (0usize, 0usize);
    let mut gwiazda: Option<usize> = None;
    let mut powrot = 0usize;
    while n < nb.len() {
        if w < wb.len() && wb[w] == '*' {
            gwiazda = Some(w);
            w += 1;
            powrot = n;
        } else if w < wb.len() && wb[w] == nb[n] {
            w += 1;
            n += 1;
        } else if let Some(g) = gwiazda {
            w = g + 1;
            powrot += 1;
            n = powrot;
        } else {
            return false;
        }
    }
    while w < wb.len() && wb[w] == '*' {
        w += 1;
    }
    w == wb.len()
}

pub fn napisy_auto(katalog: &Path) -> bool {
    let Ok(rd) = fs::read_dir(katalog) else {
        return false;
    };
    for e in rd.flatten() {
        let nazwa = e.file_name().to_string_lossy().into_owned();
        if LEKTOR_OBOK.iter().any(|w| pasuje_wzorzec(&nazwa, w)) {
            return true;
        }
    }
    false
}

pub fn _serie(chwile: &[f64], dt: f64) -> Vec<(f64, f64)> {
    let mut ts = chwile.to_vec();
    ts.sort_by(|a, b| a.total_cmp(b));
    let mut out: Vec<[f64; 2]> = Vec::new();
    for t in ts {
        if let Some(last) = out.last_mut()
            && t - last[1] <= dt * 1.5
        {
            last[1] = t;
            continue;
        }
        out.push([t, t]);
    }
    out.into_iter().map(|[a, b]| (a, b + dt)).collect()
}

pub fn nakladanie(probki: &[Value], dt: f64) -> Vec<Value> {
    let mut pary: IndexMap<(String, String), Vec<f64>> = IndexMap::new();
    let mut nazwy: HashMap<(String, String), (String, String)> = HashMap::new();
    for p in probki {
        let w = pole_f64_wymagane(p, "W");
        let h = pole_f64_wymagane(p, "H");
        let t = pole_f64_wymagane(p, "t");
        let vis: Vec<&Value> = teksty_p(p)
            .iter()
            .filter(|x| {
                let a = pole_f64_wymagane(x, "a");
                let (x0, y0, x1, y1) = (
                    pole_f64_wymagane(x, "x0"),
                    pole_f64_wymagane(x, "y0"),
                    pole_f64_wymagane(x, "x1"),
                    pole_f64_wymagane(x, "y1"),
                );
                a >= 0.6
                    && !pole_prawda(x, "okno")
                    && x1 > x0
                    && y1 > y0
                    && _przeciecie((x0, y0, x1, y1), (0.0, 0.0, w, h)) > 0.0
            })
            .collect();
        for i in 0..vis.len() {
            for j in (i + 1)..vis.len() {
                let a = vis[i];
                let b = vis[j];
                if a.get("full") == b.get("full") || wartosci_rowne(a.get("id"), b.get("id")) {
                    continue;
                }
                let ra = (
                    pole_f64_wymagane(a, "x0"),
                    pole_f64_wymagane(a, "y0"),
                    pole_f64_wymagane(a, "x1"),
                    pole_f64_wymagane(a, "y1"),
                );
                let rb = (
                    pole_f64_wymagane(b, "x0"),
                    pole_f64_wymagane(b, "y0"),
                    pole_f64_wymagane(b, "x1"),
                    pole_f64_wymagane(b, "y1"),
                );
                let mniejszy = ((ra.2 - ra.0) * (ra.3 - ra.1)).min((rb.2 - rb.0) * (rb.3 - rb.1));
                if mniejszy > 0.0 && _przeciecie(ra, rb) / mniejszy > NA_SOBIE {
                    let sa = id_tekstu_tekst(a.get("id"));
                    let sb = id_tekstu_tekst(b.get("id"));
                    let klucz = if sa <= sb { (sa, sb) } else { (sb, sa) };
                    pary.entry(klucz.clone()).or_default().push(t);
                    nazwy.insert(klucz, (pole_tekst(a, "full"), pole_tekst(b, "full")));
                }
            }
        }
    }
    let mut out: Vec<Value> = Vec::new();
    for (klucz, chwile) in pary {
        for (t0, t1) in _serie(&chwile, dt) {
            if t1 - t0 >= TRWALE - 1e-9 {
                let (fa, fb) = nazwy.get(&klucz).cloned().unwrap_or_default();
                let a = skroc(&fa, 40);
                let b = skroc(&fb, 40);
                out.push(_ustalenie(
                    "napisy_na_sobie",
                    "blad",
                    format!("„{a}” i „{b}” nachodzą na siebie ({:.1} s)", t1 - t0),
                    "rozsuń napisy albo pokaż je po kolei (drugi po zejściu pierwszego)",
                    t0,
                    t1,
                    vec![("tekst", Value::String(fa)), ("drugi", Value::String(fb))],
                ));
            }
        }
    }
    out.sort_by(|a, b| pole_f64_wymagane(a, "od").total_cmp(&pole_f64_wymagane(b, "od")));
    out
}

fn wartosci_rowne(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
        (Some(x), Some(y)) => x == y,
        (None, None) => true,
        _ => false,
    }
}

pub fn analiza(
    probki: &[Value],
    _dlugosc: f64,
    hz: f64,
    platforma: Option<&str>,
    jezyk: &str,
    tla: Option<&HashMap<IdTekstu, Tlo>>,
    napisy: bool,
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    if probki.is_empty() {
        return out;
    }
    let dt = 1.0 / hz;
    let w = pole_f64_wymagane(&probki[0], "W");
    let h = pole_f64_wymagane(&probki[0], "H");
    let w_i = w as i64;
    let h_i = h as i64;
    let zony = strefy(w_i, h_i, platforma);
    let twarde_strefy = platforma.is_some_and(|p| !p.is_empty()) || h > w;
    let pas = if napisy {
        Some(wideo_lib::pas_napisow(w_i, h_i))
    } else {
        None
    };

    let mut przebieg: IndexMap<IdTekstu, Vec<(f64, &Value)>> = IndexMap::new();
    for p in probki {
        let t = pole_f64_wymagane(p, "t");
        for x in teksty_p(p) {
            przebieg.entry(id_tekstu(x)).or_default().push((t, x));
        }
    }
    for (tid, ciag) in &przebieg {
        let mut pelny = String::new();
        let mut pelny_dl = 0usize;
        for (_, x) in ciag {
            let f = pole_tekst(x, "full");
            let d = f.chars().count();
            if d > pelny_dl {
                pelny_dl = d;
                pelny = f;
            }
        }
        let krotki = skroc(&pelny, 60);
        let czytany: Vec<(f64, &Value)> = if ciag.iter().any(|(_, x)| pole_prawda(x, "okno")) {
            let mut v: Vec<(f64, &Value)> = Vec::new();
            let mut i = ciag.len();
            while i > 1 {
                i -= 1;
                let (ta, a) = ciag[i - 1];
                let (tb, b) = ciag[i];
                if pole_prawda(b, "okno")
                    || (tb - ta - dt).abs() > dt / 2.0
                    || (pole_f64_wymagane(b, "y0") - pole_f64_wymagane(a, "y0")).abs() > 0.5
                    || (pole_f64_wymagane(b, "x0") - pole_f64_wymagane(a, "x0")).abs() > 0.5
                {
                    break;
                }
                v.insert(0, ciag[i]);
            }
            v
        } else {
            ciag.clone()
        };
        let mut dostepny = 0.0f64;
        for (_, x) in &czytany {
            let a = pole_f64_wymagane(x, "a");
            let seen = pole_tekst(x, "seen");
            if a >= 0.6 && (seen.chars().count() as f64) >= pelny.chars().count() as f64 * 0.98 {
                dostepny += dt;
            }
        }
        let minimum = czas_czytania(&pelny, jezyk);
        let potrzeba = minimum.max(czas_wygodny(&pelny));
        let t0 = ciag[0].0;
        let t1 = ciag[ciag.len() - 1].0 + dt;
        if potrzeba != 0.0 && !czytany.is_empty() && dostepny < potrzeba {
            let waga = if dostepny < minimum * 0.7 { "blad" } else { "ostrz" };
            let dodatek = if waga == "blad" {
                format!(" (szybki czytelnik: {:.1} s)", minimum)
            } else {
                " na spokojne przeczytanie".to_owned()
            };
            let opis = format!(
                "„{krotki}” czytelny {:.1} s, potrzeba ok. {:.1} s{dodatek}",
                dostepny, potrzeba
            );
            out.push(_ustalenie(
                "czas_czytania",
                waga,
                opis,
                "pokaż tekst dłużej, odsłoń go wcześniej albo skróć",
                t0,
                t1,
                vec![
                    ("tekst", Value::String(pelny.clone())),
                    ("dostepny", f64_value(edytor::zaokraglij(dostepny, 2))),
                    ("potrzeba", f64_value(potrzeba)),
                    ("minimum", f64_value(minimum)),
                ],
            ));
        }
        let poza: Vec<f64> = ciag
            .iter()
            .filter(|(_, x)| {
                let a = pole_f64_wymagane(x, "a");
                a >= 0.9
                    && (pole_f64_wymagane(x, "x0") < -2.0
                        || pole_f64_wymagane(x, "y0") < -2.0
                        || pole_f64_wymagane(x, "x1") > w + 2.0
                        || pole_f64_wymagane(x, "y1") > h + 2.0)
            })
            .map(|(t, _)| *t)
            .collect();
        if poza.len() as f64 * dt >= 0.25 {
            out.push(_ustalenie(
                "tekst_poza_kadrem",
                "blad",
                format!("„{krotki}” wychodzi poza kadr przez {:.1} s", poza.len() as f64 * dt),
                "zmniejsz tekst, złam linię albo przesuń go do środka",
                poza[0],
                poza[poza.len() - 1] + dt,
                vec![("tekst", Value::String(pelny.clone()))],
            ));
        }
        for (nazwa, z) in &zony {
            let pod: Vec<f64> = ciag
                .iter()
                .filter(|(_, x)| {
                    if pole_f64_wymagane(x, "a") < 0.6 {
                        return false;
                    }
                    let r = (
                        pole_f64_wymagane(x, "x0"),
                        pole_f64_wymagane(x, "y0"),
                        pole_f64_wymagane(x, "x1"),
                        pole_f64_wymagane(x, "y1"),
                    );
                    _przeciecie(r, *z) > 0.15 * 1.0f64.max(_przeciecie(r, (0.0, 0.0, w, h)))
                })
                .map(|(t, _)| *t)
                .collect();
            if pod.len() as f64 * dt >= 0.3 {
                out.push(_ustalenie(
                    "strefa_platformy",
                    if twarde_strefy { "blad" } else { "ostrz" },
                    format!("„{krotki}” w strefie: {nazwa} ({:.1} s)", pod.len() as f64 * dt),
                    "przesuń tekst do bezpiecznego środka kadru (formaty-wideo)",
                    pod[0],
                    pod[pod.len() - 1] + dt,
                    vec![
                        ("tekst", Value::String(pelny.clone())),
                        ("strefa", Value::String(nazwa.clone())),
                    ],
                ));
                break;
            }
        }
        if let Some(pas) = pas {
            let w_pasie: Vec<f64> = ciag
                .iter()
                .filter(|(_, x)| {
                    if pole_f64_wymagane(x, "a") < 0.6 {
                        return false;
                    }
                    let x0 = pole_f64_wymagane(x, "x0");
                    let y0 = pole_f64_wymagane(x, "y0");
                    let x1 = pole_f64_wymagane(x, "x1");
                    let y1 = pole_f64_wymagane(x, "y1");
                    y1 > pas.1 + 0.004 * h
                        && y0 < pas.3
                        && x1 > pas.0
                        && x0 < pas.2
                        && _przeciecie((x0, y0, x1, y1), (0.0, 0.0, w, h)) > 0.1 * 1.0f64.max((x1 - x0) * (y1 - y0))
                })
                .map(|(t, _)| *t)
                .collect();
            for (s0, s1) in _serie(&w_pasie, dt) {
                if s1 - s0 >= TRWALE - 1e-9 {
                    out.push(_ustalenie(
                        "pas_napisow",
                        "blad",
                        format!(
                            "„{krotki}” w pasie napisów lektora (y {:.0}–{:.0} px) przez {:.1} s",
                            pas.1,
                            pas.3,
                            s1 - s0
                        ),
                        "podnieś tekst nad pas napisów (gramatyki: safe.bottom) albo pokaż go, gdy lektor milczy",
                        s0,
                        s1,
                        vec![("tekst", Value::String(pelny.clone()))],
                    ));
                    break;
                }
            }
        }
        if let Some(tla) = tla
            && let Some(tlo) = tla.get(tid)
        {
            let bg = tlo.kolor;
            let x = ciag
                .iter()
                .find(|item| item.0 == tlo.chwila)
                .map(|item| item.1)
                .unwrap_or(ciag[0].1);
            let fg = kolor_css(&pole_tekst(x, "color"));
            if let Some(fg) = fg {
                let fg_slice = [fg.0, fg.1, fg.2, fg.3];
                let zlozony = nalozony(&fg_slice, &bg);
                let mut k = kontrast(&[zlozony.0, zlozony.1, zlozony.2], &bg);
                for extra in ["shadow", "stroke"] {
                    if let Some(c) = kolor_css(&pole_tekst(x, extra)) {
                        let kc = kontrast(&[zlozony.0, zlozony.1, zlozony.2], &[c.0, c.1, c.2]);
                        k = k.max(kc);
                    }
                }
                let size = pole_f64_wymagane(x, "size");
                let weight = pole_f64_wymagane(x, "weight");
                let duzy = size >= 0.025 * h || (size >= 0.019 * h && weight >= 700.0);
                let prog = if duzy { 3.0 } else { 4.5 };
                if k < prog {
                    out.push(_ustalenie(
                        "kontrast",
                        "blad",
                        format!(
                            "„{krotki}” kontrast {}:1 (próg {}:1)",
                            edytor::py_float_str(k),
                            edytor::py_float_str(prog)
                        ),
                        "ciemniejsze/jaśniejsze tło pod tekstem, obrys albo cień; kolory z brand kitu",
                        tlo.chwila,
                        tlo.chwila + dt,
                        vec![
                            ("tekst", Value::String(pelny.clone())),
                            ("kontrast", f64_value(k)),
                            ("prog", f64_value(prog)),
                        ],
                    ));
                }
            }
        }
    }

    // obraz: czarne przerwy, martwe odcinki, rytm
    let n = probki.len();
    let luma: Vec<Option<f64>> = probki.iter().map(|p| pole_f64(p, "luma")).collect();
    let czarne: HashSet<usize> = (0..n).filter(|&i| luma[i].is_some_and(|v| v < CZERN_PROG)).collect();
    let jasne: Vec<usize> = (0..n).filter(|&i| luma[i].is_some_and(|v| v >= CZERN_PROG)).collect();
    if let Some(&ostatni) = jasne.last() {
        let mut i = jasne[0] + 1;
        while i < ostatni {
            if czarne.contains(&i) {
                let mut j = i;
                while czarne.contains(&(j + 1)) {
                    j += 1;
                }
                out.push(_ustalenie(
                    "czarna_przerwa",
                    "blad",
                    format!("czarny obraz między scenami ({:.1} s)", (j - i + 1) as f64 * dt),
                    "przejście bez wygaszenia do czerni: wspólny obiekt, przenikanie albo cięcie",
                    pole_f64_wymagane(&probki[i], "t"),
                    pole_f64_wymagane(&probki[j], "t") + dt,
                    Vec::new(),
                ));
                i = j + 1;
            } else {
                i += 1;
            }
        }
    }
    let zmiany: Vec<Option<f64>> = probki.iter().map(|p| pole_f64(p, "zmiana")).collect();
    let ruch: Vec<Option<f64>> = probki
        .iter()
        .map(|p| {
            if p.get("ruch").is_some() {
                pole_f64(p, "ruch")
            } else {
                pole_f64(p, "zmiana")
            }
        })
        .collect();
    let mut i = 1usize;
    while i < n {
        if ruch[i].is_some_and(|v| v < STATYKA_PROG) {
            let mut j = i;
            while j + 1 < n && ruch[j + 1].is_some_and(|v| v < STATYKA_PROG) {
                j += 1;
            }
            let dl = (j - i + 2) as f64 * dt;
            let koniec = j >= n - 2;
            let prog_dl = if koniec { 4.0 } else { 3.0 };
            if dl >= prog_dl {
                out.push(_ustalenie(
                    "martwy_odcinek",
                    "ostrz",
                    format!("obraz stoi {:.1} s{}", dl, if koniec { " na końcu" } else { "" }),
                    "dodaj zmianę (tekst, ruch kamery, akcent) albo skróć",
                    pole_f64_wymagane(&probki[i - 1], "t"),
                    pole_f64_wymagane(&probki[j], "t") + dt,
                    Vec::new(),
                ));
            }
            i = j + 1;
        } else {
            i += 1;
        }
    }
    let znane: Vec<f64> = zmiany.iter().filter_map(|x| *x).collect();
    if znane.len() > 20 {
        let mut znane_s = znane.clone();
        let med = mediana_f64(&mut znane_s);
        let prog = 0.02f64.max(med * 3.0);
        let mut szczyty: Vec<f64> = Vec::new();
        if n >= 2 {
            for k in 1..(n - 1) {
                if let Some(v) = zmiany[k]
                    && v >= prog
                    && v >= zmiany[k - 1].unwrap_or(0.0)
                    && v >= zmiany[k + 1].unwrap_or(0.0)
                {
                    szczyty.push(pole_f64_wymagane(&probki[k], "t"));
                }
            }
        }
        let mut odst: Vec<f64> = Vec::new();
        for w in szczyty.windows(2) {
            if w[1] - w[0] > dt * 1.5 {
                odst.push(w[1] - w[0]);
            }
        }
        if odst.len() >= 6 {
            let srednia = odst.iter().sum::<f64>() / odst.len() as f64;
            let wariancja = odst.iter().map(|x| (x - srednia) * (x - srednia)).sum::<f64>() / odst.len() as f64;
            let odchylenie = wariancja.sqrt();
            if srednia > 0.0 && odchylenie / srednia < 0.12 {
                out.push(_ustalenie(
                    "monotonny_rytm",
                    "ostrz",
                    format!("{} zmian co ~{:.1} s, bez akcentu", odst.len() + 1, srednia),
                    "zróżnicuj długość ujęć: krótsze przy akcji, dłuższe przy puencie; jeden mocny akcent",
                    szczyty[0],
                    szczyty[szczyty.len() - 1],
                    Vec::new(),
                ));
            }
        }
    }
    out.extend(nakladanie(probki, dt));
    out.extend(kawalki(probki, dt, napisy));
    out.extend(kompozycja(probki, dt));
    out
}

pub fn _slowa(tekst: &str) -> usize {
    if tekst.is_empty() {
        0
    } else {
        SLOWO.find_iter(tekst).count()
    }
}

pub fn _czytelny(x: &Value, w: f64, h: f64) -> bool {
    let (x0, y0, x1, y1) = (
        pole_f64_wymagane(x, "x0"),
        pole_f64_wymagane(x, "y0"),
        pole_f64_wymagane(x, "x1"),
        pole_f64_wymagane(x, "y1"),
    );
    pole_f64_wymagane(x, "a") >= 0.6
        && !pole_prawda(x, "okno")
        && x1 > x0
        && _przeciecie((x0, y0, x1, y1), (0.0, 0.0, w, h)) > 0.0
}

pub fn kawalki(probki: &[Value], dt: f64, lektor: bool) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    if probki.is_empty() {
        return out;
    }
    let w = pole_f64_wymagane(&probki[0], "W");
    let h = pole_f64_wymagane(&probki[0], "H");
    let skala = 1080.0 / 1.0f64.max(w.min(h));
    let mut poprz: HashMap<IdTekstu, (String, usize)> = HashMap::new();
    let mut przyjscia: Vec<(f64, usize, String)> = Vec::new();
    let mut naraz_film: (usize, f64) = (0, 0.0);
    let mut naraz_ui: (usize, f64) = (0, 0.0);
    let mut z_tekstem: Vec<bool> = Vec::new();
    let mut pozycje: IndexMap<IdTekstu, Vec<(f64, f64, f64, String)>> = IndexMap::new();
    for p in probki {
        let t = pole_f64_wymagane(p, "t");
        let mut film = 0usize;
        let mut ui = 0usize;
        let mut teraz: HashMap<IdTekstu, (String, usize)> = HashMap::new();
        for x in teksty_p(p) {
            if !_czytelny(x, w, h) {
                continue;
            }
            let seen = pole_tekst(x, "seen");
            let n = _slowa(&seen);
            if pole_prawda(x, "ui") {
                ui += n;
                continue;
            }
            film += n;
            let id = id_tekstu(x);
            teraz.insert(id.clone(), (seen.clone(), n));
            let (stary, m) = poprz.get(&id).cloned().unwrap_or_default();
            let nowe = if seen.starts_with(&stary) {
                n as i64 - m as i64
            } else {
                n as i64
            };
            let full = pole_tekst(x, "full");
            if nowe > 0 {
                przyjscia.push((t, nowe as usize, full.clone()));
            }
            if (seen.chars().count() as f64) >= full.chars().count() as f64 * 0.98 {
                let x0 = pole_f64_wymagane(x, "x0");
                let y0 = pole_f64_wymagane(x, "y0");
                let x1 = pole_f64_wymagane(x, "x1");
                let y1 = pole_f64_wymagane(x, "y1");
                pozycje
                    .entry(id)
                    .or_default()
                    .push((t, (x0 + x1) / 2.0, (y0 + y1) / 2.0, full));
            }
        }
        poprz = teraz;
        z_tekstem.push(film > 0);
        if film > naraz_film.0 {
            naraz_film = (film, t);
        }
        if film + ui > naraz_ui.0 {
            naraz_ui = (film + ui, t);
        }
    }
    przyjscia.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    let przerwa = KAWALEK_PRZERWA.max(1.5 * dt);
    let mut grupy: Vec<Vec<(f64, usize, String)>> = Vec::new();
    for item in &przyjscia {
        let mut dolaczyl = false;
        if let Some(last) = grupy.last_mut()
            && let Some((lt, _, _)) = last.last()
            && item.0 - *lt <= przerwa
        {
            last.push(item.clone());
            dolaczyl = true;
        }
        if !dolaczyl {
            grupy.push(vec![item.clone()]);
        }
    }
    for g in &grupy {
        let slow: usize = g.iter().map(|x| x.1).sum();
        if slow > KAWALEK_SLOW {
            let mut widziane: HashSet<&str> = HashSet::new();
            let mut unikalne: Vec<&str> = Vec::new();
            for (_, _, tx) in g {
                if widziane.insert(tx.as_str()) {
                    unikalne.push(tx.as_str());
                }
            }
            let tekst = unikalne.join(" / ");
            let krotki = skroc(&tekst, 60);
            let poprawka = format!(
                "podziel na kawałki po 1–{KAWALEK_SLOW} słów z obrazem między nimi (łańcuch: dopisz do linii albo podmień na tym samym miejscu)"
            );
            out.push(_ustalenie(
                "kawalek",
                "ostrz",
                format!("{slow} słów wchodzi naraz: „{krotki}”"),
                poprawka,
                g[0].0,
                g[g.len() - 1].0 + dt,
                vec![("tekst", Value::String(tekst)), ("slow", Value::from(slow as i64))],
            ));
        }
    }
    if naraz_film.0 > NARAZ_SLOW || naraz_ui.0 > NARAZ_Z_UI {
        let t = if naraz_film.0 > NARAZ_SLOW {
            naraz_film.1
        } else {
            naraz_ui.1
        };
        let opis = if naraz_film.0 > NARAZ_SLOW {
            format!("{} słów tekstu filmu naraz", naraz_film.0)
        } else {
            format!("{} słów naraz razem z napisami UI", naraz_ui.0)
        };
        out.push(_ustalenie(
            "slow_naraz",
            "ostrz",
            format!("{opis} w {:.1} s", t),
            format!(
                "najwyżej {NARAZ_SLOW} słów filmu (z UI {NARAZ_Z_UI}) w klatce: zdejmij przeczytane, zanim wejdą nowe"
            ),
            t,
            t + dt,
            vec![
                ("slow", Value::from(naraz_film.0 as i64)),
                ("z_ui", Value::from(naraz_ui.0 as i64)),
            ],
        ));
    }
    let mut naj = 0usize;
    let mut od = 0.0f64;
    for i in 0..przyjscia.len() {
        let t0 = przyjscia[i].0;
        let mut suma = 0usize;
        for item in &przyjscia[i..] {
            if item.0 < t0 + 5.0 {
                suma += item.1;
            } else {
                break;
            }
        }
        if suma > naj {
            naj = suma;
            od = t0;
        }
    }
    if naj > SLOW_NA_5S {
        out.push(_ustalenie(
            "tempo_slow",
            "ostrz",
            format!(
                "{naj} nowych słów w 5 s od {:.1} s (widz czyta ok. 2 słowa/s, patrząc też na ruch)",
                od
            ),
            format!("najwyżej {SLOW_NA_5S} słów na 5 s: skróć tekst albo daj obrazowi przerwę między kawałkami"),
            od,
            od + 5.0,
            vec![("slow", Value::from(naj as i64))],
        ));
    }
    for (_, ciag) in &pozycje {
        let mut szybkie: Vec<f64> = Vec::new();
        for i in 1..ciag.len() {
            let delta = ciag[i].0 - ciag[i - 1].0;
            if delta <= dt * 1.5 && delta > 0.0 {
                let dx = ciag[i].1 - ciag[i - 1].1;
                let dy = ciag[i].2 - ciag[i - 1].2;
                let v = (dx * dx + dy * dy).sqrt() * skala / delta;
                if v > TEKST_PREDKOSC as f64 {
                    szybkie.push(ciag[i].0);
                }
            }
        }
        for (s0, s1) in _serie(&szybkie, dt) {
            if s1 - s0 >= TRWALE - 1e-9 {
                let krotki = skroc(&ciag[0].3, 60);
                out.push(_ustalenie(
                    "tekst_szybki",
                    "ostrz",
                    format!(
                        "„{krotki}” jedzie szybciej niż {TEKST_PREDKOSC} px/s (przy 1080) przez {:.1} s, a jest czytelny",
                        s1 - s0
                    ),
                    "zwolnij ruch tekstu do czytania albo pokaż go w miejscu (szybko tylko wjazd i zjazd)",
                    s0,
                    s1,
                    vec![("tekst", Value::String(ciag[0].3.clone()))],
                ));
                break;
            }
        }
    }
    let dlugosc = probki.len() as f64 * dt;
    if !lektor && dlugosc >= 8.0 && !z_tekstem.is_empty() {
        let udzial = z_tekstem.iter().filter(|&&z| z).count() as f64 / z_tekstem.len() as f64;
        if udzial > TEKST_UDZIAL {
            out.push(_ustalenie(
                "tekst_caly_czas",
                "ostrz",
                format!("tekst na ekranie przez {}", procent0(udzial)),
                format!(
                    "najwyżej {}: tekst i główna akcja na zmianę, obraz bez słów między kawałkami",
                    procent0(TEKST_UDZIAL)
                ),
                0.0,
                dlugosc,
                vec![("udzial", f64_value(edytor::zaokraglij(udzial, 2)))],
            ));
        }
        if dlugosc >= 10.0 {
            let okno = edytor::zaokraglij_do_int(10.0 / dt);
            let wolne = edytor::zaokraglij_do_int(PRZERWA_OD_TEKSTU / dt);
            if okno > 0 && wolne >= 0 {
                let okno = okno as usize;
                let wolne = wolne as usize;
                let krok = (okno / 4).max(1);
                let mut i = 0usize;
                while i + okno <= z_tekstem.len() {
                    let mut naj_wolny = 0usize;
                    let mut ciag = 0usize;
                    for &z in &z_tekstem[i..i + okno] {
                        ciag = if z { 0 } else { ciag + 1 };
                        if ciag > naj_wolny {
                            naj_wolny = ciag;
                        }
                    }
                    if naj_wolny < wolne {
                        let t0 = pole_f64_wymagane(&probki[i], "t");
                        out.push(_ustalenie(
                            "bez_przerwy_od_tekstu",
                            "ostrz",
                            format!(
                                "od {:.1} s przez 10 s ani {} s samego obrazu",
                                t0,
                                edytor::py_g(PRZERWA_OD_TEKSTU)
                            ),
                            "daj obrazowi chwilę bez słów (≥ 1,5 s) w każdych 10 s",
                            t0,
                            t0 + 10.0,
                            Vec::new(),
                        ));
                        break;
                    }
                    i += krok;
                }
            }
        }
    }
    out
}

pub fn _spokoj_przed(zm: &[Option<f64>], k: usize, okno: usize) -> usize {
    let mut naj = 0usize;
    let mut j = k as i64 - 1;
    let k_i = k as i64;
    let okno_i = okno as i64;
    while j >= 1 && j >= k_i - okno_i {
        let mut ciag = 0i64;
        while j - ciag >= 1 {
            let idx = (j - ciag) as usize;
            if idx < zm.len() && zm[idx].is_some_and(|v| v < SPOKOJ) {
                ciag += 1;
            } else {
                break;
            }
        }
        if ciag as usize > naj {
            naj = ciag as usize;
        }
        j -= ciag + 1;
    }
    naj
}

pub fn liczby_ekranu(probki: &[Value], hz: f64, fakty: &Value) -> Vec<Value> {
    let (pewne, niepewne) = wideo_lib::liczby_faktow(fakty);
    let dt = 1.0 / hz;
    let mut wersje: IndexMap<(IdTekstu, String), Vec<f64>> = IndexMap::new();
    for p in probki {
        let t = pole_f64_wymagane(p, "t");
        for x in teksty_p(p) {
            if pole_f64_wymagane(x, "a") < 0.6 {
                continue;
            }
            let full = pole_tekst(x, "full");
            let seen = pole_tekst(x, "seen");
            if (seen.chars().count() as f64) >= full.chars().count() as f64 * 0.98 {
                wersje.entry((id_tekstu(x), full)).or_default().push(t);
            }
        }
    }
    let mut out: Vec<Value> = Vec::new();
    let mut byly: HashSet<(String, String)> = HashSet::new();
    for ((_, full), ts) in wersje {
        if (ts.len() as f64) * dt < LICZBA_WIDOCZNA - 1e-9 {
            continue;
        }
        let krotki = skroc(&full, 60);
        for (zapis, rodzaj) in wideo_lib::sprawdz_liczby(&full, &pewne, &niepewne) {
            if !byly.insert((zapis.clone(), full.clone())) {
                continue;
            }
            if rodzaj == "niepewna" {
                out.push(_ustalenie(
                    "liczba_niepewna",
                    "blad",
                    format!("„{zapis}” w „{krotki}” jest na liście niepewnych w fakty.json"),
                    "usuń liczbę z ekranu albo poproś Sherlocka o drugie źródło",
                    ts[0],
                    ts[ts.len() - 1] + dt,
                    vec![("tekst", Value::String(full.clone())), ("liczba", Value::String(zapis))],
                ));
            } else {
                out.push(_ustalenie(
                    "liczba_bez_zrodla",
                    "ostrz",
                    format!("„{zapis}” w „{krotki}” bez źródła w fakty.json"),
                    "dopisz liczbę do briefu Sherlocka albo usuń; oś wykresu i numer kroku: wyjątek z powodem",
                    ts[0],
                    ts[ts.len() - 1] + dt,
                    vec![("tekst", Value::String(full.clone())), ("liczba", Value::String(zapis))],
                ));
            }
        }
    }
    out
}

pub fn fakty_info(sciezka: Option<&Path>) -> Result<Option<Value>, BladSkryptu> {
    let Some(sciezka) = sciezka else {
        return Ok(None);
    };
    let dane = fs::read(sciezka).map_err(|e| BladSkryptu::from(Blad::systemu(e, sciezka)))?;
    let mut h = Sha256::new();
    h.update(&dane);
    let digest = h.finalize();
    let hex = hex_bajty(&digest[..]);
    let sha: String = hex.chars().take(16).collect();
    let mut m = Map::new();
    m.insert("plik".to_owned(), Value::String(edytor::as_posix(sciezka)));
    m.insert("sha".to_owned(), Value::String(sha));
    Ok(Some(Value::Object(m)))
}

pub fn kompozycja(probki: &[Value], dt: f64) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let n = probki.len();
    if n == 0 {
        return out;
    }
    let jasna: Vec<bool> = probki
        .iter()
        .map(|p| match pole_f64(p, "luma") {
            None => true,
            Some(v) => v >= CZERN_PROG,
        })
        .collect();
    let mut i = 0usize;
    while i < n {
        let o = pole_f64(&probki[i], "obiekt");
        if o.is_some_and(|v| v < OBIEKT_PUSTY) && jasna[i] {
            let mut j = i;
            while j + 1 < n && pole_f64(&probki[j + 1], "obiekt").is_some_and(|v| v < OBIEKT_PUSTY) && jasna[j + 1] {
                j += 1;
            }
            if (j - i + 1) as f64 * dt >= 1.5 {
                let mut naj = f64::NEG_INFINITY;
                for p in &probki[i..=j] {
                    if let Some(v) = pole_f64(p, "obiekt")
                        && v > naj
                    {
                        naj = v;
                    }
                }
                out.push(_ustalenie(
                    "pusta_scena",
                    "ostrz",
                    format!(
                        "największy obiekt w kadrze ma najwyżej {} krótszego boku przez {:.1} s",
                        procent0(naj),
                        (j - i + 1) as f64 * dt
                    ),
                    "jeden bohater ujęcia ≥ 1/4 krótszego boku (duża liczba, powiększony element, zdjęcie); małe rzeczy zbierz w jeden duży układ",
                    pole_f64_wymagane(&probki[i], "t"),
                    pole_f64_wymagane(&probki[j], "t") + dt,
                    vec![("obiekt", f64_value(naj))],
                ));
            }
            i = j + 1;
        } else {
            i += 1;
        }
    }
    let zm: Vec<Option<f64>> = probki.iter().map(|p| pole_f64(p, "zmiana")).collect();
    let cz: Vec<Option<f64>> = probki.iter().map(|p| pole_f64(p, "czesc")).collect();
    let pw: Vec<Option<f64>> = probki.iter().map(|p| pole_f64(p, "powrot")).collect();
    let wraca: Vec<bool> = (0..n)
        .map(|k| match (cz[k], pw[k], zm[k]) {
            (Some(_), Some(pv), Some(zv)) => zv != 0.0 && pv <= 0.35 * zv,
            _ => false,
        })
        .collect();
    let mut uderzenia: Vec<f64> = Vec::new();
    let mut k = 1usize;
    while k < n {
        if cz[k].is_some_and(|v| v >= UDERZENIE) && wraca[k] {
            uderzenia.push(pole_f64_wymagane(&probki[k], "t"));
            while k + 1 < n && cz[k + 1].is_some_and(|v| v >= UDERZENIE) {
                k += 1;
            }
        }
        k += 1;
    }
    if uderzenia.len() > 3 {
        let chwile_txt = uderzenia
            .iter()
            .take(8)
            .map(|t| format!("{:.1}", t))
            .collect::<Vec<_>>()
            .join(", ");
        out.push(_ustalenie(
            "uderzenia_kadru",
            "ostrz",
            format!(
                "{} uderzeń całego kadru (w {} s); najwyżej 3 na film",
                uderzenia.len(),
                chwile_txt
            ),
            "zostaw 3 na najmocniejszych bitach, resztę bitów tylko na elementach",
            uderzenia[0],
            uderzenia[uderzenia.len() - 1] + dt,
            vec![(
                "chwile",
                Value::Array(uderzenia.iter().map(|t| f64_value(*t)).collect()),
            )],
        ));
    }
    let mut bez: Vec<(f64, f64)> = Vec::new();
    let mut poprzednie = 0.0f64;
    let mut k = 1usize;
    while k < n {
        if cz[k].is_some_and(|v| v >= NOWE_UJECIE) && !wraca[k] {
            let okno = edytor::zaokraglij_do_int(PRZEJSCIE / dt).max(0) as usize;
            let spokoj = _spokoj_przed(&zm, k, okno);
            if pole_f64_wymagane(&probki[k], "t") - poprzednie >= 2.0 - 1e-6 && spokoj as f64 * dt < ODDECH {
                bez.push((pole_f64_wymagane(&probki[k], "t"), spokoj as f64 * dt));
            }
            while k + 1 < n && cz[k + 1].is_some_and(|v| v >= NOWE_UJECIE * 0.5) {
                k += 1;
            }
            poprzednie = pole_f64_wymagane(&probki[k], "t");
        }
        k += 1;
    }
    if !bez.is_empty() {
        let lista = bez
            .iter()
            .take(6)
            .map(|(t, s)| format!("{:.1} s po {:.1} s spokoju", t, s))
            .collect::<Vec<_>>()
            .join(", ");
        out.push(_ustalenie(
            "bez_oddechu",
            "ostrz",
            format!(
                "{} × nowe ujęcie zaraz po zatrzymaniu ruchu ({lista})",
                bez.len()
            ),
            "po wylądowaniu ostatniego elementu daj 1–1,5 s spokoju, zanim ujęcie zniknie; ruch kamery kończ co najmniej 1 s przed wyjściem",
            bez[0].0,
            bez[bez.len() - 1].0 + dt,
            vec![(
                "chwile",
                Value::Array(bez.iter().map(|(t, _)| f64_value(*t)).collect()),
            )],
        ));
    }
    let Some(ostatnia_probka) = probki.last() else {
        return out;
    };
    let ost = pole_f64(ostatnia_probka, "do_poczatku");
    if ost.is_some_and(|v| v >= 0.02) && n > 1 {
        let mut koniec = n;
        while koniec > 1 && !jasna[koniec - 1] {
            koniec -= 1;
        }
        while koniec > 1 && koniec < n {
            let l1 = pole_f64(&probki[koniec - 1], "luma");
            let l2 = pole_f64(&probki[koniec - 2], "luma");
            match (l1, l2) {
                (Some(a), Some(b)) if a < b - 0.004 => koniec -= 1,
                _ => break,
            }
        }
        let mut spokoj = 0usize;
        while koniec >= spokoj + 2 {
            let idx = koniec - 1 - spokoj;
            if zm[idx].is_some_and(|v| v < SPOKOJ) {
                spokoj += 1;
            } else {
                break;
            }
        }
        if spokoj as f64 * dt < ODDECH {
            let idx = (koniec as i64 - 1 - spokoj as i64).max(0) as usize;
            out.push(_ustalenie(
                "bez_oddechu",
                "ostrz",
                format!("koniec: ostatni kadr stoi {:.1} s", spokoj as f64 * dt),
                "logo albo puenta na końcu stoi co najmniej 1 s bez ruchu (film w pętli: ostatnia klatka = pierwsza)",
                pole_f64_wymagane(&probki[idx], "t"),
                pole_f64_wymagane(ostatnia_probka, "t") + dt,
                Vec::new(),
            ));
        }
    }
    out
}

// ---------------------------------------------------------------- obraz (PIL → natywnie)

pub(crate) fn ostatnie_znaki(s: &str, limit: usize) -> String {
    let znaki: Vec<char> = s.chars().collect();
    if znaki.len() <= limit {
        s.to_owned()
    } else {
        znaki[znaki.len() - limit..].iter().collect()
    }
}

fn hex_bajty(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push_str(&format!("{:02x}", x));
    }
    s
}

fn wymiary_png(dane: &[u8]) -> Option<(usize, usize)> {
    if dane.len() < 24 || dane[12..16] != b"IHDR"[..] {
        return None;
    }
    let w = u32::from_be_bytes([dane[16], dane[17], dane[18], dane[19]]) as usize;
    let h = u32::from_be_bytes([dane[20], dane[21], dane[22], dane[23]]) as usize;
    if w > 0 && h > 0 { Some((w, h)) } else { None }
}

fn wymiary_jpeg(dane: &[u8]) -> Option<(usize, usize)> {
    let n = dane.len();
    if n < 4 || dane[0] != 0xFF || dane[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 1 < n {
        if dane[i] != 0xFF {
            i += 1;
            continue;
        }
        while i < n && dane[i] == 0xFF {
            i += 1;
        }
        if i >= n {
            break;
        }
        let marker = dane[i];
        i += 1;
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if i + 2 > n {
            break;
        }
        let len = ((dane[i] as usize) << 8) | dane[i + 1] as usize;
        if len < 2 || i + len > n {
            break;
        }
        let sof = (0xC0..=0xC3).contains(&marker)
            || (0xC5..=0xC7).contains(&marker)
            || (0xC9..=0xCB).contains(&marker)
            || (0xCD..=0xCF).contains(&marker);
        if sof && len >= 7 {
            let h = ((dane[i + 3] as usize) << 8) | dane[i + 4] as usize;
            let w = ((dane[i + 5] as usize) << 8) | dane[i + 6] as usize;
            if w > 0 && h > 0 {
                return Some((w, h));
            }
            return None;
        }
        i += len;
    }
    None
}

fn dekoduj_ffmpeg(dane: &[u8], codec: &str, w: usize, h: usize) -> Result<ObrazRgb, BladSkryptu> {
    let ffmpeg = wideo_lib::need("ffmpeg").map_err(BladSkryptu::from)?;
    let mut child = Command::new(&ffmpeg)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "image2pipe",
            "-vcodec",
            codec,
            "-i",
            "-",
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&ffmpeg))))?;
    let Some(mut stdin) = child.stdin.take() else {
        return Err(traceback("OSError", "brak strumienia wejścia ffmpeg"));
    };
    let dane_w = dane.to_vec();
    let pisarz = std::thread::spawn(move || {
        let _ = stdin.write_all(&dane_w);
    });
    let wyjscie = child
        .wait_with_output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&ffmpeg))))?;
    let _ = pisarz.join();
    let oczekiwane = w
        .checked_mul(h)
        .and_then(|x| x.checked_mul(3))
        .ok_or_else(|| traceback("OSError", "obraz ma zbyt duże wymiary"))?;
    if !wyjscie_ok(&wyjscie) || wyjscie.stdout.len() < oczekiwane {
        let err = String::from_utf8_lossy(&wyjscie.stderr);
        return Err(traceback(
            "OSError",
            format!("ffmpeg nie zdekodował obrazu: {}", ostatnie_znaki(&err, 300)),
        ));
    }
    Ok(ObrazRgb {
        w,
        h,
        px: wyjscie.stdout[..oczekiwane].to_vec(),
    })
}

fn wyjscie_ok(w: &std::process::Output) -> bool {
    w.status.success()
}

fn dekoduj_png(dane: &[u8]) -> Result<ObrazRgb, BladSkryptu> {
    if dane.len() < 8 || dane[..8] != b"\x89PNG\r\n\x1a\n"[..] {
        return Err(traceback("OSError", "to nie jest PNG"));
    }
    let mut pos = 8usize;
    let mut width = 0usize;
    let mut height = 0usize;
    let mut bit_depth = 0u8;
    let mut color_type = 0u8;
    let mut idat: Vec<u8> = Vec::new();
    let mut plte: Vec<u8> = Vec::new();
    while pos + 8 <= dane.len() {
        let len = u32::from_be_bytes([dane[pos], dane[pos + 1], dane[pos + 2], dane[pos + 3]]) as usize;
        let typ = &dane[pos + 4..pos + 8];
        let start = pos + 8;
        let end = start
            .checked_add(len)
            .ok_or_else(|| traceback("OSError", "uszkodzony PNG"))?;
        let end_crc = end
            .checked_add(4)
            .ok_or_else(|| traceback("OSError", "uszkodzony PNG"))?;
        if end_crc > dane.len() {
            return Err(traceback("OSError", "uszkodzony PNG"));
        }
        let data = &dane[start..end];
        if typ == &b"IHDR"[..] {
            if data.len() < 13 {
                return Err(traceback("OSError", "uszkodzony IHDR"));
            }
            width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
            height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;
            bit_depth = data[8];
            color_type = data[9];
            let compression = data[10];
            let filter = data[11];
            let interlace = data[12];
            if compression != 0 || filter != 0 || interlace != 0 {
                return Err(traceback("OSError", "nieobsługiwany PNG"));
            }
        } else if typ == &b"PLTE"[..] {
            plte = data.to_vec();
        } else if typ == &b"IDAT"[..] {
            idat.extend_from_slice(data);
        } else if typ == &b"IEND"[..] {
            break;
        }
        pos = end_crc;
    }
    if width == 0 || height == 0 || bit_depth == 0 || idat.is_empty() {
        return Err(traceback("OSError", "uszkodzony PNG"));
    }
    let channels = match color_type {
        0 => 1usize,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => return Err(traceback("OSError", "nieobsługiwany typ koloru PNG")),
    };
    if bit_depth != 8 && bit_depth != 16 {
        return Err(traceback("OSError", "nieobsługiwana głębia PNG"));
    }
    let bytes_pp = (bit_depth as usize) / 8;
    let bpp = channels * bytes_pp;
    let row_bytes = width
        .checked_mul(bpp)
        .ok_or_else(|| traceback("OSError", "uszkodzony PNG"))?;
    let expected = (row_bytes + 1)
        .checked_mul(height)
        .ok_or_else(|| traceback("OSError", "uszkodzony PNG"))?;
    let mut zlib = flate2::read::ZlibDecoder::new(&idat[..]);
    let mut raw = Vec::new();
    zlib.read_to_end(&mut raw)
        .map_err(|e| traceback("OSError", format!("zlib: {e}")))?;
    if raw.len() < expected {
        return Err(traceback("OSError", "za krótkie dane PNG"));
    }
    let mut prev = vec![0u8; row_bytes];
    let mut rgb = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        let base = y * (row_bytes + 1);
        let filtr = raw[base];
        let line = &raw[base + 1..base + 1 + row_bytes];
        let mut cur = vec![0u8; row_bytes];
        for i in 0..row_bytes {
            let x = line[i];
            let a = if i >= bpp { cur[i - bpp] } else { 0 };
            let b = prev[i];
            let c = if i >= bpp { prev[i - bpp] } else { 0 };
            cur[i] = match filtr {
                0 => x,
                1 => x.wrapping_add(a),
                2 => x.wrapping_add(b),
                3 => x.wrapping_add(((a as u16 + b as u16) / 2) as u8),
                4 => x.wrapping_add(paeth(a, b, c)),
                _ => return Err(traceback("OSError", "zły filtr PNG")),
            };
        }
        for x in 0..width {
            let base = x * bpp;
            let sample = |ch: usize| -> u8 {
                let off = base + ch * bytes_pp;
                cur[off]
            };
            match color_type {
                0 => {
                    let g = sample(0);
                    rgb.push(g);
                    rgb.push(g);
                    rgb.push(g);
                }
                2 => {
                    rgb.push(sample(0));
                    rgb.push(sample(1));
                    rgb.push(sample(2));
                }
                3 => {
                    let idx = sample(0) as usize;
                    let p = idx * 3;
                    if p + 3 > plte.len() {
                        return Err(traceback("OSError", "zły indeks palety PNG"));
                    }
                    rgb.push(plte[p]);
                    rgb.push(plte[p + 1]);
                    rgb.push(plte[p + 2]);
                }
                4 => {
                    let g = sample(0);
                    rgb.push(g);
                    rgb.push(g);
                    rgb.push(g);
                }
                6 => {
                    rgb.push(sample(0));
                    rgb.push(sample(1));
                    rgb.push(sample(2));
                }
                _ => return Err(traceback("OSError", "nieobsługiwany typ koloru PNG")),
            }
        }
        prev = cur;
    }
    Ok(ObrazRgb {
        w: width,
        h: height,
        px: rgb,
    })
}

pub(crate) fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i32 + b as i32 - c as i32;
    let pa = (p - a as i32).abs();
    let pb = (p - b as i32).abs();
    let pc = (p - c as i32).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Dekoduje serię JPEG jednym procesem ffmpeg (`-f image2pipe -vcodec mjpeg`): setki miniatur pomiaru
/// zamiast setek startów ffmpeg (kolejność i piksele te same co `dekoduj_obraz`).
pub fn dekoduj_jpegi_wsadowo(lista: &[Vec<u8>]) -> Result<Vec<ObrazRgb>, BladSkryptu> {
    if lista.is_empty() {
        return Ok(Vec::new());
    }
    let mut wymiary: Vec<(usize, usize)> = Vec::with_capacity(lista.len());
    let mut razem: usize = 0;
    for dane in lista {
        if dane.len() < 3 || dane[0] != 0xFF || dane[1] != 0xD8 {
            return Err(traceback("OSError", "nieczytelny nagłówek JPEG"));
        }
        let (w, h) = wymiary_jpeg(dane).ok_or_else(|| traceback("OSError", "nieczytelny nagłówek JPEG"))?;
        let rozmiar = w
            .checked_mul(h)
            .and_then(|x| x.checked_mul(3))
            .ok_or_else(|| traceback("OSError", "obraz ma zbyt duże wymiary"))?;
        razem = razem
            .checked_add(rozmiar)
            .ok_or_else(|| traceback("OSError", "obraz ma zbyt duże wymiary"))?;
        wymiary.push((w, h));
    }
    let ffmpeg = wideo_lib::need("ffmpeg").map_err(BladSkryptu::from)?;
    let mut child = Command::new(&ffmpeg)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "image2pipe",
            "-vcodec",
            "mjpeg",
            "-i",
            "-",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&ffmpeg))))?;
    let Some(mut stdin) = child.stdin.take() else {
        return Err(traceback("OSError", "brak strumienia wejścia ffmpeg"));
    };
    let wyjscie = std::thread::scope(|s| {
        let _ = s.spawn(move || {
            for dane in lista {
                if stdin.write_all(dane).is_err() {
                    break;
                }
            }
        });
        child.wait_with_output()
    })
    .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&ffmpeg))))?;
    if !wyjscie_ok(&wyjscie) || wyjscie.stdout.len() < razem {
        let err = String::from_utf8_lossy(&wyjscie.stderr);
        return Err(traceback(
            "OSError",
            format!("ffmpeg nie zdekodował obrazu: {}", ostatnie_znaki(&err, 300)),
        ));
    }
    let mut out = Vec::with_capacity(lista.len());
    let mut off = 0usize;
    for (w, h) in wymiary {
        let n = w * h * 3;
        out.push(ObrazRgb {
            w,
            h,
            px: wyjscie.stdout[off..off + n].to_vec(),
        });
        off += n;
    }
    Ok(out)
}

/// Dekoduje PNG (natywnie, zlib z `flate2`) albo JPEG (ffmpeg `image2pipe`).
pub fn dekoduj_obraz(dane: &[u8]) -> Result<ObrazRgb, BladSkryptu> {
    if dane.len() >= 8 && dane[..8] == b"\x89PNG\r\n\x1a\n"[..] {
        if let Ok(img) = dekoduj_png(dane) {
            return Ok(img);
        }
        if let Some((w, h)) = wymiary_png(dane) {
            return dekoduj_ffmpeg(dane, "png", w, h);
        }
        return Err(traceback("OSError", "uszkodzony PNG"));
    }
    if dane.len() >= 3 && dane[0] == 0xFF && dane[1] == 0xD8 {
        let (w, h) = wymiary_jpeg(dane).ok_or_else(|| traceback("OSError", "nieczytelny nagłówek JPEG"))?;
        return dekoduj_ffmpeg(dane, "mjpeg", w, h);
    }
    Err(traceback("OSError", "nieznany format obrazu (PNG/JPEG)"))
}

pub(crate) fn cubic_filter(x: f64, a: f64) -> f64 {
    let x = x.abs();
    if x < 1.0 {
        ((a + 2.0) * x - (a + 3.0)) * x * x + 1.0
    } else if x < 2.0 {
        (((x - 5.0) * x + 8.0) * x - 4.0) * a
    } else {
        0.0
    }
}

pub(crate) fn wspolczynniki(in_size: usize, out_size: usize) -> Vec<Vec<(usize, f64)>> {
    if in_size == 0 || out_size == 0 {
        return Vec::new();
    }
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
        let mut xmax = (center + support + 0.5) as i64;
        if xmax > in_size as i64 {
            xmax = in_size as i64;
        }
        let ile = (xmax - xmin).max(0) as usize;
        let mut wagi: Vec<(usize, f64)> = Vec::with_capacity(ile);
        let mut ww = 0.0;
        for x in 0..ile {
            let w = cubic_filter((x as f64 + xmin as f64 - center + 0.5) * ss, -0.5);
            wagi.push((xmin as usize + x, w));
            ww += w;
        }
        if ww != 0.0 {
            for (_, w) in &mut wagi {
                *w /= ww;
            }
        }
        out.push(wagi);
    }
    out
}

pub(crate) fn clip8(x: f64) -> u8 {
    let v = (x + 0.5) as i64;
    if v < 0 {
        0
    } else if v > 255 {
        255
    } else {
        v as u8
    }
}

fn resize_rgb(img: &ObrazRgb, out_w: usize, out_h: usize) -> Vec<u8> {
    if out_w == 0 || out_h == 0 {
        return Vec::new();
    }
    if out_w == img.w && out_h == img.h {
        return img.px.clone();
    }
    let wagi_x = wspolczynniki(img.w, out_w);
    let mut tmp = vec![0u8; out_w * img.h * 3];
    for y in 0..img.h {
        for (xx, wagi) in wagi_x.iter().enumerate() {
            let (mut r, mut g, mut b) = (0.0f64, 0.0f64, 0.0f64);
            for &(sx, w) in wagi {
                let i = (y * img.w + sx) * 3;
                r += img.px[i] as f64 * w;
                g += img.px[i + 1] as f64 * w;
                b += img.px[i + 2] as f64 * w;
            }
            let o = (y * out_w + xx) * 3;
            tmp[o] = clip8(r);
            tmp[o + 1] = clip8(g);
            tmp[o + 2] = clip8(b);
        }
    }
    if out_h == img.h {
        return tmp;
    }
    let wagi_y = wspolczynniki(img.h, out_h);
    let mut out = vec![0u8; out_w * out_h * 3];
    for (yy, wagi) in wagi_y.iter().enumerate() {
        for x in 0..out_w {
            let (mut r, mut g, mut b) = (0.0f64, 0.0f64, 0.0f64);
            for &(sy, w) in wagi {
                let i = (sy * out_w + x) * 3;
                r += tmp[i] as f64 * w;
                g += tmp[i + 1] as f64 * w;
                b += tmp[i + 2] as f64 * w;
            }
            let o = (yy * out_w + x) * 3;
            out[o] = clip8(r);
            out[o + 1] = clip8(g);
            out[o + 2] = clip8(b);
        }
    }
    out
}

fn resize_gray(src: &[u8], in_w: usize, in_h: usize, out_w: usize, out_h: usize) -> Vec<u8> {
    if in_w == 0 || in_h == 0 || out_w == 0 || out_h == 0 {
        return Vec::new();
    }
    if out_w == in_w && out_h == in_h {
        return src.to_vec();
    }
    let wagi_x = wspolczynniki(in_w, out_w);
    let mut tmp = vec![0u8; out_w * in_h];
    for y in 0..in_h {
        for (xx, wagi) in wagi_x.iter().enumerate() {
            let mut v = 0.0f64;
            for &(sx, w) in wagi {
                v += src[y * in_w + sx] as f64 * w;
            }
            tmp[y * out_w + xx] = clip8(v);
        }
    }
    if out_h == in_h {
        return tmp;
    }
    let wagi_y = wspolczynniki(in_h, out_h);
    let mut out = vec![0u8; out_w * out_h];
    for (yy, wagi) in wagi_y.iter().enumerate() {
        for x in 0..out_w {
            let mut v = 0.0f64;
            for &(sy, w) in wagi {
                v += tmp[sy * out_w + x] as f64 * w;
            }
            out[yy * out_w + x] = clip8(v);
        }
    }
    out
}

fn mediana_u8(mut vals: Vec<u8>) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_unstable();
    let n = vals.len();
    (vals[n / 2] as f64 + vals[(n - 1) / 2] as f64) / 2.0
}

fn rgb_do_l(r: u8, g: u8, b: u8) -> u8 {
    (((r as u32) * 19595 + (g as u32) * 38470 + (b as u32) * 7471 + 0x8000) >> 16) as u8
}

pub fn obiekt_glowny(jpg: &[u8]) -> Result<f64, BladSkryptu> {
    let img = dekoduj_obraz(jpg)?;
    obiekt_glowny_obraz(&img)
}

pub fn obiekt_glowny_obraz(img: &ObrazRgb) -> Result<f64, BladSkryptu> {
    let min_side = img.w.min(img.h) as f64;
    if min_side <= 0.0 {
        return Ok(0.0);
    }
    let skala = 96.0 / min_side;
    let w = edytor::zaokraglij_do_int(img.w as f64 * skala).max(1) as usize;
    let h = edytor::zaokraglij_do_int(img.h as f64 * skala).max(1) as usize;
    let px = resize_rgb(img, w, h);
    let mut ramka: Vec<[u8; 3]> = Vec::with_capacity(2 * w + 2 * h);
    let pix = |x: usize, y: usize| -> [u8; 3] {
        let i = (y * w + x) * 3;
        [px[i], px[i + 1], px[i + 2]]
    };
    for x in 0..w {
        ramka.push(pix(x, 0));
    }
    for x in 0..w {
        ramka.push(pix(x, h - 1));
    }
    for y in 0..h {
        ramka.push(pix(0, y));
    }
    for y in 0..h {
        ramka.push(pix(w - 1, y));
    }
    let tlo = [
        mediana_u8(ramka.iter().map(|p| p[0]).collect()),
        mediana_u8(ramka.iter().map(|p| p[1]).collect()),
        mediana_u8(ramka.iter().map(|p| p[2]).collect()),
    ];
    let inny = |p: &[u8; 3]| -> bool {
        ((p[0] as f64 - tlo[0]).abs())
            .max((p[1] as f64 - tlo[1]).abs())
            .max((p[2] as f64 - tlo[2]).abs())
            > 40.0
    };
    let mut maska = vec![false; w * h];
    let mut maska_count = 0usize;
    for i in 0..(w * h) {
        let p = [px[i * 3], px[i * 3 + 1], px[i * 3 + 2]];
        if inny(&p) {
            maska[i] = true;
            maska_count += 1;
        }
    }
    let ramka_inne = ramka.iter().filter(|p| inny(p)).count();
    if maska_count as f64 > 0.85 * (w * h) as f64 || ramka_inne as f64 > 0.5 * ramka.len() as f64 {
        return Ok(1.0);
    }
    let mut parent: Vec<usize> = vec![0];
    let mut odcinki: Vec<(i64, i64, i64, usize)> = Vec::new();
    let mut poprzednie: Vec<(i64, i64, usize)> = Vec::new();
    for y in 0..h {
        let mut biezace: Vec<(i64, i64, usize)> = Vec::new();
        let mut x = 0usize;
        while x < w {
            if !maska[y * w + x] {
                x += 1;
                continue;
            }
            let x0 = x;
            while x < w && maska[y * w + x] {
                x += 1;
            }
            let nid = parent.len();
            parent.push(nid);
            for &(a0, a1, pid) in &poprzednie {
                if a0 <= x as i64 && x0 as i64 <= a1 {
                    let ra = szukaj(&mut parent, nid);
                    let rb = szukaj(&mut parent, pid);
                    if ra != rb {
                        parent[ra] = rb;
                    }
                }
            }
            biezace.push((x0 as i64, x as i64, nid));
            odcinki.push((y as i64, x0 as i64, x as i64, nid));
        }
        poprzednie = biezace;
    }
    let mut ramki: Vec<[i64; 5]> = Vec::new();
    let mut indeks: HashMap<usize, usize> = HashMap::new();
    for &(y, x0, x1, nid) in &odcinki {
        let root = szukaj(&mut parent, nid);
        if let Some(&idx) = indeks.get(&root) {
            let r = &mut ramki[idx];
            r[0] = r[0].min(x0);
            r[1] = r[1].min(y);
            r[2] = r[2].max(x1);
            r[3] = r[3].max(y + 1);
            r[4] += x1 - x0;
        } else {
            let idx = ramki.len();
            indeks.insert(root, idx);
            ramki.push([x0, y, x1, y + 1, x1 - x0]);
        }
    }
    let mut pudla: Vec<[i64; 4]> = ramki
        .iter()
        .filter(|r| r[4] >= 3)
        .map(|r| [r[0], r[1], r[2], r[3]])
        .collect();
    pudla.sort_by(|a, b| {
        let aa = (a[2] - a[0]) * (a[3] - a[1]);
        let ab = (b[2] - b[0]) * (b[3] - b[1]);
        ab.cmp(&aa)
    });
    pudla.truncate(150);
    let mut zmiana = true;
    while zmiana {
        zmiana = false;
        let mut a = 0usize;
        while a < pudla.len() {
            let mut b = a + 1;
            while b < pudla.len() {
                let p = pudla[a];
                let q = pudla[b];
                let hp = p[3] - p[1];
                let hq = q[3] - q[1];
                let wspolne = p[3].min(q[3]) - p[1].max(q[1]);
                let przerwa = p[0].max(q[0]) - p[2].min(q[2]);
                if (wspolne as f64) >= 0.5 * hp.min(hq) as f64 && (przerwa as f64) <= 0.6 * hp.max(hq) as f64 {
                    pudla[a] = [p[0].min(q[0]), p[1].min(q[1]), p[2].max(q[2]), p[3].max(q[3])];
                    pudla.remove(b);
                    zmiana = true;
                    break;
                }
                b += 1;
            }
            if zmiana {
                break;
            }
            a += 1;
        }
    }
    if pudla.is_empty() {
        return Ok(0.0);
    }
    let mut naj = 0.0f64;
    for r in &pudla {
        let wys = (r[3] - r[1]) as f64;
        let szer = (r[2] - r[0]) as f64;
        let val = wys.max(szer.min(4.0 * wys) / 2.5);
        if val > naj {
            naj = val;
        }
    }
    Ok(edytor::zaokraglij(1.0f64.min(naj / w.min(h) as f64), 3))
}

fn szukaj(parent: &mut [usize], mut a: usize) -> usize {
    while parent[a] != a {
        parent[a] = parent[parent[a]];
        a = parent[a];
    }
    a
}

fn roznica_miniatur(a: &[u8], b: &[u8]) -> f64 {
    let n = a.len().min(b.len());
    let mut suma: u64 = 0;
    for i in 0..n {
        suma += (a[i] as i64 - b[i] as i64).unsigned_abs();
    }
    suma as f64 / (255.0 * a.len().max(1) as f64)
}

pub fn ruch_kadru(miniatury: &[Vec<u8>]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for i in 0..miniatury.len() {
        let m = &miniatury[i];
        let mut d = Map::new();
        if i > 0 && miniatury[i - 1].len() == m.len() {
            let prev = &miniatury[i - 1];
            let mut zmienione = 0usize;
            for (x, y) in m.iter().zip(prev.iter()) {
                if (*x as i16 - *y as i16).abs() > 26 {
                    zmienione += 1;
                }
            }
            d.insert(
                "czesc".to_owned(),
                f64_value(edytor::zaokraglij(zmienione as f64 / m.len().max(1) as f64, 4)),
            );
            let koniec = miniatury.len().min(i + 4);
            let mut dalej: Vec<&Vec<u8>> = Vec::new();
            for p in &miniatury[(i + 1)..koniec] {
                if p.len() == m.len() {
                    dalej.push(p);
                }
            }
            if !dalej.is_empty() {
                let mut min_roz = f64::INFINITY;
                for x in dalej {
                    let r = roznica_miniatur(prev, x);
                    if r < min_roz {
                        min_roz = r;
                    }
                }
                d.insert("powrot".to_owned(), f64_value(edytor::zaokraglij(min_roz, 5)));
            }
        }
        out.push(Value::Object(d));
    }
    if miniatury.len() > 1 && miniatury[0].len() == miniatury[miniatury.len() - 1].len() {
        let r = roznica_miniatur(&miniatury[0], &miniatury[miniatury.len() - 1]);
        if let Some(Value::Object(last)) = out.last_mut() {
            last.insert("do_poczatku".to_owned(), f64_value(edytor::zaokraglij(r, 5)));
        }
    }
    out
}

pub fn tlo_wokol(jpg: &[u8], bbox: (f64, f64, f64, f64), skala: f64) -> Result<Option<(f64, f64, f64)>, BladSkryptu> {
    let img = dekoduj_obraz(jpg)?;
    Ok(tlo_wokol_obraz(&img, bbox, skala))
}

pub fn tlo_wokol_obraz(img: &ObrazRgb, bbox: (f64, f64, f64, f64), skala: f64) -> Option<(f64, f64, f64)> {
    let x0 = edytor::zaokraglij_do_int(bbox.0 * skala);
    let y0 = edytor::zaokraglij_do_int(bbox.1 * skala);
    let x1 = edytor::zaokraglij_do_int(bbox.2 * skala);
    let y1 = edytor::zaokraglij_do_int(bbox.3 * skala);
    let w = img.w as i64;
    let h = img.h as i64;
    let prostokaty = [
        (x0 - 6, y0 - 6, x1 + 6, y0 - 2),
        (x0 - 6, y1 + 2, x1 + 6, y1 + 6),
        (x0 - 6, y0 - 2, x0 - 2, y1 + 2),
        (x1 + 2, y0 - 2, x1 + 6, y1 + 2),
    ];
    let mut pr = Vec::new();
    let mut pg = Vec::new();
    let mut pb = Vec::new();
    for (a, b, c, d) in prostokaty {
        let a = a.max(0).min(w);
        let b = b.max(0).min(h);
        let c = c.max(0).min(w);
        let d = d.max(0).min(h);
        if c > a && d > b {
            for y in b..d {
                for x in a..c {
                    let i = ((y * w + x) * 3) as usize;
                    pr.push(img.px[i]);
                    pg.push(img.px[i + 1]);
                    pb.push(img.px[i + 2]);
                }
            }
        }
    }
    if pr.is_empty() {
        return None;
    }
    Some((mediana_u8(pr), mediana_u8(pg), mediana_u8(pb)))
}

pub type LumaZmiana = (f64, Option<f64>, Option<f64>, Vec<u8>);

pub fn luma_i_zmiana(jpg: &[u8], poprzednia: Option<&[u8]>) -> Result<LumaZmiana, BladSkryptu> {
    let img = dekoduj_obraz(jpg)?;
    luma_i_zmiana_obraz(&img, poprzednia)
}

pub fn luma_i_zmiana_obraz(img: &ObrazRgb, poprzednia: Option<&[u8]>) -> Result<LumaZmiana, BladSkryptu> {
    if img.w == 0 || img.h == 0 {
        return Err(traceback("OSError", "pusty obraz"));
    }
    let mut gray = Vec::with_capacity(img.w * img.h);
    for px in img.px.as_chunks::<3>().0 {
        gray.push(rgb_do_l(px[0], px[1], px[2]));
    }
    let out_w = 96usize;
    let out_h = edytor::zaokraglij_do_int(96.0 * img.h as f64 / img.w as f64).max(1) as usize;
    let data = resize_gray(&gray, img.w, img.h, out_w, out_h);
    if data.is_empty() {
        return Ok((0.0, None, None, data));
    }
    let luma = data.iter().map(|&v| v as u64).sum::<u64>() as f64 / (255.0 * data.len() as f64);
    let Some(pop) = poprzednia else {
        return Ok((luma, None, None, data));
    };
    if pop.len() != data.len() {
        return Ok((luma, None, None, data));
    }
    let mut suma: u64 = 0;
    let mut maks = 0u64;
    for (a, b) in data.iter().zip(pop.iter()) {
        let d = (*a as i64 - *b as i64).unsigned_abs();
        suma += d;
        if d > maks {
            maks = d;
        }
    }
    Ok((
        luma,
        Some(suma as f64 / (255.0 * data.len() as f64)),
        Some(maks as f64 / 255.0),
        data,
    ))
}

// ---------------------------------------------------------------- odcisk, wyjątki, werdykt

fn zbierz_pliki(katalog: &Path, out: &mut Vec<PathBuf>) -> Result<(), BladSkryptu> {
    let rd = match fs::read_dir(katalog) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(BladSkryptu::from(Blad::systemu(e, katalog))),
    };
    for entry in rd {
        let entry = entry.map_err(|e| BladSkryptu::from(Blad::systemu(e, katalog)))?;
        let p = entry.path();
        let symlink = entry.file_type().map(|t| t.is_symlink()).unwrap_or(false);
        out.push(p.clone());
        if p.is_dir() && !symlink {
            zbierz_pliki(&p, out)?;
        }
    }
    Ok(())
}

fn czesci_pominiete(rel: &Path) -> bool {
    let Some(parent) = rel.parent() else {
        return false;
    };
    parent.components().any(|c| {
        if let std::path::Component::Normal(os) = c {
            let s = os.to_string_lossy();
            POMIN_W_ODCISKU.iter().any(|x| *x == s.as_ref())
        } else {
            false
        }
    })
}

pub fn odcisk(anim: &Path, ustawienia: &Value) -> Result<String, BladSkryptu> {
    let resolved = edytor::resolve_sciezki(anim);
    let root = resolved
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut pliki: Vec<PathBuf> = Vec::new();
    zbierz_pliki(&root, &mut pliki)?;
    pliki.sort_by_key(|p| edytor::tekst_sciezki(p));
    let mut h = Sha256::new();
    for p in pliki {
        if !p.is_file() {
            continue;
        }
        let Ok(rel) = p.strip_prefix(&root) else {
            continue;
        };
        if czesci_pominiete(rel) {
            continue;
        }
        let suf = edytor::sufiks_sciezki(&p).to_lowercase();
        if WYJSCIA_EXT.contains(&suf.as_str()) {
            continue;
        }
        let nazwa = edytor::nazwa_sciezki(&p);
        if nazwa.starts_with("pomiar") && (nazwa.ends_with(".json") || nazwa.ends_with(".md")) {
            continue;
        }
        let meta = fs::metadata(&p).map_err(|e| BladSkryptu::from(Blad::systemu(e, &p)))?;
        if meta.len() > 50_000_000 {
            continue;
        }
        h.update(edytor::as_posix(rel).as_bytes());
        let dane = fs::read(&p).map_err(|e| BladSkryptu::from(Blad::systemu(e, &p)))?;
        let skrot = Sha256::digest(&dane);
        h.update(&skrot[..]);
    }
    let tekst = fjson::dumps(ustawienia, false, true, None);
    h.update(tekst.as_bytes());
    let digest = h.finalize();
    Ok(hex_bajty(&digest[..]))
}

pub fn wyjatki(lista: &[String]) -> Result<Vec<Value>, BladSkryptu> {
    let mut out = Vec::new();
    for w in lista {
        let (lewa, powod) = match w.split_once('=') {
            Some((a, b)) => (a, b),
            None => (w.as_str(), ""),
        };
        let (kod, tekst) = match lewa.split_once('@') {
            Some((a, b)) => (a, b),
            None => (lewa, ""),
        };
        let powod = powod.trim();
        if powod.chars().count() < 15 {
            return Err(BladSkryptu::SystemExit(format!(
                "wyjątek {}: podaj powód (co najmniej 15 znaków), np. czas_czytania@Logo=znak marki, nie do czytania",
                system::repr_napisu(w)
            )));
        }
        let mut m = Map::new();
        m.insert("kod".to_owned(), Value::String(kod.trim().to_owned()));
        m.insert("tekst".to_owned(), Value::String(tekst.trim().to_owned()));
        m.insert("powod".to_owned(), Value::String(powod.to_owned()));
        out.push(Value::Object(m));
    }
    Ok(out)
}

pub fn zastosuj_wyjatki(ustalenia: &mut [Value], wyj: &[Value]) {
    for u in ustalenia.iter_mut() {
        let (u_kod, u_tekst) = match u.as_object() {
            Some(u_obj) => (
                u_obj.get("kod").and_then(Value::as_str).unwrap_or("").to_owned(),
                u_obj
                    .get("tekst")
                    .filter(|v| fjson::prawdziwa(v))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_lowercase(),
            ),
            None => continue,
        };
        let mut znaleziony: Option<String> = None;
        for w in wyj {
            let Some(w_obj) = w.as_object() else {
                continue;
            };
            let w_kod = w_obj.get("kod").and_then(Value::as_str).unwrap_or("");
            if u_kod != w_kod {
                continue;
            }
            let w_tekst = w_obj.get("tekst").and_then(Value::as_str).unwrap_or("");
            if !w_tekst.is_empty() && !u_tekst.contains(&w_tekst.to_lowercase()) {
                continue;
            }
            znaleziony = Some(w_obj.get("powod").and_then(Value::as_str).unwrap_or("").to_owned());
            break;
        }
        if let Some(powod) = znaleziony
            && let Some(u_obj) = u.as_object_mut()
        {
            u_obj.insert("wyjatek".to_owned(), Value::String(powod));
        }
    }
}

pub fn werdykt(ustalenia: &[Value]) -> Value {
    let mut bledy = 0usize;
    let mut ostrzezenia = 0usize;
    let mut wyjatki_n = 0usize;
    for u in ustalenia {
        let waga = u.get("waga").and_then(Value::as_str).unwrap_or("");
        let wyjatek = u.get("wyjatek").is_some_and(fjson::prawdziwa);
        if wyjatek {
            wyjatki_n += 1;
        }
        if waga == "blad" && !wyjatek {
            bledy += 1;
        }
        if waga == "ostrz" && !wyjatek {
            ostrzezenia += 1;
        }
    }
    let mut m = Map::new();
    m.insert("bledy".to_owned(), Value::from(bledy as i64));
    m.insert("ostrzezenia".to_owned(), Value::from(ostrzezenia as i64));
    m.insert("wyjatki".to_owned(), Value::from(wyjatki_n as i64));
    m.insert("ok".to_owned(), Value::Bool(bledy == 0));
    Value::Object(m)
}

pub fn aktualnosc(anim: &Path, raport: &Value) -> Result<Vec<String>, BladSkryptu> {
    let mut powody: Vec<String> = Vec::new();
    let ustawienia = raport
        .get("ustawienia")
        .filter(|v| fjson::prawdziwa(v))
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let od = odcisk(anim, &ustawienia)?;
    if raport.get("odcisk").and_then(Value::as_str) != Some(od.as_str()) {
        powody.push("pliki animacji albo ustawienia zmieniły się po pomiarze: zmierz ponownie".to_owned());
    }
    if let Some(f) = ustawienia.get("fakty").filter(|v| fjson::prawdziwa(v)) {
        let plik = f.get("plik").and_then(Value::as_str).unwrap_or("");
        let zmienil = if !Path::new(plik).is_file() {
            true
        } else {
            match fakty_info(Some(Path::new(plik)))? {
                Some(info) => info.get("sha").and_then(Value::as_str) != f.get("sha").and_then(Value::as_str),
                None => true,
            }
        };
        if zmienil {
            powody.push("fakty.json zmienił się po pomiarze (liczby na ekranie): zmierz ponownie".to_owned());
        }
    } else {
        let resolved = edytor::resolve_sciezki(anim);
        let rodzic = resolved
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        if wideo_lib::znajdz_fakty([rodzic]).is_some() {
            powody.push(
                "obok animacji jest fakty.json, a pomiar był bez niego (liczby na ekranie): zmierz ponownie".to_owned(),
            );
        }
    }
    let pok = raport.get("pokrycie").filter(|v| fjson::prawdziwa(v));
    let pelne = pok.and_then(|p| p.get("pelne")).is_some_and(fjson::prawdziwa);
    if !pelne {
        let tryb = match pok.and_then(|p| p.get("tryb")) {
            Some(v) => fjson::tekst_pythona(v),
            None => "?".to_owned(),
        };
        let hz = match pok.and_then(|p| p.get("hz")) {
            Some(v) => fjson::tekst_pythona(v),
            None => "?".to_owned(),
        };
        powody.push(format!(
            "pomiar niepełny (tryb {tryb}, {hz} próbek/s): do oddania --tryb pelny"
        ));
    }
    let wer = raport.get("werdykt").filter(|v| fjson::prawdziwa(v));
    let ok = wer.and_then(|w| w.get("ok")).is_some_and(fjson::prawdziwa);
    if !ok {
        let bledy = match wer.and_then(|w| w.get("bledy")) {
            Some(v) => fjson::tekst_pythona(v),
            None => "?".to_owned(),
        };
        powody.push(format!(
            "błędy bez wyjątku: {bledy} (popraw albo opisz świadomy wyjątek)"
        ));
    }
    Ok(powody)
}

pub fn podsumowanie_md(raport: &Value) -> String {
    let w = raport.get("werdykt").cloned().unwrap_or(Value::Null);
    let ok = w.get("ok").is_some_and(fjson::prawdziwa);
    let znak = if ok { "✓" } else { "✗" };
    let bledy = match w.get("bledy") {
        Some(v) => fjson::tekst_pythona(v),
        None => "?".to_owned(),
    };
    let ostrzezenia = match w.get("ostrzezenia") {
        Some(v) => fjson::tekst_pythona(v),
        None => "?".to_owned(),
    };
    let wyjatki = match w.get("wyjatki") {
        Some(v) => fjson::tekst_pythona(v),
        None => "?".to_owned(),
    };
    let plik = match raport.get("plik") {
        Some(v) => fjson::tekst_pythona(v),
        None => "?".to_owned(),
    };
    let pokrycie = raport.get("pokrycie").cloned().unwrap_or(Value::Null);
    let probek = match pokrycie.get("probek") {
        Some(v) => fjson::tekst_pythona(v),
        None => "?".to_owned(),
    };
    let hz = match pokrycie.get("hz").and_then(Value::as_f64) {
        Some(v) => edytor::py_g(v),
        None => match pokrycie.get("hz") {
            Some(v) => fjson::tekst_pythona(v),
            None => "?".to_owned(),
        },
    };
    let tryb = match pokrycie.get("tryb") {
        Some(v) => fjson::tekst_pythona(v),
        None => "?".to_owned(),
    };
    let mut l: Vec<String> = vec![
        format!("# Pomiar animacji: {plik}"),
        String::new(),
        format!(
            "{znak} błędy {bledy}, ostrzeżenia {ostrzezenia}, wyjątki {wyjatki} · {probek} próbek, {hz}/s, tryb {tryb}"
        ),
        String::new(),
    ];
    let mut ustalenia: Vec<&Value> = raport
        .get("ustalenia")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    ustalenia.sort_by(|a, b| {
        let wa = a.get("waga").and_then(Value::as_str) != Some("blad");
        let wb = b.get("waga").and_then(Value::as_str) != Some("blad");
        let oa = a.get("od").and_then(Value::as_f64).unwrap_or(0.0);
        let ob = b.get("od").and_then(Value::as_f64).unwrap_or(0.0);
        wa.cmp(&wb).then_with(|| oa.total_cmp(&ob))
    });
    for u in ustalenia {
        let waga = u.get("waga").and_then(Value::as_str).unwrap_or("");
        let wyjatek = u.get("wyjatek").filter(|v| fjson::prawdziwa(v));
        let znak = if wyjatek.is_some() {
            "◇"
        } else if waga == "blad" {
            "✗"
        } else {
            "⚠"
        };
        let od = u.get("od").and_then(Value::as_f64).unwrap_or(0.0);
        let do_ = u.get("do").and_then(Value::as_f64).unwrap_or(0.0);
        let kod = match u.get("kod") {
            Some(v) => fjson::tekst_pythona(v),
            None => "?".to_owned(),
        };
        let opis = match u.get("opis") {
            Some(v) => fjson::tekst_pythona(v),
            None => "?".to_owned(),
        };
        let poprawka = match u.get("poprawka") {
            Some(v) => fjson::tekst_pythona(v),
            None => "?".to_owned(),
        };
        let mut linia = format!("- {znak} {od:.1}–{do_:.1} s `{kod}`: {opis} → {poprawka}");
        if let Some(wyj) = wyjatek {
            linia.push_str(&format!(" (wyjątek: {})", fjson::tekst_pythona(wyj)));
        }
        l.push(linia);
    }
    if let Some(cz) = raport.get("czcionki_brak").and_then(Value::as_array)
        && !cz.is_empty()
    {
        let lista = cz.iter().map(fjson::tekst_pythona).collect::<Vec<_>>().join(", ");
        l.push(format!("- kroje niedostępne: {lista}"));
    }
    let mut out = l.join("\n");
    out.push('\n');
    out
}
