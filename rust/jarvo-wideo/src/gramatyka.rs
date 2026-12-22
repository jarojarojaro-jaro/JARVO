//! `gramatyka.py`: gramatyki explainera — odcinek animacji do filmu z lektorem z jednego pliku spec (JSON),
//! silnikiem kanwy huashu-art-motion, renderem i kontrolą Jarva. Port 1:1 bez Pythona i PyO3.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Number, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use crate::bledy::{BladSkryptu, wypisz_blad};
use crate::edytor;
use crate::narzedzia;
use crate::wideo_lib as wl;
use crate::wzor_py::wzor_py;

static SCHEMAT: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("schematy/gramatyka.json")).expect("schemat gramatyka.json")
});
static SZABLONY: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("schematy/gramatyka-szablony.json")).expect("szablony gramatyki")
});
static CJK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\u{2E80}-\u{9FFF}\u{F900}-\u{FAFF}\u{3000}-\u{303F}\u{FF00}-\u{FFEF}]").expect("regex CJK")
});
static DANE_PRZYKLADOWE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(&wzor_py(r"dane\s+przykładowe"))
        .case_insensitive(true)
        .build()
        .expect("regex dane przykładowe")
});

struct Gramatyka {
    nazwa: &'static str,
    id: &'static str,
    kinds: &'static [&'static str],
    dur: &'static [&'static str],
    opis: &'static str,
}

const GRAMATYKI: [Gramatyka; 8] = [
    Gramatyka {
        nazwa: "kurzgesagt",
        id: "y1_kurzgesagt",
        kinds: &["title", "point", "highlight", "enter"],
        dur: &["enter"],
        opis: "płaska popularnonaukowa: skala, „co jest w środku”, mechanizm; kamera przelatuje między skalami",
    },
    Gramatyka {
        nazwa: "vox",
        id: "y2_vox",
        kinds: &["image", "clip", "title", "point", "highlight"],
        dur: &[],
        opis: "kolaż na biurku: argument z prawdziwymi zrzutami, archiwami, cytatami; kamera jak oko reportera",
    },
    Gramatyka {
        nazwa: "tablica",
        id: "y3_whiteboard",
        kinds: &["title", "point", "draw", "image", "highlight"],
        dur: &[],
        opis: "rysowana tablica: zdanie powiedziane = zdanie napisane, łańcuch rozumowania, odjazd na końcu",
    },
    Gramatyka {
        nazwa: "historyjka",
        id: "y4_storytime",
        kinds: &["point", "title", "highlight", "react", "insert"],
        dur: &["react", "insert"],
        opis: "prosta postać opowiada: przeżycie, wpadka, puenta na zbliżeniu reakcji",
    },
    Gramatyka {
        nazwa: "kinetyczna",
        id: "y5_kinetic_type",
        kinds: &["title", "point", "number", "highlight"],
        dur: &[],
        opis: "typografia kinetyczna: lista, etapy, zdanie-puenta, otwarcie liczbą, plansze rozdziałów",
    },
    Gramatyka {
        nazwa: "3b1b",
        id: "t1_3b1b",
        kinds: &["title", "equation", "point", "line", "highlight"],
        dur: &["title", "point", "equation", "line"],
        opis: "3Blue1Brown: czarne tło, przekształcenie pojęcia w następne, wzory, kolor = pojęcie",
    },
    Gramatyka {
        nazwa: "prezentacja",
        id: "t2_keynote_ui",
        kinds: &["title", "card", "step", "image", "highlight", "number"],
        dur: &[],
        opis: "interfejs z premiery: produkt, funkcje, kroki samouczka na zrzutach w szklanych kartach",
    },
    Gramatyka {
        nazwa: "wykresy",
        id: "t3_finance_chart",
        kinds: &["title", "bar", "line", "candle", "highlight", "number"],
        dur: &["bar", "line", "candle"],
        opis: "wykresy finansowe: najpierw osie, potem dane, jedno oznaczenie; liczby uczciwe i ze źródłem",
    },
];

const PROWADZACY_ID: &str = "y6_presenter_explainer";
const PROWADZACY_OPIS: &str =
    "rysunkowy prowadzący łączy kartki, wykresy i słowa-klucze; tylko wzór i metoda, bez klipu";
const PROWADZACY_KOD: &str = "scripts/engine/reference_films/spacex/spacex_lin";

const LIBY: [&str; 12] = [
    "fonts", "util", "paint", "kit", "motion", "camera", "diagram", "typo", "chart", "ui", "collage", "toon",
];
const POLA_CUE_JARVO: [&str; 3] = ["slowo", "nth", "offset"];
const DODATKI: [&str; 4] = ["od", "do", "os", "postac"];
const BRZEG: &str = "„”\"'«»()[]{}.,;:!?…–—-‒";

fn info(nazwa: &str) -> Option<&'static Gramatyka> {
    GRAMATYKI.iter().find(|g| g.nazwa == nazwa)
}

fn id_na_nazwa(id: &str) -> Option<&'static str> {
    GRAMATYKI.iter().find(|g| g.id == id).map(|g| g.nazwa)
}

fn nazwy_gramatyk() -> String {
    GRAMATYKI.iter().map(|g| g.nazwa).collect::<Vec<_>>().join(", ")
}

fn prawda(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(m)) => !m.is_empty(),
    }
}

fn liczba(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        _ => None,
    }
}

fn liczba_z_bool(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

fn f64_value(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn f_g(x: f64) -> String {
    edytor::py_g(x)
}

fn str_py(v: Option<&Value>) -> String {
    match v {
        None => "None".to_owned(),
        Some(v) => fjson::tekst_pythona(v),
    }
}

fn skroc(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn float_py(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => system::py_strip(s).parse::<f64>().ok(),
        _ => None,
    }
}

fn gramatyka(spec: &Map<String, Value>) -> Option<&'static str> {
    let g = match spec.get("grammar") {
        Some(v) if prawda(Some(v)) => match v {
            Value::String(s) => s.clone(),
            inne => fjson::tekst_pythona(inne),
        },
        _ => String::new(),
    };
    if let Some(info) = GRAMATYKI.iter().find(|x| x.nazwa == g) {
        return Some(info.nazwa);
    }
    id_na_nazwa(&g)
}

fn norm(slowo: &str) -> String {
    system::py_strip(slowo)
        .trim_matches(|c| BRZEG.contains(c))
        .replace('\u{a0}', " ")
        .to_lowercase()
}

fn wczytaj(plik: &Path) -> Result<Value, BladSkryptu> {
    let tekst = match przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(e) => {
            return Err(BladSkryptu::SystemExit(format!(
                "✗ {}: {e}",
                edytor::tekst_sciezki(plik)
            )));
        }
    };
    let spec = match parsuj_json(&tekst) {
        Ok(v) => v,
        Err(e) => {
            return Err(BladSkryptu::SystemExit(format!(
                "✗ {}: {e}",
                edytor::tekst_sciezki(plik)
            )));
        }
    };
    if !spec.is_object() {
        return Err(BladSkryptu::SystemExit(format!(
            "✗ {}: spec to obiekt JSON",
            edytor::tekst_sciezki(plik)
        )));
    }
    Ok(spec)
}

