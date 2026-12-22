//! Czysty głos, pomiar tła i ściszanie muzyki pod mową z `hq/plugin/edytor.py` (`glos_*`, `szum_*`,
//! `sciszanie_*`, `rola_audio`).

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::edytor::Projekt;
use super::util::{f_liczba, num_val, py_round, py_round_int, str_py};

const GLOS: [&str; 3] = ["lekki", "sredni", "mocny"];
const GLOS_ZAPAS: f64 = 1.0;
const GLOS_OPOZNIENIE: f64 = 0.025;
const GLOS_TLO: f64 = -50.0;
const SZUM_OKNO: f64 = 0.05;
const SZUM_MAX: f64 = 600.0;
const SCISZANIE_DB: f64 = 14.0;
const SCISZANIE_ZAKRES: (f64, f64) = (6.0, 24.0);
const SCISZANIE_WYPRZEDZENIE: f64 = 0.3;
const SCISZANIE_KLUCZ: &str = "highpass=f=120,lowpass=f=5000";
const SCISZANIE_KOMPRESOR: &str =
    "sidechaincompress=threshold=0.006:ratio=20:attack=400:release=1500:knee=2";
const ROLE_AUDIO: [&str; 3] = ["muzyka", "mowa", "efekt"];
const MUZYKA_MIN: f64 = 10.0;

static ROLA_EFEKT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)efekt|sfx|whoosh").expect("wzorzec roli efektu"));
static ROLA_MOWA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(^|[^a-ząćęłńóśźż])(lektor|nagranie|glos|głos|voice|mowa)|-dzwiek$")
        .expect("wzorzec roli mowy")
});
static ROLA_MUZYKA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)muzyk|music|podklad|podkład|soundtrack").expect("wzorzec roli muzyki")
});

pub fn glos_norm(raw: Option<&Value>) -> Option<String> {
    match raw {
        Some(Value::String(s)) if GLOS.contains(&s.as_str()) => Some(s.clone()),
        _ => None,
    }
}

pub fn glos_opoznienie(poziom: Option<&str>) -> f64 {
    match poziom {
        Some("sredni" | "mocny") => GLOS_OPOZNIENIE,
        _ => 0.0,
    }
}

pub fn glos_auto(tlo: Option<f64>) -> &'static str {
    match tlo {
        None => "sredni",
        Some(t) if t <= -60.0 => "lekki",
        Some(t) if t > -42.0 => "mocny",
        _ => "sredni",
    }
}

pub fn glos_filter(poziom: Option<&str>, tlo: Option<f64>) -> String {
    let Some(poziom) = poziom else {
        return String::new();
    };
    if !GLOS.contains(&poziom) {
        return String::new();
    }
    if poziom == "lekki" {
        return "highpass=f=80,acompressor=threshold=-18dB:ratio=2:attack=5:release=80:makeup=1.4"
            .to_owned();
    }
    let t = tlo.unwrap_or(GLOS_TLO);
    let nf = |o: f64| -> i64 {
        let v = py_round_int(t + o);
        v.clamp(-80, -20)
    };
    let prog = format!("{:.5}", 10f64.powf((t + 6.0) / 20.0));
    let c1 = "acompressor=threshold=-18dB:ratio=3:attack=5:release=80:makeup=2";
    if poziom == "sredni" {
        format!(
            "highpass=f=80,deesser=i=0.4,afftdn=nr=20:nf={},agate=threshold={prog}:ratio=2:range=0.35:attack=5:release=250,{c1}",
            nf(6.0)
        )
    } else {
        format!(
            "highpass=f=80,deesser=i=0.4,afftdn=nr=25:nf={},agate=threshold={prog}:ratio=3:range=0.18:attack=5:release=250,{c1},deesser=i=0.6,acompressor=threshold=-24dB:ratio=4:attack=5:release=120:makeup=3,alimiter=limit=0.891251:level=disabled",
            nf(12.0)
        )
    }
}

pub fn szum_cmd(src: &Path, ffmpeg: &str, a: f64, d: f64) -> Vec<String> {
    let n = py_round_int(48000.0 * SZUM_OKNO);
    vec![
        ffmpeg.to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-nostats".to_owned(),
        "-loglevel".to_owned(),
        "info".to_owned(),
        "-ss".to_owned(),
        f_liczba(a.max(0.0)),
        "-t".to_owned(),
        f_liczba(SZUM_MAX.min(d.max(0.5))),
        "-i".to_owned(),
        jarvo_rdzen::fundament::sciezka::tekst_sciezki(src),
        "-vn".to_owned(),
        "-map".to_owned(),
        "0:a:0".to_owned(),
        "-af".to_owned(),
        format!(
            "aresample=48000,highpass=f=80,asetnsamples=n={n}:p=0,astats=metadata=1:reset=1:measure_perchannel=none:measure_overall=RMS_level,ametadata=print:key=lavfi.astats.Overall.RMS_level"
        ),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ]
}

static SZUM_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"lavfi\.astats\.Overall\.RMS_level=(-?\d+(?:\.\d+)?)").expect("wzorzec szumu")
});

pub fn szum_z_logu(log: &str) -> Option<f64> {
    let mut v: Vec<f64> = SZUM_RE
        .captures_iter(log)
        .filter_map(|c| c.get(1).and_then(|m| m.as_str().parse::<f64>().ok()))
        .filter(|x| *x > -90.0)
        .collect();
    if v.len() < 10 {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(py_round(v[v.len() / 10], 1))
}

/// `szum_zakresy(p)`: (ścieżka, klucz tekstowy, od, długość) źródeł z głosem średnim/mocnym, w kolejności wystąpień.
pub fn szum_zakresy(p: &Projekt) -> Vec<(PathBuf, String, f64, f64)> {
    let mut zak: Vec<(String, PathBuf, [f64; 2])> = Vec::new();
    let mut dodaj = |src: &Path, in_: f64, out: f64| {
        let klucz = jarvo_rdzen::fundament::sciezka::tekst_sciezki(src);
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

pub fn glos_wejscie(
    od: f64,
    dl: f64,
    poziom: Option<&str>,
    tlo: Option<f64>,
) -> (Vec<String>, String) {
    let z = GLOS_ZAPAS.min(od.max(0.0));
    let lat = glos_opoznienie(poziom);
    let wej = vec![
        "-ss".to_owned(),
        f_liczba(od - z),
        "-t".to_owned(),
        f_liczba(dl + z + lat + 0.05),
    ];
    let filtr = format!(
        "{},atrim=start={},asetpts=PTS-STARTPTS",
        glos_filter(poziom, tlo),
        f_liczba(z + lat)
    );
    (wej, filtr)
}

fn rola_z_nazwy(m: &Value, path: &Path) -> Option<&'static str> {
    let label = match m.get("label") {
        Some(v) if super::util::prawda(v) => str_py(Some(v)),
        _ => String::new(),
    };
    let nazwa = jarvo_rdzen::system::py_strip(&format!("{label} {}", super::util::stem_py(path))).to_owned();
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

pub fn rola_niepewna(m: &Value, path: &Path, d: f64) -> bool {
    let ma_role = matches!(m.get("rola"), Some(Value::String(r)) if ROLE_AUDIO.contains(&r.as_str()));
    let ma_voice = m.get("voice").is_some_and(super::util::prawda);
    !ma_role
        && !ma_voice
        && rola_z_nazwy(m, path).is_none()
        && crate::media::media_kind(path) != Some("video")
        && d >= MUZYKA_MIN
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

pub fn sciszanie_miks(
    graph: &mut Vec<String>,
    role: &[String],
    mowa: &[String],
    db: f64,
) -> Vec<String> {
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
