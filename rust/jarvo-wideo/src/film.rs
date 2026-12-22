//! `film.py`: krótki film z planu (lektor → ujęcia → napisy → muzyka → MP4), scenorys, narracja, lektor, głosy, cache.
//!
//! Port 1:1 `profiles/jarvo-wideo/scripts/film.py` bez Pythona i PyO3. FFmpeg/ffprobe i lektor idą przez
//! `crate::wideo_lib`, logika edytora HQ przez `crate::edytor`, narzędzia przez `crate::narzedzia`/`crate::util`.
//! Rysowanie arkuszy scenorysu (Pillow w Pythonie) jest natywne w `film_arkusz.rs` (surowy RGB + ffmpeg drawtext).

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha512};

use jarvo_argumenty::{parsuj_skrypt, WynikSkryptu};
use jarvo_rdzen::Blad;
use jarvo_rdzen::blad::Rodzaj;
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use crate::bledy::{traceback, wypisz_blad, BladSkryptu};
use crate::edytor::{self, Dane};
use crate::wideo_lib::{self, Word};

#[path = "film_stock.rs"]
mod stock;
#[path = "film_arkusz.rs"]
mod arkusz;

use arkusz::Karta;

const WORDS_PER_SEC: f64 = 2.5;
const SCENE_GAP: f64 = 0.18;
const TAIL: f64 = 0.6;
const MIN_SCENE: f64 = 1.2;
const XFADE: f64 = 0.35;

const PAUZY_DOMYSLNE: [(&str, f64); 5] = [
    ("wstep", 0.5),
    ("zdanie", 0.33),
    ("akapit", 1.0),
    ("rozdzial", 1.5),
    ("koniec", 1.5),
];
const ZAPAS_PRZED: f64 = 0.02;
const ZAPAS_PO: f64 = 0.06;
const CIECIE_PRZED: f64 = 0.25;
const SR_LEKTORA: f64 = 48000.0;
const SLOW_W_ZDANIU: usize = 20;
const ZNAKOW_W_NAPISIE: usize = 42;
const ZDAN_W_UJECIU: usize = 4;
const TEMPO_MAX: f64 = 2.7;
const UJECIE_MIN: f64 = 4.0;
const ROZDZIAL_MIN: f64 = 60.0;
const ROZDZIALY_OD: f64 = 180.0;

const SCENORYS_DALEJ: &str = "duże zlecenie (karta tak mówi, film flagowy albo dłuższy niż 60 s, płatne ujęcia AI): arkusze idą do \
właściciela przed finalnym renderem i czekasz na jego akceptację; małe: oglądasz je sam (vision_analyze), \
poprawiasz plan i dopiero renderujesz";

const ZNAKI_BRZEGU: &str = "\"'„”«»()[]";
const SKROTY: [&str; 26] = [
    "np", "m.in", "tj", "tzw", "ok", "godz", "ul", "r", "tys", "mln", "mld", "zł", "nr", "dr", "prof",
    "itd", "itp", "wg", "pt", "ww", "al", "św", "tel", "min", "sek", "proc",
];

static SCHEMAT: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("schematy/film.json")).expect("schemat film.json")
});

static RE_EMOJI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("[\u{1F000}-\u{1FAFF}\u{2600}-\u{27BF}\u{FE0F}]").expect("wzorzec emoji"));
static RE_NAZWA_CHWILI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[^\W\d][\w-]*$").expect("wzorzec nazwy chwili"));
static RE_AUTO_CHWILA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(u\d+|r\d+|start|koniec)([.].*)?$").expect("wzorzec automatycznej chwili"));
static RE_START_POWITANIE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(cześć|dzień dobry|witaj\w*|hej\b|w tym (filmie|odcinku|materiale)|dziś (opowiem|pokażę|powiem)|dzisiaj (opowiem|pokażę|powiem)|chcę (wam|ci) (opowiedzieć|pokazać))")
        .expect("wzorzec powitania")
});
static RE_START_DEFINICJA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[\w-]+(?:,? [\w-]+){0,3},? (to|oznacza|czyli|nazywamy|jest to)\b")
        .expect("wzorzec definicji")
});
static RE_AKAPIT_LISTA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(po (pierwsze|drugie|trzecie|czwarte|piąte)|kolejn\w*|następn\w*|ponadto|dodatkowo|poza tym|oprócz tego|warto (też|również)|(druga|trzecia|czwarta) rzecz)\b")
        .expect("wzorzec listy")
});
static RE_OPIS_OBRAZU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(na ekranie|jak widać|jak widzisz|widzisz tu\w*|tutaj widzimy|spójrz na|na (tym )?(wykresie|obrazku|zdjęciu|animacji|schemacie) (widać|widzisz))\b")
        .expect("wzorzec opisu obrazu")
});
static RE_KONIEC_STRESZCZA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(podsumowując|podsumowanie|reasumując|w skrócie|krótko mówiąc|tak więc|na koniec podsumujmy)\b")
        .expect("wzorzec streszczenia")
});
static RE_KILKA_ZDAN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(\S+)[.!?…]\s+[A-ZĄĆĘŁŃÓŚŹŻ0-9„"]"#).expect("wzorzec kilku zdań"));
static RE_CYFRY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d+$").expect("wzorzec cyfr"));
static RE_TOKEN_NARRACJA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{[^{}]*\}|\||[^\s{}|]+|[{}]").expect("wzorzec tokenów narracji"));
static RE_SILENCE_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"silence_start: (-?[\d.]+)").expect("wzorzec silence_start"));
static RE_SILENCE_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"silence_end: ([\d.]+)").expect("wzorzec silence_end"));
static RE_SCENA_NR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bscena \d+\b").expect("wzorzec sceny"));
static RE_SEC_HTML: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(<section\b[^>]*?\bdata-start=")([\d.]+)("[^>]*?\bdata-duration=")([\d.]+)(")"#)
        .expect("wzorzec sekcji HTML")
});

static KNOWLEDGE: LazyLock<PathBuf> = LazyLock::new(|| {
    if let Some(k) = std::env::var_os("JARVO_KNOWLEDGE_DIR").filter(|v| !v.is_empty()) {
        return system::pathlib(k.as_os_str());
    }
    if let Some(d) = std::env::var_os("JARVO_DATA_DIR").filter(|v| !v.is_empty()) {
        return system::pathlib(d.as_os_str()).join("knowledge");
    }
    PathBuf::from("knowledge")
});

static HERE: LazyLock<PathBuf> = LazyLock::new(|| {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(repo)
            .join("profiles")
            .join("jarvo-wideo")
            .join("scripts");
        if p.is_dir() {
            return edytor::resolve_sciezki(&p);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            let p = korzen
                .join("profiles")
                .join("jarvo-wideo")
                .join("scripts");
            if p.is_dir() {
                return edytor::resolve_sciezki(&p);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            let p = korzen
                .join("profiles")
                .join("jarvo-wideo")
                .join("scripts");
            if p.is_dir() {
                return edytor::resolve_sciezki(&p);
            }
        }
    }
    edytor::resolve_sciezki(Path::new("profiles/jarvo-wideo/scripts"))
});

static BIBLIOTEKA_MUZYKI: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    let here = &*HERE;
    let Some(korzen) = here.ancestors().nth(3) else {
        return None;
    };
    let kandydaci = [
        here.join("dzwieki").join("muzyka"),
        korzen
            .join("hq")
            .join("web")
            .join("dzwieki")
            .join("muzyka"),
    ];
    kandydaci.into_iter().find(|d| d.is_dir())
});

// ------------------------------------------------------------------ pomocnicze

fn log(msg: &str) {
    eprintln!("{msg}");
}

fn sciezka(s: &str) -> PathBuf {
    system::pathlib(OsStr::new(s))
}

fn nazwa_pliku(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn rodzic_zwykly(p: &Path) -> PathBuf {
    edytor::rodzic_sciezki(p)
}

fn dolacz(rodzic: &Path, dziecko: &str) -> PathBuf {
    if rodzic.as_os_str().is_empty() || rodzic == Path::new(".") {
        PathBuf::from(dziecko)
    } else {
        rodzic.join(dziecko)
    }
}

fn ze_sufiksem(p: &Path, sufiks: &str) -> PathBuf {
    let nazwa = edytor::nazwa_sciezki(p);
    let obecny = edytor::sufiks_sciezki(p);
    let nowa = if obecny.is_empty() {
        format!("{nazwa}{sufiks}")
    } else {
        format!("{}{}", &nazwa[..nazwa.len() - obecny.len()], sufiks)
    };
    edytor::z_nazwa(p, &nowa)
}

fn num_i(x: i64) -> Value {
    Value::Number(Number::from(x))
}

fn num_f64(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn round_f64(x: f64, n: usize) -> Value {
    num_f64(edytor::zaokraglij(x, n))
}

fn array_str(v: &[String]) -> Value {
    Value::Array(v.iter().cloned().map(Value::String).collect())
}

fn blad_ff(e: Blad) -> BladSkryptu {
    match e {
        Blad::Komunikat {
            rodzaj: Rodzaj::Runtime,
            tekst,
        } => BladSkryptu::Traceback {
            typ: "FFError".to_owned(),
            tekst,
        },
        inne => BladSkryptu::from(inne),
    }
}

fn jako_obiekt<'a>(v: &'a Value) -> Result<&'a Map<String, Value>, BladSkryptu> {
    v.as_object().ok_or_else(|| {
        traceback(
            "AttributeError",
            format!("'{}' object has no attribute 'get'", fjson::typ_pythona(v)),
        )
    })
}


fn mapa_albo_pusty(v: Option<&Value>) -> Result<Map<String, Value>, BladSkryptu> {
    match v {
        None => Ok(Map::new()),
        Some(Value::Object(m)) => Ok(m.clone()),
        Some(inne) if !fjson::prawdziwa(inne) => Ok(Map::new()),
        Some(inne) => Err(traceback(
            "AttributeError",
            format!(
                "'{}' object has no attribute 'get'",
                fjson::typ_pythona(inne)
            ),
        )),
    }
}

fn str_pola(m: &Map<String, Value>, k: &str, domyslna: &str) -> String {
    match m.get(k) {
        Some(v) => fjson::tekst_pythona(v),
        None => domyslna.to_owned(),
    }
}

fn pole_tekst(pola: &Map<String, Value>, k: &str) -> Result<String, BladSkryptu> {
    pola.get(k)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| traceback("KeyError", format!("'{k}'")))
}

fn pole_tekst_opt(pola: &Map<String, Value>, k: &str) -> Option<String> {
    pola.get(k).and_then(Value::as_str).map(str::to_owned)
}

fn pole_flag(pola: &Map<String, Value>, k: &str) -> bool {
    pola.get(k).is_some_and(fjson::prawdziwa)
}

fn pole_f64_opt(pola: &Map<String, Value>, k: &str) -> Option<f64> {
    pola.get(k).and_then(|v| {
        v.as_f64()
            .or_else(|| v.as_i64().map(|x| x as f64))
            .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
    })
}

fn float_v(v: &Value) -> Result<f64, BladSkryptu> {
    edytor::float_z_dane(&edytor::dane_z_json(v)).map_err(BladSkryptu::from)
}

fn int_v(v: &Value) -> Result<i64, BladSkryptu> {
    edytor::int_z_dane(&edytor::dane_z_json(v)).map_err(BladSkryptu::from)
}

fn float_truthy(v: Option<&Value>, domyslna: f64) -> Result<f64, BladSkryptu> {
    match v {
        Some(x) if fjson::prawdziwa(x) => float_v(x),
        _ => Ok(domyslna),
    }
}

fn float_arg(s: &str) -> Result<f64, BladSkryptu> {
    edytor::float_z_dane(&Dane::Str(s.to_owned())).map_err(BladSkryptu::from)
}

fn path_tekst(v: &Value) -> Result<String, BladSkryptu> {
    v.as_str().map(str::to_owned).ok_or_else(|| {
        traceback(
            "TypeError",
            format!(
                "expected str, bytes or os.PathLike object, not {}",
                fjson::typ_pythona(v)
            ),
        )
    })
}

fn resolve(path: &str, plan_dir: &Path) -> Result<PathBuf, BladSkryptu> {
    let p = system::rozwin_dom(OsStr::new(path)).map_err(BladSkryptu::from)?;
    if p.is_absolute() {
        return Ok(system::pathlib(p.as_os_str()));
    }
    let cwd = std::env::current_dir().map_err(|e| BladSkryptu::from(Blad::bez_sciezki(e)))?;
    for base in [cwd.clone(), plan_dir.to_path_buf()] {
        let kandydat = base.join(&p);
        if kandydat.exists() {
            return Ok(edytor::resolve_sciezki(&system::pathlib(
                kandydat.as_os_str(),
            )));
        }
    }
    Ok(edytor::resolve_sciezki(&system::pathlib(
        cwd.join(&p).as_os_str(),
    )))
}

fn utworz_katalog(p: &Path) -> Result<(), BladSkryptu> {
    fs::create_dir_all(p).map_err(|e| BladSkryptu::from(Blad::systemu(e, p)))
}

fn utworz_rodzica(p: &Path) -> Result<(), BladSkryptu> {
    if let Some(rodzic) = p.parent() {
        if !rodzic.as_os_str().is_empty() && rodzic != Path::new(".") && !rodzic.is_dir() {
            fs::create_dir_all(rodzic).map_err(|e| BladSkryptu::from(Blad::systemu(e, rodzic)))?;
        }
    }
    Ok(())
}

fn czytaj_tekst(p: &Path) -> Result<String, BladSkryptu> {
    przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)
}

fn czytaj_tekst_lossy(p: &Path) -> Result<String, BladSkryptu> {
    let dane = fs::read(p).map_err(|e| BladSkryptu::from(Blad::systemu(e, p)))?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

fn czytaj_json(p: &Path) -> Result<Value, BladSkryptu> {
    let tekst = czytaj_tekst(p)?;
    parsuj_json(&tekst).map_err(BladSkryptu::from)
}

fn zapisz_tekst(p: &Path, tekst: &str) -> Result<(), BladSkryptu> {
    przenosne::zapisz_platformowo(p, tekst).map_err(BladSkryptu::from)
}

fn zapisz_json(p: &Path, data: &Value) -> Result<(), BladSkryptu> {
    wideo_lib::write_json(p, data).map_err(BladSkryptu::from)
}

fn skopiuj2(src: &Path, dst: &Path) -> Result<PathBuf, BladSkryptu> {
    let target = if dst.is_dir() {
        let nazwa = src.file_name().ok_or_else(|| {
            traceback(
                "IsADirectoryError",
                format!("{}", edytor::tekst_sciezki(src)),
            )
        })?;
        dst.join(nazwa)
    } else {
        dst.to_path_buf()
    };
    fs::copy(src, &target).map(|_| target.clone()).map_err(|e| {
        let p = if e.kind() == std::io::ErrorKind::NotFound {
            src
        } else {
            target.as_path()
        };
        BladSkryptu::from(Blad::systemu(e, p))
    })?;
    Ok(target)
}

fn ogon_linii(tekst: &str, ile: usize) -> String {
    let tekst = system::py_strip(tekst);
    if tekst.is_empty() {
        return String::new();
    }
    let linie: Vec<&str> = tekst.lines().collect();
    let start = linie.len().saturating_sub(ile);
    linie[start..].join("\n")
}

fn sys_executable() -> String {
    if let Ok(py) = std::env::var("JARVO_HERMES_PYTHON") {
        if !py.is_empty() {
            return py;
        }
    }
    let nazwa = if cfg!(windows) { "python" } else { "python3" };
    system::ktory(OsStr::new(nazwa), None)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| nazwa.to_owned())
}

fn czy_os_error(typ: &str) -> bool {
    matches!(
        typ,
        "OSError"
            | "FileNotFoundError"
            | "PermissionError"
            | "IsADirectoryError"
            | "NotADirectoryError"
            | "FileExistsError"
            | "BlockingIOError"
    )
}

// ------------------------------------------------------------------ plan

fn deep_merge(base: &Value, over: &Value) -> Value {
    if let (Value::Object(b), Value::Object(o)) = (base, over) {
        let mut out = b.clone();
        for (k, v) in o {
            if let Some(bv) = b.get(k) {
                out.insert(k.clone(), deep_merge(bv, v));
            } else {
                out.insert(k.clone(), v.clone());
            }
        }
        Value::Object(out)
    } else {
        over.clone()
    }
}

fn warianty_lista(plan: &Map<String, Value>) -> Result<Vec<Value>, BladSkryptu> {
    match plan.get("warianty") {
        None => Ok(Vec::new()),
        Some(Value::Array(a)) => Ok(a.clone()),
        Some(Value::String(s)) => Ok(s
            .chars()
            .map(|c| Value::String(c.to_string()))
            .collect()),
        Some(Value::Object(m)) => Ok(m
            .keys()
            .map(|k| Value::String(k.clone()))
            .collect()),
        Some(inne) => Err(traceback(
            "TypeError",
            format!("'{}' object is not iterable", fjson::typ_pythona(inne)),
        )),
    }
}

fn variant_names(plan: &Map<String, Value>) -> Result<Vec<String>, BladSkryptu> {
    let mut out: Vec<String> = vec![plan
        .get("nazwa_bazowa")
        .map(fjson::tekst_pythona)
        .unwrap_or_else(|| "A".to_owned())];
    for item in warianty_lista(plan)? {
        let o = jako_obiekt(&item)?;
        out.push(
            o.get("nazwa")
                .map(fjson::tekst_pythona)
                .unwrap_or_else(|| "None".to_owned()),
        );
    }
    Ok(out)
}

