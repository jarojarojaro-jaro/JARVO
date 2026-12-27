//! Limity planów modeli (`hq/plugin/limity.py`): `GET /limity` bez prefiksu, rodzic dokłada prefiks i ochronę.
//! Konta floty (Command Code z API, inni przez pomocnika Hermesa `plan`), konta omp z `omp usage --json`,
//! opcjonalnie Grok Build (`grok models`, `grok usage --json`, ekran `/usage` w pseudoterminalu) i Gemini przez
//! `agy-konta stan`. Odczyt tylko z panelu (`crate::odmowa_odczytu`), źródła opcjonalne w tle, wynik w pamięci.

use jarvo_fundament::wspolne::str_or_empty;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use axum::Router;
use axum::extract::{Request, State};
use axum::response::Response;
use axum::routing::get;
use chrono::{DateTime, Datelike, Duration as ChronoDuration, Local, LocalResult, NaiveDate, NaiveDateTime, TimeZone};
use jarvo_fundament::json::{prawdziwa, wartosc_cyfry, zaokraglij};
use jarvo_fundament::sciezka::rodzic_pathlib;
use jarvo_fundament::system;
use jarvo_fundament::{limit_czasu, proces, tekst};
use jarvo_logika_instalacji::limity_resety;
use regex::Regex;
use serde_json::{Map, Value, json};

const CZAS_S: f64 = 45.0;
const OPCJE_S: f64 = 300.0;
const LIMIT_S: f64 = 45.0;
/// omp trzyma raport ok. 5 min; na życzenie właściciela pytamy dostawcę od razu, ale nie częściej niż co tyle.
const NA_ZYWO_S: f64 = 30.0;
/// Tyle żyje ostatni znany stan konta, którego `omp usage` chwilowo nie oddał.
const ZNANE_S: f64 = 900.0;
const PROGRAM_S: f64 = 60.0;
const OKNA: [&str; 2] = ["5h", "7d"];
const CC_API: &str = "https://api.commandcode.ai";
const CC_DOSTAWCY: [&str; 2] = ["commandcode", "commandcode-anthropic"];
const CC_OKNA: [(&str, &str); 2] = [("fiveHour", "5h"), ("weekly", "7d")];
const SIEC_S: f64 = 20.0;
#[cfg(unix)]
const EKRAN_S: f64 = 25.0;
#[cfg(unix)]
const MIESIACE: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

static GROK_ZALOGOWANY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)^\s*you are logged in\b").unwrap());
static GROK_MODEL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)^\s*default model:\s*(\S+)").unwrap());
static GROK_OKNO_7D: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"week|7\s*d|tydz").unwrap());
static GROK_OKNO_5H: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"5\s*h|five|hour|session").unwrap());
#[cfg(unix)]
static ANSI_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b\[[0-9;?<>=]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[()][0-9A-Za-z]|\x1b[=>78DEHM]")
        .unwrap()
});
#[cfg(unix)]
static GROK_OKNO_7D_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bW\w{0,2}e?\w{0,2}k\w{0,2}y\b|\bweekly\b").unwrap());
#[cfg(unix)]
static GROK_OKNO_5H_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b5\s*-?\s*h(?:our|r)?s?\b|\bDa?i?ly\b").unwrap());
#[cfg(unix)]
static GROK_RESET_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"R\w{0,3}s\w{0,3}t?s?\s*:?\s*([A-Za-z]{2,10})\.?\s+(\d{1,2}),?\s+(\d{1,2}):(\d{2})").unwrap()
});
#[cfg(unix)]
static GROK_PROCENT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{1,3}(?:[.,]\d+)?)\s*%").unwrap());
#[cfg(unix)]
static GROK_PLAN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\s*\w{0,8}\s*\(([^()]{2,40})\)").unwrap());
static AGY_OKNO_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(5h|tydzien)\s+(\d{1,3})%(?:\s*\(reset\s+(\d{1,2})\.(\d{1,2})\s+(\d{1,2}):(\d{2})\))?").unwrap()
});
static AGY_KONTO_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A([^\s:][^:]*):\s*\z").unwrap());
static AGY_BLAD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A([^\s:][^:]*):\s*nie odpowiada(?:\s*\((.*)\))?\s*\z").unwrap());
static AGY_OKNO_LINIA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\s+([^:]+):\s*(.*)\z").unwrap());
static UUID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z").unwrap());

// ----------------------------------------------------------------------------------------------- wspólne

fn liczba(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn liczba_json(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

/// `max(0.0, min(1.0, x))` z `-0.0` zamienionym na `0.0` (jak `max` w Pythonie).
fn ogranicz(x: f64, lo: f64, hi: f64) -> f64 {
    let w = if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    };
    if w == 0.0 { 0.0 } else { w }
}

fn nazwa_dostawcy(id: &str) -> &str {
    match id {
        "anthropic" => "Claude",
        "commandcode" => "Command Code",
        "openai-codex" => "ChatGPT",
        "google-antigravity" => "Antigravity",
        "openrouter" => "OpenRouter",
        "openai" => "OpenAI",
        "deepseek" => "DeepSeek",
        "xai" => "Grok",
        "gemini" => "Gemini",
        "nous" => "Nous Portal",
        _ => id,
    }
}

fn bez_adresu_tekstu(tekst: &str) -> Option<String> {
    let t = system::py_strip(tekst);
    if let Some((nazwa, domena)) = t.split_once('@') {
        let pierwsze: String = nazwa.chars().take(2).collect();
        return Some(format!("{pierwsze}…@{domena}"));
    }
    let skrot: String = t.chars().take(40).collect();
    if skrot.is_empty() { None } else { Some(skrot) }
}

fn bez_adresu(v: Option<&Value>) -> Option<String> {
    let tekst = str_or_empty(v);
    bez_adresu_tekstu(&tekst)
}

fn bez_adresu_value(tekst: &str) -> Value {
    bez_adresu_tekstu(tekst).map_or(Value::Null, Value::String)
}

fn procent(amount: &Value) -> Option<f64> {
    let mapa = amount.as_object()?;
    if let Some(f) = mapa.get("usedFraction").and_then(liczba) {
        return Some(zaokraglij(ogranicz(f, 0.0, 1.0) * 100.0, 1));
    }
    let uzyte = mapa.get("used").and_then(liczba);
    let limit = mapa.get("limit").and_then(liczba);
    match (uzyte, limit) {
        (Some(u), Some(l)) if l > 0.0 => Some(zaokraglij(ogranicz(u / l, 0.0, 1.0) * 100.0, 1)),
        _ => None,
    }
}

fn procent_used_limit(used: Option<&Value>, limit: Option<&Value>) -> Option<f64> {
    let mut mapa = Map::new();
    mapa.insert("used".to_owned(), used.cloned().unwrap_or(Value::Null));
    mapa.insert("limit".to_owned(), limit.cloned().unwrap_or(Value::Null));
    procent(&Value::Object(mapa))
}

// ----------------------------------------------------------------------------------------------- omp i flota

/// Konto, którego odpytanie u dostawcy właśnie padło (po `omp usage invalidate` raport bywa bez niego albo bez jego
/// okien), zostaje z ostatnim znanym stanem zamiast zniknąć z paska limitu. Okno, którego odnowienie już minęło, nie
/// wraca: jego stara liczba byłaby nieprawdą. Taki wiersz niesie godzinę swojego odczytu (`stan_z`) i świeży błąd
/// dostawcy, żeby stara liczba nie udawała nowej.
fn z_ostatnio_znanymi(znane: &mut Vec<(Value, f64)>, mut konta: Vec<Value>, teraz: f64) -> Vec<Value> {
    let klucz = |k: &Value| {
        let pole = |n: &str| k.get(n).and_then(Value::as_str).unwrap_or("").to_owned();
        (pole("id"), pole("konto"))
    };
    znane.retain(|(k, kiedy)| teraz - kiedy < ZNANE_S && !konta.iter().any(|n| ma_okna(n) && klucz(n) == klucz(k)));
    let swieze: Vec<(Value, f64)> = konta
        .iter()
        .filter(|k| ma_okna(k))
        .map(|k| (k.clone(), teraz))
        .collect();
    for (stary, kiedy) in znane.iter() {
        let mut stary = stary.clone();
        if let Some(okna) = stary.get_mut("okna").and_then(Value::as_array_mut) {
            okna.retain(|o| o.get("reset").and_then(Value::as_f64).is_none_or(|r| r > teraz));
        }
        if !ma_okna(&stary) {
            continue;
        }
        stary["stan_z"] = json!(kiedy);
        match konta.iter_mut().find(|n| klucz(n) == klucz(&stary)) {
            Some(n) => {
                for pole in ["blad", "blad_odczytu"] {
                    if let Some(b) = n.get(pole) {
                        stary[pole] = b.clone();
                    }
                }
                *n = stary;
            }
            None => konta.push(stary),
        }
    }
    znane.extend(swieze);
    konta
}

fn z_raportow(dane: &Value) -> Vec<Value> {
    let mut dostawcy = Vec::new();
    let Some(raporty) = dane
        .as_object()
        .and_then(|m| m.get("reports"))
        .and_then(Value::as_array)
    else {
        return dostawcy;
    };
    for raport in raporty {
        let Some(rmapa) = raport.as_object() else {
            continue;
        };
        let mut okna: HashMap<String, Value> = HashMap::new();
        if let Some(limity) = rmapa.get("limits").and_then(Value::as_array) {
            for lim in limity {
                let Some(lmapa) = lim.as_object() else {
                    continue;
                };
                let okno = lmapa.get("window").and_then(Value::as_object);
                let zakres = lmapa.get("scope").and_then(Value::as_object);
                let Some(oid) = okno.and_then(|m| m.get("id")).and_then(Value::as_str) else {
                    continue;
                };
                if !OKNA.contains(&oid) {
                    continue;
                }
                if zakres.and_then(|m| m.get("tier")).is_some_and(prawdziwa) {
                    continue;
                }
                if okna.contains_key(oid) {
                    continue;
                }
                let amount = lmapa.get("amount").cloned().unwrap_or(Value::Null);
                let Some(proc_w) = procent(&amount) else {
                    continue;
                };
                let reset = okno
                    .and_then(|m| m.get("resetsAt"))
                    .and_then(liczba)
                    .map_or(Value::Null, |r| liczba_json(r / 1000.0));
                let mut w = Map::new();
                w.insert("id".to_owned(), Value::String(oid.to_owned()));
                w.insert("procent".to_owned(), liczba_json(proc_w));
                w.insert("reset".to_owned(), reset);
                okna.insert(oid.to_owned(), Value::Object(w));
            }
        }
        let pid = str_or_empty(rmapa.get("provider"));
        let meta = rmapa.get("metadata").and_then(Value::as_object);
        let plan = match meta.and_then(|m| m.get("subscriptionPlan")) {
            Some(Value::String(s)) => Value::String(s.clone()),
            _ => Value::Null,
        };
        let lista: Vec<Value> = OKNA.iter().filter_map(|k| okna.get(*k).cloned()).collect();
        let mut konto = Map::new();
        konto.insert("id".to_owned(), Value::String(pid.clone()));
        konto.insert("nazwa".to_owned(), Value::String(nazwa_dostawcy(&pid).to_owned()));
        konto.insert("plan".to_owned(), plan);
        konto.insert("okna".to_owned(), Value::Array(lista));
        if let Some(k) = bez_adresu(meta.and_then(|m| m.get("email"))) {
            konto.insert("konto".to_owned(), Value::String(k));
        }
        dostawcy.push(Value::Object(konto));
    }
    dostawcy
}

fn wartosc_zmiennej(profil: &Path, nazwa: &str) -> Option<String> {
    let zawartosc = match std::fs::read(profil.join(".env")) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return None,
    };
    let wzor = Regex::new(&format!(r"\A\s*(?:export\s+)?{}\s*=\s*(.*)\z", regex::escape(nazwa))).ok();
    if let Some(wzor) = wzor {
        for linia in tekst::linie(&zawartosc) {
            if let Some(c) = wzor.captures(linia) {
                let surowa = c.get(1).map_or("", |m| m.as_str());
                let w = system::py_strip(system::py_strip(surowa).trim_matches(|z| z == '\'' || z == '"'));
                if !w.is_empty() {
                    return Some(w.to_owned());
                }
            }
        }
    }
    let z_env = std::env::var_os(nazwa)
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default();
    let z_env = system::py_strip(&z_env);
    if z_env.is_empty() { None } else { Some(z_env.to_owned()) }
}

