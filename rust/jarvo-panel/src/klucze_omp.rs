//! Klucze dostawców i logowanie subskrypcji omp z panelu Rusta: `POST /omp/klucze`,
//! `GET/POST /omp/logowania`, `GET /omp/logowania/{id}`, `POST /omp/logowania/{id}/kod`,
//! `DELETE /omp/logowania/{id}` z `hq/plugin/klucze_omp.py`. Ścieżki bez prefiksu wtyczki;
//! rodzic dokłada prefiks, klucz panelu i globalny CSRF zapisu. `home` to korzeń `HERMES_HOME`,
//! katalog danych Jarva uwzględnia `JARVO_DATA_DIR`.

use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::hq_omp_sesje::{self, BrakZaleznosci, Wpis};
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use percent_encoding::percent_decode_str;
use regex::Regex;
use serde_json::{Map, Value};
use serde_yaml::Value as Yaml;

const SEJF: &str = "omp-klucze";
const CZAS_S: f64 = 15.0;
const LOGOWANIE_S: f64 = 660.0;
const MODELE_MAKS: usize = 40;
const CIALO_MAKS: usize = 64_000;
const LOGOWANIE_CIALO_MAKS: usize = 256;
const KOD_CIALO_MAKS: usize = 8192;
const ODPOWIEDZ_MAKS: usize = 2 * 1024 * 1024;
const LISTA_CZAS_S: f64 = 30.0;
const LISTA_CACHE_S: u64 = 60;
const KATALOG_CZAS_S: u64 = 3600;
const NIEFINIT: &str = "\u{0}jarvo_niefinit";
const RPC_ARGS: [&str; 8] = [
    "--mode",
    "rpc",
    "--no-ui",
    "--no-session",
    "--no-tools",
    "--no-extensions",
    "--no-skills",
    "--no-lsp",
];
const SUBSKRYPCJE: [(&str, &str, &str); 5] = [
    ("anthropic", "Claude", "abonament Claude Pro albo Max"),
    (
        "openai-codex-device",
        "ChatGPT",
        "abonament ChatGPT Plus albo Pro, kod urządzenia",
    ),
    ("xai-oauth", "Grok", "abonament SuperGrok albo X Premium+"),
    ("kimi-code-global", "Kimi Code", "abonament Kimi Code"),
    ("cursor", "Cursor", "konto Cursor"),
];

static NIE_ALFANUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^a-z0-9]+").expect("stały wzorzec"));
static KOD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b([A-Z0-9]{4,}(?:-[A-Z0-9]{3,})+)\b").expect("stały wzorzec")
});
static KLIENT: LazyLock<Result<reqwest::Client, String>> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs_f64(CZAS_S))
        .build()
        .map_err(|e| e.to_string())
});

#[derive(Debug, Clone)]
struct Plan {
    dostawca: String,
    omp: String,
    zmienna: String,
    url: String,
    nazwa: String,
}

#[derive(Debug, Clone)]
struct BladKlucza {
    status: u16,
    kod: String,
    pl: String,
    en: String,
}

impl BladKlucza {
    fn new(status: u16, kod: &str, pl: impl Into<String>, en: impl Into<String>) -> Self {
        BladKlucza {
            status,
            kod: kod.to_owned(),
            pl: pl.into(),
            en: en.into(),
        }
    }
}

fn blad_panelu() -> BladKlucza {
    BladKlucza::new(
        500,
        "blad",
        "Nie zapisałem klucza (błąd panelu, szczegóły w dzienniku).",
        "The key was not saved (panel error, details in the log).",
    )
}

fn blad_brak_sesji() -> BladKlucza {
    BladKlucza::new(
        404,
        "brak_sesji",
        "Nie ma takiej sesji omp.",
        "No such omp session.",
    )
}

fn blad_brak_omp() -> BladKlucza {
    BladKlucza::new(
        503,
        "brak_omp",
        "Na tym komputerze nie ma programu omp.",
        "omp is not installed here.",
    )
}

fn blad_klucza_odp(e: &BladKlucza) -> Response {
    crate::blad(
        e.status,
        &e.kod,
        &crate::utajnij(&e.pl),
        &crate::utajnij(&e.en),
    )
}

#[derive(Default)]
struct KatalogOkien {
    lista: Vec<(String, i64)>,
    at: Option<Instant>,
    trwa: bool,
}

struct StanLogin {
    etap: String,
    url: String,
    kod: String,
    instrukcje: String,
    postep: String,
    komunikat: String,
    prosba: String,
    pytanie: Option<String>,
}

impl StanLogin {
    fn nowy() -> Self {
        StanLogin {
            etap: "laczy".to_owned(),
            url: String::new(),
            kod: String::new(),
            instrukcje: String::new(),
            postep: String::new(),
            komunikat: String::new(),
            prosba: String::new(),
            pytanie: None,
        }
    }
}

struct ProcesLogin {
    child: Child,
    stdin: Option<ChildStdin>,
    zakonczony: bool,
}

struct Logowanie {
    id: String,
    dostawca: String,
    stan: Mutex<StanLogin>,
    proces: Mutex<ProcesLogin>,
    zegar: Mutex<Option<tokio::task::AbortHandle>>,
    po_sukcesie: Box<dyn Fn() + Send + Sync>,
}

struct StanLogowan {
    biezace: Option<Arc<Logowanie>>,
    lista: Option<Vec<Value>>,
    do_kiedy: Option<Instant>,
}

impl StanLogowan {
    fn nowy() -> Self {
        StanLogowan {
            biezace: None,
            lista: None,
            do_kiedy: None,
        }
    }
}

#[derive(Clone)]
struct Stan {
    jarvo_dir: Arc<PathBuf>,
    login: Arc<Mutex<StanLogowan>>,
    okna: Arc<Mutex<KatalogOkien>>,
}

enum BladListy {
    Klucz(BladKlucza),
    Wewnetrzny,
}

struct KluczBody {
    sesja: String,
    dostawca: String,
    klucz: String,
    url: String,
    nazwa: String,
}

struct LogowanieBody {
    dostawca: String,
}

struct KodBody {
    kod: String,
}

struct ModelAnthropic {
    id: String,
    name: String,
    context_window: i64,
}

pub(crate) fn router(home: PathBuf, _hub: crate::strumien::Hub) -> Router {
    let home = system::pathlib(home.as_os_str());
    let env_dir = std::env::var("JARVO_DATA_DIR").ok();
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, env_dir.as_deref());
    let stan = Stan {
        jarvo_dir: Arc::new(jarvo_dir),
        login: Arc::new(Mutex::new(StanLogowan::nowy())),
        okna: Arc::new(Mutex::new(KatalogOkien::default())),
    };
    Router::new()
        .route("/omp/klucze", post(klucz_omp))
        .route("/omp/logowania", get(logowania_lista).post(logowanie_start))
        .route(
            "/omp/logowania/{lid}",
            get(logowanie_stan).delete(logowanie_przerwij),
        )
        .route("/omp/logowania/{lid}/kod", post(logowanie_kod))
        .with_state(stan)
}

// ------------------------------------------------------------------------------------------- wspólne HTTP

fn naglowek_latin1(naglowki: &HeaderMap, nazwa: &str) -> String {
    naglowki
        .get(nazwa)
        .map(|v| match v.to_str() {
            Ok(s) => s.to_owned(),
            Err(_) => v.as_bytes().iter().map(|&b| b as char).collect(),
        })
        .unwrap_or_default()
}

fn zle_dane(pole: &str) -> Response {
    let (pl_pole, en_pole) = if pole.is_empty() {
        ("treść", "body")
    } else {
        (pole, pole)
    };
    crate::blad(
        422,
        "zle_dane",
        &format!("Niepoprawne dane ({pl_pole})."),
        &format!("Invalid data ({en_pole})."),
    )
}

