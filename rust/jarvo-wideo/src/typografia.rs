//! `typografia.py`: plan typografii jak z montażu (reżyser z reguł, poprawki, paleta z kadru, kamera z głębią,
//! efekty z maski osoby, arkusze i kontrola napisów). Natywnie, bez Pythona i PyO3.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use crate::akcenty;
use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, Dane};
use crate::klipy;
use crate::maska as native_maska;
use crate::projekt;
use crate::wideo_lib;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/typografia.json")).expect("schemat typografia.json"));
static RE_CYFRA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d").expect("regex cyfry"));
static RE_PRZYMIOTNIK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\w{2,}(ego|emu|ymi|ich|ych|ym|im|ej|ą|ny|na|ne|wy|wa|we|ki|ka|kie|owy|owa|owe|ój|oja|oje)$")
        .expect("regex PRZYMIOTNIK")
});
static RE_HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#[0-9A-Fa-f]{6}$").expect("regex HEX"));
static JEDNOSTKI: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    [
        "zł",
        "zl",
        "pln",
        "eur",
        "euro",
        "usd",
        "%",
        "proc",
        "procent",
        "tys",
        "mln",
        "mld",
        "km",
        "kg",
        "h",
        "min",
        "złotych",
        "złote",
        "złoty",
        "procentów",
    ]
    .into_iter()
    .collect()
});

const INTERP_PRZERWA: [&str; 5] = [",", ";", ":", "—", "–"];
const PAUZA_TWARDA: f64 = 0.9;
const TRZYMAJ: f64 = 0.35;
const UDERZENIA: f64 = 0.34;
const KAMERA_PRZYSLONA: f64 = 0.5;
const ZA_ZNAKI: usize = 14;
const EFEKT_ZNAKI: usize = 18;
const EFEKT_KROK: f64 = 0.25;
const EFEKT_RUCH: f64 = 0.006;
const PIERSCIEN_GLOWA: f64 = 1.9;
const PIERSCIEN_W: (f64, f64) = (0.34, 0.9);
const PIERSCIEN_Y: f64 = 0.3;
const PIERSCIEN_MIN: f64 = 1.0;
const PRZEJSCIE_MIN: f64 = 1.1;
const PRZEJSCIE_V: f64 = 0.85;
const DROGA: f64 = 0.7;
const ZAPAS: f64 = 0.03;
const LITERA: f64 = 0.11;
const EFEKT_WAGA: [f64; 4] = [0.8, 1.0, 1.12, 1.25];
const OBROTY: f64 = 6.0;
const ZNAK: f64 = 0.62;
const EFEKT_BRZEG: f64 = 0.06;
const PRZEJSCIE_Y: f64 = 0.7;
const PALETA_ROZNICA: f64 = 40.0;
const PALETA_BOK: f64 = 96.0;
const KONTRAST_PLYTA: f64 = 1.6;
const KONTROLA_BOK: f64 = 540.0;
const KONTROLA_JS: &str = r#"async ([P, W, H, strefy, maska]) => {   // maska: pytaj o sylwetki osoby
    const sylwetka = maska ? async (t) => {
        const u = await window.__jarvoMaska(t);
        if (!u) return null;
        const im = new Image(); im.src = u; await im.decode(); return im;
    } : null;
    return await typoKontrola(P, W, H, { strefy, sylwetka });
}"#;
const WYJSCIE_CZAS: [(&str, f64); 3] = [("ciecie", 0.0), ("zanik", 0.16), ("smuga", 0.14)];

const POLA_BLOKU: [&str; 15] = [
    "start", "end", "uklad", "x", "y", "w", "rot", "tilt", "warstwa", "wejscie", "wyjscie", "rozmiar", "z", "kamera",
    "efekt",
];
const POLA_SLOWA: [&str; 14] = [
    "tekst", "waga", "linia", "glebia", "kolor", "kroj", "styl", "plyta", "wejscie", "wielkie", "skala", "t", "k", "z",
];
const POLA_KAMERY: [&str; 3] = ["styl", "przyslona", "ostrosc"];

const KOLORY: [(&str, f64, &str, &str, f64); 9] = [
    ("czerwony", 355.0, "#B3122E", "#FF5A5F", 0.0),
    ("złoty", 45.0, "#A87A12", "#F2C94C", 0.0),
    ("niebieski", 215.0, "#1D4ED8", "#7CB7FF", 0.0),
    ("turkusowy", 180.0, "#0E7C86", "#5EEAD4", 0.0),
    ("różowy", 325.0, "#BE185D", "#FF7AC6", 0.0),
    ("fioletowy", 265.0, "#6D28D9", "#B79CFF", 0.05),
    ("zielony", 140.0, "#15803D", "#4ADE80", 0.1),
    ("pomarańczowy", 25.0, "#C2410C", "#FF8A3D", 0.05),
    ("limonkowy", 80.0, "#4D7C0F", "#C6F432", 0.3),
];

// ---------------------------------------------------------------- pomocnicze

fn sciezka(s: &str) -> PathBuf {
    system::pathlib(OsStr::new(s))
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

fn py_repr(v: Option<&Dane>) -> String {
    v.map(Dane::repr).unwrap_or_else(|| "None".to_owned())
}

fn py_str(v: Option<&Dane>) -> String {
    v.map(Dane::tekst).unwrap_or_else(|| "None".to_owned())
}

fn py_str_value(v: &Value) -> String {
    match v {
        Value::Null => "None".to_owned(),
        Value::Bool(b) => {
            if *b {
                "True".to_owned()
            } else {
                "False".to_owned()
            }
        }
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(a) => {
            let czesci: Vec<String> = a.iter().map(Value::to_string).collect();
            format!("[{}]", czesci.join(", "))
        }
        Value::Object(m) => {
            let czesci: Vec<String> = m.iter().map(|(k, v)| format!("{k:?}: {}", v)).collect();
            format!("{{{}}}", czesci.join(", "))
        }
    }
}

fn arg_tekst(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    pola.get(klucz).and_then(Value::as_str).map(str::to_owned)
}

fn arg_flaga(pola: &Map<String, Value>, klucz: &str) -> bool {
    pola.get(klucz).is_some_and(fjson::prawdziwa)
}

fn arg_f64(pola: &Map<String, Value>, klucz: &str) -> Option<f64> {
    pola.get(klucz).and_then(Value::as_f64)
}

fn arg_i64(pola: &Map<String, Value>, klucz: &str) -> Option<i64> {
    pola.get(klucz)
        .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|u| u as i64)))
}

fn f_or(v: Option<&Dane>, dom: f64) -> f64 {
    v.and_then(|x| edytor::float_z_dane(x).ok()).unwrap_or(dom)
}

fn f_truthy(v: Option<&Dane>, dom: f64) -> Result<f64, BladSkryptu> {
    match v {
        Some(x) if x.prawda() => Ok(edytor::float_z_dane(x)?),
        _ => Ok(dom),
    }
}

fn f_req(v: Option<&Dane>, klucz: &str) -> Result<f64, BladSkryptu> {
    let x = v.ok_or_else(|| brak_klucza(klucz))?;
    Ok(edytor::float_z_dane(x)?)
}

fn brak_klucza(klucz: &str) -> BladSkryptu {
    traceback("KeyError", format!("'{klucz}'"))
}

fn lista_ref<'a>(v: Option<&'a Dane>) -> &'a [Dane] {
    match v {
        Some(Dane::List(l)) | Some(Dane::Tuple(l)) => l.as_slice(),
        _ => &[],
    }
}

fn word_tekst(w: &Dane) -> String {
    w.get("tekst").map(Dane::tekst).unwrap_or_default()
}

fn word_waga(w: &Dane) -> i64 {
    w.get("waga").map(|v| edytor::int_or(Some(v), 1)).unwrap_or(1)
}

fn word_t(w: &Dane) -> f64 {
    f_or(w.get("t"), 0.0)
}

fn truthy_list4(v: Option<&Dane>) -> Option<[f64; 4]> {
    let v = v?;
    if !v.prawda() {
        return None;
    }
    let l = v.jako_lista()?;
    if l.len() < 4 {
        return None;
    }
    Some([
        f_or(l.first(), 0.0),
        f_or(l.get(1), 0.0),
        f_or(l.get(2), 0.0),
        f_or(l.get(3), 0.0),
    ])
}

fn endswith_any(s: &str, koncowki: &[&str]) -> bool {
    koncowki.iter().any(|k| s.ends_with(k))
}

fn czyste(s: &str) -> String {
    akcenty::czyste(s)
}

fn liczba(slowo: &str) -> bool {
    RE_CYFRA.is_match(slowo) || akcenty::LICZEBNIKI.contains(czyste(slowo).as_str())
}

fn koniec_zly(s: &str) -> bool {
    if !(akcenty::STOP.contains(s) || matches!(s, "nie" | "no" | "not")) {
        return false;
    }
    !matches!(
        s,
        "się" | "sie" | "mi" | "mnie" | "go" | "jest" | "tak" | "tu" | "tam"
    )
}

fn rng(klucz: &[String]) -> f64 {
    let mut h: u32 = 2166136261;
    let tekst = klucz.join("|");
    for ch in tekst.chars() {
        h = (h ^ (ch as u32)).wrapping_mul(16777619);
    }
    h as f64 / 4294967296.0
}

#[derive(Clone, Debug)]
struct Slowo {
    a: f64,
    b: f64,
    tekst: String,
    z: f64,
    wynik: f64,
    waga: i64,
}

struct Tempo {
    slow: i64,
    dlugosc: f64,
    idealnie: f64,
}

fn tempo(nazwa: &str) -> Tempo {
    match nazwa {
        "spokojne" => Tempo {
            slow: 5,
            dlugosc: 2.8,
            idealnie: 3.5,
        },
        "ostre" => Tempo {
            slow: 3,
            dlugosc: 1.8,
            idealnie: 2.0,
        },
        _ => Tempo {
            slow: 4,
            dlugosc: 2.4,
            idealnie: 3.0,
        },
    }
}

#[derive(Clone, Copy)]
struct MotywCechy {
    skos: f64,
    ciecie: &'static str,
    zwykle: &'static str,
    styl: &'static str,
    hit: &'static str,
}

fn motyw_cechy(motyw: &str) -> Option<MotywCechy> {
    let c = |skos: f64, ciecie: &'static str, zwykle: &'static str, styl: &'static str, hit: &'static str| MotywCechy {
        skos,
        ciecie,
        zwykle,
        styl,
        hit,
    };
    Some(match motyw {
        "czysty" => c(5.0, "zanik", "zanik", "wypelnij", "wypelnij"),
        "kino" => c(7.0, "smuga", "zanik", "wypelnij", "3d"),
        "ulica" => c(4.0, "ciecie", "ciecie", "wypelnij", "wypelnij"),
        "energia" => c(10.0, "smuga", "zanik", "wypelnij", "blask"),
        "elegancki" => c(3.0, "zanik", "zanik", "wypelnij", "wypelnij"),
        "podcast" => c(3.0, "ciecie", "ciecie", "obrys", "obrys"),
        "vlog" => c(8.0, "zanik", "zanik", "obrys", "3d"),
        "komiks" => c(10.0, "smuga", "zanik", "obrys", "3d"),
        "magazyn" => c(2.0, "zanik", "zanik", "wypelnij", "wypelnij"),
        "tech" => c(0.0, "ciecie", "ciecie", "wypelnij", "tlo"),
        "nowoczesny" => c(4.0, "smuga", "zanik", "wypelnij", "wypelnij"),
        "retro" => c(6.0, "zanik", "zanik", "wypelnij", "3d"),
        "neon" => c(5.0, "zanik", "zanik", "wypelnij", "blask"),
        "show" => c(6.0, "zanik", "zanik", "show", "show"),
        _ => return None,
    })
}

fn skos_motywu(motyw: &str, dom: f64) -> f64 {
    motyw_cechy(motyw).map(|c| c.skos).unwrap_or(dom)
}

fn kamera_motywu(motyw: &str) -> &'static str {
    match motyw {
        "energia" | "komiks" | "ulica" | "show" | "neon" => "dynamiczna",
        _ => "spokojna",
    }
}

// ---------------------------------------------------------------- dane wejściowe: słowa, głośność, cięcia

fn glosnosc(src: &Path, slowa: &[(f64, f64)]) -> Result<Vec<f64>, BladSkryptu> {
    if slowa.is_empty() {
        return Ok(Vec::new());
    }
    let cmd = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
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
    let out = Command::new(&cmd[0])
        .args(&cmd[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&cmd[0]))))?;
    let bajty = &out.stdout[..out.stdout.len() / 2 * 2];
    let pcm: Vec<i16> = bajty
        .chunks_exact(2)
        .map(|c| i16::from_ne_bytes([c[0], c[1]]))
        .collect();
    let mut wynik = Vec::with_capacity(slowa.len());
    for &(a, b) in slowa {
        let i = (0.0f64.max(a) * 8000.0) as usize;
        let j = f64::max(a, b).max(0.0) * 8000.0;
        let j = j as usize;
        let start = i.min(pcm.len());
        let end = f64::max(j as f64, (i + 1) as f64).min(pcm.len() as f64) as usize;
        let chunk: &[i16] = if start < end { &pcm[start..end] } else { &[] };
        if chunk.is_empty() {
            wynik.push(-90.0);
            continue;
        }
        let suma: f64 = chunk.iter().map(|&x| (x as f64) * (x as f64)).sum();
        let rms = (suma / chunk.len() as f64).sqrt();
        wynik.push(20.0 * (rms / 32768.0 + 1e-9).log10());
    }
    Ok(wynik)
}

fn slowa_osi(proj: &Dane, analizuj: bool) -> Result<(Vec<Slowo>, Vec<f64>), BladSkryptu> {
    let clips = proj
        .get("clips")
        .ok_or_else(|| brak_klucza("clips"))?
        .jako_lista()
        .cloned()
        .unwrap_or_default();
    let mut out: Vec<Slowo> = Vec::new();
    let mut ciecia: Vec<f64> = Vec::new();
    let mut cache: HashMap<PathBuf, (Vec<(f64, f64, String)>, Vec<f64>, Vec<f64>)> = HashMap::new();
    for (n, (c, s, e)) in projekt::layout(&clips).into_iter().enumerate() {
        if n > 0 {
            ciecia.push(edytor::zaokraglij(s, 3));
        }
        if c.get("kind").and_then(Dane::as_str) == Some("image") {
            continue;
        }
        let src_tekst = c
            .get("src")
            .map(Dane::tekst)
            .ok_or_else(|| brak_klucza("src"))?;
        let src = PathBuf::from(&src_tekst);
        if !cache.contains_key(&src) {
            let mowa: Dane = if analizuj {
                let v = klipy::analiza_mowy(&src, false)?;
                edytor::dane_z_json(&v)
            } else {
                let sp = edytor::speech_path(&src);
                if sp.is_file() {
                    let tekst = przenosne::czytaj_tekst(&sp, Kodowanie::Utf8, 10)?;
                    edytor::dane_z_json(&parsuj_json(&tekst)?)
                } else {
                    Dane::pusty()
                }
            };
            let mut words: Vec<(f64, f64, String)> = Vec::new();
            for w in lista_ref(mowa.get("words")) {
                let l = match w.jako_lista() {
                    Some(l) if l.len() >= 3 => l,
                    _ => continue,
                };
                let tekst = py_str(l.get(2));
                if edytor::is_filler(&tekst) {
                    continue;
                }
                let a = f_or(l.first(), 0.0);
                let b = f_or(l.get(1), 0.0);
                words.push((a, b, tekst));
            }
            let db = if analizuj {
                let pary: Vec<(f64, f64)> = words.iter().map(|(a, b, _)| (*a, *b)).collect();
                glosnosc(&src, &pary)?
            } else {
                vec![0.0; words.len()]
            };
            let z = akcenty::z_glosnosci(&db);
            let sceny = if analizuj { klipy::sceny(&src, 0.35)? } else { Vec::new() };
            cache.insert(src.clone(), (words, z, sceny));
        }
        let Some((words, z, sceny)) = cache.get(&src).cloned() else {
            continue;
        };
        let c_in = f_req(c.get("in"), "in")?;
        let c_out = f_req(c.get("out"), "out")?;
        let sp = f_truthy(c.get("speed"), 1.0)?;
        for ((a, b, w), zz) in words.iter().zip(z.iter()) {
            let mid = (*a + *b) / 2.0;
            if !(c_in <= mid && mid < c_out) {
                continue;
            }
            out.push(Slowo {
                a: edytor::zaokraglij(s + (f64::max(*a, c_in) - c_in) / sp, 3),
                b: edytor::zaokraglij(s + (f64::min(*b, c_out) - c_in) / sp, 3),
                tekst: w.clone(),
                z: *zz,
                wynik: 0.0,
                waga: 0,
            });
        }
        for t in &sceny {
            if c_in < *t && *t < c_out {
                ciecia.push(edytor::zaokraglij(s + (*t - c_in) / sp, 3));
            }
        }
    }
    out.sort_by(|a, b| a.a.partial_cmp(&b.a).unwrap_or(Ordering::Equal));
    ciecia.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    ciecia.dedup_by(|a, b| *a == *b);
    Ok((out, ciecia))
}

// ---------------------------------------------------------------- reżyser: wagi, frazy, linie, układ

fn waga(s: f64) -> i64 {
    if s < 0.5 {
        0
    } else if s < 1.5 {
        1
    } else if s < 2.5 {
        2
    } else {
        3
    }
}

fn ustaw_wagi(slowa: &mut [Slowo]) {
    for i in 0..slowa.len() {
        let nast_a = slowa.get(i + 1).map(|w| w.a);
        let ost = endswith_any(slowa[i].tekst.trim_end(), &akcenty::INTERP_KONIEC)
            || nast_a.is_none()
            || nast_a.unwrap_or(0.0) - slowa[i].b > 0.6;
        let wynik = akcenty::wynik_slowa(&slowa[i].tekst, slowa[i].z, ost);
        slowa[i].wynik = wynik;
        slowa[i].waga = waga(wynik);
    }
}

