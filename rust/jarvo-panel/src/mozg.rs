//! Mózg floty z aplikacji Jarvo (`hq/plugin/mozg.py` i trasy z `hq/plugin/trasy_aplikacji.py`):
//! `GET /app/klucz`, `POST /app/klucz`, `GET /app/mozg/narzedzia`, `POST /app/mozg/cli` i
//! `POST /app/mozg/chatgpt` bez prefiksu wtyczki. Rodzic dokłada prefiks, klucz panelu i globalny CSRF zapisu.
//! `home` to korzeń `HERMES_HOME`; katalog Jarva z `JARVO_DATA_DIR`. Wszystko poza rejestrem Hermesa,
//! próbą ACP i statusem logowania Hermesa jest liczone w Ruście.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::Local;
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona};
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::fundament::skrot;
use jarvo_rdzen::fundament::tekst as ftekst;
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::otoczenie::Proces;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::sciezki;
use jarvo_rdzen::srodowisko;
use jarvo_rdzen::system;
use regex::Regex;
use serde_json::{Map, Value, json};
use serde_yaml::Value as Yaml;
use sha2::{Digest, Sha256};
use tokio::task::spawn_blocking;

const NARZEDZIA_S: f64 = 300.0;
const BRAMA_MLODA_S: f64 = 120.0;
const BRAMA_PO_OK_S: f64 = 60.0;
const HISTORIA_WATKI: i64 = 5;
const HISTORIA_DNI: f64 = 7.0;
const HISTORIA_CACHE_S: f64 = 600.0;
const IMIE_MAKS: usize = 40;
const CHATGPT: &str = "openai-codex";
const POWOD_MOZGU: &str = "mózg podłączony";
const RUTYNY_DOMYSLNE: [&str; 4] = [
    "jarvo-patrol",
    "jarvo-daily-brief",
    "jarvo-weekly-review",
    "jarvo-knowledge-freshness",
];
const ZLY_TYP_PL: &str = "Treść musi być w JSON.";
const ZLY_TYP_EN: &str = "The body must be JSON.";
const ZA_DUZE_PL: &str = "Za duża wiadomość: wyślij mniejsze albo mniej obrazów.";
const ZA_DUZE_EN: &str = "The message is too large: send smaller or fewer images.";
const BEGIN_KLUCZE: &str =
    "# >>> Jarvo: klucze wspólne z głównego .env (zarządzane automatycznie, nie edytuj tego bloku)";
const END_KLUCZE: &str = "# <<< Jarvo: klucze wspólne";
const NEVER_SHARED: [&str; 3] = [
    "API_SERVER_KEY",
    "HERMES_DASHBOARD_BASIC_AUTH_PASSWORD",
    "SUDO_PASSWORD",
];
const FALLBACK_SUFFIXES: [&str; 6] = [
    "_API_KEY",
    "_API_TOKEN",
    "_BASE_URL",
    "_API_URL",
    "_ACCESS_KEY",
    "_SECRET_KEY",
];
const PRZEDROSTKI: [(&str, &str); 10] = [
    ("sk-or-", "openrouter"),
    ("sk-ant-", "anthropic"),
    ("sk-kimi-", "kimi-coding"),
    ("github_pat_", "copilot"),
    ("gho_", "copilot"),
    ("nvapi-", "nvidia"),
    ("AIza", "gemini"),
    ("xai-", "xai"),
    ("hf_", "huggingface"),
    ("sk-", "openai-api"),
];
const KLUCZE_DOSTAWCOW: [(&str, &[&str]); 8] = [
    ("openrouter", &["OPENROUTER_API_KEY"]),
    ("commandcode", &["COMMANDCODE_API_KEY"]),
    ("commandcode-anthropic", &["COMMANDCODE_API_KEY"]),
    ("anthropic", &["ANTHROPIC_API_KEY", "ANTHROPIC_TOKEN"]),
    ("openai", &["OPENAI_API_KEY"]),
    ("gemini", &["GEMINI_API_KEY", "GOOGLE_API_KEY"]),
    ("deepseek", &["DEEPSEEK_API_KEY"]),
    ("xai", &["XAI_API_KEY"]),
];
const OAUTH_ZNANI: [&str; 7] = [
    "openai-codex",
    "nous",
    "xai-oauth",
    "qwen-oauth",
    "google-gemini-cli",
    "copilot",
    "spotify",
];

static ID_RUTYNY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*-\s*id:\s*["']?([A-Za-z0-9_.-]+)"#).expect("wzór id rutyny")
});
static BEZ_TOKENU_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\d{5,16}:[A-Za-z0-9_-]{30,64}").expect("wzór tokenu w komunikacie")
});
static BRAMA_OK_AT: Mutex<Option<f64>> = Mutex::new(None);
static HISTORIA_CACHE: Mutex<Option<(f64, bool)>> = Mutex::new(None);

#[derive(Debug, Default)]
struct NarzedziaStan {
    lista: Vec<Value>,
    gotowe: bool,
    at: Option<Instant>,
    trwa: bool,
    ponow: bool,
}

#[derive(Clone, Debug)]
struct Stan {
    home: Arc<PathBuf>,
    jarvo_dir: Arc<PathBuf>,
    fleet: Arc<PathBuf>,
    stan_wyboru: Arc<PathBuf>,
    api_base: Arc<String>,
    build_json: Option<PathBuf>,
    katalog: Arc<Mutex<Option<Vec<Value>>>>,
    zamek_mozgu: Arc<tokio::sync::Mutex<()>>,
    narzedzia: Arc<Mutex<NarzedziaStan>>,
}