enum BladCc {
    Http(u16),
    Api,
}

/// `GET` do API Command Code; klucz idzie tylko w nagłówku `Authorization`, nigdy do błędu ani dziennika.
fn cc_get(sciezka: &str, klucz: &str) -> Result<Value, BladCc> {
    let limit = limit_czasu(SIEC_S);
    let klient = reqwest::blocking::Client::builder()
        .timeout(limit)
        .connect_timeout(limit)
        .build()
        .map_err(|_| BladCc::Api)?;
    let odp = klient
        .get(format!("{CC_API}{sciezka}"))
        .header("Authorization", format!("Bearer {klucz}"))
        .header("Accept", "application/json")
        .header("User-Agent", "jarvo-hq/limity")
        .send()
        .map_err(|_| BladCc::Api)?;
    let kod = odp.status().as_u16();
    if !(200..300).contains(&kod) {
        return Err(BladCc::Http(kod));
    }
    let bajty = odp.bytes().map_err(|_| BladCc::Api)?;
    let bajty = &bajty[..];
    let bajty = bajty.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bajty);
    serde_json::from_slice::<Value>(bajty).map_err(|_| BladCc::Api)
}

fn z_commandcode(kredyty: &Value, subskrypcja: Option<&Value>) -> Option<Value> {
    let mut okna = Vec::new();
    let wl = kredyty
        .as_object()
        .and_then(|m| m.get("windowLimits"))
        .and_then(Value::as_object);
    for (klucz, oid) in CC_OKNA {
        let o = wl.and_then(|m| m.get(klucz)).and_then(Value::as_object);
        let proc_w = procent_used_limit(o.and_then(|m| m.get("used")), o.and_then(|m| m.get("cap")));
        if let Some(p) = proc_w {
            let reset = o
                .and_then(|m| m.get("resetAt"))
                .and_then(liczba)
                .map_or(Value::Null, |r| liczba_json(r / 1000.0));
            let mut okno = Map::new();
            okno.insert("id".to_owned(), Value::String(oid.to_owned()));
            okno.insert("procent".to_owned(), liczba_json(p));
            okno.insert("reset".to_owned(), reset);
            okna.push(Value::Object(okno));
        }
    }
    let plan_id = subskrypcja
        .and_then(Value::as_object)
        .and_then(|m| m.get("data"))
        .and_then(Value::as_object)
        .and_then(|m| m.get("planId"))
        .map_or_else(String::new, |v| str_or_empty(Some(v)));
    let ostatni = plan_id.rsplit('-').next().unwrap_or("");
    let plan = ostatni.to_uppercase();
    if okna.is_empty() && plan.is_empty() {
        return None;
    }
    let mut konto = Map::new();
    konto.insert("id".to_owned(), Value::String("commandcode".to_owned()));
    konto.insert("nazwa".to_owned(), Value::String("Command Code".to_owned()));
    konto.insert(
        "plan".to_owned(),
        if plan.is_empty() {
            Value::Null
        } else {
            Value::String(plan)
        },
    );
    konto.insert("okna".to_owned(), Value::Array(okna));
    Some(Value::Object(konto))
}

fn oid_hermesa(label: &str) -> Option<&'static str> {
    match label.to_lowercase().as_str() {
        "session" => Some("5h"),
        "weekly" => Some("7d"),
        _ => None,
    }
}

fn z_hermesa(dostawca_id: &str) -> Vec<Value> {
    let Ok(odp) = crate::hermes::wywolaj("plan", serde_json::json!({"dostawca": dostawca_id})) else {
        return Vec::new();
    };
    let Some(mapa) = odp.as_object() else {
        return Vec::new();
    };
    let mut okna: Vec<(u8, Value)> = Vec::new();
    if let Some(windows) = mapa.get("windows").and_then(Value::as_array) {
        for w in windows {
            let Some(wm) = w.as_object() else {
                continue;
            };
            let label = wm.get("label").and_then(Value::as_str).unwrap_or("");
            let Some((oid, kolejnosc)) = oid_hermesa(label).map(|o| (o, if o == "5h" { 0u8 } else { 1u8 })) else {
                continue;
            };
            let Some(proc_w) = wm.get("used_percent").and_then(liczba) else {
                continue;
            };
            let reset = wm.get("reset_at").and_then(liczba).map_or(Value::Null, liczba_json);
            let mut okno = Map::new();
            okno.insert("id".to_owned(), Value::String(oid.to_owned()));
            okno.insert(
                "procent".to_owned(),
                liczba_json(zaokraglij(ogranicz(proc_w, 0.0, 100.0), 1)),
            );
            okno.insert("reset".to_owned(), reset);
            okna.push((kolejnosc, Value::Object(okno)));
        }
    }
    if okna.is_empty() {
        return Vec::new();
    }
    okna.sort_by_key(|(k, _)| *k);
    let plan = mapa
        .get("plan")
        .filter(|v| prawdziwa(v))
        .cloned()
        .unwrap_or(Value::Null);
    let mut konto = Map::new();
    konto.insert("id".to_owned(), Value::String(dostawca_id.to_owned()));
    konto.insert(
        "nazwa".to_owned(),
        Value::String(nazwa_dostawcy(dostawca_id).to_owned()),
    );
    konto.insert("plan".to_owned(), plan);
    konto.insert(
        "okna".to_owned(),
        Value::Array(okna.into_iter().map(|(_, v)| v).collect()),
    );
    vec![Value::Object(konto)]
}

fn bez_liczb_jedno(id: &str) -> Value {
    let mut konto = Map::new();
    konto.insert("id".to_owned(), Value::String(id.to_owned()));
    konto.insert("nazwa".to_owned(), Value::String(nazwa_dostawcy(id).to_owned()));
    konto.insert("plan".to_owned(), Value::Null);
    konto.insert("okna".to_owned(), Value::Array(Vec::new()));
    Value::Object(konto)
}

fn yaml_get<'a>(mapa: &'a serde_yaml::Mapping, klucz: &str) -> Option<&'a serde_yaml::Value> {
    mapa.iter().find(|(k, _)| k.as_str() == Some(klucz)).map(|(_, v)| v)
}

fn yaml_na_str(v: &serde_yaml::Value) -> String {
    match v {
        serde_yaml::Value::Null => String::new(),
        serde_yaml::Value::Bool(b) => {
            if *b {
                "True".to_owned()
            } else {
                String::new()
            }
        }
        serde_yaml::Value::Number(n) => {
            if n.as_f64() == Some(0.0) {
                String::new()
            } else {
                n.to_string()
            }
        }
        serde_yaml::Value::String(s) => s.clone(),
        serde_yaml::Value::Sequence(seq) if seq.is_empty() => String::new(),
        serde_yaml::Value::Mapping(m) if m.is_empty() => String::new(),
        other => format!("{other:?}"),
    }
}

fn dostawca_floty(profil: &Path) -> String {
    let Ok(tekst_cfg) = std::fs::read_to_string(profil.join("config.yaml")) else {
        return String::new();
    };
    let Ok(dane) = serde_yaml::from_str::<serde_yaml::Value>(&tekst_cfg) else {
        return String::new();
    };
    let Some(mapa) = dane.as_mapping() else {
        return String::new();
    };
    let Some(model) = yaml_get(mapa, "model").and_then(serde_yaml::Value::as_mapping) else {
        return String::new();
    };
    let Some(provider) = yaml_get(model, "provider") else {
        return String::new();
    };
    let tekst = yaml_na_str(provider);
    let oczyszczony = system::py_strip(&tekst);
    if oczyszczony.is_empty() {
        String::new()
    } else {
        oczyszczony.to_lowercase()
    }
}

