//! Natywne wejście `cad.py`: warsztat 3D floty (build123d → STEP, STL, GLB, 3MF + raport, podgląd PNG i film MP4).
//!
//! Argumenty parsuje `jarvo_argumenty::parsuj_skrypt`, wspólne ścieżki, JSON, procesy i instalację przy pierwszym
//! użyciu bierze `jarvo_rdzen` (w tym `przy_uzyciu`, `chrome`, `fundament`). Skrypt modelu uruchamia bieżąca binarka
//! jako `skrypt cad_model`, a sam styk biblioteki CAD (build123d) jest w `cad_model_biblioteka.py`.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Number, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad as BladR;
use jarvo_logika_instalacji::chrome;
use jarvo_fundament::json::{dumps, prawdziwa, repr_float, tekst_pythona, wczytaj_json};
use jarvo_fundament::proces;
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_fundament::tekst::linie as podziel_linie;
use jarvo_fundament::{Prawa, usun_drzewo};
use jarvo_logika_instalacji::instalator;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_fundament::przenosne;
use jarvo_logika_instalacji::przy_uzyciu;
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;
use jarvo_logika_instalacji::venvy;

const FORMATY: [&str; 4] = ["step", "stl", "glb", "3mf"];
const MATERIALY: [(&str, f64); 9] = [
    ("pla", 1.24),
    ("petg", 1.27),
    ("abs", 1.04),
    ("asa", 1.07),
    ("tpu", 1.21),
    ("nylon", 1.14),
    ("aluminium", 2.70),
    ("stal", 7.85),
    ("drewno", 0.60),
];
const WYBORY_MATERIALU: [&str; 9] = [
    "abs", "aluminium", "asa", "drewno", "nylon", "petg", "pla", "stal", "tpu",
];
const OPIS_CLI: &str = r##"Warsztat 3D floty: model z kodu build123d → STEP, STL, GLB, 3MF + raport, podgląd PNG i film obrotu.

    python3 cad.py zbuduj model.py -o out/ [--nazwa czesc] [--formaty step,stl,glb,3mf] [--dokladnosc 0.05]
                          [--material pla|petg|abs|asa|tpu|nylon|aluminium|stal|drewno | --gestosc 1.24]
                          [--podglad] [--mimo-bledow] [--limit 300] [--json]
    python3 cad.py podglad czesc.glb -o czesc.png [--rozmiar 1600x1200] [--kat 35] [--wysokosc 25] [--kolor "#9AA4B2"]
                           [--tlo "#F4F4F2" | --przezroczyste] [--siatka] [--bez-krawedzi] [--skala 1]
    python3 cad.py obrot czesc.glb -o obrot.mp4 [--sekundy 6] [--fps 30] [--rozmiar 1080x1080] [opcje jak w podglad]
    python3 cad.py stan [--json]
    python3 cad.py zainstaluj [--json]      # instalacja natywna: silnik CAD teraz, zamiast przy pierwszym `zbuduj`

Silnik: build123d (Apache-2.0) na OpenCascade (cadquery-ocp, LGPL-2.1) w osobnym venvie: w obrazie /opt/jarvo/venvs/cad,
w instalacji natywnej venv `cad` z manifestu (vendor/natywne.yaml, `kiedy: przy-uzyciu`: pierwsze `zbuduj` instaluje
go przez jarvo/przy_uzyciu.py z locka z sumami, ok. 215 MB pobrania), albo JARVO_CAD_PYTHON. Skrypt modelu przypisuje
gotowy kształt do zmiennej `wynik`, wymiary w milimetrach. Budowa idzie bez sieci (cad_model.py blokuje gniazda).
Podgląd i film: Three.js (MIT) na stronie cad_podglad.html, WebGL na CPU przez SwiftShader, film sklejany ffmpeg.
Paczki three i playwright-core to narzędzia npm floty z infra/node/package-lock.json: w obrazie /opt/jarvo/node,
natywnie `<program>/node-floty/<skrót locka>` z instalacji (NODE_PATH, wpis `node-floty` w narzedzia.json). Podgląd
robi cad_render.cjs (Node z three i playwright-core) w Chromium z obrazu albo w Google Chrome z systemu
(CHROME_PATH, jarvo/chrome.py).
"##;

static RE_KOLOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A#[0-9a-fA-F]{6}\z").expect("wzorzec koloru"));
static RE_NAZWA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9][A-Za-z0-9_.-]{0,79}\z").expect("wzorzec nazwy"));
static RE_ROZMIAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(\d{2,4})x(\d{2,4})\z").expect("wzorzec rozmiaru"));

#[derive(Debug)]
pub(crate) enum BladSkryptu {
    /// Wyjątek `Blad` z oryginału: `✗ ...` na stderr i kod 2.
    Blad(String),
    /// Inny wyjątek Pythona: ślad stosu na stderr i kod 1.
    Inny { typ: String, tekst: String },
}

impl BladSkryptu {
    pub(crate) fn blad(tekst: impl Into<String>) -> Self {
        BladSkryptu::Blad(tekst.into())
    }

    pub(crate) fn inny(typ: impl Into<String>, tekst: impl Into<String>) -> Self {
        BladSkryptu::Inny {
            typ: typ.into(),
            tekst: tekst.into(),
        }
    }
}

impl std::fmt::Display for BladSkryptu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BladSkryptu::Blad(tekst) => f.write_str(tekst),
            BladSkryptu::Inny { typ, tekst } => write!(f, "{typ}: {tekst}"),
        }
    }
}

impl From<BladR> for BladSkryptu {
    fn from(blad: BladR) -> Self {
        BladSkryptu::inny(nazwa_wyjatku_rdzenia(&blad), blad.to_string())
    }
}

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn zapisz_jak_write_text(cel: &Path, tekst: &str) -> Result<(), BladSkryptu> {
    let cel = system::pathlib(cel.as_os_str());
    let tekst = if cfg!(windows) {
        tekst.replace('\n', "\r\n")
    } else {
        tekst.to_owned()
    };
    let mut plik = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&cel)
        .map_err(|e| {
            let b = BladR::systemu(e, &cel);
            BladSkryptu::inny(nazwa_wyjatku_rdzenia(&b), b.to_string())
        })?;
    plik.write_all(tekst.as_bytes()).map_err(|e| {
        let b = BladR::bez_sciezki(e);
        BladSkryptu::inny(nazwa_wyjatku_rdzenia(&b), b.to_string())
    })?;
    plik.flush().map_err(|e| {
        let b = BladR::bez_sciezki(e);
        BladSkryptu::inny(nazwa_wyjatku_rdzenia(&b), b.to_string())
    })
}

fn as_posix(p: &Path) -> String {
    let tekst = tekst_sciezki(p);
    if cfg!(windows) { tekst.replace('\\', "/") } else { tekst }
}

fn zrealizuj(p: &Path) -> PathBuf {
    system::realpath(p.as_os_str())
        .map(|r| system::pathlib(r.as_os_str()))
        .unwrap_or_else(|_| system::pathlib(p.as_os_str()))
}

fn sciezka_z(tekst: &str) -> PathBuf {
    system::pathlib(OsStr::new(tekst))
}

fn rozwiaz(p: &Path) -> PathBuf {
    zrealizuj(p)
}

fn sufiks(p: &Path) -> String {
    let nazwa = nazwa_path(p);
    let bez = nazwa.trim_start_matches('.');
    match bez.rfind('.') {
        Some(i) => bez[i..].to_owned(),
        None => String::new(),
    }
}

fn stem(p: &Path) -> String {
    let nazwa = nazwa_path(p);
    match nazwa.rfind('.') {
        Some(i) if !nazwa[..i].trim_start_matches('.').is_empty() => nazwa[..i].to_owned(),
        _ => nazwa,
    }
}

fn ostatnie_znaki(tekst: &str, n: usize) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let start = znaki.len().saturating_sub(n);
    znaki[start..].iter().collect()
}