fn variant_plan(plan: &Map<String, Value>, name: &str) -> Result<Map<String, Value>, BladSkryptu> {
    let mut base = Map::new();
    for (k, v) in plan {
        if k != "warianty" {
            base.insert(k.clone(), v.clone());
        }
    }
    let bazowa = plan
        .get("nazwa_bazowa")
        .cloned()
        .unwrap_or_else(|| Value::String("A".to_owned()));
    if name.is_empty() || bazowa.as_str() == Some(name) {
        return Ok(base);
    }
    let warianty = warianty_lista(plan)?;
    let mut znaleziony: Option<Map<String, Value>> = None;
    for v in &warianty {
        let o = jako_obiekt(v)?;
        let nazwa = o
            .get("nazwa")
            .map(fjson::tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        if nazwa == name {
            znaleziony = Some(o.clone());
            break;
        }
    }
    let Some(var) = znaleziony else {
        let nazwy = variant_names(plan)?;
        return Err(BladSkryptu::SystemExit(format!(
            "Brak wariantu {} w planie (są: {})",
            system::repr_napisu(name),
            nazwy.join(", ")
        )));
    };
    let mut over = Map::new();
    for (k, v) in &var {
        if k != "nazwa" && k != "sceny" {
            over.insert(k.clone(), v.clone());
        }
    }
    let merged = deep_merge(&Value::Object(base.clone()), &Value::Object(over));
    let mut out = match merged {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    match var.get("sceny") {
        Some(Value::Array(sc)) => {
            out.insert("sceny".to_owned(), Value::Array(sc.clone()));
        }
        Some(Value::Object(sc)) => {
            let scenes_val = base
                .get("sceny")
                .ok_or_else(|| traceback("KeyError", "'sceny'"))?;
            let mut scenes = scenes_val
                .as_array()
                .ok_or_else(|| traceback("TypeError", "sceny muszą być listą"))?
                .clone();
            for (k, v) in sc {
                let i = int_v(&Value::String(k.clone()))? - 1;
                if i < 0 || i as usize >= scenes.len() {
                    return Err(BladSkryptu::SystemExit(format!(
                        "Wariant {name}: scena {k} nie istnieje (jest {})",
                        scenes.len()
                    )));
                }
                let nowa = deep_merge(&scenes[i as usize], v);
                scenes[i as usize] = nowa;
            }
            out.insert("sceny".to_owned(), Value::Array(scenes));
        }
        _ => {}
    }
    Ok(out)
}

fn voice_cfg(plan: &Map<String, Value>) -> Result<Option<Map<String, Value>>, BladSkryptu> {
    let v = plan.get("lektor").cloned().unwrap_or_else(|| Value::Object(Map::new()));
    if matches!(v, Value::Bool(false)) {
        return Ok(None);
    }
    if let Value::Object(m) = &v {
        if m.get("wylacz").is_some_and(fjson::prawdziwa) {
            return Ok(None);
        }
    }
    let mut mapa = match v {
        Value::Object(m) => m,
        Value::Null => Map::new(),
        inne if !fjson::prawdziwa(&inne) => Map::new(),
        inne => {
            return Err(traceback(
                "TypeError",
                format!(
                    "'{}' object is not iterable",
                    fjson::typ_pythona(&inne)
                ),
            ));
        }
    };
    if !mapa.contains_key("glos") {
        mapa.insert(
            "glos".to_owned(),
            Value::String(wideo_lib::DEFAULT_VOICE.to_owned()),
        );
    }
    if !mapa.contains_key("tempo") {
        mapa.insert("tempo".to_owned(), Value::String("+0%".to_owned()));
    }
    if !mapa.contains_key("glosnosc") {
        mapa.insert("glosnosc".to_owned(), Value::String("+0%".to_owned()));
    }
    if !mapa.contains_key("wysokosc") {
        mapa.insert("wysokosc".to_owned(), Value::String("+0Hz".to_owned()));
    }
    Ok(Some(mapa))
}

fn formats_of(plan: &Map<String, Value>, override_: Option<&str>) -> Result<Vec<String>, BladSkryptu> {
    let mut fm: Vec<Value> = if let Some(o) = override_.filter(|s| !s.is_empty()) {
        o.split(',')
            .map(|s| Value::String(s.to_owned()))
            .collect()
    } else {
        match plan.get("formaty").filter(|v| fjson::prawdziwa(v)) {
            Some(Value::Array(a)) => a.clone(),
            Some(Value::String(s)) => s
                .chars()
                .map(|c| Value::String(c.to_string()))
                .collect(),
            Some(Value::Object(m)) => m
                .keys()
                .map(|k| Value::String(k.clone()))
                .collect(),
            Some(inne) => {
                return Err(traceback(
                    "TypeError",
                    format!("'{}' object is not iterable", fjson::typ_pythona(inne)),
                ));
            }
            None => vec![plan
                .get("format")
                .cloned()
                .unwrap_or_else(|| Value::String("9:16".to_owned()))],
        }
    };
    let mut out: Vec<String> = Vec::new();
    for f in fm.drain(..) {
        let s = f.as_str().ok_or_else(|| {
            traceback(
                "AttributeError",
                format!(
                    "'{}' object has no attribute 'strip'",
                    fjson::typ_pythona(&f)
                ),
            )
        })?;
        let oczyszczony = system::py_strip(s);
        if oczyszczony.is_empty() {
            continue;
        }
        out.push(oczyszczony.replace('x', ":"));
    }
    for f in &out {
        wideo_lib::parse_format(f).map_err(BladSkryptu::from)?;
    }
    Ok(out)
}

fn ruch_zoom(ruch: &str) -> Option<f64> {
    match ruch {
        "zoom" => Some(1.12),
        "oddal" => Some(1.12),
        "panorama" => Some(1.10),
        "brak" => Some(1.0),
        _ => None,
    }
}

fn wymiary_zdjecia(path: &Path) -> Option<(i64, i64)> {
    let v = wideo_lib::probe(path).ok()?;
    let video = v.get("video").and_then(Value::as_object)?;
    let w = video
        .get("width")
        .and_then(|x| edytor::int_z_dane(&edytor::dane_z_json(x)).ok())?;
    let h = video
        .get("height")
        .and_then(|x| edytor::int_z_dane(&edytor::dane_z_json(x)).ok())?;
    Some((w, h))
}

fn photo_warnings(i: usize, path: &Path, ruch: &Value, fmts: &[String]) -> Vec<String> {
    let ruch_str = match ruch.as_str() {
        Some(s) => s,
        None => {
            return vec![format!(
                "scena {i}: `ruch` {} nieznany (zoom | oddal | panorama | brak); użyję zoom",
                fjson::repr_wartosci(ruch)
            )];
        }
    };
    let Some(zoom) = ruch_zoom(ruch_str) else {
        return vec![format!(
            "scena {i}: `ruch` {} nieznany (zoom | oddal | panorama | brak); użyję zoom",
            fjson::repr_wartosci(ruch)
        )];
    };
    let Some((iw, ih)) = wymiary_zdjecia(path) else {
        return Vec::new();
    };
    if iw <= 0 || ih <= 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for f in fmts {
        let Some((w, h)) = wideo_lib::FORMATS
            .iter()
            .find(|(k, _)| *k == f.as_str())
            .map(|(_, wh)| *wh)
        else {
            continue;
        };
        let skala = (w as f64 / iw as f64).max(h as f64 / ih as f64) * zoom;
        if skala > 1.05 {
            let potrzeba = format!(
                "{}×{}",
                (w as f64 * zoom).ceil() as i64,
                (h as f64 * zoom).ceil() as i64
            );
            let dodatek = if ruch_str == "brak" {
                ""
            } else {
                " albo `ruch: brak`"
            };
            out.push(format!(
                "scena {i}: zdjęcie {iw}×{ih} przy ruchu „{ruch_str}” w {f} rozciągnięte {skala:.2}× (miękki obraz); daj co najmniej {potrzeba} (zrzut strony w 2×){dodatek}"
            ));
        }
    }
    out
}

fn marka_jarvo(marka: &Map<String, Value>) -> bool {
    let nazwa = marka
        .get("nazwa")
        .filter(|v| fjson::prawdziwa(v))
        .map(fjson::tekst_pythona)
        .unwrap_or_default();
    let nazwa = system::py_strip(&nazwa).to_lowercase();
    matches!(nazwa.as_str(), "jarvo" | "jarvo.pl" | "www.jarvo.pl")
}

fn logo_marki(plan: &Map<String, Value>, plan_dir: &Path) -> Result<Option<PathBuf>, BladSkryptu> {
    let marka_val = plan
        .get("marka")
        .filter(|v| fjson::prawdziwa(v))
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let marka = jako_obiekt(&marka_val)?;
    let podane = match marka.get("logo") {
        Some(v) if fjson::prawdziwa(v) => {
            let s = path_tekst(v)?;
            Some(resolve(&s, plan_dir)?)
        }
        _ => None,
    };
    if !marka_jarvo(marka) {
        if let Some(p) = &podane {
            if !p.is_file() {
                return Err(traceback(
                    "ValueError",
                    format!("marka.logo nie istnieje: {}", edytor::tekst_sciezki(p)),
                ));
            }
        }
        return Ok(podane);
    }
    let here = &*HERE;
    let mut logo = here.join("jarvo-logo.svg");
    let parent_nazwa = here
        .parent()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let grand_nazwa = here
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if parent_nazwa == "jarvo-wideo" && grand_nazwa == "profiles" && !logo.exists() {
        if let Some(korzen) = here.ancestors().nth(3) {
            logo = korzen.join("site").join("assets").join("logo.svg");
        }
    }
    if !logo.is_file() {
        return Err(traceback(
            "ValueError",
            "Brak znaku JARVO z jarvo.pl w tym wydaniu. Wstrzymaj generację.",
        ));
    }
    let meta_logo =
        fs::metadata(&logo).map_err(|e| BladSkryptu::from(Blad::systemu(e, &logo)))?;
    if meta_logo.len() == 0 {
        return Err(traceback(
            "ValueError",
            "Brak znaku JARVO z jarvo.pl w tym wydaniu. Wstrzymaj generację.",
        ));
    }
    if let Some(p) = &podane {
        let zly = || {
            traceback(
                "ValueError",
                "marka.logo nie jest oryginalnym znakiem JARVO z jarvo.pl",
            )
        };
        if !p.is_file() {
            return Err(zly());
        }
        let meta_p =
            fs::metadata(p).map_err(|e| BladSkryptu::from(Blad::systemu(e, p)))?;
        if meta_p.len() != meta_logo.len() {
            return Err(zly());
        }
        let dane_p = fs::read(p).map_err(|e| BladSkryptu::from(Blad::systemu(e, p)))?;
        let dane_l = fs::read(&logo).map_err(|e| BladSkryptu::from(Blad::systemu(e, &logo)))?;
        if dane_p != dane_l {
            return Err(zly());
        }
    }
    Ok(Some(logo))
}

fn check_plan(plan: &Map<String, Value>, plan_dir: &Path) -> Result<Value, BladSkryptu> {
    let mut errors: Vec<String> = Vec::new();
    let mut warns: Vec<String> = Vec::new();
    let scenes_val = plan.get("sceny");
    let scenes: &[Value] = match scenes_val {
        Some(Value::Array(a)) if !a.is_empty() => a.as_slice(),
        _ => {
            let mut m = Map::new();
            m.insert("ok".to_owned(), Value::Bool(false));
            m.insert(
                "bledy".to_owned(),
                array_str(&["plan bez listy `sceny`".to_owned()]),
            );
            m.insert("ostrzezenia".to_owned(), Value::Array(Vec::new()));
            m.insert("szacunek_s".to_owned(), num_i(0));
            return Ok(Value::Object(m));
        }
    };
    let fmts = match formats_of(plan, None) {
        Ok(f) => f,
        Err(BladSkryptu::SystemExit(msg)) => {
            errors.push(msg);
            vec!["9:16".to_owned()]
        }
        Err(e) => return Err(e),
    };
    let voice = voice_cfg(plan)?;
    if let Some(v) = &voice {
        let glos_s = v
            .get("glos")
            .map(fjson::tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        let glos_low = glos_s.to_lowercase();
        if !glos_low.starts_with("pl-") && !v.get("plik").is_some_and(fjson::prawdziwa) {
            warns.push(format!(
                "lektor {glos_s}: to nie jest polski głos (pl-PL-Matcha-Meski / pl-PL-Matcha-Damski, Edge: pl-PL-MarekNeural / pl-PL-ZofiaNeural)"
            ));
        }
        if let Some(plik_v) = v.get("plik").filter(|x| fjson::prawdziwa(x)) {
            let s = path_tekst(plik_v)?;
            if !resolve(&s, plan_dir)?.exists() {
                errors.push(format!(
                    "lektor.plik nie istnieje: {}",
                    fjson::tekst_pythona(plik_v)
                ));
            }
        }
    }
    let mut need_stock = false;
    let mut total = 0.0f64;
    for (idx, s) in scenes.iter().enumerate() {
        let i = idx + 1;
        let scene = jako_obiekt(s)?;
        let text = system::py_strip(&str_pola(scene, "tekst", "")).to_owned();
        if voice.is_some()
            && !voice
                .as_ref()
                .and_then(|v| v.get("plik"))
                .is_some_and(fjson::prawdziwa)
            && text.is_empty()
        {
            errors.push(format!(
                "scena {i}: brak `tekst` (lektor jest włączony)"
            ));
        }
        if voice.is_none() && !scene.get("czas").is_some_and(fjson::prawdziwa) {
            warns.push(format!(
                "scena {i}: bez lektora, a bez `czas`; przyjmuję 3 s"
            ));
        }
        let n = system::py_split(&text).count();
        let est = if voice.is_some() {
            (n as f64 / WORDS_PER_SEC + SCENE_GAP).max(MIN_SCENE)
        } else {
            float_truthy(scene.get("czas"), 3.0)?
        };
        let czas = float_truthy(scene.get("czas"), 0.0)?;
        total += est.max(czas);
        if i == 1 && n > 12 {
            warns.push(format!(
                "hook (scena 1) ma {n} słów: skróć do ≤ 12 (pierwsze 2 s decydują)"
            ));
        }
        if n > 22 {
            warns.push(format!(
                "scena {i}: {n} słów; podziel na dwie (jedna myśl na scenę)"
            ));
        }
        let tekst_ekranowy = str_pola(scene, "tekst_ekranowy", "");
        if RE_EMOJI.is_match(&format!("{text}{tekst_ekranowy}")) {
            warns.push(format!(
                "scena {i}: emoji w tekście albo tekście ekranowym (w napisach będą puste kratki); usuń"
            ));
        }
        let uj = mapa_albo_pusty(scene.get("ujecie"))?;
        let kinds: Vec<&str> = ["stock", "stock_id", "plik", "kolor"]
            .iter()
            .copied()
            .filter(|k| uj.get(*k).is_some_and(fjson::prawdziwa))
            .collect();
        if kinds.len() != 1 {
            errors.push(format!(
                "scena {i}: `ujecie` musi mieć dokładnie jedno z: stock, stock_id, plik, kolor"
            ));
        } else {
            match kinds[0] {
                "plik" => {
                    let Some(plik_v) = uj.get("plik") else {
                        continue;
                    };
                    let plik_s = path_tekst(plik_v)?;
                    let resolved = resolve(&plik_s, plan_dir)?;
                    if !resolved.exists() {
                        errors.push(format!(
                            "scena {i}: plik nie istnieje: {}",
                            fjson::tekst_pythona(plik_v)
                        ));
                    } else if wideo_lib::is_image(&resolved) {
                        let ruch = uj
                            .get("ruch")
                            .cloned()
                            .unwrap_or_else(|| Value::String("zoom".to_owned()));
                        warns.extend(photo_warnings(i, &resolved, &ruch, &fmts));
                    }
                }
                "kolor" => {
                    let Some(kolor_v) = uj.get("kolor") else {
                        continue;
                    };
                    let s_kolor = kolor_v.as_str().ok_or_else(|| {
                        traceback(
                            "AttributeError",
                            format!(
                                "'{}' object has no attribute 'lstrip'",
                                fjson::typ_pythona(kolor_v)
                            ),
                        )
                    })?;
                    match wideo_lib::hex_to_ass(s_kolor, 0) {
                        Ok(_) => {}
                        Err(e) => {
                            let bs = BladSkryptu::from(e);
                            match bs {
                                BladSkryptu::SystemExit(msg) => {
                                    errors.push(format!("scena {i}: {msg}"));
                                }
                                inne => return Err(inne),
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if kinds.first().is_some_and(|k| *k == "stock" || *k == "stock_id") {
            need_stock = true;
        }
        let koniec = uj
            .get("koniec")
            .cloned()
            .unwrap_or_else(|| Value::String("petla".to_owned()));
        if !matches!(koniec.as_str(), Some("petla") | Some("stop")) {
            errors.push(format!(
                "scena {i}: `ujecie.koniec` = petla | stop (stop: animacja z kodu zatrzymuje się na ostatniej klatce)"
            ));
        }
        if let Some(k) = scene.get("chwila") {
            if !matches!(k, Value::Null) {
                let zla = match k {
                    Value::Number(n) => n.as_f64().map(|x| x < 0.0).unwrap_or(false),
                    _ => true,
                };
                if zla {
                    errors.push(format!(
                        "scena {i}: `chwila` to sekunda sceny pokazana w scenorysie (liczba od 0)"
                    ));
                }
            }
        }
    }
    if need_stock {
        let ma_klucz = ["PEXELS_API_KEY", "PIXABAY_API_KEY"]
            .iter()
            .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
        if !ma_klucz {
            errors.push(
                "sceny ze `stock`, a brak PEXELS_API_KEY / PIXABAY_API_KEY (darmowe; dashboard → Keys). \
Bez klucza: ujęcia z AI (`plik`), własne pliki albo `kolor`."
                    .to_owned(),
            );
        }
    }
    let mus_val = plan
        .get("muzyka")
        .filter(|v| fjson::prawdziwa(v))
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    if let Value::Object(mus) = &mus_val {
        if let Some(plik_v) = mus.get("plik") {
            let wyjatki = matches!(plik_v, Value::Null)
                || matches!(plik_v.as_str(), Some("") | Some("brak") | Some("losowa"));
            if !wyjatki {
                let s = path_tekst(plik_v)?;
                if !resolve(&s, plan_dir)?.exists() {
                    errors.push(format!(
                        "muzyka.plik nie istnieje: {}",
                        fjson::tekst_pythona(plik_v)
                    ));
                }
            }
        }
    }
    match logo_marki(plan, plan_dir) {
        Ok(_) => {}
        Err(BladSkryptu::Traceback { typ, tekst })
            if typ == "ValueError" || czy_os_error(&typ) =>
        {
            errors.push(tekst);
        }
        Err(e) => return Err(e),
    }
    total += TAIL;
    for f in &fmts {
        let limit = match f.as_str() {
            "9:16" => 90,
            "1:1" => 120,
            "4:5" => 120,
            "16:9" => 600,
            _ => 600,
        };
        if total > limit as f64 {
            warns.push(format!(
                "szacunek {total:.0} s > {limit} s dla {f}: krótszy scenariusz utrzyma widza"
            ));
        }
    }
    let mut names = match variant_names(plan) {
        Ok(n) => n,
        Err(BladSkryptu::SystemExit(msg)) => {
            errors.push(msg);
            Vec::new()
        }
        Err(BladSkryptu::Traceback { typ, tekst })
            if typ == "ValueError" || czy_os_error(&typ) =>
        {
            errors.push(tekst);
            Vec::new()
        }
        Err(e) => return Err(e),
    };
    let mut przerwane = false;
    for n in names.iter().skip(1) {
        let vplan = match variant_plan(plan, n) {
            Ok(v) => v,
            Err(BladSkryptu::SystemExit(msg)) => {
                errors.push(msg);
                przerwane = true;
                break;
            }
            Err(BladSkryptu::Traceback { typ, tekst })
                if typ == "ValueError" || czy_os_error(&typ) =>
            {
                errors.push(tekst);
                przerwane = true;
                break;
            }
            Err(e) => return Err(e),
        };
        match logo_marki(&vplan, plan_dir) {
            Ok(_) => {}
            Err(BladSkryptu::SystemExit(msg)) => {
                errors.push(msg);
                przerwane = true;
                break;
            }
            Err(BladSkryptu::Traceback { typ, tekst })
                if typ == "ValueError" || czy_os_error(&typ) =>
            {
                errors.push(tekst);
                przerwane = true;
                break;
            }
            Err(e) => return Err(e),
        }
    }
    if przerwane {
        names = Vec::new();
    }
    let mut out = Map::new();
    out.insert("ok".to_owned(), Value::Bool(errors.is_empty()));
    out.insert("bledy".to_owned(), array_str(&errors));
    out.insert("ostrzezenia".to_owned(), array_str(&warns));
    out.insert("szacunek_s".to_owned(), round_f64(total, 1));
    out.insert("sceny".to_owned(), num_i(scenes.len() as i64));
    out.insert("formaty".to_owned(), array_str(&fmts));
    out.insert("warianty".to_owned(), array_str(&names));
    Ok(Value::Object(out))
}

// ------------------------------------------------------------------ losowanie muzyki (random.Random)

struct PyRandom {
    mt: [u32; 624],
    index: usize,
}

impl PyRandom {
    fn z_seedu(seed: &[u8]) -> Self {
        let mut dane = Vec::with_capacity(seed.len() + 64);
        dane.extend_from_slice(seed);
        let hash = Sha512::digest(seed);
        dane.extend_from_slice(hash.as_slice());
        let mut rev: Vec<u8> = dane.iter().rev().copied().collect();
        while rev.last() == Some(&0) {
            rev.pop();
        }
        if rev.is_empty() {
            rev.push(0);
        }
        while rev.len() % 4 != 0 {
            rev.push(0);
        }
        let mut key: Vec<u32> = Vec::with_capacity(rev.len() / 4);
        for chunk in rev.chunks_exact(4) {
            key.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        let mut rng = PyRandom {
            mt: [0u32; 624],
            index: 624,
        };
        rng.init_genrand();
        rng.init_by_array(&key);
        rng
    }

    fn z_wartosci(v: &Value) -> Self {
        match v {
            Value::String(s) => PyRandom::z_seedu(s.as_bytes()),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    let mut abs = i.unsigned_abs();
                    let mut key: Vec<u32> = Vec::new();
                    if abs == 0 {
                        key.push(0);
                    } else {
                        while abs > 0 {
                            key.push((abs & 0xffff_ffff) as u32);
                            abs >>= 32;
                        }
                    }
                    let mut rng = PyRandom {
                        mt: [0u32; 624],
                        index: 624,
                    };
                    rng.init_genrand();
                    rng.init_by_array(&key);
                    rng
                } else {
                    PyRandom::z_seedu(fjson::tekst_pythona(v).as_bytes())
                }
            }
            Value::Null => {
                let nanos = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos() as u64)
                    .unwrap_or(0);
                let mut dane = Vec::new();
                dane.extend_from_slice(&nanos.to_le_bytes());
                dane.extend_from_slice(&(std::process::id() as u64).to_le_bytes());
                PyRandom::z_seedu(&dane)
            }
            inne => PyRandom::z_seedu(fjson::tekst_pythona(inne).as_bytes()),
        }
    }

    fn init_genrand(&mut self) {
        self.mt[0] = 19650218;
        for i in 1..624 {
            self.mt[i] = 1812433253u32
                .wrapping_mul(self.mt[i - 1] ^ (self.mt[i - 1] >> 30))
                .wrapping_add(i as u32);
        }
    }

    fn init_by_array(&mut self, key: &[u32]) {
        if key.is_empty() {
            return;
        }
        let mut i = 1usize;
        let mut j = 0usize;
        let mut k = 624.max(key.len());
        while k > 0 {
            self.mt[i] = (self.mt[i]
                ^ (self.mt[i - 1] ^ (self.mt[i - 1] >> 30)).wrapping_mul(1664525))
                .wrapping_add(key[j])
                .wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= 624 {
                self.mt[0] = self.mt[623];
                i = 1;
            }
            if j >= key.len() {
                j = 0;
            }
            k -= 1;
        }
        let mut k2 = 623usize;
        while k2 > 0 {
            self.mt[i] = (self.mt[i]
                ^ (self.mt[i - 1] ^ (self.mt[i - 1] >> 30)).wrapping_mul(1566083941))
                .wrapping_sub(i as u32);
            i += 1;
            if i >= 624 {
                self.mt[0] = self.mt[623];
                i = 1;
            }
            k2 -= 1;
        }
        self.mt[0] = 0x8000_0000;
        self.index = 624;
    }

    fn genrand_u32(&mut self) -> u32 {
        if self.index >= 624 {
            for kk in 0..624 {
                let y = (self.mt[kk] & 0x8000_0000) | (self.mt[(kk + 1) % 624] & 0x7fff_ffff);
                let mut val = self.mt[(kk + 397) % 624] ^ (y >> 1);
                if y & 1 != 0 {
                    val ^= 0x9908_b0df;
                }
                self.mt[kk] = val;
            }
            self.index = 0;
        }
        let mut y = self.mt[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }

    fn getrandbits(&mut self, k: u32) -> u64 {
        if k == 0 {
            return 0;
        }
        if k <= 32 {
            let x = self.genrand_u32() as u64;
            return x >> (32 - k);
        }
        let mut wynik = 0u64;
        let mut zostalo = k;
        let mut shift = 0u32;
        while zostalo > 0 {
            let slowo = self.genrand_u32() as u64;
            if zostalo < 32 {
                wynik |= (slowo & ((1u64 << zostalo) - 1)) << shift;
                break;
            }
            wynik |= slowo << shift;
            zostalo -= 32;
            shift += 32;
        }
        wynik
    }

    fn randbelow(&mut self, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        let k = usize::BITS - (n as usize).leading_zeros();
        loop {
            let r = self.getrandbits(k);
            if (r as usize) < n {
                return r as usize;
            }
        }
    }
}

fn zbierz_rglob(kat: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(kat) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(ft) = e.file_type() else {
            continue;
        };
        if ft.is_dir() {
            out.push(p.clone());
            zbierz_rglob(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn pick_music(plan: &Map<String, Value>, plan_dir: &Path) -> Result<Option<PathBuf>, BladSkryptu> {
    let Some(mus_val) = plan.get("muzyka") else {
        return Ok(None);
    };
    if !fjson::prawdziwa(mus_val) || mus_val.as_str() == Some("brak") {
        return Ok(None);
    }
    let mus: Map<String, Value> = if let Some(s) = mus_val.as_str() {
        let mut m = Map::new();
        m.insert("plik".to_owned(), Value::String(s.to_owned()));
        m
    } else if let Value::Object(m) = mus_val {
        m.clone()
    } else {
        return Err(traceback(
            "AttributeError",
            format!(
                "'{}' object has no attribute 'get'",
                fjson::typ_pythona(mus_val)
            ),
        ));
    };
    let Some(src) = mus.get("plik") else {
        return Ok(None);
    };
    if !fjson::prawdziwa(src) || src.as_str() == Some("brak") {
        return Ok(None);
    }
    if src.as_str() != Some("losowa") {
        let s = path_tekst(src)?;
        return Ok(Some(resolve(&s, plan_dir)?));
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(kat) = mus.get("katalog").filter(|v| fjson::prawdziwa(v)) {
        let s = path_tekst(kat)?;
        dirs.push(resolve(&s, plan_dir)?);
    }
    let marka_val = plan.get("marka").filter(|v| fjson::prawdziwa(v));
    let brand = match marka_val {
        Some(Value::Object(m)) => m.get("nazwa").cloned(),
        Some(inne) => {
            return Err(traceback(
                "AttributeError",
                format!(
                    "'{}' object has no attribute 'get'",
                    fjson::typ_pythona(inne)
                ),
            ));
        }
        None => None,
    };
    if let Some(b) = brand.filter(fjson::prawdziwa) {
        let b_s = path_tekst(&b)?;
        dirs.push(KNOWLEDGE.join("brands").join(b_s).join("muzyka"));
    }
    dirs.push(KNOWLEDGE.join("wideo").join("muzyka"));
    let mut tracks: Vec<PathBuf> = Vec::new();
    for d in &dirs {
        if d.is_dir() {
            let mut zebrane = Vec::new();
            zbierz_rglob(d, &mut zebrane);
            for p in zebrane {
                let suf = edytor::sufiks_sciezki(&p).to_lowercase();
                if wideo_lib::AUDIO_EXT.contains(&suf.as_str()) {
                    tracks.push(p);
                }
            }
        }
    }
    tracks.sort_by(|a, b| edytor::tekst_sciezki(a).cmp(&edytor::tekst_sciezki(b)));
    if tracks.is_empty() {
        if let Some(bib) = BIBLIOTEKA_MUZYKI.as_ref() {
            let mut z_bib: Vec<PathBuf> = Vec::new();
            if let Ok(rd) = fs::read_dir(bib) {
                for e in rd.flatten() {
                    let p = e.path();
                    let suf = edytor::sufiks_sciezki(&p).to_lowercase();
                    if wideo_lib::AUDIO_EXT.contains(&suf.as_str()) {
                        z_bib.push(p);
                    }
                }
            }
            z_bib.sort_by(|a, b| edytor::tekst_sciezki(a).cmp(&edytor::tekst_sciezki(b)));
            tracks = z_bib;
            log(&format!(
                "muzyka „losowa”: skarbiec bez utworów, biorę podkład CC0 z biblioteki ({})",
                edytor::tekst_sciezki(bib)
            ));
        }
    }
    if tracks.is_empty() {
        let lista: Vec<String> = dirs.iter().map(|d| edytor::tekst_sciezki(d)).collect();
        log(&format!(
            "! muzyka „losowa”: brak utworów w {}; film bez muzyki",
            lista.join(", ")
        ));
        return Ok(None);
    }
    let seed = plan
        .get("tytul")
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()));
    let mut rng = PyRandom::z_wartosci(&seed);
    let idx = rng.randbelow(tracks.len());
    Ok(Some(tracks[idx].clone()))
}

// ------------------------------------------------------------------ ujęcia

#[derive(Clone, Debug)]
struct Source {
    typ: String,
    plik: Option<PathBuf>,
    kolor: Option<String>,
    blad: Option<String>,
    json: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Klucz {
    Null,
    Str(String),
    Inna(String),
}

fn klucz_z_value(v: Option<&Value>) -> Klucz {
    match v {
        None | Some(Value::Null) => Klucz::Null,
        Some(Value::String(s)) => Klucz::Str(s.clone()),
        Some(inne) => Klucz::Inna(fjson::tekst_pythona(inne)),
    }
}

fn source_for(
    scene: &Map<String, Value>,
    fmt: &str,
    dur: f64,
    plan_dir: &Path,
    used: &mut HashSet<Klucz>,
    warns: &mut Vec<String>,
) -> Result<Source, BladSkryptu> {
    let uj = mapa_albo_pusty(scene.get("ujecie"))?;
    if let Some(kolor_v) = uj.get("kolor").filter(|v| fjson::prawdziwa(v)) {
        let kolor = kolor_v
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| fjson::tekst_pythona(kolor_v));
        let mut m = Map::new();
        m.insert("typ".to_owned(), Value::String("kolor".to_owned()));
        m.insert("kolor".to_owned(), kolor_v.clone());
        return Ok(Source {
            typ: "kolor".to_owned(),
            plik: None,
            kolor: Some(kolor),
            blad: None,
            json: m,
        });
    }
    if let Some(plik_v) = uj.get("plik").filter(|v| fjson::prawdziwa(v)) {
        let plik_s = path_tekst(plik_v)?;
        let p = resolve(&plik_s, plan_dir)?;
        let typ = if wideo_lib::is_image(&p) {
            "zdjecie"
        } else {
            "wideo"
        };
        let mut m = Map::new();
        m.insert("typ".to_owned(), Value::String(typ.to_owned()));
        m.insert(
            "plik".to_owned(),
            Value::String(edytor::tekst_sciezki(&p)),
        );
        m.insert("zrodlo".to_owned(), Value::String("plik".to_owned()));
        m.insert(
            "opis".to_owned(),
            uj.get("opis").cloned().unwrap_or(Value::Null),
        );
        return Ok(Source {
            typ: typ.to_owned(),
            plik: Some(p),
            kolor: None,
            blad: None,
            json: m,
        });
    }
    let kind = if uj.get("typ").and_then(Value::as_str) == Some("zdjecie") {
        "zdjecie"
    } else {
        "wideo"
    };
    let wynik: Result<(PathBuf, Map<String, Value>), BladSkryptu> = (|| {
        if let Some(id_v) = uj.get("stock_id").filter(|v| fjson::prawdziwa(v)) {
            return stock::download(id_v, fmt, kind, None);
        }
        let query_v = uj
            .get("stock")
            .ok_or_else(|| traceback("KeyError", "'stock'"))?;
        let query_s = query_v.as_str().ok_or_else(|| {
            traceback(
                "TypeError",
                format!(
                    "quote() argument must be str or bytes, not {}",
                    fjson::typ_pythona(query_v)
                ),
            )
        })?;
        let items_all = stock::search(query_s, kind, fmt, 8, dur)?;
        let items: Vec<Value> = items_all
            .into_iter()
            .filter(|it| !used.contains(&klucz_z_value(it.get("id"))))
            .collect();
        if items.is_empty() {
            return Err(traceback(
                "StockError",
                format!("brak wyników dla „{query_s}”"),
            ));
        }
        stock::download(&items[0], fmt, kind, None)
    })();
    match wynik {
        Ok((path, mut meta)) => {
            let typ = if wideo_lib::is_image(&path) {
                "zdjecie"
            } else {
                "wideo"
            };
            meta.insert("typ".to_owned(), Value::String(typ.to_owned()));
            meta.insert(
                "plik".to_owned(),
                Value::String(edytor::tekst_sciezki(&path)),
            );
            used.insert(klucz_z_value(meta.get("id")));
            Ok(Source {
                typ: typ.to_owned(),
                plik: Some(path),
                kolor: None,
                blad: None,
                json: meta,
            })
        }
        Err(BladSkryptu::Traceback { typ, tekst }) if typ == "StockError" => {
            let ident_v = match uj.get("stock").filter(|v| fjson::prawdziwa(v)) {
                Some(v) => v.clone(),
                None => uj.get("stock_id").cloned().unwrap_or(Value::Null),
            };
            warns.push(format!(
                "ujęcie „{}”: {}; wstawiam tło w kolorze",
                fjson::tekst_pythona(&ident_v),
                tekst
            ));
            let kolor_v = uj
                .get("zapas_kolor")
                .cloned()
                .unwrap_or_else(|| Value::String("#15171C".to_owned()));
            let kolor_s = kolor_v
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| fjson::tekst_pythona(&kolor_v));
            let mut m = Map::new();
            m.insert("typ".to_owned(), Value::String("kolor".to_owned()));
            m.insert("kolor".to_owned(), kolor_v);
            m.insert("blad".to_owned(), Value::String(tekst.clone()));
            Ok(Source {
                typ: "kolor".to_owned(),
                plik: None,
                kolor: Some(kolor_s),
                blad: Some(tekst),
                json: m,
            })
        }
        Err(e) => Err(e),
    }
}

fn fit_filter(w: i64, h: i64, mode: &str) -> String {
    if mode == "rozmyte" {
        format!(
            "split[a][b];[a]scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},boxblur=24:2,eq=brightness=-0.08[bg];[b]scale={w}:{h}:force_original_aspect_ratio=decrease[fg];[bg][fg]overlay=(W-w)/2:(H-h)/2"
        )
    } else {
        format!(
            "scale={w}:{h}:force_original_aspect_ratio=increase:flags=lanczos,crop={w}:{h}"
        )
    }
}

fn karta_vaapi() -> Option<String> {
    static KARTA: LazyLock<Mutex<Option<Option<String>>>> = LazyLock::new(|| Mutex::new(None));
    {
        let g = KARTA.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(w) = g.as_ref() {
            return w.clone();
        }
    }
    let wynik = (|| -> Option<String> {
        let ffmpeg = wideo_lib::need("ffmpeg").ok()?;
        for karta in edytor::karty_vaapi() {
            let mut args: Vec<String> = vec![
                ffmpeg.clone(),
                "-nostdin".to_owned(),
                "-hide_banner".to_owned(),
                "-loglevel".to_owned(),
                "error".to_owned(),
                "-vaapi_device".to_owned(),
                karta.clone(),
                "-f".to_owned(),
                "lavfi".to_owned(),
                "-i".to_owned(),
                "color=c=black:s=64x64:r=30:d=0.1".to_owned(),
                "-vf".to_owned(),
                edytor::VAAPI_KONIEC.to_owned(),
            ];
            args.extend(edytor::_vaapi_wyjscie(18, "medium", true, Some((1080, 1920))));
            args.extend(["-f".to_owned(), "null".to_owned(), "-".to_owned()]);
            let Ok(mut dziecko) = Command::new(&args[0])
                .args(&args[1..])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
            else {
                continue;
            };
            let start = Instant::now();
            let ok = loop {
                match dziecko.try_wait() {
                    Ok(Some(status)) => break status.success(),
                    Ok(None) if start.elapsed() < std::time::Duration::from_secs(30) => {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    _ => {
                        let _ = dziecko.kill();
                        let _ = dziecko.wait();
                        break false;
                    }
                }
            };
            if ok {
                return Some(karta);
            }
        }
        None
    })();
    let mut g = KARTA.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(w) = g.as_ref() {
        return w.clone();
    }
    *g = Some(wynik.clone());
    wynik
}

fn koder_wideo(
    crf: i64,
    preset: &str,
    limity: bool,
    wymiar: Option<(i64, i64)>,
) -> Result<edytor::Koder, BladSkryptu> {
    let tryb = edytor::tryb_kodera();
    let karta = if tryb == "auto" {
        karta_vaapi()
    } else if tryb == "vaapi" {
        Some(
            edytor::karty_vaapi()
                .into_iter()
                .next()
                .unwrap_or_else(|| edytor::KARTA_DOMYSLNA.to_owned()),
        )
    } else {
        None
    };
    let enc = edytor::enc_limits();
    edytor::koder_wideo_z(crf, preset, limity, wymiar, &tryb, karta.as_deref(), &enc)
        .map_err(BladSkryptu::from)
}

fn render_scene(
    src: &Source,
    uj: &Map<String, Value>,
    w: i64,
    h: i64,
    dur: f64,
    draft: bool,
) -> Result<PathBuf, BladSkryptu> {
    let kod = koder_wideo(
        if draft { 28 } else { 18 },
        if draft { "ultrafast" } else { "veryfast" },
        true,
        None,
    )?;
    let mut enc: Vec<String> = kod.wyjscie.clone();
    enc.push("-g".to_owned());
    enc.push((wideo_lib::FPS * 2).to_string());
    enc.push("-an".to_owned());
    let mode_val = uj
        .get("dopasuj")
        .cloned()
        .unwrap_or_else(|| Value::String("przytnij".to_owned()));
    let mode = mode_val.as_str().unwrap_or("");
    let key_src = if let Some(plik) = &src.plik {
        wideo_lib::file_key(plik).map_err(blad_ff)?
    } else {
        Value::Array(vec![src
            .json
            .get("kolor")
            .cloned()
            .unwrap_or(Value::Null)])
    };
    let end_val = uj
        .get("koniec")
        .cloned()
        .unwrap_or_else(|| Value::String("petla".to_owned()));
    let sdr = if src.typ == "wideo" {
        let plik = src
            .plik
            .as_ref()
            .ok_or_else(|| traceback("KeyError", "'plik'"))?;
        wideo_lib::sdr(plik).map_err(blad_ff)?
    } else {
        String::new()
    };
    let mut digest_items: Vec<Value> = vec![
        Value::String("scena-v1".to_owned()),
        key_src,
        num_i(w),
        num_i(h),
        num_f64(edytor::zaokraglij(dur, 3)),
        uj.get("od").cloned().unwrap_or_else(|| num_i(0)),
        uj.get("ruch").cloned().unwrap_or(Value::Null),
        mode_val.clone(),
        Value::Bool(draft),
    ];
    if end_val.as_str() != Some("petla") {
        digest_items.push(end_val.clone());
    }
    if !sdr.is_empty() {
        digest_items.push(Value::String("sdr".to_owned()));
    }
    let key = wideo_lib::digest(&digest_items);
    let katalog = wideo_lib::cache_dir(&["sceny"]).map_err(BladSkryptu::from)?;
    let out = katalog.join(format!("{key}.mp4"));
    if out.exists() && fs::metadata(&out).map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(out);
    }
    let tmp = out.with_extension("part.mp4");
    match src.typ.as_str() {
        "kolor" => {
            let kolor = src
                .kolor
                .as_deref()
                .ok_or_else(|| traceback("KeyError", "'kolor'"))?;
            let c = kolor.trim_start_matches('#');
            let mut args: Vec<String> = vec!["ffmpeg".to_owned(), "-y".to_owned()];
            args.extend(kod.wejscie.iter().cloned());
            args.extend([
                "-f".to_owned(),
                "lavfi".to_owned(),
                "-i".to_owned(),
                format!(
                    "color=c=0x{c}:s={w}x{h}:r={}:d={dur:.3}",
                    wideo_lib::FPS
                ),
                "-vf".to_owned(),
                kod.obraz(wideo_lib::TV_RANGE),
            ]);
            args.extend(enc.iter().cloned());
            args.push(edytor::tekst_sciezki(&tmp));
            wideo_lib::run(&args, None, true).map_err(blad_ff)?;
        }
        "zdjecie" => {
            let plik = src
                .plik
                .as_ref()
                .ok_or_else(|| traceback("KeyError", "'plik'"))?;
            let frames = edytor::zaokraglij_do_int(dur * wideo_lib::FPS as f64).max(1);
            let (big_w, big_h) = if draft {
                (w, h)
            } else {
                (
                    wideo_lib::even(w as f64 * 1.6),
                    wideo_lib::even(h as f64 * 1.6),
                )
            };
            let z = edytor::zaokraglij(1.12f64 - 1.0, 2);
            let ruch = uj
                .get("ruch")
                .cloned()
                .unwrap_or_else(|| Value::String("zoom".to_owned()));
            let (zexpr, xexpr, yexpr) = match ruch.as_str() {
                Some("brak") => ("1".to_owned(), "0".to_owned(), "0".to_owned()),
                Some("oddal") => (
                    format!(
                        "max(1.0,{}-{}*on/{frames})",
                        edytor::py_float_str(1.0 + z),
                        edytor::py_float_str(z)
                    ),
                    "iw/2-(iw/zoom/2)".to_owned(),
                    "ih/2-(ih/zoom/2)".to_owned(),
                ),
                Some("panorama") => (
                    format!("{:.2}", 1.10),
                    format!("(iw-iw/zoom)*on/{frames}"),
                    "ih/2-(ih/zoom/2)".to_owned(),
                ),
                _ => (
                    format!(
                        "min({},1+{}*on/{frames})",
                        edytor::py_float_str(1.0 + z),
                        edytor::py_float_str(z)
                    ),
                    "iw/2-(iw/zoom/2)".to_owned(),
                    "ih/2-(ih/zoom/2)".to_owned(),
                ),
            };
            let vf = format!(
                "scale={big_w}:{big_h}:force_original_aspect_ratio=increase,crop={big_w}:{big_h},zoompan=z='{zexpr}':x='{xexpr}':y='{yexpr}':d={frames}:s={w}x{h}:fps={},{},setsar=1",
                wideo_lib::FPS,
                wideo_lib::TV_RANGE
            );
            let mut args: Vec<String> = vec!["ffmpeg".to_owned(), "-y".to_owned()];
            args.extend(kod.wejscie.iter().cloned());
            args.extend([
                "-i".to_owned(),
                edytor::tekst_sciezki(plik),
                "-vf".to_owned(),
                kod.obraz(&vf),
                "-frames:v".to_owned(),
                frames.to_string(),
            ]);
            args.extend(enc.iter().cloned());
            args.push(edytor::tekst_sciezki(&tmp));
            wideo_lib::run(&args, None, true).map_err(blad_ff)?;
        }
        _ => {
            let plik = src
                .plik
                .as_ref()
                .ok_or_else(|| traceback("KeyError", "'plik'"))?;
            let start = float_truthy(uj.get("od"), 0.0)?;
            let src_dur = wideo_lib::duration(plik).map_err(blad_ff)?;
            let short = src_dur - start < dur - 0.05;
            let loop_args: Vec<String> = if short && end_val.as_str() != Some("stop") {
                vec!["-stream_loop".to_owned(), "-1".to_owned()]
            } else {
                Vec::new()
            };
            let hold = if loop_args.is_empty() {
                format!("tpad=stop_mode=clone:stop_duration={dur:.3},")
            } else {
                String::new()
            };
            let fit = fit_filter(w, h, mode);
            let chain = kod.obraz(&format!(
                "{hold}{},fps={},{},setsar=1",
                wideo_lib::z_sdr(&fit, &sdr),
                wideo_lib::FPS,
                wideo_lib::TV_RANGE
            ));
            let mut args: Vec<String> = vec!["ffmpeg".to_owned(), "-y".to_owned()];
            args.extend(kod.wejscie.iter().cloned());
            args.extend(loop_args);
            args.extend([
                "-ss".to_owned(),
                format!("{start:.3}"),
                "-i".to_owned(),
                edytor::tekst_sciezki(plik),
                "-t".to_owned(),
                format!("{dur:.3}"),
            ]);
            if mode == "rozmyte" {
                args.extend([
                    "-filter_complex".to_owned(),
                    format!("[0:v]{chain}[v]"),
                    "-map".to_owned(),
                    "[v]".to_owned(),
                ]);
            } else {
                args.extend(["-vf".to_owned(), chain]);
            }
            args.extend(enc.iter().cloned());
            args.push(edytor::tekst_sciezki(&tmp));
            wideo_lib::run(&args, None, true).map_err(blad_ff)?;
        }
    }
    przenosne::zamien(&tmp, &out)
        .map_err(|e| BladSkryptu::from(Blad::systemu2(e, &tmp, out)))?;
    Ok(out)
}

// ------------------------------------------------------------------ montaż

fn voice_track(
    speeches: &[wideo_lib::Speech],
    durs: &[f64],
    build: &Path,
) -> Result<PathBuf, BladSkryptu> {
    let out = build.join("lektor.wav");
    let mut inputs: Vec<String> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    for (i, (sp, d)) in speeches.iter().zip(durs.iter()).enumerate() {
        inputs.push("-i".to_owned());
        inputs.push(edytor::tekst_sciezki(&sp.audio));
        parts.push(format!(
            "[{i}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=mono,apad,atrim=0:{d:.3}[a{i}]"
        ));
    }
    let mut etykiety: String = (0..durs.len())
        .map(|i| format!("[a{i}]"))
        .collect::<Vec<_>>()
        .join("");
    etykiety.push_str(&format!("concat=n={}:v=0:a=1[out]", durs.len()));
    let fc = format!("{};{}", parts.join(";"), etykiety);
    let mut args: Vec<String> = vec!["ffmpeg".to_owned(), "-y".to_owned()];
    args.extend(inputs);
    args.extend([
        "-filter_complex".to_owned(),
        fc,
        "-map".to_owned(),
        "[out]".to_owned(),
        "-c:a".to_owned(),
        "pcm_s16le".to_owned(),
        edytor::tekst_sciezki(&out),
    ]);
    wideo_lib::run(&args, None, true).map_err(blad_ff)?;
    Ok(out)
}

fn mix_audio(
    voice: Option<&Path>,
    music: Option<&Path>,
    music_vol: f64,
    total: f64,
    build: &Path,
) -> Result<PathBuf, BladSkryptu> {
    let voice_s = voice
        .map(edytor::tekst_sciezki)
        .unwrap_or_else(|| "None".to_owned());
    let music_s = music
        .map(edytor::tekst_sciezki)
        .unwrap_or_else(|| "None".to_owned());
    let key = wideo_lib::digest(&[
        Value::String(voice_s),
        Value::String(music_s),
        num_f64(music_vol),
        num_f64(edytor::zaokraglij(total, 3)),
    ]);
    let out = build.join(format!("dzwiek-{key}.wav"));
    if out.exists() {
        return Ok(out);
    }
    let norm = "loudnorm=I=-14:TP=-1.5:LRA=11,aresample=48000";
    let fade_out = format!("afade=t=out:st={:.3}:d=1.5", (total - 1.5).max(0.0));
    let mut inputs: Vec<String> = Vec::new();
    let mut fc: Vec<String> = Vec::new();
    if let Some(v) = voice {
        inputs.push("-i".to_owned());
        inputs.push(edytor::tekst_sciezki(v));
        if let Some(m) = music {
            inputs.extend([
                "-stream_loop".to_owned(),
                "-1".to_owned(),
                "-i".to_owned(),
                edytor::tekst_sciezki(m),
            ]);
            fc.push(format!(
                "[1:a]aresample=48000,aformat=channel_layouts=stereo,volume={music_vol:.3},atrim=0:{total:.3},{fade_out}[mv]"
            ));
            fc.push(
                "[0:a]aresample=48000,aformat=channel_layouts=stereo,asplit=2[v1][v2]".to_owned(),
            );
            fc.push(
                "[mv][v1]sidechaincompress=threshold=0.03:ratio=10:attack=15:release=350[md]"
                    .to_owned(),
            );
            fc.push(format!(
                "[v2][md]amix=inputs=2:duration=first:normalize=0,{norm}[aout]"
            ));
        } else {
            fc.push(format!(
                "[0:a]aresample=48000,aformat=channel_layouts=stereo,{norm}[aout]"
            ));
        }
    } else if let Some(m) = music {
        inputs.extend([
            "-stream_loop".to_owned(),
            "-1".to_owned(),
            "-i".to_owned(),
            edytor::tekst_sciezki(m),
        ]);
        fc.push(format!(
            "[0:a]aresample=48000,aformat=channel_layouts=stereo,atrim=0:{total:.3},{fade_out},{norm}[aout]"
        ));
    } else {
        inputs.extend([
            "-f".to_owned(),
            "lavfi".to_owned(),
            "-t".to_owned(),
            format!("{total:.3}"),
            "-i".to_owned(),
            "anullsrc=r=48000:cl=stereo".to_owned(),
        ]);
        fc.push("[0:a]anull[aout]".to_owned());
    }
    let tmp = out.with_extension("part.wav");
    let mut args: Vec<String> = vec!["ffmpeg".to_owned(), "-y".to_owned()];
    args.extend(inputs);
    args.extend([
        "-filter_complex".to_owned(),
        fc.join(";"),
        "-map".to_owned(),
        "[aout]".to_owned(),
        "-t".to_owned(),
        format!("{total:.3}"),
        "-c:a".to_owned(),
        "pcm_s16le".to_owned(),
        "-ar".to_owned(),
        "48000".to_owned(),
        edytor::tekst_sciezki(&tmp),
    ]);
    wideo_lib::run(&args, None, true).map_err(blad_ff)?;
    przenosne::zamien(&tmp, &out)
        .map_err(|e| BladSkryptu::from(Blad::systemu2(e, &tmp, out)))?;
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn assemble(
    clips: &[PathBuf],
    durs: &[f64],
    total: f64,
    w: i64,
    h: i64,
    build: &Path,
    out: &Path,
    audio: &Path,
    ass: Option<&Path>,
    logo: Option<&Path>,
    logo_pos: Option<&str>,
    fade: bool,
    draft: bool,
    znak_jarvo: bool,
) -> Result<(), BladSkryptu> {
    let kod = koder_wideo(
        if draft { 30 } else { 20 },
        if draft { "ultrafast" } else { "medium" },
        true,
        None,
    )?;
    let mut inputs: Vec<String> = kod.wejscie.clone();
    for c in clips {
        inputs.extend([
            "-threads".to_owned(),
            "1".to_owned(),
            "-i".to_owned(),
            edytor::tekst_sciezki(c),
        ]);
    }
    let n = clips.len();
    let mut fc: Vec<String> = Vec::new();
    for i in 0..n {
        fc.push(format!(
            "[{i}:v]setpts=PTS-STARTPTS,fps={}[s{i}]",
            wideo_lib::FPS
        ));
    }
    let mut vlast: String;
    if fade && n > 1 {
        let mut prev = "[s0]".to_owned();
        let mut offset = 0.0f64;
        for i in 1..n {
            let poprzednia = *durs
                .get(i - 1)
                .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
            offset += poprzednia;
            let lab = format!("[x{i}]");
            fc.push(format!(
                "{prev}[s{i}]xfade=transition=fade:duration={XFADE}:offset={offset:.3}{lab}"
            ));
            prev = lab;
        }
        vlast = prev;
    } else {
        let mut concat = String::new();
        for i in 0..n {
            concat.push_str(&format!("[s{i}]"));
        }
        fc.push(format!("{concat}concat=n={n}:v=1:a=0[vc]"));
        vlast = "[vc]".to_owned();
    }
    if let Some(ass_p) = ass {
        let fonts = build.join("fonts");
        let extra = if fonts.is_dir() {
            ":fontsdir=fonts".to_owned()
        } else {
            wideo_lib::opcja_fontsdir(None)
        };
        let ass_name = ass_p
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        fc.push(format!("{vlast}ass={ass_name}{extra}[vs]"));
        vlast = "[vs]".to_owned();
    }
    let mut idx = n as i64;
    if let Some(logo_p) = logo {
        if znak_jarvo {
            inputs.extend(
                ["-width", "1030", "-height", "260", "-keep_ar", "0"]
                    .iter()
                    .map(|s| (*s).to_owned()),
            );
        }
        inputs.push("-i".to_owned());
        inputs.push(edytor::tekst_sciezki(logo_p));
        let lw = wideo_lib::even(
            w.min(h) as f64 * (if znak_jarvo { 0.28 } else { 0.16 }),
        );
        let mx = wideo_lib::even(w as f64 * 0.05);
        let my = wideo_lib::even(
            h as f64 * (if h > w { 0.11 } else { 0.06 }),
        );
        let pos = match logo_pos.unwrap_or("") {
            "gora-prawo" => format!("W-w-{mx}:{my}"),
            "gora-lewo" => format!("{mx}:{my}"),
            "dol-prawo" => format!("W-w-{mx}:H-h-{my}"),
            "dol-lewo" => format!("{mx}:H-h-{my}"),
            _ => format!("W-w-{mx}:{my}"),
        };
        if znak_jarvo {
            let margines = wideo_lib::even(lw as f64 * 0.06);
            let lh = wideo_lib::even(lw as f64 * 260.0 / 1030.0);
            let x = if matches!(logo_pos, Some("gora-lewo") | Some("dol-lewo")) {
                mx
            } else {
                w - lw - mx
            };
            let y = if matches!(logo_pos, Some("dol-lewo") | Some("dol-prawo")) {
                h - lh - my
            } else {
                my
            };
            fc.push(format!(
                "{vlast}drawbox=x={}:y={}:w={}:h={}:color=0x10131C:t=fill[pole]",
                x - margines,
                y - margines,
                lw + 2 * margines,
                lh + 2 * margines
            ));
            vlast = "[pole]".to_owned();
        }
        fc.push(format!("[{idx}:v]scale={lw}:-1[lg]"));
        fc.push(format!("{vlast}[lg]overlay={pos}[vl]"));
        vlast = "[vl]".to_owned();
        idx += 1;
    }
    fc.push(format!("{vlast}{}[vout]", kod.obraz(wideo_lib::TV_RANGE)));
    inputs.push("-i".to_owned());
    inputs.push(edytor::tekst_sciezki(audio));
    let mut enc: Vec<String> = kod.wyjscie.clone();
    enc.extend([
        "-profile:v".to_owned(),
        "high".to_owned(),
        "-r".to_owned(),
        wideo_lib::FPS.to_string(),
        "-c:a".to_owned(),
        "aac".to_owned(),
        "-b:a".to_owned(),
        "192k".to_owned(),
        "-ar".to_owned(),
        "48000".to_owned(),
        "-movflags".to_owned(),
        "+faststart".to_owned(),
    ]);
    let tmp = out.with_extension("part.mp4");
    let tmp_res = edytor::resolve_sciezki(&tmp);
    let mut args: Vec<String> = vec!["ffmpeg".to_owned(), "-y".to_owned()];
    args.extend(inputs);
    args.extend([
        "-filter_complex".to_owned(),
        fc.join(";"),
        "-map".to_owned(),
        "[vout]".to_owned(),
        "-map".to_owned(),
        format!("{idx}:a"),
        "-t".to_owned(),
        format!("{total:.3}"),
    ]);
    args.extend(enc);
    args.push(edytor::tekst_sciezki(&tmp_res));
    wideo_lib::run(&args, Some(build), true).map_err(blad_ff)?;
    przenosne::zamien(&tmp, out)
        .map_err(|e| BladSkryptu::from(Blad::systemu2(e, &tmp, out)))?;
    Ok(())
}

// ------------------------------------------------------------------ render

fn dlugosc_sceny(
    s: &Map<String, Value>,
    mowa_s: f64,
    ostatnia: bool,
) -> Result<f64, BladSkryptu> {
    let dodatek = if ostatnia { TAIL } else { SCENE_GAP };
    let czas = float_truthy(s.get("czas"), 0.0)?;
    Ok(MIN_SCENE.max(mowa_s + dodatek).max(czas))
}

fn dlugosci_z_nagrania(
    scenes: &[Value],
    total_voice: f64,
) -> Result<Vec<f64>, BladSkryptu> {
    let mut fixed: Vec<f64> = Vec::with_capacity(scenes.len());
    for s in scenes {
        let scene = jako_obiekt(s)?;
        fixed.push(float_truthy(scene.get("czas"), 0.0)?);
    }
    let mut durs: Vec<f64>;
    if !fixed.is_empty() && fixed.iter().all(|d| *d != 0.0) {
        durs = fixed;
    } else {
        let mut lens: Vec<f64> = Vec::with_capacity(scenes.len());
        for s in scenes {
            let scene = jako_obiekt(s)?;
            let tekst = str_pola(scene, "tekst", "");
            lens.push(system::py_split(&tekst).count().max(1) as f64);
        }
        let suma: f64 = lens.iter().sum();
        durs = lens.iter().map(|n| total_voice * n / suma).collect();
    }
    if let Some(ostatnia) = durs.last_mut() {
        *ostatnia += TAIL;
    } else {
        return Err(traceback("IndexError", "list index out of range"));
    }
    Ok(durs)
}

fn dlugosci_bez_lektora(scenes: &[Value]) -> Result<Vec<f64>, BladSkryptu> {
    let mut out = Vec::with_capacity(scenes.len());
    for s in scenes {
        let scene = jako_obiekt(s)?;
        out.push(MIN_SCENE.max(float_truthy(scene.get("czas"), 3.0)?));
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn render_variant(
    plan: &Map<String, Value>,
    name: &str,
    suffix: &str,
    fmts: &[String],
    draft: bool,
    outdir: &Path,
    plan_dir: &Path,
) -> Result<Value, BladSkryptu> {
    let t0 = Instant::now();
    let logo = logo_marki(plan, plan_dir)?;
    let scenes_val = plan
        .get("sceny")
        .ok_or_else(|| traceback("KeyError", "'sceny'"))?;
    let scenes = scenes_val
        .as_array()
        .ok_or_else(|| {
            traceback(
                "TypeError",
                format!(
                    "'{}' object is not iterable",
                    fjson::typ_pythona(scenes_val)
                ),
            )
        })?
        .as_slice();
    let slug_src = plan
        .get("slug")
        .filter(|v| fjson::prawdziwa(v))
        .or_else(|| plan.get("tytul").filter(|v| fjson::prawdziwa(v)))
        .map(fjson::tekst_pythona)
        .unwrap_or_else(|| "film".to_owned());
    let slug = wideo_lib::slugify(&slug_src, 48);
    let target = dolacz(outdir, &slug);
    utworz_katalog(&target)?;
    let mut warns: Vec<String> = Vec::new();
    let voice = voice_cfg(plan)?;
    let style = wideo_lib::SubStyle::from_dict(plan.get("napisy"));

    let mut speeches: Vec<wideo_lib::Speech> = Vec::new();
    let mut words: Vec<Word> = Vec::new();
    let mut durs: Vec<f64>;
    let plik_voice = voice
        .as_ref()
        .and_then(|v| v.get("plik"))
        .filter(|v| fjson::prawdziwa(v))
        .cloned();
    if let Some(plik_v) = &plik_voice {
        let plik_s = path_tekst(plik_v)?;
        let narr = resolve(&plik_s, plan_dir)?;
        let dur_nagr = wideo_lib::duration(&narr).map_err(blad_ff)?;
        durs = dlugosci_z_nagrania(scenes, dur_nagr)?;
        if style.styl != "brak" {
            log("▶ transkrypcja lektora (Parakeet) do napisów");
            words = wideo_lib::transcribe_words(&narr).map_err(blad_ff)?;
        }
    } else if let Some(v) = &voice {
        let mut items: Vec<Value> = Vec::with_capacity(scenes.len());
        for s in scenes {
            let scene = jako_obiekt(s)?;
            let tekst_v = scene
                .get("tekst")
                .ok_or_else(|| traceback("KeyError", "'tekst'"))?;
            let text = system::py_strip(&fjson::tekst_pythona(tekst_v)).to_owned();
            let glos = scene
                .get("glos")
                .cloned()
                .unwrap_or_else(|| v.get("glos").cloned().unwrap_or(Value::Null));
            let mut m = Map::new();
            m.insert("text".to_owned(), Value::String(text));
            m.insert("voice".to_owned(), glos);
            m.insert(
                "rate".to_owned(),
                v.get("tempo").cloned().unwrap_or(Value::Null),
            );
            m.insert(
                "volume".to_owned(),
                v.get("glosnosc").cloned().unwrap_or(Value::Null),
            );
            m.insert(
                "pitch".to_owned(),
                v.get("wysokosc").cloned().unwrap_or(Value::Null),
            );
            items.push(Value::Object(m));
        }
        let glos_tekst = v
            .get("glos")
            .map(fjson::tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        log(&format!(
            "▶ lektor: {} scen, głos {}",
            items.len(),
            glos_tekst
        ));
        speeches = wideo_lib::speak_many(&items, 4).map_err(blad_ff)?;
        durs = Vec::new();
        let mut t = 0.0f64;
        for (i, (s, sp)) in scenes.iter().zip(speeches.iter()).enumerate() {
            let scene = jako_obiekt(s)?;
            let d = dlugosc_sceny(scene, sp.duration, i + 1 == scenes.len())?;
            let tekst_v = scene
                .get("tekst")
                .ok_or_else(|| traceback("KeyError", "'tekst'"))?;
            let tekst = fjson::tekst_pythona(tekst_v);
            for x in wideo_lib::align_display(&sp.words, &tekst) {
                words.push(Word {
                    start: edytor::zaokraglij(t + x.start, 3),
                    end: edytor::zaokraglij(t + x.end, 3),
                    text: x.text,
                    podzial: false,
                });
            }
            durs.push(d);
            t += d;
        }
    } else {
        durs = dlugosci_bez_lektora(scenes)?;
    }
    let total: f64 = durs.iter().sum();
    let mut starts: Vec<f64> = Vec::with_capacity(durs.len());
    let mut acc = 0.0f64;
    for d in &durs {
        starts.push(acc);
        acc += *d;
    }
    let mut titles: Vec<(f64, f64, String)> = Vec::new();
    for (i, s) in scenes.iter().enumerate() {
        let scene = jako_obiekt(s)?;
        if let Some(v) = scene.get("tekst_ekranowy").filter(|v| fjson::prawdziwa(v)) {
            let st = *starts
                .get(i)
                .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
            let d = *durs
                .get(i)
                .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
            titles.push((st, st + d - 0.05, fjson::tekst_pythona(v)));
        }
    }
    let build_key = wideo_lib::digest(&[
        Value::String(slug.clone()),
        Value::String(name.to_owned()),
        Value::Object(plan.clone()),
        Value::Bool(draft),
    ]);
    let build = wideo_lib::cache_dir(&["render", build_key.as_str()]).map_err(BladSkryptu::from)?;
    let voice_path: Option<PathBuf> = if !speeches.is_empty() {
        Some(voice_track(&speeches, &durs, &build)?)
    } else if let Some(plik_v) = &plik_voice {
        let s = path_tekst(plik_v)?;
        Some(resolve(&s, plan_dir)?)
    } else {
        None
    };
    let music = pick_music(plan, plan_dir)?;
    let mcfg: Map<String, Value> = match plan.get("muzyka") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let music_vol = match mcfg.get("glosnosc") {
        Some(v) => float_v(v)?,
        None => {
            if voice.is_some() {
                0.14
            } else {
                0.8
            }
        }
    };
    let marka_val = plan.get("marka").filter(|v| fjson::prawdziwa(v));
    let marka: Map<String, Value> = match marka_val {
        Some(Value::Object(m)) => m.clone(),
        Some(inne) => {
            return Err(traceback(
                "AttributeError",
                format!(
                    "'{}' object has no attribute 'get'",
                    fjson::typ_pythona(inne)
                ),
            ));
        }
        None => Map::new(),
    };
    let napisy_val = plan.get("napisy").filter(|v| fjson::prawdziwa(v));
    let napisy_map: Map<String, Value> = match napisy_val {
        Some(Value::Object(m)) => m.clone(),
        Some(inne) => {
            return Err(traceback(
                "AttributeError",
                format!(
                    "'{}' object has no attribute 'get'",
                    fjson::typ_pythona(inne)
                ),
            ));
        }
        None => Map::new(),
    };
    if let Some(font_v) = napisy_map.get("font_plik").filter(|v| fjson::prawdziwa(v)) {
        let font_s = path_tekst(font_v)?;
        let src_font = resolve(&font_s, plan_dir)?;
        let fonts = build.join("fonts");
        fs::create_dir_all(&fonts)
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, &fonts)))?;
        skopiuj2(&src_font, &fonts)?;
    }
    let fade = plan.get("przejscie").and_then(Value::as_str) == Some("przenikanie");
    let audio = mix_audio(
        voice_path.as_deref(),
        music.as_deref(),
        music_vol,
        total,
        &build,
    )?;
    let lektor_val = if let Some(v) = &voice {
        let mut lm = Map::new();
        for k in ["glos", "tempo"] {
            if let Some(x) = v.get(k) {
                lm.insert(k.to_owned(), x.clone());
            }
        }
        if lm.is_empty() {
            Value::Null
        } else {
            Value::Object(lm)
        }
    } else {
        Value::Null
    };
    let mut result = Map::new();
    result.insert(
        "tytul".to_owned(),
        plan.get("tytul").cloned().unwrap_or(Value::Null),
    );
    result.insert("wariant".to_owned(), Value::String(name.to_owned()));
    result.insert("szkic".to_owned(), Value::Bool(draft));
    result.insert("sek".to_owned(), round_f64(total, 2));
    result.insert("lektor".to_owned(), lektor_val);
    result.insert(
        "muzyka".to_owned(),
        music
            .as_ref()
            .map(|p| Value::String(edytor::as_posix(p)))
            .unwrap_or(Value::Null),
    );
    result.insert("pliki".to_owned(), Value::Object(Map::new()));
    result.insert("sceny".to_owned(), Value::Array(Vec::new()));
    result.insert("ostrzezenia".to_owned(), Value::Array(Vec::new()));
    let ciecia: Vec<f64> = if fade {
        Vec::new()
    } else {
        starts.iter().skip(1).copied().collect()
    };
    if !words.is_empty() {
        let srt = target.join(format!("{slug}{suffix}.srt"));
        let srt_txt = wideo_lib::build_srt(&words, wideo_lib::FPS as f64, &ciecia);
        zapisz_tekst(&srt, &srt_txt)?;
        result.insert(
            "srt".to_owned(),
            Value::String(edytor::as_posix(&srt)),
        );
    }
    let rownolegle = (*wideo_lib::PARALLEL).max(1) as usize;
    let mut sceny_wypelnione = false;
    for fmt in fmts {
        let (mut w, mut h) = wideo_lib::parse_format(fmt).map_err(BladSkryptu::from)?;
        if draft {
            w = wideo_lib::even(w as f64 / 2.0);
            h = wideo_lib::even(h as f64 / 2.0);
        }
        let mut used: HashSet<Klucz> = HashSet::new();
        let clip_durs: Vec<f64> = durs
            .iter()
            .enumerate()
            .map(|(i, d)| {
                d + if fade && i + 1 < durs.len() {
                    XFADE
                } else {
                    0.0
                }
            })
            .collect();
        log(&format!("▶ {fmt}: ujęcia dla {} scen", scenes.len()));
        let mut sources: Vec<Source> = Vec::with_capacity(scenes.len());
        for (s, d) in scenes.iter().zip(clip_durs.iter()) {
            let scene = jako_obiekt(s)?;
            sources.push(source_for(
                scene,
                fmt,
                *d,
                plan_dir,
                &mut used,
                &mut warns,
            )?);
        }
        let ujecia: Vec<Map<String, Value>> = scenes
            .iter()
            .map(|s| {
                let scene = jako_obiekt(s)?;
                mapa_albo_pusty(scene.get("ujecie"))
            })
            .collect::<Result<_, _>>()?;
        let clips: Vec<PathBuf> = if rownolegle <= 1 || sources.len() <= 1 {
            let mut v = Vec::with_capacity(sources.len());
            for i in 0..sources.len() {
                v.push(render_scene(
                    &sources[i],
                    &ujecia[i],
                    w,
                    h,
                    clip_durs[i],
                    draft,
                )?);
            }
            v
        } else {
            let wyniki: Mutex<Vec<Option<Result<PathBuf, BladSkryptu>>>> =
                Mutex::new((0..sources.len()).map(|_| None).collect());
            let next = AtomicUsize::new(0);
            let watki = rownolegle.min(sources.len());
            std::thread::scope(|scope| {
                for _ in 0..watki {
                    scope.spawn(|| loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= sources.len() {
                            break;
                        }
                        let r = render_scene(
                            &sources[i],
                            &ujecia[i],
                            w,
                            h,
                            clip_durs[i],
                            draft,
                        );
                        let mut guard = wyniki.lock().unwrap_or_else(|e| e.into_inner());
                        guard[i] = Some(r);
                    });
                }
            });
            let mut gotowe: Vec<Option<Result<PathBuf, BladSkryptu>>> =
                wyniki.into_inner().unwrap_or_else(|e| e.into_inner());
            let mut v = Vec::with_capacity(sources.len());
            for slot in gotowe.drain(..) {
                let r = slot.ok_or_else(|| {
                    traceback("RuntimeError", "brak wyniku renderu sceny")
                })?;
                v.push(r?);
            }
            v
        };
        let ass_path: Option<PathBuf> = if !words.is_empty() || !titles.is_empty() {
            let ap = build.join(format!("napisy-{}.ass", wideo_lib::fmt_slug(fmt)));
            let titles_opt = if titles.is_empty() {
                None
            } else {
                Some(titles.as_slice())
            };
            let ass_txt = wideo_lib::build_ass(
                w,
                h,
                &words,
                &style,
                titles_opt,
                None,
                wideo_lib::FPS as f64,
                &ciecia,
            )
            .map_err(BladSkryptu::from)?;
            zapisz_tekst(&ap, &ass_txt)?;
            Some(ap)
        } else {
            None
        };
        let out = target.join(format!(
            "{slug}{suffix}-{}{}.mp4",
            wideo_lib::fmt_slug(fmt),
            if draft { "-szkic" } else { "" }
        ));
        log(&format!(
            "▶ {fmt}: montaż → {}",
            edytor::tekst_sciezki(&out)
        ));
        let logo_pos = marka.get("pozycja").and_then(Value::as_str);
        assemble(
            &clips,
            &durs,
            total,
            w,
            h,
            &build,
            &out,
            &audio,
            ass_path.as_deref(),
            logo.as_deref(),
            logo_pos,
            fade,
            draft,
            marka_jarvo(&marka),
        )?;
        let mut info = Map::new();
        info.insert(
            "plik".to_owned(),
            Value::String(edytor::as_posix(&out)),
        );
        info.insert(
            "rozdzielczosc".to_owned(),
            Value::String(format!("{w}x{h}")),
        );
        info.insert(
            "sek".to_owned(),
            round_f64(wideo_lib::duration(&out).map_err(blad_ff)?, 2),
        );
        let rozmiar = fs::metadata(&out)
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, &out)))?
            .len();
        info.insert(
            "mb".to_owned(),
            round_f64(rozmiar as f64 / 1048576.0, 2),
        );
        if !draft {
            let thumb = target.join(format!(
                "{slug}{suffix}-{}-miniatura.jpg",
                wideo_lib::fmt_slug(fmt)
            ));
            let pierwsza = *durs
                .first()
                .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
            let ss = format!("{:.2}", (pierwsza * 0.5).min(1.2));
            let args: Vec<String> = vec![
                "ffmpeg".to_owned(),
                "-y".to_owned(),
                "-ss".to_owned(),
                ss,
                "-i".to_owned(),
                edytor::tekst_sciezki(&out),
                "-frames:v".to_owned(),
                "1".to_owned(),
                "-q:v".to_owned(),
                "2".to_owned(),
                edytor::tekst_sciezki(&thumb),
            ];
            wideo_lib::run(&args, None, true).map_err(blad_ff)?;
            info.insert(
                "miniatura".to_owned(),
                Value::String(edytor::as_posix(&thumb)),
            );
        }
        if let Some(Value::Object(pliki)) = result.get_mut("pliki") {
            pliki.insert(fmt.clone(), Value::Object(info));
        }
        if !sceny_wypelnione {
            let mut lista: Vec<Value> = Vec::with_capacity(scenes.len());
            for (i, ((s, src), d)) in scenes
                .iter()
                .zip(sources.iter())
                .zip(durs.iter())
                .enumerate()
            {
                let scene = jako_obiekt(s)?;
                let mut o = Map::new();
                o.insert("nr".to_owned(), num_i((i + 1) as i64));
                o.insert("start".to_owned(), round_f64(starts[i], 2));
                o.insert("sek".to_owned(), round_f64(*d, 2));
                o.insert(
                    "tekst".to_owned(),
                    scene.get("tekst").cloned().unwrap_or(Value::Null),
                );
                o.insert("ujecie".to_owned(), Value::Object(src.json.clone()));
                lista.push(Value::Object(o));
            }
            result.insert("sceny".to_owned(), Value::Array(lista));
            sceny_wypelnione = true;
        }
    }
    result.insert("ostrzezenia".to_owned(), array_str(&warns));
    result.insert(
        "czas_renderu_s".to_owned(),
        round_f64(t0.elapsed().as_secs_f64(), 1),
    );
    let wynik_val = Value::Object(result);
    let film_json = target.join(format!(
        "film{suffix}{}.json",
        if draft { "-szkic" } else { "" }
    ));
    zapisz_json(&film_json, &wynik_val)?;
    Ok(wynik_val)
}

fn cmd_render(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let plan_s = pole_tekst(pola, "plan")?;
    let plan_path = edytor::resolve_sciezki(&sciezka(&plan_s));
    let plan_val = czytaj_json(&plan_path)?;
    let plan = jako_obiekt(&plan_val)?;
    let plan_dir = rodzic_zwykly(&plan_path);
    let report = check_plan(plan, &plan_dir)?;
    if !report.get("ok").is_some_and(fjson::prawdziwa) {
        println!("{}", fjson::dumps(&report, false, false, Some(1)));
        return Ok(1);
    }
    if let Some(ost) = report.get("ostrzezenia").and_then(Value::as_array) {
        for w in ost {
            log(&format!("! {}", fjson::tekst_pythona(w)));
        }
    }
    wideo_lib::need("ffmpeg").map_err(BladSkryptu::from)?;
    let wszystkie = pole_flag(pola, "wszystkie");
    let names: Vec<String> = if wszystkie {
        variant_names(plan)?
    } else {
        match pole_tekst_opt(pola, "wariant").filter(|s| !s.is_empty()) {
            Some(s) => vec![s],
            None => vec![plan
                .get("nazwa_bazowa")
                .map(fjson::tekst_pythona)
                .unwrap_or_else(|| "A".to_owned())],
        }
    };
    let fmts = formats_of(plan, pole_tekst_opt(pola, "format").as_deref())?;
    let out_s = pole_tekst_opt(pola, "out").unwrap_or_else(|| "out/wideo".to_owned());
    let outdir = sciezka(&out_s);
    let ma_warianty = plan.get("warianty").is_some_and(fjson::prawdziwa);
    let suffix = |n: &str| -> String {
        if ma_warianty {
            format!("-{}", wideo_lib::slugify(n, 16))
        } else {
            String::new()
        }
    };
    let szkic = pole_flag(pola, "szkic");
    let results = wideo_lib::z_miejscem_renderu("film.py render", 2.0, || -> Result<Vec<Value>, BladSkryptu> {
        let mut wyniki: Vec<Value> = Vec::with_capacity(names.len());
        for n in &names {
            let vplan = variant_plan(plan, n)?;
            let suf = suffix(n);
            wyniki.push(render_variant(
                &vplan, n, &suf, &fmts, szkic, &outdir, &plan_dir,
            )?);
        }
        Ok(wyniki)
    })?;
    let mut out = Map::new();
    out.insert("ok".to_owned(), Value::Bool(true));
    out.insert("filmy".to_owned(), Value::Array(results));
    println!("{}", fjson::dumps(&Value::Object(out), false, false, Some(1)));
    Ok(0)
}

fn cmd_check(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let plan_s = pole_tekst(pola, "plan")?;
    let plan_path = edytor::resolve_sciezki(&sciezka(&plan_s));
    let plan_val = czytaj_json(&plan_path)?;
    let plan = jako_obiekt(&plan_val)?;
    let plan_dir = rodzic_zwykly(&plan_path);
    let report = check_plan(plan, &plan_dir)?;
    println!("{}", fjson::dumps(&report, false, false, Some(1)));
    Ok(if report.get("ok").is_some_and(fjson::prawdziwa) {
        0
    } else {
        1
    })
}

// ------------------------------------------------------------------ scenorys

fn _sek(x: f64) -> String {
    format!("{x:.1}").replace('.', ",")
}

fn czasy_scenorysu(
    plan: &Map<String, Value>,
    plan_dir: &Path,
) -> Result<(Vec<f64>, String), BladSkryptu> {
    let scenes_val = plan
        .get("sceny")
        .ok_or_else(|| traceback("KeyError", "'sceny'"))?;
    let scenes = scenes_val
        .as_array()
        .ok_or_else(|| {
            traceback(
                "TypeError",
                format!(
                    "'{}' object is not iterable",
                    fjson::typ_pythona(scenes_val)
                ),
            )
        })?;
    let voice = voice_cfg(plan)?;
    if let Some(v) = &voice {
        if let Some(plik_v) = v.get("plik").filter(|x| fjson::prawdziwa(x)) {
            let s = path_tekst(plik_v)?;
            let p = resolve(&s, plan_dir)?;
            let dur = wideo_lib::duration(&p).map_err(blad_ff)?;
            return Ok((
                dlugosci_z_nagrania(scenes, dur)?,
                "lektor z pliku".to_owned(),
            ));
        }
        let mut durs: Vec<f64> = Vec::with_capacity(scenes.len());
        for (i, s) in scenes.iter().enumerate() {
            let scene = jako_obiekt(s)?;
            let tekst = str_pola(scene, "tekst", "");
            let mowa = system::py_split(&tekst).count() as f64 / WORDS_PER_SEC;
            durs.push(dlugosc_sceny(
                scene,
                mowa,
                i + 1 == scenes.len(),
            )?);
        }
        return Ok((
            durs,
            format!("szacunek lektora {} słowa/s", _sek(WORDS_PER_SEC)),
        ));
    }
    Ok((dlugosci_bez_lektora(scenes)?, "plan bez lektora".to_owned()))
}

fn chwila_sceny(s: &Map<String, Value>, dur: f64) -> Result<f64, BladSkryptu> {
    let k = match s.get("chwila") {
        None | Some(Value::Null) => dur / 2.0,
        Some(v) => float_v(v)?,
    };
    let gora = (dur - 1.0 / wideo_lib::FPS as f64).max(0.0);
    Ok(k.max(0.0).min(gora))
}

fn czas_w_ujeciu(
    od: f64,
    k: f64,
    dlugosc: f64,
    koniec: &str,
) -> Result<f64, BladSkryptu> {
    let t = od + k;
    let kl = 1.0 / wideo_lib::FPS as f64;
    if dlugosc <= kl || t < dlugosc - kl {
        return Ok(t);
    }
    if koniec == "stop" {
        return Ok((dlugosc - kl).max(0.0));
    }
    if dlugosc == 0.0 {
        return Err(traceback("ZeroDivisionError", "float modulo"));
    }
    let r = (t - dlugosc) % dlugosc;
    Ok(if r < 0.0 { r + dlugosc } else { r })
}

fn kadr_zdjecia(w: i64, h: i64, ruch: &str, ulamek: f64) -> String {
    let z = 1.12 - 1.0;
    let mut px = 0.5f64;
    let zf = match ruch {
        "brak" => 1.0,
        "oddal" => (1.0 + z - z * ulamek).max(1.0),
        "panorama" => {
            px = ulamek;
            1.10
        }
        _ => (1.0 + z).min(1.0 + z * ulamek),
    };
    format!(
        "scale={}:{}:force_original_aspect_ratio=increase,crop={w}:{h}:(iw-{w})*{px:.4}:(ih-{h})/2,setsar=1",
        wideo_lib::even(w as f64 * zf),
        wideo_lib::even(h as f64 * zf)
    )
}

fn jedna_klatka(
    wej: &[String],
    lancuch: &str,
    out: &Path,
    ostatnia: bool,
) -> Result<bool, BladSkryptu> {
    if let Err(e) = fs::remove_file(out) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(BladSkryptu::from(Blad::systemu(e, out)));
        }
    }
    let out_res = edytor::resolve_sciezki(out);
    let mut args: Vec<String> = vec!["ffmpeg".to_owned(), "-y".to_owned()];
    args.extend(wej.iter().cloned());
    args.extend([
        "-filter_complex".to_owned(),
        format!("[0:v]{lancuch}[v]"),
        "-map".to_owned(),
        "[v]".to_owned(),
    ]);
    if ostatnia {
        args.extend(["-update".to_owned(), "1".to_owned()]);
    } else {
        args.extend(["-frames:v".to_owned(), "1".to_owned()]);
    }
    args.push(edytor::tekst_sciezki(&out_res));
    let rodzic = rodzic_zwykly(out);
    wideo_lib::run(&args, Some(&rodzic), true).map_err(blad_ff)?;
    Ok(out.is_file())
}

#[allow(clippy::too_many_arguments)]
fn klatka_planu(
    src: &Source,
    uj: &Map<String, Value>,
    w: i64,
    h: i64,
    k: f64,
    dur: f64,
    out: &Path,
    ass: &str,
) -> Result<Option<f64>, BladSkryptu> {
    let mut t_src: Option<f64> = None;
    let wejscia: Vec<(Vec<String>, bool)>;
    let obraz: String;
    if src.typ == "kolor" {
        let kolor = src
            .kolor
            .as_deref()
            .ok_or_else(|| traceback("KeyError", "'kolor'"))?;
        let c = kolor.trim_start_matches('#');
        wejscia = vec![(
            vec![
                "-f".to_owned(),
                "lavfi".to_owned(),
                "-i".to_owned(),
                format!("color=c=0x{c}:s={w}x{h}"),
            ],
            false,
        )];
        obraz = String::new();
    } else if src.typ == "zdjecie" {
        let plik = src
            .plik
            .as_ref()
            .ok_or_else(|| traceback("KeyError", "'plik'"))?;
        wejscia = vec![(vec!["-i".to_owned(), edytor::tekst_sciezki(plik)], false)];
        let ruch = uj
            .get("ruch")
            .and_then(Value::as_str)
            .unwrap_or("");
        let ulamek = if dur > 0.0 { k / dur } else { 0.5 };
        obraz = kadr_zdjecia(w, h, ruch, ulamek);
    } else {
        let plik = src
            .plik
            .as_ref()
            .ok_or_else(|| traceback("KeyError", "'plik'"))?;
        let info = wideo_lib::probe(plik).map_err(blad_ff)?;
        let od = float_truthy(uj.get("od"), 0.0)?;
        let koniec_val = uj
            .get("koniec")
            .cloned()
            .unwrap_or_else(|| Value::String("petla".to_owned()));
        let koniec = koniec_val.as_str().unwrap_or("");
        let dur_info = info
            .get("duration")
            .and_then(Value::as_f64)
            .ok_or_else(|| traceback("KeyError", "'duration'"))?;
        let t = czas_w_ujeciu(od, k, dur_info, koniec)?;
        t_src = Some(t);
        let ostatnia = (
            vec![
                "-sseof".to_owned(),
                "-0.3".to_owned(),
                "-i".to_owned(),
                edytor::tekst_sciezki(plik),
            ],
            true,
        );
        if koniec == "stop" && od + k >= dur_info - 1.0 / wideo_lib::FPS as f64 {
            wejscia = vec![ostatnia];
        } else {
            wejscia = vec![
                (
                    vec![
                        "-ss".to_owned(),
                        format!("{t:.3}"),
                        "-i".to_owned(),
                        edytor::tekst_sciezki(plik),
                    ],
                    false,
                ),
                ostatnia,
            ];
        }
        let sdr = info
            .get("video")
            .and_then(Value::as_object)
            .and_then(|v| v.get("sdr"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let mode = uj
            .get("dopasuj")
            .and_then(Value::as_str)
            .unwrap_or("przytnij");
        obraz = wideo_lib::z_sdr(&fit_filter(w, h, mode), sdr);
    }
    let mut proby: Vec<Vec<String>> = Vec::new();
    if !ass.is_empty() {
        proby.push(vec![obraz.clone(), ass.to_owned()]);
        proby.push(vec![obraz.clone()]);
    } else {
        proby.push(vec![obraz.clone()]);
    }
    for filtry in proby {
        let czesci: Vec<&str> = filtry
            .iter()
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .collect();
        let lancuch = if czesci.is_empty() {
            "null".to_owned()
        } else {
            czesci.join(",")
        };
        let mut udalo = false;
        let mut ff_err: Option<BladSkryptu> = None;
        for (wej, ost) in &wejscia {
            match jedna_klatka(wej, &lancuch, out, *ost) {
                Ok(true) => {
                    udalo = true;
                    break;
                }
                Ok(false) => {}
                Err(e) => {
                    ff_err = Some(e);
                    break;
                }
            }
        }
        if udalo {
            break;
        }
        if let Some(e) = ff_err {
            if filtry.len() == 1 {
                return Err(e);
            }
            log(&format!(
                "! scenorys: {} bez tekstu ekranowego na klatce (ffmpeg bez libass albo kroju)",
                edytor::rdzen_sciezki(out)
            ));
        }
    }
    Ok(t_src)
}

fn opis_ujecia(src: &Source, uj: &Map<String, Value>, t_src: Option<f64>) -> String {
    if src.typ == "kolor" {
        let mut out = format!("plansza {}", src.kolor.as_deref().unwrap_or(""));
        if let Some(b) = &src.blad {
            if !b.is_empty() {
                out.push_str(&format!(" zamiast stock ({b})"));
            }
        }
        return out;
    }
    let zrodlo = src.json.get("zrodlo").and_then(Value::as_str);
    let mut out = if matches!(zrodlo, Some("pexels") | Some("pixabay")) {
        let id = src
            .json
            .get("id")
            .map(fjson::tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        let mut s = format!("stock {id}");
        if let Some(autor) = src.json.get("autor").filter(|v| fjson::prawdziwa(v)) {
            s.push_str(&format!(" ({})", fjson::tekst_pythona(autor)));
        }
        s
    } else {
        let nazwa = src
            .plik
            .as_ref()
            .map(|p| nazwa_pliku(p))
            .unwrap_or_default();
        format!(
            "{} {nazwa}",
            if src.typ == "zdjecie" {
                "zdjęcie"
            } else {
                "wideo"
            }
        )
    };
    if src.typ == "zdjecie" {
        let ruch = uj
            .get("ruch")
            .cloned()
            .unwrap_or_else(|| Value::String("zoom".to_owned()));
        return format!("{out}, ruch {}", fjson::tekst_pythona(&ruch));
    }
    if let Some(t) = t_src {
        out.push_str(&format!(", klatka z {} s pliku", _sek(t)));
    }
    out
}

fn usun_arkusze(katalog: &Path, nazwa: &str) -> Result<(), BladSkryptu> {
    let Ok(rd) = fs::read_dir(katalog) else {
        return Ok(());
    };
    let prefiks = format!("{nazwa}-");
    for e in rd.flatten() {
        let nazwa_pliku = e.file_name().to_string_lossy().into_owned();
        if !nazwa_pliku.starts_with(&prefiks) || !nazwa_pliku.ends_with(".jpg") {
            continue;
        }
        let srodek = &nazwa_pliku[prefiks.len()..nazwa_pliku.len() - 4];
        if srodek.is_empty() || !srodek.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let p = e.path();
        fs::remove_file(&p).map_err(|e| BladSkryptu::from(Blad::systemu(e, &p)))?;
    }
    Ok(())
}

struct Sprzataj(PathBuf);

impl Drop for Sprzataj {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[allow(clippy::too_many_arguments)]
fn scenorys_planu(
    plan: &Map<String, Value>,
    name: &str,
    suffix: &str,
    fmt: &str,
    outdir: &Path,
    plan_dir: &Path,
    uwagi: &[String],
) -> Result<Value, BladSkryptu> {
    let t0 = Instant::now();
    let scenes_val = plan
        .get("sceny")
        .ok_or_else(|| traceback("KeyError", "'sceny'"))?;
    let scenes = scenes_val
        .as_array()
        .ok_or_else(|| {
            traceback(
                "TypeError",
                format!(
                    "'{}' object is not iterable",
                    fjson::typ_pythona(scenes_val)
                ),
            )
        })?
        .as_slice();
    let slug_src = plan
        .get("slug")
        .filter(|v| fjson::prawdziwa(v))
        .or_else(|| plan.get("tytul").filter(|v| fjson::prawdziwa(v)))
        .map(fjson::tekst_pythona)
        .unwrap_or_else(|| "film".to_owned());
    let slug = wideo_lib::slugify(&slug_src, 48);
    let target = dolacz(outdir, &slug);
    utworz_katalog(&target)?;
    let (durs, skad) = czasy_scenorysu(plan, plan_dir)?;
    let mut starts: Vec<f64> = Vec::with_capacity(durs.len());
    let mut acc = 0.0f64;
    for d in &durs {
        starts.push(acc);
        acc += *d;
    }
    let (w0, h0) = wideo_lib::parse_format(fmt).map_err(BladSkryptu::from)?;
    let w = wideo_lib::even(w0 as f64 / 2.0);
    let h = wideo_lib::even(h0 as f64 / 2.0);
    let style = wideo_lib::SubStyle::from_dict(plan.get("napisy"));
    let voice = voice_cfg(plan)?;
    let fade = plan.get("przejscie").and_then(Value::as_str) == Some("przenikanie");
    let mut warns: Vec<String> = Vec::new();
    let mut used: HashSet<Klucz> = HashSet::new();
    let clip_durs: Vec<f64> = durs
        .iter()
        .enumerate()
        .map(|(i, d)| {
            d + if fade && i + 1 < durs.len() {
                XFADE
            } else {
                0.0
            }
        })
        .collect();
    log(&format!("▶ scenorys {fmt}: {} scen", scenes.len()));
    let mut sources: Vec<Source> = Vec::with_capacity(scenes.len());
    for (s, d) in scenes.iter().zip(clip_durs.iter()) {
        let scene = jako_obiekt(s)?;
        sources.push(source_for(
            scene, fmt, *d, plan_dir, &mut used, &mut warns,
        )?);
    }
    let work = wideo_lib::katalog_roboczy("jarvo-scenorys-").map_err(BladSkryptu::from)?;
    let sprzataj = Sprzataj(work.clone());
    let napisy_val = plan.get("napisy").filter(|v| fjson::prawdziwa(v));
    let napisy_map: Map<String, Value> = match napisy_val {
        Some(Value::Object(m)) => m.clone(),
        Some(inne) => {
            return Err(traceback(
                "AttributeError",
                format!(
                    "'{}' object has no attribute 'get'",
                    fjson::typ_pythona(inne)
                ),
            ));
        }
        None => Map::new(),
    };
    let font_plik = napisy_map.get("font_plik").cloned();
    let ma_font = font_plik.as_ref().is_some_and(fjson::prawdziwa);
    if let Some(font_v) = font_plik.as_ref().filter(|v| fjson::prawdziwa(v)) {
        let font_s = path_tekst(font_v)?;
        let src_font = resolve(&font_s, plan_dir)?;
        let fonts = work.join("fonts");
        fs::create_dir(&fonts).map_err(|e| BladSkryptu::from(Blad::systemu(e, &fonts)))?;
        skopiuj2(&src_font, &fonts)?;
    }
    let fontsdir = if ma_font {
        ":fontsdir=fonts".to_owned()
    } else {
        wideo_lib::opcja_fontsdir(None)
    };
    let mut karty: Vec<Karta> = Vec::with_capacity(scenes.len());
    let mut sceny_val: Vec<Value> = Vec::with_capacity(scenes.len());
    for (idx, ((s, src), d)) in scenes
        .iter()
        .zip(sources.iter())
        .zip(durs.iter())
        .enumerate()
    {
        let i = idx + 1;
        let scene = jako_obiekt(s)?;
        let uj = mapa_albo_pusty(scene.get("ujecie"))?;
        let k = chwila_sceny(scene, *d)?;
        let mut ass = String::new();
        if let Some(ekran_v) = scene
            .get("tekst_ekranowy")
            .filter(|v| fjson::prawdziwa(v))
        {
            let nazwa_ass = format!("s{i:02}.ass");
            let tresc = wideo_lib::build_ass(
                w,
                h,
                &[],
                &style,
                Some(&[(0.0, 5.0, fjson::tekst_pythona(ekran_v))]),
                None,
                24.0,
                &[],
            )
            .map_err(BladSkryptu::from)?;
            zapisz_tekst(&work.join(&nazwa_ass), &tresc)?;
            ass = format!("ass={nazwa_ass}{fontsdir}");
        }
        let klatka = work.join(format!("s{i:02}.png"));
        let t_src = klatka_planu(src, &uj, w, h, k, *d, &klatka, &ass)?;
        let tekst = if voice.is_some() {
            let t = match scene.get("tekst") {
                Some(v) if fjson::prawdziwa(v) => fjson::tekst_pythona(v),
                _ => String::new(),
            };
            system::py_strip(&t).to_owned()
        } else {
            String::new()
        };
        let u: Vec<String> = match Regex::new(&format!(r"\bscena {i}\b")) {
            Ok(re) => uwagi
                .iter()
                .filter(|x| re.is_match(x))
                .cloned()
                .collect(),
            Err(_) => Vec::new(),
        };
        karty.push(Karta {
            obraz: if klatka.is_file() {
                Some(klatka.clone())
            } else {
                None
            },
            nr: i as i64,
            czas: format!("{}-{} s", _sek(starts[idx]), _sek(starts[idx] + *d)),
            tekst: tekst.clone(),
            ekran: scene.get("tekst_ekranowy").cloned(),
            zrodlo: opis_ujecia(src, &uj, t_src),
            uwagi: u.clone(),
        });
        let mut sm = Map::new();
        sm.insert("nr".to_owned(), num_i(i as i64));
        sm.insert("start".to_owned(), round_f64(starts[idx], 2));
        sm.insert("koniec".to_owned(), round_f64(starts[idx] + *d, 2));
        sm.insert("sek".to_owned(), round_f64(*d, 2));
        sm.insert("chwila".to_owned(), round_f64(starts[idx] + k, 2));
        sm.insert(
            "tekst".to_owned(),
            if tekst.is_empty() {
                Value::Null
            } else {
                Value::String(tekst)
            },
        );
        sm.insert(
            "tekst_ekranowy".to_owned(),
            scene.get("tekst_ekranowy").cloned().unwrap_or(Value::Null),
        );
        sm.insert("ujecie".to_owned(), Value::Object(src.json.clone()));
        sm.insert(
            "klatka_z_pliku_s".to_owned(),
            t_src.map(|t| round_f64(t, 2)).unwrap_or(Value::Null),
        );
        sm.insert("uwagi".to_owned(), array_str(&u));
        sceny_val.push(Value::Object(sm));
    }
    usun_arkusze(&target, &format!("scenorys{suffix}"))?;
    let naglowek = format!(
        "Scenorys · {}",
        plan.get("tytul")
            .filter(|v| fjson::prawdziwa(v))
            .map(fjson::tekst_pythona)
            .unwrap_or_else(|| slug.clone())
    );
    let podpis = format!(
        "{fmt} · scen: {} · {} s · czasy: {skad}",
        scenes.len(),
        _sek(durs.iter().sum())
    );
    let arkusze = arkusz::arkusze_scenorysu(
        &karty,
        &naglowek,
        &podpis,
        w,
        h,
        &target,
        &format!("scenorys{suffix}"),
    )?;
    drop(sprzataj);
    for a in &arkusze {
        for s in &mut sceny_val {
            if let Value::Object(sm) = s {
                let nr = sm.get("nr").and_then(Value::as_i64).unwrap_or(0);
                if a.sceny.contains(&nr) {
                    sm.insert("arkusz".to_owned(), Value::String(a.plik.clone()));
                }
            }
        }
    }
    let mut ostr = warns.clone();
    for x in uwagi {
        if !RE_SCENA_NR.is_match(x) {
            ostr.push(x.clone());
        }
    }
    let mut wynik = Map::new();
    wynik.insert(
        "tytul".to_owned(),
        plan.get("tytul").cloned().unwrap_or(Value::Null),
    );
    wynik.insert("wariant".to_owned(), Value::String(name.to_owned()));
    wynik.insert("format".to_owned(), Value::String(fmt.to_owned()));
    wynik.insert("zrodlo".to_owned(), Value::String("plan".to_owned()));
    wynik.insert("czasy".to_owned(), Value::String(skad));
    wynik.insert(
        "sek".to_owned(),
        round_f64(durs.iter().sum(), 2),
    );
    wynik.insert(
        "arkusze".to_owned(),
        Value::Array(
            arkusze
                .iter()
                .map(|a| Value::String(a.plik.clone()))
                .collect(),
        ),
    );
    wynik.insert("sceny".to_owned(), Value::Array(sceny_val));
    wynik.insert("ostrzezenia".to_owned(), array_str(&ostr));
    wynik.insert(
        "czas_s".to_owned(),
        round_f64(t0.elapsed().as_secs_f64(), 2),
    );
    wynik.insert(
        "dalej".to_owned(),
        Value::String(SCENORYS_DALEJ.to_owned()),
    );
    let sciezka_json = target.join(format!("scenorys{suffix}.json"));
    zapisz_json(&sciezka_json, &Value::Object(wynik.clone()))?;
    wynik.insert(
        "plik".to_owned(),
        Value::String(edytor::as_posix(&sciezka_json)),
    );
    Ok(Value::Object(wynik))
}

fn kompozycja_kodu(p: &Path) -> Result<(PathBuf, bool), BladSkryptu> {
    let strona = if p.is_dir() {
        p.join("index.html")
    } else {
        p.to_path_buf()
    };
    if !strona.is_file() {
        return Err(BladSkryptu::SystemExit(format!(
            "Brak strony kompozycji {}: podaj --kompozycja (katalog projektu HyperFrames z index.html albo strona .html z kontraktem jarvo)",
            edytor::tekst_sciezki(&strona)
        )));
    }
    let tekst = czytaj_tekst_lossy(&strona)?;
    Ok((strona, tekst.contains("data-composition-id")))
}

fn klatki_kodu(
    strona: &Path,
    hyperframes: bool,
    czasy: &[f64],
    katalog: &Path,
) -> Result<Vec<Option<PathBuf>>, BladSkryptu> {
    let at = czasy
        .iter()
        .map(|t| format!("{t:.3}"))
        .collect::<Vec<_>>()
        .join(",");
    let cmd: Vec<String> = if hyperframes {
        let Some(hf) = system::ktory(OsStr::new("hyperframes"), None) else {
            return Err(BladSkryptu::SystemExit(
                "Brak hyperframes w PATH (narzędzia npm floty z instalacji Jarva)".to_owned(),
            ));
        };
        vec![
            hf.to_string_lossy().into_owned(),
            "snapshot".to_owned(),
            edytor::tekst_sciezki(&rodzic_zwykly(strona)),
            "--at".to_owned(),
            at,
            "--no-end".to_owned(),
            "--json".to_owned(),
            "-o".to_owned(),
            edytor::tekst_sciezki(katalog),
        ]
    } else {
        vec![
            sys_executable(),
            edytor::tekst_sciezki(&HERE.join("html_wideo.py")),
            "klatki".to_owned(),
            edytor::tekst_sciezki(strona),
            "--czasy".to_owned(),
            at,
            "--preset".to_owned(),
            "jarvo".to_owned(),
            "--out".to_owned(),
            edytor::tekst_sciezki(katalog),
        ]
    };
    let label = if hyperframes {
        "hyperframes snapshot"
    } else {
        "html_wideo.py klatki"
    };
    log(&format!(
        "▶ scenorys: {} klatek kompozycji ({label})",
        czasy.len()
    ));
    let out = Command::new(&cmd[0])
        .args(&cmd[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&cmd[0]))))?;
    let stdout_lossy = String::from_utf8_lossy(&out.stdout);
    let stderr_lossy = String::from_utf8_lossy(&out.stderr);
    let stdout = przenosne::nowe_linie(&stdout_lossy).into_owned();
    let stderr = przenosne::nowe_linie(&stderr_lossy).into_owned();
    let kod = out.status.code().unwrap_or(1);
    if kod != 0 || !stdout.contains('{') {
        let wybrane = if !stderr.is_empty() {
            stderr.as_str()
        } else if !stdout.is_empty() {
            stdout.as_str()
        } else {
            ""
        };
        let ogon = ogon_linii(wybrane, 6);
        return Err(BladSkryptu::SystemExit(format!(
            "Klatki kompozycji nie wyszły ({label}):\n{ogon}"
        )));
    }
    let start = stdout.find('{').unwrap_or(0);
    let dane = parsuj_json(&stdout[start..]).map_err(BladSkryptu::from)?;
    let obj = jako_obiekt(&dane)?;
    if hyperframes {
        let mut po_czasie: HashMap<String, PathBuf> = HashMap::new();
        if let Some(frames) = obj.get("frames").filter(|v| fjson::prawdziwa(v)) {
            let arr = frames.as_array().ok_or_else(|| {
                traceback(
                    "TypeError",
                    format!(
                        "'{}' object is not iterable",
                        fjson::typ_pythona(frames)
                    ),
                )
            })?;
            for f in arr {
                let fo = jako_obiekt(f)?;
                let time_v = fo
                    .get("time")
                    .ok_or_else(|| traceback("KeyError", "'time'"))?;
                let time = float_v(time_v)?;
                let path_v = fo
                    .get("path")
                    .ok_or_else(|| traceback("KeyError", "'path'"))?;
                let path_s = path_tekst(path_v)?;
                po_czasie.insert(format!("{time:.3}"), sciezka(&path_s));
            }
        }
        return Ok(czasy
            .iter()
            .map(|t| po_czasie.get(&format!("{t:.3}")).cloned())
            .collect());
    }
    let mut obrazy: Vec<Option<PathBuf>> = Vec::new();
    if let Some(klatki) = obj.get("klatki").filter(|v| fjson::prawdziwa(v)) {
        let arr = klatki.as_array().ok_or_else(|| {
            traceback(
                "TypeError",
                format!(
                    "'{}' object is not iterable",
                    fjson::typ_pythona(klatki)
                ),
            )
        })?;
        for p in arr {
            let ps = path_tekst(p)?;
            obrazy.push(Some(sciezka(&ps)));
        }
    }
    while obrazy.len() < czasy.len() {
        obrazy.push(None);
    }
    obrazy.truncate(czasy.len());
    Ok(obrazy)
}

#[derive(Clone, Debug)]
struct ScenaKodu {
    nr: i64,
    id: Option<Value>,
    start: f64,
    sek: f64,
    tekst: String,
}

fn sceny_kodu(
    zrodlo: &Path,
    kompozycja: Option<&Path>,
) -> Result<(Vec<ScenaKodu>, PathBuf, bool, String), BladSkryptu> {
    let os_plik: Option<PathBuf>;
    let strona_z: PathBuf;
    if edytor::sufiks_sciezki(zrodlo).to_lowercase() == ".json" {
        os_plik = Some(zrodlo.to_path_buf());
        strona_z = kompozycja
            .map(Path::to_path_buf)
            .unwrap_or_else(|| rodzic_zwykly(zrodlo));
    } else {
        let baza = if zrodlo.is_dir() {
            zrodlo.to_path_buf()
        } else {
            rodzic_zwykly(zrodlo)
        };
        let kandydat = baza.join("os_czasu.json");
        os_plik = if kandydat.is_file() {
            Some(kandydat)
        } else {
            None
        };
        strona_z = kompozycja
            .map(Path::to_path_buf)
            .unwrap_or_else(|| zrodlo.to_path_buf());
    }
    let (strona, hf) = kompozycja_kodu(&strona_z)?;
    let mut sceny: Vec<ScenaKodu> = Vec::new();
    let skad: String;
    if let Some(os_p) = &os_plik {
        let os_val = czytaj_json(os_p)?;
        let os_map = jako_obiekt(&os_val)?;
        let mut zdania: HashMap<String, String> = HashMap::new();
        if let Some(zd) = os_map.get("zdania").filter(|v| fjson::prawdziwa(v)) {
            let arr = zd.as_array().ok_or_else(|| {
                traceback(
                    "TypeError",
                    format!("'{}' object is not iterable", fjson::typ_pythona(zd)),
                )
            })?;
            for z in arr {
                let zo = jako_obiekt(z)?;
                let id_v = zo
                    .get("id")
                    .ok_or_else(|| traceback("KeyError", "'id'"))?;
                let id_s = id_v.as_str().ok_or_else(|| {
                    traceback(
                        "TypeError",
                        format!(
                            "unhashable type: '{}'",
                            fjson::typ_pythona(id_v)
                        ),
                    )
                })?;
                let t_v = zo
                    .get("tekst")
                    .ok_or_else(|| traceback("KeyError", "'tekst'"))?;
                let t_s = t_v.as_str().ok_or_else(|| {
                    traceback("TypeError", "expected str instance")
                })?;
                zdania.insert(id_s.to_owned(), t_s.to_owned());
            }
        }
        if let Some(uj) = os_map.get("ujecia").filter(|v| fjson::prawdziwa(v)) {
            let arr = uj.as_array().ok_or_else(|| {
                traceback(
                    "TypeError",
                    format!("'{}' object is not iterable", fjson::typ_pythona(uj)),
                )
            })?;
            for (i, u) in arr.iter().enumerate() {
                let uo = jako_obiekt(u)?;
                let nr = match uo.get("nr") {
                    Some(v) if fjson::prawdziwa(v) => int_v(v)?,
                    _ => (i + 1) as i64,
                };
                let id = uo.get("id").cloned();
                let start_v = uo
                    .get("start")
                    .ok_or_else(|| traceback("KeyError", "'start'"))?;
                let start = float_v(start_v)?;
                let sek_v = uo
                    .get("sek")
                    .ok_or_else(|| traceback("KeyError", "'sek'"))?;
                let sek = float_v(sek_v)?;
                let mut teksty: Vec<String> = Vec::new();
                if let Some(zs) = uo.get("zdania").filter(|v| fjson::prawdziwa(v)) {
                    if let Some(arr_z) = zs.as_array() {
                        for z in arr_z {
                            if let Some(zs_str) = z.as_str() {
                                if let Some(t) = zdania.get(zs_str) {
                                    teksty.push(t.clone());
                                }
                            }
                        }
                    }
                }
                sceny.push(ScenaKodu {
                    nr,
                    id,
                    start,
                    sek,
                    tekst: teksty.join(" "),
                });
            }
        }
        skad = format!(
            "oś czasu lektora ({})",
            nazwa_pliku(os_p)
        );
    } else {
        let html = czytaj_tekst_lossy(&strona)?;
        let mut sekcje: Vec<(f64, f64)> = Vec::new();
        for m in RE_SEC_HTML.captures_iter(&html) {
            let a_s = m.get(2).map(|x| x.as_str()).unwrap_or("");
            let d_s = m.get(4).map(|x| x.as_str()).unwrap_or("");
            let a = float_arg(a_s)?;
            let d = float_arg(d_s)?;
            sekcje.push((a, d));
        }
        sekcje.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        sekcje.dedup();
        for (i, (a, d)) in sekcje.into_iter().enumerate() {
            sceny.push(ScenaKodu {
                nr: (i + 1) as i64,
                id: None,
                start: a,
                sek: d,
                tekst: String::new(),
            });
        }
        skad = "sekcje kompozycji".to_owned();
    }
    if sceny.is_empty() {
        let opis = os_plik
            .as_ref()
            .map(|p| edytor::tekst_sciezki(p))
            .unwrap_or_else(|| edytor::tekst_sciezki(&strona));
        return Err(BladSkryptu::SystemExit(format!(
            "Brak scen w {opis}: os_czasu.json z `film.py narracja` albo sekcje <section data-start data-duration> w kompozycji"
        )));
    }
    Ok((sceny, strona, hf, skad))
}

fn scenorys_kodu(
    zrodlo: &Path,
    kompozycja: Option<&Path>,
    outdir: &Path,
) -> Result<Value, BladSkryptu> {
    let t0 = Instant::now();
    let (sceny, strona, hf, skad) = sceny_kodu(zrodlo, kompozycja)?;
    let chwile: Vec<f64> = sceny
        .iter()
        .map(|s| edytor::zaokraglij(s.start + s.sek / 2.0, 3))
        .collect();
    let parent_nazwa = strona
        .parent()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let slug_kodu = wideo_lib::slugify(&parent_nazwa, 48);
    let target = dolacz(outdir, &slug_kodu);
    utworz_katalog(&target)?;
    let zrodlo_opis = format!(
        "{} {}/{}",
        if hf { "HyperFrames" } else { "strona" },
        parent_nazwa,
        nazwa_pliku(&strona)
    );
    let work = wideo_lib::katalog_roboczy("jarvo-scenorys-").map_err(BladSkryptu::from)?;
    let sprzataj = Sprzataj(work.clone());
    let obrazy = klatki_kodu(&strona, hf, &chwile, &work.join("klatki"))?;
    let mut w = 1080i64;
    let mut h = 1920i64;
    for p in obrazy.iter().flatten() {
        if p.is_file() {
            if let Ok(info) = wideo_lib::probe(p) {
                if let Some((ww, hh)) = info
                    .get("video")
                    .and_then(Value::as_object)
                    .and_then(|v| {
                        let ww = v.get("width").and_then(Value::as_i64)?;
                        let hh = v.get("height").and_then(Value::as_i64)?;
                        Some((ww, hh))
                    })
                {
                    w = ww;
                    h = hh;
                    break;
                }
            }
        }
    }
    let mut karty: Vec<Karta> = Vec::with_capacity(sceny.len());
    for ((s, t), p) in sceny.iter().zip(chwile.iter()).zip(obrazy.iter()) {
        let obraz = p.as_ref().filter(|x| x.is_file()).cloned();
        karty.push(Karta {
            obraz: obraz.clone(),
            nr: s.nr,
            czas: format!("{}-{} s", _sek(s.start), _sek(s.start + s.sek)),
            tekst: s.tekst.clone(),
            ekran: None,
            zrodlo: format!(
                "kod: {zrodlo_opis}, klatka z {} s",
                _sek(*t)
            ),
            uwagi: if obraz.is_some() {
                Vec::new()
            } else {
                vec!["klatka nie wyszła".to_owned()]
            },
        });
    }
    let dl = sceny
        .iter()
        .map(|s| s.start + s.sek)
        .fold(f64::NEG_INFINITY, f64::max);
    usun_arkusze(&target, "scenorys")?;
    let arkusze = arkusz::arkusze_scenorysu(
        &karty,
        &format!("Scenorys · {parent_nazwa}"),
        &format!(
            "{w}×{h} · scen: {} · {} s · czasy: {skad}",
            sceny.len(),
            _sek(dl)
        ),
        w,
        h,
        &target,
        "scenorys",
    )?;
    drop(sprzataj);
    let mut opis: Vec<Value> = Vec::with_capacity(sceny.len());
    for ((s, t), k) in sceny.iter().zip(chwile.iter()).zip(karty.iter()) {
        let arkusz = arkusze
            .iter()
            .find(|a| a.sceny.contains(&s.nr))
            .map(|a| a.plik.clone())
            .ok_or_else(|| traceback("StopIteration", ""))?;
        let mut uj = Map::new();
        uj.insert("typ".to_owned(), Value::String("kod".to_owned()));
        uj.insert(
            "kompozycja".to_owned(),
            Value::String(edytor::as_posix(&strona)),
        );
        uj.insert("hyperframes".to_owned(), Value::Bool(hf));
        let mut o = Map::new();
        o.insert("nr".to_owned(), num_i(s.nr));
        o.insert("id".to_owned(), s.id.clone().unwrap_or(Value::Null));
        o.insert("start".to_owned(), round_f64(s.start, 2));
        o.insert("koniec".to_owned(), round_f64(s.start + s.sek, 2));
        o.insert("sek".to_owned(), round_f64(s.sek, 2));
        o.insert("chwila".to_owned(), num_f64(*t));
        o.insert(
            "tekst".to_owned(),
            if s.tekst.is_empty() {
                Value::Null
            } else {
                Value::String(s.tekst.clone())
            },
        );
        o.insert("ujecie".to_owned(), Value::Object(uj));
        o.insert("uwagi".to_owned(), array_str(&k.uwagi));
        o.insert("arkusz".to_owned(), Value::String(arkusz));
        opis.push(Value::Object(o));
    }
    let mut wynik = Map::new();
    wynik.insert(
        "tytul".to_owned(),
        Value::String(parent_nazwa),
    );
    wynik.insert("format".to_owned(), Value::String(format!("{w}x{h}")));
    wynik.insert("zrodlo".to_owned(), Value::String("kod".to_owned()));
    wynik.insert("czasy".to_owned(), Value::String(skad));
    wynik.insert("sek".to_owned(), round_f64(dl, 2));
    wynik.insert(
        "arkusze".to_owned(),
        Value::Array(
            arkusze
                .iter()
                .map(|a| Value::String(a.plik.clone()))
                .collect(),
        ),
    );
    wynik.insert("sceny".to_owned(), Value::Array(opis));
    wynik.insert("ostrzezenia".to_owned(), Value::Array(Vec::new()));
    wynik.insert(
        "czas_s".to_owned(),
        round_f64(t0.elapsed().as_secs_f64(), 2),
    );
    wynik.insert(
        "dalej".to_owned(),
        Value::String(SCENORYS_DALEJ.to_owned()),
    );
    let sciezka_json = target.join("scenorys.json");
    zapisz_json(&sciezka_json, &Value::Object(wynik.clone()))?;
    wynik.insert(
        "plik".to_owned(),
        Value::String(edytor::as_posix(&sciezka_json)),
    );
    Ok(Value::Object(wynik))
}

fn cmd_scenorys(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let plan_s = pole_tekst(pola, "plan")?;
    let zrodlo = sciezka(&plan_s);
    if !zrodlo.exists() {
        return Err(BladSkryptu::SystemExit(format!(
            "Brak pliku: {}",
            edytor::tekst_sciezki(&zrodlo)
        )));
    }
    wideo_lib::need("ffmpeg").map_err(BladSkryptu::from)?;
    let dane: Option<Value> = if zrodlo.is_file()
        && edytor::sufiks_sciezki(&zrodlo).to_lowercase() == ".json"
    {
        let v = czytaj_json(&zrodlo)?;
        if matches!(v, Value::Null) {
            None
        } else {
            Some(v)
        }
    } else {
        None
    };
    let out_s = pole_tekst_opt(pola, "out").unwrap_or_else(|| "out/wideo".to_owned());
    let outdir = sciezka(&out_s);
    let wynik = match &dane {
        Some(Value::Object(dane_map)) if dane_map.contains_key("sceny") => {
            let resolved = edytor::resolve_sciezki(&zrodlo);
            let plan_dir = rodzic_zwykly(&resolved);
            let report = check_plan(dane_map, &plan_dir)?;
            if !report.get("ok").is_some_and(fjson::prawdziwa) {
                println!("{}", fjson::dumps(&report, false, false, Some(1)));
                return Ok(1);
            }
            let bazowa_val = dane_map
                .get("nazwa_bazowa")
                .cloned()
                .unwrap_or_else(|| Value::String("A".to_owned()));
            let name = pole_tekst_opt(pola, "wariant")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| fjson::tekst_pythona(&bazowa_val));
            let vplan = variant_plan(dane_map, &name)?;
            let uwagi: Vec<String> = if bazowa_val.as_str() == Some(name.as_str()) {
                report
                    .get("ostrzezenia")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(fjson::tekst_pythona).collect())
                    .unwrap_or_default()
            } else {
                let rep2 = check_plan(&vplan, &plan_dir)?;
                rep2.get("ostrzezenia")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(fjson::tekst_pythona).collect())
                    .unwrap_or_default()
            };
            let suffix = if dane_map.get("warianty").is_some_and(fjson::prawdziwa) {
                format!("-{}", wideo_lib::slugify(&name, 16))
            } else {
                String::new()
            };
            let fmts = formats_of(dane_map, pole_tekst_opt(pola, "format").as_deref())?;
            let fmt = fmts
                .get(0)
                .cloned()
                .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
            scenorys_planu(&vplan, &name, &suffix, &fmt, &outdir, &plan_dir, &uwagi)?
        }
        Some(Value::Object(dane_map)) if dane_map.contains_key("ujecia") => {
            let komp = pole_tekst_opt(pola, "kompozycja")
                .filter(|s| !s.is_empty())
                .map(|s| edytor::resolve_sciezki(&sciezka(&s)));
            scenorys_kodu(
                &edytor::resolve_sciezki(&zrodlo),
                komp.as_deref(),
                &outdir,
            )?
        }
        None => {
            let komp = pole_tekst_opt(pola, "kompozycja")
                .filter(|s| !s.is_empty())
                .map(|s| edytor::resolve_sciezki(&sciezka(&s)));
            scenorys_kodu(
                &edytor::resolve_sciezki(&zrodlo),
                komp.as_deref(),
                &outdir,
            )?
        }
        _ => {
            return Err(BladSkryptu::SystemExit(format!(
                "{}: to ani plan filmu (`sceny`), ani oś czasu lektora z `narracja` (`ujecia`)",
                nazwa_pliku(&zrodlo)
            )));
        }
    };
    if let Some(ost) = wynik.get("ostrzezenia").and_then(Value::as_array) {
        for x in ost {
            log(&format!("! {}", fjson::tekst_pythona(x)));
        }
    }
    let mut out = Map::new();
    out.insert("ok".to_owned(), Value::Bool(true));
    out.insert(
        "scenorys".to_owned(),
        wynik.get("plik").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "arkusze".to_owned(),
        wynik.get("arkusze").cloned().unwrap_or(Value::Array(Vec::new())),
    );
    out.insert(
        "sceny".to_owned(),
        num_i(
            wynik
                .get("sceny")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0) as i64,
        ),
    );
    out.insert(
        "sek".to_owned(),
        wynik.get("sek").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "czasy".to_owned(),
        wynik.get("czasy").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "czas_s".to_owned(),
        wynik.get("czas_s").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "dalej".to_owned(),
        wynik.get("dalej").cloned().unwrap_or(Value::Null),
    );
    println!("{}", fjson::dumps(&Value::Object(out), false, false, Some(1)));
    Ok(0)
}

// ------------------------------------------------------------------ narracja

#[derive(Clone, Debug)]
struct Linia {
    wiersz: i64,
    tekst: String,
    slowa: Vec<String>,
    podzialy: Vec<usize>,
    chwile: Vec<(String, usize)>,
}

#[derive(Clone, Debug)]
struct LiniaNarracji {
    wiersz: i64,
    tekst: String,
    slowa: Vec<String>,
    podzialy: Vec<usize>,
    chwile: Vec<(String, usize)>,
    rozdzial: usize,
    ujecie: usize,
    zdanie: usize,
    pauza: String,
    id: String,
    tts_slowa: Vec<String>,
    tts: String,
    mapa: Vec<(usize, usize, usize, usize)>,
    wymowa: Vec<String>,
}

#[derive(Clone, Debug, Default)]
struct Rozdzial {
    tytul: String,
    akapity: Vec<Vec<Linia>>,
}

struct Narracja {
    rozdzialy: Vec<Rozdzial>,
    bledy: Vec<String>,
    ostrzezenia: Vec<String>,
}

fn _znaki(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .collect()
}

fn kilka_zdan(tekst: &str) -> bool {
    for m in RE_KILKA_ZDAN.captures_iter(tekst) {
        let poprzednie = m
            .get(1)
            .map(|x| x.as_str().to_lowercase())
            .unwrap_or_default();
        let poprzednie = poprzednie.trim_end_matches('.');
        if !SKROTY.contains(&poprzednie) && !RE_CYFRY.is_match(poprzednie) {
            return true;
        }
    }
    false
}

fn kontrola_tekstu(rozdzialy: &[Rozdzial]) -> Vec<String> {
    let akapity: Vec<&Vec<Linia>> = rozdzialy
        .iter()
        .flat_map(|r| r.akapity.iter())
        .collect();
    let mut out: Vec<String> = Vec::new();
    let Some(pierwsza) = akapity.first().and_then(|a| a.first()) else {
        return out;
    };
    if RE_START_POWITANIE.is_match(&pierwsza.tekst) {
        out.push(format!(
            "wiersz {}: start od powitania; zacznij w sytuacji widza (scenariusz/references/narracja.md, zasada 1)",
            pierwsza.wiersz
        ));
    } else if RE_START_DEFINICJA.is_match(&pierwsza.tekst) {
        out.push(format!(
            "wiersz {}: start od definicji; zacznij w sytuacji widza, nazwę podaj później (zasady 1 i 6)",
            pierwsza.wiersz
        ));
    }
    let lista: Vec<String> = akapity
        .iter()
        .filter_map(|a| a.first())
        .filter(|ln| RE_AKAPIT_LISTA.is_match(&ln.tekst))
        .map(|ln| ln.wiersz.to_string())
        .collect();
    if lista.len() >= 2 {
        out.push(format!(
            "wiersze {}: akapity zaczynają się jak lista; połącz je przyczyną (więc, ale, dlatego), żeby była jedna linia opowieści (zasada 2)",
            lista.join(", ")
        ));
    }
    for a in &akapity {
        for ln in a.iter() {
            if let Some(m) = RE_OPIS_OBRAZU.find(&ln.tekst) {
                out.push(format!(
                    "wiersz {}: lektor opisuje obraz („{}”); powiedz to, czego obraz nie mówi (zasada 7)",
                    ln.wiersz,
                    m.as_str()
                ));
            }
        }
    }
    if let Some(ostatni) = akapity.last() {
        for ln in ostatni.iter() {
            if RE_KONIEC_STRESZCZA.is_match(&ln.tekst) {
                out.push(format!(
                    "wiersz {}: koniec streszcza; wróć do sytuacji z początku i pokaż ją inaczej (zasada 8)",
                    ln.wiersz
                ));
            }
        }
    }
    if rozdzialy.len() > 1 {
        for (i, r) in rozdzialy[..rozdzialy.len() - 1].iter().enumerate() {
            if let Some(ostatnie) = r.akapity.last().and_then(|a| a.last()) {
                if !ostatnie.tekst.trim_end().ends_with('?') {
                    let nazwa = format!("rozdział {}", i + 1)
                        + if !r.tytul.is_empty() {
                            format!(" „{}”", r.tytul)
                        } else {
                            String::new()
                        };
                    out.push(format!(
                        "wiersz {}: {nazwa} nie kończy się pytaniem, na które odpowiada następny (zasada 9)",
                        ostatnie.wiersz
                    ));
                }
            }
        }
    }
    out
}

fn parse_narracja(tekst: &str) -> Narracja {
    let mut bledy: Vec<String> = Vec::new();
    let mut ostrz: Vec<String> = Vec::new();
    let mut rozdzialy: Vec<Rozdzial> = Vec::new();
    let mut w_akapicie = false;
    let mut nazwy: HashSet<String> = HashSet::new();
    let normalizowany = przenosne::nowe_linie(tekst);
    for (idx, surowa) in normalizowany.lines().enumerate() {
        let nr = (idx + 1) as i64;
        let wiersz = system::py_strip(surowa);
        if wiersz.starts_with("//") {
            continue;
        }
        if wiersz.is_empty() {
            w_akapicie = false;
            continue;
        }
        if wiersz.starts_with('#') {
            let tytul = system::py_strip(wiersz.trim_start_matches('#')).to_owned();
            rozdzialy.push(Rozdzial {
                tytul,
                akapity: Vec::new(),
            });
            w_akapicie = false;
            continue;
        }
        let mut slowa: Vec<String> = Vec::new();
        let mut podzialy_set: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
        let mut chwile: Vec<(String, usize)> = Vec::new();
        for m in RE_TOKEN_NARRACJA.find_iter(wiersz) {
            let tok = m.as_str();
            if tok == "|" {
                if !slowa.is_empty() {
                    podzialy_set.insert(slowa.len() - 1);
                }
            } else if tok.starts_with('{') && tok.ends_with('}') && tok.len() >= 2 {
                let nazwa = system::py_strip(&tok[1..tok.len() - 1]);
                if !RE_NAZWA_CHWILI.is_match(nazwa) {
                    bledy.push(format!(
                        "wiersz {nr}: chwila {tok}: nazwa z liter, cyfr, _ i - (np. {{licznik}})"
                    ));
                } else if RE_AUTO_CHWILA.is_match(nazwa) {
                    bledy.push(format!(
                        "wiersz {nr}: chwila {tok} zajęta (u3, u3.z2, r1, start, koniec nadaje skrypt)"
                    ));
                } else if nazwy.contains(nazwa) {
                    bledy.push(format!(
                        "wiersz {nr}: chwila {tok} już jest; nazwy chwil muszą być różne"
                    ));
                } else {
                    nazwy.insert(nazwa.to_owned());
                    chwile.push((nazwa.to_owned(), slowa.len()));
                }
            } else if tok == "{" || tok == "}" {
                bledy.push(format!(
                    "wiersz {nr}: niedomknięta chwila (samo „{tok}”; zapis: {{nazwa}}słowo)"
                ));
            } else {
                slowa.push(tok.to_owned());
            }
        }
        if slowa.is_empty() {
            bledy.push(format!("wiersz {nr}: linia bez słów do przeczytania"));
            continue;
        }
        if rozdzialy.is_empty() {
            rozdzialy.push(Rozdzial {
                tytul: String::new(),
                akapity: Vec::new(),
            });
        }
        if !w_akapicie {
            if let Some(r) = rozdzialy.last_mut() {
                r.akapity.push(Vec::new());
            }
            w_akapicie = true;
        }
        let czysty = slowa.join(" ");
        podzialy_set.insert(slowa.len() - 1);
        let podzialy: Vec<usize> = podzialy_set.into_iter().collect();
        let linia = Linia {
            wiersz: nr,
            tekst: czysty.clone(),
            slowa: slowa.clone(),
            podzialy: podzialy.clone(),
            chwile,
        };
        if slowa.len() > SLOW_W_ZDANIU {
            ostrz.push(format!(
                "wiersz {nr}: zdanie ma {} słów (> {SLOW_W_ZDANIU}): podziel na dwa",
                slowa.len()
            ));
        }
        if kilka_zdan(&czysty) {
            ostrz.push(format!(
                "wiersz {nr}: kilka zdań w jednej linii: każde zdanie w osobnej (pauzy i chwile liczone na linię)"
            ));
        }
        let mut poczatek = 0usize;
        for k in &podzialy {
            if let Some(fragment) = slowa.get(poczatek..=*k) {
                let napis = fragment.join(" ");
                let znakow = napis.chars().count();
                if znakow > ZNAKOW_W_NAPISIE {
                    let skrot: String = napis.chars().take(30).collect();
                    ostrz.push(format!(
                        "wiersz {nr}: napis „{skrot}…” ma {znakow} znaków (> {ZNAKOW_W_NAPISIE}): dodaj | w miejscu oddechu"
                    ));
                }
            }
            poczatek = *k + 1;
        }
        if let Some(r) = rozdzialy.last_mut() {
            if let Some(a) = r.akapity.last_mut() {
                a.push(linia);
            }
        }
    }
    rozdzialy.retain(|r| !r.akapity.is_empty());
    if rozdzialy.is_empty() {
        bledy.push("narracja bez zdań".to_owned());
    }
    ostrz.extend(kontrola_tekstu(&rozdzialy));
    for r in &rozdzialy {
        for a in &r.akapity {
            if a.len() > ZDAN_W_UJECIU {
                if let Some(pierwsza) = a.first() {
                    ostrz.push(format!(
                        "wiersz {}: akapit ma {} zdań (> {ZDAN_W_UJECIU}): podziel na dwa ujęcia",
                        pierwsza.wiersz,
                        a.len()
                    ));
                }
            }
        }
    }
    Narracja {
        rozdzialy,
        bledy,
        ostrzezenia: ostrz,
    }
}

fn rdzen_tok(tok: &str) -> String {
    let a = tok.trim_matches(|c| ZNAKI_BRZEGU.contains(c));
    let b = a.trim_end_matches(|c| ",.;:!?…".contains(c));
    let c = b.trim_matches(|c| ZNAKI_BRZEGU.contains(c));
    c.to_lowercase()
}

fn do_czytania(
    slowa: &[String],
    wymowa: &IndexMap<String, String>,
) -> (Vec<String>, Vec<(usize, usize, usize, usize)>, Vec<String>) {
    let mut klucze: Vec<(Vec<String>, Vec<String>, String)> = wymowa
        .iter()
        .filter(|(k, v)| {
            !system::py_strip(k.as_str()).is_empty()
                && !system::py_strip(v.as_str()).is_empty()
        })
        .map(|(k, v)| {
            (
                system::py_split(k).map(rdzen_tok).collect(),
                system::py_split(v).map(str::to_owned).collect(),
                k.clone(),
            )
        })
        .collect();
    klucze.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
    let mut tts: Vec<String> = Vec::new();
    let mut mapa: Vec<(usize, usize, usize, usize)> = Vec::new();
    let mut uzyte: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < slowa.len() {
        let mut zamieniono = false;
        for (klucz, zamiana, termin) in &klucze {
            let n = klucz.len();
            if n == 0 || i + n > slowa.len() {
                continue;
            }
            let pasuje = (0..n).all(|k| {
                rdzen_tok(&slowa[i + k]).as_str() == klucz[k].as_str()
            });
            if !pasuje {
                continue;
            }
            let ostatnie = &slowa[i + n - 1];
            let bez_ogona = ostatnie.trim_end_matches(|c| ",.;:!?…".contains(c));
            let ogon = &ostatnie[bez_ogona.len()..];
            let a = tts.len();
            if zamiana.is_empty() {
                continue;
            }
            for (k, czesc) in zamiana.iter().enumerate() {
                if k + 1 == zamiana.len() {
                    tts.push(format!("{czesc}{ogon}"));
                } else {
                    tts.push(czesc.clone());
                }
            }
            for k in 0..n {
                mapa.push((a, tts.len(), k, n));
            }
            uzyte.push(termin.clone());
            i += n;
            zamieniono = true;
            break;
        }
        if !zamieniono {
            mapa.push((tts.len(), tts.len() + 1, 0, 1));
            tts.push(slowa[i].clone());
            i += 1;
        }
    }
    (tts, mapa, uzyte)
}

fn linie_narracji(narr: &Narracja, wymowa: &IndexMap<String, String>) -> Vec<LiniaNarracji> {
    let mut out: Vec<LiniaNarracji> = Vec::new();
    let mut u = 0usize;
    for (ri, r) in narr.rozdzialy.iter().enumerate() {
        for (ai, akapit) in r.akapity.iter().enumerate() {
            u += 1;
            for (zi, ln) in akapit.iter().enumerate() {
                let pauza = if out.is_empty() {
                    "wstep"
                } else if zi > 0 {
                    "zdanie"
                } else if ai > 0 {
                    "akapit"
                } else {
                    "rozdzial"
                };
                let (tts_slowa, mapa, uzyte) = do_czytania(&ln.slowa, wymowa);
                out.push(LiniaNarracji {
                    wiersz: ln.wiersz,
                    tekst: ln.tekst.clone(),
                    slowa: ln.slowa.clone(),
                    podzialy: ln.podzialy.clone(),
                    chwile: ln.chwile.clone(),
                    rozdzial: ri + 1,
                    ujecie: u,
                    zdanie: zi + 1,
                    pauza: pauza.to_owned(),
                    id: format!("u{u}.z{}", zi + 1),
                    tts: tts_slowa.join(" "),
                    tts_slowa,
                    mapa,
                    wymowa: uzyte,
                });
            }
        }
    }
    out
}

fn czasy_tokenow(tokeny: &[String], slowa: &[Word]) -> Vec<(f64, f64, i64)> {
    if slowa.is_empty() {
        return vec![(0.0, 0.0, -1); tokeny.len()];
    }
    let zn_s: Vec<String> = slowa.iter().map(|w| _znaki(&w.text)).collect();
    let zn_t: Vec<String> = tokeny.iter().map(|t| _znaki(t)).collect();
    let suma_s: usize = zn_s.iter().map(|s| s.chars().count()).sum();
    let suma_t: usize = zn_t.iter().map(|s| s.chars().count()).sum();
    let skala = (if suma_s == 0 { 1.0 } else { suma_s as f64 })
        / (if suma_t == 0 { 1.0 } else { suma_t as f64 });
    let mut granice: Vec<(usize, usize)> = Vec::with_capacity(zn_s.len());
    let mut poz = 0usize;
    for z in &zn_s {
        let dl = z.chars().count();
        granice.push((poz, poz + dl));
        poz += dl;
    }
    let mut out: Vec<(f64, f64, i64)> = Vec::with_capacity(tokeny.len());
    let mut poz_t = 0usize;
    for z in &zn_t {
        let dl = z.chars().count();
        let p0 = poz_t as f64 * skala;
        let p1 = (poz_t + dl) as f64 * skala;
        let mid = (p0 + p1) / 2.0;
        let k = granice
            .iter()
            .position(|(a, b)| *a as f64 <= mid && mid < *b as f64)
            .unwrap_or(slowa.len() - 1);
        let (a, b) = granice[k];
        let w = &slowa[k];
        let czas = |p: f64| -> f64 {
            let a = a as f64;
            let b = b as f64;
            let dl_g = (b - a).max(1.0);
            w.start + (w.end - w.start) * (p.clamp(a, b) - a) / dl_g
        };
        out.push((czas(p0), czas(p1), k as i64));
        poz_t += dl;
    }
    out
}

fn cisza_z_logu(log_ffmpeg: &str, dlugosc: f64) -> (f64, f64) {
    let starty: Vec<f64> = RE_SILENCE_START
        .captures_iter(log_ffmpeg)
        .filter_map(|m| m.get(1).and_then(|x| x.as_str().parse::<f64>().ok()))
        .collect();
    let konce: Vec<f64> = RE_SILENCE_END
        .captures_iter(log_ffmpeg)
        .filter_map(|m| m.get(1).and_then(|x| x.as_str().parse::<f64>().ok()))
        .collect();
    let mut od = 0.0f64;
    let mut do_ = dlugosc;
    if !starty.is_empty() && starty[0] <= 0.01 && !konce.is_empty() {
        od = konce[0];
    }
    if !starty.is_empty()
        && (konce.len() < starty.len()
            || konce.last().copied().unwrap_or(0.0) >= dlugosc - 0.03)
    {
        if !(starty.len() == 1 && starty[0] <= 0.01) {
            do_ = starty.last().copied().unwrap_or(do_);
        }
    }
    (od, od.max(do_))
}

fn granice_mowy(sp: &wideo_lib::Speech) -> Result<(f64, f64), BladSkryptu> {
    let args: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(&sp.audio),
        "-af".to_owned(),
        "silencedetect=n=-50dB:d=0.02".to_owned(),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ];
    let r = wideo_lib::run(&args, None, false).map_err(blad_ff)?;
    let (mut od, mut do_) = cisza_z_logu(&r.stderr, sp.duration);
    if let Some(pierwsze) = sp.words.first() {
        od = od.min(pierwsze.end);
    }
    if let Some(ostatnie) = sp.words.last() {
        do_ = sp.duration.min(do_.max(ostatnie.end));
    }
    Ok((od, do_))
}

#[derive(Clone, Debug)]
struct Mowa {
    od: f64,
    do_: f64,
    slowa: Vec<Word>,
}

#[derive(Clone, Debug)]
struct Kawalek {
    od: f64,
    do_: f64,
    na: f64,
}

struct Os {
    dlugosc: f64,
    mowa_s: f64,
    pauzy: Map<String, Value>,
    rozdzialy: Vec<Value>,
    ujecia: Vec<Value>,
    zdania: Vec<Value>,
    chwile: Map<String, Value>,
    napisy: Vec<Value>,
    kawalki: Vec<Kawalek>,
    slowa: Vec<Word>,
}

fn pauza_val(pauzy: &[(String, f64)], klucz: &str) -> f64 {
    pauzy
        .iter()
        .find(|(k, _)| k.as_str() == klucz)
        .map(|(_, v)| *v)
        .unwrap_or(0.0)
}

fn dane_f64(v: Option<&Dane>) -> f64 {
    match v {
        Some(Dane::Float(f)) => *f,
        Some(Dane::Int(i)) => *i as f64,
        Some(Dane::Bool(b)) if *b => 1.0,
        _ => 0.0,
    }
}

fn uloz_os(
    linie: &[LiniaNarracji],
    mowy: &[Mowa],
    pauzy: &[(String, f64)],
    rozdzialy: &[Rozdzial],
) -> Result<Os, BladSkryptu> {
    let mut t = 0.0f64;
    let mut kawalki: Vec<Kawalek> = Vec::new();
    let mut zdania: Vec<Value> = Vec::new();
    let mut slowa_osi: Vec<Word> = Vec::new();
    let mut chwile: Map<String, Value> = Map::new();
    chwile.insert("start".to_owned(), num_f64(0.0));
    for (ln, m) in linie.iter().zip(mowy.iter()) {
        t += pauza_val(pauzy, &ln.pauza);
        let przes = t - m.od;
        let start = edytor::zaokraglij(t, 3);
        let koniec = edytor::zaokraglij(t + (m.do_ - m.od), 3);
        kawalki.push(Kawalek {
            od: 0.0f64.max(m.od - ZAPAS_PRZED),
            do_: m.do_ + ZAPAS_PO,
            na: 0.0f64.max(t - ZAPAS_PRZED.min(m.od)),
        });
        let tokeny = if !ln.tts_slowa.is_empty() {
            &ln.tts_slowa
        } else {
            &ln.slowa
        };
        let tts_czasy = czasy_tokenow(tokeny, &m.slowa);
        let mapa_default: Vec<(usize, usize, usize, usize)> = if ln.mapa.is_empty() {
            (0..ln.slowa.len()).map(|i| (i, i + 1, 0, 1)).collect()
        } else {
            Vec::new()
        };
        let mapa: &[(usize, usize, usize, usize)] = if ln.mapa.is_empty() {
            &mapa_default
        } else {
            &ln.mapa
        };
        let mut tok: Vec<(f64, f64)> = Vec::with_capacity(mapa.len());
        for (a, b, czesc, ile) in mapa.iter() {
            let ta = tts_czasy
                .get(*a)
                .map(|x| x.0)
                .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
            if *b == 0 {
                return Err(traceback("IndexError", "list index out of range"));
            }
            let tb = tts_czasy
                .get(*b - 1)
                .map(|x| x.1)
                .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
            if *ile == 0 {
                return Err(traceback("ZeroDivisionError", "float division by zero"));
            }
            let d = (tb - ta) / (*ile as f64);
            let c = *czesc as f64;
            tok.push((ta + c * d, ta + (c + 1.0) * d));
        }
        let przytnij = |x: f64| edytor::zaokraglij((x + przes).max(start).min(koniec), 3);
        for (nazwa, i) in &ln.chwile {
            let val = if *i < tok.len() {
                przytnij(tok[*i].0)
            } else {
                koniec
            };
            chwile.insert(nazwa.clone(), num_f64(val));
        }
        let mut slowa_zd: Vec<Word> = Vec::new();
        for (i, (slowo, (t0, t1))) in ln.slowa.iter().zip(tok.iter()).enumerate() {
            let podzial = ln.podzialy.contains(&i) || i + 1 == tok.len();
            if _znaki(slowo).is_empty() {
                if podzial {
                    if let Some(last) = slowa_zd.last_mut() {
                        last.podzial = true;
                    }
                }
                continue;
            }
            let a = slowo.trim_matches(|c| ZNAKI_BRZEGU.contains(c));
            let b = a.trim_end_matches(|c| ",.;:…".contains(c));
            let c = b.trim_matches(|c| ZNAKI_BRZEGU.contains(c));
            let tekst = if c.is_empty() {
                slowo.clone()
            } else {
                c.to_owned()
            };
            slowa_zd.push(Word {
                start: przytnij(*t0),
                end: przytnij(*t1),
                text: tekst,
                podzial,
            });
        }
        slowa_osi.extend(slowa_zd.iter().cloned());
        let slowa_val: Vec<Value> = slowa_zd
            .iter()
            .map(|w| {
                let mut m = Map::new();
                m.insert("tekst".to_owned(), Value::String(w.text.clone()));
                m.insert("start".to_owned(), num_f64(w.start));
                m.insert("koniec".to_owned(), num_f64(w.end));
                Value::Object(m)
            })
            .collect();
        let mut z = Map::new();
        z.insert("id".to_owned(), Value::String(ln.id.clone()));
        z.insert(
            "ujecie".to_owned(),
            Value::String(format!("u{}", ln.ujecie)),
        );
        z.insert(
            "rozdzial".to_owned(),
            Value::String(format!("r{}", ln.rozdzial)),
        );
        z.insert("wiersz".to_owned(), num_i(ln.wiersz));
        z.insert("tekst".to_owned(), Value::String(ln.tekst.clone()));
        z.insert("start".to_owned(), num_f64(start));
        z.insert("koniec".to_owned(), num_f64(koniec));
        z.insert("slowa".to_owned(), Value::Array(slowa_val));
        zdania.push(Value::Object(z));
        chwile.insert(ln.id.clone(), num_f64(start));
        chwile.insert(format!("{}.koniec", ln.id), num_f64(koniec));
        t = koniec;
    }
    let dlugosc = edytor::zaokraglij(t + pauza_val(pauzy, "koniec"), 3);
    let mut ujecia: Vec<Map<String, Value>> = Vec::new();
    for z in &zdania {
        let zo = jako_obiekt(z)?;
        let u_id = zo
            .get("ujecie")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let nowe = match ujecia.last() {
            Some(last) => last.get("id").and_then(Value::as_str) != Some(u_id.as_str()),
            None => true,
        };
        if nowe {
            let mut u = Map::new();
            u.insert("id".to_owned(), Value::String(u_id));
            u.insert("nr".to_owned(), num_i((ujecia.len() + 1) as i64));
            u.insert(
                "rozdzial".to_owned(),
                zo.get("rozdzial").cloned().unwrap_or(Value::Null),
            );
            u.insert(
                "mowa_start".to_owned(),
                zo.get("start").cloned().unwrap_or(Value::Null),
            );
            u.insert("zdania".to_owned(), Value::Array(Vec::new()));
            ujecia.push(u);
        }
        if let Some(last) = ujecia.last_mut() {
            if let Some(Value::Array(arr)) = last.get_mut("zdania") {
                arr.push(zo.get("id").cloned().unwrap_or(Value::Null));
            }
            last.insert(
                "mowa_koniec".to_owned(),
                zo.get("koniec").cloned().unwrap_or(Value::Null),
            );
        }
    }
    for i in 0..ujecia.len() {
        let start = if i > 0 {
            ujecia[i - 1]
                .get("koniec")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let nast = if i + 1 < ujecia.len() {
            ujecia[i + 1].get("mowa_start").and_then(Value::as_f64)
        } else {
            None
        };
        let mowa_koniec = ujecia[i]
            .get("mowa_koniec")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let koniec = match nast {
            Some(n) => edytor::zaokraglij(
                n - CIECIE_PRZED.min((n - mowa_koniec) / 3.0),
                3,
            ),
            None => dlugosc,
        };
        let sek = edytor::zaokraglij(koniec - start, 3);
        let id = ujecia[i]
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let mowa_start = ujecia[i]
            .get("mowa_start")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let u = &mut ujecia[i];
        u.insert("start".to_owned(), num_f64(start));
        u.insert("koniec".to_owned(), num_f64(koniec));
        u.insert("sek".to_owned(), num_f64(sek));
        chwile.insert(id.clone(), num_f64(start));
        chwile.insert(format!("{id}.mowa"), num_f64(mowa_start));
        chwile.insert(format!("{id}.mowa_koniec"), num_f64(mowa_koniec));
        chwile.insert(format!("{id}.koniec"), num_f64(koniec));
    }
    let mut rozdz_out: Vec<Value> = Vec::new();
    for (ri, r) in rozdzialy.iter().enumerate() {
        let ri = ri + 1;
        let rid = format!("r{ri}");
        let pasujace: Vec<&Map<String, Value>> = ujecia
            .iter()
            .filter(|u| {
                u.get("rozdzial").and_then(Value::as_str) == Some(rid.as_str())
            })
            .collect();
        if let (Some(first), Some(last)) = (pasujace.first(), pasujace.last()) {
            let start = first.get("start").and_then(Value::as_f64).unwrap_or(0.0);
            let koniec = last.get("koniec").and_then(Value::as_f64).unwrap_or(0.0);
            let ids: Vec<Value> = pasujace
                .iter()
                .filter_map(|u| u.get("id").cloned())
                .collect();
            let mut o = Map::new();
            o.insert("id".to_owned(), Value::String(rid.clone()));
            o.insert("nr".to_owned(), num_i(ri as i64));
            o.insert("tytul".to_owned(), Value::String(r.tytul.clone()));
            o.insert("start".to_owned(), num_f64(start));
            o.insert("koniec".to_owned(), num_f64(koniec));
            o.insert(
                "sek".to_owned(),
                num_f64(edytor::zaokraglij(koniec - start, 3)),
            );
            o.insert("ujecia".to_owned(), Value::Array(ids));
            rozdz_out.push(Value::Object(o));
            chwile.insert(rid.clone(), num_f64(start));
            chwile.insert(format!("{rid}.koniec"), num_f64(koniec));
        }
    }
    chwile.insert("koniec".to_owned(), num_f64(dlugosc));
    let slowa_dane: Vec<Dane> = slowa_osi
        .iter()
        .map(|w| {
            Dane::List(vec![
                Dane::Float(w.start),
                Dane::Float(w.end),
                Dane::Str(w.text.clone()),
                Dane::Bool(w.podzial),
            ])
        })
        .collect();
    let ciecia: Vec<f64> = ujecia
        .iter()
        .skip(1)
        .filter_map(|u| u.get("start").and_then(Value::as_f64))
        .collect();
    let zasady = edytor::ZasadyNapisy {
        fps: wideo_lib::FPS as f64,
        ciecia,
        ..Default::default()
    };
    let linie_nap = edytor::lines_from_words(&slowa_dane, &zasady);
    let napisy: Vec<Value> = linie_nap
        .iter()
        .map(|ln| {
            let mut m = Map::new();
            m.insert(
                "start".to_owned(),
                num_f64(dane_f64(ln.get("start"))),
            );
            m.insert("koniec".to_owned(), num_f64(dane_f64(ln.get("end"))));
            m.insert(
                "tekst".to_owned(),
                Value::String(ln.get("text").map(Dane::tekst).unwrap_or_default()),
            );
            Value::Object(m)
        })
        .collect();
    let mut pauzy_map = Map::new();
    for (k, v) in pauzy {
        pauzy_map.insert(k.clone(), num_f64(*v));
    }
    let ujecia_val: Vec<Value> = ujecia.into_iter().map(Value::Object).collect();
    let mowa_s = edytor::zaokraglij(
        zdania
            .iter()
            .filter_map(|z| {
                let zo = z.as_object()?;
                let a = zo.get("start")?.as_f64()?;
                let b = zo.get("koniec")?.as_f64()?;
                Some(b - a)
            })
            .sum::<f64>(),
        3,
    );
    Ok(Os {
        dlugosc,
        mowa_s,
        pauzy: pauzy_map,
        rozdzialy: rozdz_out,
        ujecia: ujecia_val,
        zdania,
        chwile,
        napisy,
        kawalki,
        slowa: slowa_osi,
    })
}

fn tempo_narracji(os_: &Value) -> f64 {
    let Some(zdania) = os_.get("zdania").and_then(Value::as_array) else {
        return 0.0;
    };
    if zdania.is_empty() {
        return 0.0;
    }
    let start = zdania[0]
        .get("start")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let koniec = zdania[zdania.len() - 1]
        .get("koniec")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let czas = koniec - start;
    if !(czas > 0.0) {
        return 0.0;
    }
    let slowa: usize = zdania
        .iter()
        .map(|z| {
            z.get("tekst")
                .and_then(Value::as_str)
                .map(|s| system::py_split(s).count())
                .unwrap_or(0)
        })
        .sum();
    slowa as f64 / czas
}

fn kontrola_osi(os_: &Value, cel: Option<(f64, f64)>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let tempo = tempo_narracji(os_);
    if tempo > TEMPO_MAX {
        out.push(format!(
            "lektor mówi {tempo:.2} słowa/s razem z pauzami (> {TEMPO_MAX}): --tempo -5% albo krótszy tekst"
        ));
    }
    let ujecia = os_.get("ujecia").and_then(Value::as_array);
    if let Some(lista) = ujecia {
        if lista.len() > 1 {
            for u in lista {
                let sek = u.get("sek").and_then(Value::as_f64).unwrap_or(0.0);
                if sek < UJECIE_MIN {
                    let id = u.get("id").and_then(Value::as_str).unwrap_or("");
                    out.push(format!(
                        "{id} trwa {sek:.1} s (< {} s): połącz akapit z sąsiednim",
                        edytor::py_g(UJECIE_MIN)
                    ));
                }
            }
        }
    }
    let rozdz = os_
        .get("rozdzialy")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let dlugosc = os_.get("dlugosc").and_then(Value::as_f64).unwrap_or(0.0);
    if rozdz.len() > 1 && dlugosc < ROZDZIALY_OD {
        out.push(format!(
            "{} rozdziały w filmie {dlugosc:.0} s: rozdziały i ich plansze dopiero od {:.0} min (krótszy film = jedna opowieść bez podziału)",
            rozdz.len(),
            ROZDZIALY_OD / 60.0
        ));
    } else if rozdz.len() > 1 {
        for r in rozdz {
            let sek = r.get("sek").and_then(Value::as_f64).unwrap_or(0.0);
            if sek < ROZDZIAL_MIN {
                let id = r.get("id").and_then(Value::as_str).unwrap_or("");
                let tytul = r.get("tytul").and_then(Value::as_str).unwrap_or("");
                out.push(format!(
                    "rozdział {id} „{tytul}” trwa {sek:.0} s (< {} s): połącz z sąsiednim",
                    edytor::py_g(ROZDZIAL_MIN)
                ));
            }
        }
    }
    if let Some((lo, hi)) = cel {
        if !(lo <= dlugosc && dlugosc <= hi) {
            out.push(format!(
                "film ma {dlugosc:.1} s, a cel to {}–{} s: {} tekst (≈ {WORDS_PER_SEC} słowa/s)",
                edytor::py_g(lo),
                edytor::py_g(hi),
                if dlugosc > hi { "skróć" } else { "rozwiń" }
            ));
        }
    }
    out
}

fn zloz_lektor(
    mowy_pliki: &[PathBuf],
    kawalki: &[Kawalek],
    dlugosc: f64,
    out: &Path,
) -> Result<(), BladSkryptu> {
    let dl = edytor::zaokraglij_do_int(dlugosc * SR_LEKTORA).max(0) as usize;
    let mut bufor: Vec<i16> = vec![0i16; dl];
    for (plik, k) in mowy_pliki.iter().zip(kawalki.iter()) {
        let args: Vec<String> = vec![
            "-nostdin".to_owned(),
            "-v".to_owned(),
            "error".to_owned(),
            "-i".to_owned(),
            edytor::tekst_sciezki(plik),
            "-f".to_owned(),
            "s16le".to_owned(),
            "-ac".to_owned(),
            "1".to_owned(),
            "-ar".to_owned(),
            "48000".to_owned(),
            "-".to_owned(),
        ];
        let wynik = Command::new("ffmpeg")
            .args(&args)
            .output()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("ffmpeg"))))?;
        if !wynik.status.success() {
            let err = String::from_utf8_lossy(&wynik.stderr);
            return Err(BladSkryptu::Traceback {
                typ: "FFError".to_owned(),
                tekst: format!(
                    "ffmpeg nie odczytał {}: {}",
                    edytor::tekst_sciezki(plik),
                    ostatnie_znaki(&err, 300)
                ),
            });
        }
        let bajty = &wynik.stdout[..wynik.stdout.len() / 2 * 2];
        let pcm: Vec<i16> = bajty
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        let a = edytor::zaokraglij_do_int(k.od * SR_LEKTORA).max(0) as usize;
        let b = (edytor::zaokraglij_do_int(k.do_ * SR_LEKTORA).max(0) as usize).min(pcm.len());
        let na = edytor::zaokraglij_do_int(k.na * SR_LEKTORA).max(0) as usize;
        if a >= b || a >= pcm.len() {
            continue;
        }
        for (i, v) in pcm[a..b].iter().enumerate() {
            let idx = na + i;
            if idx >= bufor.len() {
                break;
            }
            let suma = bufor[idx] as i32 + *v as i32;
            bufor[idx] = suma.clamp(-32768, 32767) as i16;
        }
    }
    let wav = if out
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase() == "wav")
        .unwrap_or(false)
    {
        out.to_path_buf()
    } else {
        out.with_extension("tmp.wav")
    };
    zapisz_wav_mono_s16(&wav, &bufor)?;
    if wav.as_path() != out {
        let args: Vec<String> = vec![
            "ffmpeg".to_owned(),
            "-y".to_owned(),
            "-i".to_owned(),
            edytor::tekst_sciezki(&wav),
            edytor::tekst_sciezki(out),
        ];
        wideo_lib::run(&args, None, true).map_err(blad_ff)?;
        fs::remove_file(&wav).map_err(|e| BladSkryptu::from(Blad::systemu(e, &wav)))?;
    }
    Ok(())
}