fn za_duze() -> Response {
    crate::blad(
        413,
        "za_duze",
        "Za duża wiadomość: wyślij mniejsze albo mniej obrazów.",
        "The message is too large: send smaller or fewer images.",
    )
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
            if !ostatnia_cyfra
                || znaki
                    .peek()
                    .copied()
                    .and_then(fjson::wartosc_cyfry)
                    .is_none()
            {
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
            let przed_ok = i == 0
                || matches!(
                    b[i - 1],
                    b' ' | b'\t' | b'\n' | b'\r' | b'[' | b'{' | b',' | b':'
                );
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
            && m.get(NIEFINIT)
                .is_some_and(|x| x.as_bool() == Some(true))
    })
}

async fn czytaj_cialo<T>(
    naglowki: &HeaderMap,
    cialo: Body,
    maks: usize,
    waliduj: fn(&Value) -> Result<T, String>,
) -> Result<T, Response> {
    let typ = naglowek_latin1(naglowki, "content-type");
    let typ = typ.split(';').next().unwrap_or("");
    if system::py_strip(typ).to_lowercase() != "application/json" {
        return Err(crate::blad(
            415,
            "zly_typ",
            "Treść musi być w JSON.",
            "The body must be JSON.",
        ));
    }
    let dlugosc = naglowek_latin1(naglowki, "content-length");
    if dlugosc_ciala(&dlugosc) > maks as i128 {
        return Err(za_duze());
    }
    let bajty = match to_bytes(cialo, maks).await {
        Ok(b) => b,
        Err(_) => return Err(za_duze()),
    };
    let wartosc = if bajty.is_empty() {
        Value::Object(Map::new())
    } else {
        match parsuj_json(&bajty) {
            Some(v) => v,
            None => return Err(zle_dane("")),
        }
    };
    if czy_niefinit(&wartosc) {
        return Err(zle_dane(""));
    }
    waliduj(&wartosc).map_err(|pole| zle_dane(&pole))
}

fn wymagany_tekst(mapa: &Map<String, Value>, nazwa: &str) -> Result<String, String> {
    match mapa.get(nazwa) {
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err(nazwa.to_owned()),
    }
}

fn opcjonalny_tekst(mapa: &Map<String, Value>, nazwa: &str) -> Result<String, String> {
    match mapa.get(nazwa) {
        None => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(nazwa.to_owned()),
    }
}

fn poprawna_sesja(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

fn waliduj_klucz_body(v: &Value) -> Result<KluczBody, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let sesja = wymagany_tekst(mapa, "sesja")?;
    if !poprawna_sesja(&sesja) {
        return Err("sesja".to_owned());
    }
    let dostawca = wymagany_tekst(mapa, "dostawca")?;
    if dostawca.chars().count() > 20 {
        return Err("dostawca".to_owned());
    }
    let klucz = wymagany_tekst(mapa, "klucz")?;
    if klucz.chars().count() > 600 {
        return Err("klucz".to_owned());
    }
    let url = opcjonalny_tekst(mapa, "url")?;
    if url.chars().count() > 300 {
        return Err("url".to_owned());
    }
    let nazwa = opcjonalny_tekst(mapa, "nazwa")?;
    if nazwa.chars().count() > 60 {
        return Err("nazwa".to_owned());
    }
    Ok(KluczBody {
        sesja,
        dostawca,
        klucz,
        url,
        nazwa,
    })
}

fn poprawna_nazwa_logowania(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=41).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'.' || *c == b'-')
}

fn waliduj_logowanie_body(v: &Value) -> Result<LogowanieBody, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let dostawca = wymagany_tekst(mapa, "dostawca")?;
    if !poprawna_nazwa_logowania(&dostawca) {
        return Err("dostawca".to_owned());
    }
    Ok(LogowanieBody { dostawca })
}

fn waliduj_kod_body(v: &Value) -> Result<KodBody, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let kod = wymagany_tekst(mapa, "kod")?;
    let dlugosc = kod.chars().count();
    if !(1..=4000).contains(&dlugosc) {
        return Err("kod".to_owned());
    }
    Ok(KodBody { kod })
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

// ------------------------------------------------------------------------------------------- plan i sprawdzenie

fn poprawny_url(url: &str) -> bool {
    let reszta = if let Some(r) = url.strip_prefix("https://") {
        r
    } else if let Some(r) = url.strip_prefix("http://") {
        r
    } else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    let (host, sciezka) = match reszta.find('/') {
        Some(i) => (&reszta[..i], Some(&reszta[i..])),
        None => (reszta, None),
    };
    if host.is_empty()
        || host
            .chars()
            .any(|c| c == '?' || c == '#' || c == '@' || system::py_isspace(c))
    {
        return false;
    }
    if sciezka.is_some_and(|s| {
        s.chars()
            .any(|c| c == '?' || c == '#' || system::py_isspace(c))
    }) {
        return false;
    }
    true
}

fn poprawna_nazwa_dostawcy(slug: &str) -> bool {
    let b = slug.as_bytes();
    (2..=31).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

fn slug_dostawcy(nazwa: &str) -> String {
    let obnizone = system::py_strip(nazwa).to_lowercase();
    let mut slug = NIE_ALFANUM.replace_all(&obnizone, "-").into_owned();
    slug = slug.trim_matches('-').to_owned();
    if let Some(bez) = slug.strip_suffix("-api") {
        slug = bez.to_owned();
    }
    slug
}

fn plan(dostawca: &str, klucz: &str, url: &str, nazwa: &str) -> Result<Plan, BladKlucza> {
    let baza = match dostawca {
        "anthropic" => ("anthropic-klucz", "ANTHROPIC_API_KEY", "Anthropic"),
        "openai" => ("openai", "OPENAI_API_KEY", "OpenAI"),
        "google" => ("google", "GEMINI_API_KEY", "Google Gemini"),
        "openrouter" => ("openrouter", "OPENROUTER_API_KEY", "OpenRouter"),
        "zgodny" => ("", "", "zgodny z OpenAI"),
        _ => {
            return Err(BladKlucza::new(
                422,
                "zly_dostawca",
                "Nie znam takiego dostawcy.",
                "Unknown provider.",
            ));
        }
    };
    let dlugosc = klucz.chars().count();
    if !(8..=512).contains(&dlugosc)
        || !klucz.bytes().all(|b| (0x21..=0x7e).contains(&b))
    {
        return Err(BladKlucza::new(
            422,
            "zly_klucz",
            "To nie wygląda na klucz API (bez spacji, 8 do 512 znaków).",
            "This does not look like an API key (no spaces, 8 to 512 characters).",
        ));
    }
    let mut p = Plan {
        dostawca: dostawca.to_owned(),
        omp: baza.0.to_owned(),
        zmienna: baza.1.to_owned(),
        url: String::new(),
        nazwa: baza.2.to_owned(),
    };
    if dostawca != "zgodny" {
        return Ok(p);
    }
    let url = system::py_strip(url).trim_end_matches('/');
    if url.chars().count() > 300 || !poprawny_url(url) {
        return Err(BladKlucza::new(
            422,
            "zly_url",
            "Podaj adres API, np. https://api.dostawca.com/v1.",
            "Enter the API address, e.g. https://api.provider.com/v1.",
        ));
    }
    let slug = slug_dostawcy(nazwa);
    if !poprawna_nazwa_dostawcy(&slug)
        || slug.starts_with("anthropic")
        || slug.starts_with("openai")
        || slug.starts_with("google")
        || slug.starts_with("openrouter")
    {
        return Err(BladKlucza::new(
            422,
            "zla_nazwa",
            "Podaj krótką nazwę dostawcy (litery i cyfry, np. Numes).",
            "Enter a short provider name (letters and digits, e.g. Numes).",
        ));
    }
    p.omp = format!("{slug}-api");
    p.zmienna = format!("{}_API_KEY", slug.to_uppercase().replace('-', "_"));
    p.url = url.to_owned();
    p.nazwa = system::py_strip(nazwa).chars().take(40).collect();
    Ok(p)
}

fn blad_sieci(p: &Plan, typ: &str) -> BladKlucza {
    BladKlucza::new(
        502,
        "siec",
        format!(
            "Nie połączyłem się z {} ({typ}). Nic nie zapisałem.",
            p.nazwa
        ),
        format!("Could not reach {} ({typ}). Nothing was saved.", p.nazwa),
    )
}

fn nazwa_bledu(e: &reqwest::Error) -> &'static str {
    if e.is_builder() {
        "ValueError"
    } else if e.is_timeout() {
        "TimeoutError"
    } else {
        "URLError"
    }
}

