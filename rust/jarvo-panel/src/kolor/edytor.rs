//! `edytor.py` dla tras dźwięku, lektora, efektów, nagrania i pomiarów: czyste funkcje i polecenia zewnętrzne.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use jarvo_rdzen::fundament::json::{parsuj, prawdziwa, tekst_pythona};
use jarvo_rdzen::fundament::sciezka::{rodzic_pathlib, zlacz, zlacz_wiele};
use jarvo_rdzen::fundament::skrot::hex;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::system;
use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::py::{
    self, PJ, float_z_value, max_f64, min_f64, nazwa_pliku as nazwa_path, py_f, py_g, round_f64, round_int,
    stem_pythona,
};

pub(super) const DZWIEKI_DIR: &str = "dzwieki";
pub(super) const LEKTOR_DIR: &str = "lektor";
pub(super) const GLOSY: [&str; 8] = [
    "pl-PL-Matcha-Meski",
    "pl-PL-Matcha-Damski",
    "pl-PL-MarekNeural",
    "pl-PL-ZofiaNeural",
    "en-US-AndrewMultilingualNeural",
    "en-US-AvaMultilingualNeural",
    "de-DE-SeraphinaMultilingualNeural",
    "en-US-Paradee",
];
pub(super) const GLOSY_LOKALNE: [&str; 3] = ["pl-PL-Matcha-Meski", "pl-PL-Matcha-Damski", "en-US-Paradee"];
pub(super) const LEKTOR_MAX: usize = 3000;
pub(super) const MAX_DURATION: f64 = 3.0 * 3600.0;
pub(super) const GLOS: [&str; 3] = ["lekki", "sredni", "mocny"];
pub(super) const GLOS_ZAPAS: f64 = 1.0;
pub(super) const GLOS_OPOZNIENIE: f64 = 0.025;
pub(super) const GLOS_TLO: f64 = -50.0;
pub(super) const SZUM_OKNO: f64 = 0.05;
pub(super) const SZUM_MAX: f64 = 600.0;
pub(super) const KLUCZ_KROK: f64 = 0.05;
pub(super) const KLUCZ_CISZA: i64 = -100;
pub(super) const ROLA_VAD_S: f64 = 60.0;
pub(super) const ROLA_VAD_MOWA: f64 = 0.5;

static RMS_LOG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"lavfi\.astats\.Overall\.RMS_level=(-?\d+(?:\.\d+)?)").expect("wzorzec RMS_level")
});
static RMS_WYJSCIE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"RMS_level=(\S+)").expect("wzorzec wyjścia klucza"));



pub(super) enum BladDzwiek {
    Projekt(String),
    Wewnetrzny,
}

/// `edytor._even`: parzysta liczba od 2 w górę (zaokrąglenie Pythona do parzystej).
pub(super) fn even(n: f64) -> i64 {
    let mut i = round_int(n).unwrap_or(0);
    i -= i.rem_euclid(2);
    if i < 2 { 2 } else { i }
}

fn znak_alnum(z: char) -> bool {
    z == '_' || z == '-' || z.is_alphanumeric()
}

/// `edytor._nazwa_pliku`: `re.sub(r"[^\w-]+", "-", stem).strip("-_")[:limit] or "plik"`.
pub(super) fn nazwa_pliku(stem: &str, limit: usize) -> String {
    let mut s = String::new();
    let mut w_zakresie = false;
    for z in stem.chars() {
        if znak_alnum(z) {
            s.push(z);
            w_zakresie = false;
        } else if !w_zakresie {
            s.push('-');
            w_zakresie = true;
        }
    }
    let s = s.trim_matches(|z| z == '-' || z == '_');
    let obciete: String = s.chars().take(limit).collect();
    if obciete.is_empty() { "plik".to_owned() } else { obciete }
}