fn z_floty(profil: &Path) -> Vec<Value> {
    let dostawca_id = dostawca_floty(profil);
    let chatgpt = if dostawca_id != "openai-codex" {
        z_hermesa("openai-codex")
    } else {
        Vec::new()
    };
    if !CC_DOSTAWCY.contains(&dostawca_id.as_str()) {
        let mut wynik = if !dostawca_id.is_empty() {
            let z_h = z_hermesa(&dostawca_id);
            if z_h.is_empty() {
                vec![bez_liczb_jedno(&dostawca_id)]
            } else {
                z_h
            }
        } else {
            Vec::new()
        };
        wynik.extend(chatgpt);
        return wynik;
    }
    let Some(klucz) = wartosc_zmiennej(profil, "COMMANDCODE_API_KEY") else {
        return chatgpt;
    };
    let mut problem: Option<String> = None;
    let kredyty = match cc_get("/alpha/billing/credits", &klucz) {
        Ok(v) => v,
        Err(BladCc::Http(kod)) => {
            problem = Some(format!("HTTP {kod}"));
            Value::Object(Map::new())
        }
        Err(BladCc::Api) => {
            problem = Some("API".to_owned());
            Value::Object(Map::new())
        }
    };
    let subskrypcja = cc_get("/alpha/billing/subscriptions", &klucz).ok();
    let mut cc = z_commandcode(&kredyty, subskrypcja.as_ref()).unwrap_or_else(|| bez_liczb_jedno("commandcode"));
    if let Some(p) = problem
        && let Value::Object(m) = &mut cc
    {
        m.insert("blad_odczytu".to_owned(), Value::String(p));
    }
    let mut wynik = vec![cc];
    wynik.extend(chatgpt);
    wynik
}

// ----------------------------------------------------------------------------------------------- programy

fn program_z_zapasem(nazwa: &str, zapas: &[&str]) -> Option<String> {
    if let Some(p) = system::ktory(OsStr::new(nazwa), None) {
        return Some(p.to_string_lossy().into_owned());
    }
    let mut sciezka = system::dom().ok()?;
    for czesc in zapas {
        sciezka.push(czesc);
    }
    if sciezka.is_file() {
        Some(sciezka.to_string_lossy().into_owned())
    } else {
        None
    }
}

fn program_omp() -> Option<String> {
    if let Some(v) = std::env::var_os("JARVO_OMP")
        && !v.is_empty()
    {
        return Some(v.to_string_lossy().into_owned());
    }
    program_z_zapasem("omp", &[".local", "bin", "omp"])
}

/// `omp usage …`: wyjście udanego polecenia.
fn omp_usage(omp: &str, argumenty: &[&str]) -> Option<Vec<u8>> {
    let mut cmd = Command::new(omp);
    cmd.arg("usage").args(argumenty).stdin(Stdio::null());
    let out = proces::proba(&mut cmd, limit_czasu(LIMIT_S)).ok()??;
    (proces::kod(out.status) == 0).then_some(out.stdout)
}

fn json_z_bom(bajty: &[u8]) -> Option<Value> {
    serde_json::from_slice(bajty.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bajty)).ok()
}

fn program_groka() -> Option<String> {
    program_z_zapasem("grok", &[".grok", "bin", "grok"])
}

fn program_agy_kont() -> Option<String> {
    program_z_zapasem("agy-konta", &[".local", "bin", "agy-konta"])
}

fn wyjscie(argv: &[String], env: Option<&HashMap<OsString, OsString>>) -> Option<String> {
    let program = argv.first()?;
    let mut cmd = Command::new(program);
    cmd.args(&argv[1..]);
    cmd.stdin(Stdio::null());
    if let Some(env) = env {
        cmd.env_clear();
        cmd.envs(env);
    }
    let out = proces::proba(&mut cmd, limit_czasu(PROGRAM_S)).ok()??;
    if proces::kod(out.status) != 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

// ----------------------------------------------------------------------------------------------- Grok

fn grok_model(tekst: &str) -> Option<String> {
    if !GROK_ZALOGOWANY.is_match(tekst) {
        return None;
    }
    match GROK_MODEL_RE.captures(tekst) {
        Some(c) => Some(c.get(1).map_or(String::new(), |m| m.as_str().to_owned())),
        None => Some(String::new()),
    }
}

fn okno_grok(etykieta: &str) -> Option<&'static str> {
    let e = etykieta.to_lowercase();
    if GROK_OKNO_7D.is_match(&e) {
        return Some("7d");
    }
    if GROK_OKNO_5H.is_match(&e) { Some("5h") } else { None }
}

fn epoch_datetime<Tz: TimeZone>(dt: &DateTime<Tz>) -> f64 {
    let sek = dt.timestamp() as i128;
    let mikro = (dt.timestamp_subsec_nanos() / 1000) as i128;
    sek as f64 + mikro as f64 / 1_000_000.0
}

fn lokalny_epoch_f64(naive: NaiveDateTime) -> f64 {
    match Local.from_local_datetime(&naive) {
        LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => epoch_datetime(&dt),
        LocalResult::None => {
            let utc = naive.and_utc();
            for godz in 1..=48 {
                let wczesniej = naive - ChronoDuration::hours(godz);
                let offset = match Local.offset_from_local_datetime(&wczesniej) {
                    LocalResult::Single(offset) | LocalResult::Ambiguous(offset, _) => Some(offset),
                    LocalResult::None => None,
                };
                if let Some(offset) = offset {
                    let sek = utc.timestamp() as i128 - offset.local_minus_utc() as i128;
                    return sek as f64;
                }
            }
            epoch_datetime(&utc)
        }
    }
}

fn iso_epoch(tekst: &str) -> Option<f64> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(tekst) {
        return Some(epoch_datetime(&dt));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M:%S%:z",
        "%Y-%m-%dT%H:%M%:z",
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%dT%H:%M%z",
        "%Y-%m-%dT%H:%M:%S%.f%#z",
        "%Y-%m-%dT%H:%M:%S%#z",
        "%Y-%m-%dT%H:%M%#z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%:z",
        "%Y-%m-%d %H:%M%:z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M:%S%z",
        "%Y-%m-%d %H:%M%z",
        "%Y-%m-%d %H:%M:%S%.f%#z",
        "%Y-%m-%d %H:%M:%S%#z",
        "%Y-%m-%d %H:%M%#z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(tekst, fmt) {
            return Some(epoch_datetime(&dt));
        }
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(tekst, fmt) {
            return Some(lokalny_epoch_f64(ndt));
        }
    }
    if let Ok(data) = NaiveDate::parse_from_str(tekst, "%Y-%m-%d") {
        let ndt = data.and_hms_opt(0, 0, 0)?;
        return Some(lokalny_epoch_f64(ndt));
    }
    None
}

fn czas_resetu(v: Option<&Value>) -> Option<f64> {
    if let Some(x) = v.and_then(liczba)
        && x > 0.0
    {
        return Some(if x > 1e11 { x / 1000.0 } else { x });
    }
    let Some(Value::String(s)) = v else {
        return None;
    };
    let s = system::py_strip(s);
    if s.is_empty() {
        return None;
    }
    iso_epoch(&s.replace('Z', "+00:00"))
}

fn parsuj_u32(s: &str) -> Option<u32> {
    let mut tekst_ascii = String::with_capacity(s.len());
    for z in s.chars() {
        let cyfra = if z.is_ascii_digit() {
            z.to_digit(10)?
        } else {
            wartosc_cyfry(z)?
        };
        tekst_ascii.push(char::from_digit(cyfra, 10)?);
    }
    if tekst_ascii.is_empty() {
        return None;
    }
    tekst_ascii.parse::<u32>().ok()
}

#[cfg(unix)]
fn parsuj_float(s: &str) -> Option<f64> {
    let mut tekst_ascii = String::with_capacity(s.len());
    for z in s.chars() {
        if z.is_ascii() {
            tekst_ascii.push(z);
        } else {
            let cyfra = wartosc_cyfry(z)?;
            tekst_ascii.push(char::from_digit(cyfra, 10)?);
        }
    }
    tekst_ascii.parse::<f64>().ok()
}

fn grok_okna(dane: &Value) -> (Option<String>, Vec<Value>) {
    fn idz(o: &Value, sciezka: &str, plan: &mut Option<String>, okna: &mut HashMap<String, Value>) {
        match o {
            Value::Array(lista) => {
                for x in lista {
                    idz(x, sciezka, plan, okna);
                }
            }
            Value::Object(mapa) => {
                if plan.is_none() {
                    for k in ["plan", "planName", "subscriptionPlan", "tier"] {
                        if let Some(Value::String(s)) = mapa.get(k)
                            && !system::py_strip(s).is_empty()
                        {
                            *plan = Some(system::py_strip(s).chars().take(40).collect());
                            break;
                        }
                    }
                }
                let mut czesci = vec![sciezka.to_owned()];
                for k in ["id", "label", "name", "window", "period"] {
                    czesci.push(str_or_empty(mapa.get(k)));
                }
                let etykieta = czesci.join(" ");
                let mut proc_w = None;
                for k in ["usedPercent", "used_percent", "percentUsed", "percent_used"] {
                    if let Some(x) = mapa.get(k).and_then(liczba) {
                        proc_w = Some(x);
                        break;
                    }
                }
                if proc_w.is_none() {
                    proc_w = procent(o);
                }
                let oid = okno_grok(&etykieta);
                if let (Some(p), Some(oid)) = (proc_w, oid)
                    && !okna.contains_key(oid)
                {
                    let mut reset_val = None;
                    for k in ["resetsAt", "resetAt", "resets_at", "reset_at"] {
                        if let Some(v) = mapa.get(k)
                            && prawdziwa(v)
                        {
                            reset_val = Some(v);
                            break;
                        }
                    }
                    let reset = czas_resetu(reset_val).map_or(Value::Null, liczba_json);
                    let mut w = Map::new();
                    w.insert("id".to_owned(), Value::String(oid.to_owned()));
                    w.insert(
                        "procent".to_owned(),
                        liczba_json(zaokraglij(ogranicz(p, 0.0, 100.0), 1)),
                    );
                    w.insert("reset".to_owned(), reset);
                    okna.insert(oid.to_owned(), Value::Object(w));
                }
                for (k, v) in mapa {
                    if v.is_object() || v.is_array() {
                        idz(v, &format!("{sciezka} {k}"), plan, okna);
                    }
                }
            }
            _ => {}
        }
    }
    let mut plan = None;
    let mut okna = HashMap::new();
    idz(dane, "", &mut plan, &mut okna);
    let lista = OKNA.iter().filter_map(|k| okna.get(*k).cloned()).collect();
    (plan, lista)
}