async fn sprawdz(p: &Plan, klucz: &str) -> Result<Value, BladKlucza> {
    let klient = match &*KLIENT {
        Ok(k) => k,
        Err(_) => return Err(blad_sieci(p, "URLError")),
    };
    let req = match p.dostawca.as_str() {
        "anthropic" => klient
            .get("https://api.anthropic.com/v1/models?limit=100")
            .header("x-api-key", klucz)
            .header("anthropic-version", "2023-06-01"),
        "google" => klient
            .get("https://generativelanguage.googleapis.com/v1beta/models?pageSize=1")
            .header("x-goog-api-key", klucz),
        "openai" => klient
            .get("https://api.openai.com/v1/models")
            .header("Authorization", format!("Bearer {klucz}")),
        "openrouter" => klient
            .get("https://openrouter.ai/api/v1/key")
            .header("Authorization", format!("Bearer {klucz}")),
        _ => klient
            .get(format!("{}/models", p.url))
            .header("Authorization", format!("Bearer {klucz}")),
    };
    let mut odp = match req.send().await {
        Ok(r) => r,
        Err(e) => return Err(blad_sieci(p, nazwa_bledu(&e))),
    };
    let kod = odp.status().as_u16();
    if !odp.status().is_success() {
        if kod == 401 || kod == 403 {
            return Err(BladKlucza::new(
                422,
                "odrzucony",
                format!(
                    "{} odrzucił ten klucz ({kod}). Nic nie zapisałem.",
                    p.nazwa
                ),
                format!(
                    "{} rejected this key ({kod}). Nothing was saved.",
                    p.nazwa
                ),
            ));
        }
        return Err(BladKlucza::new(
            502,
            "dostawca",
            format!(
                "{} odpowiedział kodem {kod}. Nic nie zapisałem.",
                p.nazwa
            ),
            format!("{} answered with code {kod}. Nothing was saved.", p.nazwa),
        ));
    }
    let mut tresc = Vec::new();
    while tresc.len() < ODPOWIEDZ_MAKS {
        match odp.chunk().await {
            Ok(Some(kawalek)) => {
                if kawalek.is_empty() {
                    break;
                }
                let brane = (ODPOWIEDZ_MAKS - tresc.len()).min(kawalek.len());
                tresc.extend_from_slice(&kawalek[..brane]);
                if brane < kawalek.len() {
                    break;
                }
            }
            Ok(None) => break,
            Err(e) => return Err(blad_sieci(p, nazwa_bledu(&e))),
        }
    }
    let tresc = tresc
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(tresc.as_slice());
    let wartosc: Value = if tresc.is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_slice(tresc).unwrap_or_else(|_| Value::Object(Map::new()))
    };
    Ok(match wartosc {
        Value::Object(_) => wartosc,
        _ => Value::Object(Map::new()),
    })
}

// ------------------------------------------------------------------------------------------- pliki i models.yml

fn katalog_omp() -> Result<PathBuf, ()> {
    match std::env::var("PI_CODING_AGENT_DIR") {
        Ok(s) if !s.is_empty() => Ok(PathBuf::from(s)),
        _ => {
            let dom = system::dom().map_err(|_| ())?;
            Ok(dom.join(".omp").join("agent"))
        }
    }
}

fn z_zamkiem<T>(
    plik: &Path,
    f: impl FnOnce() -> Result<T, BladKlucza>,
) -> Result<T, BladKlucza> {
    let zamek = przenosne::Zamek::new(plik, true);
    let blokada = zamek.zajmij(&mut || Ok(())).map_err(|_| blad_panelu())?;
    let wynik = f();
    let _ = blokada.zwolnij();
    wynik
}

fn tryb_pliku(plik: &Path, domyslny: u32) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        match fs::metadata(plik) {
            Ok(m) => m.permissions().mode() & 0o777,
            Err(_) => domyslny,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = plik;
        domyslny
    }
}

fn otworz_tmp(sciezka: &Path, tryb: u32) -> io::Result<fs::File> {
    let mut opcje = fs::OpenOptions::new();
    opcje.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opcje.mode(tryb);
    }
    let plik = opcje.open(sciezka)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = plik.set_permissions(fs::Permissions::from_mode(tryb)) {
            drop(plik);
            let _ = fs::remove_file(sciezka);
            return Err(e);
        }
    }
    Ok(plik)
}

fn zapisz_atomowo(cel: &Path, tresc: &str, tryb: u32) -> Result<(), BladKlucza> {
    let rodzic = match cel.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let nazwa = cel
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut tmp = None;
    for _ in 0..10 {
        let mut los = [0u8; 8];
        getrandom::getrandom(&mut los).map_err(|_| blad_panelu())?;
        let sufiks: String = los.iter().map(|b| format!("{b:02x}")).collect();
        let kandydat = rodzic.join(format!(".{nazwa}.{sufiks}.tmp"));
        match otworz_tmp(&kandydat, tryb) {
            Ok(plik) => {
                tmp = Some((kandydat, plik));
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(blad_panelu()),
        }
    }
    let Some((sciezka, mut plik)) = tmp else {
        return Err(blad_panelu());
    };
    if plik.write_all(tresc.as_bytes()).is_err()
        || plik.flush().is_err()
        || plik.sync_all().is_err()
    {
        drop(plik);
        let _ = fs::remove_file(&sciezka);
        return Err(blad_panelu());
    }
    drop(plik);
    if fs::rename(&sciezka, cel).is_err() {
        let _ = fs::remove_file(&sciezka);
        return Err(blad_panelu());
    }
    Ok(())
}

fn zapisz_sejf(konfig: &Path, sesja: &str, p: &Plan, klucz: &str) -> Result<PathBuf, BladKlucza> {
    let sejf = konfig.join(SEJF);
    fs::create_dir_all(&sejf).map_err(|_| blad_panelu())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&sejf, fs::Permissions::from_mode(0o700))
            .map_err(|_| blad_panelu())?;
    }
    let plik = sejf.join(format!("{sesja}-{}.env", p.omp));
    let tresc = format!("{}={}\n", p.zmienna, klucz);
    zapisz_atomowo(&plik, &tresc, 0o600)?;
    Ok(plik)
}

fn dopisz_sekret(
    konfig: &Path,
    sesja: &str,
    zmienna: &str,
    plik: &Path,
) -> Result<(), BladKlucza> {
    let cel = konfig.join("sesje.json");
    let lock = konfig.join(".sesje.json.lock");
    z_zamkiem(&lock, || -> Result<(), BladKlucza> {
        let tekst = przenosne::czytaj_tekst(&cel, Kodowanie::Utf8, 1)
            .map_err(|_| blad_panelu())?;
        let surowe: Value = serde_json::from_str(&tekst).map_err(|_| blad_panelu())?;
        let mut mapa = match surowe {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let znaleziony = mapa
            .iter()
            .find(|(k, _)| system::py_strip(k).to_lowercase().as_str() == sesja)
            .map(|(k, _)| k.clone());
        let Some(znaleziony) = znaleziony else {
            return Err(blad_brak_sesji());
        };
        let wpis_val = mapa.get_mut(&znaleziony).ok_or_else(blad_brak_sesji)?;
        let Value::Object(wpis) = wpis_val else {
            return Err(blad_brak_sesji());
        };
        let Some(panel_val) = wpis.get_mut("panel") else {
            return Err(blad_brak_sesji());
        };
        let Value::Object(panel) = panel_val else {
            return Err(blad_brak_sesji());
        };
        if !panel.get("sekrety").is_some_and(Value::is_object) {
            panel.insert("sekrety".to_owned(), Value::Object(Map::new()));
        }
        let Some(Value::Object(sekrety)) = panel.get_mut("sekrety") else {
            return Err(blad_panelu());
        };
        sekrety.insert(
            zmienna.to_owned(),
            Value::String(tekst_sciezki(plik)),
        );
        let tresc = format!(
            "{}\n",
            fjson::dumps(&Value::Object(mapa), false, false, Some(1))
        );
        let tryb = tryb_pliku(&cel, 0o600);
        zapisz_atomowo(&cel, &tresc, tryb)
    })
}

fn wpisy_omp(jarvo_dir: &Path) -> Result<Vec<(String, Wpis)>, BladKlucza> {
    let plik = jarvo_dir.join("konfig").join("sesje.json");
    let tekst = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 1) {
        Ok(t) => t,
        Err(_) => return Ok(Vec::new()),
    };
    let surowe: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => return Ok(Vec::new()),
    };
    let Value::Object(mapa) = surowe else {
        return Ok(Vec::new());
    };
    let mut wynik: Vec<(String, Wpis)> = Vec::new();
    for (k, v) in &mapa {
        let klucz = system::py_strip(k).to_lowercase();
        let Some(mut w) =
            hq_omp_sesje::wpis_z(&klucz, v, None, &BrakZaleznosci).map_err(|_| blad_panelu())?
        else {
            continue;
        };
        w.konfig = Some(plik.clone());
        if let Some((_, stary)) = wynik.iter_mut().find(|(kk, _)| kk == &w.klucz) {
            *stary = w;
        } else {
            wynik.push((w.klucz.clone(), w));
        }
    }
    Ok(wynik)
}