pub(super) fn dzwieki_katalog(root: Option<&Path>) -> Result<Map<String, Value>, ()> {
    let kat = match root {
        None => Map::new(),
        Some(root) => {
            let tekst = std::fs::read_to_string(root.join("katalog.json")).ok();
            match tekst {
                None => Map::new(),
                Some(t) => match py::parsuj_json_tekst(&t) {
                    None => Map::new(),
                    Some(Value::Object(m)) => m,
                    Some(_) => return Err(()),
                },
            }
        }
    };
    let mut out = Map::new();
    for (klucz, domyslna) in [
        ("kategorie", Value::Array(Vec::new())),
        ("role", Value::Object(Map::new())),
        ("dzwieki", Value::Array(Vec::new())),
    ] {
        let v = match kat.get(klucz) {
            Some(x) if prawdziwa(x) => x.clone(),
            _ => domyslna,
        };
        out.insert(klucz.to_owned(), v);
    }
    Ok(out)
}

pub(super) fn dzwiek_plik(root: Option<&Path>, id_: &str) -> Result<Option<(Value, PathBuf)>, ()> {
    let katalog = dzwieki_katalog(root)?;
    let lista = match katalog.get("dzwieki") {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::String(s)) => {
            // iterowanie napisu w Pythonie daje znaki, a `d.get` kończy się AttributeError
            if s.is_empty() {
                Vec::new()
            } else {
                return Err(());
            }
        }
        Some(Value::Object(o)) if o.is_empty() => Vec::new(),
        Some(Value::Object(_)) => return Err(()),
        Some(Value::Bool(false)) | Some(Value::Null) => Vec::new(),
        Some(Value::Bool(true)) | Some(Value::Number(_)) => return Err(()),
        None => Vec::new(),
        _ => return Err(()),
    };
    let mut znaleziony = None;
    for d in &lista {
        let Some(mapa) = d.as_object() else {
            return Err(());
        };
        if let Some(Value::String(s)) = mapa.get("id")
            && s == id_
        {
            znaleziony = Some(d.clone());
            break;
        }
    }
    let Some(w) = znaleziony else {
        return Ok(None);
    };
    let Some(root) = root else {
        return Ok(None);
    };
    let base = system::realpath(root.as_os_str()).map_err(|_| ())?;
    let base = system::pathlib(base.as_os_str());
    let plik_raw = match w.get("plik") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let p = system::realpath(base.join(plik_raw.as_str()).as_os_str()).map_err(|_| ())?;
    let p = system::pathlib(p.as_os_str());
    if p == base || !p.starts_with(&base) || !p.is_file() {
        return Ok(None);
    }
    Ok(Some((w, p)))
}

pub(super) fn dzwiek_do_filmu(root: Option<&Path>, id_: &str, film: &Path) -> Result<PathBuf, BladDzwiek> {
    let hit = dzwiek_plik(root, id_).map_err(|_| BladDzwiek::Wewnetrzny)?;
    let Some((_w, src)) = hit else {
        return Err(BladDzwiek::Projekt(format!(
            "Nie ma dźwięku „{id_}” w bibliotece."
        )));
    };
    let nazwa_src = nazwa_path(&src);
    let dest = zlacz_wiele(&rodzic_pathlib(film), &[DZWIEKI_DIR, nazwa_src.as_str()]);
    let kopiuj = match std::fs::metadata(&dest) {
        Ok(m) => {
            let src_meta = std::fs::metadata(&src).map_err(|_| BladDzwiek::Wewnetrzny)?;
            !dest.is_file() || m.len() != src_meta.len()
        }
        Err(_) => true,
    };
    if kopiuj {
        let rodzic = rodzic_pathlib(&dest);
        std::fs::create_dir_all(&rodzic).map_err(|_| BladDzwiek::Wewnetrzny)?;
        let tmp = zlacz(&rodzic, &format!(".{nazwa_src}.part"));
        let mut wejscie = std::fs::File::open(&src).map_err(|_| BladDzwiek::Wewnetrzny)?;
        let mut wyjscie = std::fs::File::create(&tmp).map_err(|_| BladDzwiek::Wewnetrzny)?;
        std::io::copy(&mut wejscie, &mut wyjscie).map_err(|_| BladDzwiek::Wewnetrzny)?;
        drop(wyjscie);
        drop(wejscie);
        przenosne::zamien(&tmp, &dest).map_err(|_| BladDzwiek::Wewnetrzny)?;
    }
    Ok(dest)
}