fn format_g(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf" } else { "inf" }.to_owned();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.to_owned();
    }
    let sci = format!("{x:.5e}");
    let (mant, exp_str) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let exp: i32 = exp_str.parse().unwrap_or(0);
    if !(-4..6).contains(&exp) {
        let mut m = mant.to_owned();
        if m.contains('.') {
            while m.ends_with('0') {
                m.pop();
            }
            if m.ends_with('.') {
                m.pop();
            }
        }
        let znak = if exp < 0 { '-' } else { '+' };
        let a = exp.abs();
        if a < 10 {
            format!("{m}e{znak}0{a}")
        } else {
            format!("{m}e{znak}{a}")
        }
    } else {
        let miejsca = (5 - exp).max(0) as usize;
        let mut s = format!("{x:.miejsca$}");
        if s.contains('.') {
            while s.ends_with('0') {
                s.pop();
            }
            if s.ends_with('.') {
                s.pop();
            }
        }
        s
    }
}

fn jako_f64(v: &Value) -> Result<f64, BladSkryptu> {
    match v {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| BladSkryptu::inny("OverflowError", "int too large to convert to float")),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        _ => Err(BladSkryptu::inny(
            "TypeError",
            format!("must be real number, not {}", jarvo_fundament::json::typ_pythona(v)),
        )),
    }
}

fn opcjonalny_tekst<'a>(pola: &'a Map<String, Value>, klucz: &str) -> Option<&'a str> {
    match pola.get(klucz) {
        Some(Value::String(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn flag(pola: &Map<String, Value>, klucz: &str) -> bool {
    pola.get(klucz).map(prawdziwa).unwrap_or(false)
}

fn material(klucz: &str) -> Option<f64> {
    MATERIALY
        .iter()
        .find(|(nazwa, _)| *nazwa == klucz)
        .map(|(_, gestosc)| *gestosc)
}

fn formaty(s: &str) -> Result<Vec<String>, BladSkryptu> {
    let mut lista: Vec<String> = Vec::new();
    for x in s.split(',') {
        let f = system::py_strip(x).to_lowercase();
        if !f.is_empty() {
            lista.push(f);
        }
    }
    let zle: Vec<String> = lista
        .iter()
        .filter(|f| !FORMATY.contains(&f.as_str()))
        .cloned()
        .collect();
    if !zle.is_empty() || lista.is_empty() {
        let zle_tekst = if zle.is_empty() { "pusto".to_owned() } else { zle.join(", ") };
        return Err(BladSkryptu::blad(format!(
            "formaty: {zle_tekst}; dostępne: {}",
            FORMATY.join(", ")
        )));
    }
    let mut wynik: Vec<String> = Vec::new();
    for f in lista {
        if !wynik_contains(&wynik, &f) {
            wynik.push(f);
        }
    }
    Ok(wynik)
}

fn wynik_contains(lista: &[String], f: &str) -> bool {
    lista.iter().any(|x| x == f)
}

fn nazwa_pliku(s: &str) -> Result<String, BladSkryptu> {
    if !RE_NAZWA.is_match(s) || s.ends_with('.') {
        return Err(BladSkryptu::blad(format!(
            "nazwa {}: litery łacińskie, cyfry, _ . - (bez spacji i ukośników)",
            system::repr_napisu(s)
        )));
    }
    Ok(s.to_owned())
}

fn parsuj_cyfry(s: &str) -> Option<i64> {
    let mut wynik: i64 = 0;
    let mut jakakolwiek = false;
    for z in s.chars() {
        let cyfra = jarvo_fundament::json::wartosc_cyfry(z)?;
        wynik = wynik * 10 + i64::from(cyfra);
        jakakolwiek = true;
    }
    jakakolwiek.then_some(wynik)
}

fn rozmiar(s: &str) -> Result<(i64, i64), BladSkryptu> {
    let t = system::py_strip(s).to_lowercase();
    let caps = RE_ROZMIAR.captures(&t);
    let (w, h) = match caps {
        Some(c) => {
            let w = parsuj_cyfry(c.get(1).map(|m| m.as_str()).unwrap_or(""));
            let h = parsuj_cyfry(c.get(2).map(|m| m.as_str()).unwrap_or(""));
            match (w, h) {
                (Some(w), Some(h)) if (64..=4096).contains(&w) && (64..=4096).contains(&h) => (w, h),
                _ => {
                    return Err(BladSkryptu::blad(format!(
                        "rozmiar {}: SZERxWYS od 64 do 4096, np. 1600x1200",
                        system::repr_napisu(s)
                    )));
                }
            }
        }
        None => {
            return Err(BladSkryptu::blad(format!(
                "rozmiar {}: SZERxWYS od 64 do 4096, np. 1600x1200",
                system::repr_napisu(s)
            )));
        }
    };
    Ok((w, h))
}

fn kolor(s: Option<&str>, nazwa: &str) -> Result<Option<String>, BladSkryptu> {
    let Some(s) = s else { return Ok(None) };
    if !RE_KOLOR.is_match(s) {
        return Err(BladSkryptu::blad(format!(
            "{nazwa} {}: kolor jako #RRGGBB",
            system::repr_napisu(s)
        )));
    }
    Ok(Some(s.to_uppercase()))
}

fn zadanie_modelu(pola: &Map<String, Value>) -> Result<Value, BladSkryptu> {
    let model_arg = pola.get("model").and_then(Value::as_str).unwrap_or("");
    let model = sciezka_z(model_arg);
    if !model.is_file() || sufiks(&model) != ".py" {
        return Err(BladSkryptu::blad(format!(
            "{}: potrzebny skrypt modelu .py",
            tekst_sciezki(&model)
        )));
    }
    let gestosc_val = match pola.get("gestosc") {
        Some(v) if !v.is_null() => v.clone(),
        _ => {
            let mat = pola.get("material").and_then(Value::as_str).unwrap_or("pla");
            let g = material(mat)
                .ok_or_else(|| BladSkryptu::inny("KeyError", system::repr_napisu(mat)))?;
            json!(g)
        }
    };
    let gestosc = jako_f64(&gestosc_val)?;
    if !(0.05..=25.0).contains(&gestosc) {
        return Err(BladSkryptu::blad(format!(
            "gęstość {} g/cm³ poza zakresem 0,05–25",
            repr_float(gestosc)
        )));
    }
    let dokladnosc_val = pola.get("dokladnosc").cloned().unwrap_or(json!(0.05));
    let dokladnosc = jako_f64(&dokladnosc_val)?;
    if !(0.001..=5.0).contains(&dokladnosc) {
        return Err(BladSkryptu::blad(
            "dokładność siatki 0,001–5 mm (mniej = gładziej i większy plik)",
        ));
    }
    let nazwa_arg = pola.get("nazwa").and_then(Value::as_str).unwrap_or("");
    let nazwa_baza = if !nazwa_arg.is_empty() {
        nazwa_arg.to_owned()
    } else {
        stem(&model)
    };
    let nazwa = nazwa_pliku(&nazwa_baza)?;
    let formaty_val = formaty(pola.get("formaty").and_then(Value::as_str).unwrap_or("step,stl,glb,3mf"))?;
    let out_arg = pola.get("out").and_then(Value::as_str).unwrap_or("");
    let model_abs = rozwiaz(&model);
    let out_abs = rozwiaz(&sciezka_z(out_arg));
    let material_val = if matches!(pola.get("gestosc"), Some(v) if !v.is_null()) {
        Value::Null
    } else {
        pola.get("material").cloned().unwrap_or(json!("pla"))
    };
    let mut zad = Map::new();
    zad.insert("model".to_owned(), Value::String(tekst_sciezki(&model_abs)));
    zad.insert("out".to_owned(), Value::String(tekst_sciezki(&out_abs)));
    zad.insert("nazwa".to_owned(), Value::String(nazwa));
    zad.insert(
        "formaty".to_owned(),
        Value::Array(formaty_val.into_iter().map(Value::String).collect()),
    );
    zad.insert("dokladnosc".to_owned(), dokladnosc_val);
    zad.insert("katowa".to_owned(), json!(0.2));
    zad.insert("gestosc".to_owned(), gestosc_val);
    zad.insert("material".to_owned(), material_val);
    zad.insert("mimo_bledow".to_owned(), Value::Bool(flag(pola, "mimo_bledow")));
    Ok(Value::Object(zad))
}

fn opcje_widoku(pola: &Map<String, Value>) -> Result<Value, BladSkryptu> {
    let przezroczyste = flag(pola, "przezroczyste");
    let tlo_arg = opcjonalny_tekst(pola, "tlo");
    if przezroczyste && tlo_arg.is_some_and(|s| !s.is_empty()) {
        return Err(BladSkryptu::blad("--tlo albo --przezroczyste, nie oba"));
    }
    let wysokosc_val = pola.get("wysokosc").cloned().unwrap_or(json!(25));
    let wysokosc = jako_f64(&wysokosc_val)?;
    if !(-89.0..=89.0).contains(&wysokosc) {
        return Err(BladSkryptu::blad(
            "--wysokosc: kąt kamery nad podłogą od -89 do 89 stopni",
        ));
    }
    let skala_val = pola.get("skala").cloned().unwrap_or(json!(1));
    let skala = jako_f64(&skala_val)?;
    if !(0.5..=3.0).contains(&skala) {
        return Err(BladSkryptu::blad("--skala 0,5–3"));
    }
    let (w, h) = rozmiar(pola.get("rozmiar").and_then(Value::as_str).unwrap_or(""))?;
    let kat_val = pola.get("kat").cloned().unwrap_or(json!(35));
    let kat = modulo360(&kat_val)?;
    let kolor_val = match kolor(opcjonalny_tekst(pola, "kolor"), "--kolor")? {
        Some(k) => Value::String(k),
        None => Value::Null,
    };
    let tlo = if przezroczyste {
        Value::Null
    } else {
        match kolor(opcjonalny_tekst(pola, "tlo"), "--tlo")? {
            Some(t) => Value::String(t),
            None => Value::String("#F4F4F2".to_owned()),
        }
    };
    let mut widok = Map::new();
    widok.insert("w".to_owned(), json!(w));
    widok.insert("h".to_owned(), json!(h));
    widok.insert("kat".to_owned(), kat);
    widok.insert("wysokosc".to_owned(), wysokosc_val);
    widok.insert("kolor".to_owned(), kolor_val);
    widok.insert("tlo".to_owned(), tlo);
    widok.insert("siatka".to_owned(), Value::Bool(flag(pola, "siatka")));
    widok.insert("krawedzie".to_owned(), Value::Bool(!flag(pola, "bez_krawedzi")));
    widok.insert("skala".to_owned(), skala_val);
    Ok(Value::Object(widok))
}

fn modulo360(v: &Value) -> Result<Value, BladSkryptu> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(Value::Number(Number::from(i.rem_euclid(360))))
            } else if let Some(u) = n.as_u64() {
                Ok(Value::Number(Number::from(u.rem_euclid(360))))
            } else if let Some(f) = n.as_f64() {
                Ok(Number::from_f64(f.rem_euclid(360.0))
                    .map(Value::Number)
                    .unwrap_or(Value::Null))
            } else {
                Err(BladSkryptu::inny("TypeError", "unsupported operand type(s) for %"))
            }
        }
        Value::Bool(b) => {
            let i = if *b { 1i64 } else { 0i64 };
            Ok(Value::Number(Number::from(i.rem_euclid(360))))
        }
        _ => Err(BladSkryptu::inny("TypeError", "unsupported operand type(s) for %")),
    }
}