fn napis_json(s: &str) -> String {
    fjson::dumps(&Value::String(s.to_owned()), false, false, None)
}

fn yaml_get_mapa<'a>(mapa: &'a serde_yaml::Mapping, klucz: &str) -> Option<&'a Yaml> {
    mapa.iter().find_map(|(k, w)| match k {
        Yaml::String(s) if s.as_str() == klucz => Some(w),
        _ => None,
    })
}

fn yaml_get<'a>(v: &'a Yaml, klucz: &str) -> Option<&'a Yaml> {
    yaml_get_mapa(v.as_mapping()?, klucz)
}

fn yaml_str_eq(v: &Yaml, s: &str) -> bool {
    matches!(v, Yaml::String(x) if x.as_str() == s)
}

fn yaml_truthy(v: &Yaml) -> bool {
    match v {
        Yaml::Null => false,
        Yaml::Bool(b) => *b,
        Yaml::Number(n) => n.as_f64() != Some(0.0),
        Yaml::String(s) => !s.is_empty(),
        Yaml::Sequence(a) => !a.is_empty(),
        Yaml::Mapping(m) => !m.is_empty(),
        _ => true,
    }
}

fn blok_dostawcy(p: &Plan, modele: &[ModelAnthropic], wciecie: usize) -> Vec<String> {
    let w1 = " ".repeat(wciecie);
    let w2 = " ".repeat(2 * wciecie);
    let w3 = " ".repeat(3 * wciecie);
    let mut linie = vec![
        format!("{w1}{}:", p.omp),
        format!(
            "{w2}# dodany z panelu Jarvo (klucz dla sesji omp): wartość tylko w zmiennej {} procesu sesji",
            p.zmienna
        ),
    ];
    if p.dostawca == "anthropic" {
        linie.extend([
            format!("{w2}baseUrl: https://api.anthropic.com"),
            format!("{w2}api: anthropic-messages"),
            format!("{w2}auth: apiKey"),
            format!("{w2}apiKey: {}", napis_json(&p.zmienna)),
            format!("{w2}models:"),
        ]);
        for m in modele {
            linie.push(format!("{w3}- id: {}", napis_json(&m.id)));
            linie.push(format!("{w3}  name: {}", napis_json(&m.name)));
            linie.push(format!("{w3}  reasoning: true"));
            linie.push(format!("{w3}  input: [text, image]"));
            if m.context_window != 0 {
                linie.push(format!("{w3}  contextWindow: {}", m.context_window));
            }
        }
    } else {
        linie.extend([
            format!("{w2}baseUrl: {}", napis_json(&p.url)),
            format!("{w2}api: openai-completions"),
            format!("{w2}apiKey: {}", napis_json(&p.zmienna)),
            format!("{w2}discovery:"),
            format!("{w3}type: openai-models-list"),
            format!("{w3}injectV1: false"),
        ]);
    }
    linie
}

fn czy_providers_linia(x: &str) -> bool {
    let Some(reszta) = x.strip_prefix("providers:") else {
        return false;
    };
    let reszta = reszta.trim_start_matches(system::py_isspace);
    reszta.is_empty() || reszta.starts_with('#')
}

fn nie_umiem_models_yml() -> BladKlucza {
    BladKlucza::new(
        409,
        "models_yml",
        "Nie umiem bezpiecznie dopisać dostawcy do models.yml omp.",
        "Cannot safely add the provider to omp's models.yml.",
    )
}

fn plan_models_yml(
    tekst: &str,
    p: &Plan,
    modele: &[ModelAnthropic],
) -> Result<Option<String>, BladKlucza> {
    let dane_yaml = if system::py_strip(tekst).is_empty() {
        None
    } else {
        match serde_yaml::from_str::<Yaml>(tekst) {
            Ok(v) => Some(v),
            Err(_) => {
                return Err(BladKlucza::new(
                    409,
                    "models_yml",
                    "models.yml omp ma błąd składni: popraw go w terminalu, nic nie zapisałem.",
                    "omp's models.yml has a syntax error: fix it in a terminal, nothing was saved.",
                ));
            }
        }
    };
    let dane = match dane_yaml {
        Some(v) if v.as_mapping().is_some() => v,
        _ => Yaml::Mapping(serde_yaml::Mapping::new()),
    };
    let dostawcy = yaml_get(&dane, "providers").filter(|v| !matches!(*v, Yaml::Null));
    let jest = dostawcy
        .and_then(|d| yaml_get(d, &p.omp))
        .filter(|v| !matches!(*v, Yaml::Null));
    if let Some(jest) = jest {
        let api_ok = yaml_get(jest, "apiKey").is_some_and(|v| yaml_str_eq(v, &p.zmienna));
        let url_ok = p.url.is_empty()
            || yaml_get(jest, "baseUrl").is_some_and(|v| yaml_str_eq(v, &p.url));
        if jest.as_mapping().is_some() && api_ok && url_ok {
            return Ok(None);
        }
        return Err(BladKlucza::new(
            409,
            "zajeta_nazwa",
            format!(
                "W models.yml omp jest już dostawca „{}” z innym ustawieniem. Wybierz inną nazwę.",
                p.omp
            ),
            format!(
                "omp's models.yml already has a provider “{}” set up differently. Pick another name.",
                p.omp
            ),
        ));
    }
    let linie: Vec<&str> = tekst.lines().collect();
    let gdzie = linie.iter().position(|x| czy_providers_linia(x));
    let mut nowe: Vec<String> = Vec::with_capacity(linie.len() + 8);
    if let Some(i) = gdzie {
        let dzieci = linie[i + 1..].iter().copied().find(|x| {
            !system::py_strip(x).is_empty()
                && !x.trim_start_matches(system::py_isspace).starts_with('#')
        });
        let wciecie = dzieci
            .map(|x| x.bytes().take_while(|&b| b == b' ').count())
            .filter(|&n| n > 0)
            .unwrap_or(2);
        nowe.extend(linie[..=i].iter().map(|s| (*s).to_owned()));
        nowe.extend(blok_dostawcy(p, modele, wciecie));
        nowe.extend(linie[i + 1..].iter().map(|s| (*s).to_owned()));
    } else {
        if dostawcy.is_some() {
            return Err(BladKlucza::new(
                409,
                "models_yml",
                "models.yml omp ma „providers” w innej postaci: dopisz dostawcę w terminalu.",
                "omp's models.yml has “providers” in another form: add the provider in a terminal.",
            ));
        }
        nowe.extend(linie.iter().map(|s| (*s).to_owned()));
        nowe.push("providers:".to_owned());
        nowe.extend(blok_dostawcy(p, modele, 2));
    }
    let wynik = format!("{}\n", nowe.join("\n"));
    let spr = match serde_yaml::from_str::<Yaml>(&wynik) {
        Ok(v) => v,
        Err(_) => return Err(blad_panelu()),
    };
    if spr.as_mapping().is_none() {
        return Err(nie_umiem_models_yml());
    }
    let prov = yaml_get(&spr, "providers");
    let mapa_prov = match prov.filter(|v| yaml_truthy(*v)) {
        None => None,
        Some(v) => match v.as_mapping() {
            Some(m) => Some(m),
            None => return Err(blad_panelu()),
        },
    };
    let ok = mapa_prov
        .and_then(|m| yaml_get_mapa(m, &p.omp))
        .is_some_and(|v| v.as_mapping().is_some());
    if !ok {
        return Err(nie_umiem_models_yml());
    }
    Ok(Some(wynik))
}