pub(super) fn wyodrebnij_cel(film: &Path, src: &Path) -> PathBuf {
    let stem = stem_pythona(src);
    let nazwa = format!("{}-dzwiek.m4a", nazwa_pliku(&stem, 40));
    zlacz_wiele(&rodzic_pathlib(film), &[DZWIEKI_DIR, nazwa.as_str()])
}

pub(super) fn wyodrebnij_cmd(src: &Path, dest: &Path, acodec: Option<&str>, ffmpeg: &OsStr) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        ffmpeg.to_owned(),
        "-nostdin".into(),
        "-hide_banner".into(),
        "-y".into(),
        "-i".into(),
        py::str_sciezki(src).into(),
        "-map".into(),
        "0:a:0".into(),
        "-vn".into(),
        "-sn".into(),
        "-dn".into(),
    ];
    if acodec == Some("aac") {
        args.push("-c:a".into());
        args.push("copy".into());
    } else {
        args.push("-c:a".into());
        args.push("aac".into());
        args.push("-b:a".into());
        args.push("192k".into());
    }
    args.push("-movflags".into());
    args.push("+faststart".into());
    args.push(py::str_sciezki(dest).into());
    args
}

pub(super) fn lektor_cel(film: &Path, tekst: &str, glos: &str, tempo: &str) -> PathBuf {
    let dane = format!("{glos}|{tempo}|{tekst}");
    let skrot = Sha256::digest(dane.as_bytes());
    let h = hex(&skrot[..4]);
    let nazwa = nazwa_pliku(&tekst.to_lowercase(), 24);
    let plik = format!("lektor-{nazwa}-{h}.mp3");
    zlacz_wiele(&rodzic_pathlib(film), &[LEKTOR_DIR, plik.as_str()])
}

pub(super) fn tempo_tts(v: Option<&PJ>) -> Result<String, ()> {
    let tekst = match v {
        Some(x) => x.py_str(),
        None => "None".to_owned(),
    };
    let t = system::py_strip(&tekst);
    let t = t.trim_end_matches('%');
    let t = if t.is_empty() { "0" } else { t };
    let n = match parsuj::<f64>(t) {
        None => 0,
        Some(x) if x.is_nan() => 0,
        Some(x) if x.is_infinite() => return Err(()),
        Some(x) => round_int(x).map_err(|_| ())?,
    };
    let m = if n < 50 { n } else { 50 };
    let n = if m > -50 { m } else { -50 };
    Ok(format!("{n:+}%"))
}

pub(super) fn nagranie_cel(film: &Path, now: f64) -> Result<PathBuf, ()> {
    use chrono::{Local, TimeZone};
    let secs = now.trunc() as i64;
    let dt = Local.timestamp_opt(secs, 0).single().ok_or(())?;
    let stempel = dt.format("%Y%m%d-%H%M%S").to_string();
    let plik = format!("nagranie-{stempel}.m4a");
    Ok(zlacz_wiele(
        &rodzic_pathlib(film),
        &[LEKTOR_DIR, plik.as_str()],
    ))
}

pub(super) fn nagranie_cmd(src: &Path, dest: &Path, ffmpeg: &OsStr) -> Vec<OsString> {
    vec![
        ffmpeg.to_owned(),
        "-nostdin".into(),
        "-hide_banner".into(),
        "-y".into(),
        "-i".into(),
        py::str_sciezki(src).into(),
        "-vn".into(),
        "-ac".into(),
        "1".into(),
        "-ar".into(),
        "48000".into(),
        "-c:a".into(),
        "aac".into(),
        "-b:a".into(),
        "128k".into(),
        "-movflags".into(),
        "+faststart".into(),
        py::str_sciezki(dest).into(),
    ]
}