#[derive(Debug)]
enum BladOperacji {
    Mozg(&'static str),
    Wewnetrzny,
}

#[derive(Debug)]
enum BladPrzelaczenia {
    Mozg(&'static str),
    Inny,
}

#[derive(Debug)]
struct WynikPodlaczenia {
    dostawca: Value,
    nazwa: Value,
    profile: Value,
}

#[derive(Debug)]
struct KluczDane {
    klucz: String,
    dostawca: String,
}

#[derive(Debug)]
struct CliDane {
    dostawca: String,
}

#[derive(Debug)]
struct Sprawdzenie {
    url: String,
    naglowki: Vec<(String, String)>,
}

#[derive(Debug)]
struct PrzygotowanieKlucza {
    flota: Value,
    d: Value,
    zestaw: Value,
    sprawdzenie: Sprawdzenie,
    klucz: String,
}

#[derive(Debug)]
struct KluczDoZapisu {
    home: PathBuf,
    stan_wyboru: PathBuf,
    build_json: Option<PathBuf>,
    flota: Value,
    d: Value,
    zestaw: Value,
    klucz: String,
}

#[derive(Debug)]
struct StatusHermesa {
    sposob: String,
    polaczony: bool,
    zmienne: Vec<String>,
}

#[derive(Debug)]
struct WpisRutyny {
    id: String,
    jest: bool,
    wlaczona: bool,
    biegla: bool,
}

pub(crate) fn router(home: PathBuf, _hub: crate::strumien::Hub) -> axum::Router {
    let home = system::pathlib(home.as_os_str());
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let fleet = system::pathlib(
        home.join("plugins")
            .join("jarvo-hq")
            .join("dashboard")
            .join("fleet.json")
            .as_os_str(),
    );
    let stan_wyboru = system::pathlib(jarvo_dir.join("state").join("dostawca-modeli.json").as_os_str());
    let build_json = std::env::var("JARVO_BUILD_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|d| system::pathlib(Path::new(d.as_str()).join("BUILD.json").as_os_str()));
    let stan = Stan {
        home: Arc::new(home),
        jarvo_dir: Arc::new(jarvo_dir),
        fleet: Arc::new(fleet),
        stan_wyboru: Arc::new(stan_wyboru),
        api_base: Arc::new(api_base_z_otoczenia()),
        build_json,
        katalog: Arc::new(Mutex::new(None)),
        zamek_mozgu: Arc::new(tokio::sync::Mutex::new(())),
        narzedzia: Arc::new(Mutex::new(NarzedziaStan::default())),
    };
    Router::new()
        .route("/app/klucz", get(klucz_dostawcy).post(klucz))
        .route("/app/mozg/narzedzia", get(mozg_narzedzia))
        .route("/app/mozg/cli", post(mozg_cli))
        .route("/app/mozg/chatgpt", post(chatgpt))
        .with_state(stan)
}

// ------------------------------------------------------------------------------------------- trasy

async fn klucz_dostawcy(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    let wynik = spawn_blocking(move || zbuduj_klucz_dostawcy(&stan)).await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        _ => blad_wewnetrzny(),
    }
}

async fn klucz(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let dane = match czytaj_cialo(&czesci.headers, cialo, 2048).await {
        Ok(v) => v,
        Err(odp) => return odp,
    };
    let dane = match waliduj_klucz(&dane) {
        Ok(d) => d,
        Err(pole) => return blad_zle_dane(&pole),
    };
    let stan2 = stan.clone();
    let kat = match spawn_blocking(move || katalog(&stan2)).await {
        Ok(Ok(k)) => k,
        _ => return blad_wewnetrzny(),
    };
    let dostawca_strip = system::py_strip(&dane.dostawca).to_owned();
    let wybor = if !dostawca_strip.is_empty() {
        Some(dostawca_strip.clone())
    } else {
        match rozpoznaj(&dane.klucz, &kat) {
            Ok(p) => p,
            Err(()) => return blad_wewnetrzny(),
        }
    };
    let d_route = match znajdz(&kat, wybor.as_deref()) {
        Ok(d) => d,
        Err(()) => return blad_wewnetrzny(),
    };
    let nazwa_err = match d_route {
        Some(d) => {
            let Some(v) = d.as_object().and_then(|m| m.get("nazwa")) else {
                return blad_wewnetrzny();
            };
            if prawdziwa(v) {
                tekst_pythona(v)
            } else {
                String::new()
            }
        }
        None => String::new(),
    };
    let zamek = stan.zamek_mozgu.lock().await;
    let dostawca_opt = if dostawca_strip.is_empty() {
        None
    } else {
        Some(dostawca_strip)
    };
    let klucz_raw = dane.klucz;
    let stan2 = stan.clone();
    let przygotowanie =
        spawn_blocking(move || przygotuj_klucz(&stan2, &kat, &klucz_raw, dostawca_opt.as_deref())).await;
    let przygotowanie = match przygotowanie {
        Ok(Ok(p)) => p,
        Ok(Err(BladOperacji::Mozg(kod))) => {
            drop(zamek);
            return blad_mozgu(kod, &nazwa_err);
        }
        _ => {
            drop(zamek);
            return blad_wewnetrzny();
        }
    };
    let wynik_http = sprawdz_http(&przygotowanie.sprawdzenie.url, &przygotowanie.sprawdzenie.naglowki).await;
    if wynik_http == "zly" {
        drop(zamek);
        return blad_mozgu("klucz_odrzucony", &nazwa_err);
    }
    if wynik_http != "ok" {
        drop(zamek);
        return blad_mozgu("brak_polaczenia", &nazwa_err);
    }
    let do_zapisu = KluczDoZapisu {
        home: (*stan.home).clone(),
        stan_wyboru: (*stan.stan_wyboru).clone(),
        build_json: stan.build_json.clone(),
        flota: przygotowanie.flota,
        d: przygotowanie.d,
        zestaw: przygotowanie.zestaw,
        klucz: przygotowanie.klucz,
    };
    let wynik = spawn_blocking(move || finalizuj_klucz(&do_zapisu)).await;
    drop(zamek);
    match wynik {
        Ok(Ok(w)) => po_podlaczeniu(&stan, w).await,
        Ok(Err(BladOperacji::Mozg(kod))) => blad_mozgu(kod, &nazwa_err),
        _ => blad_wewnetrzny(),
    }
}

async fn mozg_narzedzia(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    uruchom_proby_narzedzi(&stan, false);
    let stan_n = stan.narzedzia.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = Map::new();
    out.insert("narzedzia".to_owned(), Value::Array(stan_n.lista.clone()));
    out.insert("sprawdzam".to_owned(), Value::Bool(!stan_n.gotowe));
    crate::odpowiedz_json(200, &Value::Object(out))
}

async fn mozg_cli(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let dane = match czytaj_cialo(&czesci.headers, cialo, 256).await {
        Ok(v) => v,
        Err(odp) => return odp,
    };
    let dane = match waliduj_cli(&dane) {
        Ok(d) => d,
        Err(pole) => return blad_zle_dane(&pole),
    };
    let narzedzia = match spawn_blocking(pobierz_narzedzia).await {
        Ok(Ok(v)) => v,
        _ => return blad_wewnetrzny(),
    };
    let mut nazwa_err = String::new();
    for n in &narzedzia {
        let Some(obj) = n.as_object() else {
            return blad_wewnetrzny();
        };
        let Some(id) = obj.get("id") else {
            return blad_wewnetrzny();
        };
        if id == &Value::String(dane.dostawca.clone()) {
            let Some(v) = obj.get("nazwa") else {
                return blad_wewnetrzny();
            };
            if prawdziwa(v) {
                nazwa_err = tekst_pythona(v);
            }
            break;
        }
    }
    let zamek = stan.zamek_mozgu.lock().await;
    let pid = dane.dostawca;
    let stan2 = stan.clone();
    let wynik = spawn_blocking(move || podlacz_cli_operacja(&stan2, &pid, &narzedzia)).await;
    drop(zamek);
    uruchom_proby_narzedzi(&stan, true);
    match wynik {
        Ok(Ok(w)) => po_podlaczeniu(&stan, w).await,
        Ok(Err(BladOperacji::Mozg(kod))) => blad_mozgu(kod, &nazwa_err),
        _ => blad_wewnetrzny(),
    }
}

async fn chatgpt(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let dane = match czytaj_cialo(&czesci.headers, cialo, 256).await {
        Ok(v) => v,
        Err(odp) => return odp,
    };
    if let Err(pole) = waliduj_pusty_model(&dane) {
        return blad_zle_dane(&pole);
    }
    let home = (*stan.home).clone();
    let zalogowany = spawn_blocking(move || status_czatgpt(&home)).await.unwrap_or(false);
    if !zalogowany {
        return crate::blad(
            409,
            "brak_logowania",
            "Najpierw zaloguj się kontem ChatGPT.",
            "Sign in with your ChatGPT account first.",
        );
    }
    let zamek = stan.zamek_mozgu.lock().await;
    let stan2 = stan.clone();
    let wynik = spawn_blocking(move || podlacz_chatgpt_operacja(&stan2)).await;
    drop(zamek);
    match wynik {
        Ok(Ok(w)) => po_podlaczeniu(&stan, w).await,
        Ok(Err(BladOperacji::Mozg(kod))) => blad_mozgu(kod, "ChatGPT"),
        _ => blad_wewnetrzny(),
    }
}

async fn po_podlaczeniu(stan: &Stan, wynik: WynikPodlaczenia) -> Response {
    let stan2 = stan.clone();
    let gotowosc = match spawn_blocking(move || {
        let _ = wlacz_po_mozgu();
        gotowosc_calosc(&stan2)
    })
    .await
    {
        Ok(g) => g,
        Err(_) => return blad_wewnetrzny(),
    };
    let mut out = Map::new();
    out.insert("dostawca".to_owned(), wynik.dostawca);
    out.insert("nazwa".to_owned(), wynik.nazwa);
    out.insert("gotowosc".to_owned(), gotowosc);
    crate::odpowiedz_json(200, &Value::Object(out))
}

// ------------------------------------------------------------------------------------------- mózg: logika

fn zbuduj_klucz_dostawcy(stan: &Stan) -> Result<Value, ()> {
    let flota = czytaj_flote(stan.fleet.as_path()).map_err(|_| ())?;
    let modele = modele_flota(&flota)?;
    let domyslny = modele.and_then(|m| m.get("domyslny")).cloned();
    let kat = katalog(stan)?;
    let mut dostawcy: Vec<Value> = Vec::new();
    let mut znane: HashSet<String> = HashSet::new();
    for d in &kat {
        let obj = d.as_object().ok_or(())?;
        if zestaw_dla(&flota, d)?.is_none() {
            continue;
        }
        let id = obj.get("id").ok_or(())?.clone();
        let nazwa = obj.get("nazwa").ok_or(())?.clone();
        let rejestracja = match obj.get("rejestracja") {
            Some(v) if prawdziwa(v) => v.clone(),
            _ => Value::String(String::new()),
        };
        let mut wpis = Map::new();
        wpis.insert("id".to_owned(), id.clone());
        wpis.insert("nazwa".to_owned(), nazwa);
        wpis.insert("rejestracja".to_owned(), rejestracja);
        if let Value::String(s) = &id {
            znane.insert(s.clone());
        }
        dostawcy.push(Value::Object(wpis));
    }
    dostawcy.sort_by_key(|d| {
        let id = d.as_object().and_then(|m| m.get("id"));
        let pasuje = match (id, domyslny.as_ref()) {
            (Some(Value::String(s)), Some(Value::String(d))) => s == d,
            (Some(a), Some(b)) => a == b,
            _ => false,
        };
        !pasuje
    });
    let mut przedrostki = Vec::new();
    for (p, i) in PRZEDROSTKI {
        if znane.contains(i) {
            przedrostki.push(Value::Array(vec![
                Value::String(p.to_owned()),
                Value::String(i.to_owned()),
            ]));
        }
    }
    let mut out = Map::new();
    out.insert("dostawcy".to_owned(), Value::Array(dostawcy));
    out.insert("przedrostki".to_owned(), Value::Array(przedrostki));
    Ok(Value::Object(out))
}

/// Brak modułu Hermesa albo pomocnik bez nowej operacji: jak ImportError w `mozg.py`.
fn brak_hermesa(blad: &str) -> bool {
    matches!(blad, "ModuleNotFoundError" | "ImportError" | "ValueError")
}

fn katalog(stan: &Stan) -> Result<Vec<Value>, ()> {
    {
        let cache = stan.katalog.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(lista) = cache.as_ref() {
            return Ok(lista.clone());
        }
    }
    let wynik = match crate::hermes::wywolaj("mozg_katalog", json!({})) {
        Ok(Value::Array(a)) if !a.is_empty() => Ok(a),
        Ok(Value::Array(_)) => Ok(zapas()),
        Ok(_) => Err(()),
        Err(e) if brak_hermesa(&e) => Ok(zapas()),
        Err(_) => Err(()),
    };
    if let Ok(lista) = &wynik {
        let mut cache = stan.katalog.lock().unwrap_or_else(|e| e.into_inner());
        *cache = Some(lista.clone());
    }
    wynik
}

fn zapas() -> Vec<Value> {
    fn wpis(id: &str, nazwa: &str, zmienna: &str, url: &str, modele_url: &str) -> Value {
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String(id.to_owned()));
        m.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
        m.insert("zmienna".to_owned(), Value::String(zmienna.to_owned()));
        m.insert("url".to_owned(), Value::String(url.to_owned()));
        m.insert("modele_url".to_owned(), Value::String(modele_url.to_owned()));
        m.insert("domyslny".to_owned(), Value::String(String::new()));
        m.insert("rejestracja".to_owned(), Value::String(String::new()));
        Value::Object(m)
    }
    vec![
        wpis(
            "anthropic",
            "Anthropic",
            "ANTHROPIC_API_KEY",
            "https://api.anthropic.com",
            "https://api.anthropic.com/v1/models",
        ),
        wpis(
            "openai-api",
            "OpenAI",
            "OPENAI_API_KEY",
            "https://api.openai.com/v1",
            "https://api.openai.com/v1/models",
        ),
        wpis(
            "openrouter",
            "OpenRouter",
            "OPENROUTER_API_KEY",
            "https://openrouter.ai/api/v1",
            "https://openrouter.ai/api/v1/models",
        ),
    ]
}

fn czytaj_flote(sciezka: &Path) -> Result<Value, BladOperacji> {
    let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 1)
        .map_err(|_| BladOperacji::Wewnetrzny)?;
    serde_json::from_str::<Value>(&tekst).map_err(|_| BladOperacji::Wewnetrzny)
}

fn modele_flota(flota: &Value) -> Result<Option<&Map<String, Value>>, ()> {
    let mapa = flota.as_object().ok_or(())?;
    match mapa.get("modele") {
        None => Ok(None),
        Some(v) if !prawdziwa(v) => Ok(None),
        Some(Value::Object(m)) => Ok(Some(m)),
        Some(_) => Err(()),
    }
}

fn zestawy_flota(modele: Option<&Map<String, Value>>) -> Result<Option<&Map<String, Value>>, ()> {
    let Some(m) = modele else {
        return Ok(None);
    };
    match m.get("zestawy") {
        None => Ok(None),
        Some(v) if !prawdziwa(v) => Ok(None),
        Some(Value::Object(obj)) => Ok(Some(obj)),
        Some(_) => Err(()),
    }
}

fn zapasowe_flota(modele: Option<&Map<String, Value>>) -> Result<Option<&Map<String, Value>>, ()> {
    let Some(m) = modele else {
        return Ok(None);
    };
    match m.get("zapasowe") {
        None => Ok(None),
        Some(v) if !prawdziwa(v) => Ok(None),
        Some(Value::Object(obj)) => Ok(Some(obj)),
        Some(_) => Err(()),
    }
}

fn zestaw_dla(flota: &Value, d: &Value) -> Result<Option<Value>, ()> {
    let obj = d.as_object().ok_or(())?;
    let id = obj.get("id").ok_or(())?;
    let modele = modele_flota(flota)?;
    let zestawy = zestawy_flota(modele)?;
    if matches!(id, Value::Array(_)) || matches!(id, Value::Object(_)) {
        return Err(());
    }
    let z = match (zestawy, id) {
        (Some(m), Value::String(s)) => m.get(s),
        _ => None,
    };
    if let Some(Value::Object(m)) = z
        && !m.is_empty()
    {
        return Ok(Some(Value::Object(m.clone())));
    }
    match obj.get("domyslny") {
        Some(v) if prawdziwa(v) => {
            let mut m = Map::new();
            m.insert("frontier".to_owned(), v.clone());
            m.insert("strong".to_owned(), v.clone());
            m.insert("fast".to_owned(), v.clone());
            Ok(Some(Value::Object(m)))
        }
        _ => Ok(None),
    }
}

fn znajdz(kat: &[Value], pid: Option<&str>) -> Result<Option<Value>, ()> {
    for d in kat {
        let obj = d.as_object().ok_or(())?;
        let id = obj.get("id").ok_or(())?;
        if let Some(pid) = pid
            && id == &Value::String(pid.to_owned())
        {
            return Ok(Some(d.clone()));
        }
    }
    Ok(None)
}

