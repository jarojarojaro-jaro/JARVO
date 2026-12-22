//! Parametry strony animacji z `hq/plugin/animacja.py`: schemat `parametry.json`, walidacja wartości,
//! zapis atomowy (`anim.zapisz`, `anim._zastap`, `anim.ParamError`).

#![allow(dead_code)]

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use jarvo_rdzen::fundament::json::dumps;
use regex::Regex;
use serde_json::{Map, Value};

use super::kolor::hex_match;
use super::util::{fnum, float_py, py_g, py_round, repr_py, str_or_empty, str_py};

pub const PARAMETRY: &str = "parametry.json";
const TYPY: [&str; 6] = ["liczba", "kolor", "tekst", "przelacznik", "wybor", "krzywa"];
const MAKS_POL: usize = 40;
const MAKS_TEKST: usize = 400;

static KLUCZ_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[A-Za-z_][A-Za-z0-9_]{0,40}\z").expect("wzorzec klucza pola")
});

#[derive(Debug, Clone)]
pub enum BladAnim {
    Param(String),
    Wewnetrzny(String),
}

fn param(msg: String) -> BladAnim {
    BladAnim::Param(msg)
}

fn wewn(msg: String) -> BladAnim {
    BladAnim::Wewnetrzny(msg)
}

fn obetnij(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn liczba_anim(v: &Value) -> bool {
    matches!(v, Value::Number(_))
}

fn pole(p: &Value, i: usize) -> Result<Map<String, Value>, BladAnim> {
    let Some(p) = p.as_object() else {
        return Err(param(format!("pole {i}: musi być obiektem")));
    };
    let klucz = str_or_empty(p.get("klucz"));
    if !KLUCZ_RE.is_match(&klucz) {
        return Err(param(format!(
            "pole {i}: klucz {} (litery, cyfry, _; jak zmienna w JS)",
            repr_py(&Value::String(klucz))
        )));
    }
    let typ_val = p.get("typ").cloned().unwrap_or(Value::Null);
    if matches!(&typ_val, Value::Array(_) | Value::Object(_)) {
        return Err(wewn("unhashable type".to_owned()));
    }
    let typ_ok = match &typ_val {
        Value::String(s) => TYPY.contains(&s.as_str()),
        _ => false,
    };
    if !typ_ok {
        let lista = "kolor | krzywa | liczba | przelacznik | tekst | wybor";
        return Err(param(format!(
            "pole {klucz}: typ {} ({lista})",
            repr_py(&typ_val)
        )));
    }
    let typ = match &typ_val {
        Value::String(s) => s.clone(),
        _ => unreachable!(),
    };
    let mut out = Map::new();
    out.insert("klucz".to_owned(), Value::String(klucz.clone()));
    out.insert("typ".to_owned(), Value::String(typ.clone()));
    let etykieta = match p.get("etykieta") {
        Some(v) if super::util::prawda(v) => str_py(Some(v)),
        _ => klucz.clone(),
    };
    out.insert(
        "etykieta".to_owned(),
        Value::String(obetnij(&etykieta, 60)),
    );
    if p.get("opis").is_some_and(super::util::prawda) {
        out.insert(
            "opis".to_owned(),
            Value::String(obetnij(&str_py(p.get("opis")), 160)),
        );
    }
    if typ == "liczba" {
        let lo = match p.get("min") {
            None => 0.0,
            Some(v) => float_py(v).ok_or_else(|| wewn("float()".to_owned()))?,
        };
        let hi = match p.get("max") {
            None => 1.0,
            Some(v) => float_py(v).ok_or_else(|| wewn("float()".to_owned()))?,
        };
        if !(lo < hi) {
            return Err(param(format!("pole {klucz}: min < max")));
        }
        let krok = match p.get("krok") {
            Some(v) if super::util::prawda(v) => {
                float_py(v).ok_or_else(|| wewn("float()".to_owned()))?
            }
            _ => (hi - lo) / 100.0,
        };
        out.insert("min".to_owned(), fnum(lo));
        out.insert("max".to_owned(), fnum(hi));
        out.insert("krok".to_owned(), fnum(krok));
    }
    if typ == "wybor" {
        let surowe = match p.get("opcje") {
            Some(v) if super::util::prawda(v) => match v {
                Value::Array(a) => a.clone(),
                Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
                Value::Object(o) => o.keys().map(|k| Value::String(k.clone())).collect(),
                _ => return Err(wewn("'int' object is not iterable".to_owned())),
            },
            _ => Vec::new(),
        };
        let opcje: Vec<Value> = surowe
            .iter()
            .take(20)
            .map(|o| Value::String(obetnij(&str_py(Some(o)), 60)))
            .collect();
        if opcje.len() < 2 {
            return Err(param(format!(
                "pole {klucz}: wybór potrzebuje co najmniej 2 opcji"
            )));
        }
        out.insert("opcje".to_owned(), Value::Array(opcje));
    }
    if let Some(cz) = p.get("czas")
        && !cz.is_null()
    {
        let ok = match cz.as_array() {
            Some(a) if a.len() == 2 && liczba_anim(&a[0]) && liczba_anim(&a[1]) => {
                let x = a[0].as_f64().unwrap_or(f64::NAN);
                let y = a[1].as_f64().unwrap_or(f64::NAN);
                0.0 <= x && x < y
            }
            _ => false,
        };
        if !ok {
            return Err(param(format!(
                "pole {klucz}: czas [od, do] w sekundach osi strony (od < do)"
            )));
        }
        let a = cz.as_array().unwrap();
        let x = a[0].as_f64().unwrap_or(0.0);
        let y = a[1].as_f64().unwrap_or(0.0);
        out.insert(
            "czas".to_owned(),
            Value::Array(vec![fnum(py_round(x, 3)), fnum(py_round(y, 3))]),
        );
    }
    let wartosc_val = p.get("wartosc").cloned().unwrap_or(Value::Null);
    let w = wartosc(&out, &wartosc_val)?;
    out.insert("wartosc".to_owned(), w);
    Ok(out)
}

pub fn schemat(data: &Value) -> Result<Vec<Map<String, Value>>, BladAnim> {
    let Some(obj) = data.as_object() else {
        return Err(param("parametry.json: obiekt z listą `pola`".to_owned()));
    };
    let Some(pola_val) = obj.get("pola").and_then(Value::as_array) else {
        return Err(param("parametry.json: obiekt z listą `pola`".to_owned()));
    };
    if pola_val.len() > MAKS_POL {
        return Err(param(format!("parametry.json: najwyżej {MAKS_POL} pól")));
    }
    let mut pola = Vec::with_capacity(pola_val.len());
    for (i, p) in pola_val.iter().enumerate() {
        pola.push(pole(p, i)?);
    }
    let mut klucze = std::collections::HashSet::new();
    for p in &pola {
        let k = p.get("klucz").and_then(Value::as_str).unwrap_or("");
        if !klucze.insert(k.to_owned()) {
            return Err(param("parametry.json: klucze pól muszą być różne".to_owned()));
        }
    }
    Ok(pola)
}

pub fn wartosc(pole: &Map<String, Value>, v: &Value) -> Result<Value, BladAnim> {
    let k = pole.get("klucz").and_then(Value::as_str).unwrap_or("");
    let typ = pole.get("typ").and_then(Value::as_str).unwrap_or("");
    match typ {
        "liczba" => {
            if !matches!(v, Value::Number(_)) {
                return Err(param(format!("{k}: liczba")));
            }
            let x = v.as_f64().unwrap_or(f64::NAN);
            let lo = pole.get("min").and_then(Value::as_f64).unwrap_or(0.0);
            let hi = pole.get("max").and_then(Value::as_f64).unwrap_or(1.0);
            if !(lo <= x && x <= hi) {
                return Err(param(format!(
                    "{k}: {} poza zakresem {}–{}",
                    super::util::str_py(Some(v)),
                    py_g(lo),
                    py_g(hi)
                )));
            }
            Ok(v.clone())
        }
        "kolor" => {
            let Some(s) = v.as_str() else {
                return Err(param(format!("{k}: kolor #RRGGBB")));
            };
            if !hex_match(s) {
                return Err(param(format!("{k}: kolor #RRGGBB")));
            }
            Ok(Value::String(s.to_uppercase()))
        }
        "tekst" => {
            let Some(s) = v.as_str() else {
                return Err(param(format!("{k}: tekst do {MAKS_TEKST} znaków")));
            };
            if s.chars().count() > MAKS_TEKST {
                return Err(param(format!("{k}: tekst do {MAKS_TEKST} znaków")));
            }
            Ok(v.clone())
        }
        "przelacznik" => {
            if !matches!(v, Value::Bool(_)) {
                return Err(param(format!("{k}: tak/nie")));
            }
            Ok(v.clone())
        }
        "wybor" => {
            let opcje: Vec<String> = pole
                .get("opcje")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let wybrana = match v {
                Value::String(s) => Some(s.as_str()),
                _ => None,
            };
            if !wybrana.is_some_and(|s| opcje.iter().any(|o| o == s)) {
                return Err(param(format!(
                    "{k}: jedna z opcji {}",
                    opcje.join(", ")
                )));
            }
            Ok(v.clone())
        }
        _ => {
            let Some(a) = v.as_array() else {
                return Err(param(format!("{k}: krzywa [x1, y1, x2, y2]")));
            };
            if a.len() != 4 || !a.iter().all(liczba_anim) {
                return Err(param(format!("{k}: krzywa [x1, y1, x2, y2]")));
            }
            let x: Vec<f64> = a.iter().map(|v| v.as_f64().unwrap_or(f64::NAN)).collect();
            if !(0.0 <= x[0]
                && x[0] <= 1.0
                && 0.0 <= x[2]
                && x[2] <= 1.0
                && (-1.0..=2.0).contains(&x[1])
                && (-1.0..=2.0).contains(&x[3]))
            {
                return Err(param(format!(
                    "{k}: x1, x2 w 0–1, y1, y2 w −1–2"
                )));
            }
            Ok(Value::Array(
                x.into_iter().map(|v| fnum(py_round(v, 4))).collect(),
            ))
        }
    }
}

pub fn zapisz(anim: &Path, wartosci: &Value) -> Result<Vec<Map<String, Value>>, BladAnim> {
    let rodzic = anim.parent().unwrap_or_else(|| Path::new("."));
    let f = rodzic.join(PARAMETRY);
    let tekst = fs::read_to_string(&f).map_err(|e| wewn(e.to_string()))?;
    let mut data: Value = serde_json::from_str(&tekst).map_err(|e| wewn(e.to_string()))?;
    let pola = schemat(&data)?;
    let Some(w_obj) = wartosci.as_object() else {
        return Err(param("brak wartości do zapisania".to_owned()));
    };
    if w_obj.is_empty() {
        return Err(param("brak wartości do zapisania".to_owned()));
    }
    let mut po_kluczu: Map<String, Value> = Map::new();
    for p in &pola {
        if let Some(k) = p.get("klucz").and_then(Value::as_str) {
            po_kluczu.insert(k.to_owned(), Value::Object(p.clone()));
        }
    }
    let mut nieznane: Vec<String> = w_obj
        .keys()
        .filter(|k| !po_kluczu.contains_key(*k))
        .cloned()
        .collect();
    nieznane.sort();
    if !nieznane.is_empty() {
        return Err(param(format!("nieznane pola: {}", nieznane.join(", "))));
    }
    let mut nowe: Map<String, Value> = Map::new();
    for (k, v) in w_obj {
        let pole_v = po_kluczu.get(k).and_then(Value::as_object).unwrap();
        let w = wartosc(pole_v, v)?;
        nowe.insert(k.clone(), w);
    }
    if let Some(surowe) = data.get_mut("pola").and_then(Value::as_array_mut) {
        for s in surowe {
            if let Some(obj) = s.as_object_mut() {
                let klucz = match obj.get("klucz") {
                    Some(Value::String(k)) => Some(k.clone()),
                    _ => None,
                };
                if let Some(k) = klucz
                    && let Some(w) = nowe.get(&k)
                {
                    obj.insert("wartosc".to_owned(), w.clone());
                }
            }
        }
    }
    let nazwa = jarvo_rdzen::fundament::sciezka::nazwa_path(&f);
    let tmp = rodzic.join(format!(".{nazwa}.part"));
    let tresc = format!("{}\n", dumps(&data, false, false, Some(1)));
    fs::write(&tmp, tresc.as_bytes()).map_err(|e| wewn(e.to_string()))?;
    super::util::zamien(&tmp, &f).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        wewn(e.to_string())
    })?;
    schemat(&data)
}

pub fn zastap(tmp: &Path, cel: &Path) -> Result<(), String> {
    super::util::zamien(tmp, cel).map_err(|e| e.to_string())
}