fn _glb(s: &str) -> Result<PathBuf, BladSkryptu> {
    let p = sciezka_z(s);
    let suf = sufiks(&p).to_lowercase();
    if !p.is_file() || (suf != ".glb" && suf != ".gltf") {
        return Err(BladSkryptu::blad(format!(
            "{}: potrzebny model .glb (cad.py zbuduj robi go razem ze STEP i STL)",
            tekst_sciezki(&p)
        )));
    }
    if suf == ".gltf" {
        return Err(BladSkryptu::blad(format!(
            "{}: .gltf z osobnymi plikami nie przejdzie; użyj .glb (jeden plik)",
            tekst_sciezki(&p)
        )));
    }
    Ok(rozwiaz(&p))
}

fn katalog_skryptow() -> PathBuf {
    let kandydat = |korzen: &Path| {
        korzen
            .join("shared")
            .join("skills")
            .join("warsztat-3d")
            .join("scripts")
    };
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = kandydat(&PathBuf::from(repo));
        if p.is_dir() {
            return zrealizuj(&p);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            let p = kandydat(korzen);
            if p.is_dir() {
                return zrealizuj(&p);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            let p = kandydat(korzen);
            if p.is_dir() {
                return zrealizuj(&p);
            }
        }
    }
    if let Some(root) = std::env::var_os("JARVO_ROOT").filter(|v| !v.is_empty()) {
        let cur = wczytaj_json(&PathBuf::from(root).join("program").join("current.json"));
        if let Some(app) = cur.get("app").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            let p = kandydat(&PathBuf::from(app));
            if p.is_dir() {
                return zrealizuj(&p);
            }
        }
    }
    if let Some(home) = std::env::var_os("HERMES_HOME").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(home)
            .join("skills")
            .join("design")
            .join("warsztat-3d")
            .join("scripts");
        if p.is_dir() {
            return zrealizuj(&p);
        }
    }
    zrealizuj(Path::new("shared/skills/warsztat-3d/scripts"))
}

fn node_modules_floty() -> Option<String> {
    let k = kontekst()?;
    let w = przy_uzyciu::wpis(&k.u, "node-floty")?;
    let env = w.get("env")?;
    let v = env.get("NODE_PATH")?;
    if !prawdziwa(v) {
        return None;
    }
    match v {
        Value::String(s) => Some(s.clone()),
        inne => Some(tekst_pythona(inne)),
    }
}

fn node_env_node_path() -> Option<String> {
    let floty = node_modules_floty()?;
    let obecny = std::env::var("NODE_PATH").unwrap_or_default();
    let sep = if cfg!(windows) { ';' } else { ':' };
    let mut czesci: Vec<String> = Vec::new();
    for c in floty.split(sep).chain(obecny.split(sep)) {
        if !c.is_empty() && !czesci.iter().any(|x| x == c) {
            czesci.push(c.to_owned());
        }
    }
    let sep_tekst = sep.to_string();
    Some(czesci.join(&sep_tekst))
}

fn ustaw_node_env(cmd: &mut Command) {
    if let Some(np) = node_env_node_path() {
        cmd.env("NODE_PATH", np);
    }
}

fn node_podglad() -> Option<String> {
    let node = przenosne::program(OsStr::new("node"), None)?;
    let katalog = katalog_skryptow();
    let render = zlacz(&katalog, "cad_render.cjs");
    let mut cmd = Command::new(&node);
    cmd.arg(&render).arg("--sprawdz");
    cmd.current_dir(&katalog);
    ustaw_node_env(&mut cmd);
    let mut przerwanie = || -> Result<(), ()> { Ok(()) };
    let mut sen = |s: f64| -> Result<(), ()> { proces::spij::<()>(s) };
    let wynik = proces::wynik(&mut cmd, Duration::from_secs(60), false, None, &mut przerwanie, &mut sen);
    match wynik {
        Ok(Ok(Some(out))) if out.status.success() => Some(node.to_string_lossy().into_owned()),
        _ => None,
    }
}

fn przegladarka() -> Option<String> {
    if let Some(c) = std::env::var_os("CHROME_PATH").filter(|v| !v.is_empty()) {
        let p = system::pathlib(&c);
        if p.is_file() {
            return Some(c.to_string_lossy().into_owned());
        }
    }
    kontekst()?;
    let mut ktory = |nazwa: &str, path: Option<&OsStr>| -> Result<Option<OsString>, BladR> {
        Ok(system::ktory(OsStr::new(nazwa), path))
    };
    let mut istnieje = |p: &OsStr| -> Result<bool, BladR> { Ok(Path::new(p).is_file()) };
    match chrome::znajdz(&Proces, None, &mut ktory, &mut istnieje, None) {
        Ok(Some(p)) => Some(p.to_string_lossy().into_owned()),
        _ => None,
    }
}

fn brak_chrome() -> String {
    std::env::var("JARVO_CHROME_BRAK")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Brak Google Chrome: zainstaluj go ze strony https://www.google.com/chrome.".to_owned())
}

