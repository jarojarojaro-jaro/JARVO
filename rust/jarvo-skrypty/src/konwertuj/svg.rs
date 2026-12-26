//! Wymiary SVG dla zrzutu PNG przez Chromium.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::granice::WzorzecGranic;
use jarvo_fundament::wzor_py::wzor_py;

use super::formaty::{nowy_rozmiar, parse_rozmiar, Opcje};
use super::narzedzia::{poczatek, Blad};

pub(crate) const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const SVG_DOMYSLNY: (f64, f64) = (300.0, 150.0);
const MAX_BOK_SVG: i64 = 16384;
const MAX_PIKSELI_SVG: f64 = 64_000_000.0;

static SVG_KORZEN: LazyLock<WzorzecGranic> =
    LazyLock::new(|| WzorzecGranic::nowy(r"(?is)<svg\b([^>]*)>"));
static ATRYBUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&wzor_py(r#"([\w:.-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')"#)).unwrap()
});
static DLUGOSC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&wzor_py(
        r"(?i)^\s*([0-9]*\.?[0-9]+(?:e[-+]?\d+)?)\s*(px|pt|pc|mm|cm|in|q)?\s*$",
    ))
    .unwrap()
});
static VIEWBOX_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^-?(?:\d+\.?\d*|\.\d+)$").unwrap());
static VIEWBOX_SPLIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"[\s,]+")).unwrap());

fn jednostka(nazwa: &str) -> f64 {
    match nazwa {
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        "mm" => 96.0 / 25.4,
        "cm" => 96.0 / 2.54,
        "in" => 96.0,
        "q" => 96.0 / 101.6,
        _ => 1.0,
    }
}

fn dlugosc_svg(v: Option<&str>) -> Option<f64> {
    let v = v?;
    let m = DLUGOSC.captures(v)?;
    let liczba: f64 = m[1].parse().ok()?;
    let jedn = m.get(2).map_or("", |x| x.as_str()).to_lowercase();
    let x = liczba * jednostka(&jedn);
    if x > 0.0 { Some(x) } else { None }
}

pub(crate) fn rozmiar_svg(src: &Path) -> Result<(f64, f64), Blad> {
    let dane = poczatek(src, 1 << 16);
    let poczatek_tekst = String::from_utf8_lossy(&dane);
    let Some(m) = SVG_KORZEN.captures(&poczatek_tekst) else {
        return Err(Blad(dw!(
            "{}: to nie wygląda na SVG (brak znacznika <svg>).",
            "{}: this does not look like an SVG (no <svg> tag).",
            super::formaty::nazwa_pliku(src)
        )));
    };
    let mut atr: HashMap<String, String> = HashMap::new();
    let atrybuty = m.get(1).map(|x| x.as_str()).unwrap_or("");
    for cap in ATRYBUT.captures_iter(atrybuty) {
        let klucz = cap[1].to_lowercase();
        let wartosc = if let Some(a) = cap.get(2) {
            a.as_str().to_owned()
        } else {
            cap.get(3).map_or_else(String::new, |b| b.as_str().to_owned())
        };
        atr.insert(klucz, wartosc);
    }
    let w = dlugosc_svg(atr.get("width").map(String::as_str));
    let h = dlugosc_svg(atr.get("height").map(String::as_str));
    let vb_tekst = atr.get("viewbox").map_or("", String::as_str).trim();
    let vb: Vec<f64> = VIEWBOX_SPLIT
        .split(vb_tekst)
        .filter(|x| VIEWBOX_TOKEN.is_match(x))
        .filter_map(|x| x.parse::<f64>().ok())
        .collect();
    let proporcja = if vb.len() == 4 && vb[2] > 0.0 && vb[3] > 0.0 {
        Some(vb[2] / vb[3])
    } else {
        None
    };
    if let (Some(w), Some(h)) = (w, h) {
        return Ok((w, h));
    }
    if let Some(p) = proporcja {
        if let Some(w) = w {
            return Ok((w, w / p));
        }
        if let Some(h) = h {
            return Ok((h * p, h));
        }
        return Ok((vb[2], vb[3]));
    }
    Ok((
        w.unwrap_or(SVG_DOMYSLNY.0),
        h.unwrap_or(SVG_DOMYSLNY.1),
    ))
}

pub(crate) fn wymiary_zrzutu(src: &Path, opt: &Opcje) -> Result<(i64, i64), Blad> {
    let (w, h) = rozmiar_svg(src)?;
    let w0 = (w.round_ties_even() as i64).max(1);
    let h0 = (h.round_ties_even() as i64).max(1);
    let spec = parse_rozmiar(opt.rozmiar.as_deref())?;
    let (w, h) = nowy_rozmiar(w0, h0, spec);
    let k = (1.0_f64)
        .min(MAX_BOK_SVG as f64 / w.max(h) as f64)
        .min((MAX_PIKSELI_SVG / (w as f64 * h as f64)).sqrt());
    Ok((
        ((w as f64 * k).round_ties_even() as i64).max(1),
        ((h as f64 * k).round_ties_even() as i64).max(1),
    ))
}