fn int_python(v: &Value) -> Option<i64> {
    if !fjson::prawdziwa(v) {
        return Some(0);
    }
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => fjson::parsuj::<i64>(s),
        _ => None,
    }
}

fn modele_omp_okna() -> Vec<(String, i64)> {
    let program = hq_omp_sesje::program_omp()
        .ok()
        .flatten()
        .unwrap_or_else(|| "omp".to_owned());
    let mut cmd = Command::new(program);
    cmd.args(["models", "--json"]);
    cmd.stdin(Stdio::null());
    let Ok(Some(out)) = proces::proba(&mut cmd, Duration::from_secs(60)) else {
        return Vec::new();
    };
    if proces::kod(out.status) != 0 {
        return Vec::new();
    }
    let stdout = proces::tekst(&out.stdout);
    let tresc = if stdout.is_empty() { "{}" } else { stdout.as_str() };
    let Ok(dane) = serde_json::from_str::<Value>(tresc) else {
        return Vec::new();
    };
    let Some(models) = dane.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut wynik: Vec<(String, i64)> = Vec::new();
    for m in models {
        let Some(obj) = m.as_object() else {
            continue;
        };
        let Some(id_v) = obj.get("id") else {
            continue;
        };
        let Some(prov_v) = obj.get("provider") else {
            continue;
        };
        if !fjson::prawdziwa(id_v) || !fjson::prawdziwa(prov_v) {
            continue;
        }
        let rodzaj = match obj.get("kind") {
            Some(v) if fjson::prawdziwa(v) => fjson::tekst_pythona(v),
            _ => "chat".to_owned(),
        };
        if rodzaj != "chat" {
            continue;
        }
        let id = fjson::tekst_pythona(id_v);
        let dostawca = fjson::tekst_pythona(prov_v);
        let selector = match obj.get("selector") {
            Some(v) if fjson::prawdziwa(v) => fjson::tekst_pythona(v),
            _ => format!("{dostawca}/{id}"),
        };
        let Some(okno) = int_python(obj.get("contextWindow").unwrap_or(&Value::Null)) else {
            return Vec::new();
        };
        if let Some((_, stara)) = wynik.iter_mut().find(|(s, _)| s == &selector) {
            *stara = okno;
        } else {
            wynik.push((selector, okno));
        }
    }
    wynik
}

fn okno_modelu(cache: &Arc<Mutex<KatalogOkien>>, id: &str) -> i64 {
    let lista = {
        let mut g = cache.lock().unwrap_or_else(|e| e.into_inner());
        let trzeba = !g.trwa
            && g.at
                .is_none_or(|t| t.elapsed() > Duration::from_secs(KATALOG_CZAS_S));
        if trzeba {
            g.trwa = true;
            let kopia = Arc::clone(cache);
            let wynik = std::thread::Builder::new()
                .name("omp-katalog".to_owned())
                .spawn(move || {
                    let nowa = modele_omp_okna();
                    let mut g = kopia.lock().unwrap_or_else(|e| e.into_inner());
                    if !nowa.is_empty() {
                        g.lista = nowa;
                    }
                    g.at = Some(Instant::now());
                    g.trwa = false;
                });
            if wynik.is_err() {
                g.trwa = false;
            }
        }
        g.lista.clone()
    };
    let pelny = format!("anthropic/{id}");
    for (selector, okno) in &lista {
        if selector == &pelny {
            return *okno;
        }
    }
    for (selector, okno) in &lista {
        let sel_id = selector
            .split_once('/')
            .map(|(_, b)| b)
            .unwrap_or(selector.as_str());
        if sel_id == id {
            return *okno;
        }
    }
    0
}

fn invalidate_okna(cache: &Arc<Mutex<KatalogOkien>>) {
    let mut g = cache.lock().unwrap_or_else(|e| e.into_inner());
    g.at = None;
}

fn poprawny_id_claude(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("claude-") else {
        return false;
    };
    let b = rest.as_bytes();
    (1..=60).contains(&b.len())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'.' || *c == b'-')
}

fn modele_anthropic(
    odpowiedz: &Value,
    okna: &Arc<Mutex<KatalogOkien>>,
) -> Result<Vec<ModelAnthropic>, BladKlucza> {
    let elementy: Vec<&Value> = match odpowiedz.get("data") {
        None => Vec::new(),
        Some(v) if !fjson::prawdziwa(v) => Vec::new(),
        Some(Value::Array(a)) => a.iter().collect(),
        Some(Value::Object(_)) | Some(Value::String(_)) => Vec::new(),
        Some(_) => return Err(blad_panelu()),
    };
    let mut wynik = Vec::new();
    for m in elementy {
        if wynik.len() >= MODELE_MAKS {
            break;
        }
        let Some(obj) = m.as_object() else {
            continue;
        };
        let Some(Value::String(id)) = obj.get("id") else {
            continue;
        };
        if !poprawny_id_claude(id) {
            continue;
        }
        let nazwa = match obj.get("display_name") {
            Some(v) if fjson::prawdziwa(v) => fjson::tekst_pythona(v),
            _ => id.clone(),
        };
        let nazwa: String = nazwa.chars().take(60).collect();
        let okno = okno_modelu(okna, id);
        wynik.push(ModelAnthropic {
            id: id.clone(),
            name: format!("{nazwa} (klucz API)"),
            context_window: okno,
        });
    }
    Ok(wynik)
}

fn zapisz(
    konfig: &Path,
    sesja: &str,
    p: &Plan,
    klucz: &str,
    odpowiedz: &Value,
    okna: &Arc<Mutex<KatalogOkien>>,
) -> Result<Value, BladKlucza> {
    let models_yml = katalog_omp().map_err(|_| blad_panelu())?.join("models.yml");
    let (plik, yml) = if p.dostawca == "anthropic" || p.dostawca == "zgodny" {
        let modele = if p.dostawca == "anthropic" {
            modele_anthropic(odpowiedz, okna)?
        } else {
            Vec::new()
        };
        if p.dostawca == "anthropic" && modele.is_empty() {
            return Err(BladKlucza::new(
                502,
                "bez_modeli",
                "Anthropic nie podał żadnego modelu Claude. Nic nie zapisałem.",
                "Anthropic listed no Claude model. Nothing was saved.",
            ));
        }
        let lock = models_yml
            .parent()
            .map(|par| par.join(".models.yml.jarvo.lock"))
            .unwrap_or_else(|| PathBuf::from(".models.yml.jarvo.lock"));
        z_zamkiem(&lock, || -> Result<(PathBuf, Option<String>), BladKlucza> {
            let tekst = if models_yml.is_file() {
                przenosne::czytaj_tekst(&models_yml, Kodowanie::Utf8, 1)
                    .map_err(|_| blad_panelu())?
            } else {
                String::new()
            };
            let plan = plan_models_yml(&tekst, p, &modele)?;
            let plik = zapisz_sejf(konfig, sesja, p, klucz)?;
            if let Some(tresc) = &plan {
                if let Some(par) = models_yml.parent()
                    && !par.as_os_str().is_empty()
                {
                    fs::create_dir_all(par).map_err(|_| blad_panelu())?;
                }
                let tryb = tryb_pliku(&models_yml, 0o644);
                zapisz_atomowo(&models_yml, tresc, tryb)?;
            }
            Ok((plik, plan))
        })?
    } else {
        (zapisz_sejf(konfig, sesja, p, klucz)?, None)
    };
    dopisz_sekret(konfig, sesja, &p.zmienna, &plik)?;
    let mut wynik = Map::new();
    wynik.insert("dostawca".to_owned(), Value::String(p.dostawca.clone()));
    wynik.insert(
        "dostawca_omp".to_owned(),
        Value::String(p.omp.clone()),
    );
    wynik.insert("zmienna".to_owned(), Value::String(p.zmienna.clone()));
    wynik.insert("models_yml".to_owned(), Value::Bool(yml.is_some()));
    Ok(Value::Object(wynik))
}