fn zapisz_wav_mono_s16(p: &Path, probki: &[i16]) -> Result<(), BladSkryptu> {
    let data_len = (probki.len() * 2) as u32;
    let mut out: Vec<u8> = Vec::with_capacity(44 + probki.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&48000u32.to_le_bytes());
    out.extend_from_slice(&96000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for v in probki {
        out.extend_from_slice(&(*v).to_le_bytes());
    }
    fs::write(p, out).map_err(|e| BladSkryptu::from(Blad::systemu(e, p)))
}

fn ostatnie_znaki(tekst: &str, ile: usize) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let start = znaki.len().saturating_sub(ile);
    znaki[start..].iter().collect()
}

fn _pauzy(spec: Option<&str>) -> Result<Vec<(String, f64)>, BladSkryptu> {
    let mut p: Vec<(String, f64)> = PAUZY_DOMYSLNE
        .iter()
        .map(|(k, v)| ((*k).to_owned(), *v))
        .collect();
    for part in spec.unwrap_or("").split(',').filter(|s| !s.is_empty()) {
        let (k, v) = match part.split_once('=') {
            Some((a, b)) => (a, b),
            None => (part, ""),
        };
        let k_s = system::py_strip(k);
        if !p.iter().any(|(pk, _)| pk.as_str() == k_s) {
            let nazwy = PAUZY_DOMYSLNE
                .iter()
                .map(|(k, _)| *k)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(BladSkryptu::SystemExit(format!(
                "--pauzy: nieznany rodzaj {} ({nazwy})",
                system::repr_napisu(k_s)
            )));
        }
        let val = float_arg(v)?;
        if let Some(slot) = p.iter_mut().find(|(pk, _)| pk.as_str() == k_s) {
            slot.1 = val;
        }
    }
    Ok(p)
}