fn frazy(slowa: &[Slowo], ciecia: &[f64], tempo_nazwa: &str) -> Vec<Vec<Slowo>> {
    let lim = tempo(tempo_nazwa);
    let n = slowa.len();
    if n == 0 {
        return Vec::new();
    }
    let musi = |i: usize| -> bool {
        let a = &slowa[i];
        let b = &slowa[i + 1];
        endswith_any(a.tekst.trim_end(), &akcenty::INTERP_KONIEC)
            || b.a - a.b > PAUZA_TWARDA
            || ciecia
                .iter()
                .any(|t| a.b - 0.05 <= *t && *t <= b.a + 0.05)
    };
    let tw: Vec<bool> = (0..n - 1).map(musi).collect();
    let koszt = |a: usize, b: usize| -> f64 {
        let blok = &slowa[a..=b];
        let k = blok.len();
        let dl = blok[blok.len() - 1].b - blok[0].a;
        if k as i64 > lim.slow + 1
            || (k > 1 && dl > lim.dlugosc + 1.0)
            || (a..b).any(|idx| tw.get(idx).copied().unwrap_or(false))
        {
            return f64::INFINITY;
        }
        let ile: f64 = blok.iter().map(|w| if w.waga == 0 { 0.5 } else { 1.0 }).sum();
        let mut c = 0.8
            + 0.6 * (ile - lim.idealnie).powi(2)
            + 3.0 * (dl - lim.dlugosc).max(0.0)
            + if ile > lim.slow as f64 { 2.5 } else { 0.0 };
        if let Some(hit) = blok.iter().rposition(|w| w.waga == 3)
            && k - 1 - hit >= 2
        {
            c += 1.5;
        }
        if b < n - 1 && !tw[b] {
            let ost = &slowa[b];
            let nast = &slowa[b + 1];
            c += 2.0 - 6.0 * (nast.a - ost.b).min(0.8);
            if endswith_any(ost.tekst.trim_end(), &INTERP_PRZERWA) {
                c -= 2.5;
            }
            let oc = czyste(&ost.tekst);
            let nc = czyste(&nast.tekst);
            if koniec_zly(&oc) {
                c += 5.0;
            }
            if matches!(nc.as_str(), "się" | "sie") {
                c += 5.0;
            }
            if liczba(&ost.tekst) && !akcenty::STOP.contains(nc.as_str()) {
                c += 6.0;
            }
            if RE_PRZYMIOTNIK.is_match(&oc)
                && !akcenty::STOP.contains(oc.as_str())
                && !akcenty::LICZEBNIKI.contains(oc.as_str())
                && !akcenty::STOP.contains(nc.as_str())
            {
                c += 2.0;
            }
        }
        c
    };
    let mut best = vec![f64::INFINITY; n + 1];
    best[0] = 0.0;
    let mut skad = vec![0usize; n + 1];
    for j in 1..=n {
        let lo = (j as i64 - lim.slow - 1).max(0) as usize;
        for i in lo..j {
            if best[i] < f64::INFINITY {
                let c = best[i] + koszt(i, j - 1);
                if c < best[j] {
                    best[j] = c;
                    skad[j] = i;
                }
            }
        }
        if best[j] == f64::INFINITY {
            best[j] = best[j - 1] + 1.0;
            skad[j] = j - 1;
        }
    }
    let mut out: Vec<Vec<Slowo>> = Vec::new();
    let mut j = n;
    while j > 0 {
        let i = skad[j];
        out.push(slowa[i..j].to_vec());
        j = i;
    }
    out.reverse();
    out
}

fn jednostka(blok: &[Slowo], j: usize) -> bool {
    j > 0
        && JEDNOSTKI.contains(czyste(&blok[j].tekst).as_str())
        && liczba(&blok[j - 1].tekst)
}

fn po_liczbie(blok: &[Slowo], j: usize) -> bool {
    j > 0
        && liczba(&blok[j - 1].tekst)
        && !akcenty::STOP.contains(czyste(&blok[j].tekst).as_str())
}

fn jednostki(blok: &mut [Slowo]) {
    for j in 1..blok.len() {
        if jednostka(blok, j) {
            if blok[j].waga == 3 {
                blok[j - 1].waga = 3;
            }
            blok[j].waga = blok[j - 1].waga.min(2);
        }
    }
}

fn popraw_wagi_bloku(blok: &mut Vec<Slowo>) {
    let mut mocne: Vec<usize> = blok
        .iter()
        .enumerate()
        .filter(|(_, w)| w.waga == 3)
        .map(|(i, _)| i)
        .collect();
    mocne.sort_by(|&a, &b| blok[b].wynik.partial_cmp(&blok[a].wynik).unwrap_or(Ordering::Equal));
    for &i in mocne.iter().skip(1) {
        blok[i].waga = 2;
    }
    if !blok.iter().any(|w| w.waga >= 2) {
        let mut kand: Vec<usize> = blok
            .iter()
            .enumerate()
            .filter(|(_, w)| !akcenty::STOP.contains(czyste(&w.tekst).as_str()))
            .map(|(i, _)| i)
            .collect();
        if kand.is_empty() {
            kand = (0..blok.len()).collect();
        }
        let mut best: Option<usize> = None;
        for &i in &kand {
            let lepszy = match best {
                None => true,
                Some(b) => {
                    let wa = (blok[i].wynik, blok[i].tekst.chars().count());
                    let wb = (blok[b].wynik, blok[b].tekst.chars().count());
                    wa.0 > wb.0 || (wa.0 == wb.0 && wa.1 > wb.1)
                }
            };
            if lepszy {
                best = Some(i);
            }
        }
        if let Some(i) = best {
            blok[i].waga = 2;
        }
    }
    jednostki(blok);
}

fn maja_grupy(g: &[Slowo]) -> bool {
    g.iter().any(|w| w.waga == 3)
}

fn sila_grupy(g: &[Slowo]) -> f64 {
    let mut wynik: Option<f64> = None;
    for w in g {
        if akcenty::STOP.contains(czyste(&w.tekst).as_str()) {
            continue;
        }
        wynik = Some(match wynik {
            Some(x) if x >= w.wynik => x,
            _ => w.wynik,
        });
    }
    wynik.unwrap_or(0.0)
}

fn rytm_uderzen(grupy: &mut [Vec<Slowo>], udzial: f64) {
    if grupy.is_empty() {
        return;
    }
    let cel = (edytor::zaokraglij_do_int(grupy.len() as f64 * udzial) as i64).max(1) as usize;
    let obecne: Vec<usize> = grupy
        .iter()
        .enumerate()
        .filter(|(_, g)| maja_grupy(g))
        .map(|(i, _)| i)
        .collect();
    let prog = edytor::zaokraglij_do_int(cel as f64 * 1.4).max(0) as usize;
    if obecne.len() > prog {
        let mut posortowane = obecne.clone();
        posortowane.sort_by(|&a, &b| {
            sila_grupy(&grupy[a])
                .partial_cmp(&sila_grupy(&grupy[b]))
                .unwrap_or(Ordering::Equal)
        });
        let ile = obecne.len() - prog;
        for &i in posortowane.iter().take(ile) {
            for w in &mut grupy[i] {
                if w.waga == 3 {
                    w.waga = 2;
                }
            }
        }
        return;
    }
    let mut kandydaci: Vec<usize> = grupy
        .iter()
        .enumerate()
        .filter(|(_, g)| !maja_grupy(g) && sila_grupy(g) > 0.0)
        .map(|(i, _)| i)
        .collect();
    kandydaci.sort_by(|&a, &b| {
        sila_grupy(&grupy[b])
            .partial_cmp(&sila_grupy(&grupy[a]))
            .unwrap_or(Ordering::Equal)
    });
    for sasiad in [false, true] {
        for &i in &kandydaci {
            if grupy.iter().filter(|g| maja_grupy(g)).count() >= cel {
                return;
            }
            if maja_grupy(&grupy[i])
                || (!sasiad
                    && ((i > 0 && maja_grupy(&grupy[i - 1]))
                        || (i + 1 < grupy.len() && maja_grupy(&grupy[i + 1]))))
            {
                continue;
            }
            let mut best: Option<usize> = None;
            for (j, w) in grupy[i].iter().enumerate() {
                if akcenty::STOP.contains(czyste(&w.tekst).as_str()) {
                    continue;
                }
                let key = (w.waga, w.wynik, w.tekst.chars().count());
                let lepszy = match best {
                    None => true,
                    Some(b) => {
                        let wb = &grupy[i][b];
                        let kb = (wb.waga, wb.wynik, wb.tekst.chars().count());
                        key.0 > kb.0
                            || (key.0 == kb.0 && (key.1 > kb.1 || (key.1 == kb.1 && key.2 > kb.2)))
                    }
                };
                if lepszy {
                    best = Some(j);
                }
            }
            if let Some(j) = best {
                grupy[i][j].waga = 3;
                jednostki(&mut grupy[i]);
            }
        }
    }
}

fn linie(blok: &[Slowo]) -> Vec<i64> {
    let mut out = Vec::with_capacity(blok.len());
    let mut li = 0i64;
    let mut cur_len = 0usize;
    let mut cur_has3 = false;
    let mut cur_has_ge1 = false;
    for (j, w) in blok.iter().enumerate() {
        let nowa = cur_len > 0
            && !jednostka(blok, j)
            && !(po_liczbie(blok, j) && cur_len == 1)
            && (cur_len >= 2
                || w.waga == 3
                || cur_has3
                || (w.waga >= 2 && cur_has_ge1));
        if nowa {
            li += 1;
            cur_len = 0;
            cur_has3 = false;
            cur_has_ge1 = false;
        }
        cur_len += 1;
        if w.waga == 3 {
            cur_has3 = true;
        }
        if w.waga >= 1 {
            cur_has_ge1 = true;
        }
        out.push(li);
    }
    out
}

fn energia(blok: &[Slowo]) -> f64 {
    if blok.is_empty() {
        return 0.0;
    }
    let suma: f64 = blok.iter().map(|w| 0.0f64.max(w.z)).sum();
    let maxw = blok.iter().map(|w| w.waga).max().unwrap_or(0) as f64;
    suma / blok.len() as f64 + maxw * 0.4
}

fn wybierz_uklad(blok: &[Slowo], i: usize, poprzednie: &[String], ziarno: i64, maska: bool) -> String {
    let en = energia(blok);
    if maska && blok.len() == 1 && blok[0].waga == 3 {
        return "za".to_owned();
    }
    let mut wagi: Vec<(&'static str, f64)> = if en < 0.9 {
        vec![
            ("kolumna", 3.0),
            ("schodki", 2.0),
            ("srodek", 1.5),
            ("rozrzut", 0.6),
        ]
    } else if en < 1.6 {
        vec![
            ("schodki", 3.0),
            ("kolumna", 2.0),
            ("skos", 1.5),
            ("3d", 1.0),
            ("rozrzut", 1.0),
        ]
    } else {
        vec![("skos", 3.0), ("3d", 2.0), ("schodki", 1.5), ("srodek", 1.0)]
    };
    if blok.len() == 1 {
        wagi.retain(|(k, _)| *k != "schodki" && *k != "rozrzut");
        if let Some(x) = wagi.iter_mut().find(|(k, _)| *k == "srodek") {
            x.1 += 1.0;
        } else {
            wagi.push(("srodek", 2.0));
        }
    }
    let ostatnie: Vec<&String> = if poprzednie.len() >= 2 {
        vec![&poprzednie[poprzednie.len() - 1], &poprzednie[poprzednie.len() - 2]]
    } else if poprzednie.len() == 1 {
        vec![&poprzednie[0]]
    } else {
        Vec::new()
    };
    for (k, kara) in ostatnie.iter().zip([0.15f64, 0.5f64]) {
        let ks: &str = k.as_str();
        if let Some(x) = wagi.iter_mut().find(|(n, _)| *n == ks) {
            x.1 *= kara;
        }
    }
    let suma: f64 = wagi.iter().map(|(_, v)| *v).sum();
    let mut los = rng(&[ziarno.to_string(), i.to_string(), "uklad".to_owned()]) * suma;
    for (k, v) in &wagi {
        los -= *v;
        if los <= 0.0 {
            return (*k).to_owned();
        }
    }
    wagi.first().map(|(k, _)| (*k).to_owned()).unwrap_or_else(|| "kolumna".to_owned())
}

fn wyjscie(motyw: &str, ciecie: bool, ostatnie: f64, przerwa: f64) -> &'static str {
    let c = motyw_cechy(motyw);
    if ciecie {
        if ostatnie >= 0.3 {
            c.map(|x| x.ciecie).unwrap_or("zanik")
        } else {
            "ciecie"
        }
    } else if przerwa >= 0.12 && ostatnie >= 0.3 {
        c.map(|x| x.zwykle).unwrap_or("zanik")
    } else {
        "ciecie"
    }
}

fn miejsce(i: usize, w: f64, h: f64, uklad: &str) -> (f64, f64, f64) {
    if h > w {
        let x = 0.46 + if i % 2 != 0 { 0.03 } else { -0.03 };
        let y = if uklad != "za" { 0.64 } else { 0.34 };
        (x, y, 0.7)
    } else {
        let strona = if i % 2 != 0 { 0.12 } else { -0.12 };
        let mult = if uklad == "kolumna" || uklad == "3d" { 1.0 } else { 0.0 };
        let y = if uklad != "za" { 0.7 } else { 0.4 };
        (0.5 + strona * mult, y, 0.5)
    }
}

// ---------------------------------------------------------------- miejsce z maską osoby

fn pole(a: &[f64; 4]) -> f64 {
    0.0f64.max(a[2] - a[0]) * 0.0f64.max(a[3] - a[1])
}

fn wspolne(a: &[f64; 4], b: Option<&[f64; 4]>) -> f64 {
    let Some(b) = b else {
        return 0.0;
    };
    pole(&[
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ])
}

fn rozmiar_bloku(b: &Dane, w: f64, big_w: f64, big_h: f64) -> (f64, f64) {
    let mut linie: HashMap<i64, usize> = HashMap::new();
    for x in lista_ref(b.get("slowa")) {
        let linia = x.get("linia").map(|v| edytor::int_or(Some(v), 0)).unwrap_or(0);
        let tekst = x.get("tekst").and_then(Dane::as_str).unwrap_or("");
        *linie.entry(linia).or_insert(0) += tekst.chars().count() + 1;
    }
    let max_v = linie.values().copied().max().unwrap_or(0);
    let znaki = 4usize.max(max_v.saturating_sub(1)) as f64;
    let bw = 0.8 * w;
    let px = bw * big_w / (0.52 * znaki);
    let bh = (linie.len() as f64 * px * 1.05 / big_h).min(if big_h > big_w { 0.3 } else { 0.5 });
    (bw, bh)
}

fn miejsce_z_maski(
    b: &Dane,
    o: &Dane,
    big_w: f64,
    big_h: f64,
    poprzednie: Option<(f64, f64)>,
) -> Result<Dane, BladSkryptu> {
    let pion = big_h > big_w;
    let baza = miejsce(
        0,
        big_w,
        big_h,
        b.get("uklad").and_then(Dane::as_str).unwrap_or("kolumna"),
    );
    let glowa = truthy_list4(o.get("glowa"));
    let twarz = glowa.map(|g| [g[0] - 0.03, g[1] - 0.02, g[2] + 0.03, g[3] + 0.03]);
    let osoba = truthy_list4(o.get("osoba"));
    let mut best: Option<Dane> = None;
    let mut wynik = f64::INFINITY;
    for w in [baza.2, baza.2 * 0.8, baza.2 * 0.62] {
        let (bw, bh) = rozmiar_bloku(b, w, big_w, big_h);
        for x in [0.28, 0.36, 0.44, 0.5, 0.56, 0.64, 0.72] {
            for y in [0.2, 0.28, 0.36, 0.44, 0.52, 0.6, 0.68, 0.76] {
                let r = [x - bw / 2.0, y - bh / 2.0, x + bw / 2.0, y + bh / 2.0];
                let p = pole(&r).max(1e-6);
                let mut c = 9.0 * wspolne(&r, twarz.as_ref()) / p
                    + 1.2 * wspolne(&r, osoba.as_ref()) / p;
                c += 1.6 * (x - baza.0).hypot(y - baza.1) + 1.5 * (1.0 - w / baza.2);
                let (gora, dol, prawo) = if pion { (0.14, 0.8, 0.86) } else { (0.06, 0.92, 0.96) };
                c += 6.0
                    * ((gora - r[1]).max(0.0)
                        + (r[3] - dol).max(0.0)
                        + (r[2] - prawo).max(0.0)
                        + (0.04 - r[0]).max(0.0));
                if let Some(pop) = poprzednie {
                    c += 0.35 * (x - pop.0).hypot(y - pop.1);
                }
                if c < wynik {
                    wynik = c;
                    best = Some(Dane::slownik([
                        ("x", Dane::Float(x)),
                        ("y", Dane::Float(y)),
                        ("w", Dane::Float(edytor::zaokraglij(w, 3))),
                    ]));
                }
            }
        }
    }
    best.ok_or_else(|| traceback("ValueError", "brak miejsca dla bloku"))
}

fn dl_slow(s: &[Dane]) -> usize {
    s.iter()
        .map(|x| word_tekst(x).chars().count())
        .sum::<usize>()
        + s.len().saturating_sub(1)
}

fn dl_zakres(words: &[Dane], a: usize, z: usize) -> usize {
    if a >= z || z > words.len() {
        return 0;
    }
    dl_slow(&words[a..z])
}

fn czesc_za(b: &Dane) -> Option<(usize, usize)> {
    let s = lista_ref(b.get("slowa"));
    let h = s.iter().position(|x| word_waga(x) == 3)?;
    if dl_zakres(s, h, h + 1) > ZA_ZNAKI {
        return None;
    }
    let mut i = h;
    let mut j = h + 1;
    if j < s.len() && word_waga(&s[j]) >= 2 && dl_zakres(s, i, j + 1) <= 12 {
        j += 1;
    }
    while i > 0 && word_waga(&s[i - 1]) == 0 && dl_zakres(s, i - 1, j) <= ZA_ZNAKI {
        i -= 1;
    }
    if s[..i].iter().all(|x| word_waga(x) == 0) {
        i = 0;
    }
    if s[j..].iter().all(|x| word_waga(x) == 0) {
        j = s.len();
    }
    let dlugosc = f_or(b.get("end"), 0.0) - f_or(b.get("start"), 0.0);
    let od = if i > 0 { word_t(&s[i]) } else { 0.0 };
    if dlugosc - od < 0.5
        || (i > 0 && od < 0.3)
        || (j < s.len() && dlugosc - word_t(&s[j]) < 0.3)
    {
        return None;
    }
    Some((i, j))
}

fn za_osoba(b: &Dane, o: &Dane, big_w: f64, big_h: f64) -> bool {
    let Some(g) = truthy_list4(o.get("glowa")) else {
        return false;
    };
    if !o.get("osoba").is_some_and(Dane::prawda) || czesc_za(b).is_none() {
        return false;
    }
    let gw = g[2] - g[0];
    let gh = g[3] - g[1];
    let pok = f_or(o.get("pokrycie"), 0.0);
    let pion = big_h > big_w;
    0.08 <= gh
        && gh <= 0.45
        && gw <= 0.4 * if pion { 0.94 } else { 0.7 }
        && g[1] >= if pion { 0.14 } else { 0.1 }
        && 0.04 <= pok
        && pok <= 0.7
}

fn linie_od_zera(slowa: &mut [Dane]) {
    let mut wartosci: Vec<i64> = slowa
        .iter()
        .map(|x| x.get("linia").map(|v| edytor::int_or(Some(v), 0)).unwrap_or(0))
        .collect();
    wartosci.sort_unstable();
    wartosci.dedup();
    let mapa: HashMap<i64, i64> = wartosci.into_iter().enumerate().map(|(n, v)| (v, n as i64)).collect();
    for x in slowa.iter_mut() {
        let linia = x.get("linia").map(|v| edytor::int_or(Some(v), 0)).unwrap_or(0);
        let nowa = mapa.get(&linia).copied().unwrap_or(0);
        x.set("linia", Dane::Int(nowa));
    }
}