fn pasuje_klucz(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    let n = s.chars().count();
    (16..=300).contains(&n)
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

fn pasuje_id(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    let mut it = s.chars();
    let Some(first) = it.next() else {
        return false;
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    let mut n = 1usize;
    for c in it {
        if !(c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-')) {
            return false;
        }
        n += 1;
        if n > 64 {
            return false;
        }
    }
    true
}

fn rozpoznaj(klucz: &str, kat: &[Value]) -> Result<Option<String>, ()> {
    let k = system::py_strip(klucz);
    if !pasuje_klucz(k) {
        return Ok(None);
    }
    for (p, pid) in PRZEDROSTKI {
        if k.starts_with(p) && znajdz(kat, Some(pid))?.is_some() {
            return Ok(Some(pid.to_owned()));
        }
    }
    Ok(None)
}

fn przygotuj_klucz(
    stan: &Stan,
    kat: &[Value],
    klucz_raw: &str,
    dostawca: Option<&str>,
) -> Result<PrzygotowanieKlucza, BladOperacji> {
    let flota = czytaj_flote(stan.fleet.as_path())?;
    let klucz = system::py_strip(klucz_raw).to_owned();
    if !pasuje_klucz(&klucz) {
        return Err(BladOperacji::Mozg("nieznany_klucz"));
    }
    let dostawca = dostawca.filter(|s| !s.is_empty());
    let d = if let Some(dost) = dostawca {
        if pasuje_id(dost) {
            znajdz(kat, Some(dost)).map_err(|()| BladOperacji::Wewnetrzny)?
        } else {
            None
        }
    } else {
        let pid = rozpoznaj(&klucz, kat).map_err(|()| BladOperacji::Wewnetrzny)?;
        znajdz(kat, pid.as_deref()).map_err(|()| BladOperacji::Wewnetrzny)?
    };
    let Some(d) = d else {
        return Err(BladOperacji::Mozg(if dostawca.is_some() {
            "nieznany_dostawca"
        } else {
            "nieznany_klucz"
        }));
    };
    let zestaw = zestaw_dla(&flota, &d).map_err(|()| BladOperacji::Wewnetrzny)?;
    let Some(zestaw) = zestaw else {
        return Err(BladOperacji::Mozg("brak_zestawu"));
    };
    let sprawdzenie = sprawdzenie_klucza(&d, &klucz).map_err(|()| BladOperacji::Wewnetrzny)?;
    Ok(PrzygotowanieKlucza {
        flota,
        d,
        zestaw,
        sprawdzenie,
        klucz,
    })
}

fn konto_url(id: &str) -> Option<&'static str> {
    match id {
        "openrouter" => Some("https://openrouter.ai/api/v1/key"),
        "commandcode" | "commandcode-anthropic" => {
            Some("https://api.commandcode.ai/alpha/billing/credits")
        }
        "copilot" => Some("https://api.github.com/user"),
        _ => None,
    }
}

fn sprawdzenie_klucza(d: &Value, klucz: &str) -> Result<Sprawdzenie, ()> {
    let obj = d.as_object().ok_or(())?;
    let id = obj.get("id").and_then(Value::as_str).ok_or(())?;
    let mut url = obj
        .get("modele_url")
        .and_then(Value::as_str)
        .ok_or(())?
        .to_owned();
    let mut naglowki: Vec<(String, String)> = Vec::new();
    if id == "anthropic" {
        url = "https://api.anthropic.com/v1/models".to_owned();
        naglowki.push(("x-api-key".to_owned(), klucz.to_owned()));
        naglowki.push(("anthropic-version".to_owned(), "2023-06-01".to_owned()));
    } else if let Some(konto) = konto_url(id) {
        url = konto.to_owned();
        naglowki.push(("Authorization".to_owned(), format!("Bearer {klucz}")));
    } else if url.contains("generativelanguage.googleapis.com") {
        url = format!("{url}?pageSize=1");
        naglowki.push(("x-goog-api-key".to_owned(), klucz.to_owned()));
    } else if id == "kimi-coding" && klucz.starts_with("sk-kimi-") {
        url = "https://api.kimi.com/coding/v1/models".to_owned();
        naglowki.push(("Authorization".to_owned(), format!("Bearer {klucz}")));
        naglowki.push(("User-Agent".to_owned(), "claude-code/0.1.0".to_owned()));
    } else {
        let durl = obj.get("url").and_then(Value::as_str).ok_or(())?;
        if let Some(przed) = durl.strip_suffix("/anthropic") {
            url = format!("{przed}/v1/models");
        }
        naglowki.push(("Authorization".to_owned(), format!("Bearer {klucz}")));
    }
    if !naglowki.iter().any(|(k, _)| k.as_str() == "User-Agent") {
        naglowki.push(("User-Agent".to_owned(), "jarvo-mozg/1.0".to_owned()));
    }
    Ok(Sprawdzenie { url, naglowki })
}

async fn sprawdz_http(url: &str, naglowki: &[(String, String)]) -> &'static str {
    let klient = match reqwest::Client::builder()
        .use_rustls_tls()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .connect_timeout(Duration::from_secs(6))
        .build()
    {
        Ok(k) => k,
        Err(_) => return "siec",
    };
    let mut zadanie = klient.get(url);
    for (k, v) in naglowki {
        zadanie = zadanie.header(k.as_str(), v.as_str());
    }
    let mut odp = match zadanie.send().await {
        Ok(o) => o,
        Err(_) => return "siec",
    };
    let kod = odp.status().as_u16();
    loop {
        match odp.chunk().await {
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(_) => return "siec",
        }
    }
    if kod == 200 || kod == 429 {
        "ok"
    } else if kod == 401 || kod == 403 {
        "zly"
    } else {
        "siec"
    }
}

fn finalizuj_klucz(k: &KluczDoZapisu) -> Result<WynikPodlaczenia, BladOperacji> {
    let obj = k.d.as_object().ok_or(BladOperacji::Wewnetrzny)?;
    let id_val = obj.get("id").cloned().ok_or(BladOperacji::Wewnetrzny)?;
    let Some(id) = id_val.as_str().map(str::to_owned) else {
        return Err(BladOperacji::Wewnetrzny);
    };
    let modele = modele_flota(&k.flota).map_err(|()| BladOperacji::Wewnetrzny)?;
    let zestawy = zestawy_flota(modele).map_err(|()| BladOperacji::Wewnetrzny)?;
    let z_floty = zestawy.is_some_and(|m| m.contains_key(id.as_str()));
    let ten_sam = modele
        .and_then(|m| m.get("domyslny"))
        .is_some_and(|v| v == &id_val);
    let profile = (|| -> Result<Vec<String>, BladOperacji> {
        let zmienna = match obj.get("zmienna") {
            Some(Value::String(s)) => s.as_str(),
            _ => return Err(BladOperacji::Mozg("zapis")),
        };
        ustaw_zmienna(&k.home.join(".env"), zmienna, &k.klucz, true)
            .map_err(|()| BladOperacji::Mozg("zapis"))?;
        let nadpisz: HashSet<String> = if zmienna.is_empty() {
            HashSet::new()
        } else {
            HashSet::from([zmienna.to_owned()])
        };
        sync_share_keys(&k.home, &nadpisz).map_err(|()| BladOperacji::Mozg("zapis"))?;
        let profile = if ten_sam {
            Vec::new()
        } else {
            match przelacz(&k.home, &k.flota, &id, Some(&k.zestaw)) {
                Ok(p) => p,
                Err(BladPrzelaczenia::Mozg(kod)) => return Err(BladOperacji::Mozg(kod)),
                Err(BladPrzelaczenia::Inny) => return Err(BladOperacji::Mozg("zapis")),
            }
        };
        if !ten_sam {
            zapisz_wybor(
                &k.stan_wyboru,
                &id,
                k.build_json.as_deref(),
                if z_floty { None } else { Some(&k.zestaw) },
            )
            .map_err(|()| BladOperacji::Mozg("zapis"))?;
        }
        Ok(profile)
    })()?;
    let nazwa = k
        .d
        .as_object()
        .and_then(|m| m.get("nazwa"))
        .cloned()
        .ok_or(BladOperacji::Wewnetrzny)?;
    Ok(WynikPodlaczenia {
        dostawca: id_val,
        nazwa,
        profile: Value::Array(profile.into_iter().map(Value::String).collect()),
    })
}

fn podlacz_cli_operacja(
    stan: &Stan,
    pid: &str,
    narzedzia: &[Value],
) -> Result<WynikPodlaczenia, BladOperacji> {
    let flota = czytaj_flote(stan.fleet.as_path())?;
    let d = if pasuje_id(pid) {
        let mut znaleziony = None;
        for x in narzedzia {
            let obj = x.as_object().ok_or(BladOperacji::Wewnetrzny)?;
            let id = obj.get("id").ok_or(BladOperacji::Wewnetrzny)?;
            if id == &Value::String(pid.to_owned()) {
                znaleziony = Some(x.clone());
                break;
            }
        }
        znaleziony
    } else {
        None
    };
    let Some(d) = d else {
        return Err(BladOperacji::Mozg("nieznany_dostawca"));
    };
    if sprawdz_cli(pid).is_none() {
        return Err(BladOperacji::Mozg("cli_nie_dziala"));
    }
    let mut zapytanie = Map::new();
    zapytanie.insert("id".to_owned(), Value::String(pid.to_owned()));
    zapytanie.insert("domyslny".to_owned(), Value::String(pid.to_owned()));
    let zestaw = zestaw_dla(&flota, &Value::Object(zapytanie))
        .map_err(|()| BladOperacji::Wewnetrzny)?;
    let modele = modele_flota(&flota).map_err(|()| BladOperacji::Wewnetrzny)?;
    let zestawy = zestawy_flota(modele).map_err(|()| BladOperacji::Wewnetrzny)?;
    let z_floty = zestawy.is_some_and(|m| m.contains_key(pid));
    let profile = (|| -> Result<Vec<String>, BladOperacji> {
        let profile = przelacz(stan.home.as_path(), &flota, pid, zestaw.as_ref()).map_err(|e| match e {
            BladPrzelaczenia::Mozg(kod) => BladOperacji::Mozg(kod),
            BladPrzelaczenia::Inny => BladOperacji::Mozg("zapis"),
        })?;
        zapisz_wybor(
            stan.stan_wyboru.as_path(),
            pid,
            stan.build_json.as_deref(),
            if z_floty { None } else { zestaw.as_ref() },
        )
        .map_err(|()| BladOperacji::Mozg("zapis"))?;
        Ok(profile)
    })()?;
    let nazwa = d
        .as_object()
        .and_then(|m| m.get("nazwa"))
        .cloned()
        .ok_or(BladOperacji::Wewnetrzny)?;
    Ok(WynikPodlaczenia {
        dostawca: Value::String(pid.to_owned()),
        nazwa,
        profile: Value::Array(profile.into_iter().map(Value::String).collect()),
    })
}

fn podlacz_chatgpt_operacja(stan: &Stan) -> Result<WynikPodlaczenia, BladOperacji> {
    let flota = czytaj_flote(stan.fleet.as_path())?;
    let profile = match przelacz(stan.home.as_path(), &flota, CHATGPT, None) {
        Ok(p) => p,
        Err(BladPrzelaczenia::Mozg(kod)) => return Err(BladOperacji::Mozg(kod)),
        Err(BladPrzelaczenia::Inny) => return Err(BladOperacji::Mozg("zapis")),
    };
    zapisz_wybor(stan.stan_wyboru.as_path(), CHATGPT, stan.build_json.as_deref(), None)
        .map_err(|()| BladOperacji::Mozg("zapis"))?;
    Ok(WynikPodlaczenia {
        dostawca: Value::String(CHATGPT.to_owned()),
        nazwa: Value::String("ChatGPT".to_owned()),
        profile: Value::Array(profile.into_iter().map(Value::String).collect()),
    })
}

fn status_czatgpt(home: &Path) -> bool {
    let dane = json!({"home": tekst_sciezki(home), "dostawca": CHATGPT});
    match crate::hermes::wywolaj("mozg_status", dane) {
        Ok(Value::Object(m)) => m.get("polaczony").is_some_and(prawdziwa),
        _ => false,
    }
}

fn blad_mozgu(kod: &str, nazwa: &str) -> Response {
    let pl_n = if nazwa.is_empty() { "dostawca" } else { nazwa };
    let en_n = if nazwa.is_empty() { "the provider" } else { nazwa };
    match kod {
        "nieznany_klucz" => crate::blad(
            422,
            kod,
            "Nie rozpoznaję tego klucza po początku. Wybierz dostawcę z listy i spróbuj jeszcze raz.",
            "I don't recognise this key by its prefix. Pick the provider from the list and try again.",
        ),
        "nieznany_dostawca" => crate::blad(
            422,
            kod,
            "Nie znam takiego dostawcy. Wybierz go z listy.",
            "Unknown provider. Pick one from the list.",
        ),
        "cli_nie_dziala" => crate::blad(
            409,
            kod,
            &format!(
                "{pl_n} nie odpowiada albo nie jest zalogowany. Zaloguj się w nim w terminalu i spróbuj jeszcze raz."
            ),
            &format!("{en_n} does not answer or is not signed in. Sign in to it in a terminal and try again."),
        ),
        "klucz_odrzucony" => crate::blad(
            422,
            kod,
            &format!("{pl_n} nie przyjął tego klucza. Sprawdź, czy wkleiłeś go w całości i czy jest aktywny."),
            &format!("{en_n} did not accept this key. Check that you pasted all of it and that it is active."),
        ),
        "brak_polaczenia" => crate::blad(
            503,
            kod,
            &format!("Nie mogę teraz sprawdzić klucza u {pl_n}. Sprawdź internet i spróbuj za chwilę."),
            &format!("I can't check the key with {en_n} right now. Check the internet and try again."),
        ),
        "brak_zestawu" => crate::blad(
            409,
            kod,
            "Ta wersja Jarva nie zna jeszcze tego dostawcy. Zaktualizuj Jarva (jarvo update).",
            "This Jarvo version doesn't know this provider yet. Update Jarvo (jarvo update).",
        ),
        _ => crate::blad(
            500,
            kod,
            "Nie udało się zapisać klucza. Spróbuj jeszcze raz.",
            "Could not save the key. Try again.",
        ),
    }
}