fn znajdz_os(spec: &Map<String, Value>, plik: &Path, os_cli: Option<&str>) -> Option<PathBuf> {
    if let Some(o) = os_cli {
        return Some(PathBuf::from(o));
    }
    if let Some(v) = spec.get("os")
        && prawda(Some(v))
    {
        let s = match v {
            Value::String(s) => s.clone(),
            inne => fjson::tekst_pythona(inne),
        };
        let p = PathBuf::from(&s);
        return Some(if p.is_absolute() {
            p
        } else {
            plik.parent().unwrap_or(Path::new("")).join(p)
        });
    }
    let rodzic = plik.parent();
    let dziadek = rodzic.and_then(|p| p.parent());
    for d in [rodzic, dziadek].into_iter().flatten() {
        let kandydat = d.join("os_czasu.json");
        if kandydat.is_file() {
            return Some(kandydat);
        }
    }
    None
}

fn slowa_osi(os_: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(zdania) = os_.get("zdania").filter(|v| prawda(Some(*v))).and_then(Value::as_array) {
        for z in zdania {
            if let Some(slowa) = z.get("slowa").filter(|v| prawda(Some(*v))).and_then(Value::as_array) {
                out.extend(slowa.iter().cloned());
            }
        }
    }
    out
}

fn chwila(wartosc: Option<&Value>, os_: Option<&Value>, co: &str, bledy: &mut Vec<String>) -> Option<f64> {
    if let Some(v) = wartosc {
        if let Some(x) = liczba(Some(v)) {
            return Some(x);
        }
        if let Value::String(s) = v {
            let Some(os_) = os_ else {
                bledy.push(format!(
                    "`{co}`: „{s}” to chwila lektora, a nie ma os_czasu.json (film.py narracja, `os` albo --os)"
                ));
                return None;
            };
            if let Some(chwile) = os_.get("chwile").filter(|v| prawda(Some(*v)))
                && let Some(x) = chwile.get(s.as_str()).and_then(|v| liczba(Some(v)))
            {
                return Some(x);
            }
            bledy.push(format!("`{co}`: nieznana chwila „{s}” w os_czasu.json"));
            return None;
        }
    }
    bledy.push(format!("`{co}` to sekundy albo nazwa chwili z os_czasu.json"));
    None
}

fn slowa_frazy(fraza: &str) -> Vec<String> {
    let biale = |c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c);
    fraza
        .split(biale)
        .filter(|s| !s.is_empty())
        .map(norm)
        .collect()
}

fn znajdz_slowo(slowa: &[Value], fraza: &str, nth: i64, od: f64, do_: Option<f64>) -> Option<f64> {
    let mut szukane = slowa_frazy(fraza);
    let prefiks = szukane.last().is_some_and(|s| s.ends_with('*'));
    if prefiks && let Some(last) = szukane.last_mut() {
        while last.ends_with('*') {
            last.pop();
        }
    }
    let okno: Vec<&Value> = slowa
        .iter()
        .filter(|w| {
            let start = w.get("start").and_then(Value::as_f64).unwrap_or(0.0);
            start >= od - 0.05 && do_.is_none_or(|d| start < d)
        })
        .collect();
    if szukane.is_empty() || okno.len() < szukane.len() {
        return None;
    }
    let mut ile = 0i64;
    for i in 0..=okno.len() - szukane.len() {
        let kawalek: Vec<String> = okno[i..i + szukane.len()]
            .iter()
            .map(|w| norm(w.get("tekst").and_then(Value::as_str).unwrap_or("")))
            .collect();
        let przed_ok = kawalek[..kawalek.len() - 1] == szukane[..szukane.len() - 1];
        let ostatni_ok = if prefiks {
            kawalek
                .last()
                .zip(szukane.last())
                .is_some_and(|(a, b)| a.starts_with(b.as_str()))
        } else {
            kawalek.last() == szukane.last()
        };
        if przed_ok && ostatni_ok {
            ile += 1;
            if ile == nth {
                return okno[i].get("start").and_then(Value::as_f64);
            }
        }
    }
    None
}

fn tekst_liczbowy(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(_)) => v.map(fjson::tekst_pythona),
        _ => None,
    }
}

fn teksty_cue(q: &Value) -> Vec<String> {
    let puste = Map::new();
    let d = q.get("data").and_then(Value::as_object).unwrap_or(&puste);
    [
        q.get("text"),
        q.get("sub"),
        d.get("text"),
        d.get("label"),
        d.get("key"),
        d.get("app"),
    ]
    .into_iter()
    .filter_map(tekst_liczbowy)
    .collect()
}

fn teksty_data(d: &Map<String, Value>) -> Vec<String> {
    let mut out = Vec::new();
    for k in ["title", "unit", "source", "badge", "eyebrow", "subtitle", "center"] {
        if let Some(t) = tekst_liczbowy(d.get(k)) {
            out.push(t);
        }
    }
    if let Some(h) = d.get("highlight").and_then(Value::as_object) {
        for k in ["text", "sub"] {
            if let Some(t) = tekst_liczbowy(h.get(k)) {
                out.push(t);
            }
        }
    }
    if let Some(series) = d.get("series").and_then(Value::as_array) {
        for s in series {
            if let Some(s) = s.as_object()
                && let Some(t) = tekst_liczbowy(s.get("label"))
            {
                out.push(t);
            }
        }
    }
    out
}

fn liczby_danych(spec: &Map<String, Value>) -> Vec<String> {
    let mut out: Vec<f64> = Vec::new();
    if let Some(data) = spec.get("data").and_then(Value::as_object)
        && let Some(series) = data.get("series").and_then(Value::as_array)
    {
        for s in series {
            if let Some(s) = s.as_object() {
                for k in ["value", "o", "h", "l", "c"] {
                    if let Some(x) = liczba_z_bool(s.get(k)) {
                        out.push(x);
                    }
                }
            }
        }
    }
    if let Some(cues) = spec.get("cues").and_then(Value::as_array) {
        for q in cues {
            let Some(q) = q.as_object() else { continue };
            let puste = Map::new();
            let d = q.get("data").and_then(Value::as_object).unwrap_or(&puste);
            for k in ["value", "count"] {
                if let Some(x) = liczba(d.get(k)) {
                    out.push(x);
                }
            }
        }
    }
    out.into_iter()
        .map(|v| f_g(v).replace('.', ","))
        .collect()
}

