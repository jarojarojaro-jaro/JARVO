//! Czysty głos, pomiar tła i ściszanie muzyki pod mową z `hq/plugin/edytor.py` (`glos_*`, `szum_*`,
//! `sciszanie_*`, `rola_audio`).

use jarvo_wideo::edytor::{GLOS, SZUM_MAX, glos_opoznienie};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::edytor::Projekt;
use super::util::{f_liczba, num_val, py_round, str_py};

const SCISZANIE_DB: f64 = 14.0;
const SCISZANIE_ZAKRES: (f64, f64) = (6.0, 24.0);
const SCISZANIE_WYPRZEDZENIE: f64 = 0.3;
const SCISZANIE_KLUCZ: &str = "highpass=f=120,lowpass=f=5000";
const SCISZANIE_KOMPRESOR: &str = "sidechaincompress=threshold=0.006:ratio=20:attack=400:release=1500:knee=2";
const ROLE_AUDIO: [&str; 3] = ["muzyka", "mowa", "efekt"];
const MUZYKA_MIN: f64 = 10.0;

static ROLA_EFEKT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)efekt|sfx|whoosh").expect("wzorzec roli efektu"));
static ROLA_MOWA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(^|[^a-ząćęłńóśźż])(lektor|nagranie|glos|głos|voice|mowa)|-dzwiek$").expect("wzorzec roli mowy")
});
static ROLA_MUZYKA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)muzyk|music|podklad|podkład|soundtrack").expect("wzorzec roli muzyki"));

pub fn glos_norm(raw: Option<&Value>) -> Option<String> {
    match raw {
        Some(Value::String(s)) if GLOS.contains(&s.as_str()) => Some(s.clone()),
        _ => None,
    }
}

/// `szum_zakresy(p)`: (ścieżka, klucz tekstowy, od, długość) źródeł z głosem średnim/mocnym, w kolejności wystąpień.
pub fn szum_zakresy(p: &Projekt) -> Vec<(PathBuf, String, f64, f64)> {
    let mut zak: Vec<(String, PathBuf, [f64; 2])> = Vec::new();
    let mut dodaj = |src: &Path, in_: f64, out: f64| {
        let klucz = jarvo_fundament::sciezka::tekst_sciezki(src);
        if let Some(i) = zak.iter().position(|(k, _, _)| k == &klucz) {
            zak[i].2[0] = zak[i].2[0].min(in_);
            zak[i].2[1] = zak[i].2[1].max(out);
        } else {
            zak.push((klucz, src.to_path_buf(), [in_, out]));
        }
    };
    for x in &p.clips {
        if glos_opoznienie(x.voice.as_deref()) != 0.0 {
            dodaj(&x.src, x.in_, x.out);
        }
    }
    for x in &p.audio {
        if glos_opoznienie(x.voice.as_deref()) != 0.0 {
            dodaj(&x.src, x.in_, x.out);
        }
    }
    drop(dodaj);
    zak.into_iter()
        .map(|(klucz, src, z)| {
            let a = (z[0] - 30.0).max(0.0);
            let b = SZUM_MAX.min(z[1] - a + 30.0);
            (src, klucz, a, b)
        })
        .collect()
}

fn rola_z_nazwy(m: &Value, path: &Path) -> Option<&'static str> {
    let label = match m.get("label") {
        Some(v) if super::util::prawda(v) => str_py(Some(v)),
        _ => String::new(),
    };
    let nazwa = jarvo_fundament::system::py_strip(&format!("{label} {}", super::util::stem_py(path))).to_owned();
    if ROLA_EFEKT.is_match(&nazwa) {
        return Some("efekt");
    }
    let rodzic = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if rodzic == "lektor" || ROLA_MOWA.is_match(&nazwa) {
        return Some("mowa");
    }
    if ROLA_MUZYKA.is_match(&nazwa) {
        return Some("muzyka");
    }
    None
}