#[cfg(unix)]
fn bez_ansi(dane: &[u8]) -> String {
    let tekst_bez = String::from_utf8_lossy(dane);
    let bez = ANSI_RE.replace_all(tekst_bez.as_ref(), " ");
    system::py_split(bez.as_ref()).collect::<Vec<_>>().join(" ")
}

/// Litery wspólnych kawałków: najdłuższy (przy remisie najwcześniejszy), potem to samo po jego lewej i prawej stronie.
#[cfg(unix)]
fn wspolne_litery(a: &[char], b: &[char]) -> usize {
    let (mut od_a, mut od_b, mut ile) = (0, 0, 0);
    for i in 0..a.len() {
        for j in 0..b.len() {
            let n = a[i..].iter().zip(&b[j..]).take_while(|(x, y)| x == y).count();
            if n > ile {
                (od_a, od_b, ile) = (i, j, n);
            }
        }
    }
    if ile == 0 {
        return 0;
    }
    ile + wspolne_litery(&a[..od_a], &b[..od_b]) + wspolne_litery(&a[od_a + ile..], &b[od_b + ile..])
}

/// Miesiąc z odczytu terminala, w którym mogło zabraknąć liter: pierwsze trzy litery albo najbardziej podobna nazwa.
#[cfg(unix)]
fn miesiac(slowo: &str) -> Option<u32> {
    let s = slowo.to_lowercase();
    let pref: String = s.chars().take(3).collect();
    if let Some(i) = MIESIACE.iter().position(|m| m.starts_with(&pref)) {
        return Some(i as u32 + 1);
    }
    let s: Vec<char> = s.chars().collect();
    MIESIACE
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let znaki: Vec<char> = m.chars().collect();
            (
                2.0 * wspolne_litery(&znaki, &s) as f64 / (znaki.len() + s.len()) as f64,
                *m,
                i as u32 + 1,
            )
        })
        .filter(|(podobne, _, _)| *podobne >= 0.6)
        .max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(b.1)))
        .map(|(_, _, numer)| numer)
}

fn rok_lokalny(teraz: f64) -> i32 {
    let sekundy = teraz.floor() as i64;
    match Local.timestamp_opt(sekundy, 0) {
        LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => dt.year(),
        LocalResult::None => 1970,
    }
}

/// `time.mktime((rok, miesiac, dzien, godz, minuta, 0, 0, 0, -1))`: normalizuje pola jak C mktime.
fn lokalny_czas(rok: i32, miesiac: u32, dzien: u32, godz: u32, minuta: u32) -> Option<f64> {
    let total = i64::from(rok) * 12 + (i64::from(miesiac) - 1);
    let r = total.div_euclid(12);
    let m = (total.rem_euclid(12) + 1) as u32;
    let r32 = i32::try_from(r).ok()?;
    let baza = NaiveDate::from_ymd_opt(r32, m, 1)?;
    let dni = i64::from(dzien) - 1;
    let data = baza.checked_add_signed(ChronoDuration::days(dni))?;
    let naiwny = data.and_hms_opt(0, 0, 0)?;
    let sekundy = i64::from(godz).checked_mul(3600)?.checked_add(i64::from(minuta) * 60)?;
    let naiwny = naiwny.checked_add_signed(ChronoDuration::seconds(sekundy))?;
    Some(lokalny_epoch_f64(naiwny))
}

#[cfg(unix)]
fn reset_grok(m: &regex::Captures<'_>, teraz: f64) -> Option<f64> {
    let mies = miesiac(m.get(1)?.as_str())?;
    let dzien = parsuj_u32(m.get(2)?.as_str())?;
    let godz = parsuj_u32(m.get(3)?.as_str())?;
    let minuta = parsuj_u32(m.get(4)?.as_str())?;
    let rok = rok_lokalny(teraz);
    for r in [rok, rok + 1] {
        let Some(t) = lokalny_czas(r, mies, dzien, godz, minuta) else {
            continue;
        };
        if t >= teraz - 3600.0 {
            return Some(t);
        }
    }
    None
}

#[cfg(unix)]
fn grok_ekran(tekst: &str, teraz: f64) -> (Option<String>, Vec<Value>) {
    let mut trafienia: Vec<(usize, usize, &'static str)> = Vec::new();
    for m in GROK_OKNO_7D_RE.find_iter(tekst) {
        trafienia.push((m.start(), m.end(), "7d"));
    }
    for m in GROK_OKNO_5H_RE.find_iter(tekst) {
        trafienia.push((m.start(), m.end(), "5h"));
    }
    trafienia.sort_unstable();
    let mut plan: Option<String> = None;
    let mut okna: HashMap<String, Value> = HashMap::new();
    for (i, &(_p, koniec, oid)) in trafienia.iter().enumerate() {
        let nastepny = trafienia.get(i + 1).map_or(tekst.len(), |t| t.0);
        let odcinek = &tekst[koniec..nastepny];
        if okna.contains_key(oid) {
            continue;
        }
        let r = GROK_RESET_RE.captures(odcinek);
        let przed = match &r {
            Some(c) => c.get(0).map_or(odcinek, |m| &odcinek[..m.start()]),
            None => odcinek,
        };
        let Some(p) = GROK_PROCENT_RE.captures(przed) else {
            continue;
        };
        let plan_prawdziwy = plan.as_deref().is_some_and(|s| !s.is_empty());
        if !plan_prawdziwy {
            plan = GROK_PLAN_RE
                .captures(odcinek)
                .map(|c| system::py_strip(c.get(1).map_or("", |m| m.as_str())).to_owned());
        }
        let tekst_proc = p.get(1).map_or("", |m| m.as_str()).replace(',', ".");
        let Some(proc_w) = parsuj_float(&tekst_proc) else {
            continue;
        };
        let reset = match &r {
            Some(c) => reset_grok(c, teraz).map_or(Value::Null, liczba_json),
            None => Value::Null,
        };
        let mut w = Map::new();
        w.insert("id".to_owned(), Value::String(oid.to_owned()));
        w.insert(
            "procent".to_owned(),
            liczba_json(zaokraglij(ogranicz(proc_w, 0.0, 100.0), 1)),
        );
        w.insert("reset".to_owned(), reset);
        okna.insert(oid.to_owned(), Value::Object(w));
    }
    let lista = OKNA.iter().filter_map(|k| okna.get(*k).cloned()).collect();
    (plan, lista)
}

fn teraz_epoch() -> f64 {
    crate::teraz()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn katalog_groka() -> PathBuf {
    let baza = if let Some(v) = std::env::var_os("JARVO_DATA_DIR").filter(|v| !v.is_empty()) {
        system::pathlib(&v)
    } else if let Some(v) = std::env::var_os("HERMES_HOME").filter(|v| !v.is_empty()) {
        let h = system::pathlib(&v);
        let rodzic = rodzic_pathlib(&h);
        if rodzic.file_name() == Some(OsStr::new("profiles")) {
            rodzic_pathlib(&rodzic).join("jarvo")
        } else {
            h.join("jarvo")
        }
    } else {
        system::dom()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(".cache")
            .join("jarvo")
    };
    let k = system::pathlib(baza.join("cache").join("grok-usage").as_os_str());
    let _ = std::fs::create_dir_all(&k);
    k
}

fn nowy_uuid() -> Option<String> {
    let mut bajty = [0u8; 16];
    let mut wypelnione = 0usize;
    while wypelnione < bajty.len() {
        let kod = jarvo_logika_panelu::hq_kontekst::kod().ok()?;
        let b = kod.as_bytes();
        let mut i = 0;
        while i + 1 < b.len() && wypelnione < bajty.len() {
            let para = std::str::from_utf8(&b[i..i + 2]).ok()?;
            bajty[wypelnione] = u8::from_str_radix(para, 16).ok()?;
            wypelnione += 1;
            i += 2;
        }
    }
    bajty[6] = (bajty[6] & 0x0f) | 0x40;
    bajty[8] = (bajty[8] & 0x3f) | 0x80;
    use std::fmt::Write as _;
    let mut wynik = String::with_capacity(36);
    for (i, b) in bajty.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            wynik.push('-');
        }
        let _ = write!(&mut wynik, "{b:02x}");
    }
    Some(wynik)
}

#[cfg(unix)]
fn czekaj_na_fd(fd: libc::c_int, sekundy: f64) -> bool {
    let koniec = Instant::now() + limit_czasu(sekundy);
    loop {
        let pozostalo = koniec.saturating_duration_since(Instant::now());
        // SAFETY: fd_set to struktura C z liczb; zera są jej poprawną wartością przed wypełnieniem.
        let mut zbior: libc::fd_set = unsafe { std::mem::zeroed() };
        // SAFETY: fd_set jest wyzerowanym zbiorem, a fd poprawnym deskryptorem.
        unsafe {
            libc::FD_ZERO(&mut zbior);
            libc::FD_SET(fd, &mut zbior);
        }
        let mut tv = libc::timeval {
            tv_sec: pozostalo.as_secs() as libc::time_t,
            tv_usec: pozostalo.subsec_micros() as libc::suseconds_t,
        };
        // SAFETY: select czyta i zapisuje podane struktury, wskaźniki są poprawne.
        let n = unsafe { libc::select(fd + 1, &mut zbior, std::ptr::null_mut(), std::ptr::null_mut(), &mut tv) };
        if n > 0 {
            return true;
        }
        if n == 0 {
            return false;
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return false;
        }
        if Instant::now() >= koniec {
            return false;
        }
    }
}

