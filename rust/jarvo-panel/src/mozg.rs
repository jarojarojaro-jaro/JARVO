//! Mózg floty z aplikacji Jarvo (`hq/plugin/mozg.py` i trasy z `hq/plugin/trasy_aplikacji.py`):
//! `GET /app/klucz`, `POST /app/klucz`, `GET /app/mozg/narzedzia`, `POST /app/mozg/cli` i
//! `POST /app/mozg/chatgpt` bez prefiksu wtyczki. Rodzic dokłada prefiks, klucz panelu i globalny CSRF zapisu.
//! `home` to korzeń `HERMES_HOME`; katalog Jarva z `JARVO_DATA_DIR`. Wszystko poza rejestrem Hermesa,
//! próbą ACP i statusem logowania Hermesa jest liczone w Ruście.

use crate::aplikacja::{
    BRAMA_PO_OK_S, HISTORIA_WATKI, brama_mloda, czas_teraz, dostawca, pierwsza_sesja, stan_bramy_wstaje, stan_modelu,
    wlasciciel_sciezka, zdrowie_bramy,
};
use crate::cialo;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::Local;
use jarvo_fundament::json as fjson;
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki;
use jarvo_fundament::system;
use jarvo_fundament::tekst as ftekst;
use jarvo_install_fleet::envfile::{self, RejestrKluczy};
use jarvo_logika_instalacji::{local_ai, srodowisko};
use jarvo_logika_panelu::hq_hq_core;
use regex::Regex;
use serde_json::{Map, Value, json};
use serde_yaml::Value as Yaml;
use tokio::task::spawn_blocking;

const NARZEDZIA_S: f64 = 300.0;
const HISTORIA_DNI: f64 = 7.0;
const CHATGPT: &str = "openai-codex";
const POWOD_MOZGU: &str = "mózg podłączony";
const RUTYNY_DOMYSLNE: [&str; 4] = [
    "jarvo-patrol",
    "jarvo-daily-brief",
    "jarvo-weekly-review",
    "jarvo-knowledge-freshness",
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
static ID_RUTYNY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^\s*-\s*id:\s*["']?([A-Za-z0-9_.-]+)"#).expect("wzór id rutyny"));
static BEZ_TOKENU_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d{5,16}:[A-Za-z0-9_-]{30,64}").expect("wzór tokenu w komunikacie"));
static BRAMA_OK_AT: Mutex<Option<f64>> = Mutex::new(None);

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
        api_base: Arc::new(crate::brama::adres_api(&home)),
        home: Arc::new(home),
        jarvo_dir: Arc::new(jarvo_dir),
        fleet: Arc::new(fleet),
        stan_wyboru: Arc::new(stan_wyboru),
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
            if prawdziwa(v) { tekst_pythona(v) } else { String::new() }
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
    crate::limity::po_zapisie();
    let stan2 = stan.clone();
    let gotowosc = match spawn_blocking(move || po_zmianie_mozgu(&stan2.home, &stan2.jarvo_dir, &stan2.api_base)).await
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

/// Brak modułu Hermesa: jak ImportError w `mozg.py`.
fn brak_hermesa(blad: &str) -> bool {
    matches!(blad, "ModuleNotFoundError" | "ImportError")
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
    let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 1).map_err(|_| BladOperacji::Wewnetrzny)?;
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
        "commandcode" | "commandcode-anthropic" => Some("https://api.commandcode.ai/alpha/billing/credits"),
        "copilot" => Some("https://api.github.com/user"),
        _ => None,
    }
}