// ------------------------------------------------------------------------------------------- próby narzędzi

fn pobierz_narzedzia() -> Result<Vec<Value>, ()> {
    match crate::hermes::wywolaj("mozg_narzedzia", json!({})) {
        Ok(Value::Array(a)) => Ok(a),
        Ok(_) => Err(()),
        Err(e) if brak_hermesa(&e) => Ok(Vec::new()),
        Err(_) => Err(()),
    }
}

fn sprawdz_cli(pid: &str) -> Option<Value> {
    match crate::hermes::wywolaj("mozg_sprawdz_cli", json!({"id": pid})) {
        Ok(Value::Object(m)) => match m.get("modele") {
            Some(v) if !v.is_null() => Some(v.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn sprawdz_narzedzia() -> Result<Vec<Value>, ()> {
    match crate::hermes::wywolaj("mozg_proby_narzedzi", json!({})) {
        Ok(Value::Array(a)) => Ok(a),
        Ok(_) => Err(()),
        Err(e) if brak_hermesa(&e) => Ok(Vec::new()),
        Err(_) => Err(()),
    }
}

fn uruchom_proby_narzedzi(stan: &Stan, wymus: bool) {
    let teraz = Instant::now();
    {
        let mut st = stan.narzedzia.lock().unwrap_or_else(|e| e.into_inner());
        if !wymus
            && st.gotowe
            && st
                .at
                .is_some_and(|at| teraz.duration_since(at).as_secs_f64() < NARZEDZIA_S)
        {
            return;
        }
        if st.trwa {
            if wymus {
                st.ponow = true;
            }
            return;
        }
        st.trwa = true;
        st.ponow = false;
    }
    let stan2 = stan.clone();
    let zadanie = std::thread::Builder::new()
        .name("jarvo-mozg-narzedzia".to_owned())
        .spawn(move || proby_w_tle(stan2));
    if zadanie.is_err() {
        let mut st = stan.narzedzia.lock().unwrap_or_else(|e| e.into_inner());
        st.trwa = false;
    }
}

fn proby_w_tle(stan: Stan) {
    loop {
        let lista = match sprawdz_narzedzia() {
            Ok(v) => Some(v),
            Err(()) => None,
        };
        let teraz = Instant::now();
        let mut st = stan.narzedzia.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(lista) = lista {
            st.lista = lista;
        }
        st.gotowe = true;
        st.at = Some(teraz);
        if st.ponow {
            st.ponow = false;
            continue;
        }
        st.trwa = false;
        return;
    }
}

// ------------------------------------------------------------------------------------------- klucze wspólne

fn linia_przypisania(linia: &str) -> Option<(&str, &str)> {
    fn sprobuj(rest: &str) -> Option<(&str, &str)> {
        let first = rest.chars().next()?;
        if !(first.is_ascii_alphabetic() || first == '_') {
            return None;
        }
        let mut koniec = first.len_utf8();
        for (i, c) in rest.char_indices().skip(1) {
            if c.is_ascii_alphanumeric() || c == '_' {
                koniec = i + c.len_utf8();
            } else {
                break;
            }
        }
        let nazwa = &rest[..koniec];
        let reszta = &rest[koniec..];
        let idx = reszta
            .find(|c: char| !system::py_isspace(c))
            .unwrap_or(reszta.len());
        let reszta = &reszta[idx..];
        let wartosc = reszta.strip_prefix('=')?;
        Some((nazwa, wartosc))
    }
    let idx = linia
        .find(|c: char| !system::py_isspace(c))
        .unwrap_or(linia.len());
    let rest = &linia[idx..];
    if let Some(after) = rest.strip_prefix("export") {
        let ws = after
            .find(|c: char| !system::py_isspace(c))
            .unwrap_or(after.len());
        if ws > 0
            && let Some(wynik) = sprobuj(&after[ws..])
        {
            return Some(wynik);
        }
    }
    sprobuj(rest)
}

fn parse_block(text: &str) -> (Vec<String>, Vec<String>) {
    let mut outside = Vec::new();
    let mut inside = Vec::new();
    let mut in_block = false;
    for line in ftekst::linie(text) {
        if system::py_strip(line) == BEGIN_KLUCZE {
            in_block = true;
        } else if system::py_strip(line) == END_KLUCZE {
            in_block = false;
        } else if in_block {
            inside.push(line.to_owned());
        } else {
            outside.push(line.to_owned());
        }
    }
    (outside, inside)
}

fn assignments(lines: &[String]) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    for line in lines {
        if line
            .trim_start_matches(system::py_isspace)
            .starts_with('#')
        {
            continue;
        }
        if let Some((name, value)) = linia_przypisania(line) {
            let wpis = (
                name.to_owned(),
                system::py_strip(line).to_owned(),
                system::py_strip(value).to_owned(),
            );
            if let Some(idx) = out.iter().position(|wpis| wpis.0.as_str() == name) {
                out[idx] = wpis;
            } else {
                out.push(wpis);
            }
        }
    }
    out
}

fn digest(value: &str) -> String {
    let hash = Sha256::digest(value.as_bytes());
    skrot::hex(&hash[..8])
}

fn is_shared(name: &str, names: Option<&HashSet<String>>, blocked: &HashSet<String>) -> bool {
    if blocked.contains(name) {
        return false;
    }
    if let Some(names) = names
        && names.contains(name)
    {
        return true;
    }
    FALLBACK_SUFFIXES.iter().any(|s| name.ends_with(s))
}

fn shareable_names() -> Result<(Option<HashSet<String>>, HashSet<String>), ()> {
    let mut blocked: HashSet<String> = NEVER_SHARED.iter().map(|s| (*s).to_owned()).collect();
    match crate::hermes::wywolaj("mozg_shareable_names", json!({})) {
        Ok(Value::Object(m)) => {
            let names = match m.get("nazwy") {
                Some(Value::Array(a)) => {
                    let mut zbior = HashSet::new();
                    for x in a {
                        let s = x.as_str().ok_or(())?;
                        zbior.insert(s.to_owned());
                    }
                    Some(zbior)
                }
                Some(Value::Null) | None => None,
                _ => return Err(()),
            };
            if let Some(Value::Array(a)) = m.get("zablokowane") {
                for x in a {
                    if let Some(s) = x.as_str() {
                        blocked.insert(s.to_owned());
                    }
                }
            }
            Ok((names, blocked))
        }
        Err(e) if brak_hermesa(&e) => Ok((None, blocked)),
        Err(_) => Err(()),
    }
}

fn sync_share_keys(home: &Path, nadpisz: &HashSet<String>) -> Result<(), ()> {
    let (names, blocked) = shareable_names()?;
    let root_env = home.join(".env");
    let root_tekst = if root_env.exists() {
        przenosne::czytaj_tekst(&root_env, Kodowanie::Utf8, 1).map_err(|_| ())?
    } else {
        String::new()
    };
    let (root_outside, _) = parse_block(&root_tekst);
    let mut shared: Vec<(String, String, String)> = Vec::new();
    for (name, line, value) in assignments(&root_outside) {
        if !value.is_empty() && is_shared(&name, names.as_ref(), &blocked) {
            shared.push((name, line, value));
        }
    }
    let state_path = home.join(".jarvo-shared-keys.json");
    let state_tekst = przenosne::czytaj_tekst(&state_path, Kodowanie::Utf8, 1).ok();
    let mut state: Map<String, Value> = match state_tekst.and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
        Some(Value::Object(m)) => m,
        Some(other) => {
            let profiles_puste = lista_profili(home).is_empty();
            if profiles_puste {
                let tekst = fjson::dumps(&other, true, false, Some(1));
                zapisz_atomowo(&state_path, tekst.as_bytes(), 0o600, 20)?;
                return Ok(());
            }
            return Err(());
        }
        None => Map::new(),
    };
    let profiles = lista_profili(home);
    for prof in profiles {
        let name = prof
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let last = match state.get(name.as_str()) {
            None => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => return Err(()),
        };
        let nowy = sync_profile(&prof.join(".env"), &shared, &last, nadpisz)?;
        state.insert(name, Value::Object(nowy));
    }
    let tekst = fjson::dumps(&Value::Object(state), true, false, Some(1));
    zapisz_atomowo(&state_path, tekst.as_bytes(), 0o600, 20)
}

fn lista_profili(home: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(home.join("profiles")) else {
        return Vec::new();
    };
    let mut profiles: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.join("config.yaml").exists())
        .collect();
    profiles.sort();
    profiles
}

fn sync_profile(
    env_path: &Path,
    shared: &[(String, String, String)],
    last: &Map<String, Value>,
    nadpisz: &HashSet<String>,
) -> Result<Map<String, Value>, ()> {
    let text = if env_path.exists() {
        przenosne::czytaj_tekst(env_path, Kodowanie::Utf8, 1).map_err(|_| ())?
    } else {
        String::new()
    };
    let (mut outside, inside) = parse_block(&text);
    let shared_name = |name: &str| shared.iter().any(|wpis| wpis.0.as_str() == name);
    outside.retain(|line| {
        if let Some((name, _)) = linia_przypisania(line.as_str()) {
            !(nadpisz.contains(name) && shared_name(name))
        } else {
            true
        }
    });
    let mut own: HashSet<String> = assignments(&outside)
        .into_iter()
        .filter(|(_, _, v)| !v.is_empty())
        .map(|(n, _, _)| n)
        .collect();
    for (name, line, value) in assignments(&inside) {
        if value.is_empty() || !last.contains_key(name.as_str()) || own.contains(&name) {
            continue;
        }
        let zmienione = match last.get(name.as_str()) {
            Some(Value::String(s)) => s != &digest(&value),
            Some(_) => true,
            None => false,
        };
        if !zmienione {
            continue;
        }
        let w_shared = shared.iter().find(|wpis| wpis.0.as_str() == name.as_str());
        if w_shared.is_none_or(|wpis| wpis.2.as_str() != value.as_str()) {
            outside.push(line);
            own.insert(name);
        }
    }
    let mut posortowane: Vec<&(String, String, String)> = shared.iter().collect();
    posortowane.sort_by(|a, b| a.0.cmp(&b.0));
    let block: Vec<String> = posortowane
        .into_iter()
        .filter(|wpis| !own.contains(wpis.0.as_str()))
        .map(|wpis| wpis.1.clone())
        .collect();
    while outside.last().is_some_and(|l| system::py_strip(l).is_empty()) {
        outside.pop();
    }
    let mut new = format!("{}\n", outside.join("\n"));
    if !block.is_empty() {
        new.push('\n');
        new.push_str(BEGIN_KLUCZE);
        new.push('\n');
        new.push_str(&block.join("\n"));
        new.push('\n');
        new.push_str(END_KLUCZE);
        new.push('\n');
    }
    if new != text {
        let nazwa = env_path.file_name().unwrap_or_default();
        let mut tmp_nazwa = nazwa.to_os_string();
        tmp_nazwa.push(".jarvo-tmp");
        let tmp = env_path.with_file_name(tmp_nazwa);
        fs::write(&tmp, new.as_bytes()).map_err(|_| ())?;
        przenosne::chron(&tmp, Some(false)).map_err(|_| ())?;
        zamien_z_ponowieniami(&tmp, env_path)?;
    }
    let mut out = Map::new();
    for (name, _, value) in shared {
        if !own.contains(name) {
            out.insert(name.clone(), Value::String(digest(value)));
        }
    }
    Ok(out)
}

fn zamien_z_ponowieniami(zrodlo: &Path, cel: &Path) -> Result<(), ()> {
    for proba in 0..10 {
        match przenosne::zamien(zrodlo, cel) {
            Ok(()) => return Ok(()),
            Err(e)
                if przenosne::WINDOWS
                    && e.kind() == std::io::ErrorKind::PermissionDenied
                    && proba < 9 =>
            {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => return Err(()),
        }
    }
    Err(())
}

fn ustaw_zmienna(env: &Path, nazwa: &str, wartosc: &str, flota: bool) -> Result<(), ()> {
    let linie: Vec<String> = if env.exists() {
        let tekst = przenosne::czytaj_tekst(env, Kodowanie::Utf8, 1).map_err(|_| ())?;
        ftekst::linie(&tekst).into_iter().map(str::to_owned).collect()
    } else {
        Vec::new()
    };
    let znacznik = format!("# jarvo:panel {nazwa}");
    let mut wynik: Vec<String> = Vec::with_capacity(linie.len() + 1);
    let mut jest = false;
    for linia in linie {
        if flota && linia == znacznik {
            continue;
        }
        if let Some((n, _)) = linia_przypisania(&linia)
            && n == nazwa
        {
            if !jest {
                wynik.push(format!("{nazwa}={wartosc}"));
                jest = true;
            }
            continue;
        }
        wynik.push(linia);
    }
    if !jest {
        wynik.push(format!("{nazwa}={wartosc}"));
    }
    if flota {
        wynik.push(znacznik);
    }
    let tekst = format!("{}\n", wynik.join("\n"));
    zapisz_atomowo(env, tekst.as_bytes(), 0o600, 40)
}

// ------------------------------------------------------------------------------------------- YAML profili

fn map_get<'a>(m: &'a serde_yaml::Mapping, klucz: &str) -> Option<&'a Yaml> {
    for (k, v) in m.iter() {
        if let Yaml::String(s) = k
            && s.as_str() == klucz
        {
            return Some(v);
        }
    }
    None
}