fn wydziel_za(b: &Dane, i: usize, j: usize, g: [f64; 4], big_w: f64, big_h: f64) -> Vec<Dane> {
    let s = lista_ref(b.get("slowa"));
    let d0 = f_or(b.get("start"), 0.0);
    let b_id = b.get("id").map(Dane::tekst).unwrap_or_default();
    let czesc = |a: usize, z: usize, sufiks: &str| -> Dane {
        let od = if a > 0 { word_t(&s[a]) } else { 0.0 };
        let mut nb = IndexMap::new();
        if let Some(m) = b.jako_dict() {
            for (k, v) in m {
                if k != "slowa" {
                    nb.insert(k.clone(), v.clone());
                }
            }
        }
        nb.insert("id".to_owned(), Dane::Str(format!("{b_id}{sufiks}")));
        nb.insert("start".to_owned(), Dane::Float(edytor::zaokraglij(d0 + od, 3)));
        nb.insert(
            "end".to_owned(),
            b.get("end").cloned().unwrap_or(Dane::Null),
        );
        let mut slowa = Vec::new();
        for x in &s[a..z] {
            let mut w = x.clone();
            w.set(
                "t",
                Dane::Float(edytor::zaokraglij(word_t(x) - od, 3)),
            );
            w.set(
                "k",
                Dane::Float(edytor::zaokraglij(f_or(x.get("k"), 0.0) - od, 3)),
            );
            slowa.push(w);
        }
        linie_od_zera(&mut slowa);
        nb.insert("slowa".to_owned(), Dane::List(slowa));
        Dane::Dict(nb)
    };
    let mut za = czesc(i, j, if i > 0 { "b" } else { "" });
    let x = 0.7f64.min(0.3f64.max((g[0] + g[2]) / 2.0));
    let w = (if big_h > big_w { 0.94 } else { 0.7 }).min(2.0 * (x.min(1.0 - x) - 0.03));
    if let Some(Dane::List(slowa)) = za.get_mut("slowa") {
        for x_ in slowa.iter_mut() {
            x_.usun("glebia");
            x_.set("linia", Dane::Int(0));
        }
    }
    let bh = rozmiar_bloku(&za, w, big_w, big_h).1;
    za.set("uklad", Dane::Str("za".to_owned()));
    za.set("warstwa", Dane::Str("tyl".to_owned()));
    za.set("rot", Dane::Int(0));
    za.set("tilt", Dane::Int(0));
    za.set("x", Dane::Float(edytor::zaokraglij(x, 3)));
    za.set("w", Dane::Float(edytor::zaokraglij(w, 3)));
    za.set("z", Dane::Float(edytor::KAMERA_Z[1].1));
    za.set(
        "y",
        Dane::Float(edytor::zaokraglij(
            f64::min(0.7, f64::max(bh / 2.0 + 0.02, g[1] + 0.1 * bh)),
            3,
        )),
    );
    let za_start = f_or(za.get("start"), 0.0);
    let za_y = f_or(za.get("y"), 0.0);
    let mut czesci = vec![za];
    if i > 0 {
        let mut przed = czesc(0, i, "");
        przed.set(
            "end",
            Dane::Float(edytor::zaokraglij(za_start - 0.02, 3)),
        );
        przed.set("wyjscie", Dane::Str("ciecie".to_owned()));
        czesci.insert(0, przed);
    }
    if j < s.len() {
        let mut po = czesc(j, s.len(), if i > 0 { "c" } else { "b" });
        let ph = rozmiar_bloku(&po, f_or(po.get("w"), 0.0), big_w, big_h).1;
        let po_y = f_or(po.get("y"), 0.0);
        if (po_y - za_y).abs() < (bh + ph) / 2.0 + 0.02 {
            let ny = f64::min(0.8 - ph / 2.0, za_y + (bh + ph) / 2.0 + 0.04);
            po.set("y", Dane::Float(edytor::zaokraglij(ny, 3)));
        }
        czesci.push(po);
    }
    czesci
}

fn klucz_czasu(t: f64) -> u64 {
    let r = edytor::zaokraglij(t, 3);
    if r == 0.0 { 0.0f64.to_bits() } else { r.to_bits() }
}

fn uloz_z_maska(
    plan: &Dane,
    opisy: &[Dane],
    big_w: f64,
    big_h: f64,
    total: f64,
    udzial: f64,
) -> Result<Dane, BladSkryptu> {
    let mut plan = plan.clone();
    let mut bloki = plan.get("bloki").and_then(Dane::as_lista).cloned().unwrap_or_default();
    let mut po_t: HashMap<u64, &Dane> = HashMap::new();
    for x in opisy {
        po_t.insert(klucz_czasu(f_or(x.get("t"), 0.0)), x);
    }
    let mut poprz: Option<(f64, f64)> = None;
    let mut kandydaci: Vec<(usize, &Dane, (usize, usize), usize)> = Vec::new();
    for i in 0..bloki.len() {
        let b = &bloki[i];
        let mid = (f_or(b.get("start"), 0.0) + f_or(b.get("end"), 0.0)) / 2.0;
        let Some(o) = po_t.get(&klucz_czasu(mid)).copied() else {
            continue;
        };
        if !o.get("osoba").is_some_and(Dane::prawda) {
            continue;
        }
        let m = miejsce_z_maski(b, o, big_w, big_h, poprz)?;
        if let Some(md) = m.jako_dict() {
            for (k, v) in md {
                bloki[i].set(k, v.clone());
            }
        }
        let bx = f_or(bloki[i].get("x"), 0.0);
        let by = f_or(bloki[i].get("y"), 0.0);
        poprz = Some((bx, by));
        if za_osoba(&bloki[i], o, big_w, big_h)
            && let Some((a, z)) = czesc_za(&bloki[i])
        {
            let dl = dl_zakres(lista_ref(bloki[i].get("slowa")), a, z);
            kandydaci.push((i, o, (a, z), dl));
        }
    }
    let limit = (edytor::zaokraglij_do_int(bloki.len() as f64 * udzial) as i64).max(1) as usize;
    kandydaci.sort_by(|a, b| a.3.cmp(&b.3));
    let mut wybrane: IndexMap<usize, Vec<Dane>> = IndexMap::new();
    for (i, o, (a, z), _dl) in kandydaci {
        if wybrane.len() >= limit {
            continue;
        }
        let sasiad = (i > 0 && wybrane.contains_key(&(i - 1))) || wybrane.contains_key(&(i + 1));
        if sasiad {
            continue;
        }
        let Some(g) = truthy_list4(o.get("glowa")) else {
            continue;
        };
        wybrane.insert(i, wydziel_za(&bloki[i], a, z, g, big_w, big_h));
    }
    let mut nowe = Vec::new();
    for (i, b) in bloki.into_iter().enumerate() {
        if let Some(parts) = wybrane.shift_remove(&i) {
            nowe.extend(parts);
        } else {
            nowe.push(b);
        }
    }
    plan.set("bloki", Dane::List(nowe));
    Ok(edytor::normalize_typo(Some(&plan), total))
}

// ---------------------------------------------------------------- efekty z maską osoby

#[derive(Clone, Default)]
struct OpcjeEfektu {
    predkosc: Option<f64>,
    nachylenie: Option<f64>,
    kierunek: Option<String>,
    kolejnosc: Option<String>,
}

fn sledz_pkt(q: &Dane) -> Option<(f64, f64, f64)> {
    let l = q.jako_lista()?;
    if l.len() < 3 {
        return None;
    }
    Some((
        f_or(l.first(), 0.0),
        f_or(l.get(1), 0.0),
        f_or(l.get(2), 0.0),
    ))
}

fn sledz_w(s: &[Dane], t: f64) -> (f64, f64) {
    if s.is_empty() {
        return (0.0, 0.0);
    }
    let pkt: Vec<(f64, f64, f64)> = s.iter().filter_map(sledz_pkt).collect();
    if pkt.is_empty() {
        return (0.0, 0.0);
    }
    if t <= pkt[0].0 {
        return (pkt[0].1, pkt[0].2);
    }
    for para in pkt.windows(2) {
        let (t0, x0, y0) = para[0];
        let (t1, x1, y1) = para[1];
        if t < t1 {
            let f = (t - t0) / f64::max(1e-6, t1 - t0);
            return (x0 + (x1 - x0) * f, y0 + (y1 - y0) * f);
        }
    }
    let last = pkt[pkt.len() - 1];
    (last.1, last.2)
}

fn efekt_podzial(e: Option<&Dane>, d: f64) -> (Option<Dane>, Option<Dane>) {
    let Some(e) = e else {
        return (None, None);
    };
    let Some(ed) = e.jako_dict() else {
        return (None, None);
    };
    let mut drugi = IndexMap::new();
    for (k, v) in ed {
        if k != "sledz" {
            drugi.insert(k.clone(), v.clone());
        }
    }
    if let Some(sledz) = e.get("sledz").filter(|x| x.prawda()) {
        let s = sledz.jako_lista().cloned().unwrap_or_default();
        let (x, y) = sledz_w(&s, d);
        let mut nowy = vec![Dane::List(vec![
            Dane::Float(0.0),
            Dane::Float(edytor::zaokraglij(x, 4)),
            Dane::Float(edytor::zaokraglij(y, 4)),
        ])];
        for q in &s {
            if let Some((t, dx, dy)) = sledz_pkt(q)
                && t > d
            {
                let oryginal = q.jako_lista().cloned().unwrap_or_default();
                nowy.push(Dane::List(vec![
                    Dane::Float(edytor::zaokraglij(t - d, 3)),
                    oryginal.get(1).cloned().unwrap_or(Dane::Float(dx)),
                    oryginal.get(2).cloned().unwrap_or(Dane::Float(dy)),
                ]));
            }
        }
        drugi.insert("sledz".to_owned(), Dane::List(nowy));
    }
    (Some(e.clone()), Some(Dane::Dict(drugi)))
}

fn efekt_polacz(a: Option<&Dane>, b: Option<&Dane>, d: f64) -> Option<Dane> {
    if let Some(a) = a.filter(|x| x.jako_dict().is_some()) {
        return Some(a.clone());
    }
    let b = b?;
    let bd = b.jako_dict()?;
    let mut out = IndexMap::new();
    for (k, v) in bd {
        if k != "sledz" {
            out.insert(k.clone(), v.clone());
        }
    }
    if let Some(sledz) = b.get("sledz").filter(|x| x.prawda()) {
        let s = sledz.jako_lista().cloned().unwrap_or_default();
        let mut nowy = Vec::new();
        for q in &s {
            if let Some((t, dx, dy)) = sledz_pkt(q) {
                let oryginal = q.jako_lista().cloned().unwrap_or_default();
                nowy.push(Dane::List(vec![
                    Dane::Float(edytor::zaokraglij(t + d, 3)),
                    oryginal.get(1).cloned().unwrap_or(Dane::Float(dx)),
                    oryginal.get(2).cloned().unwrap_or(Dane::Float(dy)),
                ]));
            }
        }
        out.insert("sledz".to_owned(), Dane::List(nowy));
    }
    Some(Dane::Dict(out))
}

fn znaki(b: &Dane) -> usize {
    dl_slow(lista_ref(b.get("slowa")))
}

fn bez_ruchu_kamery(nb: &mut Dane, b: &Dane) {
    if b.get("kamera").is_none_or(|k| k.jako_dict().is_none()) {
        nb.set(
            "kamera",
            Dane::slownik([("ruch", Dane::Str("brak".to_owned()))]),
        );
    }
}

fn chwile_efektu(b: &Dane) -> Vec<f64> {
    let start = f_or(b.get("start"), 0.0);
    let end = f_or(b.get("end"), 0.0);
    let raw = ((end - start) / EFEKT_KROK) as i64 + 1;
    let n = raw.clamp(1, 16) as usize;
    (0..n)
        .map(|i| {
            edytor::zaokraglij(
                start + f64::min(end - start - 0.02, i as f64 * EFEKT_KROK),
                3,
            )
        })
        .collect()
}

fn slad<F>(
    b: &Dane,
    opisy: &[Dane],
    srodek: F,
) -> (Option<[f64; 2]>, Vec<Dane>)
where
    F: Fn([f64; 4]) -> (f64, f64),
{
    let start = f_or(b.get("start"), 0.0);
    let mut pkt: Vec<(f64, f64, f64)> = Vec::new();
    for o in opisy {
        if !o.get("glowa").is_some_and(Dane::prawda) || !o.get("osoba").is_some_and(Dane::prawda) {
            continue;
        }
        let Some(g) = truthy_list4(o.get("glowa")) else {
            continue;
        };
        let (x, y) = srodek(g);
        pkt.push((f_or(o.get("t"), 0.0) - start, x, y));
    }
    if pkt.is_empty() {
        return (None, Vec::new());
    }
    let (_t0, x0, y0) = pkt[0];
    let mut slad: Vec<Dane> = pkt
        .iter()
        .map(|(t, x, y)| {
            Dane::List(vec![
                Dane::Float(edytor::zaokraglij(0.0f64.max(*t), 3)),
                Dane::Float(edytor::zaokraglij(x - x0, 4)),
                Dane::Float(edytor::zaokraglij(y - y0, 4)),
            ])
        })
        .collect();
    let max_dx = slad
        .iter()
        .filter_map(sledz_pkt)
        .map(|(_, dx, dy)| dx.abs().max(dy.abs()))
        .fold(0.0f64, f64::max);
    if max_dx < EFEKT_RUCH {
        slad = Vec::new();
    }
    slad.truncate(edytor::EFEKT_SLEDZ);
    (Some([x0, y0]), slad)
}

fn pierscien_z_maski(
    b: &Dane,
    opisy: &[Dane],
    big_w: f64,
    big_h: f64,
    opcje: &OpcjeEfektu,
) -> Result<Dane, String> {
    let g0 = opisy
        .iter()
        .filter(|o| o.get("glowa").is_some_and(Dane::prawda) && o.get("osoba").is_some_and(Dane::prawda))
        .find_map(|o| truthy_list4(o.get("glowa")));
    let Some(g0) = g0 else {
        return Err("w bloku nie widać głowy osoby (maska.py opis)".to_owned());
    };
    let (baza, slad) = slad(b, opisy, |g| {
        ((g[0] + g[2]) / 2.0, g[1] + PIERSCIEN_Y * (g[3] - g[1]))
    });
    let Some([bx, by]) = baza else {
        return Err("w bloku nie widać głowy osoby (maska.py opis)".to_owned());
    };
    let mut x = bx;
    let mut y = by;
    let gw = g0[2] - g0[0];
    let mut w = PIERSCIEN_W.1.min(PIERSCIEN_W.0.max(PIERSCIEN_GLOWA * gw));
    w = 0.25f64.max(w.min(2.0 * (x.min(1.0 - x) - EFEKT_BRZEG)));
    x = f64::min(1.0 - EFEKT_BRZEG - w / 2.0, f64::max(EFEKT_BRZEG + w / 2.0, x));
    let d = w * big_w;
    let slowa = lista_ref(b.get("slowa"));
    let mut najdl = 0.0f64;
    let mut waga_min = f64::INFINITY;
    for s in slowa {
        let wg = word_waga(s).clamp(0, 3) as usize;
        let wsp = EFEKT_WAGA[wg];
        najdl = najdl.max(word_tekst(s).chars().count() as f64 * wsp);
        waga_min = waga_min.min(wsp);
    }
    if !waga_min.is_finite() {
        waga_min = 1.0;
    }
    let rozmiar = edytor::zaokraglij(
        f64::min(
            1.0,
            0.9 * (2.0 * std::f64::consts::PI / 3.0) * (d / 2.0)
                / f64::max(1.0, najdl * ZNAK * LITERA * d),
        ),
        3,
    );
    let dom = edytor::EFEKT_PREDKOSC.1;
    let vmax = (OBROTY * LITERA * 2.0 * rozmiar * waga_min).to_degrees() * 0.8;
    let predkosc = match opcje.predkosc {
        Some(p) if p != 0.0 => p,
        _ => edytor::zaokraglij(dom.min(vmax), 1),
    };
    let nachylenie = opcje.nachylenie.unwrap_or(edytor::EFEKT_NACHYLENIE.1);
    let kierunek = opcje
        .kierunek
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "lewo".to_owned());
    let mut efekt = IndexMap::new();
    efekt.insert("rodzaj".to_owned(), Dane::Str("pierscien".to_owned()));
    efekt.insert("kierunek".to_owned(), Dane::Str(kierunek));
    efekt.insert("predkosc".to_owned(), Dane::Float(predkosc));
    efekt.insert("nachylenie".to_owned(), Dane::Float(nachylenie));
    if !slad.is_empty() {
        efekt.insert("sledz".to_owned(), Dane::List(slad));
    }
    let mut nb = b.clone();
    nb.set("uklad", Dane::Str("srodek".to_owned()));
    nb.set("x", Dane::Float(edytor::zaokraglij(x, 4)));
    nb.set("y", Dane::Float(edytor::zaokraglij(y, 4)));
    nb.set("w", Dane::Float(edytor::zaokraglij(w, 4)));
    nb.set("rot", Dane::Int(0));
    nb.set("tilt", Dane::Int(0));
    nb.set("warstwa", Dane::Str("przod".to_owned()));
    nb.set("efekt", Dane::Dict(efekt));
    nb.usun("z");
    bez_ruchu_kamery(&mut nb, b);
    if rozmiar < 1.0 {
        nb.set("rozmiar", Dane::Float(rozmiar));
    } else {
        nb.usun("rozmiar");
    }
    Ok(nb)
}

fn przejscie_z_maski(
    b: &Dane,
    opisy: &[Dane],
    big_w: f64,
    _big_h: f64,
    opcje: &OpcjeEfektu,
) -> Result<Dane, String> {
    let g0 = opisy
        .iter()
        .find(|o| o.get("glowa").is_some_and(Dane::prawda) && o.get("osoba").is_some_and(Dane::prawda));
    let Some(g0) = g0 else {
        return Err("w bloku nie widać osoby (maska.py opis)".to_owned());
    };
    let Some(g) = truthy_list4(g0.get("glowa")) else {
        return Err("w bloku nie widać osoby (maska.py opis)".to_owned());
    };
    let Some(osoba) = truthy_list4(g0.get("osoba")) else {
        return Err("w bloku nie widać osoby (maska.py opis)".to_owned());
    };
    let (baza, slad) = slad(b, opisy, |q| ((q[0] + q[2]) / 2.0, q[3]));
    let Some([x, _y0]) = baza else {
        return Err("w bloku nie widać osoby (maska.py opis)".to_owned());
    };
    let y = f64::min(PRZEJSCIE_Y, f64::min(osoba[3] - 0.05, f64::max(0.2, g[3] + 0.1)));
    let start = f_or(b.get("start"), 0.0);
    let end = f_or(b.get("end"), 0.0);
    let w = edytor::zaokraglij(
        0.15f64.max(f64::min(
            x.min(1.0 - x) - 0.06,
            2.0 * (PRZEJSCIE_V * DROGA * (end - start) / 3.0 - ZAPAS),
        )),
        4,
    );
    let kierunek = opcje
        .kierunek
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "prawo".to_owned());
    let kolejnosc = opcje
        .kolejnosc
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "za-przod".to_owned());
    let mut efekt = IndexMap::new();
    efekt.insert("rodzaj".to_owned(), Dane::Str("przejscie".to_owned()));
    efekt.insert("kierunek".to_owned(), Dane::Str(kierunek));
    efekt.insert("kolejnosc".to_owned(), Dane::Str(kolejnosc));
    if !slad.is_empty() {
        efekt.insert("sledz".to_owned(), Dane::List(slad));
    }
    let mut nb = b.clone();
    nb.set("uklad", Dane::Str("srodek".to_owned()));
    nb.set("x", Dane::Float(edytor::zaokraglij(x, 4)));
    nb.set("y", Dane::Float(edytor::zaokraglij(y, 4)));
    nb.set("w", Dane::Float(w));
    nb.set("rot", Dane::Int(0));
    nb.set("tilt", Dane::Int(0));
    nb.set("warstwa", Dane::Str("przod".to_owned()));
    nb.set("efekt", Dane::Dict(efekt));
    let slowa: Vec<Dane> = lista_ref(b.get("slowa"))
        .iter()
        .map(|s| {
            let mut w = s.clone();
            w.set("linia", Dane::Int(0));
            w
        })
        .collect();
    nb.set("slowa", Dane::List(slowa));
    nb.usun("z");
    nb.usun("rozmiar");
    bez_ruchu_kamery(&mut nb, b);
    Ok(nb)
}

fn efekt_z_maski(
    b: &Dane,
    rodzaj: &str,
    opisy: &[Dane],
    big_w: f64,
    big_h: f64,
    opcje: &OpcjeEfektu,
) -> Result<Dane, String> {
    if rodzaj == "pierscien" {
        pierscien_z_maski(b, opisy, big_w, big_h, opcje)
    } else {
        przejscie_z_maski(b, opisy, big_w, big_h, opcje)
    }
}

