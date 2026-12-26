//! Styk eksportu z analizą mowy `jarvo_wideo::edytor`: sprawdzenie danych z `jarvo-stt` i pliku `.mowa.json`.

use std::fs;
use std::path::Path;

use jarvo_wideo::edytor::{self, Dane, json_z_dane, speech_path};
use serde_json::Value;

use super::edytor::BladEdycji;
use super::util::{float_py, str_py};
use jarvo_fundament::wspolne::prawda;

fn slowa(words: &Value) -> Result<Vec<Dane>, BladEdycji> {
    let zle = |co: &str| BladEdycji::Wewnetrzny(co.to_owned());
    if !prawda(words) {
        return Ok(Vec::new());
    }
    let words = words.as_array().ok_or_else(|| zle("words"))?;
    words
        .iter()
        .map(|w| {
            let w = w.as_array().ok_or_else(|| zle("word"))?;
            if w.len() < 3 {
                return Err(zle("IndexError"));
            }
            let start = float_py(&w[0]).ok_or_else(|| zle("float"))?;
            let end = float_py(&w[1]).ok_or_else(|| zle("float"))?;
            Ok(Dane::List(vec![
                Dane::Float(start),
                Dane::Float(end),
                Dane::Str(str_py(Some(&w[2]))),
            ]))
        })
        .collect()
}

/// Dane mowy filmu (słowa, cisze, wtrącenia, linie napisów, plan cięcia) ze słów i zmierzonych cisz.
pub(crate) fn speech_data(words: &Value, duration: &Value, cisze: &[Vec<f64>], fps: f64) -> Result<Value, BladEdycji> {
    let words = slowa(words)?;
    let dur = if prawda(duration) {
        Some(float_py(duration).ok_or_else(|| BladEdycji::Wewnetrzny("duration".to_owned()))?)
    } else {
        None
    };
    let cisze: Vec<Dane> = cisze
        .iter()
        .map(|s| Dane::List(s.iter().copied().map(Dane::Float).collect()))
        .collect();
    let mut out = json_z_dane(&edytor::speech_data(&words, &[], dur, Some(&cisze), fps, &[]));
    // długość w odpowiedzi zostaje taka, jaka przyszła z ffprobe albo z pliku
    out["duration"] = duration.clone();
    Ok(out)
}

pub(crate) fn mowa_v2(data: &Value, cisze: &[Vec<f64>]) -> Result<Value, BladEdycji> {
    speech_data(&data["words"], &data["duration"], cisze, 24.0)
}

pub(crate) fn mowa_z_pliku(src: &Path) -> Option<Value> {
    let tekst = fs::read_to_string(speech_path(src)).ok()?;
    serde_json::from_str(&tekst).ok().filter(|v: &Value| !v.is_null())
}