// ------------------------------------------------------------------------------------------- trasa klucza

async fn zrob_klucz(stan: &Stan, b: &KluczBody) -> Result<Value, BladKlucza> {
    let jarvo_dir = (*stan.jarvo_dir).clone();
    let szukana = b.sesja.clone();
    let znaleziony = tokio::task::spawn_blocking(move || -> Result<Option<Wpis>, BladKlucza> {
        let lista = wpisy_omp(&jarvo_dir)?;
        Ok(lista
            .into_iter()
            .find(|(k, _)| k == &szukana)
            .map(|(_, w)| w))
    })
    .await;
    let w = match znaleziony {
        Ok(Ok(Some(w))) if w.blad.is_empty() => w,
        Ok(Ok(_)) => return Err(blad_brak_sesji()),
        Ok(Err(e)) => return Err(e),
        Err(_) => return Err(blad_panelu()),
    };
    let klucz = system::py_strip(&b.klucz).to_owned();
    let p = plan(&b.dostawca, &klucz, &b.url, &b.nazwa)?;
    let odp = sprawdz(&p, &klucz).await?;
    let konfig = stan.jarvo_dir.join("konfig");
    let sesja = w.klucz.clone();
    let okna = Arc::clone(&stan.okna);
    let wynik = tokio::task::spawn_blocking(move || {
        zapisz(&konfig, &sesja, &p, &klucz, &odp, &okna)
    })
    .await;
    let wynik = match wynik {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return Err(e),
        Err(_) => return Err(blad_panelu()),
    };
    let mut mapa = match wynik {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    mapa.insert("sesja".to_owned(), Value::String(w.klucz));
    mapa.insert("nazwa".to_owned(), Value::String(w.nazwa));
    Ok(Value::Object(mapa))
}

async fn klucz_omp(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let b = match czytaj_cialo(&czesci.headers, cialo, CIALO_MAKS, waliduj_klucz_body).await {
        Ok(b) => b,
        Err(odp) => return odp,
    };
    match zrob_klucz(&stan, &b).await {
        Ok(wynik) => {
            invalidate_okna(&stan.okna);
            crate::limity::po_zapisie();
            let mut mapa = Map::new();
            mapa.insert("wynik".to_owned(), wynik);
            crate::odpowiedz_json(200, &Value::Object(mapa))
        }
        Err(e) => blad_klucza_odp(&e),
    }
}

// ------------------------------------------------------------------------------------------- logowanie subskrypcją

fn polecenie_rpc(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(RPC_ARGS);
    cmd.stdin(Stdio::piped());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::null());
    cmd.current_dir(std::env::temp_dir());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd
}

fn str_pusty(v: Option<&Value>) -> String {
    match v {
        Some(x) if fjson::prawdziwa(x) => fjson::tekst_pythona(x),
        _ => String::new(),
    }
}

impl Logowanie {
    fn nowy(
        program: &str,
        dostawca: &str,
        po_sukcesie: Box<dyn Fn() + Send + Sync>,
    ) -> io::Result<Arc<Self>> {
        let mut los = [0u8; 8];
        getrandom::getrandom(&mut los).map_err(|e| io::Error::other(e.to_string()))?;
        let id: String = los.iter().map(|b| format!("{b:02x}")).collect();
        let mut cmd = polecenie_rpc(program);
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take();
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("brak stdout"));
        };
        let lg = Arc::new(Logowanie {
            id,
            dostawca: dostawca.to_owned(),
            stan: Mutex::new(StanLogin::nowy()),
            proces: Mutex::new(ProcesLogin {
                child,
                stdin,
                zakonczony: false,
            }),
            zegar: Mutex::new(None),
            po_sukcesie,
        });
        let linia = format!(
            "{{\"id\": \"login\", \"type\": \"login\", \"providerId\": {}}}\n",
            napis_json(dostawca)
        );
        lg.wyslij(&linia);
        let lg2 = Arc::clone(&lg);
        if std::thread::Builder::new()
            .name(format!("omp-login-{dostawca}"))
            .spawn(move || lg2.czytaj(stdout))
            .is_err()
        {
            lg.zakoncz();
            return Err(io::Error::other("wątek logowania"));
        }
        Ok(lg)
    }

    fn wyslij(&self, linia: &str) {
        let mut g = self.proces.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(stdin) = g.stdin.as_mut() {
            let _ = stdin.write_all(linia.as_bytes());
            let _ = stdin.flush();
        }
    }

    fn czytaj(&self, stdout: ChildStdout) {
        let mut reader = BufReader::new(stdout);
        let mut linia = Vec::new();
        loop {
            linia.clear();
            let Ok(n) = reader.read_until(b'\n', &mut linia) else {
                break;
            };
            if n == 0 {
                break;
            }
            let tekst = String::from_utf8_lossy(&linia);
            let Ok(r) = serde_json::from_str::<Value>(&tekst) else {
                continue;
            };
            let Some(obj) = r.as_object() else {
                continue;
            };
            let typ = obj.get("type").and_then(Value::as_str);
            if typ == Some("extension_ui_request") {
                self.obsluz_ui(obj);
            } else if typ == Some("response")
                && obj.get("command").and_then(Value::as_str) == Some("login")
            {
                let sukces = obj.get("success").is_some_and(fjson::prawdziwa);
                if sukces {
                    {
                        let mut g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
                        g.etap = "gotowe".to_owned();
                        g.komunikat.clear();
                    }
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        (self.po_sukcesie)()
                    }));
                } else {
                    let surowy: String = str_pusty(obj.get("error")).chars().take(300).collect();
                    let komunikat = crate::utajnij(&surowy);
                    let mut g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
                    g.etap = "blad".to_owned();
                    g.komunikat = komunikat;
                }
                self.zakoncz();
                return;
            }
        }
        if !self.koniec() {
            let mut g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            g.etap = "blad".to_owned();
            g.komunikat = "omp zakończył się przed końcem logowania.".to_owned();
        }
        self.zakoncz();
    }

    fn obsluz_ui(&self, obj: &Map<String, Value>) {
        let Some(metoda) = obj.get("method").and_then(Value::as_str) else {
            return;
        };
        match metoda {
            "open_url" => {
                let instrukcje: String = str_pusty(obj.get("instructions"))
                    .chars()
                    .take(400)
                    .collect();
                let url: String = str_pusty(obj.get("url")).chars().take(4000).collect();
                let kod = KOD_RE
                    .captures(&instrukcje)
                    .and_then(|c| c.get(1))
                    .map(|m| m.as_str().to_owned())
                    .unwrap_or_default();
                let mut g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
                g.etap = "link".to_owned();
                g.url = url;
                g.instrukcje = instrukcje;
                g.kod = kod;
            }
            "notify" => {
                let postep: String = str_pusty(obj.get("message"))
                    .chars()
                    .take(300)
                    .collect();
                let mut g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
                g.postep = postep;
            }
            "input" => {
                let id = str_pusty(obj.get("id"));
                let prosba: String = str_pusty(obj.get("title")).chars().take(200).collect();
                let mut g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
                g.pytanie = Some(id);
                g.etap = "wklej".to_owned();
                g.prosba = prosba;
            }
            _ => {}
        }
    }

    fn widok(&self) -> Value {
        let g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String(self.id.clone()));
        m.insert("dostawca".to_owned(), Value::String(self.dostawca.clone()));
        m.insert("etap".to_owned(), Value::String(g.etap.clone()));
        m.insert("url".to_owned(), Value::String(g.url.clone()));
        m.insert("kod".to_owned(), Value::String(g.kod.clone()));
        m.insert("instrukcje".to_owned(), Value::String(g.instrukcje.clone()));
        m.insert("postep".to_owned(), Value::String(g.postep.clone()));
        m.insert("komunikat".to_owned(), Value::String(g.komunikat.clone()));
        m.insert("prosba".to_owned(), Value::String(g.prosba.clone()));
        Value::Object(m)
    }

    fn etap(&self) -> String {
        self.stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .etap
            .clone()
    }

    fn koniec(&self) -> bool {
        let g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        g.etap == "gotowe" || g.etap == "blad"
    }

    fn wklej(&self, wartosc: &str) -> bool {
        let pytanie = {
            let mut g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            let Some(pytanie) = g.pytanie.take() else {
                return false;
            };
            if pytanie.is_empty() {
                return false;
            }
            g.etap = "link".to_owned();
            g.prosba.clear();
            pytanie
        };
        let linia = format!(
            "{{\"type\": \"extension_ui_response\", \"id\": {}, \"value\": {}}}\n",
            napis_json(&pytanie),
            napis_json(wartosc)
        );
        self.wyslij(&linia);
        true
    }

    fn przerwij(&self, komunikat: &str) {
        {
            let mut g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            if g.etap != "gotowe" && g.etap != "blad" {
                g.etap = "blad".to_owned();
                g.komunikat = komunikat.to_owned();
            }
        }
        self.zakoncz();
    }

    fn zakoncz(&self) {
        if let Some(h) = self.zegar.lock().unwrap_or_else(|e| e.into_inner()).take() {
            h.abort();
        }
        let mut g = self.proces.lock().unwrap_or_else(|e| e.into_inner());
        g.stdin.take();
        if !g.zakonczony {
            g.zakonczony = true;
            match g.child.try_wait() {
                Ok(Some(_)) => {}
                _ => {
                    let _ = g.child.kill();
                    let _ = g.child.wait();
                }
            }
        }
    }
}