fn _cel(spec: Option<&str>) -> Result<Option<(f64, f64)>, BladSkryptu> {
    let Some(s) = spec.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let s2 = s.replace('–', "-");
    let (a_s, b_s) = match s2.split_once('-') {
        Some((a, b)) => (a, b),
        None => (s2.as_str(), ""),
    };
    let a = float_arg(a_s)?;
    let b = if b_s.is_empty() { a } else { float_arg(b_s)? };
    Ok(Some((a, b)))
}

fn fakty_i_wymowa(
    sciezka_fakty: Option<&Path>,
    sciezka_wymowa: Option<&str>,
) -> Result<(Option<Value>, IndexMap<String, String>), BladSkryptu> {
    let fakty: Option<Value> = match sciezka_fakty {
        Some(p) => {
            let v = czytaj_json(p)?;
            if matches!(v, Value::Null) {
                None
            } else {
                Some(v)
            }
        }
        None => None,
    };
    let mut wymowa: IndexMap<String, String> = IndexMap::new();
    if let Some(f) = &fakty {
        let mapa = match f {
            Value::Object(m) => Some(m),
            inne if !fjson::prawdziwa(inne) => None,
            inne => {
                return Err(traceback(
                    "AttributeError",
                    format!(
                        "'{}' object has no attribute 'get'",
                        fjson::typ_pythona(inne)
                    ),
                ));
            }
        };
        if let Some(m) = mapa {
            if let Some(sl) = m.get("slowniczek").filter(|v| fjson::prawdziwa(v)) {
                if let Some(arr) = sl.as_array() {
                    for t in arr {
                        if let Value::Object(tm) = t {
                            if let (Some(tv), Some(wv)) =
                                (tm.get("termin"), tm.get("wymowa"))
                            {
                                if fjson::prawdziwa(tv) && fjson::prawdziwa(wv) {
                                    let k = fjson::tekst_pythona(tv);
                                    let v = fjson::tekst_pythona(wv);
                                    wymowa.insert(k, v);
                                }
                            }
                        }
                    }
                } else if !matches!(sl, Value::String(_) | Value::Object(_)) {
                    return Err(traceback(
                        "TypeError",
                        format!(
                            "'{}' object is not iterable",
                            fjson::typ_pythona(sl)
                        ),
                    ));
                }
            }
        }
    }
    if let Some(w) = sciezka_wymowa.filter(|s| !s.is_empty()) {
        let val = czytaj_json(&sciezka(w))?;
        let obj = val.as_object().ok_or_else(|| {
            traceback(
                "AttributeError",
                format!(
                    "'{}' object has no attribute 'items'",
                    fjson::typ_pythona(&val)
                ),
            )
        })?;
        for (k, v) in obj {
            wymowa.insert(k.clone(), fjson::tekst_pythona(v));
        }
    }
    Ok((fakty, wymowa))
}