fn energia_dane_slow(blok: &[Dane]) -> f64 {
    if blok.is_empty() {
        return 0.0;
    }
    let suma: f64 = blok.iter().map(|w| 0.0f64.max(f_or(w.get("z"), 0.0))).sum();
    let maxw = blok.iter().map(word_waga).max().unwrap_or(0) as f64;
    suma / blok.len() as f64 + maxw * 0.4
}

fn kandydaci_efektow(plan: &Dane, opisy: &[Dane]) -> IndexMap<String, String> {
    let bloki = lista_ref(plan.get("bloki"));
    let mut po_t: HashMap<u64, &Dane> = HashMap::new();
    for o in opisy {
        po_t.insert(klucz_czasu(f_or(o.get("t"), 0.0)), o);
    }
    let za: HashSet<usize> = bloki
        .iter()
        .enumerate()
        .filter(|(_, b)| b.get("warstwa").is_some_and(|x| x.rowny_str("tyl")))
        .map(|(i, _)| i)
        .collect();
    let mut ok: Vec<(f64, usize)> = Vec::new();
    for (i, b) in bloki.iter().enumerate() {
        let mid = (f_or(b.get("start"), 0.0) + f_or(b.get("end"), 0.0)) / 2.0;
        let o = po_t.get(&klucz_czasu(mid)).copied();
        let obok_za = za.contains(&i)
            || (i > 0 && za.contains(&(i - 1)))
            || za.contains(&(i + 1));
        if obok_za
            || !o.is_some_and(|x| {
                x.get("glowa").is_some_and(Dane::prawda) && x.get("osoba").is_some_and(Dane::prawda)
            })
            || b.ma_klucz("efekt")
            || znaki(b) > EFEKT_ZNAKI
            || !lista_ref(b.get("slowa")).iter().any(|w| word_waga(w) == 3)
        {
            continue;
        }
        let e = energia_dane_slow(lista_ref(b.get("slowa")))
            + 0.2 * (f_or(b.get("end"), 0.0) - f_or(b.get("start"), 0.0));
        ok.push((e, i));
    }
    let limit = (bloki.len() / 20).max(1);
    let mut wybrane: IndexMap<usize, String> = IndexMap::new();
    for (rodzaj, minimum) in [("pierscien", PIERSCIEN_MIN), ("przejscie", PRZEJSCIE_MIN)] {
        let mut n = 0usize;
        let mut ok_sorted = ok.clone();
        ok_sorted.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(Ordering::Equal)
                .then_with(|| b.1.cmp(&a.1))
        });
        for (_e, i) in ok_sorted {
            let b = &bloki[i];
            let sasiad = (i > 0 && wybrane.contains_key(&(i - 1))) || wybrane.contains_key(&(i + 1));
            if n >= limit
                || wybrane.contains_key(&i)
                || sasiad
                || f_or(b.get("end"), 0.0) - f_or(b.get("start"), 0.0) < minimum
            {
                continue;
            }
            wybrane.insert(i, rodzaj.to_owned());
            n += 1;
        }
    }
    let mut out = IndexMap::new();
    for (i, r) in wybrane {
        if let Some(b) = bloki.get(i) {
            out.insert(b.get("id").map(Dane::tekst).unwrap_or_default(), r);
        }
    }
    out
}

fn efekty_z_maska(
    film: &Path,
    plan: &Dane,
    wybor: &IndexMap<String, String>,
    big_w: f64,
    big_h: f64,
    total: f64,
    opcje: &OpcjeEfektu,
) -> Result<(Dane, Vec<String>), BladSkryptu> {
    let mut plan = plan.clone();
    let mut bloki = plan.get("bloki").and_then(Dane::as_lista).cloned().unwrap_or_default();
    let mut po_id: HashMap<String, usize> = HashMap::new();
    for (i, b) in bloki.iter().enumerate() {
        if let Some(id) = b.get("id") {
            po_id.insert(id.tekst(), i);
        }
    }
    let mut uwagi: Vec<String> = Vec::new();
    let mut chwile: IndexMap<String, Vec<f64>> = IndexMap::new();
    for (i, rodzaj) in wybor {
        let Some(&idx) = po_id.get(i) else {
            return Err(traceback("KeyError", format!("'{i}'")));
        };
        if rodzaj == "brak" {
            bloki[idx].usun("efekt");
        } else {
            chwile.insert(i.clone(), chwile_efektu(&bloki[idx]));
        }
    }
    if !chwile.is_empty() {
        let chwile_s: String = chwile
            .values()
            .flat_map(|ts| ts.iter().map(|t| format!("{t:.3}")))
            .collect::<Vec<_>>()
            .join(",");
        let raw = maska_opis(film, &chwile_s);
        let Some(raw) = raw else {
            return Err(BladSkryptu::SystemExit(
                "efekt potrzebuje maski osoby (maska.py, MODNet): bez sylwetki tył napisu szedłby po twarzy".to_owned(),
            ));
        };
        let opisy_val = parsuj_json(&raw)?;
        let opisy_d = edytor::dane_z_json(&opisy_val);
        let opisy: Vec<Dane> = match opisy_d {
            Dane::List(l) => l,
            inne => {
                return Err(traceback(
                    "TypeError",
                    format!("'{}' object is not iterable", typ_dane(&inne)),
                ));
            }
        };
        for (i, _ts) in chwile {
            let Some(&idx) = po_id.get(&i) else {
                continue;
            };
            let b_start = f_or(bloki[idx].get("start"), 0.0);
            let b_end = f_or(bloki[idx].get("end"), 0.0);
            let moje: Vec<Dane> = opisy
                .iter()
                .filter(|o| {
                    let t = f_or(o.get("t"), 0.0);
                    b_start - 1e-3 <= t && t <= b_end + 1e-3
                })
                .cloned()
                .collect();
            let rodzaj = wybor.get(&i).map(String::as_str).unwrap_or("");
            match efekt_z_maski(&bloki[idx], rodzaj, &moje, big_w, big_h, opcje) {
                Ok(nowy) => bloki[idx] = nowy,
                Err(exc) => uwagi.push(format!("{i}: {exc}; bez efektu")),
            }
        }
    }
    plan.set("bloki", Dane::List(bloki));
    Ok((edytor::normalize_typo(Some(&plan), total), uwagi))
}

// ---------------------------------------------------------------- paleta z kadru

fn barwa_d(a: f64, b: f64) -> f64 {
    let d = (a - b).abs() % 360.0;
    d.min(360.0 - d)
}

fn hex_rgb(h: &str) -> Result<(f64, f64, f64), BladSkryptu> {
    let bez = h.trim_start_matches('#');
    let n = u32::from_str_radix(bez, 16).map_err(|_| {
        traceback(
            "ValueError",
            format!("invalid literal for int() with base 16: {}", system::repr_napisu(bez)),
        )
    })?;
    Ok((
        ((n >> 16) & 255) as f64 / 255.0,
        ((n >> 8) & 255) as f64 / 255.0,
        (n & 255) as f64 / 255.0,
    ))
}

fn rgb_to_hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let maxc = r.max(g).max(b);
    let minc = r.min(g).min(b);
    let v = maxc;
    let s = if maxc == 0.0 { 0.0 } else { (maxc - minc) / maxc };
    if s == 0.0 {
        return (0.0, s, v);
    }
    let roz = maxc - minc;
    let rc = (maxc - r) / roz;
    let gc = (maxc - g) / roz;
    let bc = (maxc - b) / roz;
    let mut h = if r == maxc {
        bc - gc
    } else if g == maxc {
        2.0 + rc - bc
    } else {
        4.0 + gc - rc
    };
    h = (h / 6.0).rem_euclid(1.0);
    (h, s, v)
}

fn luminancja(r: f64, g: f64, b: f64) -> f64 {
    let f = |c: f64| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
}

fn kontrast(l1: f64, l2: f64) -> f64 {
    let a = l1.max(l2);
    let b = l1.min(l2);
    (a + 0.05) / (b + 0.05)
}

#[derive(Clone)]
struct Analiza {
    hist: [f64; 36],
    echo: [f64; 36],
    jasnosc: f64,
    barwnosc: f64,
    skora: f64,
}

fn analiza_kadru(klatki: &[Vec<u8>]) -> Analiza {
    let mut hist = [0.0f64; 36];
    let mut echo = [0.0f64; 36];
    let mut n = 0usize;
    let mut jas = 0.0f64;
    let mut chroma = 0.0f64;
    let mut skory = 0usize;
    for rgb in klatki {
        let mut i = 0usize;
        while i + 2 < rgb.len() {
            let r = rgb[i] as f64 / 255.0;
            let g = rgb[i + 1] as f64 / 255.0;
            let b = rgb[i + 2] as f64 / 255.0;
            let (h, s, v) = rgb_to_hsv(r, g, b);
            n += 1;
            jas += luminancja(r, g, b);
            let c = s * v;
            chroma += c;
            i += 3;
            if c < 0.12 {
                continue;
            }
            let k = ((h * 36.0) as i64).rem_euclid(36) as usize;
            let skora = 0.02 <= h && h <= 0.13 && 0.15 <= s && s <= 0.7 && v >= 0.3;
            if skora {
                skory += 1;
            }
            hist[k] += c * if skora { 0.3 } else { 1.0 };
            if s >= 0.55 && v >= 0.3 && !skora {
                echo[k] += 1.0;
            }
        }
    }
    let suma: f64 = hist.iter().sum();
    let suma = if suma == 0.0 { 1.0 } else { suma };
    let denom = n.max(1) as f64;
    let mut_hist = hist.map(|x| x / suma);
    let mut_echo = echo.map(|x| x / denom);
    Analiza {
        hist: mut_hist,
        echo: mut_echo,
        jasnosc: jas / denom,
        barwnosc: chroma / denom,
        skora: skory as f64 / denom,
    }
}

fn dobierz_palete(an: &Analiza, marka: Option<&str>) -> Result<Vec<String>, BladSkryptu> {
    let hist = &an.hist;
    let echo = &an.echo;
    let mut gladki = [0.0f64; 36];
    for k in 0..36 {
        gladki[k] = hist[(k + 35) % 36] * 0.5 + hist[k] + hist[(k + 1) % 36] * 0.5;
    }
    let mut dom_i = 0usize;
    let mut dom_v = gladki[0];
    for k in 1..36 {
        if gladki[k] > dom_v {
            dom_v = gladki[k];
            dom_i = k;
        }
    }
    let dom = dom_i as f64 * 10.0 + 5.0;
    let barwna = an.barwnosc >= 0.08 && gladki.iter().copied().fold(f64::NEG_INFINITY, f64::max) >= 0.12;
    let rozszczep = ((dom + 150.0) % 360.0, (dom + 210.0) % 360.0);
    let skory = an.skora;
    let ocena = |idx: usize| -> f64 {
        let (_, hue, _c, _j, smak) = KOLORY[idx];
        let mut konflikt = 0.0f64;
        for k in 0..36 {
            let hk = k as f64 * 10.0 + 5.0;
            konflikt += hist[k] * 0.0f64.max(1.0 - barwa_d(hue, hk) / 45.0);
        }
        let dop = if barwna {
            1.0 - barwa_d(hue, rozszczep.0).min(barwa_d(hue, rozszczep.1)) / 180.0
        } else {
            0.5
        };
        let mut ech = 0.0f64;
        for k in 0..36 {
            if barwa_d(hue, k as f64 * 10.0 + 5.0) <= 20.0 {
                ech += echo[k];
            }
        }
        let ech = (ech / 0.004).min(1.0);
        let skora_kara = if (12.0..=38.0).contains(&hue) {
            (3.0 * skory).min(0.35)
        } else if hue > 38.0 && hue <= 50.0 {
            (1.5 * skory).min(0.15)
        } else {
            0.0
        };
        (1.0 - konflikt) + 0.8 * dop + 0.35 * ech - skora_kara - smak
    };
    let mut ranking: Vec<usize> = (0..KOLORY.len()).collect();
    let wyniki: Vec<f64> = (0..KOLORY.len()).map(ocena).collect();
    ranking.sort_by(|&a, &b| wyniki[b].partial_cmp(&wyniki[a]).unwrap_or(Ordering::Equal));
    if let Some(marka) = marka.filter(|s| !s.is_empty()) {
        let (r, g, b) = hex_rgb(marka)?;
        let hm = rgb_to_hsv(r, g, b).0 * 360.0;
        let drugi = ranking
            .iter()
            .copied()
            .find(|&k| barwa_d(KOLORY[k].1, hm) >= PALETA_ROZNICA)
            .unwrap_or(ranking[0]);
        return Ok(vec![marka.to_uppercase(), KOLORY[drugi].2.to_owned()]);
    }
    let pierwszy = ranking[0];
    let drugi = ranking[1..]
        .iter()
        .copied()
        .find(|&k| barwa_d(KOLORY[k].1, KOLORY[pierwszy].1) >= PALETA_ROZNICA)
        .unwrap_or(ranking[0]);
    Ok(vec![KOLORY[pierwszy].2.to_owned(), KOLORY[drugi].2.to_owned()])
}

fn rodzina(kolor: &str) -> Option<(&'static str, &'static str)> {
    let k = kolor.to_uppercase();
    for (_, d, j, _, _) in KOLORY {
        if k == d.to_uppercase() || k == j.to_uppercase() {
            return Some((d, j));
        }
    }
    None
}

fn jasnosc_pod(rgb: &[u8], fw: usize, fh: usize, b: &Dane, big_w: f64, big_h: f64) -> f64 {
    let bw_bh = rozmiar_bloku(b, f_or(b.get("w"), 0.62), big_w, big_h);
    let bx = f_or(b.get("x"), 0.0);
    let by = f_or(b.get("y"), 0.0);
    let x0 = (((bx - bw_bh.0 / 2.0) * fw as f64) as i64).max(0);
    let x1 = (((bx + bw_bh.0 / 2.0) * fw as f64).ceil() as i64).min(fw as i64);
    let y0 = (((by - bw_bh.1 / 2.0) * fh as f64) as i64).max(0);
    let y1 = (((by + bw_bh.1 / 2.0) * fh as f64).ceil() as i64).min(fh as i64);
    let mut suma = 0.0f64;
    let mut n = 0usize;
    for y in y0..y1.max(y0 + 1) {
        for x in x0..x1.max(x0 + 1) {
            let yy = y.min(fh as i64 - 1).max(0) as usize;
            let xx = x.min(fw as i64 - 1).max(0) as usize;
            let i = (yy * fw + xx) * 3;
            let r = rgb.get(i).copied().unwrap_or(0) as f64 / 255.0;
            let g = rgb.get(i + 1).copied().unwrap_or(0) as f64 / 255.0;
            let bl = rgb.get(i + 2).copied().unwrap_or(0) as f64 / 255.0;
            suma += luminancja(r, g, bl);
            n += 1;
        }
    }
    suma / n.max(1) as f64
}