fn losowy_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    if getrandom::getrandom(&mut b).is_err() {
        let pid = std::process::id();
        for (i, x) in b.iter_mut().enumerate() {
            *x = (pid >> ((i % 4) * 8)) as u8;
        }
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn plik_tymczasowy(tresc: &str) -> Result<PathBuf, BladSkryptu> {
    let katalog = std::env::temp_dir();
    for _ in 0..100 {
        let p = katalog.join(format!("tmp{}.json", losowy_hex(8)));
        match OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(mut f) => {
                f.write_all(tresc.as_bytes())
                    .map_err(|e| BladSkryptu::inny("OSError", e.to_string()))?;
                f.flush().map_err(|e| BladSkryptu::inny("OSError", e.to_string()))?;
                return Ok(p);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(BladSkryptu::inny("OSError", e.to_string())),
        }
    }
    Err(BladSkryptu::inny("OSError", "No usable temporary file name found"))
}

fn katalog_tymczasowy(prefix: &str) -> Result<PathBuf, BladSkryptu> {
    let katalog = std::env::temp_dir();
    for _ in 0..100 {
        let p = katalog.join(format!("{prefix}{}", losowy_hex(8)));
        match fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(BladSkryptu::inny("OSError", e.to_string())),
        }
    }
    Err(BladSkryptu::inny("OSError", "No usable temporary directory name found"))
}

fn usun_katalog_ignorujac(p: &Path) {
    let mut przerwanie = || -> Result<(), BladR> { Ok(()) };
    let _ = usun_drzewo::<BladR>(p, Prawa::Zachowaj, &mut przerwanie);
}

fn uruchom_render(argv: &[String], zadanie: &Value, limit: i64, nazwa: &str) -> Result<Value, BladSkryptu> {
    let tmp = plik_tymczasowy(&dumps(zadanie, true, false, None))?;
    let wynik = (|| -> Result<Value, BladSkryptu> {
        let mut cmd = Command::new(&argv[0]);
        for a in &argv[1..] {
            cmd.arg(a);
        }
        cmd.arg(&tmp);
        ustaw_node_env(&mut cmd);
        let limit_dur = Duration::from_secs(u64::try_from(limit).unwrap_or(0));
        let mut przerwanie = || -> Result<(), BladSkryptu> { Ok(()) };
        let mut sen = |s: f64| -> Result<(), BladSkryptu> { proces::spij::<BladSkryptu>(s) };
        let out = match proces::wynik(&mut cmd, limit_dur, false, None, &mut przerwanie, &mut sen) {
            Ok(Ok(Some(out))) => out,
            Ok(Ok(None)) => {
                return Err(BladSkryptu::blad(format!(
                    "{nazwa}: podgląd trwał ponad {limit} s"
                )));
            }
            Ok(Err(e)) => return Err(BladSkryptu::inny("OSError", e.to_string())),
            Err(blad) => return Err(blad),
        };
        let stdout = proces::tekst(&out.stdout);
        let stderr = proces::tekst(&out.stderr);
        let przyciete = system::py_strip(&stdout);
        let linie: Vec<&str> = podziel_linie(przyciete)
            .into_iter()
            .filter(|x| x.starts_with('{'))
            .collect();
        if proces::kod(out.status) != 0 || linie.is_empty() {
            let zrodlo = if !stderr.is_empty() { &stderr } else { &stdout };
            let ogon = ostatnie_znaki(system::py_strip(zrodlo), 800);
            let tekst = if ogon.is_empty() {
                format!("{nazwa}: błąd")
            } else {
                ogon
            };
            return Err(BladSkryptu::blad(tekst));
        }
        serde_json::from_str::<Value>(linie[linie.len() - 1])
            .map_err(|e| BladSkryptu::inny("JSONDecodeError", e.to_string()))
    })();
    let _ = fs::remove_file(&tmp);
    wynik
}