fn map_get_mut<'a>(m: &'a mut serde_yaml::Mapping, klucz: &str) -> Option<&'a mut Yaml> {
    for (k, v) in m.iter_mut() {
        if let Yaml::String(s) = k
            && s.as_str() == klucz
        {
            return Some(v);
        }
    }
    None
}

fn map_insert(m: &mut serde_yaml::Mapping, klucz: &str, wartosc: Yaml) {
    m.insert(Yaml::String(klucz.to_owned()), wartosc);
}

fn map_remove(m: &mut serde_yaml::Mapping, klucz: &str) {
    let stare = m.clone();
    *m = serde_yaml::Mapping::new();
    for (k, v) in stare.iter() {
        if let Yaml::String(s) = k
            && s.as_str() == klucz
        {
            continue;
        }
        m.insert(k.clone(), v.clone());
    }
}

fn json_do_yaml(v: &Value) -> Yaml {
    serde_yaml::to_value(v).unwrap_or(Yaml::Null)
}

fn zestaw_wartosc(zestaw: &Value, poziom: Option<&str>) -> Option<Value> {
    let k = poziom?;
    let obj = zestaw.as_object()?;
    obj.get(k).filter(|v| prawdziwa(v)).cloned()
}

fn poziom_klucz(v: Option<&Value>, domyslny: &str) -> Option<String> {
    match v {
        None => Some(domyslny.to_owned()),
        Some(v) if !prawdziwa(v) => Some(domyslny.to_owned()),
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => None,
    }
}

fn tryb_pliku(sciezka: &Path) -> Result<u32, ()> {
    let meta = fs::metadata(sciezka).map_err(|_| ())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Ok(meta.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        Ok(0o666)
    }
}

fn zapisz_atomowo(cel: &Path, dane: &[u8], tryb: u32, proby: i64) -> Result<(), ()> {
    przenosne::zapisz_atomowo(cel, dane, Some(tryb), proby).map_err(|_| ())?;
    #[cfg(windows)]
    if tryb & 0o077 == 0 {
        przenosne::chron(cel, Some(false)).map_err(|_| ())?;
    }
    Ok(())
}

fn ustaw_profil(
    cfg_path: &Path,
    dostawca: &str,
    zestaw: &Value,
    poziom: Option<&str>,
    poziom_delegacji: Option<&str>,
    zapasowy: Option<&Map<String, Value>>,
    glowny: bool,
) -> Result<bool, ()> {
    let tekst = match przenosne::czytaj_tekst(cfg_path, Kodowanie::Utf8, 1) {
        Ok(t) => t,
        Err(_) => {
            if !cfg_path.exists() {
                return Ok(false);
            }
            return Err(());
        }
    };
    let puste = tekst.trim().is_empty()
        || ftekst::linie(&tekst).iter().all(|l| {
            let t = system::py_strip(*l);
            t.is_empty() || t.starts_with('#')
        });
    let wartosc = if puste {
        Yaml::Null
    } else {
        serde_yaml::from_str::<Yaml>(&tekst).map_err(|_| ())?
    };
    let Yaml::Mapping(mut cfg) = wartosc else {
        return Ok(false);
    };
    let model_jest = matches!(map_get(&cfg, "model"), Some(Yaml::Mapping(_)));
    if !model_jest {
        if glowny {
            return Ok(false);
        }
        map_insert(&mut cfg, "model", Yaml::Mapping(serde_yaml::Mapping::new()));
    }
    let model_default = zestaw_wartosc(zestaw, poziom)
        .or_else(|| zestaw_wartosc(zestaw, Some("fast")))
        .map(|v| json_do_yaml(&v))
        .unwrap_or(Yaml::Null);
    {
        let Some(Yaml::Mapping(model)) = map_get_mut(&mut cfg, "model") else {
            return Ok(false);
        };
        map_insert(model, "provider", Yaml::String(dostawca.to_owned()));
        map_insert(model, "default", model_default.clone());
        map_remove(model, "base_url");
    }
    if !glowny {
        if let Some(Yaml::Mapping(deleg)) = map_get_mut(&mut cfg, "delegation")
            && map_get(deleg, "provider").is_some()
        {
            map_insert(deleg, "provider", Yaml::String(dostawca.to_owned()));
            let wart = zestaw_wartosc(zestaw, poziom_delegacji)
                .or_else(|| zestaw_wartosc(zestaw, Some("fast")))
                .map(|v| json_do_yaml(&v))
                .unwrap_or(Yaml::Null);
            map_insert(deleg, "model", wart);
        }
        if let Some(Yaml::Mapping(aux)) = map_get_mut(&mut cfg, "auxiliary")
            && let Some(Yaml::Mapping(wiedza)) = map_get_mut(aux, "jarvo_wiedza")
            && map_get(wiedza, "model").is_some()
        {
            let wart = zestaw_wartosc(zestaw, Some("frontier"))
                .map(|v| json_do_yaml(&v))
                .unwrap_or_else(|| model_default.clone());
            map_insert(wiedza, "model", wart);
        }
        if let Some(z) = zapasowy {
            let mut p = serde_yaml::Mapping::new();
            let prov = z.get("provider").map(json_do_yaml).unwrap_or(Yaml::Null);
            let modl = z.get("model").map(json_do_yaml).unwrap_or(Yaml::Null);
            map_insert(&mut p, "provider", prov);
            map_insert(&mut p, "model", modl);
            map_insert(&mut cfg, "fallback_providers", Yaml::Sequence(vec![Yaml::Mapping(p)]));
        } else {
            map_remove(&mut cfg, "fallback_providers");
        }
    }
    let mut wyjscie = serde_yaml::to_string(&Yaml::Mapping(cfg)).map_err(|_| ())?;
    if !wyjscie.ends_with('\n') {
        wyjscie.push('\n');
    }
    let tryb = tryb_pliku(cfg_path)?;
    zapisz_atomowo(cfg_path, wyjscie.as_bytes(), tryb, 40)?;
    Ok(true)
}

fn pasuje_agent(nazwa: &str) -> bool {
    let s = nazwa.strip_suffix('\n').unwrap_or(nazwa);
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn przelacz(
    home: &Path,
    flota: &Value,
    dostawca: &str,
    zestaw: Option<&Value>,
) -> Result<Vec<String>, BladPrzelaczenia> {
    let modele = modele_flota(flota).map_err(|()| BladPrzelaczenia::Inny)?;
    let mut zestaw_val: Option<Value> = None;
    if let Some(z) = zestaw
        && prawdziwa(z)
    {
        zestaw_val = Some(z.clone());
    }
    if zestaw_val.is_none() {
        let zestawy = zestawy_flota(modele).map_err(|()| BladPrzelaczenia::Inny)?;
        if let Some(z) = zestawy.and_then(|m| m.get(dostawca)) {
            zestaw_val = Some(z.clone());
        }
    }
    let Some(zv) = zestaw_val else {
        return Err(BladPrzelaczenia::Mozg("brak_zestawu"));
    };
    let Some(zobj) = zv.as_object() else {
        return Err(BladPrzelaczenia::Mozg("brak_zestawu"));
    };
    if zobj.is_empty() {
        return Err(BladPrzelaczenia::Mozg("brak_zestawu"));
    }
    let zapasowe = zapasowe_flota(modele).map_err(|()| BladPrzelaczenia::Inny)?;
    let zapasowy = zapasowe
        .and_then(|m| m.get(dostawca))
        .and_then(Value::as_object)
        .filter(|m| {
            m.get("provider").is_some_and(prawdziwa) && m.get("model").is_some_and(prawdziwa)
        });
    let flota_obj = flota.as_object().ok_or(BladPrzelaczenia::Inny)?;
    let agents: Vec<&Map<String, Value>> = match flota_obj.get("agents") {
        None => Vec::new(),
        Some(v) if !prawdziwa(v) => Vec::new(),
        Some(Value::Array(a)) => {
            let mut lista = Vec::with_capacity(a.len());
            for x in a {
                lista.push(x.as_object().ok_or(BladPrzelaczenia::Inny)?);
            }
            lista
        }
        Some(_) => return Err(BladPrzelaczenia::Inny),
    };
    let mut zmienione: Vec<String> = Vec::new();
    for a in agents {
        let nazwa = match a.get("name") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        };
        if !pasuje_agent(&nazwa) {
            continue;
        }
        let poziom = poziom_klucz(a.get("model_tier"), "strong");
        let poziom_deleg = poziom_klucz(a.get("delegation_tier"), "fast");
        let cfg = home.join("profiles").join(nazwa.as_str()).join("config.yaml");
        if ustaw_profil(
            &cfg,
            dostawca,
            &zv,
            poziom.as_deref(),
            poziom_deleg.as_deref(),
            zapasowy,
            false,
        )
        .map_err(|()| BladPrzelaczenia::Inny)?
        {
            zmienione.push(nazwa);
        }
    }
    if ustaw_profil(
        &home.join("config.yaml"),
        dostawca,
        &zv,
        Some("fast"),
        None,
        None,
        true,
    )
    .map_err(|()| BladPrzelaczenia::Inny)?
    {
        zmienione.push("default".to_owned());
    }
    Ok(zmienione)
}

fn nad_z_buildu(path: &Path) -> Option<Value> {
    let tekst = przenosne::czytaj_tekst(path, Kodowanie::Utf8, 1).ok()?;
    let dane: Value = serde_json::from_str(&tekst).ok()?;
    let mapa = dane.as_object()?;
    let modele = match mapa.get("modele") {
        Some(v) if prawdziwa(v) => v.as_object()?,
        _ => return None,
    };
    match modele.get("env") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.clone()),
    }
}

fn zapisz_wybor(
    stan: &Path,
    dostawca: &str,
    build_json: Option<&Path>,
    zestaw: Option<&Value>,
) -> Result<(), ()> {
    let nad = build_json.and_then(nad_z_buildu);
    let mut wybor = Map::new();
    wybor.insert("dostawca".to_owned(), Value::String(dostawca.to_owned()));
    wybor.insert("nad".to_owned(), nad.unwrap_or(Value::Null));
    wybor.insert(
        "kiedy".to_owned(),
        Value::String(Local::now().format("%Y-%m-%dT%H:%M:%S%z").to_string()),
    );
    if let Some(z) = zestaw
        && prawdziwa(z)
    {
        wybor.insert("zestaw".to_owned(), z.clone());
    }
    let tekst = format!("{}\n", fjson::dumps(&Value::Object(wybor), false, false, Some(1)));
    zapisz_atomowo(stan, tekst.as_bytes(), 0o644, 40)
}

// ------------------------------------------------------------------------------------------- gotowość