fn kontrola_liczb(
    linie: &[LiniaNarracji],
    fakty: &Value,
) -> Result<(Vec<String>, Vec<String>), BladSkryptu> {
    if !matches!(fakty, Value::Object(_)) {
        return Err(traceback(
            "AttributeError",
            format!(
                "'{}' object has no attribute 'items'",
                fjson::typ_pythona(fakty)
            ),
        ));
    }
    let (pewne, niepewne) = wideo_lib::liczby_faktow(fakty);
    let mut bledy: Vec<String> = Vec::new();
    let mut ostrz: Vec<String> = Vec::new();
    for ln in linie {
        for (zapis, rodzaj) in wideo_lib::sprawdz_liczby(&ln.tekst, &pewne, &niepewne) {
            if rodzaj == "niepewna" {
                bledy.push(format!(
                    "wiersz {}: liczba „{zapis}” jest na liście niepewnych w fakty.json: nie trafia do lektora",
                    ln.wiersz
                ));
            } else {
                ostrz.push(format!(
                    "wiersz {}: liczba „{zapis}” bez źródła w fakty.json: dopisz ją do briefu Sherlocka albo usuń (scenariusz/references/narracja.md, zasada 4)",
                    ln.wiersz
                ));
            }
        }
    }
    Ok((bledy, ostrz))
}