fn sprawdzenie_klucza(d: &Value, klucz: &str) -> Result<Sprawdzenie, ()> {
    let obj = d.as_object().ok_or(())?;
    let id = obj.get("id").and_then(Value::as_str).ok_or(())?;
    let mut url = obj.get("modele_url").and_then(Value::as_str).ok_or(())?.to_owned();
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

/// Model lokalny jest domyślny, a ktoś z floty dalej na nim pracuje albo ma nieczytelny profil: flota nie przeszła do
/// chmury albo przejście przerwał błąd zapisu.
fn flota_na_lokalnym(home: &Path, flota: &Value) -> bool {
    let domyslny =
        crate::lokalne::uklad_panelu().is_some_and(|u| local_ai::ustawienie(&u).get("domyslny").is_some_and(prawdziwa));
    domyslny
        && (flota["agents"].as_array().into_iter().flatten())
            .filter_map(|a| a["name"].as_str())
            .map(|nazwa| home.join("profiles").join(nazwa))
            .filter(|profil| profil.join("config.yaml").exists())
            .any(|profil| matches!(dostawca(&profil).0.as_str(), "" | local_ai::KLUCZ))
}

/// Każda droga floty do chmury w panelu kończy się tutaj: aktualizacja nie może wrócić do modelu z tego komputera.
fn zdejmij_model_lokalny() -> Result<(), BladOperacji> {
    crate::lokalne::uklad_panelu().map_or(Ok(()), |u| {
        local_ai::zdejmij_domyslny(&u).map_err(|_| BladOperacji::Mozg("zapis"))
    })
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
    // domyślny z budowy floty nie zna przełączenia zrobionego po niej, a zapisany wybór nie zna modelu lokalnego
    // (`jarvo_local_ai::wlacz` zmienia same profile), więc rozstrzyga też to, na czym Jarvo naprawdę pracuje
    let ten_sam = !flota_na_lokalnym(&k.home, &k.flota)
        && dostawca(&k.home.join("profiles").join("jarvo")).0 == id
        && match wybrany_dostawca(&k.stan_wyboru, k.build_json.as_deref()) {
            Some(wybrany) => wybrany == id,
            None => modele.and_then(|m| m.get("domyslny")).is_some_and(|v| v == &id_val),
        };
    (|| -> Result<(), BladOperacji> {
        let zmienna = match obj.get("zmienna") {
            Some(Value::String(s)) => s.as_str(),
            _ => return Err(BladOperacji::Mozg("zapis")),
        };
        ustaw_zmienna(&k.home.join(".env"), zmienna, &k.klucz, true).map_err(|()| BladOperacji::Mozg("zapis"))?;
        let nadpisz: HashSet<String> = if zmienna.is_empty() {
            HashSet::new()
        } else {
            HashSet::from([zmienna.to_owned()])
        };
        let rejestr = rejestr_kluczy().map_err(|()| BladOperacji::Mozg("zapis"))?;
        envfile::share_keys_z_rejestrem(&k.home, &nadpisz, &rejestr).map_err(|_| BladOperacji::Mozg("zapis"))?;
        if !ten_sam {
            przelacz(&k.home, &k.flota, &id, Some(&k.zestaw)).map_err(|e| match e {
                BladPrzelaczenia::Mozg(kod) => BladOperacji::Mozg(kod),
                BladPrzelaczenia::Inny => BladOperacji::Mozg("zapis"),
            })?;
            zapisz_wybor(
                &k.stan_wyboru,
                &id,
                k.build_json.as_deref(),
                if z_floty { None } else { Some(&k.zestaw) },
            )
            .map_err(|()| BladOperacji::Mozg("zapis"))?;
        }
        zdejmij_model_lokalny()
    })()?;
    let nazwa =
        k.d.as_object()
            .and_then(|m| m.get("nazwa"))
            .cloned()
            .ok_or(BladOperacji::Wewnetrzny)?;
    Ok(WynikPodlaczenia {
        dostawca: id_val,
        nazwa,
    })
}

fn podlacz_cli_operacja(stan: &Stan, pid: &str, narzedzia: &[Value]) -> Result<WynikPodlaczenia, BladOperacji> {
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
    let zestaw = zestaw_dla(&flota, &Value::Object(zapytanie)).map_err(|()| BladOperacji::Wewnetrzny)?;
    let modele = modele_flota(&flota).map_err(|()| BladOperacji::Wewnetrzny)?;
    let zestawy = zestawy_flota(modele).map_err(|()| BladOperacji::Wewnetrzny)?;
    let z_floty = zestawy.is_some_and(|m| m.contains_key(pid));
    (|| -> Result<(), BladOperacji> {
        przelacz(stan.home.as_path(), &flota, pid, zestaw.as_ref()).map_err(|e| match e {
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
        zdejmij_model_lokalny()
    })()?;
    let nazwa = d
        .as_object()
        .and_then(|m| m.get("nazwa"))
        .cloned()
        .ok_or(BladOperacji::Wewnetrzny)?;
    Ok(WynikPodlaczenia {
        dostawca: Value::String(pid.to_owned()),
        nazwa,
    })
}

fn podlacz_chatgpt_operacja(stan: &Stan) -> Result<WynikPodlaczenia, BladOperacji> {
    let flota = czytaj_flote(stan.fleet.as_path())?;
    przelacz(stan.home.as_path(), &flota, CHATGPT, None).map_err(|e| match e {
        BladPrzelaczenia::Mozg(kod) => BladOperacji::Mozg(kod),
        BladPrzelaczenia::Inny => BladOperacji::Mozg("zapis"),
    })?;
    zapisz_wybor(stan.stan_wyboru.as_path(), CHATGPT, stan.build_json.as_deref(), None)
        .map_err(|()| BladOperacji::Mozg("zapis"))?;
    zdejmij_model_lokalny()?;
    Ok(WynikPodlaczenia {
        dostawca: Value::String(CHATGPT.to_owned()),
        nazwa: Value::String("ChatGPT".to_owned()),
    })
}

fn status_czatgpt(home: &Path) -> bool {
    let dane = json!({"home": tekst_sciezki(home), "dostawca": CHATGPT});
    match crate::hermes::wywolaj("status", dane) {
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
            &format!("{pl_n} nie przyjął tego klucza. Sprawdź, czy jest cały i aktywny."),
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
    let mut lista = pobierz_narzedzia()?;
    lista.retain(|n| n.get("id").and_then(Value::as_str).and_then(sprawdz_cli).is_some());
    Ok(lista)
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
        let lista = sprawdz_narzedzia().ok();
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
        let idx = reszta.find(|c: char| !system::py_isspace(c)).unwrap_or(reszta.len());
        let reszta = &reszta[idx..];
        let wartosc = reszta.strip_prefix('=')?;
        Some((nazwa, wartosc))
    }
    let idx = linia.find(|c: char| !system::py_isspace(c)).unwrap_or(linia.len());
    let rest = &linia[idx..];
    if let Some(after) = rest.strip_prefix("export") {
        let ws = after.find(|c: char| !system::py_isspace(c)).unwrap_or(after.len());
        if ws > 0
            && let Some(wynik) = sprobuj(&after[ws..])
        {
            return Some(wynik);
        }
    }
    sprobuj(rest)
}

/// Bez Hermesa zostają same końcówki nazw.
fn rejestr_kluczy() -> Result<RejestrKluczy, ()> {
    let m = match crate::hermes::wywolaj("mozg_shareable_names", json!({})) {
        Ok(Value::Object(m)) => m,
        Err(e) if brak_hermesa(&e) => return Ok(RejestrKluczy::default()),
        _ => return Err(()),
    };
    let nazwy = |pole: &str| -> Result<HashSet<String>, ()> {
        let lista = m.get(pole).and_then(Value::as_array).ok_or(())?;
        lista.iter().map(|x| x.as_str().map(str::to_owned).ok_or(())).collect()
    };
    Ok(RejestrKluczy {
        wspolne: nazwy("nazwy")?,
        zablokowane: nazwy("zablokowane")?,
    })
}

pub(crate) fn ustaw_zmienna(env: &Path, nazwa: &str, wartosc: &str, flota: bool) -> Result<(), ()> {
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
    if !cfg_path.exists() {
        return Ok(false);
    }
    // ten sam zamek biorą Hermes i wdrożenie floty przy zapisie configu
    let _zamek = przenosne::Zamek::new(&cfg_path.with_file_name("config.yaml.lock"), true)
        .zajmij(&mut || Ok(()))
        .map_err(|_| ())?;
    let tekst = przenosne::czytaj_tekst(cfg_path, Kodowanie::Utf8, 1).map_err(|_| ())?;
    let puste = tekst.trim().is_empty()
        || ftekst::linie(&tekst).iter().all(|l| {
            let t = system::py_strip(l);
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
        .filter(|m| m.get("provider").is_some_and(prawdziwa) && m.get("model").is_some_and(prawdziwa));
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
    if ustaw_profil(&home.join("config.yaml"), dostawca, &zv, Some("fast"), None, None, true)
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

/// Dostawca zapisany przez `zapisz_wybor`; `None` bez wyboru albo gdy unieważniło go nowsze `JARVO_MODEL_PROVIDER`
/// (ta sama zasada co w budowie floty, `apply_app_choice`).
fn wybrany_dostawca(stan: &Path, build_json: Option<&Path>) -> Option<String> {
    let wybor = fjson::wczytaj_json(stan);
    let nad = wybor.get("nad").filter(|v| !v.is_null());
    if nad.is_some() && nad != build_json.and_then(nad_z_buildu).as_ref() {
        return None;
    }
    wybor
        .get("dostawca")?
        .as_str()
        .filter(|d| !d.is_empty())
        .map(str::to_owned)
}

fn zapisz_wybor(stan: &Path, dostawca: &str, build_json: Option<&Path>, zestaw: Option<&Value>) -> Result<(), ()> {
    let nad = build_json.and_then(nad_z_buildu);
    let mut wybor = Map::new();
    wybor.insert("dostawca".to_owned(), Value::String(dostawca.to_owned()));
    wybor.insert("nad".to_owned(), nad.unwrap_or(Value::Null));
    wybor.insert(
        "kiedy".to_owned(),
        Value::String(
            chrono::DateTime::<Local>::from(crate::teraz())
                .format("%Y-%m-%dT%H:%M:%S%z")
                .to_string(),
        ),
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

fn historia(home: &Path, pierwsza: &Path) -> bool {
    if pierwsza_sesja(pierwsza).is_some() {
        return true;
    }
    if std::env::var("JARVO_HQ_SILNIK").ok().as_deref() == Some("0") {
        return false;
    }
    let Ok(db) = crate::rozmowy::baza(home) else {
        return false;
    };
    db.watki_z_odpowiedzia(db.polaczenie(), czas_teraz() - HISTORIA_DNI * 86400.0, HISTORIA_WATKI)
        .is_ok_and(|n| n >= HISTORIA_WATKI)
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

fn app_aktywna(u: &sciezki::Uklad, repo: &Path) -> PathBuf {
    let biez = srodowisko::biezace(u);
    if let Value::Object(m) = &biez
        && let Some(Value::String(app)) = m.get("app")
        && !app.is_empty()
    {
        let p = PathBuf::from(app.as_str());
        if crate::jarvo_bin::jest_katalog_jarva(&p) {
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
                        let id = m.get("id").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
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
    cmd.args(&argv[1..]).env_clear().current_dir(cwd).stdin(Stdio::null());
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
                let argv = jarvo_logika_instalacji::hermes::argv_hermesa(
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
        Value::String(
            chrono::DateTime::<Local>::from(crate::teraz())
                .format("%Y-%m-%dT%H:%M:%S")
                .to_string(),
        ),
    );
    stan.insert("powod".to_owned(), Value::String(POWOD_MOZGU.to_owned()));
    stan.insert("reczne".to_owned(), Value::Bool(false));
    stan.insert("wyniki".to_owned(), Value::Object(wyniki));
    if jest_ok {
        let tekst = format!(
            "{}\n",
            fjson::dumps(&Value::Object(stan.clone()), false, false, Some(1))
        );
        zapisz_atomowo(
            &u.jarvo_dane().join("state").join("rutyny.json"),
            tekst.as_bytes(),
            0o600,
            20,
        )?;
    }
    Ok(Some(Value::Object(stan)))
}

fn wlacz_po_mozgu() -> Result<Option<Value>, ()> {
    let Some(repo) = env_niepuste("JARVO_REPO").map(|s| PathBuf::from(s.as_str())) else {
        return Ok(None);
    };
    if env_niepuste("JARVO_ROOT").is_none() || !crate::jarvo_bin::jest_katalog_jarva(&repo) {
        return Ok(None);
    }
    let u = crate::lokalne::uklad_instalacji().ok_or(())?;
    let app = app_aktywna(&u, &repo);
    if !rutyny_czekaja(&u, &app)? {
        return Ok(None);
    }
    przelacz_rutyny(&u, &app)
}

pub(crate) fn rutyny_dzialaja() -> bool {
    let Some(repo) = env_niepuste("JARVO_REPO").map(|s| PathBuf::from(s.as_str())) else {
        return false;
    };
    if env_niepuste("JARVO_ROOT").is_none() || !crate::jarvo_bin::jest_katalog_jarva(&repo) {
        return false;
    }
    let Some(u) = crate::lokalne::uklad_instalacji() else {
        return false;
    };
    let app = app_aktywna(&u, &repo);
    match stan_rutyn(&u, &app) {
        Ok(lista) => lista.iter().any(|r| r.jest && r.wlaczona),
        Err(()) => false,
    }
}

/// Po podłączeniu mózgu: rutyny, które na niego czekały, i gotowość policzona od nowa, bez pamięci `GET /app`.
pub(crate) fn po_zmianie_mozgu(home: &Path, jarvo_dir: &Path, api_base: &str) -> Value {
    let _ = wlacz_po_mozgu();
    let profil = home.join("profiles").join("jarvo");
    let user_md = jarvo_dir.join("knowledge").join("user").join("USER.md");
    let pierwsza = home.join("jarvo").join("state").join("pierwsza-sesja.json");
    let wlasciciel = wlasciciel_sciezka(&user_md)["imie"].as_str() != Some("");
    let model = stan_modelu(&profil);
    let brama = brama_stan(home, api_base);
    let pierwsza_id = pierwsza_sesja(&pierwsza)
        .and_then(|mut m| m.remove("watek_id"))
        .unwrap_or_else(|| Value::String(String::new()));
    let rutyny = rutyny_dzialaja();
    let historia = historia(home, &pierwsza);
    let mut got = Map::new();
    got.insert("model".to_owned(), model);
    got.insert("brama".to_owned(), Value::String(brama));
    got.insert("profil_wlasciciela".to_owned(), Value::Bool(wlasciciel));
    got.insert("pierwsza_sesja".to_owned(), pierwsza_id);
    got.insert("rutyny".to_owned(), Value::Bool(rutyny));
    got.insert("historia".to_owned(), Value::Bool(historia));
    Value::Object(got)
}

// ------------------------------------------------------------------------------------------- ciało i błędy

async fn czytaj_cialo(naglowki: &HeaderMap, cialo: Body, maks: usize) -> Result<Value, Response> {
    cialo::json(naglowki, cialo, maks)
        .await?
        .ok_or_else(|| blad_zle_dane(""))
}

fn waliduj_klucz(v: &Value) -> Result<KluczDane, String> {
    if cialo::czy_niefinit(v) {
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
    if cialo::czy_niefinit(v) {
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
    if cialo::czy_niefinit(v) {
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

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

#[cfg(all(test, unix))]
mod testy {
    use super::*;
    use jarvo_fundament::{blad::Blad, sciezki::Uklad};
    use jarvo_logika_instalacji::flota::{OpcjeFloty, ZaleznosciFloty, zainstaluj_flote};
    use std::os::unix::fs::PermissionsExt;

    /// Pomocnik Hermesa i układ instalacji są w zmiennych procesu, więc próba idzie w osobnym; `None` w procesie testów.
    /// Bez `instalacja` panel działa jak uruchomiony ręcznie, a domyślny katalog Jarva i tak jest w katalogu próby.
    fn w_osobnym_procesie(nazwa: &str, instalacja: bool) -> Option<PathBuf> {
        if let Some(dom) = std::env::var_os("JARVO_PROBA_WYBORU") {
            return Some(PathBuf::from(dom));
        }
        let dom = tempfile::tempdir().unwrap();
        let pomocnik = dom.path().join("pomocnik");
        fs::write(
            &pomocnik,
            r#"#!/bin/sh
while read -r x; do
  case $x in
    (*mozg_sprawdz_cli*) echo '{"wynik": {"modele": ["m"]}}' ;;
    (*) echo '{"blad": "ImportError"}' ;;
  esac
done
"#,
        )
        .unwrap();
        fs::set_permissions(&pomocnik, fs::Permissions::from_mode(0o755)).unwrap();
        let mut proba = std::process::Command::new(std::env::current_exe().unwrap());
        proba
            .args(["--exact", nazwa, "--nocapture"])
            .env("JARVO_PROBA_WYBORU", dom.path())
            .env("JARVO_HERMES_PYTHON", &pomocnik)
            .env("HOME", dom.path())
            .env("XDG_DATA_HOME", dom.path())
            .env_remove("JARVO_ROOT")
            .env_remove("JARVO_REPO");
        if instalacja {
            proba
                .env("JARVO_ROOT", dom.path())
                .env("JARVO_REPO", Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
        }
        let wynik = proba.output().unwrap();
        assert!(wynik.status.success(), "{}", String::from_utf8_lossy(&wynik.stderr));
        None
    }

    /// Panel pyta o plan nowego dostawcy zaraz po zapisie: limity sprzed zapisu nie mogą wrócić jako świeże.
    #[test]
    fn po_zmianie_dostawcy_limity_sprzed_zapisu_znikaja() {
        let Some(dom) = w_osobnym_procesie("mozg::testy::po_zmianie_dostawcy_limity_sprzed_zapisu_znikaja", false)
        else {
            return;
        };
        let home = dom.join("dane");
        let limity = crate::limity::z_wynikiem(&home, json!({"plany": {"hermes": {"commandcode": "GOAT"}}, "czas": 1}));
        let stan = Stan {
            jarvo_dir: Arc::new(home.join("jarvo")),
            fleet: Arc::new(home.join("fleet.json")),
            stan_wyboru: Arc::new(home.join("wybor.json")),
            home: Arc::new(home),
            api_base: Arc::new("http://127.0.0.1:1".to_owned()),
            build_json: None,
            katalog: Arc::default(),
            zamek_mozgu: Arc::default(),
            narzedzia: Arc::default(),
        };
        let wynik = WynikPodlaczenia {
            dostawca: json!("openrouter"),
            nazwa: json!("OpenRouter"),
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        assert_eq!(rt.block_on(po_podlaczeniu(&stan, wynik)).status(), 200);
        assert_eq!(limity(), json!({}));
    }

    /// Próg historii jest liczony z bazy przy każdym pytaniu, a rutyny włączają się raz, tymi samymi poleceniami co
    /// `jarvo rutyny on`.
    #[test]
    fn po_podlaczeniu_modelu_rusza_historia_i_rutyny() {
        let Some(dom) = w_osobnym_procesie("mozg::testy::po_podlaczeniu_modelu_rusza_historia_i_rutyny", true) else {
            return;
        };
        let home = dom.join("dane");
        let pierwsza = dom.join("pierwsza-sesja");
        fs::create_dir_all(home.join("jarvo/state")).unwrap();
        assert!(!historia(&home, &pierwsza));
        let db = rusqlite::Connection::open(home.join("jarvo/state/rozmowy.db")).unwrap();
        for i in 0..HISTORIA_WATKI {
            db.execute_batch(&format!(
                "INSERT INTO watki (id, utworzony_at, aktywnosc_at) VALUES ('w{i}', 1, 1);
                 INSERT INTO przebiegi (id, watek_id, agent, lancuch_id, stan, utworzony_at, idem)
                 VALUES ('p{i}', 'w{i}', 'jarvo', 'l{i}', 'gotowe', 1, 'i{i}');"
            ))
            .unwrap();
        }
        assert!(historia(&home, &pierwsza));

        let python = dom.join("hermes/.venv/bin/python");
        let cron = home.join("profiles/jarvo/cron");
        for k in [python.parent().unwrap(), &cron, &dom.join("program")] {
            fs::create_dir_all(k).unwrap();
        }
        let slad = dom.join("slad");
        fs::write(&python, format!("#!/bin/sh\necho \"$*\" >> '{}'\n", slad.display())).unwrap();
        fs::set_permissions(&python, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(
            dom.join("program/current.json"),
            json!({"hermes": dom.join("hermes")}).to_string(),
        )
        .unwrap();
        fs::write(
            cron.join("jobs.json"),
            r#"{"jobs": [{"id": "jarvo-patrol", "enabled": false, "state": "paused"}]}"#,
        )
        .unwrap();
        let wynik = wlacz_po_mozgu().unwrap().unwrap();
        assert_eq!(wynik["wyniki"], json!({"jarvo-patrol": "ok"}));
        let polecenia = fs::read_to_string(&slad).unwrap();
        assert!(
            polecenia.ends_with("-p jarvo cron resume jarvo-patrol\n"),
            "{polecenia}"
        );
        assert_eq!(polecenia.lines().count(), 1);
        assert_eq!(wlacz_po_mozgu().unwrap(), None);
    }

    #[test]
    fn klucz_dostawcy_z_budowy_przelacza_z_powrotem_po_wyborze_innego() {
        let Some(dom) = w_osobnym_procesie(
            "mozg::testy::klucz_dostawcy_z_budowy_przelacza_z_powrotem_po_wyborze_innego",
            true,
        ) else {
            return;
        };
        let home = dom.join("dane");
        let profil = home.join("profiles/jarvo/config.yaml");
        fs::create_dir_all(profil.parent().unwrap()).unwrap();
        fs::write(&profil, "model:\n  provider: a\n  default: a-moj-wybor\n").unwrap();
        let build_json = dom.join("BUILD.json");
        fs::write(&build_json, r#"{"modele": {"env": null}}"#).unwrap();
        let zestaw = |d: &str| json!({"frontier": format!("{d}-duzy"), "strong": format!("{d}-mocny"), "fast": d});
        let klucz = |d: &str, flota_domyslny: &str| {
            finalizuj_klucz(&KluczDoZapisu {
                home: home.clone(),
                stan_wyboru: dom.join("dostawca-modeli.json"),
                build_json: Some(build_json.clone()),
                flota: json!({
                    "agents": [{"name": "jarvo", "model_tier": "strong"}],
                    "modele": {"domyslny": flota_domyslny, "zestawy": {"a": zestaw("a"), "b": zestaw("b")}},
                }),
                d: json!({"id": d, "nazwa": d.to_uppercase(), "zmienna": format!("{}_API_KEY", d.to_uppercase())}),
                zestaw: zestaw(d),
                klucz: format!("klucz-dostawcy-{d}-0123456789"),
            })
            .unwrap();
            let cfg: Yaml = serde_yaml::from_str(&fs::read_to_string(&profil).unwrap()).unwrap();
            let pole = |p: &str| cfg["model"][p].as_str().unwrap().to_owned();
            (pole("provider"), pole("default"))
        };
        let para = |p: &str, m: &str| (p.to_owned(), m.to_owned());
        // nowy klucz obecnego dostawcy nie rusza modeli ustawionych przez właściciela
        assert_eq!(klucz("a", "a"), para("a", "a-moj-wybor"));
        assert_eq!(klucz("b", "a"), para("b", "b-mocny"));
        // model lokalny przejmuje flotę bez zmiany zapisanego wyboru: klucz tego samego dostawcy wraca do chmury
        let lokalny = || fs::write(&profil, "model:\n  provider: local-ai\n  default: qwen\n").unwrap();
        lokalny();
        assert_eq!(klucz("b", "a"), para("b", "b-mocny"), "dostawca wybrany w aplikacji");
        fs::remove_file(dom.join("dostawca-modeli.json")).unwrap();
        lokalny();
        assert_eq!(klucz("a", "a"), para("a", "a-mocny"), "dostawca z budowy floty");
        assert_eq!(klucz("b", "a"), para("b", "b-mocny"));
        assert_eq!(klucz("a", "a"), para("a", "a-mocny"));
        // budowa z innym JARVO_MODEL_PROVIDER unieważnia wybór z aplikacji: liczy się dostawca z budowy
        fs::write(dom.join("dostawca-modeli.json"), r#"{"dostawca": "a", "nad": "a"}"#).unwrap();
        fs::write(&build_json, r#"{"modele": {"env": "b"}}"#).unwrap();
        fs::write(&profil, "model:\n  provider: b\n  default: b\n").unwrap();
        assert_eq!(klucz("a", "b"), para("a", "a-mocny"));
    }

    /// Cała droga: model lokalny jako domyślny, przejście do chmury, aktualizacja floty.
    #[test]
    fn aktualizacja_floty_po_przejsciu_do_chmury_nie_wraca_do_modelu_lokalnego() {
        let Some(dom) = w_osobnym_procesie(
            "mozg::testy::aktualizacja_floty_po_przejsciu_do_chmury_nie_wraca_do_modelu_lokalnego",
            true,
        ) else {
            return;
        };
        let u = crate::lokalne::uklad_panelu().unwrap();
        assert!(u.stan.starts_with(&dom) && u.dane.starts_with(&dom));
        fs::create_dir_all(&u.stan).unwrap();
        let agenci = ["jarvo".to_owned(), "lowca".to_owned()];
        let config = |agent: &str| u.dane.join("profiles").join(agent).join("config.yaml");
        for agent in &agenci {
            fs::create_dir_all(config(agent).parent().unwrap()).unwrap();
            fs::write(config(agent), "model:\n  provider: klucz\n  default: klucz-m\n").unwrap();
        }
        let dostawcy = || {
            agenci.each_ref().map(|agent| {
                let cfg: Yaml = serde_yaml::from_str(&fs::read_to_string(config(agent)).unwrap()).unwrap();
                cfg["model"]["provider"].as_str().unwrap().to_owned()
            })
        };
        let aktualizuj = || {
            let ustawienia = jarvo_flota::ustawienia_profili(&u, &agenci).unwrap();
            let klucze: Map<String, Value> = (agenci.iter())
                .map(|agent| (agent.clone(), ustawienia["wszystkie"].clone()))
                .collect();
            jarvo_install_fleet::klucze::w_profilach(&u.dane, &Value::Object(klucze)).unwrap();
        };
        let zestaw =
            |d: &str| json!({"frontier": format!("{d}-m"), "strong": format!("{d}-m"), "fast": format!("{d}-m")});
        let flota = json!({
            "agents": agenci.each_ref().map(|a| json!({"name": a, "model_tier": "strong"})),
            "modele": {"domyslny": "klucz", "zestawy": {"klucz": zestaw("klucz"), "cli": zestaw("cli"), CHATGPT: zestaw("gpt")}},
        });
        fs::write(dom.join("fleet.json"), flota.to_string()).unwrap();
        let stan = Stan {
            api_base: Arc::new(String::new()),
            home: Arc::new(u.dane.clone()),
            jarvo_dir: Arc::new(u.dane.join("jarvo")),
            fleet: Arc::new(dom.join("fleet.json")),
            stan_wyboru: Arc::new(dom.join("dostawca-modeli.json")),
            build_json: None,
            katalog: Arc::default(),
            zamek_mozgu: Arc::default(),
            narzedzia: Arc::default(),
        };
        let podlacz_klucz = || {
            finalizuj_klucz(&KluczDoZapisu {
                home: u.dane.clone(),
                stan_wyboru: dom.join("dostawca-modeli.json"),
                build_json: None,
                flota: flota.clone(),
                d: json!({"id": "klucz", "nazwa": "Klucz", "zmienna": "KLUCZ_API_KEY"}),
                zestaw: zestaw("klucz"),
                klucz: "klucz-dostawcy-0123456789".to_owned(),
            })
        };
        let lokalny_domyslny = || {
            let modele = json!({"qwen": {"context_length": 4096}});
            jarvo_local_ai::wlacz(&u, "http://127.0.0.1:9/v1", &modele, false, true).unwrap();
            aktualizuj();
            assert_eq!(
                dostawcy(),
                ["local-ai", "local-ai"],
                "wybrany model lokalny przeżywa aktualizację"
            );
        };
        // zapis jednego profilu nie wyszedł: ponowny klucz kończy przełączanie, a nie tylko tak mówi
        lokalny_domyslny();
        let dobry = fs::read_to_string(config("lowca")).unwrap();
        fs::write(config("lowca"), "model: [\n").unwrap();
        assert!(podlacz_klucz().is_err());
        assert!(podlacz_klucz().is_err(), "profil dalej nieczytelny");
        fs::write(config("lowca"), dobry).unwrap();
        podlacz_klucz().unwrap();
        assert_eq!(dostawcy(), ["klucz", "klucz"], "po przerwanym przełączeniu");
        // ustawienie zostało po dawnym przejściu do chmury: klucz je zdejmuje i nie rusza modelu właściciela
        let wlasny = "model:\n  provider: klucz\n  default: moj-wybor\n";
        fs::write(config("jarvo"), wlasny).unwrap();
        fs::write(u.stan.join(local_ai::PLIK), r#"{"wlaczony": true, "domyslny": true}"#).unwrap();
        podlacz_klucz().unwrap();
        assert_eq!(fs::read_to_string(config("jarvo")).unwrap(), wlasny);
        assert_eq!(local_ai::ustawienie(&u)["domyslny"], json!(false));
        let narzedzia = [json!({"id": "cli", "nazwa": "Narzędzie"})];
        type Przejscie<'a> = &'a dyn Fn() -> Result<WynikPodlaczenia, BladOperacji>;
        let drogi: [(&str, Przejscie); 3] = [
            ("klucz", &podlacz_klucz),
            ("cli", &|| podlacz_cli_operacja(&stan, "cli", &narzedzia)),
            (CHATGPT, &|| podlacz_chatgpt_operacja(&stan)),
        ];
        for (dostawca, przejdz) in drogi {
            lokalny_domyslny();
            przejdz().unwrap();
            assert_eq!(dostawcy(), [dostawca, dostawca]);
            aktualizuj();
            assert_eq!(dostawcy(), [dostawca, dostawca], "po aktualizacji floty");
            // model lokalny dalej jest podłączony, tylko nie domyślny
            let ust = local_ai::ustawienie(&u);
            assert_eq!((&ust["wlaczony"], &ust["model"]), (&json!(true), &json!("qwen")));
        }
    }

    #[test]
    fn panel_bez_instalacji_nie_zmienia_modelu_lokalnego_innego_jarva() {
        let Some(dom) = w_osobnym_procesie(
            "mozg::testy::panel_bez_instalacji_nie_zmienia_modelu_lokalnego_innego_jarva",
            false,
        ) else {
            return;
        };
        let obcy = sciezki::uklad(&jarvo_fundament::otoczenie::Proces).unwrap();
        assert!(obcy.stan.starts_with(&dom), "{}", obcy.stan.display());
        fs::create_dir_all(&obcy.stan).unwrap();
        fs::write(
            obcy.stan.join(local_ai::PLIK),
            r#"{"wlaczony": true, "domyslny": true}"#,
        )
        .unwrap();
        let home = dom.join("reczny");
        fs::create_dir_all(home.join("profiles/jarvo")).unwrap();
        fs::write(home.join("profiles/jarvo/config.yaml"), "model:\n  provider: a\n").unwrap();
        finalizuj_klucz(&KluczDoZapisu {
            home: home.clone(),
            stan_wyboru: dom.join("dostawca-modeli.json"),
            build_json: None,
            flota: json!({"agents": [{"name": "jarvo"}], "modele": {"domyslny": "a"}}),
            d: json!({"id": "b", "nazwa": "B", "zmienna": "B_API_KEY"}),
            zestaw: json!({"frontier": "b", "strong": "b", "fast": "b"}),
            klucz: "klucz-dostawcy-b-0123456789".to_owned(),
        })
        .unwrap();
        assert_eq!(dostawca(&home.join("profiles/jarvo")).0, "b");
        assert_eq!(local_ai::ustawienie(&obcy)["domyslny"], json!(true));
    }

    /// Wdrożenie floty z prawdziwym zapisem profilu (`config_profilu`) i panelem, który w jego środku zmienia mózg.
    /// Budowa bierze dostawcę z pliku wyboru, jak `jarvo skrypt build`.
    struct Wdrozenie<'a> {
        u: &'a Uklad,
        flota: Value,
        klik: Option<&'static str>,
    }

    fn zestaw_proby(d: &str) -> Value {
        json!({"frontier": format!("{d}-duzy"), "strong": format!("{d}-mocny"), "fast": format!("{d}-maly")})
    }

    fn config_z_budowy(d: &str) -> Value {
        json!({
            "model": {"provider": d, "default": format!("{d}-mocny")},
            "delegation": {"provider": d, "model": format!("{d}-maly")},
            "auxiliary": {"jarvo_wiedza": {"model": format!("{d}-duzy")}},
            "fallback_providers": [{"provider": format!("zapas-{d}"), "model": "z"}],
        })
    }

    fn zapisz_plik(plik: &Path, tresc: &Value) {
        fs::create_dir_all(plik.parent().unwrap()).unwrap();
        fs::write(plik, tresc.to_string()).unwrap();
    }

    type Log<'a> = &'a mut dyn FnMut(&str) -> Result<(), Blad>;
    type Przerwanie<'a> = &'a mut dyn FnMut() -> std::io::Result<()>;

    impl ZaleznosciFloty<Blad> for Wdrozenie<'_> {
        fn katalog_kodu(&mut self, u: &Uklad) -> Result<PathBuf, Blad> {
            Ok(u.program.clone())
        }
        fn python_hermesa(&mut self, u: &Uklad) -> Result<(PathBuf, PathBuf), Blad> {
            Ok((u.program.clone(), u.program.join("python")))
        }
        fn python_floty(&mut self, _u: &Uklad, py: &Path) -> Result<PathBuf, Blad> {
            Ok(py.to_path_buf())
        }
        fn pierwsza_instalacja(&mut self, _u: &Uklad) -> Result<bool, Blad> {
            Ok(false)
        }
        fn agenci_buildu(&mut self, _u: &Uklad) -> Result<Vec<String>, Blad> {
            Ok(vec!["jarvo".to_owned()])
        }
        fn ustawienia_profili(&mut self, _u: &Uklad, _agenci: &[String]) -> Result<Value, Blad> {
            Ok(json!({}))
        }
        fn argv_instalacji(
            &mut self,
            _u: &Uklad,
            _app: &Path,
            _python: &Path,
            _pierwsza: bool,
            _wznow_rutyny: bool,
            _ustawienia: Option<&Path>,
        ) -> Result<Vec<String>, Blad> {
            Ok(Vec::new())
        }
        fn przygotuj_powloki(&mut self, _u: &Uklad, _agenci: &[String]) -> Result<(), Blad> {
            Ok(())
        }
        fn wartosci_tokenow(&mut self, _u: &Uklad, _app: &Path, _py: &Path) -> Result<Value, Blad> {
            Ok(json!({}))
        }
        fn lekki_profil_zapewnij(&mut self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(json!({}))
        }
        fn brak_kodu(&mut self, _app: &Path) -> Result<Option<String>, Blad> {
            Ok(None)
        }
        fn wykonaj_build(
            &mut self,
            _app: &Path,
            argv: &[String],
            _env: &[(String, String)],
            _log: Log<'_>,
            _czas: f64,
            _przerwanie: Przerwanie<'_>,
        ) -> Result<(i32, Vec<String>), Blad> {
            let wybor = &argv[argv.iter().position(|a| a == "--wybor-modelu").unwrap() + 1];
            let dostawca = wybrany_dostawca(Path::new(wybor), None).unwrap();
            let build = &self.u.build;
            zapisz_plik(&build.join("profiles/jarvo/config.yaml"), &config_z_budowy(&dostawca));
            zapisz_plik(&build.join("BUILD.json"), &json!({}));
            Ok((0, Vec::new()))
        }
        fn wykonaj_instalacje(
            &mut self,
            app: &Path,
            _argv: &[String],
            _env: &[(String, String)],
            _log: Log<'_>,
            _czas: f64,
            _przerwanie: Przerwanie<'_>,
        ) -> Result<(i32, Vec<String>), Blad> {
            let u = self.u;
            if let Some(d) = self.klik.take() {
                assert!(przelacz(&u.dane, &self.flota, d, None).is_ok());
                zapisz_wybor(&u.dane.join("jarvo/state/dostawca-modeli.json"), d, None, None).unwrap();
            }
            let profil = u.dane.join("profiles/jarvo");
            jarvo_install_fleet::operacje::config_profilu(&u.build.join("profiles/jarvo/config.yaml"), &profil, app)?;
            zapisz_plik(&u.stan.join("flota.json"), &json!({"agenci": ["jarvo"]}));
            Ok((0, Vec::new()))
        }
        fn nakladka_floty(
            &mut self,
            _u: &Uklad,
            _env: &[(String, String)],
            _log: Log<'_>,
            _przerwanie: Przerwanie<'_>,
        ) -> Result<Option<String>, Blad> {
            Ok(None)
        }
    }

    /// Profil i wybór na `teraz`, ostatnia flota z `flota`, a w trakcie wdrożenia klik na `klik`. Zwraca config po
    /// wykonaniu wszystkich próśb o przebudowę i liczbę wdrożeń.
    fn po_wdrozeniach(flota: &str, teraz: &str, klik: &'static str) -> (Value, usize) {
        let t = tempfile::tempdir().unwrap();
        let k = |n: &str| t.path().join(n);
        let u = Uklad {
            root: t.path().to_path_buf(),
            program: k("program"),
            dane: k("dane"),
            stan: k("stan"),
            logi: k("logi"),
            cache: k("cache"),
            build: k("build"),
        };
        let profil = u.dane.join("profiles/jarvo");
        zapisz_plik(&profil.join("config.yaml"), &config_z_budowy(teraz));
        zapisz_plik(
            &profil.join(".jarvo-fleet-model.json"),
            &config_z_budowy(flota)["model"],
        );
        let state = u.dane.join("jarvo/state");
        zapisz_plik(&state.join("dostawca-modeli.json"), &json!({"dostawca": teraz}));
        let zapas = |d: &str| config_z_budowy(d)["fallback_providers"][0].clone();
        let opis_floty = json!({
            "agents": [{"name": "jarvo", "model_tier": "strong", "delegation_tier": "fast"}],
            "modele": {
                "zestawy": {"a": zestaw_proby("a"), "b": zestaw_proby("b")},
                "zapasowe": {"a": zapas("a"), "b": zapas("b")},
            },
        });
        let mut z = Wdrozenie {
            u: &u,
            flota: opis_floty,
            klik: Some(klik),
        };
        let mut ile = 0;
        loop {
            zainstaluj_flote(&u, &[], &mut |_| Ok(()), &OpcjeFloty::default(), &mut z, &mut || Ok(())).unwrap();
            ile += 1;
            if ile == 5 || fs::remove_file(state.join("agenci-request")).is_err() {
                break;
            }
        }
        let config = fs::read_to_string(profil.join("config.yaml")).unwrap();
        (serde_yaml::from_str(&config).unwrap(), ile)
    }

    #[test]
    fn mozg_zmieniony_w_trakcie_wdrozenia_obejmuje_delegacje_wiedze_i_zapas() {
        assert_eq!(po_wdrozeniach("a", "a", "b"), (config_z_budowy("b"), 2));
    }

    #[test]
    fn powrot_do_poprzedniego_mozgu_w_trakcie_wdrozenia_zostaje() {
        assert_eq!(po_wdrozeniach("a", "b", "a"), (config_z_budowy("a"), 2));
    }
}