fn api_base_z_otoczenia() -> String {
    match std::env::var("JARVO_HQ_API_BASE") {
        Ok(v) if !v.is_empty() => v,
        _ => format!(
            "http://127.0.0.1:{}",
            std::env::var("API_SERVER_PORT").unwrap_or_else(|_| "8642".to_owned())
        ),
    }
}

fn czas_teraz() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn status_hermesa(profil: &Path, dostawca: &str) -> Option<StatusHermesa> {
    let dane = json!({
        "profil": tekst_sciezki(profil),
        "dostawca": dostawca,
    });
    let out = crate::hermes::wywolaj("status", dane).ok()?;
    let Value::Object(mapa) = out else {
        return None;
    };
    let sposob = match mapa.get("sposob") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => "brak".to_owned(),
    };
    let polaczony = mapa.get("polaczony").is_some_and(prawdziwa)
        || mapa.get("logged_in").is_some_and(prawdziwa)
        || mapa.get("configured").is_some_and(prawdziwa);
    let zmienne: Vec<String> = match mapa.get("zmienne") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect(),
        Some(Value::String(s)) => s.chars().map(|c| c.to_string()).collect(),
        _ => Vec::new(),
    };
    Some(StatusHermesa {
        sposob,
        polaczony,
        zmienne,
    })
}

fn klucze_dostawcy(d: &str) -> &'static [&'static str] {
    for (nazwa, zmienne) in KLUCZE_DOSTAWCOW {
        if nazwa == d {
            return zmienne;
        }
    }
    &[]
}

fn config_yaml(profil: &Path) -> Yaml {
    let Ok(tekst) = przenosne::czytaj_tekst(&profil.join("config.yaml"), Kodowanie::Utf8, 1) else {
        return Yaml::Null;
    };
    match serde_yaml::from_str::<Yaml>(&tekst) {
        Ok(v @ Yaml::Mapping(_)) => v,
        _ => Yaml::Null,
    }
}

fn yaml_get<'a>(v: &'a Yaml, klucz: &str) -> Option<&'a Yaml> {
    let Yaml::Mapping(m) = v else {
        return None;
    };
    map_get(m, klucz)
}

fn yaml_prawdziwa(v: &Yaml) -> bool {
    match v {
        Yaml::Null => false,
        Yaml::Bool(b) => *b,
        Yaml::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Yaml::String(s) => !s.is_empty(),
        Yaml::Sequence(a) => !a.is_empty(),
        Yaml::Mapping(m) => !m.is_empty(),
        _ => false,
    }
}

fn yaml_str_or_empty(v: &Yaml) -> String {
    if !yaml_prawdziwa(v) {
        return String::new();
    }
    match v {
        Yaml::String(s) => s.clone(),
        Yaml::Bool(b) => {
            if *b {
                "True".to_owned()
            } else {
                "False".to_owned()
            }
        }
        Yaml::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else if let Some(f) = n.as_f64() {
                if f.is_nan() {
                    "nan".to_owned()
                } else if f == f64::INFINITY {
                    "inf".to_owned()
                } else if f == f64::NEG_INFINITY {
                    "-inf".to_owned()
                } else {
                    fjson::repr_float(f)
                }
            } else {
                String::new()
            }
        }
        Yaml::Sequence(_) | Yaml::Mapping(_) => yaml_repr(v),
        _ => String::new(),
    }
}

fn yaml_repr(v: &Yaml) -> String {
    match v {
        Yaml::Null => "None".to_owned(),
        Yaml::Bool(b) => {
            if *b {
                "True".to_owned()
            } else {
                "False".to_owned()
            }
        }
        Yaml::Number(_) => yaml_str_or_empty(v),
        Yaml::String(s) => system::repr_napisu(s),
        Yaml::Sequence(a) => format!(
            "[{}]",
            a.iter().map(yaml_repr).collect::<Vec<_>>().join(", ")
        ),
        Yaml::Mapping(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, val)| format!("{}: {}", yaml_repr(k), yaml_repr(val)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => "None".to_owned(),
    }
}

fn zmienna_obecna(profil: &Path, nazwy: &[String]) -> bool {
    let nazwy: Vec<&str> = nazwy
        .iter()
        .filter(|n| !n.is_empty())
        .map(|n| n.as_str())
        .collect();
    for n in &nazwy {
        if let Ok(v) = std::env::var(*n)
            && !system::py_strip(&v).is_empty()
        {
            return true;
        }
    }
    let Ok(dane) = fs::read(profil.join(".env")) else {
        return false;
    };
    let tekst = String::from_utf8_lossy(&dane);
    let tekst = przenosne::nowe_linie(&tekst);
    for linia in ftekst::linie(&tekst) {
        let mut s = system::py_strip(linia);
        if let Some(reszta) = s.strip_prefix("export ") {
            s = lstrip_py(reszta);
        }
        if !s.contains('=') || s.starts_with('#') {
            continue;
        }
        let Some((k, v)) = s.split_once('=') else {
            continue;
        };
        let klucz = system::py_strip(k);
        let wartosc = system::py_strip(system::py_strip(v).trim_matches(|c| c == '\'' || c == '"'));
        if nazwy.contains(&klucz) && !wartosc.is_empty() {
            return true;
        }
    }
    false
}

fn dostawca_profilu(profil: &Path) -> (String, String) {
    let cfg = config_yaml(profil);
    let Some(m) = yaml_get(&cfg, "model") else {
        return (String::new(), String::new());
    };
    if !matches!(m, Yaml::Mapping(_)) {
        return (String::new(), String::new());
    }
    let provider = yaml_get(m, "provider")
        .map(yaml_str_or_empty)
        .unwrap_or_default();
    let provider = system::py_strip(&provider).to_lowercase();
    let base_url = yaml_get(m, "base_url")
        .map(yaml_str_or_empty)
        .unwrap_or_default();
    let base_url = system::py_strip(&base_url).to_owned();
    (provider, base_url)
}

fn stan_modelu(profil: &Path) -> Value {
    let (d, base_url) = dostawca_profilu(profil);
    let mut out = Map::new();
    if d.is_empty() {
        out.insert("dostawca".to_owned(), Value::String(String::new()));
        out.insert("polaczony".to_owned(), Value::Bool(false));
        out.insert("sposob".to_owned(), Value::String("brak".to_owned()));
        return Value::Object(out);
    }
    if d == "custom" {
        out.insert("dostawca".to_owned(), Value::String(d));
        out.insert("polaczony".to_owned(), Value::Bool(!base_url.is_empty()));
        out.insert("sposob".to_owned(), Value::String("klucz".to_owned()));
        return Value::Object(out);
    }
    if d == "local-ai" || d == "custom:local-ai" {
        let cfg = config_yaml(profil);
        let lok = yaml_get(&cfg, "providers").and_then(|p| yaml_get(p, "local-ai"));
        let ok = !base_url.is_empty()
            || lok.is_some_and(|l| {
                matches!(l, Yaml::Mapping(_))
                    && yaml_get(l, "enabled").is_none_or(yaml_prawdziwa)
                    && yaml_get(l, "base_url").is_some_and(yaml_prawdziwa)
            });
        out.insert("dostawca".to_owned(), Value::String("local-ai".to_owned()));
        out.insert("polaczony".to_owned(), Value::Bool(ok));
        out.insert("sposob".to_owned(), Value::String("lokalny".to_owned()));
        return Value::Object(out);
    }
    let h = status_hermesa(profil, &d);
    let mut zmienne: Vec<String> = klucze_dostawcy(&d).iter().map(|s| (*s).to_owned()).collect();
    if let Some(h) = &h {
        zmienne.extend(h.zmienne.iter().cloned());
    }
    if let Some(h) = &h
        && h.sposob.as_str() == "oauth"
    {
        out.insert("dostawca".to_owned(), Value::String(d));
        out.insert("polaczony".to_owned(), Value::Bool(h.polaczony));
        out.insert("sposob".to_owned(), Value::String("oauth".to_owned()));
        return Value::Object(out);
    }
    if h.is_none() && OAUTH_ZNANI.contains(&d.as_str()) {
        let ok = profil.join("auth.json").is_file();
        out.insert("dostawca".to_owned(), Value::String(d));
        out.insert("polaczony".to_owned(), Value::Bool(ok));
        out.insert("sposob".to_owned(), Value::String("oauth".to_owned()));
        return Value::Object(out);
    }
    let mut polaczony = h.as_ref().is_some_and(|x| x.polaczony);
    if !polaczony {
        let nazwy: Vec<String> = if zmienne.is_empty() {
            vec![format!("{}_API_KEY", d.to_uppercase().replace('-', "_"))]
        } else {
            zmienne
        };
        polaczony = zmienna_obecna(profil, &nazwy);
    }
    out.insert("dostawca".to_owned(), Value::String(d));
    out.insert("polaczony".to_owned(), Value::Bool(polaczony));
    out.insert("sposob".to_owned(), Value::String("klucz".to_owned()));
    Value::Object(out)
}

fn lstrip_py(s: &str) -> &str {
    s.trim_start_matches(system::py_isspace)
}

fn split_whitespace_py(s: &str) -> Vec<&str> {
    s.split(system::py_isspace).filter(|x| !x.is_empty()).collect()
}

fn czytaj_lossy(sciezka: &Path) -> std::io::Result<String> {
    let dane = fs::read(sciezka)?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

fn pole(tekst: &str, etykieta: &str) -> Option<String> {
    let etykieta_mala = etykieta.to_lowercase();
    let etykieta_dl = etykieta.chars().count();
    for linia in ftekst::linie(tekst) {
        let s = system::py_strip(linia);
        if !s.starts_with('-') {
            continue;
        }
        let rest = lstrip_py(&s[1..]);
        if !rest.to_lowercase().starts_with(&etykieta_mala) {
            continue;
        }
        let po = rest.chars().skip(etykieta_dl).collect::<String>();
        let wartosc = system::py_strip(po.trim_start_matches([' ', ':']));
        if wartosc.starts_with('<') && wartosc.ends_with('>') {
            return Some(String::new());
        }
        return Some(wartosc.to_owned());
    }
    None
}

fn czysty(s: &str, maks: usize) -> String {
    let wyczyszczone: String = s
        .chars()
        .filter(|c| {
            let k = *c as u32;
            !(k <= 0x1f || k == 0x7f || matches!(*c, '*' | '_' | '`' | '#' | '<' | '>' | '[' | ']'))
        })
        .collect();
    let przyciete: String = wyczyszczone
        .trim_matches(|c| matches!(c, ' ' | '.' | ',' | ';'))
        .chars()
        .take(maks)
        .collect();
    system::py_strip(&przyciete).to_owned()
}

fn profil_wlasciciela(sciezka: &Path) -> bool {
    let Ok(tekst) = czytaj_lossy(sciezka) else {
        return false;
    };
    let tekst: String = tekst.chars().take(20_000).collect();
    let imie_raw = pole(&tekst, "Imię / jak się zwracać").unwrap_or_default();
    let imie_czesc = imie_raw
        .split(',')
        .next()
        .unwrap_or("")
        .split('(')
        .next()
        .unwrap_or("");
    !czysty(imie_czesc, IMIE_MAKS).is_empty()
}

fn pierwsza_sesja_id(sciezka: &Path) -> Option<String> {
    let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 1).ok()?;
    let Ok(Value::Object(d)) = serde_json::from_str::<Value>(&tekst) else {
        return None;
    };
    match d.get("watek_id") {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn historia(home: &Path, pierwsza: &Path) -> bool {
    if pierwsza_sesja_id(pierwsza).is_some() {
        return true;
    }
    let teraz = czas_teraz();
    {
        let cache = HISTORIA_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let stan_cache = (*cache).clone();
        if let Some((t, wynik)) = stan_cache
            && (wynik || teraz - t < HISTORIA_CACHE_S)
        {
            return wynik;
        }
    }
    if std::env::var("JARVO_HQ_SILNIK").ok().as_deref() == Some("0") {
        return false;
    }
    let Ok(db) = crate::rozmowy::baza(home) else {
        return false;
    };
    let Ok(n) = db.watki_z_odpowiedzia(db.polaczenie(), teraz - HISTORIA_DNI * 86400.0, HISTORIA_WATKI)
    else {
        return false;
    };
    let wynik = n >= HISTORIA_WATKI;
    let mut cache = HISTORIA_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    *cache = Some((teraz, wynik));
    wynik
}

fn wiek_bramy(home: &Path, teraz: f64) -> Option<f64> {
    let p = home.join("gateway-starts.log");
    let mut plik = fs::File::open(&p).ok()?;
    let dlugosc = plik.seek(SeekFrom::End(0)).ok()?;
    plik.seek(SeekFrom::Start(dlugosc.saturating_sub(512))).ok()?;
    let mut dane = Vec::new();
    plik.read_to_end(&mut dane).ok()?;
    let tekst: String = dane
        .iter()
        .map(|&b| if b < 0x80 { b as char } else { '\u{fffd}' })
        .collect();
    let slowa = split_whitespace_py(&tekst);
    for s in slowa.iter().rev() {
        let Some(t) = fjson::parsuj::<f64>(*s) else {
            continue;
        };
        return Some((teraz - t).max(0.0));
    }
    None
}

fn brama_mloda(home: &Path, teraz: f64) -> bool {
    wiek_bramy(home, teraz).is_some_and(|w| w < BRAMA_MLODA_S)
}

fn stan_bramy_wstaje(home: &Path, teraz: f64) -> bool {
    let p = home.join("gateway_state.json");
    let Ok(meta) = fs::metadata(&p) else {
        return false;
    };
    if meta.len() > 65536 {
        return false;
    }
    let Ok(tekst) = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1) else {
        return false;
    };
    let Ok(Value::Object(d)) = serde_json::from_str::<Value>(&tekst) else {
        return false;
    };
    let Ok(meta) = fs::metadata(&p) else {
        return false;
    };
    let wiek = match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => teraz - d.as_secs_f64(),
            Err(e) => teraz + e.duration().as_secs_f64(),
        },
        Err(_) => return false,
    };
    if matches!(
        d.get("gateway_state"),
        Some(Value::String(s)) if s.as_str() == "starting" || s.as_str() == "restarting"
    ) {
        return true;
    }
    d.get("desired_state").and_then(Value::as_str) == Some("running")
        && (-5.0..BRAMA_MLODA_S).contains(&wiek)
}