#[cfg(unix)]
fn zapisz_fd(fd: libc::c_int, dane: &[u8]) -> bool {
    loop {
        // SAFETY: write czyta dane o podanej długości pod poprawnym wskaźnikiem.
        let n = unsafe { libc::write(fd, dane.as_ptr().cast(), dane.len()) };
        if n < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return false;
        }
        return true;
    }
}

#[cfg(unix)]
fn czekaj_na_wyjscie(proces: &mut std::process::Child, sekundy: f64) -> bool {
    let koniec = Instant::now() + limit_czasu(sekundy);
    loop {
        match proces.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) => {
                if Instant::now() >= koniec {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return false,
        }
    }
}

#[cfg(unix)]
fn zakoncz(proces: &mut std::process::Child, fd: libc::c_int) {
    let _ = zapisz_fd(fd, b"\x03\x03");
    // SAFETY: pid należy do naszego dziecka w nowej sesji i grupie procesów.
    unsafe {
        libc::killpg(proces.id() as libc::pid_t, libc::SIGTERM);
    }
    let mut zakonczony = czekaj_na_wyjscie(proces, 2.0);
    if !zakonczony {
        // SAFETY: pid należy do naszego dziecka w nowej sesji i grupie procesów.
        unsafe {
            libc::killpg(proces.id() as libc::pid_t, libc::SIGKILL);
        }
        zakonczony = czekaj_na_wyjscie(proces, 2.0);
    }
    // SAFETY: zabijamy pozostałe dzieci w grupie procesów dziecka.
    unsafe {
        libc::killpg(proces.id() as libc::pid_t, libc::SIGKILL);
    }
    if !zakonczony {
        let _ = proces.wait();
    }
    // SAFETY: fd to nasz deskryptor terminala, zamykany raz.
    unsafe {
        libc::close(fd);
    }
}