fn ustaw_zegar(lg: &Arc<Logowanie>) {
    if lg.koniec() {
        return;
    }
    let lg2 = Arc::clone(lg);
    let zadanie = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs_f64(LOGOWANIE_S)).await;
        let lg3 = Arc::clone(&lg2);
        let _ = tokio::task::spawn_blocking(move || {
            lg3.przerwij("Minął czas na zalogowanie.")
        })
        .await;
    });
    let abort = zadanie.abort_handle();
    if lg.koniec() {
        abort.abort();
        return;
    }
    *lg.zegar.lock().unwrap_or_else(|e| e.into_inner()) = Some(abort);
    if lg.koniec()
        && let Some(h) = lg.zegar.lock().unwrap_or_else(|e| e.into_inner()).take()
    {
        h.abort();
    }
}

fn powod_terminala(id: &str) -> &'static str {
    match id {
        "github-copilot" => "omp pyta najpierw o adres GitHuba, a z panelu tego nie przekażę",
        "openai-codex" => {
            "logowanie z przeglądarką na tym komputerze; z telefonu wybierz ChatGPT wyżej"
        }
        "anthropic-long-lived" => "token na rok tworzy się w terminalu",
        "google" => "to klucz API Gemini: wklej go w zakładce Klucz API",
        "antigravity-cli" => "omp prosi o potwierdzenie ryzyka, a z panelu tego nie przekażę",
        "kiro" => "omp pyta o rodzaj konta przed linkiem",
        "perplexity" => "omp szuka aplikacji Perplexity na tym komputerze",
        "zai-coding-plan" => "logowanie przejmuje adres zcode:// na tym komputerze",
        _ => "tylko w terminalu",
    }
}

fn subskrypcja_znana(id: &str) -> bool {
    SUBSKRYPCJE.iter().any(|(s, _, _)| *s == id)
}

fn lista_dostawcow_z_odpowiedzi(obj: &Map<String, Value>) -> Result<Vec<Value>, ()> {
    let data: Option<&Map<String, Value>> = match obj.get("data") {
        None => None,
        Some(v) if !fjson::prawdziwa(v) => None,
        Some(Value::Object(m)) => Some(m),
        Some(_) => return Err(()),
    };
    let prov = data.and_then(|m| m.get("providers"));
    let elementy: Vec<&Value> = match prov {
        None => Vec::new(),
        Some(v) if !fjson::prawdziwa(v) => Vec::new(),
        Some(Value::Array(a)) => a.iter().collect(),
        Some(Value::Object(_)) | Some(Value::String(_)) => Vec::new(),
        Some(_) => return Err(()),
    };
    let mut znane: Vec<(String, &Map<String, Value>)> = Vec::new();
    for x in elementy {
        let Some(xobj) = x.as_object() else {
            continue;
        };
        let id_val = xobj.get("id");
        if id_val.is_some_and(|v| v.is_array() || v.is_object()) {
            return Err(());
        }
        let Some(Value::String(id)) = id_val else {
            continue;
        };
        if let Some((_, wartosc)) = znane.iter_mut().find(|(k, _)| k.as_str() == id.as_str()) {
            *wartosc = xobj;
        } else {
            znane.push((id.clone(), xobj));
        }
    }
    let dostepny = |x: &Map<String, Value>| {
        x.get("available").is_none_or(fjson::prawdziwa)
    };
    let zalogowany = |x: &Map<String, Value>| {
        x.get("authenticated").is_some_and(fjson::prawdziwa)
    };
    let mut wynik = Vec::new();
    for (id, nazwa, opis) in SUBSKRYPCJE {
        let Some((_, x)) = znane.iter().find(|(k, _)| k.as_str() == id) else {
            continue;
        };
        let x = *x;
        if !dostepny(x) {
            continue;
        }
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String(id.to_owned()));
        m.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
        m.insert("opis".to_owned(), Value::String(opis.to_owned()));
        m.insert("panel".to_owned(), Value::Bool(true));
        m.insert("zalogowany".to_owned(), Value::Bool(zalogowany(x)));
        wynik.push(Value::Object(m));
    }
    for (id, x) in &znane {
        let x = *x;
        if subskrypcja_znana(id) || !dostepny(x) {
            continue;
        }
        let nazwa = match x.get("name") {
            Some(v) if fjson::prawdziwa(v) => fjson::tekst_pythona(v),
            _ => id.clone(),
        };
        let nazwa: String = nazwa.chars().take(80).collect();
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String(id.clone()));
        m.insert("nazwa".to_owned(), Value::String(nazwa));
        m.insert(
            "opis".to_owned(),
            Value::String(powod_terminala(id).to_owned()),
        );
        m.insert("panel".to_owned(), Value::Bool(false));
        m.insert("zalogowany".to_owned(), Value::Bool(zalogowany(x)));
        wynik.push(Value::Object(m));
    }
    Ok(wynik)
}