pub fn rola_audio(m: &Value, path: &Path, d: f64) -> String {
    if let Some(Value::String(r)) = m.get("rola")
        && ROLE_AUDIO.contains(&r.as_str())
    {
        return r.clone();
    }
    if m.get("voice").is_some_and(super::util::prawda) {
        return "mowa".to_owned();
    }
    if let Some(r) = rola_z_nazwy(m, path) {
        return r.to_owned();
    }
    if crate::media::media_kind(path) == Some("video") {
        return "mowa".to_owned();
    }
    if d >= MUZYKA_MIN {
        "muzyka".to_owned()
    } else {
        "efekt".to_owned()
    }
}

pub fn sciszanie_norm(raw: Option<&Value>) -> Option<f64> {
    let pusta = serde_json::Map::new();
    let raw = raw.and_then(Value::as_object).unwrap_or(&pusta);
    if matches!(raw.get("wlacz"), Some(Value::Bool(false))) {
        return None;
    }
    Some(py_round(
        num_val(raw.get("db"), SCISZANIE_ZAKRES.0, SCISZANIE_ZAKRES.1, SCISZANIE_DB),
        1,
    ))
}

pub fn sciszanie_graf(p: &Projekt, mowa_klipow: bool) -> Option<(Vec<String>, Vec<String>)> {
    p.sciszanie?;
    let role: Vec<String> = p.audio.iter().map(|m| m.rola.clone()).collect();
    let mut mowa: Vec<String> = Vec::new();
    if mowa_klipow {
        mowa.push("ac".to_owned());
    }
    for (k, r) in role.iter().enumerate() {
        if r == "mowa" {
            mowa.push(format!("m{k}"));
        }
    }
    if !role.iter().any(|r| r == "muzyka") || mowa.is_empty() {
        return None;
    }
    Some((role, mowa))
}

pub fn sciszanie_miks(graph: &mut Vec<String>, role: &[String], mowa: &[String], db: f64) -> Vec<String> {
    let g = 10f64.powf(-db / 20.0);
    let mut wejscia: Vec<String> = Vec::new();
    let mut klucz: Vec<String> = Vec::new();
    let mut etykiety: Vec<String> = vec!["ac".to_owned()];
    for k in 0..role.len() {
        etykiety.push(format!("m{k}"));
    }
    for lab in &etykiety {
        let r = if lab == "ac" {
            "mowa"
        } else {
            role[lab[1..].parse::<usize>().unwrap_or(0)].as_str()
        };
        if mowa.iter().any(|x| x == lab) {
            graph.push(format!("[{lab}]asplit[{lab}g][{lab}k]"));
            wejscia.push(format!("[{lab}g]"));
            klucz.push(format!("[{lab}k]"));
        } else if r != "muzyka" {
            wejscia.push(format!("[{lab}]"));
        }
    }
    let mut muz: Vec<String> = Vec::new();
    for (k, r) in role.iter().enumerate() {
        if r == "muzyka" {
            muz.push(format!("[m{k}]"));
        }
    }
    graph.push(format!(
        "{}amix=inputs={}:duration=longest:normalize=0,{SCISZANIE_KLUCZ},atrim=start={},asetpts=PTS-STARTPTS,apad,asplit[sk1][sk2]",
        klucz.join(""),
        klucz.len(),
        f_liczba(SCISZANIE_WYPRZEDZENIE)
    ));
    graph.push(format!(
        "{}amix=inputs={}:duration=longest:normalize=0,asplit[smd][sms]",
        muz.join(""),
        muz.len()
    ));
    graph.push(format!(
        "[sms][sk1]{SCISZANIE_KOMPRESOR}[sc1];[sc1][sk2]{SCISZANIE_KOMPRESOR}[sc2]"
    ));
    graph.push(format!(
        "[smd]volume={}[smg];[sc2]volume={}[smc]",
        f_liczba(g),
        f_liczba(1.0 - g)
    ));
    let mut out = wejscia;
    out.push("[smg]".to_owned());
    out.push("[smc]".to_owned());
    out
}