#[cfg(unix)]
fn ekran_groka(
    argv: &[String],
    env: &HashMap<OsString, OsString>,
    katalog: &Path,
) -> Option<(Option<String>, Vec<Value>)> {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;

    if argv.is_empty() {
        return Some((None, Vec::new()));
    }
    let mut master: libc::c_int = -1;
    let mut slave: libc::c_int = -1;
    // SAFETY: openpty wypełnia dwa deskryptory; wskaźniki są poprawne.
    let rc = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if rc != 0 {
        return Some((None, Vec::new()));
    }
    // SAFETY: fcntl na otwartych deskryptorach; CLOEXEC nie przejdzie do dziecka.
    unsafe {
        libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(slave, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    let ws = libc::winsize {
        ws_row: 40,
        ws_col: 120,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: ioctl TIOCSWINSZ na otwartym deskryptorze terminala ze wskaźnikiem na winsize.
    unsafe {
        libc::ioctl(slave, libc::TIOCSWINSZ, &ws as *const libc::winsize);
    }
    let dup = |fd: libc::c_int| -> Option<OwnedFd> {
        // SAFETY: dup zwraca nowy deskryptor albo -1.
        let n = unsafe { libc::dup(fd) };
        if n < 0 {
            return None;
        }
        // SAFETY: fcntl na nowym deskryptorze; CLOEXEC nie przejdzie do innych dzieci.
        unsafe {
            libc::fcntl(n, libc::F_SETFD, libc::FD_CLOEXEC);
        }
        // SAFETY: nowy deskryptor należy wyłącznie do zwróconego OwnedFd.
        Some(unsafe { OwnedFd::from_raw_fd(n) })
    };
    let (sin, sout, serr) = (dup(slave), dup(slave), dup(slave));
    let (Some(sin), Some(sout), Some(serr)) = (sin, sout, serr) else {
        // SAFETY: zamykamy nasze deskryptory przy błędzie alokacji.
        unsafe {
            libc::close(slave);
            libc::close(master);
        }
        return Some((None, Vec::new()));
    };
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    cmd.current_dir(katalog);
    cmd.env_clear();
    cmd.envs(env);
    cmd.stdin(Stdio::from(sin));
    cmd.stdout(Stdio::from(sout));
    cmd.stderr(Stdio::from(serr));
    // SAFETY: w procesie potomnym przed exec wywołujemy tylko setsid (async-signal-safe).
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let uruchomiony = cmd.spawn();
    drop(cmd);
    // SAFETY: zamykamy kopię terminala rodzica po spawnie.
    unsafe {
        libc::close(slave);
    }
    let mut proces = match uruchomiony {
        Ok(p) => p,
        Err(_) => {
            // SAFETY: zamykamy master, skoro dziecko nie powstało.
            unsafe {
                libc::close(master);
            }
            return Some((None, Vec::new()));
        }
    };
    let start = Instant::now();
    let mut ostatnio = start;
    let mut bufor: Vec<u8> = Vec::new();
    let mut wyslane: Option<Instant> = None;
    let mut wynik: (Option<String>, Vec<Value>) = (None, Vec::new());
    let mut kawalek = vec![0u8; 65536];
    while start.elapsed().as_secs_f64() < EKRAN_S {
        let gotowe = czekaj_na_fd(master, 0.2);
        if gotowe {
            let n = loop {
                // SAFETY: read do bufora o długości kawalek.len().
                let n = unsafe { libc::read(master, kawalek.as_mut_ptr().cast(), kawalek.len()) };
                if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break n;
            };
            if n > 0 {
                bufor.extend_from_slice(&kawalek[..n as usize]);
                ostatnio = Instant::now();
            } else {
                break;
            }
        }
        let teraz = Instant::now();
        if wyslane.is_none()
            && teraz.duration_since(start).as_secs_f64() >= 3.0
            && (teraz.duration_since(ostatnio).as_secs_f64() >= 1.5
                || teraz.duration_since(start).as_secs_f64() >= 10.0)
        {
            bufor.clear();
            wyslane = Some(teraz);
            if !zapisz_fd(master, b"/usage") {
                break;
            }
            std::thread::sleep(Duration::from_millis(300));
            if !zapisz_fd(master, b"\r") {
                break;
            }
        } else if wyslane.is_some() && gotowe {
            wynik = grok_ekran(&bez_ansi(&bufor), teraz_epoch());
            let ma_reset = wynik
                .1
                .iter()
                .any(|o| o.get("reset").and_then(Value::as_f64).is_some_and(|r| r != 0.0));
            if ma_reset {
                break;
            }
        }
    }
    if wyslane.is_some() {
        wynik = grok_ekran(&bez_ansi(&bufor), teraz_epoch());
    }
    zakoncz(&mut proces, master);
    Some(wynik)
}

#[cfg(not(unix))]
fn ekran_groka(
    _argv: &[String],
    _env: &HashMap<OsString, OsString>,
    _katalog: &Path,
) -> Option<(Option<String>, Vec<Value>)> {
    None
}

fn ekran_groka_w_sesji(argv: &[String], env: &HashMap<OsString, OsString>) -> Option<(Option<String>, Vec<Value>)> {
    let katalog = katalog_groka();
    let plik = rodzic_pathlib(&katalog).join("grok-usage-sesja");
    let sid = std::fs::read_to_string(&plik)
        .map(|s| system::py_strip(&s).to_owned())
        .unwrap_or_default();
    let znana = UUID_RE.is_match(&sid);
    let sid = if znana { sid } else { nowy_uuid()? };
    let mut pelne = argv.to_vec();
    pelne.push("--no-memory".to_owned());
    pelne.push(if znana {
        "--resume".to_owned()
    } else {
        "--session-id".to_owned()
    });
    pelne.push(sid.clone());
    let mut env2 = env.clone();
    env2.insert(OsString::from("TERM"), OsString::from("xterm-256color"));
    env2.insert(OsString::from("COLUMNS"), OsString::from("120"));
    env2.insert(OsString::from("LINES"), OsString::from("40"));
    let wynik = ekran_groka(&pelne, &env2, &katalog);
    let ma_okna = wynik.as_ref().is_some_and(|(_, okna)| !okna.is_empty());
    if ma_okna {
        let _ = std::fs::write(&plik, &sid);
    } else if znana {
        let _ = std::fs::remove_file(&plik);
    }
    wynik
}

fn z_groka() -> Vec<Value> {
    let Some(grok) = program_groka() else {
        return Vec::new();
    };
    let mut env: HashMap<OsString, OsString> = std::env::vars_os().collect();
    let ma_home = env.get(OsStr::new("GROK_HOME")).is_some_and(|v| !v.is_empty());
    if !ma_home && let Ok(dom) = system::dom() {
        let katalog = dom.join(".grok");
        if katalog.is_dir() {
            env.insert(OsString::from("GROK_HOME"), katalog.into_os_string());
        }
    }
    let models = wyjscie(&[grok.clone(), "models".to_owned()], Some(&env)).unwrap_or_default();
    let Some(model) = grok_model(&models) else {
        return Vec::new();
    };
    let mut plan: Option<String> = None;
    let mut okna: Vec<Value> = Vec::new();
    if let Some(tekst_usage) = wyjscie(&[grok.clone(), "usage".to_owned(), "--json".to_owned()], Some(&env))
        && !tekst_usage.is_empty()
        && let Ok(dane) = serde_json::from_str::<Value>(&tekst_usage)
    {
        let (p, o) = grok_okna(&dane);
        plan = p;
        okna = o;
    }
    if okna.is_empty()
        && let Some((p, o)) = ekran_groka_w_sesji(&[grok], &env)
    {
        plan = p;
        okna = o;
    }
    let mut konto = Map::new();
    konto.insert("id".to_owned(), Value::String("grok".to_owned()));
    konto.insert("nazwa".to_owned(), Value::String("Grok".to_owned()));
    konto.insert("plan".to_owned(), plan.map_or(Value::Null, Value::String));
    let bez_okien = okna.is_empty();
    konto.insert("okna".to_owned(), Value::Array(okna));
    if bez_okien && !model.is_empty() {
        konto.insert("model".to_owned(), Value::String(model));
    }
    vec![Value::Object(konto)]
}

// ----------------------------------------------------------------------------------------------- agy

fn reset_agy(dzien: u32, mies: u32, godz: u32, minuta: u32, teraz: f64) -> Option<f64> {
    let rok = rok_lokalny(teraz);
    let mut najblizsza: Option<f64> = None;
    for r in [rok - 1, rok, rok + 1] {
        let Some(t) = lokalny_czas(r, mies, dzien, godz, minuta) else {
            continue;
        };
        if najblizsza.is_none_or(|n| (t - teraz).abs() < (n - teraz).abs()) {
            najblizsza = Some(t);
        }
    }
    let n = najblizsza?;
    if teraz - 86400.0 <= n && n <= teraz + 8.0 * 86400.0 {
        Some(n)
    } else {
        None
    }
}

fn z_agy_tekstu(tekst_agy: &str, teraz: f64) -> Vec<Value> {
    let mut konta: Vec<Value> = Vec::new();
    let mut biezace: Option<String> = None;
    for linia in tekst::linie(tekst_agy) {
        let pierwszy = linia.chars().next();
        let top = pierwszy.is_some_and(|z| !system::py_isspace(z));
        if top {
            if let Some(m) = AGY_KONTO_RE.captures(linia) {
                biezace = Some(system::py_strip(m.get(1).map_or("", |x| x.as_str())).to_owned());
            } else {
                biezace = None;
            }
            if let Some(m) = AGY_BLAD_RE.captures(linia) {
                let konto_txt = system::py_strip(m.get(1).map_or("", |x| x.as_str()));
                let powod = m.get(2).map_or("", |x| x.as_str());
                let powod = system::py_strip(powod);
                let skrot: String = powod.chars().take(120).collect();
                let blad = if skrot.is_empty() {
                    "konto nie odpowiada".to_owned()
                } else {
                    skrot
                };
                let mut konto = Map::new();
                konto.insert("id".to_owned(), Value::String("agy".to_owned()));
                konto.insert("nazwa".to_owned(), Value::String("Gemini".to_owned()));
                konto.insert("plan".to_owned(), Value::Null);
                konto.insert("okna".to_owned(), Value::Array(Vec::new()));
                konto.insert("konto".to_owned(), bez_adresu_value(konto_txt));
                konto.insert("blad".to_owned(), Value::String(blad));
                konta.push(Value::Object(konto));
            }
            continue;
        }
        let Some(m) = AGY_OKNO_LINIA_RE.captures(linia) else {
            continue;
        };
        let Some(b) = biezace.as_deref() else {
            continue;
        };
        let grupa = m.get(1).map_or("", |x| x.as_str());
        if !grupa.to_lowercase().contains("gemini") {
            continue;
        }
        let reszta = m.get(2).map_or("", |x| x.as_str());
        let mut okna: HashMap<String, Value> = HashMap::new();
        for c in AGY_OKNO_RE.captures_iter(reszta) {
            let nazwa_okna = c.get(1).map_or("", |x| x.as_str());
            let oid = if nazwa_okna == "5h" { "5h" } else { "7d" };
            if okna.contains_key(oid) {
                continue;
            }
            let zostalo = c.get(2).and_then(|x| parsuj_u32(x.as_str())).unwrap_or(0);
            let wartosc = (100i64 - i64::from(zostalo)).clamp(0, 100) as f64;
            let reset = match c.get(3) {
                Some(d) if !d.as_str().is_empty() => {
                    let dzien = parsuj_u32(d.as_str()).unwrap_or(0);
                    let mies = c.get(4).and_then(|x| parsuj_u32(x.as_str())).unwrap_or(0);
                    let godz = c.get(5).and_then(|x| parsuj_u32(x.as_str())).unwrap_or(0);
                    let minuta = c.get(6).and_then(|x| parsuj_u32(x.as_str())).unwrap_or(0);
                    reset_agy(dzien, mies, godz, minuta, teraz).map_or(Value::Null, liczba_json)
                }
                _ => Value::Null,
            };
            let mut w = Map::new();
            w.insert("id".to_owned(), Value::String(oid.to_owned()));
            w.insert("procent".to_owned(), liczba_json(wartosc));
            w.insert("reset".to_owned(), reset);
            okna.insert(oid.to_owned(), Value::Object(w));
        }
        if !okna.is_empty() {
            let lista: Vec<Value> = OKNA.iter().filter_map(|k| okna.get(*k).cloned()).collect();
            let mut konto = Map::new();
            konto.insert("id".to_owned(), Value::String("agy".to_owned()));
            konto.insert("nazwa".to_owned(), Value::String("Gemini".to_owned()));
            konto.insert("plan".to_owned(), Value::Null);
            konto.insert("okna".to_owned(), Value::Array(lista));
            konto.insert("konto".to_owned(), bez_adresu_value(b));
            konta.push(Value::Object(konto));
        }
    }
    konta
}

fn z_agy() -> Vec<Value> {
    let Some(agy) = program_agy_kont() else {
        return Vec::new();
    };
    let tekst_agy = wyjscie(&[agy, "stan".to_owned()], None).unwrap_or_default();
    z_agy_tekstu(&tekst_agy, teraz_epoch())
}

// ----------------------------------------------------------------------------------------------- tło i cache

fn te_same_okna(a: &[Value], b: &[Value]) -> bool {
    if a.is_empty() {
        return false;
    }
    let id_z = |o: &Value| -> String { o.get("id").and_then(Value::as_str).unwrap_or("").to_owned() };
    let zbior_a: HashSet<String> = a.iter().map(id_z).collect();
    let zbior_b: HashSet<String> = b.iter().map(id_z).collect();
    if zbior_a != zbior_b {
        return false;
    }
    let mut drugie: HashMap<String, &Value> = HashMap::new();
    for o in b {
        drugie.insert(id_z(o), o);
    }
    for o in a {
        let id = id_z(o);
        let Some(p) = drugie.get(&id) else {
            return false;
        };
        let proc_a = float_prawdziwy(o.get("procent"));
        let proc_b = float_prawdziwy(p.get("procent"));
        if (proc_a - proc_b).abs() > 1.0 {
            return false;
        }
        match (reset_opcja(o.get("reset")), reset_opcja(p.get("reset"))) {
            (None, None) => {}
            (Some(x), Some(y)) if (x - y).abs() <= 120.0 => {}
            _ => return false,
        }
    }
    true
}

fn float_prawdziwy(v: Option<&Value>) -> f64 {
    match v {
        Some(w) if prawdziwa(w) => match w {
            Value::Number(n) => n.as_f64().unwrap_or(0.0),
            Value::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Value::String(s) => system::py_strip(s).parse::<f64>().unwrap_or(0.0),
            _ => 0.0,
        },
        _ => 0.0,
    }
}

fn reset_opcja(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Null) | None => None,
        Some(w) => liczba(w),
    }
}

fn ma_okna(d: &Value) -> bool {
    d.get("okna").is_some_and(prawdziwa)
}

fn mapa_planow(lista: &[Value]) -> Value {
    let mut mapa = Map::new();
    for d in lista {
        let plan = d.get("plan");
        if plan.is_some_and(prawdziwa) {
            let id = d.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
            mapa.insert(id, plan.cloned().unwrap_or(Value::Null));
        }
    }
    Value::Object(mapa)
}

#[derive(Default)]
struct StanLimity {
    wynik: Option<Value>,
    znane: [Vec<(Value, f64)>; 3],
    dodatkowe: Vec<Value>,
    trwa: Option<tokio::sync::watch::Receiver<()>>,
    kiedy: Option<Instant>,
    opcje: Option<Instant>,
    /// Ktoś czeka na stan prosto od dostawcy, a żaden ważny odczyt jeszcze go nie przyniósł.
    na_zywo: bool,
}

impl StanLimity {
    fn odpowiedz(&self) -> Value {
        let mut wynik = self.wynik.clone().unwrap_or_else(|| json!({}));
        if self.trwa.is_some() {
            wynik["odswieza"] = Value::Bool(true);
        }
        wynik
    }
}

struct Limity {
    home: PathBuf,
    zmiana: AtomicU64,
    stan: Mutex<StanLimity>,
    opcjonalne: Vec<fn() -> Vec<Value>>,
}

impl Limity {
    fn nowa(home: PathBuf) -> Self {
        Self {
            home,
            zmiana: AtomicU64::new(0),
            stan: Mutex::default(),
            opcjonalne: vec![z_groka, z_agy],
        }
    }

    fn po_zapisie(&self) {
        let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        self.zmiana.fetch_add(1, Ordering::SeqCst);
        // Trwający odczyt starego konta nie może ani wrócić na ekran, ani ruszyć drugi raz obok nowego.
        *stan = StanLimity {
            trwa: stan.trwa.take(),
            na_zywo: stan.na_zywo,
            ..StanLimity::default()
        };
    }

    fn omp_teraz(&self, na_zywo: bool) -> Vec<Value> {
        let Some(omp) = program_omp() else {
            return Vec::new();
        };
        if na_zywo {
            omp_usage(&omp, &["invalidate"]);
        }
        let Some(dane) = omp_usage(&omp, &["--json"]).and_then(|b| json_z_bom(&b)) else {
            return Vec::new();
        };
        let resety = limity_resety::zapisz(&limity_resety::plik(&self.home), &dane, || {
            omp_usage(&omp, &["--history", "--json", "--days", "7"]).and_then(|b| json_z_bom(&b))
        });
        let mut konta = z_raportow(&dane);
        let raporty = dane.get("reports").and_then(Value::as_array);
        let raporty = raporty.into_iter().flatten().filter(|r| r.is_object());
        for (konto, raport) in konta.iter_mut().zip(raporty) {
            let id = limity_resety::konto(raport.pointer("/metadata/email"));
            let dostawca = str_or_empty(raport.get("provider"));
            if let Some(r) = limity_resety::aktualny(&resety, &dostawca, &id, teraz_epoch()) {
                konto["reset_uzyty"] = json!({"kiedy": r["kiedy"], "okolo": r["okolo"]});
            }
        }
        konta
    }

    fn polacz(flota: Vec<Value>, omp: Vec<Value>) -> (Vec<Value>, Vec<Value>, Value, Value) {
        let ids: HashSet<String> = flota
            .iter()
            .filter_map(|d| d.get("id").and_then(Value::as_str).map(str::to_owned))
            .collect();
        let mut konta = flota.clone();
        let mut dostawcy: Vec<Value> = flota.iter().filter(|d| ma_okna(d)).cloned().collect();
        for d in &omp {
            let id = d.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
            if !ids.contains(&id) {
                konta.push(d.clone());
                if ma_okna(d) {
                    dostawcy.push(d.clone());
                }
            } else if ma_okna(d) {
                let Some(i) = flota
                    .iter()
                    .position(|k| k.get("id").and_then(Value::as_str).unwrap_or("") == id.as_str())
                else {
                    continue;
                };
                let okna_floty = flota[i]
                    .get("okna")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let okna_omp = d
                    .get("okna")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                if te_same_okna(okna_floty, okna_omp) {
                    let mut nowe = d.as_object().cloned().unwrap_or_default();
                    if let Some(fm) = flota[i].as_object() {
                        for (k, v) in fm {
                            if !v.is_null() {
                                if let Some(slot) = nowe.get_mut(k) {
                                    *slot = v.clone();
                                } else {
                                    nowe.insert(k.clone(), v.clone());
                                }
                            }
                        }
                    }
                    if [&flota[i], d].iter().any(|k| k.get("stan_z").is_none()) {
                        nowe.remove("stan_z"); // te same liczby potwierdził świeży odczyt drugiej drogi
                    }
                    konta[i] = Value::Object(nowe);
                    continue;
                }
                let mut hermes = flota[i].as_object().cloned().unwrap_or_default();
                let nazwa_h = format!("{} (Hermes)", hermes.get("nazwa").and_then(Value::as_str).unwrap_or(""));
                hermes.insert("nazwa".to_owned(), Value::String(nazwa_h));
                konta[i] = Value::Object(hermes);
                let mut omp_konto = d.as_object().cloned().unwrap_or_default();
                let nazwa_o = format!("{} (omp)", omp_konto.get("nazwa").and_then(Value::as_str).unwrap_or(""));
                omp_konto.insert("nazwa".to_owned(), Value::String(nazwa_o));
                konta.push(Value::Object(omp_konto));
            }
        }
        let mut plany = Map::new();
        plany.insert("hermes".to_owned(), mapa_planow(&flota));
        plany.insert("omp".to_owned(), mapa_planow(&omp));
        let mut paski = Map::new();
        paski.insert(
            "hermes".to_owned(),
            Value::Array(flota.iter().filter(|d| ma_okna(d)).cloned().collect()),
        );
        paski.insert(
            "omp".to_owned(),
            Value::Array(omp.iter().filter(|d| ma_okna(d)).cloned().collect()),
        );
        (dostawcy, konta, Value::Object(plany), Value::Object(paski))
    }

    fn pobierz(self: &Arc<Self>, swieze: bool, na_zywo: bool) -> Value {
        self.pobierz_z(swieze, na_zywo, |l, na_zywo| {
            (z_floty(&l.home.join("profiles").join("jarvo")), l.omp_teraz(na_zywo))
        })
    }

    // Żadne polecenie ani sieć pod blokadą. Wspólna rezerwacja dla wszystkich kart i obu poziomów
    // odświeżenia. Czas liczymy od końca pracy, także gdy dostawca odpowiada dłużej niż sam próg.
    fn pobierz_z(
        self: &Arc<Self>,
        swieze: bool,
        na_zywo: bool,
        odczyt: impl FnOnce(&Self, bool) -> (Vec<Value>, Vec<Value>) + Send + 'static,
    ) -> Value {
        let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        let ttl = if swieze || na_zywo { NA_ZYWO_S } else { CZAS_S };
        if stan.trwa.as_ref().is_some_and(|rx| rx.has_changed().is_err()) {
            stan.trwa = None;
        }
        if stan.trwa.is_some() {
            stan.na_zywo |= na_zywo;
            return stan.odpowiedz();
        }
        if stan.kiedy.is_some_and(|t| t.elapsed().as_secs_f64() < ttl) {
            return stan.odpowiedz();
        }
        stan.na_zywo |= na_zywo;
        let na_zywo = stan.na_zywo;
        let (tx, rx) = tokio::sync::watch::channel(());
        stan.trwa = Some(rx);
        let opcje = stan.opcje.is_none_or(|t| t.elapsed().as_secs_f64() >= OPCJE_S);
        let zmiana = self.zmiana.load(Ordering::SeqCst);
        let l = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            // Awaria odczytu nie może porzucić kanału bez wyniku i bez przerwy przed kolejną próbą.
            let (flota, omp) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| odczyt(&l, na_zywo))).unwrap_or_default();
            {
                let mut s = l.stan.lock().unwrap_or_else(|e| e.into_inner());
                if zmiana != l.zmiana.load(Ordering::SeqCst) {
                    s.trwa = None;
                    return;
                }
                s.na_zywo = false;
                let teraz = teraz_epoch();
                let flota = z_ostatnio_znanymi(&mut s.znane[0], flota, teraz);
                let omp = z_ostatnio_znanymi(&mut s.znane[1], omp, teraz);
                let (dostawcy, mut konta, plany, paski) = Self::polacz(flota, omp);
                konta.extend_from_slice(&s.dodatkowe);
                s.wynik = Some(json!({
                    "dostawcy": dostawcy, "konta": konta, "plany": plany, "paski": paski, "czas": teraz
                }));
                if !opcje || l.opcjonalne.is_empty() {
                    s.kiedy = Some(Instant::now());
                    s.trwa = None;
                    return;
                }
            }
            // Stopka dostaje już właściwe liczby. Cięższe źródła po kolei, nawet przy ?swieze=2.
            tx.send_replace(());
            let dodatkowe = l
                .opcjonalne
                .iter()
                .take_while(|_| zmiana == l.zmiana.load(Ordering::SeqCst)) // wynik starego konta i tak przepadnie
                .flat_map(|f| std::panic::catch_unwind(f).unwrap_or_default())
                .collect();
            let mut s = l.stan.lock().unwrap_or_else(|e| e.into_inner());
            s.trwa = None;
            if zmiana != l.zmiana.load(Ordering::SeqCst) {
                return;
            }
            let nowe = z_ostatnio_znanymi(&mut s.znane[2], dodatkowe, teraz_epoch());
            let stare = s.dodatkowe.len();
            if let Some(konta) = s.wynik.as_mut().and_then(|w| w["konta"].as_array_mut()) {
                konta.truncate(konta.len() - stare);
                konta.extend_from_slice(&nowe);
            }
            s.dodatkowe = nowe;
            s.na_zywo = false;
            s.kiedy = Some(Instant::now());
            s.opcje = s.kiedy;
        });
        stan.odpowiedz()
    }

    // Tylko oczekiwanie na wynik rozpoczętego odczytu. Zwykłe GET zawsze oddaje pamięć bez czekania.
    async fn czekaj(&self) -> Value {
        let trwa = self.stan.lock().unwrap_or_else(|e| e.into_inner()).trwa.clone();
        if let Some(mut rx) = trwa {
            let _ = tokio::time::timeout(Duration::from_secs(15), rx.changed()).await;
        }
        let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rx) = &mut stan.trwa {
            if rx.has_changed().is_err() {
                stan.trwa = None;
            } else {
                rx.borrow_and_update();
            }
        }
        stan.odpowiedz()
    }
}