fn pokoloruj(plan: &Dane, paleta: &[String], tla: &IndexMap<String, f64>) -> Result<Dane, BladSkryptu> {
    let mut plan = plan.clone();
    let mut jasnosci: Vec<f64> = tla.values().copied().collect();
    jasnosci.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    if jasnosci.is_empty() {
        jasnosci.push(0.4);
    }
    let mediana = |c: &str| -> Result<f64, BladSkryptu> {
        let (r, g, b) = hex_rgb(c)?;
        let l = luminancja(r, g, b);
        let mut vals: Vec<f64> = jasnosci.iter().map(|j| kontrast(l, *j)).collect();
        vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
        Ok(vals[vals.len() / 2])
    };
    let mut wybrane: Vec<String> = Vec::new();
    for k in paleta {
        if let Some((ciemny, jasny)) = rodzina(k) {
            let md = mediana(ciemny)?;
            let mj = mediana(jasny)?;
            if mj > md {
                wybrane.push(jasny.to_uppercase());
            } else {
                wybrane.push(ciemny.to_uppercase());
            }
        } else {
            wybrane.push(k.to_uppercase());
        }
    }
    plan.set(
        "paleta",
        Dane::List(wybrane.iter().map(|x| Dane::Str(x.clone())).collect()),
    );
    let mut n = 0usize;
    let mut bez = 0usize;
    if let Some(Dane::List(bloki)) = plan.get_mut("bloki") {
        for b in bloki.iter_mut() {
            let id = b.get("id").map(Dane::tekst).unwrap_or_default();
            let slowa = lista_ref(b.get("slowa")).to_vec();
            let mut cel: Vec<usize> = slowa
                .iter()
                .enumerate()
                .filter(|(_, w)| word_waga(w) == 3)
                .map(|(i, _)| i)
                .collect();
            if cel.is_empty() {
                bez += 1;
                let ma_dwa = slowa.iter().any(|w| word_waga(w) == 2);
                if bez % 2 == 1 && ma_dwa {
                    let mut best: Option<usize> = None;
                    for (i, w) in slowa.iter().enumerate() {
                        if word_waga(w) != 2 {
                            continue;
                        }
                        let lepszy = match best {
                            None => true,
                            Some(j) => word_tekst(w).chars().count() > word_tekst(&slowa[j]).chars().count(),
                        };
                        if lepszy {
                            best = Some(i);
                        }
                    }
                    if let Some(i) = best {
                        cel.push(i);
                    }
                }
            }
            let uklad_za = b.get("uklad").is_some_and(|u| u.rowny_str("za"));
            if let Some(Dane::List(slowa_mut)) = b.get_mut("slowa") {
                for &j in &cel {
                    if slowa_mut.get(j).is_none_or(|w| w.ma_klucz("kolor")) {
                        continue;
                    }
                    if wybrane.is_empty() {
                        continue;
                    }
                    let kolor = wybrane[n % wybrane.len()].clone();
                    n += 1;
                    let tlo = tla.get(&id).copied();
                    if let Some(w) = slowa_mut.get_mut(j) {
                        w.set("kolor", Dane::Str(kolor.clone()));
                        if let Some(tlo) = tlo
                            && !w.ma_klucz("styl")
                            && !uklad_za
                        {
                            let (r, g, bl) = hex_rgb(&kolor)?;
                            if kontrast(luminancja(r, g, bl), tlo) < KONTRAST_PLYTA {
                                w.set("plyta", Dane::Bool(true));
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(plan)
}

fn zmien_palete(plan: &Dane, nowa: &[String]) -> Dane {
    let mut plan = plan.clone();
    let stara: Vec<String> = lista_ref(plan.get("paleta"))
        .iter()
        .map(|x| x.tekst().to_uppercase())
        .collect();
    let mut mapa: HashMap<String, String> = HashMap::new();
    for (s, n) in stara.iter().zip(nowa.iter()) {
        let nn = n.to_uppercase();
        if s.as_str() != nn.as_str() {
            mapa.insert(s.clone(), nn);
        }
    }
    if let Some(Dane::List(bloki)) = plan.get_mut("bloki") {
        for b in bloki.iter_mut() {
            if let Some(Dane::List(slowa)) = b.get_mut("slowa") {
                for w in slowa.iter_mut() {
                    let klucz = w
                        .get("kolor")
                        .map(|v| v.tekst().to_uppercase())
                        .unwrap_or_default();
                    if let Some(nk) = mapa.get(&klucz) {
                        w.set("kolor", Dane::Str(nk.clone()));
                    }
                }
            }
        }
    }
    plan.set(
        "paleta",
        Dane::List(nowa.iter().map(|x| Dane::Str(x.to_uppercase())).collect()),
    );
    plan
}

fn probki_kadru(
    proj: &Dane,
    plan: &Dane,
    ile: i64,
) -> Result<(Vec<Vec<u8>>, IndexMap<String, f64>), BladSkryptu> {
    let cv = proj
        .get("canvas")
        .ok_or_else(|| brak_klucza("canvas"))?;
    let big_w = f_or(cv.get("w"), 0.0);
    let big_h = f_or(cv.get("h"), 0.0);
    let k = PALETA_BOK / big_w.max(big_h);
    let w = edytor::zaokraglij_do_int(big_w * k).max(8) as usize;
    let h = edytor::zaokraglij_do_int(big_h * k).max(8) as usize;
    let fps = f_or(cv.get("fps"), 0.0);
    let mut srodki: IndexMap<String, f64> = IndexMap::new();
    for b in lista_ref(plan.get("bloki")) {
        let id = b.get("id").map(Dane::tekst).unwrap_or_default();
        let mid = (f_or(b.get("start"), 0.0) + f_or(b.get("end"), 0.0)) / 2.0;
        srodki.insert(id, mid);
    }
    let mut chwile: Vec<f64> = srodki.values().copied().collect();
    chwile.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    chwile.dedup_by(|a, b| *a == *b);
    if chwile.len() as i64 > ile {
        if ile > 1 {
            let mut wybrane = Vec::new();
            for i in 0..ile {
                let idx = edytor::zaokraglij_do_int(
                    i as f64 * (chwile.len() as f64 - 1.0) / (ile as f64 - 1.0),
                );
                if idx < 0 || idx as usize >= chwile.len() {
                    return Err(traceback("IndexError", "list index out of range"));
                }
                wybrane.push(chwile[idx as usize]);
            }
            chwile = wybrane;
        } else {
            chwile = chwile.iter().take(1).copied().collect();
        }
    }
    let numery: Vec<i64> = chwile
        .iter()
        .map(|t| (t * fps) as i64)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut klatki: BTreeMap<i64, Vec<u8>> = BTreeMap::new();
    match native_maska::klatki_osi(proj, &numery, fps, w as i64, h as i64, |nr, rgb| {
        klatki.insert(nr, rgb.to_vec());
        Ok(())
    }) {
        Ok(()) => {}
        Err(e) => {
            if let BladSkryptu::Traceback { typ, tekst } = &e
                && (typ.as_str() == "subprocess.CalledProcessError"
                    || matches!(
                        typ.as_str(),
                        "OSError"
                            | "FileNotFoundError"
                            | "PermissionError"
                            | "FileExistsError"
                            | "BlockingIOError"
                            | "IsADirectoryError"
                            | "NotADirectoryError"
                    ))
            {
                eprintln!("uwaga: nie czytam klatek do palety ({tekst}); kolory z motywu");
                return Ok((Vec::new(), IndexMap::new()));
            }
            return Err(e);
        }
    }
    if klatki.is_empty() {
        return Ok((Vec::new(), IndexMap::new()));
    }
    let mut tla: IndexMap<String, f64> = IndexMap::new();
    for b in lista_ref(plan.get("bloki")) {
        let id = b.get("id").map(Dane::tekst).unwrap_or_default();
        let mid = srodki.get(&id).copied().unwrap_or(0.0);
        let mut best_nr: Option<i64> = None;
        let mut best_d = f64::INFINITY;
        for (&nr, _) in klatki.iter() {
            let d = (nr as f64 / fps - mid).abs();
            if d < best_d {
                best_d = d;
                best_nr = Some(nr);
            }
        }
        if let Some(nr) = best_nr
            && let Some(rgb) = klatki.get(&nr)
        {
            let jas = jasnosc_pod(rgb, w, h, b, big_w, big_h);
            tla.insert(id, edytor::zaokraglij(jas, 4));
        }
    }
    Ok((klatki.values().cloned().collect(), tla))
}

fn glebia_bloku(blok: &[Slowo], uklad: &str) -> f64 {
    if uklad == "za" {
        return edytor::KAMERA_Z[1].1;
    }
    let en = energia(blok);
    if en >= 1.6 {
        0.65
    } else if en >= 0.9 {
        0.75
    } else {
        0.85
    }
}

fn zbuduj_plan(
    slowa_in: Vec<Slowo>,
    ciecia: &[f64],
    big_w: f64,
    big_h: f64,
    total: f64,
    motyw: &str,
    tempo_nazwa: &str,
    ziarno: i64,
    akcent: Option<&str>,
    kamera: &str,
) -> Dane {
    let mut slowa: Vec<Slowo> = slowa_in
        .into_iter()
        .filter(|w| !w.tekst.trim().is_empty())
        .collect();
    ustaw_wagi(&mut slowa);
    let mut grupy = frazy(&slowa, ciecia, tempo_nazwa);
    for blok in &mut grupy {
        popraw_wagi_bloku(blok);
    }
    rytm_uderzen(&mut grupy, UDERZENIA);
    let mut bloki: Vec<Dane> = Vec::new();
    let mut uklady: Vec<String> = Vec::new();
    for (i, blok) in grupy.iter().enumerate() {
        let uklad = wybierz_uklad(blok, i, &uklady, ziarno, false);
        uklady.push(uklad.clone());
        let start = blok[0].a;
        let nast = grupy.get(i + 1).map(|g| g[0].a).unwrap_or(total);
        let last_b = blok[blok.len() - 1].b;
        let last_a = blok[blok.len() - 1].a;
        let ciecie_po = ciecia
            .iter()
            .copied()
            .find(|t| last_b - 0.05 <= *t && *t <= nast + 0.05);
        let mut koniec = f64::min(nast - 0.02, f64::min(last_b + TRZYMAJ, total));
        if let Some(t) = ciecie_po {
            koniec = koniec.min(t);
        }
        koniec = total.min(koniec.max(f64::min(last_a + 0.3, nast - 0.02)));
        let (mx, my, mw) = miejsce(i, big_w, big_h, &uklad);
        let strona = if i % 2 == 0 { 1.0 } else { -1.0 };
        let mut rot = 0.0;
        if uklad == "skos" {
            rot = -strona
                * (4.0 + rng(&[ziarno.to_string(), i.to_string(), "rot".to_owned()]) * skos_motywu(motyw, 5.0));
        } else if (uklad == "kolumna" || uklad == "schodki") && skos_motywu(motyw, 0.0) >= 7.0 {
            rot = edytor::zaokraglij(
                (rng(&[ziarno.to_string(), i.to_string(), "rot".to_owned()]) - 0.5) * 4.0,
                1,
            );
        }
        let tilt = if uklad == "3d" {
            strona * (18.0 + rng(&[ziarno.to_string(), i.to_string(), "tilt".to_owned()]) * 10.0)
        } else {
            0.0
        };
        let li = linie(blok);
        let mut nb = IndexMap::new();
        nb.insert("id".to_owned(), Dane::Str(format!("b{:02}", i + 1)));
        nb.insert("start".to_owned(), Dane::Float(edytor::zaokraglij(start, 3)));
        nb.insert(
            "end".to_owned(),
            Dane::Float(edytor::zaokraglij(f64::min(total, koniec), 3)),
        );
        nb.insert("uklad".to_owned(), Dane::Str(uklad.clone()));
        nb.insert("x".to_owned(), Dane::Float(edytor::zaokraglij(mx, 3)));
        nb.insert("y".to_owned(), Dane::Float(edytor::zaokraglij(my, 3)));
        nb.insert("w".to_owned(), Dane::Float(edytor::zaokraglij(mw, 3)));
        nb.insert("rot".to_owned(), Dane::Float(edytor::zaokraglij(rot, 1)));
        nb.insert("tilt".to_owned(), Dane::Float(edytor::zaokraglij(tilt, 1)));
        nb.insert(
            "warstwa".to_owned(),
            Dane::Str((if uklad == "za" { "tyl" } else { "przod" }).to_owned()),
        );
        nb.insert("z".to_owned(), Dane::Float(glebia_bloku(blok, &uklad)));
        nb.insert(
            "wyjscie".to_owned(),
            Dane::Str(
                wyjscie(
                    motyw,
                    ciecie_po.is_some(),
                    koniec - last_a,
                    nast - koniec,
                )
                .to_owned(),
            ),
        );
        let mut slowa_d: Vec<Dane> = Vec::new();
        for (j, w) in blok.iter().enumerate() {
            let mut tekst = w
                .tekst
                .trim_matches(|c| matches!(c, ' ' | ',' | ';' | ':'))
                .to_owned();
            if (tekst.ends_with('.') || tekst.ends_with('…')) && !tekst.ends_with("..") {
                tekst = tekst.trim_end_matches(|c| c == '.' || c == '…').to_owned();
            }
            let mut x = IndexMap::new();
            x.insert(
                "t".to_owned(),
                Dane::Float(edytor::zaokraglij(w.a - start, 3)),
            );
            x.insert(
                "k".to_owned(),
                Dane::Float(edytor::zaokraglij(w.b - start, 3)),
            );
            x.insert("tekst".to_owned(), Dane::Str(tekst));
            x.insert("waga".to_owned(), Dane::Int(w.waga));
            x.insert("linia".to_owned(), Dane::Int(li[j]));
            if uklad == "rozrzut" {
                let g: i64 = if w.waga < 3 { [-1, 0, 1][j % 3] } else { 1 };
                x.insert("glebia".to_owned(), Dane::Int(g));
            } else if blok.len() >= 4
                && w.waga == 1
                && rng(&[
                    ziarno.to_string(),
                    i.to_string(),
                    j.to_string(),
                    "glebia".to_owned(),
                ]) < 0.25
            {
                x.insert("glebia".to_owned(), Dane::Int(-1));
            }
            slowa_d.push(Dane::Dict(x));
        }
        nb.insert("slowa".to_owned(), Dane::List(slowa_d));
        bloki.push(Dane::Dict(nb));
    }
    let motyw_ok = if edytor::TYPO_MOTYWY.contains(&motyw) {
        motyw
    } else {
        "czysty"
    };
    let mut plan = IndexMap::new();
    plan.insert("motyw".to_owned(), Dane::Str(motyw_ok.to_owned()));
    plan.insert("odstep".to_owned(), Dane::Str("tusz".to_owned()));
    plan.insert("bloki".to_owned(), Dane::List(bloki));
    if let Some(a) = akcent.filter(|s| !s.is_empty()) {
        plan.insert("akcent".to_owned(), Dane::Str(a.to_owned()));
    }
    let styl = if kamera == "auto" {
        kamera_motywu(motyw_ok)
    } else {
        kamera
    };
    if edytor::TYPO_KAMERY.contains(&styl) && styl != "brak" {
        let mut k = IndexMap::new();
        k.insert("styl".to_owned(), Dane::Str(styl.to_owned()));
        k.insert("przyslona".to_owned(), Dane::Float(KAMERA_PRZYSLONA));
        k.insert("ostrosc".to_owned(), Dane::Str("napis".to_owned()));
        plan.insert("kamera".to_owned(), Dane::Dict(k));
    }
    edytor::normalize_typo(Some(&Dane::Dict(plan)), total)
}

// ---------------------------------------------------------------- wywołania maski i opisy

fn ostatnie_znaki(s: &str, limit: usize) -> String {
    let znaki: Vec<char> = s.chars().collect();
    if znaki.len() <= limit {
        s.to_owned()
    } else {
        znaki[znaki.len() - limit..].iter().collect()
    }
}

fn tekst_bledu(e: &BladSkryptu) -> String {
    match e {
        BladSkryptu::SystemExit(t) => t.clone(),
        BladSkryptu::SystemExitKod(_) => String::new(),
        BladSkryptu::Traceback { typ, tekst } => {
            format!("Traceback (most recent call last):\n  {typ}: {tekst}")
        }
    }
}

fn maska_blad(e: BladSkryptu) -> Option<String> {
    let msg = tekst_bledu(&e);
    let przyciete = ostatnie_znaki(msg.trim(), 240);
    eprintln!("uwaga: maska osoby niedostępna ({przyciete}); typografia bez niej");
    None
}

fn maska_opis(film: &Path, chwile: &str) -> Option<String> {
    match native_maska::opis_tekst(film, chwile) {
        Ok(s) => Some(s),
        Err(e) => maska_blad(e),
    }
}

fn maska_klatki(film: &Path, od: f64, do_: f64) -> Option<String> {
    match native_maska::klatki_tekst(film, od, do_) {
        Ok(s) => Some(s),
        Err(e) => maska_blad(e),
    }
}

fn sylwetki(film: &Path, plan: &Dane) -> usize {
    let mut n = 0usize;
    for b in lista_ref(plan.get("bloki")) {
        if edytor::typo_warstwy(b).contains(&"tyl") {
            let start = edytor::zaokraglij(f_or(b.get("start"), 0.0), 3);
            let end = edytor::zaokraglij(f_or(b.get("end"), 0.0), 3);
            if maska_klatki(film, start, end).is_some() {
                n += 1;
            }
        }
    }
    n
}

fn plus_zero(x: f64) -> String {
    let n = edytor::zaokraglij_do_int(x);
    if n == 0 {
        if x.is_sign_negative() {
            "-0".to_owned()
        } else {
            "+0".to_owned()
        }
    } else if n > 0 {
        format!("+{n}")
    } else {
        format!("{n}")
    }
}

fn opis_slowa(w: &Dane) -> String {
    let mut extra = String::new();
    for k in ["kolor", "kroj", "styl", "glebia", "z"] {
        if let Some(v) = w.get(k) {
            extra.push_str(&format!(" {k}={}", v.tekst()));
        }
    }
    if w.get("plyta").is_some_and(Dane::prawda) {
        extra.push_str(" płytka");
    }
    let wewn = extra.trim();
    if wewn.is_empty() {
        format!("[{}]{}", word_waga(w), word_tekst(w))
    } else {
        format!("[{}]{}{{{}}}", word_waga(w), word_tekst(w), wewn)
    }
}

fn opis_kamery(plan: &Dane) -> String {
    let Some(k) = plan.get("kamera").filter(|x| x.prawda()) else {
        return " · bez kamery".to_owned();
    };
    format!(
        " · kamera {}, przysłona {}, ostrość {}",
        k.get("styl").map(Dane::tekst).unwrap_or_default(),
        edytor::py_g(f_or(k.get("przyslona"), 0.0)),
        k.get("ostrosc").map(Dane::tekst).unwrap_or_default()
    )
}

fn opis_efektu(b: &Dane) -> String {
    let Some(e) = b.get("efekt").filter(|x| x.prawda()) else {
        return String::new();
    };
    let sl = if e.get("sledz").is_some_and(Dane::prawda) {
        format!(", śledzi głowę ({} pkt)", lista_ref(e.get("sledz")).len())
    } else {
        String::new()
    };
    if e.get("rodzaj").and_then(Dane::as_str) == Some("pierscien") {
        format!(
            " PIERŚCIEŃ {}°/s {}, nachylenie {}°{}{}",
            edytor::py_g(f_or(e.get("predkosc"), 0.0)),
            e.get("kierunek").map(Dane::tekst).unwrap_or_default(),
            edytor::py_g(f_or(e.get("nachylenie"), 0.0)),
            if matches!(e.get("powtorz"), Some(Dane::Bool(false))) {
                ", raz"
            } else {
                ""
            },
            sl
        )
    } else {
        format!(
            " PRZEJŚCIE {} w {}{}",
            e.get("kolejnosc").map(Dane::tekst).unwrap_or_default(),
            e.get("kierunek").map(Dane::tekst).unwrap_or_default(),
            sl
        )
    }
}

fn opis_ruchu(b: &Dane, r: Option<&Dane>) -> String {
    let Some(r) = r.filter(|x| x.prawda()) else {
        return String::new();
    };
    if r.get("ruch").and_then(Dane::as_str) == Some("brak") {
        return " kamera: brak".to_owned();
    }
    let kier = if r.get("kierunek").is_some_and(Dane::prawda) {
        format!(" {}", r.get("kierunek").map(Dane::tekst).unwrap_or_default())
    } else {
        String::new()
    };
    let od = if r.get("slowo").is_some_and(|v| !matches!(v, Dane::Null)) {
        format!(" od słowa {}", r.get("slowo").map(Dane::tekst).unwrap_or_default())
    } else {
        String::new()
    };
    format!(
        " kamera: {}{} {} {}{}{}",
        r.get("ruch").map(Dane::tekst).unwrap_or_default(),
        kier,
        edytor::py_g(f_or(r.get("sila"), 0.0)),
        r.get("krzywa").map(Dane::tekst).unwrap_or_default(),
        od,
        if b.ma_klucz("kamera") { "" } else { " (styl)" }
    )
}

// ---------------------------------------------------------------- poprawki

fn ruch_podzial(r: Option<&Dane>, j: i64) -> (Option<Dane>, Option<Dane>) {
    let Some(r) = r.filter(|x| x.jako_dict().is_some()) else {
        return (None, None);
    };
    if let Some(Dane::Int(s)) = r.get("slowo")
        && *s >= j
    {
        let mut drugi = r.clone();
        drugi.set("slowo", Dane::Int(*s - j));
        (None, Some(drugi))
    } else {
        (Some(r.clone()), None)
    }
}

fn ruch_polacz(a: Option<&Dane>, b: Option<&Dane>, n: i64) -> Option<Dane> {
    if let Some(a) = a.filter(|x| x.jako_dict().is_some()) {
        return Some(a.clone());
    }
    let b = b?;
    if b.jako_dict().is_none() || b.get("ruch").is_some_and(|x| x.rowny_str("brak")) {
        return None;
    }
    let slowo = match b.get("slowo") {
        Some(Dane::Int(v)) => n + *v,
        _ => n,
    };
    let mut out = b.clone();
    out.set("slowo", Dane::Int(slowo));
    Some(out)
}

fn int_z_klucza(s: &str) -> Option<i64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let (znak, reszta) = if let Some(r) = t.strip_prefix('-') {
        (-1i64, r)
    } else if let Some(r) = t.strip_prefix('+') {
        (1i64, r)
    } else {
        (1i64, t)
    };
    let mut wynik: i128 = 0;
    let mut cyfra = false;
    let mut poprz_cyfra = false;
    for c in reszta.chars() {
        if c == '_' {
            if !poprz_cyfra {
                return None;
            }
            poprz_cyfra = false;
            continue;
        }
        let d = c.to_digit(10)?;
        wynik = wynik * 10 + d as i128;
        cyfra = true;
        poprz_cyfra = true;
        if wynik > i64::MAX as i128 {
            return Some(if znak < 0 { i64::MIN } else { i64::MAX });
        }
    }
    if !cyfra || !poprz_cyfra {
        return None;
    }
    Some(znak * wynik as i64)
}

fn podziel_j(v: &Dane) -> Result<i64, BladSkryptu> {
    let s = v.tekst();
    let stripped = s.trim_start_matches('-');
    if !stripped.is_empty() && stripped.chars().all(|c| c.is_ascii_digit()) {
        match v {
            Dane::Int(i) => Ok(*i),
            Dane::Str(st) => st.trim().parse::<i64>().map_err(|_| {
                traceback(
                    "ValueError",
                    format!("invalid literal for int() with base 10: {}", system::repr_napisu(st)),
                )
            }),
            _ => Ok(-1),
        }
    } else {
        Ok(-1)
    }
}

fn znajdz_idx(bloki: &[Dane], id: &str) -> Option<usize> {
    bloki
        .iter()
        .rposition(|b| b.get("id").and_then(Dane::as_str) == Some(id))
}

fn zastosuj(plan: &Dane, zmiany: &Dane, total: f64) -> Result<(Dane, Vec<String>), BladSkryptu> {
    let zmiany_map = zmiany
        .jako_dict()
        .ok_or_else(|| traceback("AttributeError", format!("'{}' object has no attribute 'get'", typ_dane(zmiany))))?;
    let mut plan = plan.clone();
    let mut uwagi: Vec<String> = Vec::new();
    for k in ["motyw", "akcent"] {
        if k == "motyw" && let Some(v) = zmiany_map.get(k) {
            plan.set("motyw", v.clone());
        }
        if k == "akcent" && let Some(v) = zmiany_map.get(k) {
            plan.set("akcent", v.clone());
        }
    }
    if let Some(kv) = zmiany_map.get("kamera") {
        if matches!(kv, Dane::Null) {
            plan.usun("kamera");
        } else if let Some(km) = kv.jako_dict() {
            let mut merged = plan
                .get("kamera")
                .and_then(Dane::jako_dict)
                .cloned()
                .unwrap_or_default();
            for k in POLA_KAMERY {
                if let Some(v) = km.get(k) {
                    merged.insert(k.to_owned(), v.clone());
                }
            }
            plan.set("kamera", Dane::Dict(merged));
        } else {
            uwagi.push("kamera: podaj obiekt {styl, przyslona, ostrosc} albo null".to_owned());
        }
    }
    if let Some(Dane::List(pal)) = zmiany_map.get("paleta") {
        let nowa: Vec<String> = pal.iter().map(|x| x.tekst()).collect();
        plan = zmien_palete(&plan, &nowa);
    }
    let mut bloki = plan.get("bloki").and_then(Dane::as_lista).cloned().unwrap_or_default();
    let zmiany_bloki = match zmiany_map.get("bloki") {
        Some(Dane::List(l)) => l.clone(),
        Some(v) if v.prawda() => {
            return Err(traceback(
                "TypeError",
                format!("'{}' object is not iterable", typ_dane(v)),
            ));
        }
        _ => Vec::new(),
    };
    for z in &zmiany_bloki {
        let Some(zd) = z.jako_dict() else {
            return Err(traceback(
                "AttributeError",
                format!("'{}' object has no attribute 'get'", typ_dane(z)),
            ));
        };
        if zd.contains_key("polacz") {
            let ids_raw: Vec<Dane> = match zd.get("polacz") {
                Some(Dane::List(l)) => l.clone(),
                Some(v) if v.prawda() => match v {
                    Dane::Str(s) => s.chars().map(|c| Dane::Str(c.to_string())).collect(),
                    Dane::Dict(m) => m.keys().map(|k| Dane::Str(k.clone())).collect(),
                    _ => {
                        return Err(traceback(
                            "TypeError",
                            format!("'{}' object is not iterable", typ_dane(v)),
                        ));
                    }
                },
                _ => Vec::new(),
            };
            let ids: Vec<String> = ids_raw.iter().map(|x| x.tekst()).collect();
            let istnieja = ids.len() == 2 && ids.iter().all(|x| znajdz_idx(&bloki, x).is_some());
            if !istnieja {
                let repr = Dane::List(ids.iter().map(|s| Dane::Str(s.clone())).collect()).repr();
                uwagi.push(format!("polacz: podaj dwa istniejące bloki, jest {repr}"));
                continue;
            }
            let mut para: Vec<(usize, Dane)> = Vec::new();
            for id in &ids {
                if let Some(idx) = znajdz_idx(&bloki, id) {
                    para.push((idx, bloki[idx].clone()));
                }
            }
            if para.len() != 2 {
                continue;
            }
            para.sort_by(|a, b| {
                f_or(a.1.get("start"), 0.0)
                    .partial_cmp(&f_or(b.1.get("start"), 0.0))
                    .unwrap_or(Ordering::Equal)
            });
            let (ia, mut a) = para[0].clone();
            let (ib, b) = para[1].clone();
            let d = f_or(b.get("start"), 0.0) - f_or(a.get("start"), 0.0);
            let li = lista_ref(a.get("slowa"))
                .iter()
                .map(|w| w.get("linia").map(|v| edytor::int_or(Some(v), 0)).unwrap_or(0))
                .max()
                .unwrap_or(-1)
                + 1;
            let n_a = lista_ref(a.get("slowa")).len() as i64;
            if let Some(ruch) = ruch_polacz(a.get("kamera"), b.get("kamera"), n_a)
                && ruch.prawda()
            {
                a.set("kamera", ruch);
            }
            if let Some(efekt) = efekt_polacz(a.get("efekt"), b.get("efekt"), d)
                && efekt.prawda()
            {
                a.set("efekt", efekt);
            }
            let mut slowa_a = a.get("slowa").and_then(Dane::as_lista).cloned().unwrap_or_default();
            for w in lista_ref(b.get("slowa")) {
                let mut nw = w.clone();
                nw.set(
                    "t",
                    Dane::Float(edytor::zaokraglij(word_t(w) + d, 3)),
                );
                nw.set(
                    "k",
                    Dane::Float(edytor::zaokraglij(f_or(w.get("k"), 0.0) + d, 3)),
                );
                let linia = w.get("linia").map(|v| edytor::int_or(Some(v), 0)).unwrap_or(0) + li;
                nw.set("linia", Dane::Int(linia));
                slowa_a.push(nw);
            }
            a.set("slowa", Dane::List(slowa_a));
            let ae = f_or(a.get("end"), 0.0);
            let be = f_or(b.get("end"), 0.0);
            if be > ae {
                a.set("end", b.get("end").cloned().unwrap_or(Dane::Float(be)));
            }
            if ia < bloki.len() {
                bloki[ia] = a;
            }
            if ib < bloki.len() && ib != ia {
                bloki.remove(ib);
            }
            continue;
        }
        let id_z = py_str(zd.get("blok"));
        let Some(idx) = znajdz_idx(&bloki, &id_z) else {
            uwagi.push(format!(
                "nie ma bloku {} (sprawdź `pokaz`)",
                py_repr(zd.get("blok"))
            ));
            continue;
        };
        if zd.get("usun").is_some_and(Dane::prawda) {
            bloki.remove(idx);
            continue;
        }
        if zd.get("podziel").is_some_and(|v| !matches!(v, Dane::Null)) {
            let j = podziel_j(zd.get("podziel").unwrap_or(&Dane::Null))?;
            let b_orig = bloki[idx].clone();
            let n_slow = lista_ref(b_orig.get("slowa")).len() as i64;
            if !(0 < j && j < n_slow) {
                let id_b = b_orig.get("id").map(Dane::tekst).unwrap_or_default();
                uwagi.push(format!(
                    "{id_b}: podziel przed słowem 1–{}, jest {}",
                    n_slow - 1,
                    py_repr(zd.get("podziel"))
                ));
                continue;
            }
            let ju = j as usize;
            let words = lista_ref(b_orig.get("slowa"));
            let d = word_t(&words[ju]);
            let istniejace: HashSet<String> = bloki
                .iter()
                .filter_map(|b| b.get("id").map(Dane::tekst))
                .collect();
            let mut nid: Option<String> = None;
            for c in "bcdefghijklmnopqrstuvwxyz".chars() {
                let kand = format!("{}{c}", b_orig.get("id").map(Dane::tekst).unwrap_or_default());
                if !istniejace.contains(&kand) {
                    nid = Some(kand);
                    break;
                }
            }
            let Some(nid) = nid else {
                return Err(traceback("StopIteration", ""));
            };
            let li = words[ju]
                .get("linia")
                .map(|v| edytor::int_or(Some(v), 0))
                .unwrap_or(0);
            let mut nowy = IndexMap::new();
            if let Some(m) = b_orig.jako_dict() {
                for (k, v) in m {
                    if k != "slowa" {
                        nowy.insert(k.clone(), v.clone());
                    }
                }
            }
            nowy.insert("id".to_owned(), Dane::Str(nid));
            let nowy_start = edytor::zaokraglij(f_or(b_orig.get("start"), 0.0) + d, 3);
            nowy.insert("start".to_owned(), Dane::Float(nowy_start));
            let mut slowa_nowe = Vec::new();
            for w in &words[ju..] {
                let mut nw = w.clone();
                nw.set(
                    "t",
                    Dane::Float(edytor::zaokraglij(word_t(w) - d, 3)),
                );
                nw.set(
                    "k",
                    Dane::Float(edytor::zaokraglij(f_or(w.get("k"), 0.0) - d, 3)),
                );
                let linia = w.get("linia").map(|v| edytor::int_or(Some(v), 0)).unwrap_or(0);
                nw.set("linia", Dane::Int((linia - li).max(0)));
                slowa_nowe.push(nw);
            }
            nowy.insert("slowa".to_owned(), Dane::List(slowa_nowe));
            let nowy = Dane::Dict(nowy);
            let slowa_przed: Vec<Dane> = words[..ju].to_vec();
            let b_mut = &mut bloki[idx];
            b_mut.set("slowa", Dane::List(slowa_przed));
            b_mut.set(
                "end",
                Dane::Float(edytor::zaokraglij(nowy_start - 0.02, 3)),
            );
            let (r1, r2) = ruch_podzial(b_mut.get("kamera"), j);
            let (e1, e2) = efekt_podzial(b_mut.get("efekt"), d);
            if let Some(r) = r1.filter(Dane::prawda) {
                b_mut.set("kamera", r);
            } else {
                b_mut.usun("kamera");
            }
            let mut nowy = nowy;
            if let Some(r) = r2.filter(Dane::prawda) {
                nowy.set("kamera", r);
            } else {
                nowy.usun("kamera");
            }
            if let Some(e) = e1.filter(Dane::prawda) {
                b_mut.set("efekt", e);
            }
            if let Some(e) = e2.filter(Dane::prawda) {
                nowy.set("efekt", e);
            }
            bloki.push(nowy);
            continue;
        }
        {
            let b = &mut bloki[idx];
            for k in POLA_BLOKU {
                let Some(zv) = zd.get(k) else {
                    continue;
                };
                if matches!(zv, Dane::Null) && matches!(k, "z" | "kamera" | "efekt") {
                    b.usun(k);
                } else if k == "efekt"
                    && zv.jako_dict().is_some()
                    && b.get("efekt").and_then(Dane::jako_dict).is_some()
                {
                    let old = b
                        .get("efekt")
                        .and_then(Dane::jako_dict)
                        .cloned()
                        .unwrap_or_default();
                    let new = zv.jako_dict().cloned().unwrap_or_default();
                    let old_rodzaj = old.get("rodzaj").cloned().unwrap_or(Dane::Null);
                    let new_rodzaj = new.get("rodzaj").cloned().unwrap_or_else(|| old_rodzaj.clone());
                    if new_rodzaj.rownosc(&old_rodzaj) {
                        let mut merged = old;
                        for (kk, vv) in new {
                            merged.insert(kk, vv);
                        }
                        b.set("efekt", Dane::Dict(merged));
                    } else {
                        b.set("efekt", zv.clone());
                    }
                } else {
                    b.set(k, zv.clone());
                }
            }
            if zd.contains_key("warstwa") && !zd.contains_key("z") && b.ma_klucz("z") {
                let warstwa_tyl = b.get("warstwa").is_some_and(|x| x.rowny_str("tyl"));
                let zval = b.get("z").cloned().unwrap_or(Dane::Null);
                let z = edytor::float_z_dane(&zval).map_err(BladSkryptu::from)?;
                if warstwa_tyl != (z > 1.0) {
                    b.usun("z");
                }
            }
            let zm_slowa = match zd.get("slowa") {
                None | Some(Dane::Null) => None,
                Some(v) if !v.prawda() => None,
                Some(Dane::Dict(m)) => Some(m.clone()),
                Some(inne) => {
                    return Err(traceback(
                        "AttributeError",
                        format!("'{}' object has no attribute 'items'", typ_dane(inne)),
                    ));
                }
            };
            if let Some(m) = zm_slowa {
                let id_b = b.get("id").map(Dane::tekst).unwrap_or_default();
                for (jkey, zw) in m {
                    let len = b.get("slowa").and_then(Dane::as_lista).map_or(0, |l| l.len()) as i64;
                    let Some(mut idx_w) = int_z_klucza(&jkey) else {
                        uwagi.push(format!("{id_b}: nie ma słowa {jkey}"));
                        continue;
                    };
                    if idx_w < 0 {
                        idx_w += len;
                    }
                    if idx_w < 0 || idx_w >= len {
                        uwagi.push(format!("{id_b}: nie ma słowa {jkey}"));
                        continue;
                    }
                    if let Some(Dane::List(slowa)) = b.get_mut("slowa")
                        && let Some(w) = slowa.get_mut(idx_w as usize)
                    {
                        if matches!(&zw, Dane::Null) {
                            w.set("tekst", Dane::Str(String::new()));
                            continue;
                        }
                        if let Some(zw_map) = zw.jako_dict() {
                            for k in POLA_SLOWA {
                                if let Some(v) = zw_map.get(k) {
                                    if matches!(v, Dane::Null) {
                                        w.usun(k);
                                    } else {
                                        w.set(k, v.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    plan.set("bloki", Dane::List(bloki));
    let nowy = edytor::normalize_typo(Some(&plan), total);
    let mut zmiany_blokow: HashMap<String, Dane> = HashMap::new();
    for x in &zmiany_bloki {
        if let Some(m) = x.jako_dict()
            && m.contains_key("blok")
        {
            zmiany_blokow.insert(py_str(m.get("blok")), x.clone());
        }
    }
    for b in lista_ref(nowy.get("bloki")) {
        let id_b = b.get("id").map(Dane::tekst).unwrap_or_default();
        let slowa = lista_ref(b.get("slowa"));
        if slowa.iter().filter(|w| word_waga(w) == 3).count() > 1 {
            uwagi.push(format!(
                "{id_b}: więcej niż jedno uderzenie (waga 3) w bloku; oko nie wie, gdzie patrzeć"
            ));
        }
        let zb = zmiany_blokow.get(&id_b);
        if let Some(v) = zb.and_then(|z| z.get("kamera")).filter(|v| !matches!(v, Dane::Null))
            && !b.ma_klucz("kamera")
        {
            uwagi.push(format!(
                "{id_b}: ruch kamery {} odrzucony (ruch: {})",
                py_repr(Some(v)),
                edytor::TYPO_RUCHY.join(", ")
            ));
        }
        if let Some(v) = zb.and_then(|z| z.get("efekt")).filter(|v| !matches!(v, Dane::Null))
            && !b.ma_klucz("efekt")
        {
            uwagi.push(format!(
                "{id_b}: efekt {} odrzucony (rodzaj: {})",
                py_repr(Some(v)),
                edytor::TYPO_EFEKTY.join(", ")
            ));
        }
        let zb_ef = zb.and_then(|z| z.get("efekt"));
        let zb_ef_ok = zb_ef.is_some_and(Dane::prawda)
            && b.ma_klucz("efekt")
            && !zb
                .and_then(|z| z.jako_dict())
                .is_some_and(|m| ["x", "y", "w"].iter().any(|k| m.contains_key(*k)))
            && !b
                .get("efekt")
                .and_then(|e| e.get("sledz"))
                .is_some_and(Dane::prawda)
            && zb_ef
                .and_then(|e| e.jako_dict())
                .and_then(|m| m.get("rodzaj"))
                .is_some_and(Dane::prawda);
        if zb_ef_ok {
            let rodzaj = b
                .get("efekt")
                .and_then(|e| e.get("rodzaj"))
                .map(Dane::tekst)
                .unwrap_or_default();
            uwagi.push(format!(
                "{id_b}: efekt ustawiony bez miejsca z maski: środek na osobie da typografia.py efekt --blok {id_b} --rodzaj {rodzaj}"
            ));
        }
        if let Some(zv) = b.get("z") {
            let z = f_or(Some(zv), 0.0);
            let warstwa_tyl = b.get("warstwa").is_some_and(|x| x.rowny_str("tyl"));
            if warstwa_tyl != (z > 1.0) {
                uwagi.push(format!(
                    "{id_b}: głębia z {} nie pasuje do warstwy ({}; osoba stoi na z = 1)",
                    edytor::py_g(z),
                    if warstwa_tyl { "za osobą" } else { "przed osobą" }
                ));
            }
        }
    }
    Ok((nowy, uwagi))
}

// ---------------------------------------------------------------- polecenia

fn cmd_plan(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let proj = projekt::load(film)?;
    let cv = proj
        .get("canvas")
        .ok_or_else(|| brak_klucza("canvas"))?
        .clone();
    let total = projekt::total(&proj);
    let stary = edytor::normalize_typo(proj.get("typo"), total);
    let stary_len = lista_ref(stary.get("bloki")).len();
    let nowy = arg_flaga(pola, "nowy");
    if stary_len > 0 && !nowy {
        return Err(BladSkryptu::SystemExit(format!(
            "projekt ma już plan typografii ({stary_len} bloków, może z poprawkami właściciela): popraw go (typografia.py pokaz {film} → popraw), od nowa tylko na wyraźną prośbę: --nowy"
        )));
    }
    let (slowa, ciecia) = slowa_osi(&proj, true)?;
    if slowa.is_empty() {
        return Err(BladSkryptu::SystemExit(
            "brak mowy w nagraniu: typografia potrzebuje słów (sprawdź dźwięk albo transkrypcję)".to_owned(),
        ));
    }
    let big_w = f_or(cv.get("w"), 0.0);
    let big_h = f_or(cv.get("h"), 0.0);
    let motyw = arg_tekst(pola, "motyw").unwrap_or_else(|| "czysty".to_owned());
    let tempo_arg = arg_tekst(pola, "tempo").unwrap_or_else(|| "normalne".to_owned());
    let kamera_arg = arg_tekst(pola, "kamera").unwrap_or_else(|| "auto".to_owned());
    let ziarno = arg_i64(pola, "ziarno").unwrap_or(0);
    let akcent = arg_tekst(pola, "akcent");
    let paleta_arg = arg_tekst(pola, "paleta");
    let bez_maski = arg_flaga(pola, "bez_maski");
    let efekty = arg_flaga(pola, "efekty");
    let zostaw_napisy = arg_flaga(pola, "zostaw_napisy");
    let mut plan = zbuduj_plan(
        slowa,
        &ciecia,
        big_w,
        big_h,
        total,
        &motyw,
        &tempo_arg,
        ziarno,
        akcent.as_deref(),
        &kamera_arg,
    );
    let mut proj = proj;
    let mut za = 0usize;
    if !bez_maski {
        let chwile_s: String = lista_ref(plan.get("bloki"))
            .iter()
            .map(|b| {
                format!(
                    "{:.3}",
                    (f_or(b.get("start"), 0.0) + f_or(b.get("end"), 0.0)) / 2.0
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        if let Some(raw) = maska_opis(film, &chwile_s) {
            let op_val = parsuj_json(&raw)?;
            let op_d = edytor::dane_z_json(&op_val);
            let opisy: Vec<Dane> = match op_d {
                Dane::List(l) => l,
                inne => {
                    return Err(traceback(
                        "TypeError",
                        format!("'{}' object is not iterable", typ_dane(&inne)),
                    ));
                }
            };
            plan = uloz_z_maska(&plan, &opisy, big_w, big_h, total, 1.0 / 6.0)?;
            if efekty {
                let wybor = kandydaci_efektow(&plan, &opisy);
                let (p2, uw) = efekty_z_maska(
                    film,
                    &plan,
                    &wybor,
                    big_w,
                    big_h,
                    total,
                    &OpcjeEfektu::default(),
                )?;
                plan = p2;
                for u in uw {
                    eprintln!("uwaga: {u}");
                }
            }
            proj.set("typo", plan.clone());
            projekt::save(film, &mut proj)?;
            za = sylwetki(film, &plan);
        }
    }
    let (klatki, tla) = probki_kadru(&proj, &plan, 24)?;
    let paleta_opt: Option<Vec<String>> = if let Some(p) = paleta_arg.as_deref().filter(|s| !s.is_empty()) {
        Some(p.split(',').map(|x| x.trim().to_uppercase()).collect())
    } else if !klatki.is_empty() {
        let an = analiza_kadru(&klatki);
        Some(dobierz_palete(
            &an,
            akcent.as_deref().filter(|s| !s.is_empty()),
        )?)
    } else {
        None
    };
    if let Some(pal) = paleta_opt {
        let p = pokoloruj(&plan, &pal, &tla)?;
        plan = edytor::normalize_typo(Some(&p), total);
    }
    proj.set("typo", plan.clone());
    if !zostaw_napisy {
        let texts: Vec<Dane> = lista_ref(proj.get("texts"))
            .iter()
            .filter(|x| !x.get("cap").is_some_and(Dane::prawda))
            .cloned()
            .collect();
        proj.set("texts", Dane::List(texts));
    }
    projekt::save(film, &mut proj)?;
    let bloki = lista_ref(plan.get("bloki"));
    let n_slow: usize = bloki
        .iter()
        .map(|b| lista_ref(b.get("slowa")).len())
        .sum();
    let motyw_plan = plan.get("motyw").map(Dane::tekst).unwrap_or_default();
    let mut linia = format!(
        "Typografia: {} bloków, {} słów, motyw {} · cięcia: {}",
        bloki.len(),
        n_slow,
        motyw_plan,
        ciecia.len()
    );
    if !bez_maski {
        linia.push_str(&format!(" · za osobą: {za}"));
    }
    if efekty && !bez_maski {
        let lista_ef: Vec<String> = bloki
            .iter()
            .filter_map(|b| {
                let e = b.get("efekt")?;
                Some(format!(
                    "{} {}",
                    b.get("id").map(Dane::tekst).unwrap_or_default(),
                    e.get("rodzaj").map(Dane::tekst).unwrap_or_default()
                ))
            })
            .collect();
        linia.push_str(&format!(
            " · efekty: {}",
            if lista_ef.is_empty() {
                "brak".to_owned()
            } else {
                lista_ef.join(", ")
            }
        ));
    }
    if let Some(pal) = plan.get("paleta").filter(|x| x.prawda()) {
        let s: Vec<String> = lista_ref(Some(pal)).iter().map(Dane::tekst).collect();
        linia.push_str(&format!(" · paleta z kadru: {}", s.join(" ")));
    } else {
        linia.push_str(" · kolory z motywu");
    }
    if plan.get("kamera").is_some_and(Dane::prawda) {
        let styl = plan
            .get("kamera")
            .and_then(|k| k.get("styl"))
            .map(Dane::tekst)
            .unwrap_or_default();
        let ruchy = edytor::kamera_ruchy(&plan).len();
        linia.push_str(&format!(" · kamera {styl}: {ruchy} ruchów"));
    }
    println!("{linia}");
    println!(
        "Dalej: typografia.py pokaz {film} → popraw według znaczenia → typografia.py sprawdz {film} → arkusz → projekt.py render {film}"
    );
    Ok(0)
}

fn cmd_pokaz(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let proj = projekt::load(film)?;
    let plan = edytor::normalize_typo(proj.get("typo"), projekt::total(&proj));
    if arg_flaga(pola, "json") {
        println!("{}", edytor::json_dumps(&plan, Some(1), false));
        return Ok(0);
    }
    let bloki = lista_ref(plan.get("bloki"));
    if bloki.is_empty() {
        println!("Brak planu typografii: typografia.py plan <film>");
        return Ok(0);
    }
    let cv = proj.get("canvas").cloned().unwrap_or_else(Dane::pusty);
    let film_name = edytor::nazwa_sciezki(film);
    let motyw = plan.get("motyw").map(Dane::tekst).unwrap_or_default();
    let mut naglowek = format!("Typografia: {film_name} · motyw {motyw}");
    if let Some(a) = plan.get("akcent").filter(|x| x.prawda()) {
        naglowek.push_str(&format!(" · akcent {}", a.tekst()));
    }
    if let Some(p) = plan.get("paleta").filter(|x| x.prawda()) {
        let s: Vec<String> = lista_ref(Some(p)).iter().map(Dane::tekst).collect();
        naglowek.push_str(&format!(" · paleta {}", s.join(" ")));
    }
    naglowek.push_str(&format!(
        " · {} bloków · kadr {}×{}{}",
        bloki.len(),
        cv.get("w").map(Dane::tekst).unwrap_or_else(|| "None".to_owned()),
        cv.get("h").map(Dane::tekst).unwrap_or_else(|| "None".to_owned()),
        opis_kamery(&plan)
    ));
    println!("{naglowek}");
    let mut ruchy: HashMap<String, Dane> = HashMap::new();
    for (b, r) in edytor::kamera_ruchy(&plan) {
        if let Some(id) = b.get("id") {
            ruchy.insert(id.tekst(), r);
        }
    }
    for b in bloki {
        let mut lin: BTreeMap<i64, Vec<String>> = BTreeMap::new();
        for (j, w) in lista_ref(b.get("slowa")).iter().enumerate() {
            let linia = w.get("linia").map(|v| edytor::int_or(Some(v), 0)).unwrap_or(0);
            lin.entry(linia)
                .or_default()
                .push(format!("{j}:{}", opis_slowa(w)));
        }
        let mut extra = String::new();
        let rot = f_or(b.get("rot"), 0.0);
        if rot != 0.0 {
            extra.push_str(&format!(" rot {}", plus_zero(rot)));
        }
        let tilt = f_or(b.get("tilt"), 0.0);
        if tilt != 0.0 {
            extra.push_str(&format!(" tilt {}", plus_zero(tilt)));
        }
        if b.get("warstwa").is_some_and(|x| x.rowny_str("tyl")) {
            extra.push_str(" ZA OSOBĄ");
        }
        extra.push_str(&opis_efektu(b));
        if let Some(wyj) = b.get("wyjscie").filter(|x| x.prawda()) {
            extra.push_str(&format!(" wyjście {}", wyj.tekst()));
        }
        if plan.get("kamera").is_some_and(Dane::prawda) || b.ma_klucz("z") {
            extra.push_str(&format!(" z {:.2}", edytor::kamera_z(b)));
        }
        let id_b = b.get("id").map(Dane::tekst).unwrap_or_default();
        let ruch = b
            .get("kamera")
            .filter(|x| x.prawda())
            .or_else(|| ruchy.get(&id_b));
        extra.push_str(&opis_ruchu(b, ruch));
        let lin_s: String = lin
            .values()
            .map(|v| v.join(" "))
            .collect::<Vec<_>>()
            .join(" / ");
        let start = f_or(b.get("start"), 0.0);
        let end = f_or(b.get("end"), 0.0);
        let uklad = b.get("uklad").map(Dane::tekst).unwrap_or_default();
        let x = f_or(b.get("x"), 0.0);
        let y = f_or(b.get("y"), 0.0);
        let w = f_or(b.get("w"), 0.0);
        println!(
            "{id_b} {start:6.2}–{end:6.2} {uklad:<8} x{x:.2} y{y:.2} w{w:.2}{extra}  |  {lin_s}"
        );
    }
    println!(
        "\nWaga: [0] małe słowo funkcyjne, [1] zwykłe, [2] ważne (większe), [3] uderzenie (największe, kolor z palety, jedno na blok, około co trzeci blok)."
    );
    if plan.get("kamera").is_some_and(Dane::prawda) {
        println!(
            "Kamera: z = głębia bloku (osoba 1, przed nią mniej); ruch „(styl)” dobrał styl kamery, własny ruch bloku: \"kamera\": {{\"ruch\": \"najazd\"|\"odjazd\"|\"przesuniecie\"|\"brak\", …}} w zmiany.json."
        );
    }
    if bloki.iter().any(|b| b.ma_klucz("efekt")) {
        println!(
            "Efekt: PIERŚCIEŃ krąży wokół głowy (x, y = środek koła, w = średnica), PRZEJŚCIE idzie przez osobę (x = szew w osi ciała); parametry: \"efekt\": {{…}} w zmiany.json, miejsce z maski: typografia.py efekt."
        );
    }
    println!("Poprawki według znaczenia (skill typografia-edit): zmiany.json → typografia.py popraw <film> zmiany.json");
    Ok(0)
}

fn cmd_popraw(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = projekt::load(film)?;
    let total = projekt::total(&proj);
    let zmiany_arg = arg_tekst(pola, "zmiany").ok_or_else(|| brak_klucza("zmiany"))?;
    let zmiany_p = sciezka(&zmiany_arg);
    let tekst = match przenosne::czytaj_tekst(&zmiany_p, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(e) => {
            return Err(BladSkryptu::SystemExit(format!(
                "nie mogę odczytać {zmiany_arg}: {e}"
            )));
        }
    };
    let zmiany_val = match parsuj_json(&tekst) {
        Ok(v) => v,
        Err(e) => {
            return Err(BladSkryptu::SystemExit(format!(
                "nie mogę odczytać {zmiany_arg}: {e}"
            )));
        }
    };
    let zmiany = edytor::dane_z_json(&zmiany_val);
    let (plan, mut uwagi) = zastosuj(
        &edytor::normalize_typo(proj.get("typo"), total),
        &zmiany,
        total,
    )?;
    proj.set("typo", plan.clone());
    projekt::save(film, &mut proj)?;
    let tyl = lista_ref(plan.get("bloki"))
        .iter()
        .filter(|b| edytor::typo_warstwy(b).contains(&"tyl"))
        .count();
    let za = if tyl > 0 { sylwetki(film, &plan) } else { 0 };
    if za < tyl {
        uwagi.push(format!(
            "{} z {} bloków za osobą bez sylwetki (maska niedostępna): osoba nie zasłoni napisu",
            tyl - za,
            tyl
        ));
    }
    for u in uwagi {
        println!("uwaga: {u}");
    }
    println!(
        "Typografia: {} bloków po poprawkach{}",
        lista_ref(plan.get("bloki")).len(),
        if tyl > 0 {
            format!(" · za osobą: {za}")
        } else {
            String::new()
        }
    );
    Ok(0)
}

fn cmd_sylwetki(film: &Path, _pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let proj = projekt::load(film)?;
    let plan = edytor::normalize_typo(proj.get("typo"), projekt::total(&proj));
    let tyl = lista_ref(plan.get("bloki"))
        .iter()
        .filter(|b| edytor::typo_warstwy(b).contains(&"tyl"))
        .count();
    if tyl == 0 {
        println!("Brak bloków za osobą (warstwa „tyl”, efekt, słowo z głębią za osobą): nie ma czego liczyć");
        return Ok(0);
    }
    let za = sylwetki(film, &plan);
    println!(
        "Sylwetki: {za} z {tyl} bloków za osobą{}",
        if za == tyl {
            String::new()
        } else {
            " (maska niedostępna: osoba nie zasłoni reszty)".to_owned()
        }
    );
    Ok(if za > 0 { 0 } else { 1 })
}

fn cmd_paleta(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = projekt::load(film)?;
    let total = projekt::total(&proj);
    let mut plan = edytor::normalize_typo(proj.get("typo"), total);
    if lista_ref(plan.get("bloki")).is_empty() {
        return Err(BladSkryptu::SystemExit(
            "brak planu typografii: typografia.py plan <film>".to_owned(),
        ));
    }
    let bez_akcentu = arg_flaga(pola, "bez_akcentu");
    if bez_akcentu {
        plan.usun("akcent");
    }
    let akcent_arg = arg_tekst(pola, "akcent");
    let paleta_arg = arg_tekst(pola, "paleta");
    let marka = akcent_arg
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| plan.get("akcent").and_then(Dane::as_str).map(str::to_owned));
    if let Some(a) = akcent_arg.as_deref().filter(|s| !s.is_empty()) {
        plan.set("akcent", Dane::Str(a.to_owned()));
    }
    let (klatki, tla) = probki_kadru(&proj, &plan, 24)?;
    let paleta: Vec<String> = if let Some(p) = paleta_arg.as_deref().filter(|s| !s.is_empty()) {
        p.split(',').map(|x| x.trim().to_uppercase()).collect()
    } else if !klatki.is_empty() {
        let an = analiza_kadru(&klatki);
        dobierz_palete(&an, marka.as_deref())?
    } else {
        return Err(BladSkryptu::SystemExit(
            "nie czytam klatek filmu: podaj paletę sam (--paleta #RRGGBB,#RRGGBB)".to_owned(),
        ));
    };
    let stara = plan.get("paleta").filter(|x| x.prawda()).cloned();
    let mut nowy_plan = pokoloruj(&plan, &paleta, &tla)?;
    if let Some(stara) = stara {
        let mut tmp = nowy_plan.clone();
        tmp.set("paleta", stara);
        let nowa_pal: Vec<String> = lista_ref(nowy_plan.get("paleta"))
            .iter()
            .map(Dane::tekst)
            .collect();
        nowy_plan = zmien_palete(&tmp, &nowa_pal);
    }
    let plan = edytor::normalize_typo(Some(&nowy_plan), total);
    proj.set("typo", plan.clone());
    projekt::save(film, &mut proj)?;
    let mut kolory: BTreeSet<String> = BTreeSet::new();
    let mut plytki = 0usize;
    for b in lista_ref(plan.get("bloki")) {
        for w in lista_ref(b.get("slowa")) {
            if let Some(k) = w.get("kolor").and_then(Dane::as_str).filter(|s| !s.is_empty()) {
                kolory.insert(k.to_owned());
            }
            if w.get("styl").is_some_and(|s| s.rowny_str("tlo")) {
                plytki += 1;
            }
        }
    }
    let pal_s: Vec<String> = lista_ref(plan.get("paleta")).iter().map(Dane::tekst).collect();
    let mut linia = format!(
        "Paleta: {}{}",
        pal_s.join(" "),
        if paleta_arg.as_deref().is_none_or(|s| s.is_empty()) {
            " (z kadru)"
        } else {
            ""
        }
    );
    if let Some(a) = plan.get("akcent").filter(|x| x.prawda()) {
        linia.push_str(&format!(" · marka {}", a.tekst()));
    }
    let k_s: Vec<String> = kolory.into_iter().collect();
    linia.push_str(&format!(
        " · kolory słów: {} · płytki: {plytki}",
        if k_s.is_empty() {
            "brak".to_owned()
        } else {
            k_s.join(" ")
        }
    ));
    println!("{linia}");
    println!(
        "Dalej: typografia.py arkusz {film} → oceń kolory na klatkach → projekt.py render {film}"
    );
    Ok(0)
}

fn cmd_kamera(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = projekt::load(film)?;
    let total = projekt::total(&proj);
    let mut plan = edytor::normalize_typo(proj.get("typo"), total);
    if lista_ref(plan.get("bloki")).is_empty() {
        return Err(BladSkryptu::SystemExit(
            "brak planu typografii: typografia.py plan <film>".to_owned(),
        ));
    }
    if arg_flaga(pola, "bez") {
        plan.usun("kamera");
    } else {
        let motyw = plan.get("motyw").and_then(Dane::as_str).unwrap_or("czysty").to_owned();
        let mut k = match plan.get("kamera").filter(|x| x.prawda()) {
            Some(Dane::Dict(m)) => m.clone(),
            _ => {
                let mut m = IndexMap::new();
                m.insert(
                    "styl".to_owned(),
                    Dane::Str(kamera_motywu(&motyw).to_owned()),
                );
                m.insert("przyslona".to_owned(), Dane::Float(KAMERA_PRZYSLONA));
                m.insert("ostrosc".to_owned(), Dane::Str("napis".to_owned()));
                m
            }
        };
        if let Some(s) = arg_tekst(pola, "styl").filter(|s| !s.is_empty()) {
            let styl = if s == "auto" {
                kamera_motywu(&motyw).to_owned()
            } else {
                s
            };
            k.insert("styl".to_owned(), Dane::Str(styl));
        }
        if let Some(p) = arg_f64(pola, "przyslona") {
            k.insert("przyslona".to_owned(), Dane::Float(p));
        }
        if let Some(o) = arg_tekst(pola, "ostrosc").filter(|s| !s.is_empty()) {
            k.insert("ostrosc".to_owned(), Dane::Str(o));
        }
        plan.set("kamera", Dane::Dict(k));
    }
    let plan = edytor::normalize_typo(Some(&plan), total);
    proj.set("typo", plan.clone());
    projekt::save(film, &mut proj)?;
    let ruchy = if plan.get("kamera").is_some_and(Dane::prawda) {
        edytor::kamera_ruchy(&plan)
    } else {
        Vec::new()
    };
    let lista = ruchy
        .iter()
        .take(8)
        .map(|(b, r)| {
            format!(
                "{} {}",
                b.get("id").map(Dane::tekst).unwrap_or_default(),
                r.get("ruch").map(Dane::tekst).unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let lista = format!("{lista}{}", if ruchy.len() > 8 { " …" } else { "" });
    let opis_full = opis_kamery(&plan);
    let opis = opis_full.strip_prefix(" · ").unwrap_or(opis_full.as_str());
    let pierwszy: String = opis
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_default();
    let reszta: String = opis.chars().skip(1).collect();
    println!(
        "{pierwszy}{reszta} · ruchy: {}{}",
        ruchy.len(),
        if ruchy.is_empty() {
            String::new()
        } else {
            format!(" ({lista})")
        }
    );
    println!("Dalej: typografia.py sprawdz {film} → arkusz → projekt.py render {film}");
    Ok(0)
}

fn cmd_efekt(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = projekt::load(film)?;
    let cv = proj
        .get("canvas")
        .ok_or_else(|| brak_klucza("canvas"))?
        .clone();
    let total = projekt::total(&proj);
    let plan = edytor::normalize_typo(proj.get("typo"), total);
    let blok_id = arg_tekst(pola, "blok").ok_or_else(|| brak_klucza("blok"))?;
    let rodzaj = arg_tekst(pola, "rodzaj").ok_or_else(|| brak_klucza("rodzaj"))?;
    let bloki = lista_ref(plan.get("bloki"));
    let Some(b) = bloki
        .iter()
        .find(|x| x.get("id").and_then(Dane::as_str) == Some(blok_id.as_str()))
    else {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma bloku {blok_id} (numery: typografia.py pokaz {film})"
        )));
    };
    if rodzaj != "brak" && b.get("warstwa").is_some_and(|x| x.rowny_str("tyl")) {
        eprintln!(
            "uwaga: {} stał za osobą; efekt ma obie warstwy, więc blok idzie przed osobę",
            b.get("id").map(Dane::tekst).unwrap_or_default()
        );
    }
    if rodzaj != "brak" && znaki(b) > EFEKT_ZNAKI {
        let tekst: Vec<String> = lista_ref(b.get("slowa"))
            .iter()
            .map(word_tekst)
            .collect();
        eprintln!(
            "uwaga: „{}” ma {} znaków (efekt czyta się do {}): podziel blok i daj efekt mocnej części",
            tekst.join(" "),
            znaki(b),
            EFEKT_ZNAKI
        );
    }
    let opcje = OpcjeEfektu {
        predkosc: arg_f64(pola, "predkosc"),
        nachylenie: arg_f64(pola, "nachylenie"),
        kierunek: arg_tekst(pola, "kierunek"),
        kolejnosc: arg_tekst(pola, "kolejnosc"),
    };
    let mut wybor = IndexMap::new();
    wybor.insert(blok_id.clone(), rodzaj.clone());
    let (plan2, uwagi) = efekty_z_maska(
        film,
        &plan,
        &wybor,
        f_or(cv.get("w"), 0.0),
        f_or(cv.get("h"), 0.0),
        total,
        &opcje,
    )?;
    for u in uwagi {
        eprintln!("uwaga: {u}");
    }
    proj.set("typo", plan2.clone());
    projekt::save(film, &mut proj)?;
    let nb = lista_ref(plan2.get("bloki"))
        .iter()
        .find(|x| x.get("id").and_then(Dane::as_str) == Some(blok_id.as_str()))
        .cloned();
    let Some(nb) = nb else {
        return Err(traceback("StopIteration", ""));
    };
    if !nb.ma_klucz("efekt") {
        println!("{blok_id}: bez efektu");
        return Ok(if rodzaj == "brak" { 0 } else { 1 });
    }
    let za = sylwetki(
        film,
        &Dane::slownik([("bloki", Dane::List(vec![nb.clone()]))]),
    );
    let rozmiar = f_or(nb.get("rozmiar"), 1.0);
    println!(
        "{}:{} · x {:.2} y {:.2} w {:.2}{}{}",
        nb.get("id").map(Dane::tekst).unwrap_or_default(),
        opis_efektu(&nb),
        f_or(nb.get("x"), 0.0),
        f_or(nb.get("y"), 0.0),
        f_or(nb.get("w"), 0.0),
        if rozmiar != 1.0 {
            format!(" · rozmiar {}", edytor::py_g(rozmiar))
        } else {
            String::new()
        },
        if za > 0 {
            " · sylwetki gotowe"
        } else {
            " · BEZ SYLWETEK (maska niedostępna): tył napisu pójdzie po twarzy"
        }
    );
    println!("Dalej: typografia.py sprawdz {film} → arkusz → projekt.py render {film}");
    Ok(if za > 0 { 0 } else { 1 })
}

fn cmd_usun(film: &Path, _pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = projekt::load(film)?;
    proj.usun("typo");
    projekt::save(film, &mut proj)?;
    println!("Plan typografii usunięty");
    Ok(0)
}

// ---------------------------------------------------------------- arkusz, style, kontrola

fn chwile_arkusza(plan: &Dane, ile: i64) -> Result<Vec<f64>, BladSkryptu> {
    let dom_wyj = plan
        .get("motyw")
        .and_then(Dane::as_str)
        .and_then(|m| motyw_cechy(m).map(|c| c.ciecie))
        .unwrap_or("zanik");
    let mut t: Vec<f64> = Vec::new();
    for b in lista_ref(plan.get("bloki")) {
        let nazwa = b
            .get("wyjscie")
            .and_then(Dane::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(dom_wyj);
        let wy = WYJSCIE_CZAS
            .iter()
            .find(|(k, _)| *k == nazwa)
            .map(|(_, v)| *v)
            .unwrap_or(0.16);
        let slowa = lista_ref(b.get("slowa"));
        let last_t = slowa
            .last()
            .and_then(|w| w.get("t"))
            .map(|v| f_or(Some(v), 0.0))
            .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
        let start = f_or(b.get("start"), 0.0);
        let end = f_or(b.get("end"), 0.0);
        let ost = start + last_t;
        let v = f64::max(ost, f64::min(end - wy - 0.03, ost + 0.3));
        t.push(edytor::zaokraglij(v, 3));
    }
    if t.len() as i64 <= ile {
        return Ok(t);
    }
    if ile > 1 {
        let mut wynik = Vec::with_capacity(ile as usize);
        for i in 0..ile {
            let idx = edytor::zaokraglij_do_int(
                i as f64 * (t.len() as f64 - 1.0) / (ile as f64 - 1.0),
            );
            if idx < 0 || idx as usize >= t.len() {
                return Err(traceback("IndexError", "list index out of range"));
            }
            wynik.push(t[idx as usize]);
        }
        Ok(wynik)
    } else {
        Ok(t.iter().take(1).copied().collect())
    }
}

fn blok_wzorcowy(plan: &Dane) -> Result<Dane, BladSkryptu> {
    let bloki = lista_ref(plan.get("bloki"));
    let mut best: Option<&Dane> = None;
    let mut best_key: Option<(u8, u8, u8, usize, usize, f64)> = None;
    for b in bloki {
        let slowa = lista_ref(b.get("slowa"));
        let wagi: HashSet<i64> = slowa.iter().map(word_waga).collect();
        let reczne = slowa
            .iter()
            .any(|w| w.ma_klucz("kroj") || w.ma_klucz("styl"));
        let warstwa_tyl = b.get("warstwa").is_some_and(|x| x.rowny_str("tyl"));
        let key = (
            if !warstwa_tyl { 1u8 } else { 0u8 },
            if !reczne { 1u8 } else { 0u8 },
            if wagi.contains(&3) { 1u8 } else { 0u8 },
            wagi.len(),
            slowa.len().min(4),
            f_or(b.get("end"), 0.0) - f_or(b.get("start"), 0.0),
        );
        let lepszy = match best_key {
            None => true,
            Some(k) => {
                let cmp = (key.0, key.1, key.2, key.3, key.4)
                    .cmp(&(k.0, k.1, k.2, k.3, k.4))
                    .then_with(|| key.5.partial_cmp(&k.5).unwrap_or(Ordering::Equal));
                cmp == Ordering::Greater
            }
        };
        if lepszy {
            best = Some(b);
            best_key = Some(key);
        }
    }
    best.cloned()
        .ok_or_else(|| traceback("ValueError", "max() arg is an empty sequence"))
}

fn cmd_arkusz(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    projekt::ensure_playwright_komunikat("arkusz rysuje przeglądarka")?;
    let proj = projekt::load(film)?;
    let total = projekt::total(&proj);
    let plan = edytor::normalize_typo(proj.get("typo"), total);
    if lista_ref(plan.get("bloki")).is_empty() {
        return Err(BladSkryptu::SystemExit(
            "brak planu typografii: typografia.py plan <film>".to_owned(),
        ));
    }
    let out = match arg_tekst(pola, "out").filter(|s| !s.is_empty()) {
        Some(s) => sciezka(&s),
        None => edytor::z_nazwa(
            film,
            &format!("{}.typografia.jpg", edytor::rdzen_sciezki(film)),
        ),
    };
    let ile = arg_i64(pola, "ile").unwrap_or(12);
    let chwile = chwile_arkusza(&plan, ile)?;
    projekt::arkusz_typografii(&proj, &plan, &chwile, &out, Some(film), None)?;
    println!(
        "Arkusz: {} ({} klatek; oceń vision_analyze: czytelność, twarz, strefy UI, sens akcentów)",
        edytor::tekst_sciezki(&out),
        chwile.len()
    );
    println!("MEDIA:{}", edytor::tekst_sciezki(&out));
    Ok(0)
}

fn cmd_style(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    projekt::ensure_playwright_komunikat("arkusz rysuje przeglądarka")?;
    let proj = projekt::load(film)?;
    let plan = edytor::normalize_typo(proj.get("typo"), projekt::total(&proj));
    if lista_ref(plan.get("bloki")).is_empty() {
        return Err(BladSkryptu::SystemExit(
            "brak planu typografii: typografia.py plan <film>".to_owned(),
        ));
    }
    let motywy: Vec<String> = if let Some(s) = arg_tekst(pola, "motywy").filter(|s| !s.is_empty()) {
        s.split(',').map(|x| x.trim().to_owned()).collect()
    } else {
        edytor::TYPO_MOTYWY.iter().map(|x| (*x).to_owned()).collect()
    };
    let zle: Vec<String> = motywy
        .iter()
        .filter(|x| !edytor::TYPO_MOTYWY.contains(&x.as_str()))
        .cloned()
        .collect();
    if !zle.is_empty() {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma motywu: {} (są: {})",
            zle.join(", "),
            edytor::TYPO_MOTYWY.join(", ")
        )));
    }
    let blok_arg = arg_tekst(pola, "blok");
    let b: Option<Dane> = if let Some(id) = blok_arg.as_deref().filter(|s| !s.is_empty()) {
        lista_ref(plan.get("bloki"))
            .iter()
            .find(|x| x.get("id").and_then(Dane::as_str) == Some(id))
            .cloned()
    } else {
        Some(blok_wzorcowy(&plan)?)
    };
    let Some(b) = b else {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma bloku {} (numery: typografia.py pokaz {film})",
            blok_arg.unwrap_or_default()
        )));
    };
    let mut jeden = plan.clone();
    jeden.set("bloki", Dane::List(vec![b.clone()]));
    let chwile = chwile_arkusza(&jeden, 1)?;
    let t = *chwile
        .first()
        .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
    let motyw_plan = plan.get("motyw").map(Dane::tekst).unwrap_or_default();
    let warianty: Vec<(String, Dane)> = motywy
        .iter()
        .map(|k| {
            let podpis = if k.as_str() == motyw_plan.as_str() {
                format!("{k} (teraz)")
            } else {
                k.clone()
            };
            let mut q = jeden.clone();
            q.set("motyw", Dane::Str(k.clone()));
            (podpis, q)
        })
        .collect();
    let out = match arg_tekst(pola, "out").filter(|s| !s.is_empty()) {
        Some(s) => sciezka(&s),
        None => edytor::z_nazwa(film, &format!("{}.style.jpg", edytor::rdzen_sciezki(film))),
    };
    projekt::arkusz_typografii(&proj, &plan, &[t], &out, Some(film), Some(&warianty))?;
    let slowa_txt: Vec<String> = lista_ref(b.get("slowa")).iter().map(word_tekst).collect();
    println!(
        "Style: {} · blok {} „{}” w {:.2} s · motywy: {}",
        edytor::tekst_sciezki(&out),
        b.get("id").map(Dane::tekst).unwrap_or_default(),
        slowa_txt.join(" "),
        t,
        motywy.join(", ")
    );
    println!(
        "Zmiana stylu całego filmu: zmiany.json {{\"motyw\": \"<nazwa>\"}} → typografia.py popraw (układ, kolory i poprawki zostają), albo karta stylu w edytorze HQ."
    );
    println!("MEDIA:{}", edytor::tekst_sciezki(&out));
    Ok(0)
}

fn strefy_kontroli(w: i64, h: i64, platforma: &str) -> Value {
    if platforma == "brak" {
        return Value::Array(Vec::new());
    }
    let strefy = wideo_lib::strefy_ui(w, h, Some(platforma));
    let mut out = Vec::new();
    for (n, (x0, y0, x1, y1)) in strefy {
        let k = n.split_whitespace().next().unwrap_or(n.as_str()).to_owned();
        let en = match k.as_str() {
            "góra" => "top".to_owned(),
            "dół" => "bottom".to_owned(),
            "lewy" => "left margin".to_owned(),
            "prawy" => "right buttons".to_owned(),
            _ => n.clone(),
        };
        let mut m = Map::new();
        m.insert("k".to_owned(), Value::String(k));
        m.insert("x0".to_owned(), json!(x0));
        m.insert("y0".to_owned(), json!(y0));
        m.insert("x1".to_owned(), json!(x1));
        m.insert("y1".to_owned(), json!(y1));
        m.insert("nazwa".to_owned(), json!([n, en]));
        out.push(Value::Object(m));
    }
    Value::Array(out)
}

fn kontrola(
    film: &Path,
    proj: &Dane,
    plan: &Dane,
    platforma: &str,
) -> Result<Value, BladSkryptu> {
    let cv = proj.get("canvas").cloned().unwrap_or_else(Dane::pusty);
    let cw = f_or(cv.get("w"), 0.0);
    let ch = f_or(cv.get("h"), 0.0);
    let k = (KONTROLA_BOK / cw.min(ch)).min(1.0);
    let w = projekt::even(cw * k);
    let h = projekt::even(ch * k);
    let idx_ok = edytor::maska_indeks(film, proj).is_some_and(|d| d.prawda());
    let fps = f_truthy(cv.get("fps"), 30.0)?;
    let maska_dir = edytor::maska_dir(film);
    let mut plan_proj = Dane::pusty();
    plan_proj.set("typo", plan.clone());
    let mut page = projekt::strona(Some(&[plan_proj]))?;
    page.expose_function("__jarvoMaska", move |arg: Value| -> Value {
        if !idx_ok {
            return Value::Null;
        }
        let t = match &arg {
            Value::Array(a) => a
                .first()
                .map(|v| match v {
                    Value::Number(n) => n.as_f64().unwrap_or(0.0),
                    Value::Bool(b) => {
                        if *b {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    Value::String(s) => s.trim().parse::<f64>().unwrap_or(0.0),
                    _ => 0.0,
                })
                .unwrap_or(0.0),
            Value::Number(n) => n.as_f64().unwrap_or(0.0),
            Value::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Value::String(s) => s.trim().parse::<f64>().unwrap_or(0.0),
            _ => 0.0,
        };
        let nr = (t * fps + 1e-6) as i64;
        let f = maska_dir.join(format!("k{nr:06}.png"));
        if !f.is_file() {
            return Value::Null;
        }
        match fs::read(&f) {
            Ok(dane) => Value::String(format!("data:image/png;base64,{}", edytor::base64(&dane))),
            Err(_) => Value::Null,
        }
    })?;
    let arg = Value::Array(vec![
        json!({"typo": edytor::json_z_dane(plan)}),
        json!(w),
        json!(h),
        strefy_kontroli(w, h, platforma),
        Value::Bool(true),
    ]);
    let wynik = page.evaluate(KONTROLA_JS, arg)?;
    page.zamknij();
    Ok(wynik)
}

fn ma_flage_arkusz(argv: &[String]) -> bool {
    argv.iter().any(|a| {
        a.len() >= 3
            && a.starts_with("--")
            && !a.contains('=')
            && "--arkusz".starts_with(a.as_str())
    })
}

fn arkusz_arg(pola: &Map<String, Value>, argv: &[String]) -> Option<String> {
    match pola.get("arkusz") {
        Some(Value::String(s)) => Some(s.clone()),
        _ => {
            if ma_flage_arkusz(argv) {
                Some(String::new())
            } else {
                None
            }
        }
    }
}

fn cmd_sprawdz(film: &Path, pola: &Map<String, Value>, argv: &[String]) -> Result<i32, BladSkryptu> {
    projekt::ensure_playwright_komunikat("kontrolę rysuje przeglądarka")?;
    let proj = projekt::load(film)?;
    let plan = edytor::normalize_typo(proj.get("typo"), projekt::total(&proj));
    if lista_ref(plan.get("bloki")).is_empty() {
        return Err(BladSkryptu::SystemExit(
            "brak planu typografii: typografia.py plan <film>".to_owned(),
        ));
    }
    let strefa = arg_tekst(pola, "strefa").unwrap_or_else(|| "tiktok".to_owned());
    let wynik = kontrola(film, &proj, &plan, &strefa)?;
    let problemy = wynik
        .get("problemy")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| traceback("KeyError", "'problemy'"))?;
    let bledy_count = problemy
        .iter()
        .filter(|x| x.get("poziom").and_then(Value::as_str) == Some("blad"))
        .count();
    if arg_flaga(pola, "json") {
        println!("{}", fjson::dumps(&wynik, false, false, Some(1)));
    } else {
        let bloki = wynik
            .get("bloki")
            .map(py_str_value)
            .unwrap_or_else(|| "None".to_owned());
        println!(
            "Kontrola napisów: {bloki} bloków · błędy {} · uwagi {}",
            bledy_count,
            problemy.len() - bledy_count
        );
        for x in &problemy {
            let poziom = x.get("poziom").and_then(Value::as_str).unwrap_or("");
            let sym = if poziom == "blad" { "✗" } else { "⚠" };
            let t = x.get("t").and_then(Value::as_f64).unwrap_or(0.0);
            let blok = match x.get("blok") {
                Some(v) if fjson::prawdziwa(v) => py_str_value(v),
                _ => String::new(),
            };
            let opis = x
                .get("opis")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .map(py_str_value)
                .unwrap_or_default();
            println!("  {sym} {t:6.2} s  {blok:<4}  {opis}");
        }
        if problemy.is_empty() {
            println!("  bez problemów: napisy w kadrze, nie stykają się, za osobą czytelne");
        } else {
            println!(
                "Popraw: zmiany.json → typografia.py popraw (albo w edytorze HQ), potem sprawdz jeszcze raz."
            );
        }
    }
    let arkusz = arkusz_arg(pola, argv);
    if let Some(arkusz) = arkusz
        && !problemy.is_empty()
    {
        let mut chwile: Vec<f64> = if bledy_count > 0 {
            problemy
                .iter()
                .filter(|x| x.get("poziom").and_then(Value::as_str) == Some("blad"))
                .filter_map(|x| x.get("t").and_then(Value::as_f64))
                .collect()
        } else {
            problemy
                .iter()
                .filter_map(|x| x.get("t").and_then(Value::as_f64))
                .collect()
        };
        chwile.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
        chwile.dedup_by(|a, b| *a == *b);
        chwile.truncate(12);
        let out = if !arkusz.is_empty() {
            sciezka(&arkusz)
        } else {
            edytor::z_nazwa(film, &format!("{}.kontrola.jpg", edytor::rdzen_sciezki(film)))
        };
        projekt::arkusz_typografii(&proj, &plan, &chwile, &out, Some(film), None)?;
        println!(
            "Arkusz problemów: {} (obejrzyj vision_analyze)",
            edytor::tekst_sciezki(&out)
        );
        println!("MEDIA:{}", edytor::tekst_sciezki(&out));
    }
    Ok(if bledy_count > 0 { 1 } else { 0 })
}

// ---------------------------------------------------------------- główne

const BEZ_RECENZJI: [&str; 4] = ["pokaz", "arkusz", "style", "sprawdz"];

fn uruchom_polecenie(
    cmd: &str,
    film: &Path,
    pola: &Map<String, Value>,
    argv: &[String],
) -> Result<i32, BladSkryptu> {
    match cmd {
        "plan" => cmd_plan(film, pola),
        "sylwetki" => cmd_sylwetki(film, pola),
        "paleta" => cmd_paleta(film, pola),
        "kamera" => cmd_kamera(film, pola),
        "efekt" => cmd_efekt(film, pola),
        "pokaz" => cmd_pokaz(film, pola),
        "popraw" => cmd_popraw(film, pola),
        "arkusz" => cmd_arkusz(film, pola),
        "style" => cmd_style(film, pola),
        "sprawdz" => cmd_sprawdz(film, pola, argv),
        "usun" => cmd_usun(film, pola),
        _ => Err(traceback("KeyError", format!("'{cmd}'"))),
    }
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    let film_arg = pola
        .get("film")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'film'"))?;
    let film = edytor::resolve_sciezki(&sciezka(film_arg));
    if !film.is_file() {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma pliku: {}",
            edytor::tekst_sciezki(&film)
        )));
    }
    if let Some(a) = pola.get("akcent").and_then(Value::as_str).filter(|s| !s.is_empty())
        && !RE_HEX.is_match(a)
    {
        return Err(BladSkryptu::SystemExit("--akcent: kolor #RRGGBB".to_owned()));
    }
    if let Some(p) = pola.get("paleta").and_then(Value::as_str).filter(|s| !s.is_empty())
        && !p.split(',').all(|x| RE_HEX.is_match(x.trim()))
    {
        return Err(BladSkryptu::SystemExit(
            "--paleta: kolory #RRGGBB po przecinku".to_owned(),
        ));
    }
    {
        let mut mapa = projekt::PRZED_ZAPISEM.lock().unwrap_or_else(|e| e.into_inner());
        mapa.remove(&film);
    }
    let wynik = uruchom_polecenie(&cmd, &film, &pola, argv);
    if BEZ_RECENZJI.contains(&cmd.as_str()) {
        return wynik;
    }
    let powod = arg_tekst(&pola, "powod");
    match projekt::zapisz_zmiane(
        &film,
        &format!("typografia {cmd}"),
        powod.as_deref(),
        "typografia.py",
        argv,
    ) {
        Ok(_) => wynik,
        Err(e) => Err(e),
    }
}

/// Uruchamia `typografia.py` z argumentami `argv` (bez nazwy skryptu).
pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