fn rozwiaz(
    spec: &Value,
    plik: &Path,
    os_cli: Option<&str>,
    fakty_cli: Option<&str>,
) -> Result<Value, BladSkryptu> {
    let spec_obj = spec.as_object().expect("spec to obiekt");
    let mut bledy: Vec<String> = Vec::new();
    let mut ostrz: Vec<String> = Vec::new();
    let mut out: Map<String, Value> = spec_obj.clone();
    let nazwa = gramatyka(spec_obj);
    let grammar_v = spec_obj.get("grammar");
    if matches!(grammar_v.and_then(Value::as_str), Some(s) if s == "prowadzacy" || s == PROWADZACY_ID) {
        bledy.push(
            "`prowadzacy` nie ma klipu: własna strona filmu (karta prowadzacy.md, wzór w kodzie silnika)".to_owned(),
        );
    } else if nazwa.is_none() {
        bledy.push(format!(
            "nieznana gramatyka „{}” ({})",
            str_py(grammar_v),
            nazwy_gramatyk()
        ));
    }
    let (kinds, dur_kinds, id_v): (&[&str], &[&str], Value) = match nazwa.and_then(info) {
        Some(info) => (
            info.kinds,
            info.dur,
            Value::String(info.id.to_owned()),
        ),
        None => (
            &[],
            &[],
            grammar_v.cloned().unwrap_or(Value::Null),
        ),
    };
    out.insert("grammar".to_owned(), id_v);
    let os_path = znajdz_os(spec_obj, plik, os_cli);
    let mut os_: Option<Value> = None;
    if let Some(p) = &os_path {
        let wczytane = przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10)
            .map_err(|e| e.to_string())
            .and_then(|t| parsuj_json(&t).map_err(|e| e.to_string()));
        match wczytane {
            Ok(v) => os_ = Some(v),
            Err(e) => bledy.push(format!("os_czasu.json {}: {e}", edytor::tekst_sciezki(p))),
        }
    }
    let od_val = spec_obj.get("od").cloned().unwrap_or_else(|| json!(0));
    let od = chwila(Some(&od_val), os_.as_ref(), "od", &mut bledy).unwrap_or(0.0);
    let mut dur_raw: Option<Value> = spec_obj.get("duration").cloned();
    if dur_raw.as_ref().is_none_or(Value::is_null) && spec_obj.contains_key("do") {
        let do_val = spec_obj.get("do");
        let do_ = chwila(do_val, os_.as_ref(), "do", &mut bledy);
        dur_raw = do_.map(|d| f64_value(edytor::zaokraglij(d - od, 3)));
    }
    let dur: Option<f64> = match &dur_raw {
        Some(Value::Number(n)) => n.as_f64().filter(|x| *x > 0.0),
        _ => None,
    };
    if dur.is_none() {
        bledy.push("`duration` (s) > 0 albo `do` (koniec na osi lektora)".to_owned());
    } else if let Some(v) = dur_raw.clone() {
        out.insert("duration".to_owned(), v);
    }
    let fps_v = spec_obj.get("fps").cloned().unwrap_or_else(|| json!(30));
    let w_v = spec_obj.get("width").cloned().unwrap_or_else(|| json!(1920));
    let h_v = spec_obj.get("height").cloned().unwrap_or_else(|| json!(1080));
    for (k, v) in [("fps", &fps_v), ("width", &w_v), ("height", &h_v)] {
        if !liczba(Some(v)).is_some_and(|x| x > 0.0) {
            bledy.push(format!("`{k}` to liczba > 0"));
        }
    }
    let cues_vec: Vec<Value> = match spec_obj.get("cues") {
        Some(Value::Array(a)) if !a.is_empty() => a.clone(),
        _ => {
            bledy.push("`cues`: lista co najmniej jednego cue".to_owned());
            Vec::new()
        }
    };
    let slowa = os_.as_ref().map(slowa_osi).unwrap_or_default();
    let mut nowe: Vec<Value> = Vec::new();
    let mut czasy: Vec<(f64, String)> = Vec::new();
    for (i, q) in cues_vec.iter().enumerate() {
        let Some(qm) = q.as_object() else {
            bledy.push(format!("cue {}: obiekt JSON", i + 1));
            continue;
        };
        let mut q2 = Map::new();
        for (k, v) in qm {
            if !POLA_CUE_JARVO.contains(&k.as_str()) {
                q2.insert(k.clone(), v.clone());
            }
        }
        let kind_v = qm.get("kind");
        let kind_s = str_py(kind_v);
        let etyk = format!("cue {} ({kind_s})", i + 1);
        if let Some(n) = nazwa
            && !kinds.contains(&kind_s.as_str())
        {
            bledy.push(format!(
                "{etyk}: gramatyka {n} nie zna rodzaju „{kind_s}” i nic nie narysuje ({})",
                kinds.join(", ")
            ));
        }
        if qm.contains_key("slowo") {
            if os_.is_none() {
                bledy.push(format!(
                    "{etyk}: `slowo` bez os_czasu.json (film.py narracja … --os, `os` w spec albo --os)"
                ));
            } else {
                let nth_raw = qm.get("nth").cloned().unwrap_or_else(|| json!(1));
                let nth_val: i64 = match &nth_raw {
                    Value::Number(n) => n.as_i64().filter(|x| *x > 0).unwrap_or(1),
                    Value::Bool(true) => 1,
                    _ => 1,
                };
                let fraza = str_py(qm.get("slowo"));
                let do_okna = dur.map(|d| od + d);
                match znajdz_slowo(&slowa, &fraza, nth_val, od, do_okna) {
                    None => {
                        let blisko: Vec<String> = slowa
                            .iter()
                            .filter(|w| {
                                let st = w.get("start").and_then(Value::as_f64).unwrap_or(0.0);
                                st >= od - 0.05 && dur.is_none_or(|d| st < od + d)
                            })
                            .map(|w| w.get("tekst").and_then(Value::as_str).unwrap_or("").to_owned())
                            .take(24)
                            .collect();
                        bledy.push(format!(
                            "{etyk}: słowo „{fraza}” (wystąpienie {}) nie pada w lektorze w oknie klipu {}–{} s; słowa w oknie: {}",
                            str_py(Some(&nth_raw)),
                            f_g(od),
                            f_g(od + dur.unwrap_or(0.0)),
                            blisko.join(" ")
                        ));
                    }
                    Some(t) => {
                        if qm.contains_key("at") {
                            ostrz.push(format!("{etyk}: ma i `at`, i `slowo`: liczy się `slowo`"));
                        }
                        let off_v = qm.get("offset").cloned().unwrap_or_else(|| json!(0));
                        let off = if prawda(Some(&off_v)) {
                            float_py(&off_v).unwrap_or(0.0)
                        } else {
                            0.0
                        };
                        q2.insert(
                            "at".to_owned(),
                            f64_value(edytor::zaokraglij(t + off - od, 3)),
                        );
                    }
                }
            }
        } else if !matches!(qm.get("at"), Some(Value::Number(_))) {
            bledy.push(format!("{etyk}: brak `at` (s) albo `slowo`"));
        }
        if let Some(at) = q2.get("at").and_then(Value::as_f64) {
            if at < 0.0 {
                bledy.push(format!(
                    "{etyk}: at = {} s, przed początkiem klipu (słowo przed `od`?)",
                    f_g(at)
                ));
            } else if let Some(d) = dur
                && at > d + 1e-9
            {
                bledy.push(format!(
                    "{etyk}: at = {} s po końcu klipu ({} s): clip.js go odrzuci",
                    f_g(at),
                    f_g(d)
                ));
            }
            if kind_s == "number" {
                let prog = if nazwa == Some("kinetyczna") { 0.7 } else { 0.9 };
                if at < prog {
                    ostrz.push(format!(
                        "{etyk}: liczba staje w at = {} s, a liczy od at − {} s: w pierwszej klatce będzie już przewinięta",
                        f_g(at),
                        f_g(prog)
                    ));
                }
            }
            czasy.push((at, etyk.clone()));
        }
        if qm.contains_key("dur") && nazwa.is_some() && !dur_kinds.contains(&kind_s.as_str()) {
            let czytaja = if dur_kinds.is_empty() {
                "nic w tej gramatyce".to_owned()
            } else {
                dur_kinds.join(", ")
            };
            ostrz.push(format!("{etyk}: `dur` jest tu ignorowane (czytają je: {czytaja})"));
        }
        if let Some(img_v) = qm.get("image")
            && prawda(Some(img_v))
        {
            let img = str_py(Some(img_v));
            if img.starts_with("http:") || img.starts_with("https:") {
                ostrz.push(format!(
                    "{etyk}: obraz z sieci ({img}): render offline go nie pobierze, zapisz plik obok spec"
                ));
            } else if !img.starts_with("data:") {
                let p = if Path::new(&img).is_absolute() {
                    PathBuf::from(&img)
                } else {
                    plik.parent().unwrap_or(Path::new("")).join(&img)
                };
                if !p.is_file() {
                    bledy.push(format!("{etyk}: brak obrazu {img}"));
                } else {
                    let rodzic_res = edytor::resolve_sciezki(plik.parent().unwrap_or(Path::new("")));
                    let p_res = edytor::resolve_sciezki(&p);
                    if !p_res.ancestors().skip(1).any(|a| a == rodzic_res) {
                        bledy.push(format!(
                            "{etyk}: obraz {img} spoza katalogu spec: skopiuj go obok spec"
                        ));
                    }
                }
            }
        }
        nowe.push(Value::Object(q2));
    }
    out.insert("cues".to_owned(), Value::Array(nowe.clone()));
    for k in DODATKI {
        out.remove(k);
    }
    let data_ok = match out.get("data") {
        None => {
            out.insert("data".to_owned(), Value::Object(Map::new()));
            true
        }
        Some(Value::Object(_)) => true,
        Some(_) => {
            bledy.push("`data` to obiekt".to_owned());
            false
        }
    };
    let data_obj: Map<String, Value> = if data_ok {
        out.get("data").and_then(Value::as_object).cloned().unwrap_or_default()
    } else {
        Map::new()
    };
    czasy.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for w in czasy.windows(2) {
        let (a, e1) = &w[0];
        let (b, e2) = &w[1];
        if b - a < 0.3 {
            ostrz.push(format!(
                "{e1} i {e2} w odstępie {:.2} s: jeden punkt uwagi naraz (zasada 5)",
                b - a
            ));
        }
    }
    if nazwa == Some("wykresy") {
        if data_obj.get("upDown").and_then(Value::as_str) == Some("cn") {
            ostrz.push(
                "wykresy: upDown „cn” (czerwony = wzrost); u nas zielony = wzrost (`us`)".to_owned(),
            );
        }
        if let Some(Value::Object(m)) = out.get_mut("data")
            && !m.contains_key("upDown")
        {
            m.insert("upDown".to_owned(), Value::String("us".to_owned()));
        }
        let hl = nowe
            .iter()
            .filter(|q| q.get("kind").and_then(Value::as_str) == Some("highlight"))
            .count();
        if hl > 1 {
            ostrz.push(
                "wykresy: liczy się tylko pierwszy `highlight`; dwa wnioski = dwa klipy".to_owned(),
            );
        }
    }
    if nazwa == Some("historyjka") {
        for q in &nowe {
            let hit = q
                .get("data")
                .and_then(Value::as_object)
                .and_then(|d| d.get("hit"));
            if let Some(h) = liczba_z_bool(hit)
                && let Some(d) = dur
                && !(0.0..=d).contains(&h)
            {
                bledy.push(format!(
                    "historyjka: data.hit = {} s poza klipem (sekundy bezwzględne klipu, 0–{})",
                    f_g(h),
                    f_g(d)
                ));
            }
        }
    }
    let safe_obj: Map<String, Value> = spec_obj
        .get("safe")
        .filter(|v| prawda(Some(*v)))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let (Some(wf), Some(hf)) = (liczba(Some(&w_v)), liczba(Some(&h_v)))
        && wf > 0.0
        && hf > 0.0
    {
        let bottom = liczba(safe_obj.get("bottom")).unwrap_or(0.0);
        let marg = wl::margines_napisow(wf as i64, hf as i64);
        if bottom < marg as f64 {
            let pas = wl::pas_napisow(wf as i64, hf as i64);
            ostrz.push(format!(
                "{} bez `safe.bottom` ≥ {marg}: pas napisów lektora (y {:.0}–{:.0} px) wejdzie na treść",
                if hf > wf { "pion" } else { "poziom" },
                pas.1,
                pas.3
            ));
        }
    }
    let mut teksty = teksty_data(&data_obj);
    for q in &nowe {
        teksty.extend(teksty_cue(q));
    }
    for t in &teksty {
        if CJK.is_match(t) {
            bledy.push(format!(
                "chiński znak w tekście „{}”: wszystko po polsku",
                skroc(t, 40)
            ));
        } else if t.chars().count() > 90 {
            ostrz.push(format!(
                "długi tekst w kadrze ({} znaków): „{}…”; jedno krótkie zdanie, reszta mówi lektor",
                t.chars().count(),
                skroc(t, 40)
            ));
        }
    }
    let przykladowe = teksty.iter().any(|t| DANE_PRZYKLADOWE.is_match(t));
    let fakty_path: Option<PathBuf> = if let Some(f) = fakty_cli {
        Some(PathBuf::from(f))
    } else {
        wl::znajdz_fakty([plik.parent().unwrap_or(Path::new(""))])
    };
    let mut liczby = teksty.clone();
    liczby.extend(liczby_danych(&out));
    if przykladowe {
        // dane przykładowe: liczby nie muszą mieć źródła w fakty.json
    } else if fakty_path.is_none() {
        if liczby.iter().any(|t| !wl::sprawdz_liczby(t, &[], &[]).is_empty()) {
            ostrz.push(
                "liczby na ekranie bez fakty.json (brief Sherlocka): dopisz źródło albo oznacz „dane przykładowe”"
                    .to_owned(),
            );
        }
    } else if let Some(fp) = &fakty_path {
        let (pewne, niepewne) = match przenosne::czytaj_tekst(fp, Kodowanie::Utf8, 10)
            .map_err(|e| e.to_string())
            .and_then(|t| parsuj_json(&t).map_err(|e| e.to_string()))
        {
            Ok(v) => wl::liczby_faktow(&v),
            Err(e) => {
                bledy.push(format!("fakty.json {}: {e}", edytor::tekst_sciezki(fp)));
                (Vec::new(), Vec::new())
            }
        };
        for t in &liczby {
            for (zapis, rodzaj) in wl::sprawdz_liczby(t, &pewne, &niepewne) {
                let opis = if rodzaj == "niepewna" {
                    format!("liczba „{zapis}” jest na liście niepewnych w fakty.json")
                } else {
                    format!("liczba „{zapis}” bez źródła w fakty.json")
                };
                let linia = format!("{opis} („{}”)", skroc(t, 40));
                if rodzaj == "niepewna" {
                    bledy.push(linia);
                } else {
                    ostrz.push(linia);
                }
            }
        }
    }
    let mut cue_list: Vec<Value> = Vec::new();
    let dict_cues = cues_vec.iter().filter(|c| c.is_object());
    for (q, c) in nowe.iter().zip(dict_cues) {
        let mut m = Map::new();
        m.insert("kind".to_owned(), q.get("kind").cloned().unwrap_or(Value::Null));
        m.insert("at".to_owned(), q.get("at").cloned().unwrap_or(Value::Null));
        if let Some(cm) = c.as_object()
            && cm.contains_key("slowo")
        {
            m.insert("slowo".to_owned(), cm.get("slowo").cloned().unwrap_or(Value::Null));
        }
        cue_list.push(Value::Object(m));
    }
    let mut rep = Map::new();
    rep.insert("spec".to_owned(), Value::Object(out));
    rep.insert(
        "gramatyka".to_owned(),
        nazwa.map_or(Value::Null, |n| Value::String(n.to_owned())),
    );
    rep.insert(
        "bledy".to_owned(),
        Value::Array(bledy.into_iter().map(Value::String).collect()),
    );
    rep.insert(
        "ostrzezenia".to_owned(),
        Value::Array(ostrz.into_iter().map(Value::String).collect()),
    );
    rep.insert("od".to_owned(), f64_value(od));
    rep.insert(
        "os".to_owned(),
        os_path
            .as_ref()
            .map_or(Value::Null, |p| Value::String(edytor::as_posix(p))),
    );
    rep.insert("os_dane".to_owned(), os_.unwrap_or(Value::Null));
    rep.insert(
        "fakty".to_owned(),
        fakty_path
            .as_ref()
            .map_or(Value::Null, |p| Value::String(edytor::as_posix(p))),
    );
    rep.insert("dane_przykladowe".to_owned(), Value::Bool(przykladowe));
    rep.insert("cue".to_owned(), Value::Array(cue_list));
    Ok(Value::Object(rep))
}