type StanInstancji = Mutex<Option<(PathBuf, Arc<Limity>)>>;

static INSTANCJA: LazyLock<StanInstancji> = LazyLock::new(|| Mutex::new(None));

fn instancja(home: &Path) -> Arc<Limity> {
    let mut global = INSTANCJA.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((h, l)) = global.as_ref()
        && h.as_path() == home
    {
        return l.clone();
    }
    let limity = Arc::new(Limity::nowa(home.to_path_buf()));
    *global = Some((home.to_path_buf(), limity.clone()));
    limity
}

/// Czyści pamięć odczytów po zapisie klucza lub zmiany dostawcy (nie czeka na sieć).
pub(crate) fn po_zapisie() {
    let global = INSTANCJA.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, limity)) = global.as_ref() {
        limity.po_zapisie();
    }
}

/// Pamięć limitów panelu z gotowym wynikiem świeżego odczytu; oddaje to, co dostałby następny czytający.
#[cfg(test)]
pub(crate) fn z_wynikiem(home: &Path, wynik: Value) -> impl Fn() -> Value + use<> {
    let l = instancja(home);
    {
        let mut stan = l.stan.lock().unwrap();
        stan.wynik = Some(wynik);
        stan.kiedy = Some(Instant::now());
    }
    move || l.stan.lock().unwrap().odpowiedz()
}

/// `swieze=1`: po turze; `swieze=2`: od dostawcy. Oba żądania przestrzegają wspólnej przerwy.
fn swieze_z_zapytania(query: Option<&str>) -> (bool, bool) {
    let pary = url::form_urlencoded::parse(query.unwrap_or("").as_bytes());
    let wartosc = pary.into_iter().find(|(nazwa, _)| nazwa == "swieze").map(|(_, w)| w);
    let na_zywo = wartosc.as_deref() == Some("2");
    (na_zywo || wartosc.as_deref() == Some("1"), na_zywo)
}

async fn limity_planow(State(limity): State<Arc<Limity>>, request: Request) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let query = request.uri().query();
    let (swieze, na_zywo) = swieze_z_zapytania(query);
    let wynik = if query == Some("czekaj=1") {
        let d = limity.czekaj().await;
        if d.get("czas").is_none() && d.get("odswieza").is_none() {
            limity.pobierz(false, false)
        } else {
            d
        }
    } else {
        limity.pobierz(swieze, na_zywo)
    };
    crate::odpowiedz_json(200, &wynik)
}