fn _node(zadanie: &Value, limit: i64, node: Option<&str>) -> Result<Value, BladSkryptu> {
    let node = match node {
        Some(n) if !n.is_empty() => n.to_owned(),
        _ => przenosne::program(OsStr::new("node"), None)
            .map(|p| p.to_string_lossy().into_owned())
            .ok_or_else(|| BladSkryptu::blad("brak node (zainstalowany przez Jarva albo w PATH)"))?,
    };
    let chrome = przegladarka()
        .ok_or_else(|| BladSkryptu::blad(format!("brak przeglądarki do podglądu. {}", brak_chrome())))?;
    let mut z = match zadanie {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    z.insert("chrome".to_owned(), Value::String(chrome));
    let render_js = zlacz(&katalog_skryptow(), "cad_render.cjs");
    let argv = vec![node, tekst_sciezki(&render_js)];
    uruchom_render(&argv, &Value::Object(z), limit, "cad_render.cjs")
}

fn render(zadanie: &Value, limit: i64) -> Result<Value, BladSkryptu> {
    match node_podglad() {
        Some(node) => _node(zadanie, limit, Some(&node)),
        None => {
            if kontekst().is_some() {
                Err(BladSkryptu::blad(
                    "brak Node z three i playwright-core do podglądu: w instalacji Jarva paczki dają narzędzia \
                     npm floty (krok instalacji „Narzędzia npm floty”, infra/node/package-lock.json). Zgłoś to \
                     właścicielowi: polecenie instalacji Jarva uruchomione jeszcze raz (albo `jarvo update`) je \
                     doinstaluje",
                ))
            } else {
                Err(BladSkryptu::blad(
                    "brak Node z three i playwright-core do podglądu (narzędzia npm floty, NODE_PATH)",
                ))
            }
        }
    }
}

fn program_ffmpeg() -> Option<String> {
    przenosne::program(OsStr::new("ffmpeg"), None).map(|p| p.to_string_lossy().into_owned())
}

fn polecenie_ffmpeg(fps: f64, out: &Path, klatki: &str, ffmpeg: &str) -> Vec<String> {
    vec![
        ffmpeg.to_owned(),
        "-y".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-framerate".to_owned(),
        format_g(fps),
        "-i".to_owned(),
        klatki.to_owned(),
        "-c:v".to_owned(),
        "libx264".to_owned(),
        "-preset".to_owned(),
        "medium".to_owned(),
        "-crf".to_owned(),
        "18".to_owned(),
        "-pix_fmt".to_owned(),
        "yuv420p".to_owned(),
        "-movflags".to_owned(),
        "+faststart".to_owned(),
        tekst_sciezki(&system::pathlib(out.as_os_str())),
    ]
}

fn podglad(glb: &Path, out: &Path, widok: &Value) -> Result<Value, BladSkryptu> {
    fs::create_dir_all(rodzic_pathlib(out)).map_err(|e| BladSkryptu::inny("OSError", e.to_string()))?;
    let mut zad = Map::new();
    zad.insert("tryb".to_owned(), Value::String("png".to_owned()));
    zad.insert("glb".to_owned(), Value::String(tekst_sciezki(&system::pathlib(glb.as_os_str()))));
    zad.insert(
        "out".to_owned(),
        Value::String(tekst_sciezki(&rozwiaz(out))),
    );
    if let Value::Object(w) = widok {
        for (k, v) in w {
            zad.insert(k.clone(), v.clone());
        }
    }
    render(&Value::Object(zad), 900)
}

fn obrot(
    glb: &Path,
    out: &Path,
    widok: &Value,
    sekundy: &Value,
    fps: &Value,
) -> Result<Value, BladSkryptu> {
    let sek_f = jako_f64(sekundy)?;
    let fps_f = jako_f64(fps)?;
    if !(1.0..=60.0).contains(&sek_f) || !(10.0..=60.0).contains(&fps_f) {
        return Err(BladSkryptu::blad("--sekundy 1–60, --fps 10–60"));
    }
    if matches!(widok.get("tlo"), Some(Value::Null) | None) {
        return Err(BladSkryptu::blad(
            "film obrotu ma pełne tło (MP4 nie ma przezroczystości): bez --przezroczyste",
        ));
    }
    let ffmpeg = program_ffmpeg()
        .ok_or_else(|| BladSkryptu::blad("brak ffmpeg (zainstalowany przez Jarva albo w PATH)"))?;
    let klatek = (sek_f * fps_f).round_ties_even() as i64;
    fs::create_dir_all(rodzic_pathlib(out)).map_err(|e| BladSkryptu::inny("OSError", e.to_string()))?;
    let t = katalog_tymczasowy("cad-obrot-")?;
    let wynik = (|| -> Result<Value, BladSkryptu> {
        let mut zad = Map::new();
        zad.insert("tryb".to_owned(), Value::String("obrot".to_owned()));
        zad.insert("glb".to_owned(), Value::String(tekst_sciezki(&system::pathlib(glb.as_os_str()))));
        zad.insert("katalog".to_owned(), Value::String(tekst_sciezki(&t)));
        zad.insert("klatek".to_owned(), json!(klatek));
        if let Value::Object(w) = widok {
            for (k, v) in w {
                zad.insert(k.clone(), v.clone());
            }
        }
        let r = render(&Value::Object(zad), 1800)?;
        let out_abs = rozwiaz(out);
        let klatki = zlacz(&t, "k%05d.png");
        let argv = polecenie_ffmpeg(fps_f, &out_abs, &tekst_sciezki(&klatki), &ffmpeg);
        let mut cmd = Command::new(&argv[0]);
        for a in &argv[1..] {
            cmd.arg(a);
        }
        let mut przerwanie = || -> Result<(), BladSkryptu> { Ok(()) };
        let mut sen = |s: f64| -> Result<(), BladSkryptu> { proces::spij::<BladSkryptu>(s) };
        let out_ff = match proces::wynik(&mut cmd, Duration::MAX, false, None, &mut przerwanie, &mut sen) {
            Ok(Ok(Some(out))) => out,
            Ok(Ok(None)) => return Err(BladSkryptu::blad("ffmpeg: przekroczono czas")),
            Ok(Err(e)) => return Err(BladSkryptu::inny("OSError", e.to_string())),
            Err(blad) => return Err(blad),
        };
        let stderr = proces::tekst(&out_ff.stderr);
        if proces::kod(out_ff.status) != 0 || !out.exists() {
            let zrodlo = if !stderr.is_empty() { stderr.as_str() } else { "" };
            let ogon = ostatnie_znaki(system::py_strip(zrodlo), 400);
            return Err(BladSkryptu::blad(format!("ffmpeg: {ogon}")));
        }
        Ok(r)
    })();
    usun_katalog_ignorujac(&t);
    let r = wynik?;
    let mut mapa = match r {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    mapa.insert("plik".to_owned(), Value::String(as_posix(&system::pathlib(out.as_os_str()))));
    mapa.insert("klatek".to_owned(), json!(klatek));
    mapa.insert("sekundy".to_owned(), sekundy.clone());
    mapa.insert("fps".to_owned(), fps.clone());
    let bajty = fs::metadata(out)
        .map_err(|e| BladSkryptu::inny("OSError", e.to_string()))?
        .len();
    mapa.insert("bajty".to_owned(), json!(bajty));
    Ok(Value::Object(mapa))
}

fn stan_podgladu() -> Result<Value, BladSkryptu> {
    let chrome = przegladarka();
    let mut r = Map::new();
    if node_podglad().is_some() {
        r.insert("sposob".to_owned(), Value::String("node".to_owned()));
        r.insert("gotowy".to_owned(), Value::Bool(chrome.is_some()));
        r.insert(
            "przegladarka".to_owned(),
            match &chrome {
                Some(c) => Value::String(c.clone()),
                None => Value::Null,
            },
        );
        if chrome.is_none() {
            r.insert("blad".to_owned(), Value::String(brak_chrome()));
        }
        return Ok(Value::Object(r));
    }
    let blad = if kontekst().is_some() {
        "brak Node z three i playwright-core (krok instalacji „Narzędzia npm floty”)"
    } else {
        "brak Node z three i playwright-core (NODE_PATH)"
    };
    r.insert("sposob".to_owned(), Value::String("node".to_owned()));
    r.insert("gotowy".to_owned(), Value::Bool(false));
    r.insert(
        "przegladarka".to_owned(),
        match chrome {
            Some(c) => Value::String(c),
            None => Value::Null,
        },
    );
    r.insert("blad".to_owned(), Value::String(blad.to_owned()));
    Ok(Value::Object(r))
}

fn stan() -> Result<Value, BladSkryptu> {
    let node = przenosne::program(OsStr::new("node"), None);
    let ffmpeg = program_ffmpeg();
    let mut r = Map::new();
    r.insert("silnik".to_owned(), Value::Null);
    r.insert(
        "node".to_owned(),
        match node {
            Some(p) => Value::String(as_posix(&system::pathlib(&p))),
            None => Value::Null,
        },
    );
    r.insert(
        "ffmpeg".to_owned(),
        match ffmpeg {
            Some(p) => Value::String(as_posix(&system::pathlib(OsStr::new(&p)))),
            None => Value::Null,
        },
    );
    match cad_python(false) {
        Ok(py) => {
            let mut cmd = Command::new(&py);
            cmd.arg("-I").arg("-c").arg("import importlib.metadata as m; print(m.version('build123d'))");
            let mut przerwanie = || -> Result<(), BladSkryptu> { Ok(()) };
            let mut sen = |s: f64| -> Result<(), BladSkryptu> { proces::spij::<BladSkryptu>(s) };
            let out = match proces::wynik(
                &mut cmd,
                Duration::from_secs(120),
                false,
                None,
                &mut przerwanie,
                &mut sen,
            ) {
                Ok(Ok(Some(out))) => out,
                Ok(Ok(None)) => {
                    return Err(BladSkryptu::inny("TimeoutExpired", "Command timed out after 120 seconds"));
                }
                Ok(Err(e)) => return Err(BladSkryptu::inny("OSError", e.to_string())),
                Err(blad) => return Err(blad),
            };
            let stdout = proces::tekst(&out.stdout);
            let wersja = system::py_strip(&stdout);
            let mut silnik = Map::new();
            silnik.insert(
                "python".to_owned(),
                Value::String(as_posix(&system::pathlib(OsStr::new(&py)))),
            );
            silnik.insert(
                "build123d".to_owned(),
                if wersja.is_empty() {
                    Value::Null
                } else {
                    Value::String(wersja.to_owned())
                },
            );
            r.insert("silnik".to_owned(), Value::Object(silnik));
        }
        Err(BladSkryptu::Blad(msg)) => {
            r.insert("blad".to_owned(), Value::String(msg));
            if let Some(k) = kontekst() {
                match przy_uzyciu::opis_venvu(&k.u, "cad", None, None, &k.app) {
                    Ok(v) => {
                        r.insert("silnik_przy_uzyciu".to_owned(), v);
                    }
                    Err(przy_uzyciu::BladOperacji::PrzyUzyciu(_)) => {}
                    Err(przy_uzyciu::BladOperacji::Rdzen(b)) => return Err(BladSkryptu::from(b)),
                }
            }
        }
        Err(inny) => return Err(inny),
    }
    r.insert("podglad".to_owned(), stan_podgladu()?);
    Ok(Value::Object(r))
}

fn stan_gotowy(r: &Value) -> bool {
    let silnik = r
        .get("silnik")
        .and_then(|s| s.get("build123d"))
        .map(prawdziwa)
        .unwrap_or(false)
        || r.get("silnik_przy_uzyciu").map(prawdziwa).unwrap_or(false);
    let podglad = r
        .get("podglad")
        .and_then(|p| p.get("gotowy"))
        .map(prawdziwa)
        .unwrap_or(false);
    let ffmpeg = r.get("ffmpeg").map(prawdziwa).unwrap_or(false);
    silnik && podglad && ffmpeg
}

fn wartosc_lub_pytajnik(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => "?".to_owned(),
    }
}

fn opis_stanu(r: &Value) -> String {
    let s = r.get("silnik");
    let silnik = if s.map(prawdziwa).unwrap_or(false)
        && s.and_then(|x| x.get("build123d")).map(prawdziwa).unwrap_or(false)
    {
        let b = s.and_then(|x| x.get("build123d")).cloned().unwrap_or(Value::Null);
        let py = s.and_then(|x| x.get("python")).cloned().unwrap_or(Value::Null);
        format!("build123d {} ({})", tekst_pythona(&b), tekst_pythona(&py))
    } else if r.get("silnik_przy_uzyciu").map(prawdziwa).unwrap_or(false) {
        let o = r.get("silnik_przy_uzyciu").unwrap();
        let pobranie = wartosc_lub_pytajnik(o.get("pobranie_mb"));
        let paczek = wartosc_lub_pytajnik(o.get("paczek"));
        format!(
            "pobierze się przy pierwszym `zbuduj` albo `zainstaluj` (ok. {pobranie} MB, {paczek} paczek z sumami)"
        )
    } else {
        match r.get("blad") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => "brak".to_owned(),
        }
    };
    let p = r.get("podglad").cloned().unwrap_or(Value::Null);
    let przegladarka = match p.get("przegladarka") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => "brak".to_owned(),
    };
    let mut podglad = format!(
        "Node z three i playwright-core (cad_render.cjs), Chromium {przegladarka}"
    );
    if let Some(b) = p.get("blad").filter(|v| prawdziwa(v)) {
        podglad.push_str(&format!("\n  ! {}", tekst_pythona(b)));
    }
    let ffmpeg = r.get("ffmpeg").cloned().unwrap_or(Value::Null);
    format!(
        "silnik: {silnik}\npodgląd: {podglad}\nffmpeg: {}",
        tekst_pythona(&ffmpeg)
    )
}