fn obwiednia_lektora(
    os_: &Value,
    os_path: &Path,
    od: f64,
    dur: f64,
    fps_v: &Value,
) -> Result<Option<Value>, BladSkryptu> {
    let Some(lektor) = os_.get("lektor").filter(|v| prawda(Some(*v))) else {
        return Ok(None);
    };
    let lektor_s = str_py(Some(lektor));
    let mut p = PathBuf::from(&lektor_s);
    if !p.is_absolute() {
        let rodzic = os_path.parent().unwrap_or(Path::new(""));
        let nazwa = p.file_name().map(PathBuf::from).unwrap_or_default();
        let kandydaci = [
            rodzic.join(&nazwa),
            rodzic.join(&p),
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(&p),
        ];
        if let Some(c) = kandydaci.into_iter().find(|c| c.is_file()) {
            p = c;
        }
    }
    if !p.is_file() {
        return Ok(None);
    }
    let fps = liczba(Some(fps_v)).unwrap_or(30.0);
    let sr = 8000.0;
    let ffmpeg = wl::need("ffmpeg").map_err(BladSkryptu::from)?;
    let ss = format!("{od:.3}");
    let tt = format!("{dur:.3}");
    let plik_s = edytor::tekst_sciezki(&p);
    let wyjscie = Command::new(&ffmpeg)
        .args([
            "-nostdin", "-v", "error", "-ss", &ss, "-t", &tt, "-i", &plik_s, "-vn", "-ac", "1", "-ar",
            "8000", "-f", "s16le", "-",
        ])
        .output()
        .map_err(|e| BladSkryptu::from(jarvo_rdzen::Blad::systemu(e, Path::new(&ffmpeg))))?;
    let raw = &wyjscie.stdout;
    let pary = raw.len() / 2;
    let pcm: Vec<i16> = (0..pary)
        .map(|i| i16::from_le_bytes([raw[2 * i], raw[2 * i + 1]]))
        .collect();
    let n = edytor::zaokraglij_do_int(dur * fps);
    let hop = sr / fps;
    let mut env: Vec<f64> = Vec::new();
    for i in 0..n {
        let start = ((i as f64) * hop) as usize;
        let end = (((i + 1) as f64) * hop) as usize;
        let s0 = start.min(pcm.len());
        let s1 = end.min(pcm.len());
        if s0 >= s1 {
            env.push(0.0);
        } else {
            let kawalek = &pcm[s0..s1];
            let suma: i64 = kawalek.iter().map(|&x| (x as i64) * (x as i64)).sum();
            env.push(((suma as f64) / (kawalek.len() as f64)).sqrt());
        }
    }
    if env.is_empty() || env.iter().cloned().fold(f64::NEG_INFINITY, f64::max) <= 0.0 {
        return Ok(None);
    }
    let mut posortowane = env.clone();
    posortowane.sort_by(|a, b| a.total_cmp(b));
    let indeks = (env.len() as f64 * 0.95) as usize;
    let mut top = posortowane.get(indeks).copied().unwrap_or(0.0);
    if top == 0.0 {
        top = env.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    }
    let a: Vec<Value> = env
        .iter()
        .map(|v| f64_value(edytor::zaokraglij((v / top).min(1.0), 3)))
        .collect();
    let mut m = Map::new();
    m.insert("fps".to_owned(), fps_v.clone());
    m.insert("a".to_owned(), Value::Array(a));
    Ok(Some(Value::Object(m)))
}