pub(crate) fn router(home: PathBuf) -> Router {
    let limity = instancja(&home);
    Router::new().route("/limity", get(limity_planow)).with_state(limity)
}

#[cfg(test)]
mod testy {
    use super::*;

    fn bez_programow() -> Arc<Limity> {
        let mut l = Limity::nowa(PathBuf::new());
        l.opcjonalne.clear();
        Arc::new(l)
    }

    #[tokio::test]
    async fn panika_jednego_zrodla_nie_blokuje_pozostalych_ani_nie_ponawia_odczytu() {
        let mut l = Limity::nowa(PathBuf::new());
        l.opcjonalne = vec![|| panic!("Grok"), || vec![json!({"id":"agy"})]];
        let l = Arc::new(l);
        l.pobierz_z(false, false, |_, _| panic!("odczyt główny"));
        let mut wynik = l.czekaj().await;
        if wynik.get("odswieza").is_some() {
            wynik = l.czekaj().await;
        }
        assert_eq!(wynik["konta"], json!([{"id":"agy"}]));
        assert_eq!(l.pobierz_z(true, true, |_, _| panic!("ponowienie")), wynik);
    }

    #[tokio::test]
    async fn zmiana_konta_lub_klucza_nie_przywraca_starych_limitow() {
        let konto = |kto: &str| json!({"id":"anthropic","konto":kto,"okna":[{"id":"5h","procent":27}]});
        for nowe in [vec![konto("b")], vec![]] {
            for w_trakcie in [false, true] {
                let l = bez_programow();
                l.pobierz_z(false, false, move |l, _| {
                    if w_trakcie {
                        l.po_zapisie();
                    }
                    (vec![], vec![konto("a")])
                });
                let stare = l.czekaj().await;
                if w_trakcie {
                    assert_eq!(stare, json!({}));
                } else {
                    assert_eq!(stare["paski"]["omp"], json!([konto("a")]));
                    l.po_zapisie();
                }
                assert_eq!(l.czekaj().await, json!({}));
                let po_zmianie = nowe.clone();
                l.pobierz_z(true, true, move |_, _| (vec![], po_zmianie));
                let wynik = l.czekaj().await;
                assert_eq!(wynik["paski"]["omp"], json!(nowe));
                assert_eq!(wynik["konta"], json!(nowe));
            }
        }
    }

    #[tokio::test]
    async fn swieze_od_dostawcy_przetrwa_zmiane_konta_w_trakcie_odczytu() {
        let l = bez_programow();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        l.pobierz_z(false, false, move |_, _| {
            rx.recv().unwrap();
            (vec![], vec![])
        });
        l.po_zapisie();
        assert_eq!(
            l.pobierz_z(true, true, |_, _| panic!("drugi odczyt obok")),
            json!({"odswieza": true})
        );
        tx.send(()).unwrap();
        assert_eq!(l.czekaj().await, json!({}));
        // `czekaj=1` rusza zwykły odczyt, a ten ma dokończyć prośbę `swieze=2`; następny jest już zwykły
        for od_dostawcy in [true, false] {
            l.stan.lock().unwrap().kiedy = None;
            l.pobierz_z(false, false, |_, na_zywo| (vec![json!({"id": na_zywo})], vec![]));
            assert_eq!(l.czekaj().await["konta"], json!([{"id": od_dostawcy}]));
        }
    }

    #[tokio::test]
    async fn po_zmianie_konta_nie_ruszaja_nastepne_zrodla_starego_odczytu() {
        static L: std::sync::OnceLock<Arc<Limity>> = std::sync::OnceLock::new();
        static NASTEPNE: AtomicU64 = AtomicU64::new(0);
        let mut l = Limity::nowa(PathBuf::new());
        l.opcjonalne = vec![
            || {
                L.get().unwrap().po_zapisie();
                vec![]
            },
            || {
                NASTEPNE.fetch_add(1, Ordering::SeqCst);
                vec![]
            },
        ];
        let l = L.get_or_init(|| Arc::new(l));
        l.pobierz_z(false, false, |_, _| (vec![], vec![]));
        while l.czekaj().await.get("odswieza").is_some() {}
        assert_eq!(NASTEPNE.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn otwieranie_limitow_nie_czeka_i_nie_dubluje_programow() {
        let l = bez_programow();
        let (tx, rx) = std::sync::mpsc::channel();
        let odczyty = Arc::new(AtomicU64::new(0));
        let licznik = Arc::clone(&odczyty);
        l.pobierz_z(false, false, move |_, _| {
            licznik.fetch_add(1, Ordering::SeqCst);
            rx.recv().unwrap();
            (vec![json!({"id":"konto"})], vec![])
        });
        for _ in 0..5 {
            let licznik = Arc::clone(&odczyty);
            let d = l.pobierz_z(true, true, move |_, _| {
                licznik.fetch_add(1, Ordering::SeqCst);
                (vec![], vec![])
            });
            assert_eq!(d["odswieza"], true);
        }
        tx.send(()).unwrap();
        let wynik = l.czekaj().await;
        assert_eq!(wynik["konta"], json!([{"id":"konto"}]));
        for _ in 0..5 {
            assert_eq!(l.pobierz_z(true, true, |_, _| panic!("drugi odczyt")), wynik);
        }
        assert_eq!(odczyty.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn konto_ktorego_dostawca_chwilowo_nie_oddal_zostaje_z_ostatnim_stanem() {
        let konto = |id: &str, kto: &str, p: f64, reset: f64| json!({"id": id, "konto": kto, "okna": [{"id": "5h", "procent": p, "reset": reset}]});
        let mut znane = Vec::new();
        let pierwsze = z_ostatnio_znanymi(
            &mut znane,
            vec![
                konto("anthropic", "a", 27.0, 5000.0),
                konto("anthropic", "b", 60.0, 1040.0),
                konto("openai-codex", "", 1.0, 9000.0),
            ],
            1000.0,
        );
        assert_eq!(pierwsze.len(), 3);
        // odpytanie Claude padło: raport bez obu kont; wraca ostatni stan konta „a”, a okno konta „b” już się odnowiło
        // (reset 1040 < teraz 1050), więc jego stara liczba nie wraca
        let drugie = z_ostatnio_znanymi(&mut znane, vec![konto("openai-codex", "", 2.0, 9000.0)], 1050.0);
        assert_eq!(drugie.len(), 2);
        assert_eq!(drugie[0]["okna"][0]["procent"], 2.0);
        assert_eq!(
            (drugie[1]["id"].as_str(), drugie[1]["konto"].as_str()),
            (Some("anthropic"), Some("a"))
        );
        assert_eq!(drugie[1]["okna"][0]["procent"], 27.0);
        // raport z kontem bez okien: wpis dostaje ostatnie znane okna, bez podwójnego wiersza
        let puste = z_ostatnio_znanymi(
            &mut znane,
            vec![json!({"id": "anthropic", "konto": "a", "okna": []})],
            1080.0,
        );
        assert_eq!(puste.iter().filter(|k| k["id"] == "anthropic").count(), 1);
        assert_eq!(
            puste.iter().find(|k| k["id"] == "anthropic").unwrap()["okna"][0]["procent"],
            27.0
        );
        // konto wróciło: nowy stan, bez podwójnego wpisu
        let trzecie = z_ostatnio_znanymi(&mut znane, vec![konto("anthropic", "a", 30.0, 5000.0)], 1100.0);
        assert_eq!(trzecie.iter().filter(|k| k["id"] == "anthropic").count(), 1);
        assert_eq!(trzecie[0]["okna"][0]["procent"], 30.0);
        // po kwadransie bez odpowiedzi stary stan znika (liczony od ostatniego udanego odczytu, nie od podtrzymania)
        let potem = z_ostatnio_znanymi(&mut znane, Vec::new(), 1100.0 + ZNANE_S - 1.0);
        assert_eq!(potem.iter().filter(|k| k["id"] == "anthropic").count(), 1);
        let pozniej = z_ostatnio_znanymi(&mut znane, Vec::new(), 1100.0 + ZNANE_S + 1.0);
        assert!(pozniej.is_empty());
    }

    #[test]
    fn blad_dostawcy_zostaje_przy_ostatnich_liczbach_z_godzina_ich_odczytu() {
        let mut znane = Vec::new();
        let udane =
            json!({"id": "commandcode", "plan": "GOAT", "okna": [{"id": "5h", "procent": 20.0, "reset": 9000.0}]});
        let swieze = z_ostatnio_znanymi(&mut znane, vec![udane.clone()], 1000.0);
        assert_eq!(swieze, std::slice::from_ref(&udane));
        for (teraz, blad) in [(1180.0, "HTTP 401"), (1300.0, "HTTP 503")] {
            let awaria = json!({"id": "commandcode", "plan": null, "okna": [], "blad_odczytu": blad});
            let k = z_ostatnio_znanymi(&mut znane, vec![awaria], teraz);
            assert_eq!(k.len(), 1);
            assert_eq!(k[0]["okna"], udane["okna"]);
            assert_eq!((&k[0]["blad_odczytu"], &k[0]["stan_z"]), (&json!(blad), &json!(1000.0)));
        }
        assert_eq!(z_ostatnio_znanymi(&mut znane, vec![udane.clone()], 1400.0), [udane]);
    }

    #[cfg(unix)]
    #[test]
    fn miesiac_z_nazwy_bez_liter() {
        for (i, m) in MIESIACE.iter().enumerate() {
            assert_eq!(miesiac(m), Some(i as u32 + 1), "{m}");
            assert_eq!(miesiac(&m.to_uppercase()[..3]), Some(i as u32 + 1), "{m}");
        }
        for (slowo, numer) in [
            ("ecember", Some(12)),
            ("Janary", Some(1)),
            ("member", Some(11)),
            ("peber", Some(11)),
            ("coe", None),
            ("xyz", None),
        ] {
            assert_eq!(miesiac(slowo), numer, "{slowo}");
        }
    }
}