fn wypisz_model(r: &Value) -> String {
    let mut out = String::new();
    if let Some(wym) = r.get("wymiary_mm")
        && let Some(a) = wym.as_array() {
            let null = Value::Null;
            let x = a.first().unwrap_or(&null);
            let y = a.get(1).unwrap_or(&null);
            let z = a.get(2).unwrap_or(&null);
            let objetosc = r.get("objetosc_mm3").unwrap_or(&null);
            let masa = r.get("masa_g").unwrap_or(&null);
            let material = match r.get("material") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => format!(
                    "{} g/cm³",
                    tekst_pythona(r.get("gestosc_g_cm3").unwrap_or(&null))
                ),
            };
            let bryly = r.get("bryly").unwrap_or(&null);
            let poprawny = if r.get("poprawny").map(prawdziwa).unwrap_or(false) {
                "tak"
            } else {
                "NIE"
            };
            out.push_str(&format!(
                "wymiary: {} × {} × {} mm, objętość {} mm³, masa ~{} g ({}), bryły: {}, poprawny: {}\n",
                tekst_pythona(x),
                tekst_pythona(y),
                tekst_pythona(z),
                tekst_pythona(objetosc),
                tekst_pythona(masa),
                material,
                tekst_pythona(bryly),
                poprawny
            ));
        }
    if let Some(Value::Object(pliki)) = r.get("pliki") {
        for (_k, v) in pliki {
            if let Some(plik) = v.get("plik") {
                let bajty = v.get("bajty").and_then(Value::as_i64).unwrap_or(0);
                let kb = bajty.div_euclid(1024);
                let mut linia = format!("→ {} ({kb} KB", tekst_pythona(plik));
                if let Some(t) = v.get("trojkaty") {
                    linia.push_str(&format!(", {} trójkątów", tekst_pythona(t)));
                }
                linia.push_str(")\n");
                out.push_str(&linia);
            }
        }
    }
    if let Some(p) = r.get("podglad").filter(|v| prawdziwa(v)) {
        out.push_str(&format!("→ {}\n", tekst_pythona(p)));
    }
    if let Some(Value::Array(lista)) = r.get("ostrzezenia") {
        for t in lista {
            out.push_str(&format!("! {}\n", tekst_pythona(t)));
        }
    }
    if let Some(Value::Array(lista)) = r.get("bledy") {
        for t in lista {
            out.push_str(&format!("✗ {}\n", tekst_pythona(t)));
        }
    }
    out
}

fn zbuduj(zadanie: &Value, limit: i64, python: Option<&str>) -> Result<Value, BladSkryptu> {
    let py = match python {
        Some(p) => p.to_owned(),
        None => cad_python(true)?,
    };
    let tmp = plik_tymczasowy(&dumps(zadanie, true, false, None))?;
    let wynik = (|| -> Result<Value, BladSkryptu> {
        let exe = std::env::current_exe()
            .map_err(|e| BladSkryptu::inny("OSError", e.to_string()))?;
        let model_str = zadanie.get("model").and_then(Value::as_str).unwrap_or("");
        let model_path = system::pathlib(OsStr::new(model_str));
        let mut cmd = Command::new(&exe);
        cmd.arg("skrypt").arg("cad_model").arg(&tmp);
        cmd.current_dir(rodzic_pathlib(&model_path));
        cmd.env("JARVO_CAD_PYTHON", &py);
        let limit_dur = Duration::from_secs(u64::try_from(limit).unwrap_or(0));
        let mut przerwanie = || -> Result<(), BladSkryptu> { Ok(()) };
        let mut sen = |s: f64| -> Result<(), BladSkryptu> { proces::spij::<BladSkryptu>(s) };
        let out = match proces::wynik(&mut cmd, limit_dur, false, None, &mut przerwanie, &mut sen) {
            Ok(Ok(Some(out))) => out,
            Ok(Ok(None)) => {
                let mut r = Map::new();
                r.insert("model".to_owned(), Value::String(model_str.to_owned()));
                r.insert(
                    "bledy".to_owned(),
                    json!([format!("budowa trwała ponad {limit} s (prostszy model albo --limit)")]),
                );
                r.insert("ostrzezenia".to_owned(), json!([]));
                return Ok(Value::Object(r));
            }
            Ok(Err(e)) => return Err(BladSkryptu::inny("OSError", e.to_string())),
            Err(blad) => return Err(blad),
        };
        let stdout = proces::tekst(&out.stdout);
        let stderr = proces::tekst(&out.stderr);
        let przyciete = system::py_strip(&stdout);
        let linie: Vec<&str> = podziel_linie(przyciete)
            .into_iter()
            .filter(|x| x.starts_with('{'))
            .collect();
        if linie.is_empty() {
            let zrodlo = if !stderr.is_empty() { &stderr } else { &stdout };
            let ogon = ostatnie_znaki(system::py_strip(zrodlo), 800);
            let tekst = if ogon.is_empty() {
                "cad_model.py: brak raportu".to_owned()
            } else {
                ogon
            };
            let mut r = Map::new();
            r.insert("model".to_owned(), Value::String(model_str.to_owned()));
            r.insert("bledy".to_owned(), json!([tekst]));
            r.insert("ostrzezenia".to_owned(), json!([]));
            return Ok(Value::Object(r));
        }
        let mut r = serde_json::from_str::<Value>(linie[linie.len() - 1])
            .map_err(|e| BladSkryptu::inny("JSONDecodeError", e.to_string()))?;
        let material = zadanie.get("material").cloned().unwrap_or(Value::Null);
        if prawdziwa(&material) {
            if let Value::Object(mapa) = &mut r {
                mapa.insert("material".to_owned(), material);
            } else {
                return Err(BladSkryptu::inny(
                    "AttributeError",
                    "'list' object has no attribute 'get'",
                ));
            }
        }
        let out_dir = zadanie.get("out").and_then(Value::as_str).unwrap_or("");
        let nazwa = zadanie.get("nazwa").and_then(Value::as_str).unwrap_or("");
        let raport = zlacz(&sciezka_z(out_dir), &format!("{nazwa}.json"));
        fs::create_dir_all(rodzic_pathlib(&raport))
            .map_err(|e| BladSkryptu::inny("OSError", e.to_string()))?;
        let tekst = format!("{}\n", dumps(&r, false, false, Some(2)));
        zapisz_jak_write_text(&raport, &tekst)?;
        if let Value::Object(mapa) = &mut r {
            mapa.insert("raport".to_owned(), Value::String(as_posix(&raport)));
        }
        Ok(r)
    })();
    let _ = fs::remove_file(&tmp);
    wynik
}

// ---------------------------------------------------------------- instalacja natywna (wspólna z cad_model.rs)

#[derive(Debug, Clone)]
pub(crate) struct Kontekst {
    pub u: Uklad,
    pub app: PathBuf,
}

fn czytaj_json(p: &Path) -> Value {
    wczytaj_json(p)
}

/// `_przy_uzyciu()`: kontekst instalacji natywnej (JARVO_ROOT z `program/current.json` i kodem z JARVO_REPO
/// albo `app`), inaczej None. Kod z katalogu bieżącego nigdy nie jest brany.
pub(crate) fn kontekst() -> Option<Kontekst> {
    let root = std::env::var_os("JARVO_ROOT").filter(|v| !v.is_empty())?;
    let korzen = system::pathlib(&root);
    let biezace = zlacz_wiele(&korzen, &["program", "current.json"]);
    if !biezace.is_file() {
        return None;
    }
    let current = czytaj_json(&biezace);
    let repo = std::env::var_os("JARVO_REPO")
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string_lossy().into_owned());
    let sciezka_app = match repo {
        Some(r) if !r.is_empty() => r,
        _ => match current.get("app") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        },
    };
    if !system::isabs(OsStr::new(&sciezka_app)) {
        return None;
    }
    let app = system::pathlib(OsStr::new(&sciezka_app));
    if !zlacz_wiele(&app, &["vendor", "natywne.lock.json"]).is_file()
        && !zlacz_wiele(&app, &["jarvo", "przy_uzyciu.py"]).is_file()
    {
        return None;
    }
    let mut env: HashMap<String, OsString> = HashMap::new();
    env.insert("JARVO_ROOT".to_owned(), root);
    let u = przy_uzyciu::uklad(&env).ok()?;
    Some(Kontekst { u, app })
}