fn cmd_narration(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let plik_s = pole_tekst(pola, "plik")?;
    let zrodlo = sciezka(&plik_s);
    let tekst = czytaj_tekst(&zrodlo)?;
    let mut narr = parse_narracja(&tekst);
    let zrodlo_abs = edytor::resolve_sciezki(&zrodlo);
    let zrodlo_rodzic = rodzic_zwykly(&zrodlo_abs);
    let sciezka_fakty: Option<PathBuf> = match pole_tekst_opt(pola, "fakty")
        .filter(|s| !s.is_empty())
    {
        Some(f) => Some(sciezka(&f)),
        None => wideo_lib::znajdz_fakty(std::iter::once(zrodlo_rodzic)),
    };
    let (fakty, wymowa) = fakty_i_wymowa(
        sciezka_fakty.as_deref(),
        pole_tekst_opt(pola, "wymowa").as_deref(),
    )?;
    let linie = if narr.bledy.is_empty() {
        linie_narracji(&narr, &wymowa)
    } else {
        Vec::new()
    };
    if let Some(f) = &fakty {
        let (b, o) = kontrola_liczb(&linie, f)?;
        narr.bledy.extend(b);
        narr.ostrzezenia.extend(o);
    }
    let pauzy = _pauzy(pole_tekst_opt(pola, "pauzy").as_deref())?;
    let cel = _cel(pole_tekst_opt(pola, "cel").as_deref())?;
    let slow: usize = linie.iter().map(|ln| ln.tts_slowa.len()).sum();
    let suma_pauz: f64 = linie
        .iter()
        .map(|ln| pauza_val(&pauzy, &ln.pauza))
        .sum();
    let szac = slow as f64 / WORDS_PER_SEC + suma_pauz + pauza_val(&pauzy, "koniec");
    let glos = pole_tekst_opt(pola, "glos")
        .unwrap_or_else(|| wideo_lib::DEFAULT_VOICE.to_owned());
    let tempo = pole_tekst_opt(pola, "tempo").unwrap_or_else(|| "+0%".to_owned());
    let mut wymowa_uzyta: Vec<String> = linie
        .iter()
        .flat_map(|ln| ln.wymowa.iter().cloned())
        .collect();
    wymowa_uzyta.sort();
    wymowa_uzyta.dedup();
    let mut raport = Map::new();
    raport.insert("ok".to_owned(), Value::Bool(narr.bledy.is_empty()));
    raport.insert("bledy".to_owned(), array_str(&narr.bledy));
    raport.insert("ostrzezenia".to_owned(), array_str(&narr.ostrzezenia));
    raport.insert("zdania".to_owned(), num_i(linie.len() as i64));
    raport.insert(
        "slowa".to_owned(),
        num_i(linie.iter().map(|ln| ln.slowa.len()).sum::<usize>() as i64),
    );
    let ujecia_unik: HashSet<usize> = linie.iter().map(|ln| ln.ujecie).collect();
    raport.insert("ujecia".to_owned(), num_i(ujecia_unik.len() as i64));
    raport.insert(
        "rozdzialy".to_owned(),
        num_i(narr.rozdzialy.len() as i64),
    );
    raport.insert(
        "fakty".to_owned(),
        sciezka_fakty
            .as_ref()
            .map(|p| Value::String(edytor::as_posix(p)))
            .unwrap_or(Value::Null),
    );
    raport.insert("wymowa".to_owned(), array_str(&wymowa_uzyta));
    raport.insert("szacunek_s".to_owned(), round_f64(szac, 1));
    let sprawdz = pole_flag(pola, "sprawdz");
    if !narr.bledy.is_empty() || sprawdz {
        if let Some((lo, hi)) = cel {
            if !linie.is_empty() && !(lo <= szac && szac <= hi) {
                let msg = format!(
                    "szacunek {szac:.0} s poza celem {}–{} s",
                    edytor::py_g(lo),
                    edytor::py_g(hi)
                );
                if let Some(Value::Array(arr)) = raport.get_mut("ostrzezenia") {
                    arr.push(Value::String(msg));
                }
            }
        }
        println!("{}", fjson::dumps(&Value::Object(raport), false, false, Some(1)));
        return Ok(if narr.bledy.is_empty() { 0 } else { 1 });
    }
    wideo_lib::need("ffmpeg").map_err(BladSkryptu::from)?;
    log(&format!(
        "▶ lektor: {} zdań, głos {}, tempo {}",
        linie.len(),
        glos,
        tempo
    ));
    let mut items: Vec<Value> = Vec::with_capacity(linie.len());
    for ln in &linie {
        let mut m = Map::new();
        m.insert("text".to_owned(), Value::String(ln.tts.clone()));
        m.insert("voice".to_owned(), Value::String(glos.clone()));
        m.insert("rate".to_owned(), Value::String(tempo.clone()));
        items.push(Value::Object(m));
    }
    let mowy_tts = wideo_lib::speak_many(&items, 4).map_err(blad_ff)?;
    let mut mowy: Vec<Mowa> = Vec::with_capacity(mowy_tts.len());
    for sp in &mowy_tts {
        let (od, do_) = granice_mowy(sp)?;
        mowy.push(Mowa {
            od,
            do_,
            slowa: sp.words.clone(),
        });
    }
    let mut os = uloz_os(&linie, &mowy, &pauzy, &narr.rozdzialy)?;
    let out_s = pole_tekst_opt(pola, "o")
        .unwrap_or_else(|| "out/wideo/src/lektor.wav".to_owned());
    let out = sciezka(&out_s);
    utworz_rodzica(&out)?;
    let pliki_mowy: Vec<PathBuf> = mowy_tts.iter().map(|sp| sp.audio.clone()).collect();
    zloz_lektor(&pliki_mowy, &os.kawalki, os.dlugosc, &out)?;
    let slowa = std::mem::take(&mut os.slowa);
    let sciezka_os = match pole_tekst_opt(pola, "os").filter(|s| !s.is_empty()) {
        Some(s) => sciezka(&s),
        None => dolacz(&rodzic_zwykly(&out), "os_czasu.json"),
    };
    utworz_rodzica(&sciezka_os)?;
    let slowa_json = ze_sufiksem(&out, ".slowa.json");
    let srt = ze_sufiksem(&out, ".srt");
    let slowa_val: Vec<Value> = slowa
        .iter()
        .map(|w| {
            let mut m = Map::new();
            m.insert("start".to_owned(), num_f64(w.start));
            m.insert("end".to_owned(), num_f64(w.end));
            m.insert("text".to_owned(), Value::String(w.text.clone()));
            if w.podzial {
                m.insert("podzial".to_owned(), Value::Bool(true));
            }
            Value::Object(m)
        })
        .collect();
    zapisz_json(&slowa_json, &Value::Array(slowa_val))?;
    let ciecia_os: Vec<f64> = os
        .ujecia
        .iter()
        .skip(1)
        .filter_map(|u| u.get("start").and_then(Value::as_f64))
        .collect();
    let srt_txt = wideo_lib::build_srt(&slowa, wideo_lib::FPS as f64, &ciecia_os);
    zapisz_tekst(&srt, &srt_txt)?;
    let mut os_json = Map::new();
    os_json.insert("wersja".to_owned(), num_i(1));
    os_json.insert(
        "zrodlo".to_owned(),
        Value::String(edytor::as_posix(&zrodlo)),
    );
    os_json.insert(
        "lektor".to_owned(),
        Value::String(edytor::as_posix(&out)),
    );
    os_json.insert("glos".to_owned(), Value::String(glos.clone()));
    os_json.insert("tempo".to_owned(), Value::String(tempo.clone()));
    os_json.insert("dlugosc".to_owned(), num_f64(os.dlugosc));
    os_json.insert("mowa_s".to_owned(), num_f64(os.mowa_s));
    os_json.insert("pauzy".to_owned(), Value::Object(os.pauzy.clone()));
    os_json.insert("rozdzialy".to_owned(), Value::Array(os.rozdzialy.clone()));
    os_json.insert("ujecia".to_owned(), Value::Array(os.ujecia.clone()));
    os_json.insert("zdania".to_owned(), Value::Array(os.zdania.clone()));
    os_json.insert("chwile".to_owned(), Value::Object(os.chwile.clone()));
    os_json.insert("napisy".to_owned(), Value::Array(os.napisy.clone()));
    let os_val = Value::Object(os_json);
    zapisz_json(&sciezka_os, &os_val)?;
    let dodatkowe = kontrola_osi(&os_val, cel);
    if let Some(Value::Array(arr)) = raport.get_mut("ostrzezenia") {
        for w in dodatkowe {
            arr.push(Value::String(w));
        }
    }
    let tempo_n = tempo_narracji(&os_val);
    raport.insert("dlugosc_s".to_owned(), num_f64(os.dlugosc));
    raport.insert("mowa_s".to_owned(), num_f64(os.mowa_s));
    raport.insert("tempo_slow_s".to_owned(), round_f64(tempo_n, 2));
    let mut pliki = Map::new();
    pliki.insert(
        "lektor".to_owned(),
        Value::String(edytor::as_posix(&out)),
    );
    pliki.insert(
        "os_czasu".to_owned(),
        Value::String(edytor::as_posix(&sciezka_os)),
    );
    pliki.insert(
        "slowa".to_owned(),
        Value::String(edytor::as_posix(&slowa_json)),
    );
    pliki.insert("srt".to_owned(), Value::String(edytor::as_posix(&srt)));
    raport.insert("pliki".to_owned(), Value::Object(pliki));
    raport.insert(
        "render".to_owned(),
        Value::String(format!(
            "html_wideo.py wideo <strona> --preset jarvo --dlugosc {}",
            edytor::py_g(os.dlugosc)
        )),
    );
    raport.shift_remove("szacunek_s");
    println!("{}", fjson::dumps(&Value::Object(raport), false, false, Some(1)));
    Ok(0)
}