pub(super) fn glos_norm(v: Option<&PJ>) -> Option<&'static str> {
    match v {
        Some(PJ::Str(s)) => match s.as_str() {
            "lekki" => Some("lekki"),
            "sredni" => Some("sredni"),
            "mocny" => Some("mocny"),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn glos_filter(poziom: Option<&str>, tlo: Option<f64>) -> Result<String, ()> {
    let Some(poziom) = poziom else {
        return Ok(String::new());
    };
    if !GLOS.contains(&poziom) {
        return Ok(String::new());
    }
    if poziom == "lekki" {
        return Ok("highpass=f=80,acompressor=threshold=-18dB:ratio=2:attack=5:release=80:makeup=1.4".to_owned());
    }
    let t = tlo.unwrap_or(GLOS_TLO);
    let nf = |o: f64| -> Result<i64, ()> {
        let r = round_int(t + o).map_err(|_| ())?;
        let m = if r < -20 { r } else { -20 };
        Ok(if m > -80 { m } else { -80 })
    };
    let prog = format!("{:.5}", 10f64.powf((t + 6.0) / 20.0));
    let c1 = "acompressor=threshold=-18dB:ratio=3:attack=5:release=80:makeup=2";
    if poziom == "sredni" {
        return Ok(format!(
            "highpass=f=80,deesser=i=0.4,afftdn=nr=20:nf={},agate=threshold={prog}:ratio=2:range=0.35:attack=5:release=250,{c1}",
            nf(6.0)?
        ));
    }
    Ok(format!(
        "highpass=f=80,deesser=i=0.4,afftdn=nr=25:nf={},agate=threshold={prog}:ratio=3:range=0.18:attack=5:release=250,{c1},deesser=i=0.6,acompressor=threshold=-24dB:ratio=4:attack=5:release=120:makeup=3,alimiter=limit=0.891251:level=disabled",
        nf(12.0)?
    ))
}

pub(super) fn glos_opoznienie(poziom: Option<&str>) -> f64 {
    if matches!(poziom, Some("sredni" | "mocny")) {
        GLOS_OPOZNIENIE
    } else {
        0.0
    }
}

pub(super) fn glos_auto(tlo: Option<f64>) -> &'static str {
    match tlo {
        None => "sredni",
        Some(t) if t <= -60.0 => "lekki",
        Some(t) if t > -42.0 => "mocny",
        Some(_) => "sredni",
    }
}

pub(super) fn szum_cmd(src: &Path, ffmpeg: &OsStr, a: f64, d: f64) -> Vec<OsString> {
    let n = round_int(48000.0 * SZUM_OKNO).unwrap_or(2400);
    let od = max_f64(0.0, a);
    let dl = min_f64(SZUM_MAX, max_f64(0.5, d));
    vec![
        ffmpeg.to_owned(),
        "-nostdin".into(),
        "-hide_banner".into(),
        "-nostats".into(),
        "-loglevel".into(),
        "info".into(),
        "-ss".into(),
        py_f(od).into(),
        "-t".into(),
        py_f(dl).into(),
        "-i".into(),
        py::str_sciezki(src).into(),
        "-vn".into(),
        "-map".into(),
        "0:a:0".into(),
        "-af".into(),
        format!(
            "aresample=48000,highpass=f=80,asetnsamples=n={n}:p=0,astats=metadata=1:reset=1:measure_perchannel=none:measure_overall=RMS_level,ametadata=print:key=lavfi.astats.Overall.RMS_level"
        )
        .into(),
        "-f".into(),
        "null".into(),
        "-".into(),
    ]
}

pub(super) fn szum_z_logu(log: &str) -> Result<Option<f64>, ()> {
    let mut v: Vec<f64> = Vec::new();
    for m in RMS_LOG_RE.captures_iter(log) {
        let tekst = m.get(1).map(|x| x.as_str()).unwrap_or("");
        let x = parsuj::<f64>(tekst).ok_or(())?;
        if x > -90.0 {
            v.push(x);
        }
    }
    v.sort_by(|a, b| a.total_cmp(b));
    if v.len() >= 10 {
        Ok(Some(round_f64(v[v.len() / 10], 1)))
    } else {
        Ok(None)
    }
}

pub(super) fn glos_wejscie(
    od: f64,
    dl: f64,
    poziom: Option<&str>,
    tlo: Option<f64>,
) -> Result<(Vec<OsString>, String), ()> {
    let z = min_f64(GLOS_ZAPAS, max_f64(0.0, od));
    let lat = glos_opoznienie(poziom);
    let wej: Vec<OsString> = vec![
        "-ss".into(),
        py_f(od - z).into(),
        "-t".into(),
        py_f(dl + z + lat + 0.05).into(),
    ];
    let ch = format!(
        "{},atrim=start={},asetpts=PTS-STARTPTS",
        glos_filter(poziom, tlo)?,
        py_f(z + lat)
    );
    Ok((wej, ch))
}

pub(super) fn glos_probka_cmd(
    src: &Path,
    a: f64,
    d: f64,
    poziom: Option<&str>,
    tlo: Option<f64>,
    out: &Path,
    ffmpeg: &OsStr,
) -> Result<Vec<OsString>, ()> {
    let (wej, ch) = glos_wejscie(a, d, poziom, tlo)?;
    let mut args: Vec<OsString> = vec![
        ffmpeg.to_owned(),
        "-nostdin".into(),
        "-hide_banner".into(),
        "-y".into(),
        "-loglevel".into(),
        "error".into(),
    ];
    args.extend(wej);
    let dodatkowe: Vec<OsString> = vec![
        "-i".into(),
        py::str_sciezki(src).into(),
        "-vn".into(),
        "-map".into(),
        "0:a:0".into(),
        "-af".into(),
        format!("asetpts=PTS-STARTPTS,{ch},atrim=duration={}", py_f(d)).into(),
        "-c:a".into(),
        "libmp3lame".into(),
        "-b:a".into(),
        "160k".into(),
        py::str_sciezki(out).into(),
    ];
    args.extend(dodatkowe);
    Ok(args)
}

pub(super) fn klucz_cmd(src: &Path, ffmpeg: &OsStr) -> Vec<OsString> {
    let n = round_int(16000.0 * KLUCZ_KROK).unwrap_or(800);
    vec![
        ffmpeg.to_owned(),
        "-nostdin".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-i".into(),
        py::str_sciezki(src).into(),
        "-vn".into(),
        "-map".into(),
        "0:a:0".into(),
        "-af".into(),
        format!(
            "aformat=channel_layouts=stereo,aresample=16000,highpass=f=120,lowpass=f=5000,pan=mono|c0=0.5*c0+0.5*c1,asetnsamples=n={n}:p=0,astats=metadata=1:reset=1:measure_perchannel=none:measure_overall=RMS_level,ametadata=print:key=lavfi.astats.Overall.RMS_level:file=-"
        )
        .into(),
        "-f".into(),
        "null".into(),
        "-".into(),
    ]
}

pub(super) fn klucz_z_wyjscia(tekst: &str) -> Result<Vec<i64>, ()> {
    let mut out = Vec::new();
    for m in RMS_WYJSCIE_RE.captures_iter(tekst) {
        let v = m.get(1).map(|x| x.as_str()).unwrap_or("");
        if v.contains("inf") || v.contains("nan") {
            out.push(KLUCZ_CISZA);
        } else {
            let f = parsuj::<f64>(v).ok_or(())?;
            let r = round_int(f).map_err(|_| ())?;
            out.push(if r > KLUCZ_CISZA { r } else { KLUCZ_CISZA });
        }
    }
    Ok(out)
}

pub(super) fn vad_cmd(src: &Path, od: f64, stt: &OsStr) -> Vec<OsString> {
    vec![
        stt.to_owned(),
        py::str_sciezki(src).into(),
        "--mowa".into(),
        "-".into(),
        "--od".into(),
        py_g(od).into(),
        "--do".into(),
        py_g(od + ROLA_VAD_S).into(),
    ]
}

pub(super) fn rola_z_vad(wynik: &Value) -> Result<&'static str, ()> {
    let f = match wynik.get("czesc") {
        Some(v) if prawdziwa(v) => float_z_value(v).map_err(|_| ())?,
        _ => 0.0,
    };
    Ok(if f >= ROLA_VAD_MOWA { "mowa" } else { "muzyka" })
}