fn zdrowie_bramy(api_base: &str) -> bool {
    let adres = format!("{}/health", api_base.trim_end_matches('/'));
    let Ok(url) = url::Url::parse(&adres) else {
        return false;
    };
    match url.scheme() {
        "http" => http_status_200(&url, Duration::from_millis(1500)),
        "https" => {
            let Ok(klient) = jarvo_rdzen::fundament::siec::Klient::z_limitem(Duration::from_millis(1500))
            else {
                return false;
            };
            match klient.odpowiedz(&adres, "jarvo-panel", &[], 0) {
                Ok(odp) => odp.status() == 200,
                Err(_) => false,
            }
        }
        _ => false,
    }
}

fn http_status_200(url: &url::Url, timeout: Duration) -> bool {
    let Some(host_obj) = url.host() else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let port = url.port_or_known_default().unwrap_or(80);
    let poczatek = Instant::now();
    let (adresy, host_naglowek): (Vec<SocketAddr>, String) = match host_obj {
        url::Host::Ipv4(ip) => {
            let hh = if url.port().is_some() {
                format!("{host}:{port}")
            } else {
                host.to_owned()
            };
            (vec![SocketAddr::new(IpAddr::V4(ip), port)], hh)
        }
        url::Host::Ipv6(ip) => {
            let hh = if url.port().is_some() {
                format!("[{ip}]:{port}")
            } else {
                format!("[{ip}]")
            };
            (vec![SocketAddr::new(IpAddr::V6(ip), port)], hh)
        }
        url::Host::Domain(domena) => {
            let hh = if url.port().is_some() {
                format!("{host}:{port}")
            } else {
                host.to_owned()
            };
            let adresy = match (domena, port).to_socket_addrs() {
                Ok(a) => a.collect(),
                Err(_) => return false,
            };
            (adresy, hh)
        }
    };
    let mut polaczenie = None;
    for adres in adresy {
        let pozostalo = timeout.saturating_sub(poczatek.elapsed());
        if pozostalo.is_zero() {
            break;
        }
        if let Ok(s) = TcpStream::connect_timeout(&adres, pozostalo) {
            polaczenie = Some(s);
            break;
        }
    }
    let Some(mut strumien) = polaczenie else {
        return false;
    };
    let pozostalo = timeout.saturating_sub(poczatek.elapsed());
    if pozostalo.is_zero() {
        return false;
    }
    let _ = strumien.set_read_timeout(Some(pozostalo));
    let _ = strumien.set_write_timeout(Some(pozostalo));
    let sciezka = match url.query() {
        Some(q) => format!("{}?{}", url.path(), q),
        None => url.path().to_owned(),
    };
    let zapytanie = format!(
        "GET {sciezka} HTTP/1.1\r\nHost: {host_naglowek}\r\nConnection: close\r\nUser-Agent: jarvo-panel\r\n\r\n"
    );
    if strumien.write_all(zapytanie.as_bytes()).is_err() {
        return false;
    }
    let mut czytnik = BufReader::new(strumien);
    let mut linia = String::new();
    if czytnik.read_line(&mut linia).is_err() {
        return false;
    }
    let mut czesci = linia.split_whitespace();
    let _wersja = czesci.next();
    matches!(
        czesci.next().and_then(|s| s.parse::<u16>().ok()),
        Some(200)
    )
}

fn brama_stan(home: &Path, api_base: &str) -> String {
    let teraz = czas_teraz();
    if zdrowie_bramy(api_base) {
        let mut ok_at = BRAMA_OK_AT.lock().unwrap_or_else(|e| e.into_inner());
        *ok_at = Some(teraz);
        return "ok".to_owned();
    }
    let po_ok = {
        let ok_at = BRAMA_OK_AT.lock().unwrap_or_else(|e| e.into_inner());
        ok_at.is_some_and(|t| teraz - t < BRAMA_PO_OK_S)
    };
    if po_ok || brama_mloda(home, teraz) || stan_bramy_wstaje(home, teraz) {
        "startuje".to_owned()
    } else {
        "niedostepna".to_owned()
    }
}

// ------------------------------------------------------------------------------------------- rutyny Jarva

fn env_niepuste(nazwa: &str) -> Option<String> {
    std::env::var(nazwa).ok().filter(|s| !s.is_empty())
}

fn uklad_instalacji() -> Result<sciezki::Uklad, ()> {
    let mut u = sciezki::uklad(&Proces).map_err(|_| ())?;
    let plik = u.stan.join("srodowisko.json");
    if let Ok(tekst) = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8Sig, 10)
        && let Ok(Value::Object(d)) = serde_json::from_str::<Value>(&tekst)
        && let Some(Value::String(zapis)) = d.get("UV_CACHE_DIR")
    {
        let p = Path::new(zapis.as_str());
        if system::isabs(p.as_os_str())
            && system::nazwa(p) == OsStr::new("uv")
            && let Some(cache) = p.parent()
        {
            let a = system::abspath(cache.as_os_str())
                .ok()
                .map(|x| system::normcase(x.as_os_str()));
            let b = system::abspath(u.cache.as_os_str())
                .ok()
                .map(|x| system::normcase(x.as_os_str()));
            if a.is_some() && a != b {
                u.cache = system::pathlib(cache.as_os_str());
            }
        }
    }
    Ok(u)
}

fn app_aktywna(u: &sciezki::Uklad, repo: &Path) -> PathBuf {
    let biez = srodowisko::biezace(u);
    if let Value::Object(m) = &biez
        && let Some(Value::String(app)) = m.get("app")
        && !app.is_empty()
    {
        let p = PathBuf::from(app.as_str());
        if p.join("jarvo").join("start.py").is_file() {
            return system::pathlib(p.as_os_str());
        }
    }
    repo.to_path_buf()
}

fn czytaj_json_dict(p: &Path) -> Map<String, Value> {
    let Ok(tekst) = przenosne::czytaj_tekst(p, Kodowanie::Utf8Sig, 1) else {
        return Map::new();
    };
    match serde_json::from_str::<Value>(&tekst) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn rutyny_ids(app: &Path) -> Result<Vec<String>, ()> {
    let plik = app.join("profiles").join("jarvo").join("cron").join("jobs.yaml");
    let tekst = match fs::read(&plik) {
        Ok(bajty) => {
            let s = String::from_utf8(bajty).map_err(|_| ())?;
            przenosne::nowe_linie(&s).into_owned()
        }
        Err(_) => String::new(),
    };
    let mut ids: Vec<String> = Vec::new();
    for caps in ID_RUTYNY_RE.captures_iter(&tekst) {
        if let Some(m) = caps.get(1) {
            let s = m.as_str().to_owned();
            if !ids.contains(&s) {
                ids.push(s);
            }
        }
    }
    if ids.is_empty() {
        Ok(RUTYNY_DOMYSLNE.iter().map(|s| (*s).to_owned()).collect())
    } else {
        Ok(ids)
    }
}

fn uruchamialna(job: &Map<String, Value>) -> bool {
    let enabled = job.get("enabled").is_none_or(prawdziwa);
    let stan = match job.get("state") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let stan = system::py_strip(&stan);
    let paused_at = job.get("paused_at").is_some_and(prawdziwa);
    enabled && stan != "paused" && !paused_at
}

fn stan_rutyn(u: &sciezki::Uklad, app: &Path) -> Result<Vec<WpisRutyny>, ()> {
    let plik = u.dane.join("profiles").join("jarvo").join("cron").join("jobs.json");
    let dane = czytaj_json_dict(&plik);
    let mut zadania: HashMap<String, Map<String, Value>> = HashMap::new();
    if let Some(jobs_val) = dane.get("jobs")
        && prawdziwa(jobs_val)
    {
        match jobs_val {
            Value::Array(lista) => {
                for j in lista {
                    if let Value::Object(m) = j {
                        let id = m
                            .get("id")
                            .map(tekst_pythona)
                            .unwrap_or_else(|| "None".to_owned());
                        zadania.insert(id, m.clone());
                    }
                }
            }
            Value::String(_) | Value::Object(_) => {}
            _ => return Err(()),
        }
    }
    let ids = rutyny_ids(app)?;
    let mut lista = Vec::with_capacity(ids.len());
    for id in ids {
        match zadania.get(&id) {
            None => lista.push(WpisRutyny {
                id,
                jest: false,
                wlaczona: false,
                biegla: false,
            }),
            Some(j) => lista.push(WpisRutyny {
                id,
                jest: true,
                wlaczona: uruchamialna(j),
                biegla: j.get("last_run_at").is_some_and(prawdziwa),
            }),
        }
    }
    Ok(lista)
}

fn rutyny_czekaja(u: &sciezki::Uklad, app: &Path) -> Result<bool, ()> {
    let lista = stan_rutyn(u, app)?;
    let jest: Vec<&WpisRutyny> = lista.iter().filter(|r| r.jest).collect();
    if jest.is_empty() || jest.iter().any(|r| r.wlaczona || r.biegla) {
        return Ok(false);
    }
    let zapis = czytaj_json_dict(&u.jarvo_dane().join("state").join("rutyny.json"));
    Ok(!zapis.contains_key("wlaczone"))
}

fn bez_tokenu(tekst: &str) -> String {
    BEZ_TOKENU_RE.replace_all(tekst, "***").into_owned()
}

fn koncowka(tekst: &str, znaki: usize) -> String {
    let liczba = tekst.chars().count();
    if liczba <= znaki {
        tekst.to_owned()
    } else {
        tekst.chars().skip(liczba - znaki).collect()
    }
}

fn uruchom_hermes_cron(argv: &[String], env: &[(String, String)], cwd: &Path) -> (i32, String) {
    if argv.is_empty() {
        return (1, String::new());
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .env_clear()
        .current_dir(cwd)
        .stdin(Stdio::null());
    for (k, v) in env {
        cmd.env(k, v);
    }
    match proces::proba(&mut cmd, Duration::from_secs(120)) {
        Ok(Some(out)) => {
            let tekst = format!("{}{}", proces::tekst(&out.stdout), proces::tekst(&out.stderr));
            (proces::kod(out.status), system::py_strip(&tekst).to_owned())
        }
        Ok(None) => (1, "Command timed out after 120 seconds".to_owned()),
        Err(e) => (1, e.to_string()),
    }
}

fn env_procesu() -> Value {
    let mut m = Map::new();
    for (k, v) in std::env::vars_os() {
        m.insert(
            k.to_string_lossy().into_owned(),
            Value::String(v.to_string_lossy().into_owned()),
        );
    }
    Value::Object(m)
}

fn przelacz_rutyny(u: &sciezki::Uklad, app: &Path) -> Result<Option<Value>, ()> {
    let biez = srodowisko::biezace(u);
    let checkout = biez
        .get("hermes")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let Some(checkout) = checkout else {
        return Err(());
    };
    let python = srodowisko::hermes_python(&checkout);
    if !python.is_file() {
        return Err(());
    }
    let ids: Vec<String> = stan_rutyn(u, app)?
        .into_iter()
        .filter(|r| r.jest)
        .map(|r| r.id)
        .collect();
    if ids.is_empty() {
        return Err(());
    }
    let env_val = srodowisko::srodowisko(u, &env_procesu(), None, None, None).map_err(|_| ())?;
    let Value::Object(mut env_map) = env_val else {
        return Err(());
    };
    env_map.remove("HERMES_YOLO_MODE");
    let env_pary: Vec<(String, String)> = env_map
        .into_iter()
        .map(|(k, v)| {
            let tekst = match v {
                Value::String(s) => s,
                inne => tekst_pythona(&inne),
            };
            (k, tekst)
        })
        .collect();
    let wyniki_kody: Vec<(String, i32, String)> = std::thread::scope(|s| {
        let uchwyty: Vec<_> = ids
            .iter()
            .map(|id| {
                let argv = jarvo_rdzen::hermes::argv_hermesa(
                    checkout.as_path(),
                    &[
                        "-p".to_owned(),
                        "jarvo".to_owned(),
                        "cron".to_owned(),
                        "resume".to_owned(),
                        id.clone(),
                    ],
                );
                let env_ref = env_pary.as_slice();
                let cwd = checkout.as_path();
                let id2 = id.clone();
                s.spawn(move || {
                    let (kod, tekst) = uruchom_hermes_cron(&argv, env_ref, cwd);
                    (id2, kod, tekst)
                })
            })
            .collect();
        uchwyty
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|_| (String::new(), 1, String::new())))
            .collect()
    });
    let mut wyniki = Map::new();
    let mut jest_ok = false;
    for (id, kod, tekst) in wyniki_kody {
        let wartosc = if kod == 0 {
            jest_ok = true;
            "ok".to_owned()
        } else {
            format!("błąd (kod {kod}): {}", koncowka(&bez_tokenu(&tekst), 160))
        };
        wyniki.insert(id, Value::String(wartosc));
    }
    let mut stan = Map::new();
    stan.insert("wlaczone".to_owned(), Value::Bool(true));
    stan.insert(
        "kiedy".to_owned(),
        Value::String(Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()),
    );
    stan.insert("powod".to_owned(), Value::String(POWOD_MOZGU.to_owned()));
    stan.insert("reczne".to_owned(), Value::Bool(false));
    stan.insert("wyniki".to_owned(), Value::Object(wyniki));
    if jest_ok {
        let tekst = format!(
            "{}\n",
            fjson::dumps(&Value::Object(stan.clone()), false, false, Some(1))
        );
        zapisz_atomowo(&u.jarvo_dane().join("state").join("rutyny.json"), tekst.as_bytes(), 0o600, 20)?;
    }
    Ok(Some(Value::Object(stan)))
}