fn js(v: &Value) -> String {
    fjson::dumps(v, false, false, None).replace("</", "<\\/")
}

fn strona(plik: &Path, r: &mut Map<String, Value>, alfa: bool) -> Result<PathBuf, BladSkryptu> {
    let mut spec = r
        .get("spec")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if alfa {
        spec.insert("alpha".to_owned(), Value::Bool(true));
    }
    let mut dodatki = String::new();
    let oryginal = wczytaj(plik)?;
    if let Some(postac) = oryginal.get("postac").and_then(Value::as_object) {
        dodatki.push_str(&format!(
            "window.POSTAC = {};\n",
            js(&Value::Object(postac.clone()))
        ));
    }
    let gramatyka_n = r
        .get("gramatyka")
        .map(|v| fjson::tekst_pythona(v))
        .unwrap_or_else(|| "None".to_owned());
    let os_dane = r.get("os_dane").filter(|v| prawda(Some(*v))).cloned();
    let os_str = r.get("os").and_then(Value::as_str).map(str::to_owned);
    if gramatyka_n == "historyjka"
        && let (Some(os_dane), Some(os_s)) = (os_dane.as_ref(), os_str.as_deref())
    {
        let dur = spec.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
        let od = r.get("od").and_then(Value::as_f64).unwrap_or(0.0);
        let fps_v = spec.get("fps").cloned().unwrap_or_else(|| json!(30));
        if let Some(env) = obwiednia_lektora(os_dane, Path::new(os_s), od, dur, &fps_v)? {
            dodatki.push_str(&format!("window.VO_ENV = {};\n", js(&env)));
            r.insert("vo_env".to_owned(), Value::Bool(true));
        }
    }
    let nazwa_out = format!("{}.html", edytor::rdzen_sciezki(plik));
    let out = edytor::z_nazwa(plik, &nazwa_out);
    let tytul = format!(
        "{} · {}",
        gramatyka_n,
        plik
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    );
    let tlo = if prawda(spec.get("alpha")) { "transparent" } else { "#000" };
    let w_v = spec.get("width").cloned().unwrap_or_else(|| json!(1920));
    let h_v = spec.get("height").cloned().unwrap_or_else(|| json!(1080));
    let w = str_py(Some(&w_v));
    let h = str_py(Some(&h_v));
    let skrypty: Vec<String> = LIBY
        .iter()
        .map(|n| format!("<script src=\"/_lib/huashu/lib/{n}.js\"></script>"))
        .collect();
    let dane = js(&Value::Object(spec.clone()));
    let html = format!(
        "<!doctype html>\n<html lang=\"pl\"><head><meta charset=\"utf-8\"><title>{tytul}</title>\n<!-- gramatyka.py strona: zrobiona ze spec {spec}; nie edytuj, popraw spec i zrób stronę od nowa -->\n<style>html,body{{margin:0;background:{tlo};overflow:hidden}}canvas{{display:block}}#ui{{display:none}}</style></head>\n<body><canvas id=\"c\" width=\"{w}\" height=\"{h}\"></canvas>\n<div id=\"ui\"><input id=\"scrub\" type=\"range\"><span id=\"tt\"></span></div>\n{skrypty}\n<script src=\"/_lib/jarvo/huashu_pl.js\"></script>\n<script>\n{dodatki}window.CLIP_SPEC = {dane};\n</script>\n<script src=\"/_lib/huashu/clip.js\"></script>\n</body></html>\n",
        tytul = tytul,
        spec = plik
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        tlo = tlo,
        w = w,
        h = h,
        skrypty = skrypty.join("\n"),
        dodatki = dodatki,
        dane = dane,
    );
    przenosne::zapisz_platformowo(&out, &html).map_err(BladSkryptu::from)?;
    Ok(out)
}