// ------------------------------------------------------------------ lektor, głosy, cache

fn cmd_voice(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let text: Option<String> = if let Some(plik_s) =
        pole_tekst_opt(pola, "plik").filter(|s| !s.is_empty())
    {
        Some(czytaj_tekst(&sciezka(&plik_s))?)
    } else {
        pola.get("tekst").and_then(Value::as_str).map(str::to_owned)
    };
    let Some(text) = text.filter(|s| !s.is_empty()) else {
        return Err(BladSkryptu::SystemExit(
            "Podaj tekst albo --plik".to_owned(),
        ));
    };
    let glos = pole_tekst_opt(pola, "glos")
        .unwrap_or_else(|| wideo_lib::DEFAULT_VOICE.to_owned());
    let tempo = pole_tekst_opt(pola, "tempo").unwrap_or_else(|| "+0%".to_owned());
    let mut item = Map::new();
    item.insert(
        "text".to_owned(),
        Value::String(system::py_strip(&text).to_owned()),
    );
    item.insert("voice".to_owned(), Value::String(glos));
    item.insert("rate".to_owned(), Value::String(tempo));
    let sp_list = wideo_lib::speak_many(&[Value::Object(item)], 4).map_err(blad_ff)?;
    let sp = sp_list
        .first()
        .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
    let o_s = pole_tekst(pola, "o")?;
    let out = sciezka(&o_s);
    utworz_rodzica(&out)?;
    let _ = skopiuj2(&sp.audio, &out)?;
    let slowa_json = ze_sufiksem(&out, ".slowa.json");
    let words: Vec<Value> = sp
        .words
        .iter()
        .map(|w| {
            let mut m = Map::new();
            m.insert("start".to_owned(), num_f64(w.start));
            m.insert("end".to_owned(), num_f64(w.end));
            m.insert("text".to_owned(), Value::String(w.text.clone()));
            m.insert("podzial".to_owned(), Value::Bool(w.podzial));
            Value::Object(m)
        })
        .collect();
    zapisz_json(&slowa_json, &Value::Array(words))?;
    let mut wynik = Map::new();
    wynik.insert(
        "plik".to_owned(),
        Value::String(edytor::as_posix(&out)),
    );
    wynik.insert("sek".to_owned(), round_f64(sp.duration, 2));
    wynik.insert("slowa".to_owned(), num_i(sp.words.len() as i64));
    wynik.insert(
        "slowa_json".to_owned(),
        Value::String(edytor::as_posix(&slowa_json)),
    );
    println!(
        "{}",
        fjson::dumps(&Value::Object(wynik), false, false, None)
    );
    Ok(0)
}