fn wlacz_po_mozgu() -> Result<Option<Value>, ()> {
    let Some(repo) = env_niepuste("JARVO_REPO").map(|s| PathBuf::from(s.as_str())) else {
        return Ok(None);
    };
    if env_niepuste("JARVO_ROOT").is_none()
        || !repo.join("jarvo").join("wiedza_cli.py").is_file()
    {
        return Ok(None);
    }
    let u = uklad_instalacji()?;
    let app = app_aktywna(&u, &repo);
    if !rutyny_czekaja(&u, &app)? {
        return Ok(None);
    }
    przelacz_rutyny(&u, &app)
}

fn rutyny_dzialaja() -> bool {
    let Some(repo) = env_niepuste("JARVO_REPO").map(|s| PathBuf::from(s.as_str())) else {
        return false;
    };
    if env_niepuste("JARVO_ROOT").is_none()
        || !repo.join("jarvo").join("wiedza_cli.py").is_file()
    {
        return false;
    }
    let Ok(u) = uklad_instalacji() else {
        return false;
    };
    let app = app_aktywna(&u, &repo);
    match stan_rutyn(&u, &app) {
        Ok(lista) => lista.iter().any(|r| r.jest && r.wlaczona),
        Err(()) => false,
    }
}

fn gotowosc_calosc(stan: &Stan) -> Value {
    let profil = stan.home.join("profiles").join("jarvo");
    let user_md = stan
        .jarvo_dir
        .join("knowledge")
        .join("user")
        .join("USER.md");
    let pierwsza = stan
        .home
        .join("jarvo")
        .join("state")
        .join("pierwsza-sesja.json");
    let wlasciciel = profil_wlasciciela(&user_md);
    let model = stan_modelu(&profil);
    let brama = brama_stan(stan.home.as_path(), stan.api_base.as_str());
    let pierwsza_id = pierwsza_sesja_id(&pierwsza).unwrap_or_default();
    let rutyny = rutyny_dzialaja();
    let historia = historia(stan.home.as_path(), &pierwsza);
    let mut got = Map::new();
    got.insert("model".to_owned(), model);
    got.insert("brama".to_owned(), Value::String(brama));
    got.insert("profil_wlasciciela".to_owned(), Value::Bool(wlasciciel));
    got.insert("pierwsza_sesja".to_owned(), Value::String(pierwsza_id));
    got.insert("rutyny".to_owned(), Value::Bool(rutyny));
    got.insert("historia".to_owned(), Value::Bool(historia));
    Value::Object(got)
}

// ------------------------------------------------------------------------------------------- ciało i błędy

fn naglowek_latin1(naglowki: &HeaderMap, nazwa: &str) -> String {
    match naglowki.get(nazwa) {
        None => String::new(),
        Some(v) => match v.to_str() {
            Ok(s) => s.to_owned(),
            Err(_) => v.as_bytes().iter().map(|&b| b as char).collect(),
        },
    }
}

fn poprawny_int(s: &str) -> bool {
    let s = system::py_strip(s);
    let mut znaki = s.chars().peekable();
    if matches!(znaki.peek().copied(), Some('+') | Some('-')) {
        znaki.next();
    }
    let mut ostatnia_cyfra = false;
    let mut jakakolwiek = false;
    while let Some(c) = znaki.next() {
        if c == '_' {
            if !ostatnia_cyfra || znaki.peek().copied().and_then(fjson::wartosc_cyfry).is_none() {
                return false;
            }
            ostatnia_cyfra = false;
        } else if fjson::wartosc_cyfry(c).is_some() {
            ostatnia_cyfra = true;
            jakakolwiek = true;
        } else {
            return false;
        }
    }
    jakakolwiek && ostatnia_cyfra
}

fn dlugosc_ciala(s: &str) -> i128 {
    if s.is_empty() {
        return 0;
    }
    if let Some(v) = fjson::parsuj::<i128>(s) {
        return v;
    }
    if poprawny_int(s) {
        if system::py_strip(s).starts_with('-') {
            i128::MIN
        } else {
            i128::MAX
        }
    } else {
        0
    }
}

fn parsuj_json(bajty: &[u8]) -> Option<Value> {
    if let Ok(v) = serde_json::from_slice::<Value>(bajty) {
        return Some(v);
    }
    let tekst = std::str::from_utf8(bajty).ok()?;
    let b = tekst.as_bytes();
    let mut out = String::with_capacity(tekst.len());
    let mut i = 0usize;
    let mut w_napisie = false;
    let mut po_ukosniku = false;
    while i < b.len() {
        let c = tekst[i..].chars().next()?;
        if w_napisie {
            out.push(c);
            if po_ukosniku {
                po_ukosniku = false;
            } else if c == '\\' {
                po_ukosniku = true;
            } else if c == '"' {
                w_napisie = false;
            }
            i += c.len_utf8();
            continue;
        }
        if c == '"' {
            w_napisie = true;
            out.push(c);
            i += 1;
            continue;
        }
        let reszta = &tekst[i..];
        let token = if reszta.starts_with("-Infinity") {
            Some("-Infinity")
        } else if reszta.starts_with("Infinity") {
            Some("Infinity")
        } else if reszta.starts_with("NaN") {
            Some("NaN")
        } else {
            None
        };
        if let Some(token) = token {
            let przed_ok =
                i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'\n' | b'\r' | b'[' | b'{' | b',' | b':');
            let koniec = i + token.len();
            let po_ok = koniec >= b.len()
                || matches!(b[koniec], b' ' | b'\t' | b'\n' | b'\r' | b']' | b'}' | b',' | b':');
            if przed_ok && po_ok {
                out.push_str("{\"\\u0000jarvo_niefinit\":true}");
                i = koniec;
                continue;
            }
        }
        out.push(c);
        i += c.len_utf8();
    }
    serde_json::from_str(&out).ok()
}

fn czy_niefinit(v: &Value) -> bool {
    v.as_object().is_some_and(|m| {
        m.len() == 1
            && m.get("\u{0}jarvo_niefinit")
                .is_some_and(|x| x.as_bool() == Some(true))
    })
}

async fn czytaj_cialo(naglowki: &HeaderMap, cialo: Body, maks: usize) -> Result<Value, Response> {
    let typ = naglowek_latin1(naglowki, "content-type");
    let typ = typ.split(';').next().unwrap_or("");
    if system::py_strip(typ).to_lowercase() != "application/json" {
        return Err(crate::blad(415, "zly_typ", ZLY_TYP_PL, ZLY_TYP_EN));
    }
    let dlugosc = dlugosc_ciala(&naglowek_latin1(naglowki, "content-length"));
    if dlugosc > maks as i128 {
        return Err(za_duze());
    }
    let bajty = match to_bytes(cialo, maks).await {
        Ok(b) => b,
        Err(_) => return Err(za_duze()),
    };
    if bajty.is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    match parsuj_json(&bajty) {
        Some(v) => Ok(v),
        None => Err(blad_zle_dane("")),
    }
}

fn waliduj_klucz(v: &Value) -> Result<KluczDane, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let klucz = match mapa.get("klucz") {
        Some(Value::String(s)) if (1..=400).contains(&s.chars().count()) => s.clone(),
        _ => return Err("klucz".to_owned()),
    };
    let dostawca = match mapa.get("dostawca") {
        None => String::new(),
        Some(Value::String(s)) if s.chars().count() <= 64 => s.clone(),
        Some(_) => return Err("dostawca".to_owned()),
    };
    Ok(KluczDane { klucz, dostawca })
}

fn waliduj_cli(v: &Value) -> Result<CliDane, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let dostawca = match mapa.get("dostawca") {
        Some(Value::String(s)) if (1..=64).contains(&s.chars().count()) => s.clone(),
        _ => return Err("dostawca".to_owned()),
    };
    Ok(CliDane { dostawca })
}

fn waliduj_pusty_model(v: &Value) -> Result<(), String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    if v.as_object().is_none() {
        return Err(String::new());
    }
    Ok(())
}

fn blad_zle_dane(pole: &str) -> Response {
    let (pl, en) = if pole.is_empty() {
        (
            "Niepoprawne dane (treść).".to_owned(),
            "Invalid data (body).".to_owned(),
        )
    } else {
        (format!("Niepoprawne dane ({pole})."), format!("Invalid data ({pole})."))
    };
    let mut blad = Map::new();
    blad.insert("kod".to_owned(), Value::String("zle_dane".to_owned()));
    blad.insert("komunikat".to_owned(), Value::String(pl));
    blad.insert("komunikat_en".to_owned(), Value::String(en));
    blad.insert("pole".to_owned(), Value::String(pole.to_owned()));
    let mut out = Map::new();
    out.insert("blad".to_owned(), Value::Object(blad));
    crate::odpowiedz_json(422, &Value::Object(out))
}

fn za_duze() -> Response {
    crate::blad(413, "za_duze", ZA_DUZE_PL, ZA_DUZE_EN)
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}