fn html_wideo(args: &[String]) -> i32 {
    crate::html_wideo::uruchom(args)
}

fn wymagaj_silnika() -> Result<(), BladSkryptu> {
    if !narzedzia::huashu_gotowe()? {
        return Err(BladSkryptu::SystemExit(
            "✗ brak silnika huashu-art-motion: python3 $HERMES_HOME/scripts/narzedzia.py instaluj huashu"
                .to_owned(),
        ));
    }
    Ok(())
}

fn raport_sprawdzenia(plik: &Path, r: &Map<String, Value>) -> Value {
    let s = r.get("spec").and_then(Value::as_object).cloned().unwrap_or_default();
    let ok = r
        .get("bledy")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    let pole_lub = |m: &Map<String, Value>, k: &str, dom: Value| -> Value {
        m.get(k).cloned().unwrap_or(dom)
    };
    let mut rep = Map::new();
    rep.insert("ok".to_owned(), Value::Bool(ok));
    rep.insert("spec".to_owned(), Value::String(edytor::as_posix(plik)));
    rep.insert(
        "gramatyka".to_owned(),
        r.get("gramatyka").cloned().unwrap_or(Value::Null),
    );
    rep.insert("id".to_owned(), pole_lub(&s, "grammar", Value::Null));
    rep.insert("dlugosc".to_owned(), pole_lub(&s, "duration", Value::Null));
    rep.insert("fps".to_owned(), pole_lub(&s, "fps", json!(30)));
    rep.insert(
        "rozmiar".to_owned(),
        Value::Array(vec![
            pole_lub(&s, "width", json!(1920)),
            pole_lub(&s, "height", json!(1080)),
        ]),
    );
    for k in ["od", "os", "fakty", "dane_przykladowe", "cue", "bledy", "ostrzezenia"] {
        rep.insert(k.to_owned(), r.get(k).cloned().unwrap_or(Value::Null));
    }
    Value::Object(rep)
}

fn przygotuj(pola: &Map<String, Value>) -> Result<(PathBuf, Map<String, Value>), BladSkryptu> {
    let spec_arg = pola.get("spec").and_then(Value::as_str).unwrap_or("");
    let plik = edytor::resolve_sciezki(Path::new(spec_arg));
    let os_cli = pola.get("os").and_then(Value::as_str);
    let fakty_cli = pola.get("fakty").and_then(Value::as_str);
    let r = rozwiaz(&wczytaj(&plik)?, &plik, os_cli, fakty_cli)?;
    let r = r.as_object().cloned().unwrap_or_default();
    let bledy = r.get("bledy").and_then(Value::as_array).cloned().unwrap_or_default();
    if !bledy.is_empty() {
        println!("{}", fjson::dumps(&raport_sprawdzenia(&plik, &r), false, false, Some(1)));
        return Err(BladSkryptu::SystemExitKod(1));
    }
    if let Some(ostrz) = r.get("ostrzezenia").and_then(Value::as_array) {
        for o in ostrz {
            eprintln!("⚠ {}", fjson::tekst_pythona(o));
        }
    }
    Ok((plik, r))
}