struct SasiedziCad;

impl przy_uzyciu::Sasiedzi<przy_uzyciu::BladOperacji> for SasiedziCad {
    fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), przy_uzyciu::BladOperacji> {
        przenosne::zapisz_atomowo(cel, tekst.as_bytes(), None, 20)
            .map_err(przy_uzyciu::BladOperacji::Rdzen)
    }

    fn ustawienia(&mut self) -> Result<Vec<String>, przy_uzyciu::BladOperacji> {
        Ok(instalator::USTAWIENIA.iter().map(|s| (*s).to_owned()).collect())
    }

    #[allow(clippy::too_many_arguments)]
    fn zainstaluj_venv(
        &mut self,
        u: &Uklad,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
        log: &mut dyn FnMut(&str) -> Result<(), przy_uzyciu::BladOperacji>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Value, bool), przy_uzyciu::BladOperacji> {
        venvy::zainstaluj::<przy_uzyciu::BladOperacji>(u, app, nazwa, wpis, uv, python, log, przerwanie)
    }
}

fn log_przy_uzyciu(tekst: &str) -> Result<(), przy_uzyciu::BladOperacji> {
    let mut err = io::stderr().lock();
    let _ = writeln!(err, "{tekst}");
    let _ = err.flush();
    Ok(())
}

/// Python venvu CAD: w instalacji natywnej venv `cad` dla locka tej wersji Jarva (instalowany przy pierwszym
/// użyciu, gdy `instaluj`), poza nią `JARVO_CAD_PYTHON`.
pub(crate) fn cad_python(instaluj: bool) -> Result<String, BladSkryptu> {
    if let Some(k) = kontekst() {
        if let Ok(Some(w)) = przy_uzyciu::gotowy_venv(&k.u, "cad", None, &k.app) {
            if let Some(py) = w.get("python").and_then(Value::as_str) {
                return Ok(py.to_owned());
            }
            return Err(BladSkryptu::inny("KeyError", "'python'"));
        }
        if !instaluj {
            return Err(BladSkryptu::blad(
                "silnik CAD nie jest jeszcze zainstalowany: pierwsze `cad.py zbuduj` (albo `cad.py zainstaluj`) \
                 pobierze go z sumami (ok. 215 MB, 1–3 min)",
            ));
        }
        let mut log = |tekst: &str| -> Result<(), przy_uzyciu::BladOperacji> { log_przy_uzyciu(tekst) };
        let mut sasiedzi = SasiedziCad;
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        match przy_uzyciu::venv(
            &k.u,
            "cad",
            None,
            &k.app,
            &mut log,
            &mut sasiedzi,
            &mut przerwanie,
        ) {
            Ok(w) => match w.get("python").and_then(Value::as_str) {
                Some(py) => return Ok(py.to_owned()),
                None => return Err(BladSkryptu::inny("KeyError", "'python'")),
            },
            Err(przy_uzyciu::BladOperacji::PrzyUzyciu(b)) => {
                return Err(BladSkryptu::blad(format!("silnik CAD: {b}")));
            }
            Err(przy_uzyciu::BladOperacji::Rdzen(b)) => return Err(BladSkryptu::from(b)),
        }
    }
    if let Some(k) = std::env::var_os("JARVO_CAD_PYTHON").filter(|v| !v.is_empty()) {
        let p = system::pathlib(&k);
        if p.exists() {
            return Ok(k.to_string_lossy().into_owned());
        }
    }
    Err(BladSkryptu::blad(
        "brak silnika CAD (instalacja Jarva przy pierwszym użyciu albo JARVO_CAD_PYTHON)",
    ))
}

// ---------------------------------------------------------------- argparse (cad.py)

fn akcja_pomocy() -> Value {
    json!({
        "flagi": ["-h", "--help"],
        "dest": "help",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": "show this help message and exit",
        "dzieci": [],
        "akcja": "_HelpAction",
        "typ": "str",
        "domyslna": "==SUPPRESS=="
    })
}

fn akcja_pozycyjna(dest: &str) -> Value {
    json!({
        "flagi": [],
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": true,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": "str",
        "domyslna": null
    })
}

fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    wymagane: bool,
    typ: &str,
    domyslna: Value,
    pomoc: Option<&str>,
    wybory: Option<Vec<&str>>,
) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": wybory,
        "wymagane": wymagane,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": typ,
        "domyslna": domyslna
    })
}

fn akcja_flaga(flagi: &[&str], dest: &str, pomoc: Option<&str>) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreTrueAction",
        "typ": "str",
        "domyslna": false
    })
}

fn podparser(prog: &str, grupy: Vec<Value>) -> Value {
    json!({
        "skrypt": true,
        "prog": prog,
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": grupy
    })
}

fn widok_akcje(rozmiar: &str) -> Vec<Value> {
    vec![
        akcja_pomocy(),
        akcja_opcji(&["-o", "--out"], "out", true, "str", Value::Null, None, None),
        akcja_opcji(&["--rozmiar"], "rozmiar", false, "str", json!(rozmiar), None, None),
        akcja_opcji(
            &["--kat"],
            "kat",
            false,
            "float",
            json!(35),
            Some("obrót kamery wokół modelu (stopnie)"),
            None,
        ),
        akcja_opcji(
            &["--wysokosc"],
            "wysokosc",
            false,
            "float",
            json!(25),
            Some("kamera nad podłogą (stopnie)"),
            None,
        ),
        akcja_opcji(
            &["--kolor"],
            "kolor",
            false,
            "str",
            Value::Null,
            Some("jeden kolor całego modelu #RRGGBB (bez: kolory z modelu albo szary)"),
            None,
        ),
        akcja_opcji(&["--tlo"], "tlo", false, "str", Value::Null, None, None),
        akcja_flaga(&["--przezroczyste"], "przezroczyste", None),
        akcja_flaga(
            &["--siatka"],
            "siatka",
            Some("siatka podłogi co 10 mm (skala przy częściach do druku)"),
        ),
        akcja_flaga(&["--bez-krawedzi"], "bez_krawedzi", None),
        akcja_opcji(
            &["--skala"],
            "skala",
            false,
            "float",
            json!(1),
            Some("gęstość pikseli (2 = ostrzej, 2× większy plik)"),
            None,
        ),
        akcja_flaga(&["--json"], "json", None),
    ]
}

