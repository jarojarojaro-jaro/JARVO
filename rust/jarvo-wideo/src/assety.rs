//! `jarvo skrypt assety`: prawdziwe assety produktu ze strony (zrzuty, logo, kolory, fonty, marka, zrzut do filmowania).
//! Port 1:1 bez Pythona i PyO3; przeglądarka przez `crate::przegladarka` (sterowanie z `html_wideo`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::json as fjson;
use jarvo_fundament::system;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor;
use crate::html_wideo::{self, urljoin_py, urlsplit_py};
use crate::przegladarka::{OpcjeStrony, OpcjeZrzutu, Przegladarka};

const KAFEL_MAX_PX: f64 = 12000.0;
const WYSOKOSC_MAX: i64 = 12000;

const ZBIERZ_JS: &str = r#"
() => {
  const count = (m, k) => m.set(k, (m.get(k) || 0) + 1);
  const colors = new Map(), fonts = new Map();
  const els = [...document.querySelectorAll('body *')].slice(0, 4000);
  for (const el of els) {
    const r = el.getBoundingClientRect(); if (r.width * r.height < 4) continue;
    const cs = getComputedStyle(el);
    for (const p of ['color', 'backgroundColor', 'borderTopColor']) {
      const v = cs[p]; if (!v || v === 'rgba(0, 0, 0, 0)' || v === 'transparent') continue;
      if (p === 'borderTopColor' && cs.borderTopWidth === '0px') continue;
      count(colors, v);
    }
    if (el.childNodes.length && [...el.childNodes].some(n => n.nodeType === 3 && n.textContent.trim()))
      count(fonts, cs.fontFamily.split(',')[0].replace(/["']/g, '').trim() + ' ' + cs.fontWeight);
  }
  const abs = (u) => { try { return new URL(u, location.href).href; } catch { return null; } };
  const logos = [];
  for (const sel of ['header svg', 'header img', 'nav img', 'nav svg', '[class*=logo] img', '[class*=logo] svg', 'a[href="/"] img', 'a[href="/"] svg'])
    for (const el of document.querySelectorAll(sel)) {
      if (el.tagName.toLowerCase() === 'svg') logos.push({typ: 'svg', svg: el.outerHTML.slice(0, 200000)});
      else if (el.src) logos.push({typ: 'img', url: abs(el.currentSrc || el.src)});
      if (logos.length > 4) break;
    }
  const icons = [...document.querySelectorAll('link[rel*=icon], link[rel=apple-touch-icon]')].map(l => abs(l.href));
  const meta = (n) => (document.querySelector(`meta[property="${n}"], meta[name="${n}"]`) || {}).content || null;
  return {tytul: document.title, opis: meta('description') || meta('og:description'), og_image: abs(meta('og:image') || ''),
          kolory: [...colors].sort((a, b) => b[1] - a[1]).slice(0, 16), fonty: [...fonts].sort((a, b) => b[1] - a[1]).slice(0, 8),
          logo: logos, ikony: icons};
}
"#;
const MARKA_JS: &str = r#"
() => {
  const solid = c => !!c && c !== 'transparent' && !/^rgba\(.*,\s*0(\.0+)?\)$/.test(c);
  const add = (m, k, w) => { if (k) m.set(k, (m.get(k) || 0) + w); };
  const top = (m, n = 12) => [...m].sort((a, b) => b[1] - a[1]).slice(0, n);
  const vis = (el, cs, r) => r.width > 2 && r.height > 2 && cs.visibility !== 'hidden' && cs.display !== 'none' && +cs.opacity > 0.05;
  let strona = null;
  for (const el of [document.body, document.documentElement]) {
    const c = getComputedStyle(el).backgroundColor; if (solid(c)) { strona = c; break; }
  }
  const BTN = 'button, [role=button], input[type=submit], input[type=button], a[class*=btn], a[class*=button], a[class*=cta], .btn, .button';
  const POLE = 'input:not([type=submit]):not([type=button]):not([type=checkbox]):not([type=radio]):not([type=hidden]), textarea, select';
  const pow = new Map(), txt = new Map(), btn = new Map(), pola = new Map(), ram = new Map(), linki = new Map();
  const rad = {przycisk: new Map(), karta: new Map(), pole: new Map()}, cien = new Map(), szer = new Map();
  const vw = innerWidth, vh = innerHeight;
  for (const el of [...document.querySelectorAll('body *')].slice(0, 6000)) {
    const cs = getComputedStyle(el), r = el.getBoundingClientRect();
    if (!vis(el, cs, r)) continue;
    const area = r.width * r.height, bg = cs.backgroundColor;
    if (el.matches(BTN)) {
      if (solid(bg)) add(btn, bg + '|' + cs.color, 1);
      add(rad.przycisk, cs.borderTopLeftRadius + '|' + Math.round(r.height), 1);
      continue;
    }
    if (el.matches(POLE)) {
      add(pola, solid(bg) ? bg : null, 1); add(rad.pole, cs.borderTopLeftRadius, 1);
      if (cs.borderTopWidth !== '0px' && solid(cs.borderTopColor)) add(ram, cs.borderTopColor, 1);
      continue;
    }
    if (el.tagName === 'A' && solid(cs.color)) add(linki, cs.color, 1);
    if (solid(bg) && area > 6000) add(pow, bg, area);
    const karta = area > 12000 && area < vw * vh * 0.6 && (solid(bg) || cs.boxShadow !== 'none' || cs.borderTopWidth !== '0px');
    if (karta) {
      add(rad.karta, cs.borderTopLeftRadius, 1);
      if (cs.boxShadow !== 'none') add(cien, cs.boxShadow, 1);
    }
    if (cs.borderTopWidth !== '0px' && cs.borderTopStyle !== 'none' && solid(cs.borderTopColor)) add(ram, cs.borderTopColor, 1);
    const tekst = [...el.childNodes].filter(n => n.nodeType === 3).map(n => n.textContent.trim()).join('');
    if (tekst) add(txt, cs.color, tekst.length);
    const lewo = r.left, prawo = vw - r.right;
    if (r.width > 480 && r.width < vw - 40 && Math.abs(lewo - prawo) < 4) add(szer, Math.round(r.width), 1);
  }
  const krój = {};
  for (const [nazwa, sel] of [['h1', 'h1'], ['h2', 'h2'], ['h3', 'h3'], ['tekst', 'p, li'], ['maly', 'small, figcaption, .caption'], ['przycisk', BTN]]) {
    const m = new Map();
    for (const el of [...document.querySelectorAll(sel)].slice(0, 400)) {
      const cs = getComputedStyle(el), r = el.getBoundingClientRect();
      if (!vis(el, cs, r) || !el.textContent.trim()) continue;
      const lh = cs.lineHeight === 'normal' ? 'normal' : (parseFloat(cs.lineHeight) / parseFloat(cs.fontSize)).toFixed(2);
      add(m, JSON.stringify({font: cs.fontFamily.split(',')[0].replace(/["']/g, '').trim(), px: Math.round(parseFloat(cs.fontSize)),
                             waga: +cs.fontWeight, interlinia: lh, odstep: cs.letterSpacing,
                             wielkie: cs.textTransform === 'uppercase'}), el.textContent.trim().length);
    }
    const t = top(m, 1)[0];
    if (t) krój[nazwa] = JSON.parse(t[0]);
  }
  return {strona, powierzchnie: top(pow), teksty: top(txt), przyciski: top(btn).map(([k, n]) => [...k.split('|'), n]),
          pola: top(pola), obramowania: top(ram), linki: top(linki), kroj: krój,
          promienie: {przycisk: top(rad.przycisk, 5).map(([k, n]) => [...k.split('|'), n]), karta: top(rad.karta, 5), pole: top(rad.pole, 5)},
          cienie: top(cien, 3), szerokosci: top(szer, 5), szer_okna: vw};
}
"#;
const PRZYGOTUJ_JS: &str = r#"
() => {
  const COOKIE = /cookie|ciasteczk|consent|zgod[ay] na|rodo|gdpr|prywatno/i;
  const ZNANE = '#onetrust-consent-sdk, #onetrust-banner-sdk, #CybotCookiebotDialog, .cc-window, .cky-consent-container, '
              + '#usercentrics-root, .fc-consent-root, #cmpbox, #cmpwrapper, .qc-cmp2-container, #didomi-host';
  let ukryte = 0, przypiete = 0;
  for (const el of document.querySelectorAll(ZNANE)) { el.style.setProperty('display', 'none', 'important'); ukryte++; }
  for (const el of document.querySelectorAll('body *')) {
    const cs = getComputedStyle(el);
    if ((cs.position !== 'fixed' && cs.position !== 'sticky') || cs.display === 'none') continue;
    const r = el.getBoundingClientRect();
    if (COOKIE.test((el.innerText || '').slice(0, 2000)) && el.querySelector('button, a, [role=button]') && r.height < innerHeight * 0.9) {
      el.style.setProperty('display', 'none', 'important'); ukryte++; continue;
    }
    el.style.setProperty('position', cs.position === 'fixed' && r.height >= innerHeight * 0.9 ? 'absolute' : 'static', 'important');
    przypiete++;
  }
  for (const d of document.querySelectorAll('dialog[open]')) if (COOKIE.test(d.innerText || '')) { d.close(); ukryte++; }
  document.documentElement.style.setProperty('overflow', 'visible', 'important');
  document.body.style.setProperty('overflow', 'visible', 'important');
  for (const img of document.querySelectorAll('img[loading=lazy]')) img.loading = 'eager';
  return {ukryte, przypiete};
}
"#;
const CELE_JS: &str = r#"
(limit) => {
  const vis = (el) => { const cs = getComputedStyle(el), r = el.getBoundingClientRect();
    return r.width > 4 && r.height > 4 && cs.visibility !== 'hidden' && cs.display !== 'none' && +cs.opacity > 0.05; };
  const box = (el) => { const r = el.getBoundingClientRect();
    return {x: Math.round(r.left + scrollX), y: Math.round(r.top + scrollY), w: Math.round(r.width), h: Math.round(r.height)}; };
  const tekst = (el) => (el.innerText || el.getAttribute('aria-label') || el.getAttribute('alt') || '').replace(/\s+/g, ' ').trim().slice(0, 80);
  const ramkaTekstu = (el) => { const r = document.createRange(); r.selectNodeContents(el); const b = r.getBoundingClientRect();
    return b.width > 0 ? {x: Math.round(b.left + scrollX), y: Math.round(b.top + scrollY), w: Math.round(b.width), h: Math.round(b.height)} : null; };
  const maxY = limit;
  const cele = [], uzyte = new Set(), licz = {};
  const dodaj = (typ, el, extra = {}) => {
    if (uzyte.has(el) || !vis(el)) return;
    const b = box(el); if (b.y > maxY) return;
    licz[typ] = (licz[typ] || 0) + 1;
    const id = `${typ}-${licz[typ]}`;
    el.setAttribute('data-jarvo-cel', id); uzyte.add(el);
    cele.push({id, typ, tekst: tekst(el), ...b, ...extra});
    if (typ === 'naglowek' || typ === 'cena') {
      const n = ramkaTekstu(el); if (n && n.w < b.w - 8) cele[cele.length - 1].napis = n;
    }
  };
  const LOGO = 'header [class*=logo], nav [class*=logo], a[href="/"] img, a[href="/"] svg, header img, header svg';
  const pierwsze = (sel) => [...document.querySelectorAll(sel)].find(vis);
  const logo = pierwsze(LOGO); if (logo) dodaj('logo', logo);
  const nav = pierwsze('header, nav, [role=banner]'); if (nav) dodaj('nawigacja', nav);
  for (const el of [...document.querySelectorAll('h1, h2, h3')].slice(0, 40)) if (tekst(el)) dodaj('naglowek', el, {poziom: +el.tagName[1]});
  const BTN = 'button, [role=button], input[type=submit], a[class*=btn], a[class*=button], a[class*=cta], .btn, .button';
  for (const el of [...document.querySelectorAll(BTN)].slice(0, 60)) {
    if ((licz.przycisk || 0) >= 20) break;
    if (tekst(el)) dodaj('przycisk', el);
  }
  const CENA = /(\d[\d\s.,]*\s?(zł|pln|€|eur|\$|usd|£))|((zł|pln|€|\$|£)\s?\d)/i;
  for (const el of document.querySelectorAll('body *')) {
    if ((licz.cena || 0) >= 10) break;
    if (el.children.length > 2 || !CENA.test(el.textContent || '') || (el.textContent || '').length > 40) continue;
    if ([...el.children].some(c => CENA.test(c.textContent || ''))) continue;
    dodaj('cena', el);
  }
  const KARTA = 'article, [class*=card], [class*=Card], [class*=tile], [class*=plan], [class*=pricing] > *';
  for (const el of [...document.querySelectorAll(KARTA)].slice(0, 80)) {
    if ((licz.karta || 0) >= 20) break;
    const r = el.getBoundingClientRect();
    if (r.width > 120 && r.height > 80 && r.width < innerWidth * 0.95) dodaj('karta', el);
  }
  for (const el of [...document.querySelectorAll('form')].slice(0, 6)) dodaj('formularz', el);
  for (const el of [...document.querySelectorAll('img, picture, video, canvas, svg')].slice(0, 200)) {
    if ((licz.obraz || 0) >= 20) break;
    const r = el.getBoundingClientRect();
    if (r.width * r.height > 40000 && !el.closest('[data-jarvo-cel^="logo"]')) dodaj('obraz', el);
  }
  for (const el of [...document.querySelectorAll('main > *, section, footer, [class*=hero]')].slice(0, 60)) {
    if ((licz.sekcja || 0) >= 20) break;
    if (el.getBoundingClientRect().height > 200) dodaj('sekcja', el);
  }
  return {cele, wys: Math.min(document.documentElement.scrollHeight, maxY), wys_pelna: document.documentElement.scrollHeight};
}
"#;
const SERIF: [&str; 18] = [
    "serif",
    "playfair",
    "lora",
    "merriweather",
    "cormorant",
    "georgia",
    "times",
    "baskerville",
    "garamond",
    "crimson",
    "fraunces",
    "dm serif",
    "libre caslon",
    "bodoni",
    "didot",
    "prata",
    "spectral",
    "noto serif",
];

static RE_RGB: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^rgba?\((\d+),\s*(\d+),\s*(\d+)(?:,\s*([\d.]+))?").expect("wzorzec rgb"));
static RE_PX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\s*([\d.]+)px").expect("wzorzec px"));

/// Pythonowe `\w` (litera, cyfra, podkreślnik) dla znaków spoza ASCII: `\w` w Ruście różni się od Pythona.
fn slowo_py(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

struct Widok {
    w: i64,
    h: i64,
    skala: f64,
}

const WIDOKI: [(&str, Widok); 2] = [
    (
        "desktop",
        Widok {
            w: 1440,
            h: 900,
            skala: 1.0,
        },
    ),
    (
        "telefon",
        Widok {
            w: 390,
            h: 844,
            skala: 3.0,
        },
    ),
];
const WIDOKI_FILMU: [(&str, Widok); 2] = [
    (
        "desktop",
        Widok {
            w: 1920,
            h: 1080,
            skala: 2.0,
        },
    ),
    (
        "telefon",
        Widok {
            w: 390,
            h: 844,
            skala: 3.0,
        },
    ),
];

fn float_z_json(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::Bool(b)) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        Some(Value::String(s)) => fjson::parsuj::<f64>(s).unwrap_or(0.0),
        _ => 0.0,
    }
}

fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(x) if fjson::prawdziwa(x) => fjson::tekst_pythona(x),
        _ => String::new(),
    }
}

fn rgb(css: &str) -> Option<(i64, i64, i64, f64)> {
    let m = RE_RGB.captures(css)?;
    let r = m.get(1)?.as_str().parse::<i64>().ok()?;
    let g = m.get(2)?.as_str().parse::<i64>().ok()?;
    let b = m.get(3)?.as_str().parse::<i64>().ok()?;
    let a = match m.get(4) {
        Some(x) if !x.as_str().is_empty() => x.as_str().parse::<f64>().ok()?,
        _ => 1.0,
    };
    Some((r, g, b, a))
}

fn hex_(css: &str) -> Option<String> {
    let c = rgb(css)?;
    if c.3 < 0.5 {
        return None;
    }
    Some(format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2))
}

fn kanaly(hx: &str) -> (f64, f64, f64) {
    let kanal = |i: usize| -> f64 {
        hx.get(i..i + 2)
            .and_then(|s| u8::from_str_radix(s, 16).ok())
            .map(|v| v as f64 / 255.0)
            .unwrap_or(0.0)
    };
    (kanal(1), kanal(3), kanal(5))
}

fn luminancja(hx: &str) -> f64 {
    let (r, g, b) = kanaly(hx);
    let lin = |c: f64| {
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

fn kontrast(a: &str, b: &str) -> f64 {
    let (la, lb) = (luminancja(a), luminancja(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    edytor::zaokraglij((hi + 0.05) / (lo + 0.05), 2)
}

fn nasycenie(hx: &str) -> f64 {
    let (r, g, b) = kanaly(hx);
    let maxc = r.max(g).max(b);
    let minc = r.min(g).min(b);
    let sumc = maxc + minc;
    let rangec = maxc - minc;
    let l = sumc / 2.0;
    if minc == maxc {
        return 0.0;
    }
    if l <= 0.5 { rangec / sumc } else { rangec / (2.0 - sumc) }
}

fn miks(a: &str, b: &str, u: f64) -> String {
    let ca = kanaly(a);
    let cb = kanaly(b);
    let m = |x: f64, y: f64| -> i64 { edytor::zaokraglij_do_int((x + (y - x) * u) * 255.0) };
    format!(
        "#{:02X}{:02X}{:02X}",
        m(ca.0, cb.0).clamp(0, 255),
        m(ca.1, cb.1).clamp(0, 255),
        m(ca.2, cb.2).clamp(0, 255)
    )
}

fn hexy(pary: Option<&Value>) -> Vec<(String, f64)> {
    let mut out: IndexMap<String, f64> = IndexMap::new();
    if let Some(Value::Array(lista)) = pary {
        for item in lista {
            let Some(arr) = item.as_array() else {
                continue;
            };
            if arr.len() < 2 {
                continue;
            }
            let css = str_or_empty(arr.first());
            if let Some(hx) = hex_(&css) {
                let w = float_z_json(arr.get(1));
                *out.entry(hx).or_insert(0.0) += w;
            }
        }
    }
    let mut v: Vec<(String, f64)> = out.into_iter().collect();
    v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    v
}

fn role_kolorow(s: &Value) -> Value {
    let mut zgadniete: Vec<String> = Vec::new();
    let strona_css = str_or_empty(s.get("strona"));
    let strona_hex = hex_(&strona_css);
    let strona = strona_hex.clone().unwrap_or_else(|| "#FFFFFF".to_owned());
    if strona_hex.is_none() {
        zgadniete.push("strona".to_owned());
    }
    let teksty = hexy(s.get("teksty"));
    let suma: f64 = teksty.iter().map(|(_, w)| *w).sum();
    let razem = if suma == 0.0 { 1.0 } else { suma };
    let mut czeste: Vec<String> = teksty
        .iter()
        .filter(|(hx, w)| *w >= 0.1 * razem && nasycenie(hx) < 0.5)
        .map(|(hx, _)| hx.clone())
        .collect();
    if czeste.is_empty() {
        czeste = teksty.iter().map(|(hx, _)| hx.clone()).collect();
    }
    let tekst = if !czeste.is_empty() {
        let mut najlepszy = czeste[0].clone();
        let mut najlepszy_k = kontrast(&najlepszy, &strona);
        for hx in czeste.iter().skip(1) {
            let k = kontrast(hx, &strona);
            if k > najlepszy_k {
                najlepszy = hx.clone();
                najlepszy_k = k;
            }
        }
        najlepszy
    } else if luminancja(&strona) > 0.4 {
        "#111111".to_owned()
    } else {
        "#F5F5F5".to_owned()
    };
    if teksty.is_empty() {
        zgadniete.push("tekst".to_owned());
    }
    let k_tekst = kontrast(&tekst, &strona);
    let przyg: Vec<String> = teksty
        .iter()
        .filter(|(hx, _)| {
            let k = kontrast(hx, &strona);
            *hx != tekst && nasycenie(hx) < 0.5 && (2.5..k_tekst).contains(&k)
        })
        .map(|(hx, _)| hx.clone())
        .collect();
    let przygaszony = if let Some(p) = przyg.first() {
        p.clone()
    } else {
        zgadniete.push("przygaszony".to_owned());
        miks(&tekst, &strona, 0.4)
    };
    let pow_: Vec<String> = hexy(s.get("powierzchnie"))
        .into_iter()
        .map(|(hx, _)| hx)
        .filter(|hx| *hx != strona && kontrast(hx, &strona) < 1.6)
        .collect();
    let powierzchnia = if let Some(p) = pow_.first() {
        p.clone()
    } else {
        zgadniete.push("powierzchnia".to_owned());
        miks(&strona, &tekst, 0.04)
    };
    let mut przyciski: IndexMap<String, (f64, IndexMap<String, f64>)> = IndexMap::new();
    if let Some(Value::Array(lista)) = s.get("przyciski") {
        for item in lista {
            let Some(arr) = item.as_array() else { continue };
            if arr.len() < 3 {
                continue;
            }
            let bg = str_or_empty(arr.first());
            let kolor = str_or_empty(arr.get(1));
            let n = float_z_json(arr.get(2));
            if let Some(hb) = hex_(&bg) {
                let p = przyciski.entry(hb).or_insert_with(|| (0.0, IndexMap::new()));
                p.0 += n;
                if let Some(ht) = hex_(&kolor) {
                    *p.1.entry(ht).or_insert(0.0) += n;
                }
            }
        }
    }
    let mut klucze_przyciskow: Vec<String> = przyciski.keys().cloned().collect();
    klucze_przyciskow.sort_by(|a, b| {
        let na = przyciski.get(a).map(|p| p.0).unwrap_or(0.0);
        let nb = przyciski.get(b).map(|p| p.0).unwrap_or(0.0);
        nb.partial_cmp(&na).unwrap_or(std::cmp::Ordering::Equal)
    });
    let kandydaci: Vec<String> = klucze_przyciskow
        .into_iter()
        .filter(|hb| kontrast(hb, &strona) >= 1.4)
        .collect();
    let nasycone: Vec<String> = kandydaci.iter().filter(|hb| nasycenie(hb) >= 0.25).cloned().collect();
    let linki: Vec<String> = hexy(s.get("linki"))
        .into_iter()
        .map(|(hx, _)| hx)
        .filter(|hx| nasycenie(hx) >= 0.3 && kontrast(hx, &strona) >= 2.0)
        .collect();
    let akcent = if let Some(x) = nasycone.first() {
        x.clone()
    } else if let Some(x) = kandydaci.first() {
        x.clone()
    } else if let Some(x) = linki.first() {
        x.clone()
    } else {
        tekst.clone()
    };
    if nasycone.is_empty() && kandydaci.is_empty() {
        zgadniete.push("akcent".to_owned());
    }
    let puste_teksty: IndexMap<String, f64> = IndexMap::new();
    let na_akcencie = przyciski.get(&akcent).map(|p| &p.1).unwrap_or(&puste_teksty);
    let mut klucze_t: Vec<String> = na_akcencie.keys().cloned().collect();
    klucze_t.sort_by(|a, b| {
        let na = na_akcencie.get(a).copied().unwrap_or(0.0);
        let nb = na_akcencie.get(b).copied().unwrap_or(0.0);
        nb.partial_cmp(&na).unwrap_or(std::cmp::Ordering::Equal)
    });
    let dobre: Vec<String> = klucze_t.into_iter().filter(|ht| kontrast(ht, &akcent) >= 3.0).collect();
    let akcent_tekst = if let Some(x) = dobre.first() {
        x.clone()
    } else {
        let kandydaci_kolorow = ["#FFFFFF", "#111111", strona.as_str(), tekst.as_str()];
        let mut najlepszy = kandydaci_kolorow[0].to_owned();
        let mut najlepszy_k = kontrast(&najlepszy, &akcent);
        for c in kandydaci_kolorow.iter().skip(1) {
            let k = kontrast(c, &akcent);
            if k > najlepszy_k {
                najlepszy = (*c).to_owned();
                najlepszy_k = k;
            }
        }
        najlepszy
    };
    let pola: Vec<String> = hexy(s.get("pola")).into_iter().map(|(hx, _)| hx).collect();
    let pole = pola.first().cloned().unwrap_or_else(|| powierzchnia.clone());
    let ramy: Vec<String> = hexy(s.get("obramowania"))
        .into_iter()
        .map(|(hx, _)| hx)
        .filter(|hx| kontrast(hx, &strona) < 3.0)
        .collect();
    let obramowanie = if let Some(r) = ramy.first() {
        r.clone()
    } else {
        zgadniete.push("obramowanie".to_owned());
        miks(&strona, &tekst, 0.15)
    };
    let mut m = Map::new();
    m.insert("strona".to_owned(), Value::String(strona));
    m.insert("powierzchnia".to_owned(), Value::String(powierzchnia));
    m.insert("pole".to_owned(), Value::String(pole));
    m.insert("tekst".to_owned(), Value::String(tekst));
    m.insert("przygaszony".to_owned(), Value::String(przygaszony));
    m.insert("akcent".to_owned(), Value::String(akcent));
    m.insert("akcent_tekst".to_owned(), Value::String(akcent_tekst));
    m.insert("obramowanie".to_owned(), Value::String(obramowanie));
    m.insert(
        "zgadniete".to_owned(),
        Value::Array(zgadniete.into_iter().map(Value::String).collect()),
    );
    Value::Object(m)
}

fn px(v: Option<&Value>) -> Option<f64> {
    let s = str_or_empty(v);
    let m = RE_PX.captures(&s)?;
    m.get(1)?.as_str().parse::<f64>().ok()
}

fn promienie(s: &Value) -> Value {
    let mut out = Map::new();
    if let Some(Value::Object(lista)) = s.get("promienie") {
        for (rola, wartosci) in lista {
            let lista_w = wartosci.as_array();
            let Some(lista_w) = lista_w else { continue };
            let mut wart: Option<&Value> = None;
            for w in lista_w {
                let Some(arr) = w.as_array() else { continue };
                if px(arr.first()).is_some() {
                    wart = Some(w);
                    break;
                }
            }
            let Some(wart) = wart else { continue };
            let arr = wart.as_array();
            let Some(arr) = arr else { continue };
            let mut px_w = px(arr.first()).unwrap_or(0.0);
            if rola == "przycisk"
                && arr.len() > 2
                && let Some(h) = arr.get(1).and_then(Value::as_str)
                && !h.is_empty()
                && h.chars().all(|c| c.is_ascii_digit())
                && let Ok(hi) = h.parse::<i64>()
                && px_w >= hi as f64 / 2.0 - 0.5
                && px_w > 0.0
            {
                px_w = 999.0;
            }
            out.insert(rola.clone(), Value::from(edytor::zaokraglij_do_int(px_w)));
        }
    }
    Value::Object(out)
}

fn podpowiedz_charakteru(kolory: &Value, kroj: &Value, prom: &Value) -> Value {
    let akcent = kolory.get("akcent").and_then(Value::as_str).unwrap_or("#000000");
    let nas = nasycenie(akcent);
    let h = kroj
        .get("h1")
        .filter(|v| fjson::prawdziwa(v))
        .or_else(|| kroj.get("h2").filter(|v| fjson::prawdziwa(v)))
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let font = h.get("font").and_then(Value::as_str).unwrap_or("").to_lowercase();
    let szeryf = SERIF.iter().any(|x| font.contains(*x)) && !font.contains("sans");
    let waga_val = match h.get("waga") {
        Some(v) if fjson::prawdziwa(v) => v.clone(),
        _ => Value::from(400),
    };
    let waga = waga_val.as_f64().unwrap_or(400.0);
    let r_val = if let Some(v) = prom.get("przycisk") {
        v.clone()
    } else if let Some(v) = prom.get("karta") {
        v.clone()
    } else {
        Value::from(6)
    };
    let r = r_val.as_f64().unwrap_or(6.0);
    let dowody = [
        format!("akcent {akcent} (nasycenie {nas:.2})"),
        format!(
            "rogi przycisku {}",
            if edytor::zaokraglij_do_int(r) == 999 {
                "pigułka".to_owned()
            } else {
                fjson::tekst_pythona(&r_val)
            }
        ),
        format!(
            "nagłówek {} {}",
            h.get("font")
                .map(fjson::tekst_pythona)
                .unwrap_or_else(|| "?".to_owned()),
            fjson::tekst_pythona(&waga_val)
        ),
    ];
    let nazwa = if szeryf && nas < 0.45 {
        "luksus"
    } else if r >= 20.0 && nas >= 0.6 {
        "zabawny"
    } else if waga >= 800.0 && nas >= 0.5 {
        "odwazny"
    } else if r <= 6.0 && nas < 0.5 {
        "zaufanie"
    } else if nas < 0.45 && (8.0..=16.0).contains(&r) {
        "spokojny"
    } else {
        "przyjazny"
    };
    let mut m = Map::new();
    m.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    m.insert("dlaczego".to_owned(), Value::String(dowody.join(", ")));
    m.insert(
        "uwaga".to_owned(),
        Value::String(
            "podpowiedź z wyglądu; słowa właściciela o marce i BRIEF wygrywają (ruch-i-kompozycja.md)".to_owned(),
        ),
    );
    Value::Object(m)
}

fn marka(s: &Value) -> Value {
    let kolory = role_kolorow(s);
    let prom = promienie(s);
    let kroj = s
        .get("kroj")
        .filter(|v| fjson::prawdziwa(v))
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let szer = s
        .get("szerokosci")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .cloned()
        .unwrap_or(Value::Null);
    let cien = s
        .get("cienie")
        .filter(|v| fjson::prawdziwa(v))
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .cloned()
        .unwrap_or(Value::Null);
    let charakter = podpowiedz_charakteru(&kolory, &kroj, &prom);
    let mut m = Map::new();
    m.insert("kolory".to_owned(), kolory);
    m.insert("kroj".to_owned(), kroj);
    m.insert("promienie".to_owned(), prom);
    m.insert("cien_karty".to_owned(), cien);
    m.insert("szerokosc_tresci".to_owned(), szer);
    m.insert(
        "szerokosc_okna".to_owned(),
        s.get("szer_okna").cloned().unwrap_or(Value::Null),
    );
    m.insert("charakter".to_owned(), charakter);
    Value::Object(m)
}

fn marka_css(m: &Value) -> String {
    let k = m.get("kolory").cloned().unwrap_or_else(|| Value::Object(Map::new()));
    let mut linie: Vec<String> = Vec::new();
    for rola in [
        "strona",
        "powierzchnia",
        "pole",
        "tekst",
        "przygaszony",
        "akcent",
        "akcent_tekst",
        "obramowanie",
    ] {
        let wart = k
            .get(rola)
            .map(fjson::tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        linie.push(format!("  --marka-{}: {wart};", rola.replace('_', "-")));
    }
    let kroj = m.get("kroj").cloned().unwrap_or_else(|| Value::Object(Map::new()));
    for rola in ["h1", "h2", "h3", "tekst", "przycisk"] {
        let Some(f) = kroj.get(rola).filter(|v| fjson::prawdziwa(v)) else {
            continue;
        };
        let nazwa = if rola == "h1" { "naglowek" } else { rola };
        if matches!(rola, "h1" | "tekst" | "przycisk") {
            let font = f.get("font").map(fjson::tekst_pythona).unwrap_or_default();
            linie.push(format!("  --marka-font-{nazwa}: \"{font}\";"));
        }
        let px_v = f
            .get("px")
            .map(fjson::tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        let waga = f
            .get("waga")
            .map(fjson::tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        linie.push(format!("  --marka-{rola}-px: {px_v}px;"));
        linie.push(format!("  --marka-{rola}-waga: {waga};"));
    }
    if let Some(Value::Object(prom)) = m.get("promienie") {
        for (rola, px_v) in prom {
            linie.push(format!("  --marka-promien-{rola}: {}px;", fjson::tekst_pythona(px_v)));
        }
    }
    if let Some(cien) = m.get("cien_karty").filter(|v| fjson::prawdziwa(v)) {
        linie.push(format!("  --marka-cien-karty: {};", fjson::tekst_pythona(cien)));
    }
    let ch = m
        .get("charakter")
        .filter(|v| fjson::prawdziwa(v))
        .and_then(|v| v.get("nazwa"))
        .map(fjson::tekst_pythona)
        .unwrap_or_else(|| "None".to_owned());
    format!(
        "/* marka ze strony (jarvo skrypt assety): role kolorów, krój, rogi, cień; charakter ruchu: {ch} (podpowiedź) */\n:root {{\n{}\n}}\n",
        linie.join("\n")
    )
}

fn kafle(wysokosc: f64, dpr: f64, max_px: f64) -> Vec<(i64, i64)> {
    let krok = 1i64.max((max_px / dpr).floor() as i64);
    let wysokosc = 1i64.max(wysokosc.trunc() as i64);
    let mut out = Vec::new();
    let mut y = 0i64;
    while y < wysokosc {
        out.push((y, krok.min(wysokosc - y)));
        y += krok;
    }
    out
}

fn rowna_jedynce(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Number(n)) => n.as_f64() == Some(1.0),
        Some(Value::Bool(b)) => *b,
        _ => false,
    }
}

fn wybierz_wycinki(cele: &[Value], limity: Option<&Value>) -> Vec<String> {
    let domyslne: [(&str, i64); 6] = [
        ("logo", 1),
        ("naglowek", 1),
        ("przycisk", 3),
        ("karta", 6),
        ("cena", 4),
        ("formularz", 2),
    ];
    let limity_map: HashMap<String, i64> = match limity {
        Some(Value::Object(m)) if !m.is_empty() => {
            m.iter().map(|(k, v)| (k.clone(), v.as_i64().unwrap_or(0))).collect()
        }
        _ => domyslne.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
    };
    let mut licz: HashMap<String, i64> = HashMap::new();
    let mut out = Vec::new();
    for c in cele {
        let typ = c.get("typ").and_then(Value::as_str).unwrap_or("");
        if typ == "naglowek" && !rowna_jedynce(c.get("poziom")) {
            continue;
        }
        if let Some(limit) = limity_map_get(&limity_map, typ) {
            let ile = licz.get(typ).copied().unwrap_or(0);
            let w = c.get("w").and_then(Value::as_f64).unwrap_or(0.0);
            let h = c.get("h").and_then(Value::as_f64).unwrap_or(0.0);
            if ile < limit && w * h >= 16.0 {
                licz.insert(typ.to_owned(), ile + 1);
                if let Some(id) = c.get("id").and_then(Value::as_str) {
                    out.push(id.to_owned());
                }
            }
        }
    }
    out
}

fn limity_map_get(m: &HashMap<String, i64>, k: &str) -> Option<i64> {
    m.get(k).copied()
}

fn wlasne_wycinki(tekst: &str) -> Result<IndexMap<String, String>, BladSkryptu> {
    let mut out = IndexMap::new();
    for kawalek in tekst.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (nazwa, sel) = match kawalek.find('=') {
            Some(i) => (&kawalek[..i], &kawalek[i + 1..]),
            None => (kawalek, ""),
        };
        let nazwa_t = nazwa.trim();
        if sel.is_empty() || nazwa_t.is_empty() || !nazwa_t.chars().all(|c| c == '-' || slowo_py(c)) {
            return Err(BladSkryptu::SystemExit(format!(
                "--wycinki: „{kawalek}” ma być nazwa=selektor (nazwa: litery, cyfry, -, _)"
            )));
        }
        out.insert(nazwa_t.to_owned(), sel.trim().to_owned());
    }
    Ok(out)
}

fn podsumowanie_filmu(uklad: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    if let Some(Value::Object(strony)) = uklad.get("strony") {
        for (slug, s) in strony {
            let Some(widoki) = s.as_object() else { continue };
            for (widok, w) in widoki {
                let Some(w_obj) = w.as_object() else { continue };
                if !w_obj.contains_key("kafle") {
                    continue;
                }
                let cele = w_obj.get("cele").and_then(Value::as_array).cloned().unwrap_or_default();
                let wycinki = cele
                    .iter()
                    .filter(|c| c.get("wycinek").is_some_and(fjson::prawdziwa))
                    .count();
                let braki: Vec<Value> = cele
                    .iter()
                    .filter(|c| c.get("brak").is_some_and(fjson::prawdziwa))
                    .map(|c| {
                        let id = c.get("id").map(fjson::tekst_pythona).unwrap_or_default();
                        let brak = c.get("brak").map(fjson::tekst_pythona).unwrap_or_default();
                        Value::String(format!("{id}: {brak}"))
                    })
                    .collect();
                let wys = w_obj.get("wys").and_then(Value::as_f64).unwrap_or(0.0);
                let wys_pelna = w_obj.get("wys_pelna").and_then(Value::as_f64).unwrap_or(0.0);
                let mut m = Map::new();
                m.insert("wysokosc".to_owned(), w_obj.get("wys").cloned().unwrap_or(Value::Null));
                m.insert("uciete".to_owned(), Value::Bool(wys_pelna > wys));
                m.insert(
                    "kafle".to_owned(),
                    Value::from(
                        w_obj
                            .get("kafle")
                            .and_then(Value::as_array)
                            .map(|a| a.len() as i64)
                            .unwrap_or(0),
                    ),
                );
                m.insert("cele".to_owned(), Value::from(cele.len() as i64));
                m.insert("wycinki".to_owned(), Value::from(wycinki as i64));
                m.insert(
                    "pusta".to_owned(),
                    Value::from(
                        w_obj
                            .get("pusta")
                            .and_then(Value::as_array)
                            .map(|a| a.len() as i64)
                            .unwrap_or(0),
                    ),
                );
                m.insert(
                    "przygotowanie".to_owned(),
                    w_obj.get("przygotowanie").cloned().unwrap_or(Value::Null),
                );
                m.insert("braki".to_owned(), Value::Array(braki));
                out.insert(format!("{slug}/{widok}"), Value::Object(m));
            }
        }
    }
    out
}

// ---------------------------------------------------------------- przeglądarka

fn przygotuj(page: &mut Przegladarka, wys_max: i64) -> Result<Value, BladSkryptu> {
    let info = page.evaluate(PRZYGOTUJ_JS, Value::Null)?;
    let h = page.viewport_size()?.1;
    let mut y: i64 = 0;
    loop {
        let scroll = page
            .evaluate("document.documentElement.scrollHeight", Value::Null)?
            .as_f64()
            .unwrap_or(0.0);
        let limit = scroll.min(wys_max as f64);
        if !matches!((y as f64).partial_cmp(&limit), Some(std::cmp::Ordering::Less)) {
            break;
        }
        y += (h as f64 * 0.8) as i64;
        page.evaluate(&format!("window.scrollTo(0, {y})"), Value::Null)?;
        page.wait_for_timeout(120)?;
    }
    page.evaluate("window.scrollTo(0, 0)", Value::Null)?;
    page.evaluate("document.fonts.ready", Value::Null)?;
    page.wait_for_timeout(700)?;
    let drugie = page.evaluate(PRZYGOTUJ_JS, Value::Null)?;
    let mut out = Map::new();
    if let Some(obj) = info.as_object() {
        for (k, v) in obj {
            let a = v.as_i64().unwrap_or(0);
            let b = drugie.get(k).and_then(Value::as_i64).unwrap_or(0);
            out.insert(k.clone(), Value::from(a + b));
        }
    }
    Ok(Value::Object(out))
}

fn zrzut_filmu(
    page: &mut Przegladarka,
    out: &Path,
    prefiks: &str,
    wys_max: i64,
    wlasne: &IndexMap<String, String>,
) -> Result<Value, BladSkryptu> {
    let dpr_val = page.evaluate("devicePixelRatio", Value::Null)?;
    let dpr = dpr_val.as_f64().unwrap_or(1.0);
    let info = przygotuj(page, wys_max)?;
    let mapa = page.evaluate(CELE_JS, Value::from(wys_max))?;
    let mut cele = mapa.get("cele").and_then(Value::as_array).cloned().unwrap_or_default();
    for (nazwa, sel) in wlasne {
        let element = page.element_info(sel)?;
        match element {
            Some(el) if el.box_.is_some() => {
                let (bx, by, bw, bh) = el.box_.unwrap_or((0.0, 0.0, 0.0, 0.0));
                page.set_attr(sel, "data-jarvo-cel", nazwa)?;
                let sy = page.evaluate("scrollY", Value::Null)?.as_f64().unwrap_or(0.0);
                let tekst = {
                    let surowy = if el.tekst.is_empty() {
                        String::new()
                    } else {
                        el.tekst.clone()
                    };
                    let obciete: String = surowy.chars().take(80).collect();
                    obciete.trim().to_owned()
                };
                let mut m = Map::new();
                m.insert("id".to_owned(), Value::String(nazwa.clone()));
                m.insert("typ".to_owned(), Value::String("wlasny".to_owned()));
                m.insert("tekst".to_owned(), Value::String(tekst));
                m.insert("x".to_owned(), Value::from(edytor::zaokraglij_do_int(bx)));
                m.insert("y".to_owned(), Value::from(edytor::zaokraglij_do_int(by + sy)));
                m.insert("w".to_owned(), Value::from(edytor::zaokraglij_do_int(bw)));
                m.insert("h".to_owned(), Value::from(edytor::zaokraglij_do_int(bh)));
                cele.push(Value::Object(m));
            }
            _ => {
                let mut m = Map::new();
                m.insert("id".to_owned(), Value::String(nazwa.clone()));
                m.insert("typ".to_owned(), Value::String("wlasny".to_owned()));
                m.insert(
                    "brak".to_owned(),
                    Value::String(format!("selektor {} nic nie znalazł", system::repr_napisu(sel))),
                );
                cele.push(Value::Object(m));
            }
        }
    }
    let szer = page.viewport_size()?.0;
    let wys_val = mapa.get("wys").cloned().unwrap_or(Value::Null);
    let wys_pelna_val = mapa.get("wys_pelna").cloned().unwrap_or(Value::Null);
    let wys = wys_val.as_f64().unwrap_or(0.0);
    let podzial = kafle(wys, dpr, KAFEL_MAX_PX);
    let mut kafle_out: Vec<Value> = Vec::new();
    let mut pusta_out: Vec<Value> = Vec::new();
    for (k, (y, h)) in podzial.iter().enumerate() {
        let f = out.join(format!("{prefiks}-{}.png", k + 1));
        let opcje = OpcjeZrzutu {
            path: Some(f.clone()),
            full_page: true,
            clip: Some((0.0, *y as f64, szer as f64, *h as f64)),
            animations: Some("disabled".to_owned()),
            caret: Some("hide".to_owned()),
            ..Default::default()
        };
        let _ = page.screenshot(&opcje)?;
        let mut m = Map::new();
        m.insert("plik".to_owned(), Value::String(edytor::nazwa_sciezki(&f)));
        m.insert("y".to_owned(), Value::from(*y));
        m.insert("h".to_owned(), Value::from(*h));
        kafle_out.push(Value::Object(m));
    }
    let mut do_wyciecia = wybierz_wycinki(&cele, None);
    for n in wlasne.keys() {
        if cele.iter().any(|c| {
            c.get("id").and_then(Value::as_str) == Some(n.as_str()) && !c.get("brak").is_some_and(fjson::prawdziwa)
        }) {
            do_wyciecia.push(n.clone());
        }
    }
    for c in cele.iter_mut() {
        let Some(id) = c.get("id").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        if !do_wyciecia.contains(&id) {
            continue;
        }
        let f = out.join(format!("{prefiks}-{id}.png"));
        let selektor = format!("[data-jarvo-cel=\"{id}\"]");
        let opcje = OpcjeZrzutu {
            path: Some(f.clone()),
            omit_background: true,
            animations: Some("disabled".to_owned()),
            timeout: Some(8000),
            ..Default::default()
        };
        match page.screenshot_element(&selektor, &opcje, true)? {
            None => {
                if let Some(m) = c.as_object_mut() {
                    m.insert("wycinek".to_owned(), Value::String(edytor::nazwa_sciezki(&f)));
                }
            }
            Some(err) => {
                if let Some(m) = c.as_object_mut() {
                    m.insert(
                        "wycinek_blad".to_owned(),
                        Value::String(err.chars().take(160).collect()),
                    );
                }
            }
        }
    }
    page.evaluate("window.scrollTo(0, 0)", Value::Null)?;
    let wyciete: Vec<Value> = cele
        .iter()
        .filter(|c| c.get("wycinek").is_some_and(fjson::prawdziwa))
        .cloned()
        .collect();
    if !wyciete.is_empty() {
        for c in &wyciete {
            if let Some(id) = c.get("id").and_then(Value::as_str) {
                page.evaluate(
                    r#"(id) => { const el = document.querySelector(`[data-jarvo-cel="${id}"]`); if (el) el.style.setProperty('visibility', 'hidden', 'important'); }"#,
                    Value::String(id.to_owned()),
                )?;
            }
        }
        for (k, (y, h)) in podzial.iter().enumerate() {
            let nachodzi = wyciete.iter().any(|c| {
                let cy = c.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let ch = c.get("h").and_then(Value::as_f64).unwrap_or(0.0);
                (*y as f64) < cy + ch && cy < (*y + *h) as f64
            });
            if !nachodzi {
                continue;
            }
            let f = out.join(format!("{prefiks}-pusta-{}.png", k + 1));
            let opcje = OpcjeZrzutu {
                path: Some(f.clone()),
                full_page: true,
                clip: Some((0.0, *y as f64, szer as f64, *h as f64)),
                animations: Some("disabled".to_owned()),
                caret: Some("hide".to_owned()),
                ..Default::default()
            };
            let _ = page.screenshot(&opcje)?;
            let mut m = Map::new();
            m.insert("plik".to_owned(), Value::String(edytor::nazwa_sciezki(&f)));
            m.insert("y".to_owned(), Value::from(*y));
            m.insert("h".to_owned(), Value::from(*h));
            pusta_out.push(Value::Object(m));
        }
    }
    let mut widok = Map::new();
    widok.insert("szer".to_owned(), Value::from(szer));
    widok.insert("dpr".to_owned(), dpr_val);
    widok.insert("wys".to_owned(), wys_val);
    widok.insert("wys_pelna".to_owned(), wys_pelna_val);
    widok.insert("kafle".to_owned(), Value::Array(kafle_out));
    widok.insert("pusta".to_owned(), Value::Array(pusta_out));
    widok.insert("cele".to_owned(), Value::Array(cele));
    widok.insert("przygotowanie".to_owned(), info);
    Ok(Value::Object(widok))
}

fn slug_strony(sciezka: &str) -> String {
    let s = sciezka.trim_matches('/');
    let mut wynik = String::with_capacity(s.len());
    let mut po_separatorze = false;
    for c in s.chars() {
        if slowo_py(c) {
            wynik.push(c);
            po_separatorze = false;
        } else if !po_separatorze {
            wynik.push('-');
            po_separatorze = true;
        }
    }
    if wynik.is_empty() { "start".to_owned() } else { wynik }
}

fn film(
    url: &str,
    out: &Path,
    podstrony: &[String],
    wys_max: i64,
    wlasne: &IndexMap<String, String>,
) -> Result<Value, BladSkryptu> {
    fs::create_dir_all(out).map_err(|e| BladSkryptu::from(Blad::systemu(e, out)))?;
    let mut uklad = Map::new();
    uklad.insert("url".to_owned(), Value::String(url.to_owned()));
    uklad.insert(
        "zasada".to_owned(),
        Value::String("filmujesz te kafle i wycinki (strona.js); UI z wyobraźni jest zakazane".to_owned()),
    );
    let mut strony = Map::new();
    let mut page = Przegladarka::start()?;
    let puste: IndexMap<String, String> = IndexMap::new();
    let wszystkie: Vec<&str> = std::iter::once("")
        .chain(podstrony.iter().map(String::as_str))
        .collect();
    for (i, sciezka) in wszystkie.iter().enumerate() {
        let adres = if sciezka.is_empty() {
            url.to_owned()
        } else {
            urljoin_py(url, sciezka)
        };
        let slug = slug_strony(sciezka);
        if !strony.contains_key(&slug) {
            let mut m = Map::new();
            m.insert("adres".to_owned(), Value::String(adres.clone()));
            strony.insert(slug.clone(), Value::Object(m));
        }
        for (nazwa, widok) in &WIDOKI_FILMU {
            page.nowa_strona(&OpcjeStrony {
                szer: widok.w,
                wys: widok.h,
                skala: widok.skala,
                timeout_ms: 30_000,
            })?;
            let wynik_goto = page.goto(&adres, "networkidle", Some(45_000))?;
            if let Some(msg) = wynik_goto {
                if i == 0 && *nazwa == "desktop" {
                    return Err(BladSkryptu::SystemExit(format!(
                        "✗ strona niedostępna: {adres} ({})",
                        msg.chars().take(160).collect::<String>()
                    )));
                }
                let mut m = Map::new();
                m.insert("brak".to_owned(), Value::String(msg.chars().take(160).collect()));
                if let Some(Value::Object(s)) = strony.get_mut(&slug) {
                    s.insert((*nazwa).to_owned(), Value::Object(m));
                }
                page.zamknij_strone()?;
                continue;
            }
            let wlasne_do = if *nazwa == "desktop" { wlasne } else { &puste };
            let widok_val = zrzut_filmu(&mut page, out, &format!("{slug}-{nazwa}"), wys_max, wlasne_do)?;
            if let Some(Value::Object(s)) = strony.get_mut(&slug) {
                s.insert((*nazwa).to_owned(), widok_val);
            }
            page.zamknij_strone()?;
        }
    }
    page.zamknij();
    uklad.insert("strony".to_owned(), Value::Object(strony));
    let wynik = Value::Object(uklad);
    let uklad_path = out.join("uklad.json");
    crate::html_wideo::zapisz_json_public(&uklad_path, &wynik, Some(1))?;
    Ok(wynik)
}

// ---------------------------------------------------------------- zwykłe assety

fn pobierz(url: &str, dest: &Path) -> Option<String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(20))
        .timeout_write(Duration::from_secs(20))
        .redirects(10)
        .build();
    let odp = agent
        .get(url)
        .set("User-Agent", "Mozilla/5.0 jarvo-wideo")
        .call()
        .ok()?;
    let mut dane = Vec::new();
    odp.into_reader().read_to_end(&mut dane).ok()?;
    fs::write(dest, dane).ok()?;
    Some(edytor::tekst_sciezki(dest))
}

fn rozszerzenie_z_url(url: &str) -> String {
    let path = urlsplit_py(url).2;
    let suf = edytor::sufiks_sciezki(Path::new(&path));
    if suf.is_empty() { ".png".to_owned() } else { suf }
}

fn zbierz(url: &str, out: &Path, podstrony: &[String]) -> Result<Value, BladSkryptu> {
    fs::create_dir_all(out).map_err(|e| BladSkryptu::from(Blad::systemu(e, out)))?;
    let mut wynik = Map::new();
    wynik.insert("url".to_owned(), Value::String(url.to_owned()));
    wynik.insert("zrzuty".to_owned(), Value::Array(Vec::new()));
    wynik.insert(
        "uwaga".to_owned(),
        Value::String("animuj wycinki tych zrzutów; UI z wyobraźni jest zakazane".to_owned()),
    );
    let mut page = Przegladarka::start()?;
    let mut info: Option<Value> = None;
    let mut surowe: Option<Value> = None;
    let wszystkie: Vec<&str> = std::iter::once("")
        .chain(podstrony.iter().map(String::as_str))
        .collect();
    for (i, sciezka) in wszystkie.iter().enumerate() {
        let adres = if sciezka.is_empty() {
            url.to_owned()
        } else {
            urljoin_py(url, sciezka)
        };
        let slug = slug_strony(sciezka);
        for (nazwa, widok) in &WIDOKI {
            page.nowa_strona(&OpcjeStrony {
                szer: widok.w,
                wys: widok.h,
                skala: widok.skala,
                timeout_ms: 30_000,
            })?;
            let wynik_goto = page.goto(&adres, "networkidle", Some(45_000))?;
            if let Some(msg) = wynik_goto {
                if i == 0 && *nazwa == "desktop" {
                    return Err(BladSkryptu::SystemExit(format!(
                        "✗ strona niedostępna: {adres} ({})",
                        msg.chars().take(160).collect::<String>()
                    )));
                }
                page.zamknij_strone()?;
                continue;
            }
            page.wait_for_timeout(800)?;
            for (tryb, full) in [("ekran", false), ("cala", true)] {
                let f = out.join(format!("{slug}-{nazwa}-{tryb}.png"));
                let opcje = OpcjeZrzutu {
                    path: Some(f.clone()),
                    full_page: full,
                    ..Default::default()
                };
                let _ = page.screenshot(&opcje)?;
                if let Some(arr) = wynik.get_mut("zrzuty").and_then(Value::as_array_mut) {
                    arr.push(Value::String(edytor::tekst_sciezki(&f)));
                }
            }
            if i == 0 && *nazwa == "desktop" {
                info = Some(page.evaluate(ZBIERZ_JS, Value::Null)?);
                page.evaluate(PRZYGOTUJ_JS, Value::Null)?;
                surowe = Some(page.evaluate(MARKA_JS, Value::Null)?);
            }
            page.zamknij_strone()?;
        }
    }
    page.zamknij();
    let info = info.ok_or_else(|| {
        traceback(
            "UnboundLocalError",
            "local variable 'info' referenced before assignment",
        )
    })?;
    let surowe = surowe.ok_or_else(|| {
        traceback(
            "UnboundLocalError",
            "local variable 'surowe' referenced before assignment",
        )
    })?;
    let mut paleta: Vec<Value> = Vec::new();
    if let Some(Value::Array(kolory)) = info.get("kolory") {
        for item in kolory {
            let Some(arr) = item.as_array() else { continue };
            if arr.len() < 2 {
                continue;
            }
            let css = str_or_empty(arr.first());
            if let Some(hx) = hex_(&css) {
                let istnieje = paleta
                    .iter()
                    .any(|p| p.get("hex").and_then(Value::as_str) == Some(hx.as_str()));
                if !istnieje {
                    let mut m = Map::new();
                    m.insert("hex".to_owned(), Value::String(hx));
                    m.insert("uzycia".to_owned(), arr.get(1).cloned().unwrap_or(Value::Null));
                    paleta.push(Value::Object(m));
                }
            }
        }
    }
    let mut logo_pliki: Vec<String> = Vec::new();
    let mut widziane: HashSet<Option<String>> = HashSet::new();
    if let Some(Value::Array(logos)) = info.get("logo") {
        for (k, lg) in logos.iter().take(3).enumerate() {
            let svg_val = lg
                .get("svg")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let url_val = lg
                .get("url")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let klucz = svg_val.clone().or_else(|| url_val.clone());
            if !widziane.insert(klucz) {
                continue;
            }
            let typ = lg.get("typ").and_then(Value::as_str).unwrap_or("");
            if typ == "svg" {
                let f = out.join(format!("logo-{k}.svg"));
                let svg = lg.get("svg").and_then(Value::as_str).unwrap_or("");
                let tresc = if svg.contains("xmlns") {
                    svg.to_owned()
                } else {
                    svg.replacen("<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"", 1)
                };
                crate::html_wideo::zapisz_tekst_public(&f, &tresc)?;
                logo_pliki.push(edytor::tekst_sciezki(&f));
            } else if let Some(url_lg) = url_val {
                let ext = rozszerzenie_z_url(&url_lg);
                let f = out.join(format!("logo-{k}{ext}"));
                if let Some(plik) = pobierz(&url_lg, &f) {
                    logo_pliki.push(plik);
                }
            }
        }
    }
    if let Some(Value::Array(ikony)) = info.get("ikony") {
        for (k, ic) in ikony.iter().take(2).enumerate() {
            let Some(ic_s) = ic.as_str() else { continue };
            let ext = rozszerzenie_z_url(ic_s);
            let f = out.join(format!("ikona-{k}{ext}"));
            if let Some(plik) = pobierz(ic_s, &f) {
                logo_pliki.push(plik);
            }
        }
    }
    if let Some(og) = info.get("og_image").and_then(Value::as_str).filter(|s| !s.is_empty())
        && let Some(f) = pobierz(og, &out.join("og.png"))
    {
        wynik.insert("og".to_owned(), Value::String(f));
    }
    let m = marka(&surowe);
    let marka_json = out.join("marka.json");
    let marka_css_path = out.join("marka.css");
    crate::html_wideo::zapisz_json_public(&marka_json, &m, Some(2))?;
    crate::html_wideo::zapisz_tekst_public(&marka_css_path, &marka_css(&m))?;
    wynik.insert("tytul".to_owned(), info.get("tytul").cloned().unwrap_or(Value::Null));
    wynik.insert("opis".to_owned(), info.get("opis").cloned().unwrap_or(Value::Null));
    wynik.insert(
        "paleta".to_owned(),
        Value::Array(paleta.iter().take(10).cloned().collect()),
    );
    let fonty_val: Vec<Value> = info
        .get("fonty")
        .and_then(Value::as_array)
        .map(|lista| {
            lista
                .iter()
                .filter_map(|item| {
                    let arr = item.as_array()?;
                    if arr.len() < 2 {
                        return None;
                    }
                    let mut m = Map::new();
                    m.insert("font".to_owned(), arr[0].clone());
                    m.insert("uzycia".to_owned(), arr[1].clone());
                    Some(Value::Object(m))
                })
                .collect()
        })
        .unwrap_or_default();
    wynik.insert("fonty".to_owned(), Value::Array(fonty_val));
    wynik.insert(
        "logo".to_owned(),
        Value::Array(logo_pliki.iter().map(|s| Value::String(s.clone())).collect()),
    );
    let mut marka_m = Map::new();
    marka_m.insert("plik".to_owned(), Value::String(edytor::as_posix(&marka_json)));
    marka_m.insert("css".to_owned(), Value::String(edytor::as_posix(&marka_css_path)));
    marka_m.insert("kolory".to_owned(), m.get("kolory").cloned().unwrap_or(Value::Null));
    marka_m.insert(
        "charakter".to_owned(),
        m.get("charakter").cloned().unwrap_or(Value::Null),
    );
    wynik.insert("marka".to_owned(), Value::Object(marka_m));
    let mut braki: Vec<Value> = Vec::new();
    if logo_pliki.is_empty() {
        braki.push(Value::String("logo".to_owned()));
    }
    if paleta.is_empty() {
        braki.push(Value::String("paleta".to_owned()));
    }
    if info
        .get("fonty")
        .and_then(Value::as_array)
        .map(|a| a.is_empty())
        .unwrap_or(true)
    {
        braki.push(Value::String("fonty".to_owned()));
    }
    wynik.insert("braki".to_owned(), Value::Array(braki));
    let assety_json = out.join("assety.json");
    crate::html_wideo::zapisz_json_public(&assety_json, &Value::Object(wynik.clone()), Some(2))?;
    Ok(Value::Object(wynik))
}

// ---------------------------------------------------------------- CLI

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/assety.json")).expect("schemat assety.json"));

fn terminal_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(80)
}

fn uzycie_assety(schemat: &Value) -> String {
    let prog = schemat
        .get("prog")
        .and_then(Value::as_str)
        .unwrap_or("jarvo skrypt assety");
    let mut opcje: Vec<String> = Vec::new();
    let mut pozycyjne: Vec<String> = Vec::new();
    if let Some(grupy) = schemat.get("grupy").and_then(Value::as_array) {
        for g in grupy {
            let Some(akcje) = g.get("akcje").and_then(Value::as_array) else {
                continue;
            };
            for a in akcje {
                let akcja = a.get("akcja").and_then(Value::as_str).unwrap_or("");
                if akcja == "_SubParsersAction" {
                    continue;
                }
                let flagi = a.get("flagi").and_then(Value::as_array).cloned().unwrap_or_default();
                let nargs = a.get("nargs").and_then(Value::as_str);
                let wymagane = a.get("wymagane").and_then(Value::as_bool).unwrap_or(false);
                if flagi.is_empty() {
                    let dest = a.get("dest").and_then(Value::as_str).unwrap_or("");
                    let mut s = dest.to_owned();
                    if nargs != Some("A...") && !wymagane {
                        s = format!("[{s}]");
                    }
                    pozycyjne.push(s);
                } else {
                    let flaga = flagi.first().and_then(Value::as_str).unwrap_or("");
                    let mut s = if nargs == Some("0") {
                        flaga.to_owned()
                    } else {
                        let dest = a.get("dest").and_then(Value::as_str).unwrap_or("");
                        format!("{flaga} {}", dest.to_uppercase())
                    };
                    if !wymagane {
                        s = format!("[{s}]");
                    }
                    opcje.push(s);
                }
            }
        }
    }
    let prefix = format!("usage: {prog} ");
    let width = terminal_width().saturating_sub(2).max(20);
    let indent = " ".repeat(prefix.len());
    let pelne = format!(
        "{prefix}{}",
        opcje
            .iter()
            .chain(pozycyjne.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    );
    if pelne.chars().count() <= width {
        return pelne;
    }
    let mut linie: Vec<String> = Vec::new();
    let mut biezaca = prefix.clone();
    for czesc in &opcje {
        let na_poczatku = biezaca == prefix || biezaca == indent;
        let dodatek = (if na_poczatku { 0 } else { 1 }) + czesc_len(czesc);
        if !na_poczatku && biezaca.chars().count() + dodatek > width {
            linie.push(biezaca);
            biezaca = format!("{indent}{czesc}");
        } else if na_poczatku {
            biezaca.push_str(czesc);
        } else {
            biezaca.push(' ');
            biezaca.push_str(czesc);
        }
    }
    if !biezaca.trim().is_empty() {
        linie.push(biezaca);
    }
    if !pozycyjne.is_empty() {
        let mut biezaca = indent.clone();
        for czesc in &pozycyjne {
            let na_poczatku = biezaca == indent;
            let dodatek = (if na_poczatku { 0 } else { 1 }) + czesc_len(czesc);
            if !na_poczatku && biezaca.chars().count() + dodatek > width {
                linie.push(biezaca);
                biezaca = format!("{indent}{czesc}");
            } else if na_poczatku {
                biezaca.push_str(czesc);
            } else {
                biezaca.push(' ');
                biezaca.push_str(czesc);
            }
        }
        if !biezaca.trim().is_empty() {
            linie.push(biezaca);
        }
    }
    linie.join("\n")
}

fn czesc_len(s: &str) -> usize {
    s.chars().count()
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let url = pola
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", system::repr_napisu("url")))?
        .to_owned();
    let out = pola
        .get("out")
        .and_then(Value::as_str)
        .unwrap_or("out/wideo/src/assets")
        .to_owned();
    let podstrony = pola.get("podstrony").and_then(Value::as_str).unwrap_or("").to_owned();
    let film_flag = pola.get("film").is_some_and(fjson::prawdziwa);
    let wycinki = pola.get("wycinki").and_then(Value::as_str).unwrap_or("").to_owned();
    let wysokosc_max = pola.get("wysokosc_max").and_then(Value::as_i64).unwrap_or(WYSOKOSC_MAX);
    let wlasne = wlasne_wycinki(&wycinki)?;
    if !wlasne.is_empty() && !film_flag {
        let schemat = &*SCHEMAT;
        let prog = schemat
            .get("prog")
            .and_then(Value::as_str)
            .unwrap_or("jarvo skrypt assety");
        eprintln!("{}\n{prog}: error: --wycinki działa z --film", uzycie_assety(schemat));
        return Ok(2);
    }
    html_wideo::ensure_playwright()?;
    let podstrony_vec: Vec<String> = podstrony
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .collect();
    let w = zbierz(&url, Path::new(&out), &podstrony_vec)?;
    let mut wynik = Map::new();
    for k in ["tytul", "paleta", "fonty", "logo", "braki"] {
        wynik.insert(k.to_owned(), w.get(k).cloned().unwrap_or(Value::Null));
    }
    let marka_w = w.get("marka").cloned().unwrap_or(Value::Null);
    let mut marka_m = Map::new();
    marka_m.insert(
        "kolory".to_owned(),
        marka_w.get("kolory").cloned().unwrap_or(Value::Null),
    );
    marka_m.insert(
        "charakter".to_owned(),
        marka_w.get("charakter").cloned().unwrap_or(Value::Null),
    );
    marka_m.insert("css".to_owned(), marka_w.get("css").cloned().unwrap_or(Value::Null));
    wynik.insert("marka".to_owned(), Value::Object(marka_m));
    wynik.insert(
        "zrzutow".to_owned(),
        Value::from(
            w.get("zrzuty")
                .and_then(Value::as_array)
                .map(|a| a.len() as i64)
                .unwrap_or(0),
        ),
    );
    wynik.insert(
        "plik".to_owned(),
        Value::String(edytor::as_posix(&Path::new(&out).join("assety.json"))),
    );
    if film_flag {
        let uklad = film(
            &url,
            &Path::new(&out).join("film"),
            &podstrony_vec,
            wysokosc_max,
            &wlasne,
        )?;
        let mut film_m = Map::new();
        film_m.insert(
            "uklad".to_owned(),
            Value::String(edytor::as_posix(&Path::new(&out).join("film").join("uklad.json"))),
        );
        for (k, v) in podsumowanie_filmu(&uklad) {
            film_m.insert(k, v);
        }
        wynik.insert("film".to_owned(), Value::Object(film_m));
    }
    println!("{}", fjson::dumps(&Value::Object(wynik), false, false, Some(2)));
    Ok(0)
}

/// Uruchamia `jarvo skrypt assety` z argumentami `argv` (bez nazwy skryptu).
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