fn cmd_lista(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    if pola.get("json").and_then(Value::as_bool).unwrap_or(false) {
        let mut gram = Map::new();
        for g in &GRAMATYKI {
            let mut m = Map::new();
            m.insert("id".to_owned(), Value::String(g.id.to_owned()));
            m.insert(
                "kinds".to_owned(),
                Value::Array(g.kinds.iter().map(|s| Value::String((*s).to_owned())).collect()),
            );
            m.insert(
                "dur".to_owned(),
                Value::Array(g.dur.iter().map(|s| Value::String((*s).to_owned())).collect()),
            );
            m.insert("opis".to_owned(), Value::String(g.opis.to_owned()));
            gram.insert(g.nazwa.to_owned(), Value::Object(m));
        }
        let mut prow = Map::new();
        prow.insert("id".to_owned(), Value::String(PROWADZACY_ID.to_owned()));
        prow.insert("opis".to_owned(), Value::String(PROWADZACY_OPIS.to_owned()));
        prow.insert("kod".to_owned(), Value::String(PROWADZACY_KOD.to_owned()));
        let mut calosc = Map::new();
        calosc.insert("gramatyki".to_owned(), Value::Object(gram));
        calosc.insert("prowadzacy".to_owned(), Value::Object(prow));
        println!(
            "{}",
            fjson::dumps(&Value::Object(calosc), false, false, Some(1))
        );
        return Ok(0);
    }
    for g in &GRAMATYKI {
        println!(
            "{:<12} {:<18} {}\n{:<31}cue: {}",
            g.nazwa,
            g.id,
            g.opis,
            "",
            g.kinds.join(", ")
        );
    }
    println!("{:<12} {:<18} {}", "prowadzacy", PROWADZACY_ID, PROWADZACY_OPIS);
    Ok(0)
}

fn formaty(fmt: &str) -> (i64, i64, Map<String, Value>) {
    match fmt {
        "9:16" => {
            let mut s = Map::new();
            s.insert("top".to_owned(), json!(140));
            s.insert(
                "bottom".to_owned(),
                json!(wl::margines_napisow(1080, 1920)),
            );
            (1080, 1920, s)
        }
        _ => {
            let mut s = Map::new();
            s.insert(
                "bottom".to_owned(),
                json!(wl::margines_napisow(1920, 1080)),
            );
            (1920, 1080, s)
        }
    }
}

fn cmd_szablon(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let arg = pola.get("gramatyka").and_then(Value::as_str).unwrap_or("");
    let nazwa = if info(arg).is_some() {
        Some(arg)
    } else {
        id_na_nazwa(arg)
    };
    let Some(nazwa) = nazwa else {
        return Err(BladSkryptu::SystemExit(format!(
            "✗ nieznana gramatyka {arg} ({}; prowadzacy nie ma klipu)",
            nazwy_gramatyk()
        )));
    };
    let fmt = pola.get("format").and_then(Value::as_str).unwrap_or("16:9");
    let (w, h, safe) = formaty(fmt);
    let mut s = SZABLONY
        .get(nazwa)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let duration = s.remove("duration").unwrap_or(Value::Null);
    let mut spec = Map::new();
    spec.insert("grammar".to_owned(), Value::String(nazwa.to_owned()));
    spec.insert("duration".to_owned(), duration);
    spec.insert("fps".to_owned(), json!(30));
    spec.insert("width".to_owned(), json!(w));
    spec.insert("height".to_owned(), json!(h));
    if !safe.is_empty() {
        spec.insert("safe".to_owned(), Value::Object(safe));
    }
    for (k, v) in s {
        spec.insert(k, v);
    }
    let out = match pola.get("o").and_then(Value::as_str) {
        Some(o) => PathBuf::from(o),
        None => PathBuf::from(format!("out/wideo/src/klip-{nazwa}/spec.json")),
    };
    let nadpisz = pola.get("nadpisz").and_then(Value::as_bool).unwrap_or(false);
    if out.exists() && !nadpisz {
        return Err(BladSkryptu::SystemExit(format!(
            "✗ {} już jest (--nadpisz)",
            edytor::tekst_sciezki(&out)
        )));
    }
    wl::write_json(&out, &Value::Object(spec)).map_err(BladSkryptu::from)?;
    let out_s = edytor::as_posix(&out);
    let mut odp = Map::new();
    odp.insert("spec".to_owned(), Value::String(out_s.clone()));
    odp.insert("gramatyka".to_owned(), Value::String(nazwa.to_owned()));
    odp.insert(
        "dalej".to_owned(),
        json!([
            "teksty po polsku; cue przypnij do słów lektora: \"slowo\" (+ \"nth\", \"offset\") zamiast \"at\"",
            format!("gramatyka.py sprawdz {out_s}"),
            format!("gramatyka.py render {out_s} --klatki 0.5,2,4"),
        ]),
    );
    println!(
        "{}",
        fjson::dumps(&Value::Object(odp), false, false, Some(1))
    );
    Ok(0)
}

fn cmd_sprawdz(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let spec_arg = pola.get("spec").and_then(Value::as_str).unwrap_or("");
    let plik = edytor::resolve_sciezki(Path::new(spec_arg));
    let os_cli = pola.get("os").and_then(Value::as_str);
    let fakty_cli = pola.get("fakty").and_then(Value::as_str);
    let r = rozwiaz(&wczytaj(&plik)?, &plik, os_cli, fakty_cli)?;
    let r = r.as_object().cloned().unwrap_or_default();
    println!("{}", fjson::dumps(&raport_sprawdzenia(&plik, &r), false, false, Some(1)));
    let ok = r
        .get("bledy")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    Ok(if ok { 0 } else { 1 })
}

fn rozmiar(r: &Map<String, Value>) -> String {
    let s = r.get("spec").and_then(Value::as_object);
    let w = s
        .and_then(|m| m.get("width"))
        .cloned()
        .unwrap_or_else(|| json!(1920));
    let h = s
        .and_then(|m| m.get("height"))
        .cloned()
        .unwrap_or_else(|| json!(1080));
    format!("{}x{}", fjson::tekst_pythona(&w), fjson::tekst_pythona(&h))
}

fn cmd_strona(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    wymagaj_silnika()?;
    let (plik, mut r) = przygotuj(pola)?;
    let alfa = pola.get("alfa").and_then(Value::as_bool).unwrap_or(false);
    let out = strona(&plik, &mut r, alfa)?;
    let vo = r.get("vo_env").and_then(Value::as_bool).unwrap_or(false);
    let mut odp = Map::new();
    odp.insert("strona".to_owned(), Value::String(edytor::as_posix(&out)));
    odp.insert("cue".to_owned(), r.get("cue").cloned().unwrap_or(Value::Null));
    odp.insert("vo_env".to_owned(), Value::Bool(vo));
    println!("{}", fjson::dumps(&Value::Object(odp), false, false, None));
    Ok(0)
}

