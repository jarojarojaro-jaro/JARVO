//! `lektor_linie.py`: polski lektor z listą linii (lemo-opuscar): synteza, przycięcie ciszy, czasy słów i kontrola wymowy.

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::blad::Rodzaj;
use jarvo_fundament::json as fjson;
use jarvo_fundament::przenosne::{Kodowanie, czytaj_tekst};
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, tekst_sciezki, zaokraglij, zaokraglij_do_int};
use crate::wideo_lib as wl;
use jarvo_fundament::wzor_py::wzor_py;

static SCHEMAT: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("schematy/lektor_linie.json")).expect("schemat lektor_linie.json")
});
static RE_NORM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"[^\w ]")).expect("wzorzec normalizacji lektora"));

fn blad_ff(e: Blad) -> BladSkryptu {
    match e {
        Blad::Komunikat {
            rodzaj: Rodzaj::Runtime,
            tekst,
        } => traceback("wideo_lib.FFError", tekst),
        inne => BladSkryptu::from(inne),
    }
}

fn norm(s: &str) -> Vec<String> {
    let t = s.to_lowercase().replace('-', " ");
    let oczyszczone = RE_NORM.replace_all(&t, "");
    system::py_split(&oczyszczone).map(str::to_owned).collect()
}

fn zapisz_tekst(p: &Path, tekst: &str) -> Result<(), BladSkryptu> {
    let dane: std::borrow::Cow<'_, str> = if cfg!(windows) {
        std::borrow::Cow::Owned(tekst.replace('\n', "\r\n"))
    } else {
        std::borrow::Cow::Borrowed(tekst)
    };
    fs::write(p, dane.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, p)))
}