fn dostawcy_logowania(program: &str, czas_s: f64) -> Result<Vec<Value>, ()> {
    let mut cmd = polecenie_rpc(program);
    let mut child = cmd.spawn().map_err(|_| ())?;
    let mut stdin = match child.stdin.take() {
        Some(s) => s,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(());
        }
    };
    let stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(());
        }
    };
    let child = Arc::new(Mutex::new(child));
    let stan = Arc::new((Mutex::new(false), Condvar::new()));
    let stan_t = Arc::clone(&stan);
    let child_t = Arc::clone(&child);
    let zegar = std::thread::Builder::new()
        .name("omp-login-lista".to_owned())
        .spawn(move || {
            let (lock, cv) = &*stan_t;
            let g = lock.lock().unwrap_or_else(|e| e.into_inner());
            let (g, _) = cv
                .wait_timeout_while(g, Duration::from_secs_f64(czas_s), |z| !*z)
                .unwrap_or_else(|e| e.into_inner());
            if !*g {
                let mut c = child_t.lock().unwrap_or_else(|e| e.into_inner());
                let _ = c.kill();
            }
        })
        .ok();
    let wejscie = "{\"id\": \"lista\", \"type\": \"get_login_providers\"}\n";
    let mut wynik: Result<Vec<Value>, ()> = Ok(Vec::new());
    if stdin.write_all(wejscie.as_bytes()).is_err() || stdin.flush().is_err() {
        wynik = Err(());
    } else {
        let mut reader = BufReader::new(stdout);
        let mut linia = Vec::new();
        loop {
            linia.clear();
            let Ok(n) = reader.read_until(b'\n', &mut linia) else {
                break;
            };
            if n == 0 {
                break;
            }
            let tekst = String::from_utf8_lossy(&linia);
            let Ok(r) = serde_json::from_str::<Value>(&tekst) else {
                continue;
            };
            let Some(obj) = r.as_object() else {
                continue;
            };
            if obj.get("type").and_then(Value::as_str) != Some("response")
                || obj.get("command").and_then(Value::as_str) != Some("get_login_providers")
            {
                continue;
            }
            wynik = lista_dostawcow_z_odpowiedzi(obj);
            break;
        }
    }
    drop(stdin);
    {
        let (lock, cv) = &*stan;
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        *g = true;
        cv.notify_all();
    }
    if let Some(z) = zegar {
        let _ = z.join();
    }
    {
        let mut c = child.lock().unwrap_or_else(|e| e.into_inner());
        let _ = c.kill();
        let _ = c.wait();
    }
    wynik
}

fn program_omp() -> Option<String> {
    hq_omp_sesje::program_omp().ok().flatten()
}

async fn lista_dostawcow(stan: &Stan) -> Result<Vec<Value>, BladListy> {
    {
        let g = stan.login.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(lista) = &g.lista
            && let Some(do_kiedy) = g.do_kiedy
            && do_kiedy >= Instant::now()
        {
            return Ok(lista.clone());
        }
    }
    let program = program_omp().ok_or_else(|| BladListy::Klucz(blad_brak_omp()))?;
    let wynik = tokio::task::spawn_blocking(move || dostawcy_logowania(&program, LISTA_CZAS_S)).await;
    let lista = match wynik {
        Ok(Ok(lista)) => lista,
        Ok(Err(())) | Err(_) => return Err(BladListy::Wewnetrzny),
    };
    let mut g = stan.login.lock().unwrap_or_else(|e| e.into_inner());
    g.lista = Some(lista.clone());
    g.do_kiedy = Some(Instant::now() + Duration::from_secs(LISTA_CACHE_S));
    Ok(lista)
}

fn biezace_logowanie(stan: &Stan, lid: &str) -> Result<Arc<Logowanie>, BladKlucza> {
    let g = stan.login.lock().unwrap_or_else(|e| e.into_inner());
    match &g.biezace {
        Some(b) if b.id.as_str() == lid => Ok(Arc::clone(b)),
        _ => Err(BladKlucza::new(
            404,
            "brak_logowania",
            "To logowanie już się skończyło. Zacznij od nowa.",
            "This sign-in has ended. Start again.",
        )),
    }
}

fn lid_z_sciezki(sciezka: &str, sufiks: Option<&str>) -> String {
    let mut reszta = sciezka.strip_prefix("/omp/logowania/").unwrap_or("");
    if let Some(suf) = sufiks {
        reszta = reszta.strip_suffix(suf).unwrap_or("");
    }
    percent_decode_str(reszta).decode_utf8_lossy().into_owned()
}

async fn logowania_lista(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let b = stan
        .login
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .biezace
        .clone();
    let lista = match lista_dostawcow(&stan).await {
        Ok(lista) => lista,
        Err(BladListy::Klucz(e)) => return blad_klucza_odp(&e),
        Err(BladListy::Wewnetrzny) => return blad_wewnetrzny(),
    };
    let trwa = match b {
        Some(lg) if !lg.koniec() => lg.widok(),
        _ => Value::Null,
    };
    let mut mapa = Map::new();
    mapa.insert("dostawcy".to_owned(), Value::Array(lista));
    mapa.insert("trwa".to_owned(), trwa);
    crate::odpowiedz_json(200, &Value::Object(mapa))
}

async fn logowanie_start(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let b = match czytaj_cialo(
        &czesci.headers,
        cialo,
        LOGOWANIE_CIALO_MAKS,
        waliduj_logowanie_body,
    )
    .await
    {
        Ok(b) => b,
        Err(odp) => return odp,
    };
    if !subskrypcja_znana(&b.dostawca) {
        return blad_klucza_odp(&BladKlucza::new(
            422,
            "zly_dostawca",
            "Tego logowania nie da się zrobić z panelu.",
            "This sign-in cannot be done from the dashboard.",
        ));
    }
    let stare = stan
        .login
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .biezace
        .clone();
    if let Some(stare) = stare
        && !stare.koniec()
    {
        let wynik = tokio::task::spawn_blocking(move || stare.przerwij("Zaczęto inne logowanie."))
            .await;
        if wynik.is_err() {
            return blad_wewnetrzny();
        }
    }
    let Some(program) = program_omp() else {
        return blad_klucza_odp(&blad_brak_omp());
    };
    let stan_cb = stan.clone();
    let po = Box::new(move || {
        {
            let mut g = stan_cb.login.lock().unwrap_or_else(|e| e.into_inner());
            g.do_kiedy = None;
        }
        invalidate_okna(&stan_cb.okna);
        let ma = wpisy_omp(stan_cb.jarvo_dir.as_path())
            .is_ok_and(|l| l.iter().any(|(_, w)| w.blad.is_empty()));
        if ma {
            crate::limity::po_zapisie();
        }
    });
    let dostawca = b.dostawca.clone();
    let nowe = match tokio::task::spawn_blocking(move || {
        Logowanie::nowy(&program, &dostawca, po)
    })
    .await
    {
        Ok(Ok(lg)) => lg,
        Ok(Err(_)) | Err(_) => return blad_wewnetrzny(),
    };
    {
        let mut g = stan.login.lock().unwrap_or_else(|e| e.into_inner());
        g.biezace = Some(Arc::clone(&nowe));
    }
    ustaw_zegar(&nowe);
    for _ in 0..80 {
        if nowe.etap() != "laczy" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    crate::odpowiedz_json(200, &nowe.widok())
}

async fn logowanie_stan(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let lid = lid_z_sciezki(request.uri().path(), None);
    let lg = match biezace_logowanie(&stan, &lid) {
        Ok(lg) => lg,
        Err(e) => return blad_klucza_odp(&e),
    };
    crate::odpowiedz_json(200, &lg.widok())
}

async fn logowanie_kod(State(stan): State<Stan>, request: Request) -> Response {
    let sciezka = request.uri().path().to_owned();
    let (czesci, cialo) = request.into_parts();
    let b = match czytaj_cialo(&czesci.headers, cialo, KOD_CIALO_MAKS, waliduj_kod_body).await {
        Ok(b) => b,
        Err(odp) => return odp,
    };
    let lid = lid_z_sciezki(&sciezka, Some("/kod"));
    let lg = match biezace_logowanie(&stan, &lid) {
        Ok(lg) => lg,
        Err(e) => return blad_klucza_odp(&e),
    };
    let kod = system::py_strip(&b.kod);
    if !lg.wklej(kod) {
        return blad_klucza_odp(&BladKlucza::new(
            409,
            "bez_prosby",
            "omp teraz nie czeka na kod.",
            "omp is not waiting for a code now.",
        ));
    }
    for _ in 0..40 {
        if lg.etap() != "link" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    crate::odpowiedz_json(200, &lg.widok())
}

async fn logowanie_przerwij(State(stan): State<Stan>, request: Request) -> Response {
    let lid = lid_z_sciezki(request.uri().path(), None);
    let lg = match biezace_logowanie(&stan, &lid) {
        Ok(lg) => lg,
        Err(e) => return blad_klucza_odp(&e),
    };
    if tokio::task::spawn_blocking(move || lg.przerwij("Logowanie przerwane."))
        .await
        .is_err()
    {
        return blad_wewnetrzny();
    }
    let mut mapa = Map::new();
    mapa.insert("ok".to_owned(), Value::Bool(true));
    crate::odpowiedz_json(200, &Value::Object(mapa))
}
