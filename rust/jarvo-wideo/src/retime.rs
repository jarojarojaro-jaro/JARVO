//! `jarvo skrypt retime`: przycinanie i przyspieszanie filmu z kodu (kompozycja HyperFrames) bez pisania go od nowa.

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::json::{dumps, tekst_pythona};
use jarvo_fundament::przenosne::{Kodowanie, czytaj_tekst};
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{py_float_str, zaokraglij};

const PROXY: &str = r#"const ANCH = __ANCH__;
      const DS = __DS__;
      const M = (t) => {
        if (!ANCH.length) return Math.max(0, t);
        if (t <= ANCH[0][0]) return Math.max(0, ANCH[0][1] + (t - ANCH[0][0]));
        const L = ANCH[ANCH.length - 1];
        if (t >= L[0]) return L[1] + (t - L[0]);
        for (let i = 0; i < ANCH.length - 1; i++) {
          const a = ANCH[i], b = ANCH[i + 1];
          if (t >= a[0] && t <= b[0]) return a[1] + ((t - a[0]) * (b[1] - a[1])) / (b[0] - a[0]);
        }
        return t;
      };
      const _tl = gsap.timeline({ paused: true });
      const _fx = (v) => (v && typeof v.duration === "number" ? Object.assign({}, v, { duration: v.duration * DS }) : v);
      const tl = {
        to: (t, v, p) => _tl.to(t, _fx(v), p === undefined ? p : M(p)),
        from: (t, v, p) => _tl.from(t, _fx(v), p === undefined ? p : M(p)),
        fromTo: (t, f, v, p) => _tl.fromTo(t, f, _fx(v), p === undefined ? p : M(p)),
        set: (t, v, p) => _tl.set(t, v, p === undefined ? p : M(p)),
      };"#;