fn tekst_ln(ln: &Value, klucz: &str) -> Result<String, BladSkryptu> {
    match ln {
        Value::Object(m) => match m.get(klucz) {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(inne) => Ok(fjson::tekst_pythona(inne)),
            None => Err(traceback("KeyError", system::repr_napisu(klucz))),
        },
        Value::Array(_) => Err(traceback(
            "TypeError",
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(traceback("TypeError", "string indices must be integers, not 'str'")),
        inne => Err(traceback(
            "TypeError",
            format!("'{}' object is not subscriptable", fjson::typ_pythona(inne)),
        )),
    }
}

fn liczba_f64_value(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let lines_path = pola
        .get("lines")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'lines'"))?
        .to_owned();
    let out_path = pola
        .get("out")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'out'"))?
        .to_owned();
    let glos = pola
        .get("glos")
        .and_then(Value::as_str)
        .unwrap_or(wl::DEFAULT_VOICE)
        .to_owned();
    let tempo = pola.get("tempo").and_then(Value::as_str).map(str::to_owned);
    let sprawdz = pola.get("sprawdz").and_then(Value::as_bool).unwrap_or(false);

    let tekst_plik = czytaj_tekst(Path::new(&lines_path), Kodowanie::Utf8, 10)?;
    let lines_val = parsuj_json(&tekst_plik)?;
    let lines = lines_val.as_array().ok_or_else(|| {
        traceback(
            "TypeError",
            format!(
                "'{}' object is not iterable",
                match &lines_val {
                    Value::Object(_) => "dict",
                    Value::String(_) => "str",
                    Value::Number(_) => "int",
                    Value::Bool(_) => "bool",
                    Value::Null => "NoneType",
                    Value::Array(_) => "list",
                }
            ),
        )
    })?;
    let out = Path::new(&out_path).to_path_buf();
    fs::create_dir_all(&out).map_err(|e| BladSkryptu::from(Blad::systemu(e, &out)))?;

    let mut items: Vec<Value> = Vec::with_capacity(lines.len());
    for ln in lines {
        let rate = match tempo.as_deref() {
            Some(t) if !t.is_empty() => t.to_owned(),
            _ => {
                let speed = match ln {
                    Value::Object(m) => match m.get("speed") {
                        Some(v) => fjson::float_json(v)?,
                        None => 1.0,
                    },
                    _ => 1.0,
                };
                let n = zaokraglij_do_int((speed - 1.0) * 100.0);
                format!("{n:+}%")
            }
        };
        let text = match ln {
            Value::Object(m) => match m.get("text") {
                Some(Value::String(s)) => s.clone(),
                Some(inne) => fjson::tekst_pythona(inne),
                None => return Err(traceback("KeyError", "'text'")),
            },
            _ => return Err(traceback("TypeError", "string indices must be integers, not 'str'")),
        };
        let voice = match ln {
            Value::Object(m) => match m.get("glos") {
                Some(Value::String(s)) => s.clone(),
                Some(inne) => fjson::tekst_pythona(inne),
                None => glos.clone(),
            },
            _ => glos.clone(),
        };
        let mut m = Map::new();
        m.insert("text".to_owned(), Value::String(text));
        m.insert("voice".to_owned(), Value::String(voice));
        m.insert("rate".to_owned(), Value::String(rate));
        items.push(Value::Object(m));
    }

    let speeches = wl::speak_many(&items, 4).map_err(BladSkryptu::from)?;
    let mut dur = Map::new();
    let mut words = Map::new();
    let mut bad: i64 = 0;
    for (ln, sp) in lines.iter().zip(speeches.iter()) {
        let id_val = match ln {
            Value::Object(m) => m.get("id").cloned().ok_or_else(|| traceback("KeyError", "'id'"))?,
            _ => return Err(traceback("TypeError", "string indices must be integers, not 'str'")),
        };
        let id = fjson::tekst_pythona(&id_val);
        let wav = out.join(format!("{id}.wav"));
        wl::run(
            &[
                "ffmpeg".to_owned(),
                "-y".to_owned(),
                "-i".to_owned(),
                tekst_sciezki(&sp.audio),
                "-af".to_owned(),
                "silenceremove=start_periods=1:start_threshold=-50dB:start_silence=0.03,areverse,silenceremove=start_periods=1:start_threshold=-50dB:start_silence=0.08,areverse".to_owned(),
                "-ar".to_owned(),
                "24000".to_owned(),
                "-ac".to_owned(),
                "1".to_owned(),
                tekst_sciezki(&wav),
            ],
            None,
            true,
        )
        .map_err(blad_ff)?;
        let d = zaokraglij(wl::duration(&wav).map_err(blad_ff)?, 3);
        dur.insert(id.clone(), liczba_f64_value(d));
        let lead = if let Some(w) = sp.words.first() {
            w.start - 0.03
        } else {
            0.0
        };
        let mut lista: Vec<Value> = Vec::with_capacity(sp.words.len());
        for w in &sp.words {
            let s = zaokraglij(0.0f64.max(w.start - lead), 3);
            let e = zaokraglij(0.0f64.max(w.end - lead), 3);
            lista.push(Value::Array(vec![
                Value::String(w.text.clone()),
                liczba_f64_value(s),
                liczba_f64_value(e),
            ]));
        }
        words.insert(id.clone(), Value::Array(lista));
        let mut status = String::new();
        if sprawdz {
            let got_lista = wl::transcribe_words(&wav).map_err(BladSkryptu::from)?;
            let got = got_lista.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
            let asr_val = match ln {
                Value::Object(m) => m.get("asr").cloned(),
                _ => None,
            };
            let asr_tekst = match asr_val {
                Some(Value::String(s)) => s,
                Some(inne) => fjson::tekst_pythona(&inne),
                None => tekst_ln(ln, "text")?,
            };
            let ok = norm(&got) == norm(&asr_tekst);
            if !ok {
                bad += 1;
            }
            status = format!("{} → {}", if ok { "OK  " } else { "DIFF" }, got);
        }
        let tekst = tekst_ln(ln, "text")?;
        println!("{} {} {} {}", id, edytor::py_float_str(d), tekst, status);
    }
    zapisz_tekst(
        &out.join("dur.json"),
        &fjson::dumps(&Value::Object(dur), true, false, Some(1)),
    )?;
    zapisz_tekst_ensure_false(&out.join("words.json"), &Value::Object(words))?;
    if sprawdz {
        println!("rozbieżności: {bad}");
    }
    Ok(if bad > 0 { 1 } else { 0 })
}

fn zapisz_tekst_ensure_false(p: &Path, v: &Value) -> Result<(), BladSkryptu> {
    zapisz_tekst(p, &fjson::dumps(v, false, false, Some(0)))
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