fn schemat_argumentow() -> Value {
    let zbuduj = podparser(
        "cad.py zbuduj",
        vec![
            json!({"tytul": "positional arguments", "akcje": [akcja_pozycyjna("model")]}),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(&["-o", "--out"], "out", true, "str", Value::Null, Some("katalog wyników"), None),
                    akcja_opcji(&["--nazwa"], "nazwa", false, "str", Value::Null, Some("nazwa plików (domyślnie nazwa skryptu)"), None),
                    akcja_opcji(&["--formaty"], "formaty", false, "str", json!("step,stl,glb,3mf"), None, None),
                    akcja_opcji(&["--dokladnosc"], "dokladnosc", false, "float", json!(0.05), Some("odchyłka siatki STL/GLB/3MF w mm"), None),
                    akcja_opcji(&["--material"], "material", false, "str", json!("pla"), None, Some(WYBORY_MATERIALU.to_vec())),
                    akcja_opcji(&["--gestosc"], "gestosc", false, "float", Value::Null, Some("g/cm³ zamiast --material"), None),
                    akcja_flaga(&["--podglad"], "podglad", Some("od razu PNG z GLB (domyślny widok)")),
                    akcja_flaga(&["--mimo-bledow"], "mimo_bledow", Some("eksport także przy błędach kształtu (do obejrzenia)")),
                    akcja_opcji(&["--limit"], "limit", false, "int", json!(300), Some("sekundy na budowę"), None),
                    akcja_flaga(&["--json"], "json", None)
                ]
            }),
        ],
    );
    let podglad = podparser(
        "cad.py podglad",
        vec![
            json!({"tytul": "positional arguments", "akcje": [akcja_pozycyjna("glb")]}),
            json!({"tytul": "options", "akcje": widok_akcje("1600x1200")}),
        ],
    );
    let mut obrot_akcje = widok_akcje("1080x1080");
    obrot_akcje.push(akcja_opcji(&["--sekundy"], "sekundy", false, "float", json!(6), None, None));
    obrot_akcje.push(akcja_opcji(&["--fps"], "fps", false, "float", json!(30), None, None));
    let obrot = podparser(
        "cad.py obrot",
        vec![
            json!({"tytul": "positional arguments", "akcje": [akcja_pozycyjna("glb")]}),
            json!({"tytul": "options", "akcje": obrot_akcje}),
        ],
    );
    let stan = podparser(
        "cad.py stan",
        vec![json!({"tytul": "options", "akcje": [akcja_pomocy(), akcja_flaga(&["--json"], "json", None)]})],
    );
    let zainstaluj = podparser(
        "cad.py zainstaluj",
        vec![json!({"tytul": "options", "akcje": [akcja_pomocy(), akcja_flaga(&["--json"], "json", None)]})],
    );
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "cad.py",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "cmd",
                    "nargs": "A...",
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [
                        {"nazwa": "zbuduj", "aliasy": [], "pomoc": "skrypt build123d → STEP, STL, GLB, 3MF + raport (wymiary, objętość, masa)", "parser": zbuduj},
                        {"nazwa": "podglad", "aliasy": [], "pomoc": "GLB → PNG (Three.js w Chromium)", "parser": podglad},
                        {"nazwa": "obrot", "aliasy": [], "pomoc": "GLB → film MP4: model obraca się o 360°", "parser": obrot},
                        {"nazwa": "stan", "aliasy": [], "pomoc": "czy silnik CAD, podgląd i ffmpeg są na miejscu (albo pobiorą się przy użyciu)", "parser": stan},
                        {"nazwa": "zainstaluj", "aliasy": [], "pomoc": "instalacja natywna: silnik CAD teraz (z sumami), zamiast przy pierwszym `zbuduj`; Three.js do podglądu przychodzi z instalacją Jarva", "parser": zainstaluj}
                    ],
                    "akcja": "_SubParsersAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {"tytul": "options", "akcje": [akcja_pomocy()]}
        ]
    })
}

fn uruchom_pola(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("");
    if cmd == "zbuduj" {
        let zad = zadanie_modelu(pola)?;
        let podglad_flag = flag(pola, "podglad");
        let ma_glb = zad
            .get("formaty")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some("glb")));
        if podglad_flag && !ma_glb {
            return Err(BladSkryptu::blad("--podglad potrzebuje formatu glb"));
        }
        let limit = pola.get("limit").and_then(Value::as_i64).unwrap_or(300);
        let mut r = zbuduj(&zad, limit, None)?;
        let glb = r.get("pliki").and_then(|p| p.get("glb")).cloned();
        if podglad_flag && glb.as_ref().map(prawdziwa).unwrap_or(false)
            && let Some(glb_obj) = glb.as_ref().and_then(Value::as_object) {
                let plik_glb = glb_obj.get("plik").and_then(Value::as_str).unwrap_or("");
                let out = zad.get("out").and_then(Value::as_str).unwrap_or("");
                let nazwa = zad.get("nazwa").and_then(Value::as_str).unwrap_or("");
                let png = zlacz(&sciezka_z(out), &format!("{nazwa}.png"));
                let mut ns = Map::new();
                ns.insert("rozmiar".to_owned(), json!("1600x1200"));
                ns.insert("kat".to_owned(), json!(35));
                ns.insert("wysokosc".to_owned(), json!(25));
                ns.insert("kolor".to_owned(), Value::Null);
                ns.insert("tlo".to_owned(), Value::Null);
                ns.insert("przezroczyste".to_owned(), Value::Bool(false));
                ns.insert("siatka".to_owned(), Value::Bool(false));
                ns.insert("bez_krawedzi".to_owned(), Value::Bool(false));
                ns.insert("skala".to_owned(), json!(1));
                let widok = opcje_widoku(&ns)?;
                match podglad(Path::new(plik_glb), &png, &widok) {
                    Ok(wr) => {
                        if let Value::Object(mapa) = &mut r {
                            mapa.insert("podglad".to_owned(), Value::String(as_posix(&png)));
                        }
                        let ostrzezenia: Vec<String> = wr
                            .get("bledy")
                            .and_then(Value::as_array)
                            .map(|a| a.iter().map(|b| format!("podgląd: {}", tekst_pythona(b))).collect())
                            .unwrap_or_default();
                        if let Some(Value::Array(lista)) = r.get_mut("ostrzezenia") {
                            for o in ostrzezenia {
                                lista.push(Value::String(o));
                            }
                        }
                    }
                    Err(BladSkryptu::Blad(e)) => {
                        if let Some(Value::Array(lista)) = r.get_mut("ostrzezenia") {
                            lista.push(Value::String(format!("podgląd się nie udał: {e}")));
                        }
                    }
                    Err(inny) => return Err(inny),
                }
            }
        if flag(pola, "json") {
            wypisz_stdout(&format!("{}\n", dumps(&r, false, false, Some(2))));
        } else {
            wypisz_stdout(&wypisz_model(&r));
        }
        return Ok(if r.get("bledy").map(prawdziwa).unwrap_or(false) { 1 } else { 0 });
    }
    if cmd == "stan" {
        let r = stan()?;
        if flag(pola, "json") {
            wypisz_stdout(&format!("{}\n", dumps(&r, false, false, Some(2))));
        } else {
            wypisz_stdout(&format!("{}\n", opis_stanu(&r)));
        }
        return Ok(if stan_gotowy(&r) { 0 } else { 1 });
    }
    if cmd == "zainstaluj" {
        let py = cad_python(true)?;
        let mut r = Map::new();
        r.insert(
            "silnik".to_owned(),
            Value::String(as_posix(&system::pathlib(OsStr::new(&py)))),
        );
        let st = stan()?;
        r.insert("stan".to_owned(), st.clone());
        if flag(pola, "json") {
            wypisz_stdout(&format!("{}\n", dumps(&Value::Object(r), false, false, Some(2))));
        } else {
            wypisz_stdout(&format!("{}\n", opis_stanu(&st)));
        }
        return Ok(if stan_gotowy(&st) { 0 } else { 1 });
    }
    let widok = opcje_widoku(pola)?;
    let glb = _glb(pola.get("glb").and_then(Value::as_str).unwrap_or(""))?;
    let out = sciezka_z(pola.get("out").and_then(Value::as_str).unwrap_or(""));
    let r = if cmd == "podglad" {
        podglad(&glb, &out, &widok)?
    } else {
        let sekundy = pola.get("sekundy").cloned().unwrap_or(json!(6));
        let fps = pola.get("fps").cloned().unwrap_or(json!(30));
        obrot(&glb, &out, &widok, &sekundy, &fps)?
    };
    if flag(pola, "json") {
        wypisz_stdout(&format!("{}\n", dumps(&r, false, false, Some(2))));
    } else {
        let mut linia = format!("→ {}", as_posix(&out));
        if cmd == "obrot" {
            let klatek = r.get("klatek").map(tekst_pythona).unwrap_or_default();
            let sekundy = r.get("sekundy").cloned().unwrap_or(Value::Null);
            let sek_f = jako_f64(&sekundy).unwrap_or(0.0);
            linia.push_str(&format!(" ({klatek} klatek, {} s)", format_g(sek_f)));
        }
        linia.push('\n');
        if let Some(Value::Array(lista)) = r.get("bledy") {
            for b in lista {
                linia.push_str(&format!("! {}\n", tekst_pythona(b)));
            }
        }
        wypisz_stdout(&linia);
    }
    Ok(if r.get("bledy").map(prawdziwa).unwrap_or(false) { 1 } else { 0 })
}

/// Uruchamia `cad.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_stderr(&format!("✗ {blad}\n"));
            return 1;
        }
    };
    match uruchom_pola(&pola) {
        Ok(kod) => kod,
        Err(BladSkryptu::Blad(tekst)) => {
            wypisz_stderr(&format!("✗ {tekst}\n"));
            2
        }
        Err(BladSkryptu::Inny { typ, tekst }) => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {typ}: {tekst}\n"));
            1
        }
    }
}