static TL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"const tl = gsap\.timeline\(\{ paused: true \}\);").unwrap());
static TL_CLOCK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\btl\.to\(clock,").unwrap());
static TIMELINES_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"window\.__timelines\["([^"]+)"\]\s*=\s*tl;"#).unwrap());
static TOTAL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"const TOTAL = [\d.]+;").unwrap());
static SEC_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(<section\b[^>]*?\bdata-start=")([\d.]+)("[^>]*?\bdata-duration=")([\d.]+)(")"#).unwrap()
});
static COMP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(data-composition-id="[^"]+"[^>]*?data-duration=")[\d.]+(")"#).unwrap());
static AUDIO_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(<audio\b[^>]*?data-duration=")[\d.]+(")"#).unwrap());

#[derive(Debug, Clone)]
pub(crate) struct Timemap {
    pts: Vec<(f64, f64)>,
}

impl Timemap {
    pub(crate) fn new(anchors: &[(f64, f64)]) -> Result<Self, BladSkryptu> {
        for para in anchors.windows(2) {
            let (a0, b0) = para[0];
            let (a1, b1) = para[1];
            if a1 <= a0 || b1 < b0 {
                return Err(BladSkryptu::SystemExit(format!(
                    "Kotwice muszą rosnąć (stary ściśle, nowy nie malejąco): {}->{}, {}->{}",
                    py_float_str(a0),
                    py_float_str(b0),
                    py_float_str(a1),
                    py_float_str(b1)
                )));
            }
        }
        Ok(Timemap { pts: anchors.to_vec() })
    }

    pub(crate) fn mapuj(&self, t: f64) -> f64 {
        let p = &self.pts;
        if p.is_empty() {
            return t.max(0.0);
        }
        if t <= p[0].0 {
            return (p[0].1 + (t - p[0].0)).max(0.0);
        }
        let ostatni = p[p.len() - 1];
        if t >= ostatni.0 {
            return ostatni.1 + (t - ostatni.0);
        }
        for para in p.windows(2) {
            let (a0, b0) = para[0];
            let (a1, b1) = para[1];
            if a0 <= t && t <= a1 {
                return b0 + (t - a0) * (b1 - b0) / (a1 - a0);
            }
        }
        t
    }
}

fn kotwice_z_json(spec: &Value) -> Result<(Vec<(f64, f64)>, f64), BladSkryptu> {
    let obj = spec.as_object().ok_or_else(|| {
        traceback(
            "AttributeError",
            format!("'{}' object has no attribute 'get'", typ_nazwa(spec)),
        )
    })?;
    let kotwice = obj.get("kotwice").ok_or_else(|| traceback("KeyError", "'kotwice'"))?;
    let lista = kotwice
        .as_array()
        .ok_or_else(|| traceback("TypeError", "kotwice muszą być listą par"))?;
    let mut anchors = Vec::with_capacity(lista.len());
    for x in lista {
        let para = x
            .as_array()
            .ok_or_else(|| traceback("TypeError", "kotwica musi być parą"))?;
        if para.len() < 2 {
            return Err(traceback("IndexError", "list index out of range"));
        }
        let a = float_py(&para[0])?;
        let b = float_py(&para[1])?;
        anchors.push((a, b));
    }
    let koniec = obj.get("koniec").ok_or_else(|| traceback("KeyError", "'koniec'"))?;
    let total = float_py(koniec)?;
    Ok((anchors, total))
}

fn typ_nazwa(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) => {
            if n.to_string().bytes().any(|b| matches!(b, b'.' | b'e' | b'E')) {
                "float"
            } else {
                "int"
            }
        }
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn float_py(v: &Value) -> Result<f64, BladSkryptu> {
    match v {
        Value::Number(n) => n.as_f64().ok_or_else(|| {
            traceback(
                "ValueError",
                format!("could not convert string to float: {}", tekst_pythona(v)),
            )
        }),
        Value::String(s) => {
            let t = s.trim();
            if let Ok(x) = t.parse::<f64>() {
                Ok(x)
            } else {
                Err(traceback(
                    "ValueError",
                    format!(
                        "could not convert string to float: {}",
                        jarvo_fundament::system::repr_napisu(s)
                    ),
                ))
            }
        }
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        _ => Err(traceback(
            "TypeError",
            format!(
                "float() argument must be a string or a real number, not '{}'",
                typ_nazwa(v)
            ),
        )),
    }
}

fn float_arg(s: &str) -> Result<f64, BladSkryptu> {
    s.trim().parse::<f64>().map_err(|_| {
        traceback(
            "ValueError",
            format!(
                "could not convert string to float: {}",
                jarvo_fundament::system::repr_napisu(s)
            ),
        )
    })
}

fn format_g(x: f64) -> String {
    crate::edytor::py_g(x)
}

fn format_3(x: f64) -> String {
    format!("{x:.3}")
}

pub(crate) fn inject(html: &str, anchors: &Value, ds: f64, total: f64) -> Result<String, BladSkryptu> {
    if html.contains("const ANCH =") {
        return Err(BladSkryptu::SystemExit(
            "Kompozycja ma już mapę czasu (retime uruchamiaj na oryginale, np. index.v1.html).".to_owned(),
        ));
    }
    if !TL_RE.is_match(html) {
        return Err(BladSkryptu::SystemExit(
            "Nie znaleziono `const tl = gsap.timeline({ paused: true });` (wzorzec kompozycji z jednym tl).".to_owned(),
        ));
    }
    let proxy = PROXY
        .replace("__ANCH__", &dumps(anchors, false, false, None))
        .replace("__DS__", &tekst_pythona(&json!(ds)));
    let mut html = TL_RE.replace(html, proxy.as_str()).into_owned();
    html = TL_CLOCK_RE.replace_all(&html, "_tl.to(clock,").into_owned();
    html = TIMELINES_RE
        .replace_all(&html, r#"window.__timelines["$1"] = _tl;"#)
        .into_owned();
    let total_s = tekst_pythona(&json!(total));
    html = TOTAL_RE
        .replacen(&html, 1, format!("const TOTAL = {total_s};").as_str())
        .into_owned();
    Ok(html)
}

pub(crate) fn patch_structure(html: &str, tm: &Timemap, total: f64, overlap: f64) -> (String, Vec<Value>) {
    let mut secs: Vec<(usize, f64, f64)> = Vec::new();
    for m in SEC_RE.captures_iter(html) {
        let start = m.get(2).and_then(|x| x.as_str().parse::<f64>().ok()).unwrap_or(0.0);
        let dur = m.get(4).and_then(|x| x.as_str().parse::<f64>().ok()).unwrap_or(0.0);
        secs.push((m.get(0).map(|x| x.start()).unwrap_or(0), start, dur));
    }
    let starts: Vec<f64> = secs.iter().map(|x| x.1).collect();
    let mut report: Vec<Value> = Vec::new();
    let mut html_out = String::with_capacity(html.len());
    let mut ostatni = 0usize;
    for (idx, m) in SEC_RE.captures_iter(html).enumerate() {
        let caly = m.get(0).unwrap();
        html_out.push_str(&html[ostatni..caly.start()]);
        let start = m.get(2).unwrap().as_str().parse::<f64>().unwrap_or(0.0);
        let ns = tm.mapuj(start);
        let nxt = starts.get(idx + 1).map(|&x| tm.mapuj(x));
        let mut nd = match nxt {
            Some(n) => n - ns + overlap,
            None => total - ns,
        };
        if nd < 0.3 {
            nd = 0.3;
        }
        nd = zaokraglij(nd, 3);
        let ns_r = zaokraglij(ns, 3);
        report.push(json!({
            "scena": idx + 1,
            "start": ns_r,
            "dlugosc": nd,
        }));
        html_out.push_str(m.get(1).unwrap().as_str());
        html_out.push_str(&tekst_pythona(&json!(ns_r)));
        html_out.push_str(m.get(3).unwrap().as_str());
        html_out.push_str(&tekst_pythona(&json!(nd)));
        html_out.push_str(m.get(5).unwrap().as_str());
        ostatni = caly.end();
    }
    html_out.push_str(&html[ostatni..]);
    let total_s = tekst_pythona(&json!(total));
    let html_out = COMP_RE
        .replacen(&html_out, 1, format!("${{1}}{total_s}${{2}}").as_str())
        .into_owned();
    let html_out = AUDIO_RE
        .replace_all(&html_out, format!("${{1}}{total_s}${{2}}").as_str())
        .into_owned();
    (html_out, report)
}

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/retime.json")).expect("schemat retime.json"));

fn czytaj_json(sciezka: &str) -> Result<Value, BladSkryptu> {
    let tekst = czytaj_tekst(Path::new(sciezka), Kodowanie::Utf8, 10)?;
    Ok(parsuj_json(&tekst)?)
}

fn mapuj(argv: &[String]) -> Result<i32, BladSkryptu> {
    let plik = argv
        .get(1)
        .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
    let spec = czytaj_json(plik)?;
    let (anchors, _total) = kotwice_z_json(&spec)?;
    let tm = Timemap::new(&anchors)?;
    for t in &argv[2..] {
        let x = float_arg(t)?;
        println!("{} -> {}", format_g(x), format_3(tm.mapuj(x)));
    }
    Ok(0)
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    if argv.first().map(String::as_str) == Some("mapuj") {
        return mapuj(argv);
    }
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let html_path = pola
        .get("html")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'html'"))?
        .to_owned();
    let kotwice_path = pola
        .get("kotwice")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'kotwice'"))?
        .to_owned();
    let o = pola
        .get("o")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'o'"))?
        .to_owned();
    let tempo = pola.get("tempo_animacji").and_then(Value::as_f64).unwrap_or(0.85);
    let zakladka = pola.get("zakladka").and_then(Value::as_f64).unwrap_or(0.55);
    let spec = czytaj_json(&kotwice_path)?;
    let kotwice_val = spec
        .get("kotwice")
        .cloned()
        .ok_or_else(|| traceback("KeyError", "'kotwice'"))?;
    let (anchors, total) = kotwice_z_json(&spec)?;
    let tm = Timemap::new(&anchors)?;
    let html = czytaj_tekst(Path::new(&html_path), Kodowanie::Utf8, 10)?;
    let html = inject(&html, &kotwice_val, tempo, total)?;
    let (html, report) = patch_structure(&html, &tm, total, zakladka);
    fs::write(&o, html.as_bytes()).map_err(|e| jarvo_fundament::blad::Blad::systemu(e, Path::new(&o)))?;
    let wynik = json!({
        "wynik": o,
        "koniec_s": total,
        "sceny": report,
    });
    println!("{}", dumps(&wynik, false, false, Some(1)));
    Ok(0)
}

/// Uruchamia `jarvo skrypt retime` z argumentami `argv` (bez nazwy skryptu).
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