fn cmd_voices(_pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    for (name, note) in wideo_lib::LOCAL_VOICES {
        let dom = if name == wideo_lib::DEFAULT_VOICE {
            " (domyślny)"
        } else {
            ""
        };
        println!("{name:<28} {:<7} {note}{dom}", "");
    }
    let glosy = wideo_lib::list_voices("pl-PL").map_err(BladSkryptu::from)?;
    for v in glosy {
        let o = match v.as_object() {
            Some(m) => m,
            None => continue,
        };
        let short = o
            .get("ShortName")
            .map(fjson::tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        let gender = match o.get("Gender") {
            Some(g) => fjson::tekst_pythona(g),
            None => String::new(),
        };
        let note = wideo_lib::PL_VOICES
            .iter()
            .find(|(k, _)| *k == short.as_str())
            .map(|(_, v)| *v)
            .unwrap_or("");
        println!("{short:<28} {gender:<7} {note}");
    }
    println!(
        "Wielojęzyczne (też czytają po polsku, inna barwa): en-US-AndrewMultilingualNeural, en-US-AvaMultilingualNeural, de-DE-SeraphinaMultilingualNeural"
    );
    Ok(0)
}

fn zbierz_wszystkie(kat: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(kat) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(ft) = e.file_type() else {
            continue;
        };
        if ft.is_dir() {
            out.push(p.clone());
            zbierz_wszystkie(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn cmd_cache(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let root = wideo_lib::cache_dir(&[]).map_err(BladSkryptu::from)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let starsze_niz = pole_f64_opt(pola, "starsze_niz");
    let mut wszystkie: Vec<PathBuf> = Vec::new();
    zbierz_wszystkie(&root, &mut wszystkie);
    let mut pliki: Vec<PathBuf> = wszystkie
        .iter()
        .filter(|p| p.is_file())
        .cloned()
        .collect();
    pliki.sort_by(|a, b| edytor::tekst_sciezki(a).cmp(&edytor::tekst_sciezki(b)));
    let mut total: u64 = 0;
    let mut removed: u64 = 0;
    for p in &pliki {
        let meta = fs::metadata(p).map_err(|e| BladSkryptu::from(Blad::systemu(e, p)))?;
        let size = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        if let Some(dni) = starsze_niz {
            if now - mtime > dni * 86400.0 {
                fs::remove_file(p).map_err(|e| BladSkryptu::from(Blad::systemu(e, p)))?;
                removed += size;
                continue;
            }
        }
        total += size;
    }
    let mut katalogi: Vec<PathBuf> = wszystkie
        .iter()
        .filter(|p| p.is_dir())
        .cloned()
        .collect();
    katalogi.sort_by(|a, b| b.components().count().cmp(&a.components().count()));
    for d in katalogi {
        let mut rd = fs::read_dir(&d).map_err(|e| BladSkryptu::from(Blad::systemu(e, &d)))?;
        if rd.next().is_none() {
            fs::remove_dir(&d).map_err(|e| BladSkryptu::from(Blad::systemu(e, &d)))?;
        }
    }
    let mut out = Map::new();
    out.insert(
        "cache".to_owned(),
        Value::String(edytor::as_posix(&root)),
    );
    out.insert(
        "mb".to_owned(),
        round_f64(total as f64 / 1048576.0, 1),
    );
    out.insert(
        "usuniete_mb".to_owned(),
        round_f64(removed as f64 / 1048576.0, 1),
    );
    println!("{}", fjson::dumps(&Value::Object(out), false, false, None));
    Ok(0)
}

// ------------------------------------------------------------------ główne

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola
        .get("cmd")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let wynik = match cmd.as_str() {
        "render" => cmd_render(&pola),
        "sprawdz" => cmd_check(&pola),
        "scenorys" => cmd_scenorys(&pola),
        "lektor" => cmd_voice(&pola),
        "narracja" => cmd_narration(&pola),
        "glosy" => cmd_voices(&pola),
        "cache" => cmd_cache(&pola),
        _ => Err(traceback("KeyError", format!("'{cmd}'"))),
    };
    match wynik {
        Ok(kod) => Ok(kod),
        Err(BladSkryptu::Traceback { typ, tekst }) if typ == "FFError" => {
            eprintln!("✗ {tekst}");
            Ok(1)
        }
        Err(e) => Err(e),
    }
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