fn cmd_render(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    wymagaj_silnika()?;
    let (plik, mut r) = przygotuj(pola)?;
    let alfa = pola.get("alfa").and_then(Value::as_bool).unwrap_or(false);
    let klatki = pola.get("klatki").and_then(Value::as_str).map(str::to_owned);
    let o = pola.get("o").and_then(Value::as_str).map(str::to_owned);
    if alfa
        && klatki.is_none()
        && (o.is_none()
            || edytor::sufiks_sciezki(Path::new(o.as_deref().unwrap_or(""))).to_lowercase() == ".mp4")
    {
        return Err(BladSkryptu::SystemExit(
            "✗ --alfa: MP4 nie ma przezroczystości; -o klip.mov (ProRes 4444) albo .webm".to_owned(),
        ));
    }
    let page = strona(&plik, &mut r, alfa)?;
    let s = r.get("spec").and_then(Value::as_object).cloned().unwrap_or_default();
    let rozmiar_s = rozmiar(&r);
    if let Some(kl) = klatki {
        let arkusz = match pola.get("arkusz").and_then(Value::as_str) {
            Some(a) => PathBuf::from(a),
            None => plik
                .parent()
                .unwrap_or(Path::new(""))
                .join("klatki")
                .join(format!("{}-arkusz.jpg", edytor::rdzen_sciezki(&plik))),
        };
        let mut args: Vec<String> = vec![
            "klatki".to_owned(),
            edytor::tekst_sciezki(&page),
            "--preset".to_owned(),
            "jarvo".to_owned(),
            "--rozmiar".to_owned(),
            rozmiar_s,
            "--czasy".to_owned(),
            kl,
            "--out".to_owned(),
            edytor::tekst_sciezki(&plik.parent().unwrap_or(Path::new("")).join("klatki")),
            "--arkusz".to_owned(),
            edytor::tekst_sciezki(&arkusz),
        ];
        if alfa {
            args.push("--alfa".to_owned());
        }
        return Ok(html_wideo(&args));
    }
    let Some(o) = o else {
        return Err(BladSkryptu::SystemExit(
            "✗ -o klip.mp4 (albo --klatki 0.5,2,4 do oceny)".to_owned(),
        ));
    };
    let dur = s.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    let fps = s
        .get("fps")
        .cloned()
        .unwrap_or_else(|| json!(30));
    let fps_f = liczba(Some(&fps)).unwrap_or(30.0);
    let mut args: Vec<String> = vec![
        "wideo".to_owned(),
        edytor::tekst_sciezki(&page),
        "--preset".to_owned(),
        "jarvo".to_owned(),
        "--rozmiar".to_owned(),
        rozmiar_s,
        "--dlugosc".to_owned(),
        f_g(dur),
        "--fps".to_owned(),
        f_g(fps_f),
        "-o".to_owned(),
        o,
    ];
    if alfa {
        args.push("--alfa".to_owned());
    }
    if let Some(ark) = pola.get("arkusz").and_then(Value::as_str) {
        args.push("--arkusz".to_owned());
        args.push(ark.to_owned());
    }
    Ok(html_wideo(&args))
}

fn cmd_pomiar(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    wymagaj_silnika()?;
    let (plik, mut r) = przygotuj(pola)?;
    let page = strona(&plik, &mut r, false)?;
    let mut extra: Vec<String> = Vec::new();
    for (k, klucz) in [("--platforma", "platforma"), ("--tryb", "tryb")] {
        if let Some(v) = pola.get(klucz).and_then(Value::as_str) {
            extra.push(k.to_owned());
            extra.push(v.to_owned());
        }
    }
    if let Some(wyj) = pola.get("wyjatek").and_then(Value::as_array) {
        for w in wyj {
            if let Some(s) = w.as_str() {
                extra.push("--wyjatek".to_owned());
                extra.push(s.to_owned());
            }
        }
    }
    if let Some(f) = r.get("fakty").and_then(Value::as_str) {
        extra.push("--fakty".to_owned());
        extra.push(f.to_owned());
    }
    let s = r.get("spec").and_then(Value::as_object).cloned().unwrap_or_default();
    let dur = s.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    let mut args: Vec<String> = vec![
        "pomiar".to_owned(),
        edytor::tekst_sciezki(&page),
        "--preset".to_owned(),
        "jarvo".to_owned(),
        "--rozmiar".to_owned(),
        rozmiar(&r),
        "--napisy".to_owned(),
        "tak".to_owned(),
        "--dlugosc".to_owned(),
        f_g(dur),
    ];
    args.extend(extra);
    Ok(html_wideo(&args))
}

fn cmd_wzor(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let arg = pola.get("gramatyka").and_then(Value::as_str).unwrap_or("");
    if arg == "prowadzacy" || arg == PROWADZACY_ID {
        println!(
            "prowadzacy: filmu-wzoru nie da się wyrenderować (brak klatek postaci i lektora); czytaj kod $HUASHU/{PROWADZACY_KOD}/ i kartę prowadzacy.md"
        );
        return Ok(2);
    }
    let nazwa = if info(arg).is_some() {
        Some(arg)
    } else {
        id_na_nazwa(arg)
    };
    let Some(nazwa) = nazwa else {
        return Err(BladSkryptu::SystemExit(format!(
            "✗ nieznana gramatyka {arg} ({}; prowadzacy)",
            nazwy_gramatyk()
        )));
    };
    wymagaj_silnika()?;
    let arkusz = match pola.get("arkusz").and_then(Value::as_str) {
        Some(a) => a.to_owned(),
        None => format!("out/wideo/wzor-{nazwa}.jpg"),
    };
    let czasy = pola
        .get("czasy")
        .and_then(Value::as_str)
        .unwrap_or("1,2.5,4,5.5,7");
    let id = info(nazwa).map(|g| g.id).unwrap_or("");
    let strona_eng = narzedzia::HUASHU
        .join("scripts")
        .join("engine")
        .join("index.html");
    let args: Vec<String> = vec![
        "klatki".to_owned(),
        edytor::tekst_sciezki(&strona_eng),
        "--preset".to_owned(),
        "huashu".to_owned(),
        "--query".to_owned(),
        format!("film=demos/{id}"),
        "--czasy".to_owned(),
        czasy.to_owned(),
        "--out".to_owned(),
        format!("out/wideo/klatki-wzor-{nazwa}"),
        "--arkusz".to_owned(),
        arkusz,
    ];
    Ok(html_wideo(&args))
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    match cmd.as_str() {
        "lista" => cmd_lista(&pola),
        "szablon" => cmd_szablon(&pola),
        "sprawdz" => cmd_sprawdz(&pola),
        "strona" => cmd_strona(&pola),
        "render" => cmd_render(&pola),
        "pomiar" => cmd_pomiar(&pola),
        "wzor" => cmd_wzor(&pola),
        inne => Err(BladSkryptu::Traceback {
            typ: "KeyError".to_owned(),
            tekst: system::repr_napisu(inne),
        }),
    }
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
