//! Start aplikacji Jarvo w panelu Rusta: logika `hq/plugin/aplikacja.py` oraz trasy `GET /app`,
//! `GET /podpowiedzi`, `POST /podpowiedzi/{pid}/reakcja`, `POST /app/poznanie` i `POST /app/pierwsza-sesja`
//! z `hq/plugin/trasy_aplikacji.py`. Ścieżki bez prefiksu wtyczki; rodzic dokłada prefiks, klucz panelu i
//! globalny CSRF zapisu. `home` to korzeń danych Hermesa (`HERMES_HOME` po normalizacji w `main.rs`).

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use chrono::{Local, TimeZone};
use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona};
use jarvo_rdzen::fundament::sciezka::{rodzic_pathlib, tekst_sciezki};
use jarvo_rdzen::fundament::tekst as ftekst;
use jarvo_rdzen::hq_agenci::{self, Agenci};
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::hq_omp_sesje::{self, BrakZaleznosci};
use jarvo_rdzen::hq_podpowiedzi::{self, BladPodpowiedzi, Nawyki};
use jarvo_rdzen::hq_rozmowcy;
use jarvo_rdzen::hq_rozmowy::{BazaSqlite, Kontekst, Rozmowy};
use jarvo_rdzen::hq_sciezki;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use percent_encoding::percent_decode_str;
use regex::Regex;
use serde_json::{Map, Value};
use serde_yaml::Value as Yaml;

const BRAMA_MLODA_S: f64 = 120.0;
const BRAMA_PO_OK_S: f64 = 60.0;
const MODEL_CACHE_S: f64 = 30.0;
const BRAMA_CACHE_S: f64 = 3.0;
const HISTORIA_WATKI: i64 = 5;
const HISTORIA_DNI: i64 = 7;
const HISTORIA_CACHE_S: f64 = 600.0;
const FIRMA_MAKS: usize = 60;
const IMIE_MAKS: usize = 40;
const POZNANIE_POLE_MAKS: usize = 120;
const POZNANIE_LINK_MAKS: usize = 200;
const POZNANIE_LISTA_MAKS: usize = 6;
const CIALO_MAKS: usize = 64_000;
const CIALO_PIERWSZEJ_MAKS: usize = 256;
const UPLOAD_MAX: i64 = 52_428_800;
const ZALACZNIKI_MAKS: i64 = 8;
const OBRAZY_MAKS: i64 = 4;
const OBRAZY_BAJTY: i64 = 7_000_000;
const PODPOWIEDZ_MAKS: usize = 96;
const UPDATER_STALE_S: f64 = 300.0;
const PRACA_STALE_S: f64 = 120.0;
const DEZYCJE_CACHE_S: f64 = 5.0;
const ZASOBY_WSZYSTKIE: &str = "app-rdzen-";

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

const LINKI: [(&str, &str); 8] = [
    ("strona", "Strona"),
    ("instagram", "Instagram"),
    ("facebook", "Facebook"),
    ("tiktok", "TikTok"),
    ("youtube", "YouTube"),
    ("linkedin", "LinkedIn"),
    ("mapy", "Mapy Google"),
    ("inne", "Link"),
];
const RODZAJE_LINKOW: [&str; 8] = [
    "strona",
    "instagram",
    "facebook",
    "tiktok",
    "youtube",
    "linkedin",
    "mapy",
    "inne",
];
const RODZAJE_REAKCJI: [&str; 4] = ["pokazana", "kliknieta", "odrzucona", "nigdy"];

const SZABLON_USER: &str = r##"# Profil użytkownika (wspólny dla floty)

<!-- Czytają go wszyscy agenci. Tylko informacje przydatne w pracy. Bez haseł, numerów dokumentów, danych o zdrowiu. -->
updated: <RRRR-MM-DD>

## Kim jestem
- Imię / jak się zwracać:
- Czym się zajmuję:
- Firma / marki (nazwa → strona → brand kit):
- Strefa czasowa: Europe/Warsaw

## Dane do formularzy i kont
- Imię i nazwisko w formularzach:
- Telefon do rejestracji:
- Kraj:
- Data urodzenia:
- E-mail do rejestracji:

## Cele (najbliższe 3 miesiące)
-

## Jak ze mną pracować
- Długość odpowiedzi:
- Ton:
- Kiedy przeszkadzać / godziny ciszy:
- Język: polski

## Narzędzia i konta
-

## Granice
- Nigdy bez pytania:
- Budżety:
"##;

const PIERWSZA_TYTUL_PL: &str = "Pierwsza sesja";
const PIERWSZA_TYTUL_EN: &str = "First session";
const PIERWSZA_SYSTEM_PL: &str = "Mózg podłączony. Jarvo zaczyna pierwszą sesję.";
const PIERWSZA_SYSTEM_EN: &str = "Brain connected. Jarvo is starting the first session.";
const PIERWSZA_PROSBA: &str = concat!(
    "[Pierwsza sesja] Właściciel skończył pierwsze spotkanie w aplikacji i właśnie podłączył mózg. ",
    "Użyj skilla `pierwsza-sesja`: przeczytaj USER.md, przywitaj się krótko, załóż trzy karty naraz ",
    "(Web: szybki audyt strony, Sherlock: 3 konkurentów, Łowca: 10 firm z okolicy, które mogą kupić), ",
    "a po wynikach podsumuj 3 najważniejsze ruchy na ten tydzień."
);

const RADA_POMOCNIKA_PL: &str = concat!(
    "Pomocnik aktualizacji nie działa. W terminalu: jarvo serwis --restart aktualizacje ",
    "(gdy serwis Jarva stoi: jarvo up). Zaktualizować możesz też poleceniem jarvo update."
);
const RADA_POMOCNIKA_EN: &str = concat!(
    "The update helper is not running. In a terminal run: jarvo serwis --restart aktualizacje ",
    "(if the Jarvo service is stopped: jarvo up). You can also update with: jarvo update."
);
const RADA_POMOCNIKA_POLECENIE: &str = "jarvo serwis --restart aktualizacje";

const ZLY_TYP_PL: &str = "Treść musi być w JSON.";
const ZLY_TYP_EN: &str = "The body must be JSON.";
const ZA_DUZE_PL: &str = "Za duża wiadomość: wyślij mniejsze albo mniej obrazów.";
const ZA_DUZE_EN: &str = "The message is too large: send smaller or fewer images.";
const NIEZNANA_PL: &str = "Nie ma takiej podpowiedzi.";
const NIEZNANA_EN: &str = "No such suggestion.";
const ZLE_MIEJSCE_PL: &str = "Nieznane miejsce podpowiedzi.";
const ZLE_MIEJSCE_EN: &str = "Unknown suggestion place.";
const PODAJ_IMIE_PL: &str = "Podaj imię.";
const PODAJ_IMIE_EN: &str = "Enter your name.";
const ZAPIS_PROFILU_PL: &str = "Nie udało się zapisać profilu.";
const ZAPIS_PROFILU_EN: &str = "Could not save the profile.";
const BRAK_MODELU_PL: &str = "Najpierw podłącz mózg.";
const BRAK_MODELU_EN: &str = "Connect the brain first.";
const BRAK_PROFILU_PL: &str = "Najpierw się poznajmy.";
const BRAK_PROFILU_EN: &str = "Let's get to know each other first.";
const SILNIK_START_PL: &str = "Rozmowy jeszcze startują. Spróbuj za chwilę.";
const SILNIK_START_EN: &str = "Conversations are still starting. Try again in a moment.";
const ZAPIS_SESJI_PL: &str = "Nie udało się zacząć sesji.";
const ZAPIS_SESJI_EN: &str = "Could not start the session.";

static REAKCJA_KLUCZ_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_:.-]{1,96}$").expect("wzór klucza reakcji"));
static FIRMA_SPLIT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*(?:→|->|\||;)\s*").expect("wzór podziału firmy"));
static NAZWA_SIECI_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[a-z0-9]([a-z0-9-]{0,62})(\.[a-z0-9]([a-z0-9-]{0,62}))*\z")
        .expect("wzór nazwy MagicDNS")
});
static ID_RUTYNY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*-\s*id:\s*["']?([A-Za-z0-9_.-]+)"#).expect("wzór id rutyny")
});

#[derive(Debug, Clone)]
struct Stan {
    home: Arc<PathBuf>,
    jarvo_dir: Arc<PathBuf>,
    user_md: Arc<PathBuf>,
    pierwsza: Arc<PathBuf>,
    wersja: Arc<String>,
    limit: i64,
    hub: crate::strumien::Hub,
    gotowosc: Arc<Gotowosc>,
    nawyki: Arc<Nawyki>,
    decyzje: Arc<Mutex<Option<(Instant, Vec<Value>)>>>,
    pierwsza_zamek: Arc<Mutex<()>>,
}

#[derive(Debug)]
struct Gotowosc {
    home: PathBuf,
    profil: PathBuf,
    user_md: PathBuf,
    pierwsza: PathBuf,
    api_base: String,
    stan: Mutex<StanGotowosci>,
}

#[derive(Debug, Default)]
struct StanGotowosci {
    historia: Option<(f64, bool)>,
    model: Option<(f64, Value)>,
    brama: Option<(f64, String)>,
    brama_ok_at: Option<f64>,
    model_liczy: bool,
    pokolenie: u64,
}

#[derive(Debug)]
struct StatusHermesa {
    sposob: String,
    polaczony: bool,
    zmienne: Vec<String>,
}

#[derive(Debug)]
struct ReakcjaDane {
    rodzaj: String,
    klucz: Option<String>,
}

#[derive(Debug)]
struct LinkDane {
    rodzaj: String,
    wartosc: String,
}

#[derive(Debug)]
struct PoznanieDane {
    imie: String,
    firma: String,
    zajecie: String,
    linki: Vec<LinkDane>,
    cele: Vec<String>,
}

#[derive(Debug)]
struct PierwszaDane {
    jezyk: String,
}

enum BladApp {
    Wewnetrzny,
}

enum BladPierwsza {
    Silnik,
    BrakModelu,
    BrakProfilu,
    Zapis,
    Wewnetrzny,
}

enum BladPoznania {
    Zapis,
}

pub(crate) fn router(home: PathBuf, hub: crate::strumien::Hub) -> axum::Router {
    let home = system::pathlib(home.as_os_str());
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let profil = system::pathlib(home.join("profiles").join("jarvo").as_os_str());
    let user_md = system::pathlib(
        jarvo_dir
            .join("knowledge")
            .join("user")
            .join("USER.md")
            .as_os_str(),
    );
    let pierwsza = system::pathlib(
        home.join("jarvo")
            .join("state")
            .join("pierwsza-sesja.json")
            .as_os_str(),
    );
    let api_base = api_base_z_otoczenia();
    let wersja = wersja_paczki(&home);
    let limit = limit_przebiegow();
    let gotowosc = Arc::new(Gotowosc::nowa(
        home.clone(),
        profil.clone(),
        user_md.clone(),
        pierwsza.clone(),
        api_base.clone(),
    ));
    let nawyki = Arc::new(Nawyki::new(
        &jarvo_dir.join("state").join("nawyki.db"),
    ));
    let stan = Stan {
        home: Arc::new(home),
        jarvo_dir: Arc::new(jarvo_dir),
        user_md: Arc::new(user_md),
        pierwsza: Arc::new(pierwsza),
        wersja: Arc::new(wersja),
        limit,
        hub,
        gotowosc,
        nawyki,
        decyzje: Arc::new(Mutex::new(None)),
        pierwsza_zamek: Arc::new(Mutex::new(())),
    };
    Router::new()
        .route("/app", get(trasa_app))
        .route("/podpowiedzi", get(trasa_podpowiedzi))
        .route("/podpowiedzi/{pid}/reakcja", post(trasa_reakcja))
        .route("/app/poznanie", post(trasa_poznanie))
        .route("/app/pierwsza-sesja", post(trasa_pierwsza))
        .with_state(stan)
}

fn api_base_z_otoczenia() -> String {
    match std::env::var("JARVO_HQ_API_BASE") {
        Ok(v) if !v.is_empty() => v,
        _ => format!(
            "http://127.0.0.1:{}",
            std::env::var("API_SERVER_PORT").unwrap_or_else(|_| "8642".to_owned())
        ),
    }
}

fn limit_przebiegow() -> i64 {
    if let Ok(raw) = std::env::var("JARVO_HQ_MAX_PRZEBIEGOW") {
        let t = system::py_strip(&raw);
        if !t.is_empty() && t.is_ascii() && t.bytes().all(|b| b.is_ascii_digit()) {
            let n = t.parse::<i128>().unwrap_or(i128::MAX);
            return n.clamp(1, 32) as i64;
        }
    }
    let cpu = std::thread::available_parallelism()
        .map(|n| n.get() as i64)
        .unwrap_or(1);
    ((cpu + 4).min(32) - 3).clamp(1, 8)
}

fn fleet_file(home: &Path) -> PathBuf {
    home.join("plugins")
        .join("jarvo-hq")
        .join("dashboard")
        .join("fleet.json")
}

fn agencja(stan: &Stan) -> (Agenci, bool) {
    let agenci_json = stan.jarvo_dir.join("state").join("agenci.json");
    let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
    (
        Agenci::nowy(fleet_file(stan.home.as_path()), agenci_json),
        tryb,
    )
}

fn wersja_paczki(home: &Path) -> String {
    let plugin_dir = home.join("plugins").join("jarvo-hq").join("dashboard");
    let zasoby = plugin_dir.join("dist").join("zasoby");
    if let Ok(entries) = fs::read_dir(&zasoby) {
        let mut nazwy: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with(ZASOBY_WSZYSTKIE) && n.ends_with(".js"))
            .collect();
        nazwy.sort();
        if let Some(nazwa) = nazwy.first() {
            let stem = nazwa.as_str().strip_suffix(".js").unwrap_or(nazwa.as_str());
            if let Some((_, skrot)) = stem.rsplit_once('-') {
                return skrot.to_owned();
            }
        }
    }
    let Ok(tekst) = przenosne::czytaj_tekst(
        &plugin_dir.join("manifest.json"),
        Kodowanie::Utf8,
        1,
    ) else {
        return String::new();
    };
    let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(&tekst) else {
        return String::new();
    };
    mapa.get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn naglowek_latin1(naglowki: &HeaderMap, nazwa: &str) -> String {
    match naglowki.get(nazwa) {
        None => String::new(),
        Some(v) => match v.to_str() {
            Ok(s) => s.to_owned(),
            Err(_) => v.as_bytes().iter().map(|&b| b as char).collect(),
        },
    }
}

fn silnik_wlaczony(naglowki: &HeaderMap) -> bool {
    let env_wylaczony = std::env::var("JARVO_HQ_SILNIK").ok().as_deref() == Some("0");
    let naglowek = naglowek_latin1(naglowki, "x-jarvo-silnik");
    !env_wylaczony && system::py_strip(&naglowek) != "0"
}

fn silnik_hello(naglowki: &HeaderMap) -> &'static str {
    if std::env::var("JARVO_HQ_SILNIK").ok().as_deref() == Some("0") {
        "wylaczony"
    } else if system::py_strip(&naglowek_latin1(naglowki, "x-jarvo-silnik")) == "0" {
        "awaria"
    } else {
        "ok"
    }
}

async fn trasa_app(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    let engine_on = silnik_wlaczony(request.headers());
    let silnik = silnik_hello(request.headers());
    let stan2 = stan.clone();
    let wynik = tokio::task::spawn_blocking(move || zbuduj_app(&stan2, engine_on, silnik)).await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

fn zbuduj_app(stan: &Stan, engine_on: bool, silnik: &str) -> Result<Value, BladApp> {
    let db_opt = if engine_on {
        crate::rozmowy::baza(stan.home.as_path()).ok()
    } else {
        None
    };
    let db_ref = db_opt.as_ref();
    let (wlasciciel, gotowosc) = gotowosc_calosc(&stan.gotowosc, engine_on, db_ref);
    let (mut agenci, tryb) = agencja(stan);
    let lista = agenci.lista(tryb).map_err(|_| BladApp::Wewnetrzny)?;
    let rozmowcy = if engine_on {
        lista_rozmowcow(stan.home.as_path(), db_ref)
    } else {
        Vec::new()
    };
    let pytania = decyzje(stan);
    let aktualizacja = stan_aktualizacji(stan, engine_on, db_ref).map_err(|_| BladApp::Wewnetrzny)?;
    let dostep = dostep_panelu(stan.jarvo_dir.as_path());
    let raporty = crate::raporty::archiwum(stan.home.as_path())
        .licznik()
        .unwrap_or(Value::Null);
    let aplikacje = Value::Array(crate::aplikacje::lista(stan.home.as_path()));
    let obrazy_wprost = if engine_on {
        obrazy_wprost(db_ref)
    } else {
        true
    };
    let komputer = std::env::var("JARVO_KOMPUTER").ok().as_deref() == Some("1");
    let agenci_wlasni = agenci_wlasni_dostepni();
    let glos = glos_dostepny();
    let e2e = std::env::var("JARVO_E2E").ok().as_deref() == Some("1");
    let katalog_danych = hq_sciezki::jako_tekst(stan.home.as_os_str())
        .to_string_lossy()
        .into_owned();

    let mut ustawienia = Map::new();
    ustawienia.insert(
        "limit_przebiegow".to_owned(),
        if engine_on {
            Value::from(stan.limit)
        } else {
            Value::Null
        },
    );
    ustawienia.insert("upload_max".to_owned(), Value::from(UPLOAD_MAX));
    ustawienia.insert("zalaczniki_max".to_owned(), Value::from(ZALACZNIKI_MAKS));
    ustawienia.insert("obrazy_max".to_owned(), Value::from(OBRAZY_MAKS));
    ustawienia.insert("obrazy_body_max".to_owned(), Value::from(OBRAZY_BAJTY));

    let mut funkcje = Map::new();
    funkcje.insert("obrazy_wprost".to_owned(), Value::Bool(obrazy_wprost));
    funkcje.insert("komputer".to_owned(), Value::Bool(komputer));
    funkcje.insert("agenci_wlasni".to_owned(), Value::Bool(agenci_wlasni));
    funkcje.insert("glos".to_owned(), Value::Bool(glos));
    funkcje.insert("e2e".to_owned(), Value::Bool(e2e));

    let mut out = Map::new();
    out.insert("wersja".to_owned(), Value::String(stan.wersja.as_ref().clone()));
    out.insert("silnik".to_owned(), Value::String(silnik.to_owned()));
    out.insert("agenci".to_owned(), Value::Array(lista));
    out.insert(
        "rozmowcy".to_owned(),
        Value::Array(rozmowcy.into_iter().map(Value::Object).collect()),
    );
    out.insert("wlasciciel".to_owned(), wlasciciel);
    out.insert("gotowosc".to_owned(), gotowosc);
    out.insert("ustawienia".to_owned(), Value::Object(ustawienia));
    out.insert("funkcje".to_owned(), Value::Object(funkcje));
    out.insert("decyzje".to_owned(), Value::from(pytania.len() as i64));
    out.insert("aktualizacja".to_owned(), aktualizacja);
    out.insert("dostep".to_owned(), dostep);
    out.insert("raporty".to_owned(), raporty);
    out.insert("katalog_danych".to_owned(), Value::String(katalog_danych));
    out.insert("aplikacje".to_owned(), aplikacje);
    Ok(Value::Object(out))
}

async fn trasa_podpowiedzi(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    let pary = pary_zapytania(request.uri().query());
    let miejsce = parametr(&pary, "miejsce").unwrap_or("start");
    if miejsce != "start" {
        return crate::blad(422, "zle_dane", ZLE_MIEJSCE_PL, ZLE_MIEJSCE_EN);
    }
    let engine_on = silnik_wlaczony(request.headers());
    let stan2 = stan.clone();
    let wynik = tokio::task::spawn_blocking(move || zbuduj_podpowiedzi(&stan2, engine_on)).await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

fn zbuduj_podpowiedzi(stan: &Stan, engine_on: bool) -> Result<Value, BladApp> {
    let db_opt = if engine_on {
        crate::rozmowy::baza(stan.home.as_path()).ok()
    } else {
        None
    };
    let db_ref = db_opt.as_ref();
    let rows: Vec<Value> = if engine_on {
        match db_ref {
            Some(db) => match db.czeka_na_wlasciciela(
                db.polaczenie(),
                hq_podpowiedzi::CZEKA_MAKS,
                czas_teraz() - 86400.0,
            ) {
                Ok(lista) => lista.into_iter().map(Value::Object).collect(),
                Err(_) => Vec::new(),
            },
            None => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let pytania = decyzje(stan);
    let czeka = hq_podpowiedzi::czeka_wiersze(&rows, &pytania)
        .map_err(|_| BladApp::Wewnetrzny)?;
    let (mut agenci, tryb) = agencja(stan);
    let lista_agentow = agenci.lista(tryb).map_err(|_| BladApp::Wewnetrzny)?;
    let floty: Vec<String> = lista_agentow
        .iter()
        .map(|a| {
            a.get("name")
                .map(tekst_pythona)
                .unwrap_or_default()
        })
        .collect();
    let czeka_len = czeka.as_array().map_or(0, |a| a.len() as i64);
    let mut wynik = start_domyslny();
    if !stan.gotowosc.historia(engine_on, db_ref) {
        let mut zegar = || Ok::<f64, Blad>(czas_teraz());
        let mut przerwanie = || Ok::<(), io::Error>(());
        if let Ok(Value::Object(m)) =
            stan.nawyki
                .start(&floty, czeka_len, &mut zegar, &mut przerwanie)
        {
            wynik = m;
        }
    }
    wynik.insert("czeka".to_owned(), czeka);
    Ok(Value::Object(wynik))
}

fn start_domyslny() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("tryb".to_owned(), Value::String("start".to_owned()));
    m.insert("podpowiedzi".to_owned(), Value::Array(Vec::new()));
    m.insert("wersja".to_owned(), Value::String(String::new()));
    m
}

async fn trasa_reakcja(State(stan): State<Stan>, request: Request) -> Response {
    let sciezka = request.uri().path().to_owned();
    let Some(pid) = pid_reakcji(&sciezka) else {
        return domyslny_404();
    };
    let (czesci, cialo) = request.into_parts();
    let body = match czytaj_cialo(
        &czesci.headers,
        cialo,
        CIALO_MAKS,
        waliduj_reakcje,
    )
    .await
    {
        Ok(b) => b,
        Err(odp) => return odp,
    };
    if !podpowiedz_wzor(&pid) {
        return crate::blad(409, "nieznana", NIEZNANA_PL, NIEZNANA_EN);
    }
    let nawyki = stan.nawyki.clone();
    let pid2 = pid.clone();
    let wynik = tokio::task::spawn_blocking(move || {
        let mut zegar = || Ok::<f64, Blad>(czas_teraz());
        let mut przerwanie = || Ok::<(), io::Error>(());
        nawyki.reakcja(
            &pid2,
            &body.rodzaj,
            body.klucz.as_deref(),
            &Value::Object(Map::new()),
            &mut zegar,
            &mut przerwanie,
        )
    })
    .await;
    match wynik {
        Ok(Ok(_)) => bez_tresci(),
        Ok(Err(BladPodpowiedzi::Rdzen(Blad::Komunikat {
            rodzaj: Rodzaj::Nieznana,
            ..
        }))) => crate::blad(409, "nieznana", NIEZNANA_PL, NIEZNANA_EN),
        _ => blad_wewnetrzny(),
    }
}

async fn trasa_poznanie(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let body = match czytaj_cialo(
        &czesci.headers,
        cialo,
        CIALO_MAKS,
        waliduj_poznanie,
    )
    .await
    {
        Ok(b) => b,
        Err(odp) => return odp,
    };
    if wiersz_poznania(&body.imie, IMIE_MAKS).is_empty() {
        return crate::blad(422, "zle_dane", PODAJ_IMIE_PL, PODAJ_IMIE_EN);
    }
    let engine_on = silnik_wlaczony(&czesci.headers);
    let stan2 = stan.clone();
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladPoznania> {
        let wlasciciel = stan2
            .gotowosc
            .zapisz_poznanie(&body)
            .map_err(|_| BladPoznania::Zapis)?;
        let db_opt = if engine_on {
            crate::rozmowy::baza(stan2.home.as_path()).ok()
        } else {
            None
        };
        let (_w, gotowosc) = gotowosc_calosc(&stan2.gotowosc, engine_on, db_opt.as_ref());
        let mut out = Map::new();
        out.insert("wlasciciel".to_owned(), wlasciciel);
        out.insert("gotowosc".to_owned(), gotowosc);
        Ok(Value::Object(out))
    })
    .await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(BladPoznania::Zapis)) => {
            crate::blad(500, "zapis", ZAPIS_PROFILU_PL, ZAPIS_PROFILU_EN)
        }
        Err(_) => blad_wewnetrzny(),
    }
}

async fn trasa_pierwsza(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let body = match czytaj_cialo(
        &czesci.headers,
        cialo,
        CIALO_PIERWSZEJ_MAKS,
        waliduj_pierwsza,
    )
    .await
    {
        Ok(b) => b,
        Err(odp) => return odp,
    };
    if !silnik_wlaczony(&czesci.headers) {
        return crate::blad(503, "silnik", SILNIK_START_PL, SILNIK_START_EN);
    }
    let stan2 = stan.clone();
    let wynik = tokio::task::spawn_blocking(move || pierwsza_sesja_start(&stan2, &body.jezyk)).await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(BladPierwsza::Silnik)) => {
            crate::blad(503, "silnik", SILNIK_START_PL, SILNIK_START_EN)
        }
        Ok(Err(BladPierwsza::BrakModelu)) => {
            crate::blad(409, "brak_modelu", BRAK_MODELU_PL, BRAK_MODELU_EN)
        }
        Ok(Err(BladPierwsza::BrakProfilu)) => {
            crate::blad(409, "brak_profilu", BRAK_PROFILU_PL, BRAK_PROFILU_EN)
        }
        Ok(Err(BladPierwsza::Zapis)) => {
            crate::blad(500, "zapis", ZAPIS_SESJI_PL, ZAPIS_SESJI_EN)
        }
        Ok(Err(BladPierwsza::Wewnetrzny)) | Err(_) => blad_wewnetrzny(),
    }
}

fn pierwsza_sesja_start(stan: &Stan, jezyk: &str) -> Result<Value, BladPierwsza> {
    let db = crate::rozmowy::baza(stan.home.as_path()).map_err(|_| BladPierwsza::Silnik)?;
    let baza = db.polaczenie();
    if let Some(jest) = pierwsza_sesja(stan.pierwsza.as_path()) {
        let istniejacy = jest
            .get("watek_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let wid = istniejacy_watek(&db, &istniejacy).map_err(|_| BladPierwsza::Wewnetrzny)?;
        return Ok(wynik_pierwszej(wid, false));
    }
    stan.gotowosc.odswiez();
    let model = gotowosc_model(&stan.gotowosc);
    if !model.get("polaczony").is_some_and(prawdziwa) {
        return Err(BladPierwsza::BrakModelu);
    }
    let wlasciciel = wlasciciel_sciezka(stan.user_md.as_path());
    let ma_imie = wlasciciel
        .get("imie")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    if !ma_imie {
        return Err(BladPierwsza::BrakProfilu);
    }
    let _guard = stan
        .pierwsza_zamek
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(jest) = pierwsza_sesja(stan.pierwsza.as_path()) {
        let istniejacy = jest
            .get("watek_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let wid = istniejacy_watek(&db, &istniejacy).map_err(|_| BladPierwsza::Wewnetrzny)?;
        return Ok(wynik_pierwszej(wid, false));
    }
    let tytul = if jezyk == "en" {
        PIERWSZA_TYTUL_EN
    } else {
        PIERWSZA_TYTUL_PL
    };
    let tekst = if jezyk == "en" {
        PIERWSZA_SYSTEM_EN
    } else {
        PIERWSZA_SYSTEM_PL
    };
    let mut ot = crate::rozmowy::System;
    let mut przerwanie = || Ok::<(), io::Error>(());
    let mut k = Kontekst {
        ot: &mut ot,
        przerwanie: &mut przerwanie,
    };
    let w = db
        .utworz_watek(
            &mut k,
            tytul,
            "zwykly",
            "jarvo",
            None,
            Some("wlasciciel"),
            None,
            false,
        )
        .map_err(|_| BladPierwsza::Wewnetrzny)?;
    let wid = w
        .get("id")
        .and_then(Value::as_str)
        .ok_or(BladPierwsza::Wewnetrzny)?
        .to_owned();
    let mut dane_wpisu = Map::new();
    dane_wpisu.insert("typ".to_owned(), Value::String("pierwsza_sesja".to_owned()));
    let wpis = db
        .dodaj_wpis(
            &mut k,
            &wid,
            "system",
            tekst,
            "",
            &[],
            "jarvo",
            &[],
            &[],
            &dane_wpisu,
            None,
            None,
        )
        .map_err(|_| BladPierwsza::Wewnetrzny)?;
    let wpis_id = wpis
        .get("id")
        .and_then(Value::as_str)
        .ok_or(BladPierwsza::Wewnetrzny)?
        .to_owned();
    let at = wpis
        .get("utworzony_at")
        .and_then(Value::as_f64)
        .ok_or(BladPierwsza::Wewnetrzny)?;
    if zapisz_pierwsza_sesja(stan.pierwsza.as_path(), &wid, at).is_err() {
        return Err(BladPierwsza::Zapis);
    }
    let mut dane_wpisu_zd = Map::new();
    dane_wpisu_zd.insert("watek_id".to_owned(), Value::String(wid.clone()));
    dane_wpisu_zd.insert("wpis".to_owned(), Value::Object(wpis));
    stan
        .hub
        .nadaj("watek.wpis", Value::Object(dane_wpisu_zd), Some(wid.as_str()));
    db.zapewnij_czlonka(&mut k, &wid, "jarvo", "rozmowa")
        .map_err(|_| BladPierwsza::Wewnetrzny)?;
    let zaplecze = w
        .get("zaplecze")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| "hermes".to_owned());
    let mut payload = Map::new();
    payload.insert(
        "prosba".to_owned(),
        Value::String(PIERWSZA_PROSBA.to_owned()),
    );
    payload.insert("obrazy".to_owned(), Value::Array(Vec::new()));
    let mut pola = Map::new();
    pola.insert("watek_id".to_owned(), Value::String(wid.clone()));
    pola.insert("wpis_id".to_owned(), Value::String(wpis_id.clone()));
    pola.insert("agent".to_owned(), Value::String("jarvo".to_owned()));
    pola.insert("rola".to_owned(), Value::String("rozmowa".to_owned()));
    pola.insert("zrodlo".to_owned(), Value::String("system".to_owned()));
    pola.insert("lancuch_id".to_owned(), Value::String(wpis_id));
    pola.insert(
        "lancuch_zrodlo".to_owned(),
        Value::String("wpis".to_owned()),
    );
    pola.insert("autor".to_owned(), Value::Null);
    pola.insert("payload".to_owned(), Value::Object(payload));
    pola.insert("nadzorowany".to_owned(), Value::Bool(false));
    pola.insert("ponowienie_z".to_owned(), Value::Null);
    pola.insert("hop".to_owned(), Value::from(0i64));
    pola.insert("zaplecze".to_owned(), Value::String(zaplecze));
    let p = db
        .dodaj_przebieg(&mut k, None, pola)
        .map_err(|_| BladPierwsza::Wewnetrzny)?;
    let mut dane_stanu = Map::new();
    dane_stanu.insert(
        "przebieg".to_owned(),
        Value::Object(widok_przebiegu(&p)),
    );
    stan
        .hub
        .nadaj("przebieg.stan", Value::Object(dane_stanu), Some(wid.as_str()));
    status_watku(&db, &mut k, &stan.hub, &wid).map_err(|_| BladPierwsza::Wewnetrzny)?;
    db.aktywnosc(
        &mut k,
        &wid,
        at,
        Some(tekst.to_owned()),
        0,
        None,
        None,
    )
    .map_err(|_| BladPierwsza::Wewnetrzny)?;
    let nowy = db
        .watek(baza, &wid)
        .map_err(|_| BladPierwsza::Wewnetrzny)?
        .unwrap_or(w);
    let mut dane_zmiany = Map::new();
    dane_zmiany.insert("watek".to_owned(), Value::Object(watek_krotki(&nowy)));
    stan
        .hub
        .nadaj("watek.zmiana", Value::Object(dane_zmiany), None);
    Ok(wynik_pierwszej(wid, true))
}

fn wynik_pierwszej(watek_id: String, nowa: bool) -> Value {
    let mut m = Map::new();
    m.insert("watek_id".to_owned(), Value::String(watek_id));
    m.insert("nowa".to_owned(), Value::Bool(nowa));
    Value::Object(m)
}

fn istniejacy_watek(
    db: &Rozmowy<BazaSqlite>,
    wid: &str,
) -> Result<String, jarvo_rdzen::hq_rozmowy::BladSqlite> {
    let w = db.watek(db.polaczenie(), wid)?;
    match w {
        Some(w) if !w.get("usuniety_at").is_some_and(prawdziwa) => Ok(wid.to_owned()),
        _ => Ok(String::new()),
    }
}

fn status_watku(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    wid: &str,
) -> Result<(), jarvo_rdzen::hq_rozmowy::BladSqlite> {
    let Some(w) = db.watek(db.polaczenie(), wid)? else {
        return Ok(());
    };
    let aktywne: Vec<Map<String, Value>> = db
        .przebiegi_watku(db.polaczenie(), wid, true)?
        .into_iter()
        .filter(|p| p.get("zrodlo").and_then(Value::as_str) != Some("nadzor"))
        .collect();
    let status = if aktywne
        .iter()
        .any(|p| p.get("stan").and_then(Value::as_str) == Some("czeka_na_zgode"))
    {
        "czeka"
    } else if !aktywne.is_empty() {
        "pracuje"
    } else if w.get("status").and_then(Value::as_str) == Some("blad") {
        "blad"
    } else {
        "cisza"
    };
    if w.get("status").and_then(Value::as_str) != Some(status) {
        let mut pola = Map::new();
        pola.insert("status".to_owned(), Value::String(status.to_owned()));
        if let Some(nowy) = db.zmien(k, wid, pola)? {
            let mut dane = Map::new();
            dane.insert("watek".to_owned(), Value::Object(watek_krotki(&nowy)));
            hub.nadaj("watek.zmiana", Value::Object(dane), None);
        }
    }
    Ok(())
}

fn watek_krotki(w: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for k in [
        "id",
        "tytul",
        "przypiety",
        "archiwum",
        "usuniety_at",
        "rodzaj",
        "kanal",
        "czlonkowie",
        "ostatni_agenci",
        "aktywnosc_at",
        "nieprzeczytane",
        "status",
        "podglad",
        "koordynator",
        "czat",
    ] {
        out.insert(k.to_owned(), w.get(k).cloned().unwrap_or(Value::Null));
    }
    out
}

fn payload_get<'a>(p: &'a Map<String, Value>, klucz: &str) -> Option<&'a Value> {
    match p.get("payload") {
        Some(Value::Object(m)) if !m.is_empty() => m.get(klucz),
        _ => None,
    }
}

fn tura_tla(p: &Map<String, Value>) -> String {
    let lancuch = match p.get("lancuch_id") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let z_systemu = matches!(p.get("zrodlo"), Some(Value::String(s)) if s == "system");
    let ma_wpis = p.get("wpis_id").is_some_and(prawdziwa);
    match lancuch.strip_prefix("tura:") {
        Some(reszta) if z_systemu && !ma_wpis => reszta.to_owned(),
        _ => String::new(),
    }
}

fn widok_przebiegu(p: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for k in [
        "id",
        "watek_id",
        "wpis_id",
        "agent",
        "rola",
        "stan",
        "powod",
        "zrodlo",
        "lancuch_id",
        "lancuch_zrodlo",
        "hop",
        "przekaz_z",
        "run_id",
        "utworzony_at",
        "przyjety_at",
        "zakonczony_at",
        "zgoda",
        "blad",
        "dopisany_do",
        "ponowienie_z",
        "proby",
        "nastepna_proba_at",
    ] {
        out.insert(k.to_owned(), p.get(k).cloned().unwrap_or(Value::Null));
    }
    out.insert(
        "odlaczony".to_owned(),
        Value::Bool(p.get("odlaczony").is_some_and(prawdziwa)),
    );
    out.insert("dlugo".to_owned(), Value::Bool(false));
    out.insert("lustro_nie".to_owned(), Value::Bool(false));
    let tryb = payload_get(p, "tryb")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| "pelny".to_owned());
    out.insert("tryb".to_owned(), Value::String(tryb));
    out.insert(
        "ostatnie_zdarzenie_at".to_owned(),
        p.get("ostatnie_zdarzenie_at").cloned().unwrap_or(Value::Null),
    );
    out.insert("postep".to_owned(), Value::Null);
    let tura = tura_tla(p);
    let tlo = if tura.is_empty() {
        Value::Null
    } else {
        let mut m = Map::new();
        m.insert("tura".to_owned(), Value::String(tura));
        m.insert(
            "sama".to_owned(),
            Value::Bool(payload_get(p, "sama").is_some_and(prawdziwa)),
        );
        Value::Object(m)
    };
    out.insert("tlo".to_owned(), tlo);
    if payload_get(p, "czat").is_some_and(prawdziwa) {
        out.insert("czat".to_owned(), Value::Bool(true));
    }
    out
}

fn obrazy_wprost(db: Option<&Rozmowy<BazaSqlite>>) -> bool {
    if std::env::var("JARVO_HQ_OBRAZY_WPROST").ok().as_deref() == Some("0") {
        return false;
    }
    let Some(db) = db else {
        return true;
    };
    match db.meta(
        db.polaczenie(),
        "obrazy_wprost",
        Some("1".to_owned()),
    ) {
        Ok(Some(v)) => v != "0",
        _ => true,
    }
}

fn decyzje(stan: &Stan) -> Vec<Value> {
    {
        let g = stan
            .decyzje
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some((kiedy, lista)) = g.as_ref()
            && kiedy.elapsed().as_secs_f64() < DEZYCJE_CACHE_S
        {
            return lista.clone();
        }
    }
    let znacznik = Instant::now();
    let mut przerwanie = || Ok::<(), io::Error>(());
    let board = match hq_hq_core::read_board(
        &stan.home.join("kanban.db"),
        czas_teraz(),
        HISTORIA_DNI * 86400,
        &mut przerwanie,
    ) {
        Ok(b) => b,
        Err(_) => return Vec::new(),
    };
    let lista = match hq_hq_core::decisions(&board) {
        Ok(l) => l,
        Err(_) => return Vec::new(),
    };
    let mut g = stan
        .decyzje
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *g = Some((znacznik, lista.clone()));
    lista
}

fn stan_aktualizacji(
    stan: &Stan,
    engine_on: bool,
    db: Option<&Rozmowy<BazaSqlite>>,
) -> Result<Value, ()> {
    let plik = stan.jarvo_dir.join("state").join("update.json");
    let zadanie = stan.jarvo_dir.join("state").join("update-request");
    let mut state = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 1) {
        Ok(tekst) => match serde_json::from_str::<Value>(&tekst) {
            Ok(Value::Object(mapa)) => mapa,
            Ok(_) => return Err(()),
            Err(_) => domyslny_stan_aktualizacji(),
        },
        Err(_) => domyslny_stan_aktualizacji(),
    };
    let now = czas_teraz();
    let mut last_opt: Option<f64> = None;
    for k in ["checked_at", "started_at", "finished_at", "beat"] {
        let val = match state.get(k) {
            None | Some(Value::Null) => 0.0,
            Some(Value::Bool(b)) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
            Some(Value::String(s)) if s.is_empty() => 0.0,
            Some(Value::Array(a)) if a.is_empty() => 0.0,
            Some(Value::Object(m)) if m.is_empty() => 0.0,
            Some(_) => return Err(()),
        };
        last_opt = Some(match last_opt {
            None => val,
            Some(cur) => {
                if val > cur {
                    val
                } else {
                    cur
                }
            }
        });
    }
    let last = last_opt.unwrap_or(0.0);
    if last.is_nan() {
        return Err(());
    }
    let online = now - last < UPDATER_STALE_S;
    let pending = zadanie.exists();
    let silent_for = if last != 0.0 {
        Value::from((now - last) as i64)
    } else {
        Value::Null
    };
    state.insert("online".to_owned(), Value::Bool(online));
    state.insert("pending".to_owned(), Value::Bool(pending));
    state.insert("silent_for".to_owned(), silent_for);
    if !online
        && (state.get("state").and_then(Value::as_str) == Some("updating") || pending)
    {
        state.insert("state".to_owned(), Value::String("stalled".to_owned()));
    }
    state.insert("natywnie".to_owned(), Value::Bool(true));
    if !online {
        let mut rada = Map::new();
        rada.insert(
            "komunikat".to_owned(),
            Value::String(RADA_POMOCNIKA_PL.to_owned()),
        );
        rada.insert(
            "komunikat_en".to_owned(),
            Value::String(RADA_POMOCNIKA_EN.to_owned()),
        );
        rada.insert(
            "polecenie".to_owned(),
            Value::String(RADA_POMOCNIKA_POLECENIE.to_owned()),
        );
        state.insert("rada".to_owned(), Value::Object(rada));
    }
    state.insert("praca".to_owned(), praca_floty(stan.jarvo_dir.as_path()));
    state.insert(
        "po_pracy".to_owned(),
        po_pracy(engine_on, db),
    );
    Ok(Value::Object(state))
}

fn domyslny_stan_aktualizacji() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("online".to_owned(), Value::Bool(false));
    m.insert("state".to_owned(), Value::String("unknown".to_owned()));
    m.insert("behind".to_owned(), Value::from(0i64));
    m
}

fn praca_floty(jarvo_dir: &Path) -> Value {
    let domyslne = || {
        let mut m = Map::new();
        m.insert("aktywne".to_owned(), Value::from(0i64));
        m.insert("opis".to_owned(), Value::Array(Vec::new()));
        Value::Object(m)
    };
    let plik = jarvo_dir.join("state").join("praca.json");
    let Ok(tekst) = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 1) else {
        return domyslne();
    };
    let Ok(Value::Object(d)) = serde_json::from_str::<Value>(&tekst) else {
        return domyslne();
    };
    let at = match d.get("at") {
        Some(v) if prawdziwa(v) => match fjson::float_json(v) {
            Ok(f) => f,
            Err(_) => return domyslne(),
        },
        _ => 0.0,
    };
    if czas_teraz() - at < PRACA_STALE_S {
        let aktywne = match d.get("aktywne") {
            Some(v) if prawdziwa(v) => match int_python(v) {
                Some(i) => i,
                None => return domyslne(),
            },
            _ => 0,
        };
        let opis: Vec<Value> = match d.get("opis") {
            Some(v) if prawdziwa(v) => match v {
                Value::Array(a) => a
                    .iter()
                    .take(12)
                    .map(|x| Value::String(tekst_pythona(x).chars().take(120).collect()))
                    .collect(),
                Value::String(s) => s
                    .chars()
                    .take(12)
                    .map(|c| Value::String(c.to_string()))
                    .collect(),
                Value::Object(m) => m
                    .keys()
                    .take(12)
                    .map(|k| Value::String(k.clone()))
                    .collect(),
                _ => return domyslne(),
            },
            _ => Vec::new(),
        };
        let mut m = Map::new();
        m.insert("aktywne".to_owned(), Value::from(aktywne));
        m.insert("opis".to_owned(), Value::Array(opis));
        return Value::Object(m);
    }
    domyslne()
}

fn po_pracy(engine_on: bool, db: Option<&Rozmowy<BazaSqlite>>) -> Value {
    if !engine_on {
        return Value::Null;
    }
    let Some(db) = db else {
        return Value::Null;
    };
    let Ok(Some(v)) = db.meta(db.polaczenie(), "aktualizacja_po_pracy", None) else {
        return Value::Null;
    };
    if v.is_empty() {
        return Value::Null;
    }
    match fjson::parsuj::<f64>(&v) {
        Some(f) => serde_json::Number::from_f64(f)
            .map_or(Value::Null, Value::Number),
        None => Value::Null,
    }
}

fn int_python(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(*b as i64),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                Some(u.min(i64::MAX as u64) as i64)
            } else {
                n.as_f64()
                    .filter(|f| f.is_finite())
                    .map(|f| f.trunc() as i64)
            }
        }
        Value::String(s) => fjson::parsuj::<i128>(s)
            .map(|i| i.clamp(i64::MIN as i128, i64::MAX as i128) as i64),
        _ => None,
    }
}

fn dostep_panelu(jarvo_dir: &Path) -> Value {
    let ustawienia = json_pliku_dict(&jarvo_dir.join("konfig").join("panel-siec.json"));
    let adres = system::py_strip(
        &ustawienia
            .get("adres")
            .map(tekst_z_wartosci)
            .unwrap_or_default(),
    )
    .to_owned();
    let nazwa = system::py_strip(
        &ustawienia
            .get("nazwa")
            .map(tekst_z_wartosci)
            .unwrap_or_default(),
    )
    .to_lowercase();
    let nazwa = nazwa.trim_end_matches('.').to_owned();
    let nazwa = if nazwa_poprawna(&nazwa) {
        nazwa
    } else {
        String::new()
    };
    let wlaczony = matches!(ustawienia.get("wlaczony"), Some(Value::Bool(true)))
        && adres_poprawny(&adres);
    let https = matches!(ustawienia.get("https"), Some(Value::Bool(true))) && !nazwa.is_empty();
    let stan = json_pliku_dict(&jarvo_dir.join("state").join("panel-siec.json"));
    let port = stan.get("port").cloned().unwrap_or(Value::Null);
    let nasluch = Value::Bool(stan.get("nasluch").is_some_and(prawdziwa));
    let od = stan.get("od").cloned().unwrap_or(Value::Null);
    let blad = stan.get("blad").cloned().unwrap_or(Value::Null);
    let mut out = Map::new();
    out.insert("wlaczony".to_owned(), Value::Bool(wlaczony));
    out.insert("adres".to_owned(), Value::String(adres));
    out.insert("nazwa".to_owned(), Value::String(nazwa));
    out.insert("https".to_owned(), Value::Bool(https));
    out.insert("port".to_owned(), port);
    out.insert("nasluch".to_owned(), nasluch);
    out.insert("od".to_owned(), od);
    out.insert("blad".to_owned(), blad);
    Value::Object(out)
}

fn json_pliku_dict(plik: &Path) -> Map<String, Value> {
    let Ok(tekst) = przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 1) else {
        return Map::new();
    };
    match serde_json::from_str::<Value>(&tekst) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn adres_poprawny(adres: &str) -> bool {
    let Ok(ip) = adres.parse::<IpAddr>() else {
        return false;
    };
    match ip {
        IpAddr::V4(v) => !v.is_unspecified() && !v.is_loopback() && !v.is_multicast(),
        IpAddr::V6(v) => !v.is_unspecified() && !v.is_loopback() && !v.is_multicast(),
    }
}

fn nazwa_poprawna(nazwa: &str) -> bool {
    let dlugosc = nazwa.chars().count();
    (1..=253).contains(&dlugosc) && NAZWA_SIECI_RE.is_match(nazwa)
}

fn tekst_z_wartosci(v: &Value) -> String {
    if prawdziwa(v) {
        tekst_pythona(v)
    } else {
        String::new()
    }
}

fn lista_rozmowcow(home: &Path, db: Option<&Rozmowy<BazaSqlite>>) -> Vec<Map<String, Value>> {
    let Some(db) = db else {
        return Vec::new();
    };
    let baza = db.polaczenie();
    let agenci_json = hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref())
        .join("state")
        .join("agenci.json");
    let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
    let mut agenci = Agenci::nowy(fleet_file(home), agenci_json);
    let wpisy_omp_val = hq_omp_sesje::rozmowcy(home, None, &BrakZaleznosci).unwrap_or_default();
    let konfig_val = match agenci.rozmowcy(Some(&Value::Array(wpisy_omp_val)), tryb) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let mut konfig: HashMap<String, Value> = HashMap::new();
    for r in &konfig_val {
        if let Some(k) = r.get("klucz").and_then(Value::as_str) {
            konfig.insert(k.to_owned(), r.clone());
        }
    }
    let rozmowcy = match db.rozmowcy(baza, false) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let wpisy_omp = hq_omp_sesje::wpisy(home, None, &BrakZaleznosci).unwrap_or_default();
    let start = Instant::now();
    let mut out: Vec<Map<String, Value>> = Vec::with_capacity(rozmowcy.len());
    for r in rozmowcy {
        let klucz = r
            .get("klucz")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let k = konfig.get(&klucz);
        let watek = match r.get("watek_id").filter(|v| prawdziwa(v)) {
            Some(v) => db.watek(baza, &tekst_pythona(v)).ok().flatten(),
            None => None,
        };
        let zaplecze = r
            .get("zaplecze")
            .and_then(Value::as_str)
            .unwrap_or("hermes");
        let st = if zaplecze == "omp" {
            let cel = r.get("cel").map(tekst_pythona).unwrap_or_default();
            match wpisy_omp_lookup(&wpisy_omp, &cel) {
                Some(w_omp) => {
                    let mut przerwanie = || Ok::<(), io::Error>(());
                    match hq_omp_sesje::stan(
                        w_omp,
                        start.elapsed().as_secs_f64(),
                        &mut przerwanie,
                        &BrakZaleznosci,
                    ) {
                        Ok(st) => stan_omp_skrot(&st),
                        Err(_) => {
                            let mut m = Map::new();
                            m.insert("stan".to_owned(), Value::String("offline".to_owned()));
                            m.insert("powod".to_owned(), Value::String("blad".to_owned()));
                            m
                        }
                    }
                }
                None => {
                    let mut m = Map::new();
                    m.insert("stan".to_owned(), Value::String("offline".to_owned()));
                    m.insert("powod".to_owned(), Value::String("brak wpisu".to_owned()));
                    m
                }
            }
        } else {
            stan_hermes_rozmowcy(db, baza, &r)
        };
        let nazwa = r.get("nazwa").cloned().unwrap_or(Value::Null);
        let nazwa_en = match r.get("nazwa_en") {
            Some(v) if prawdziwa(v) => v.clone(),
            _ => nazwa.clone(),
        };
        let opis = k
            .and_then(|x| x.get("opis"))
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let opis_en = k
            .and_then(|x| x.get("opis_en"))
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let pokoj = k
            .and_then(|x| x.get("pokoj"))
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let potwierdzenia = k
            .and_then(|x| x.get("potwierdzenia"))
            .is_some_and(prawdziwa);
        let kolejnosc = match r.get("kolejnosc_wlasna") {
            Some(Value::Null) | None => r.get("kolejnosc").cloned().unwrap_or(Value::Null),
            Some(v) => v.clone(),
        };
        let powod = match st.get("powod") {
            Some(v) if prawdziwa(v) => v.clone(),
            _ => match k.and_then(|x| x.get("blad")) {
                Some(v) if prawdziwa(v) => v.clone(),
                _ => Value::String(String::new()),
            },
        };
        let czeka = st.get("czeka").cloned().unwrap_or(Value::from(0i64));
        let terminal_od = st.get("terminal_od").cloned().unwrap_or(Value::Null);
        let limit_do = st.get("limit_do").cloned().unwrap_or(Value::Null);
        let (nieprzeczytane, podglad, aktywnosc_at) = match &watek {
            Some(w) => (
                w.get("nieprzeczytane").cloned().unwrap_or(Value::from(0i64)),
                w.get("podglad")
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new())),
                w.get("aktywnosc_at").cloned().unwrap_or(Value::Null),
            ),
            None => (
                Value::from(0i64),
                Value::String(String::new()),
                Value::Null,
            ),
        };
        let mut m = Map::new();
        m.insert("klucz".to_owned(), r.get("klucz").cloned().unwrap_or(Value::Null));
        m.insert("nazwa".to_owned(), nazwa);
        m.insert("nazwa_en".to_owned(), nazwa_en);
        m.insert("opis".to_owned(), opis);
        m.insert("opis_en".to_owned(), opis_en);
        m.insert(
            "zaplecze".to_owned(),
            r.get("zaplecze").cloned().unwrap_or(Value::Null),
        );
        m.insert("cel".to_owned(), r.get("cel").cloned().unwrap_or(Value::Null));
        m.insert("pokoj".to_owned(), pokoj);
        m.insert("temat".to_owned(), Value::Bool(false));
        m.insert("kolejnosc".to_owned(), kolejnosc);
        m.insert("potwierdzenia".to_owned(), Value::Bool(potwierdzenia));
        m.insert(
            "watek_id".to_owned(),
            r.get("watek_id").cloned().unwrap_or(Value::Null),
        );
        m.insert(
            "stan".to_owned(),
            r.get("stan").cloned().unwrap_or(Value::Null),
        );
        m.insert(
            "stan_od".to_owned(),
            r.get("stan_od").cloned().unwrap_or(Value::Null),
        );
        m.insert("czeka".to_owned(), czeka);
        m.insert("powod".to_owned(), powod);
        m.insert("terminal_od".to_owned(), terminal_od);
        m.insert("limit_do".to_owned(), limit_do);
        m.insert("nieprzeczytane".to_owned(), nieprzeczytane);
        m.insert("podglad".to_owned(), podglad);
        m.insert("aktywnosc_at".to_owned(), aktywnosc_at);
        if zaplecze == "omp" {
            m.insert("podagenci".to_owned(), Value::Array(Vec::new()));
            m.insert("podagenci_at".to_owned(), Value::from(0.0f64));
        }
        out.push(m);
    }
    out
}

fn wpisy_omp_lookup<'a>(
    wpisy: &'a [(String, hq_omp_sesje::Wpis)],
    cel: &str,
) -> Option<&'a hq_omp_sesje::Wpis> {
    wpisy
        .iter()
        .find(|(k, _)| k.as_str() == cel)
        .map(|(_, w)| w)
}

fn stan_omp_skrot(st: &Value) -> Map<String, Value> {
    let stan = st
        .get("stan")
        .and_then(Value::as_str)
        .filter(|s| hq_rozmowcy::STANY.contains(s))
        .unwrap_or("offline")
        .to_owned();
    let czeka = st
        .get("czeka")
        .filter(|v| prawdziwa(v))
        .and_then(int_python)
        .unwrap_or(0);
    let powod = st
        .get("powod")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_default();
    let mut m = Map::new();
    m.insert("stan".to_owned(), Value::String(stan));
    m.insert("czeka".to_owned(), Value::from(czeka));
    m.insert("powod".to_owned(), Value::String(powod));
    m.insert(
        "terminal_od".to_owned(),
        st.get("terminal_od").cloned().unwrap_or(Value::Null),
    );
    m.insert(
        "limit_do".to_owned(),
        st.get("limit_do").cloned().unwrap_or(Value::Null),
    );
    m
}

fn stan_hermes_rozmowcy(
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    r: &Map<String, Value>,
) -> Map<String, Value> {
    let wid = r
        .get("watek_id")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona);
    let przebiegi = match &wid {
        Some(w) => db.przebiegi_watku(baza, w, true).unwrap_or_default(),
        None => Vec::new(),
    };
    let mut m = Map::new();
    if przebiegi
        .iter()
        .any(|p| p.get("stan").and_then(Value::as_str) == Some("czeka_na_zgode"))
    {
        m.insert("stan".to_owned(), Value::String("czeka".to_owned()));
        return m;
    }
    if przebiegi_aktywne(&przebiegi) {
        m.insert("stan".to_owned(), Value::String("pracuje".to_owned()));
        return m;
    }
    if !przebiegi.is_empty() {
        m.insert("stan".to_owned(), Value::String("kolejka".to_owned()));
        m.insert("czeka".to_owned(), Value::from(przebiegi.len() as i64));
        return m;
    }
    let czeka = wid
        .and_then(|w| db.watek(baza, &w).ok().flatten())
        .and_then(|w| w.get("status").and_then(Value::as_str).map(|s| s == "czeka"))
        .unwrap_or(false);
    m.insert(
        "stan".to_owned(),
        Value::String(if czeka {
            "czeka".to_owned()
        } else {
            "wolny".to_owned()
        }),
    );
    m
}

fn przebiegi_aktywne(przebiegi: &[Map<String, Value>]) -> bool {
    przebiegi.iter().any(|p| {
        p.get("stan")
            .and_then(Value::as_str)
            .is_some_and(|s| hq_rozmowcy::AKTYWNE.contains(&s))
    })
}

fn agenci_wlasni_dostepni() -> bool {
    let root = std::env::var("JARVO_ROOT").ok().filter(|s| !s.is_empty());
    let app = std::env::var("JARVO_REPO").ok().filter(|s| !s.is_empty());
    match (root, app) {
        (Some(_), Some(app)) => PathBuf::from(app).join("jarvo").join("agenci.py").is_file(),
        _ => false,
    }
}

fn program_glosu() -> Option<PathBuf> {
    if let Ok(kandydat) = std::env::var("JARVO_TTS") {
        if !kandydat.is_empty() {
            let p = PathBuf::from(&kandydat);
            if plik_wykonywalny(&p) {
                return Some(p);
            }
        }
    }
    system::ktory(OsStr::new("jarvo-tts"), None).map(PathBuf::from)
}

fn plik_wykonywalny(p: &Path) -> bool {
    let Ok(meta) = fs::metadata(p) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn glos_dostepny() -> bool {
    if program_glosu().is_none() {
        return false;
    }
    if std::env::var("JARVO_TTS").ok().is_some_and(|s| !s.is_empty()) {
        return true;
    }
    ma_model_glosu()
}

fn ma_model_glosu() -> bool {
    plik_modelu_glosu("meski", "pl").is_file()
        || plik_modelu_glosu("damski", "pl").is_file()
        || plik_modelu_glosu("meski", "en").is_file()
}

fn plik_modelu_glosu(glos: &str, jezyk: &str) -> PathBuf {
    if jezyk == "en" {
        let kat = std::env::var("JARVO_TTS_MODEL_DIR")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| katalog_modeli("paradee"));
        return kat.join("paradee_int8.onnx");
    }
    let kat = std::env::var("JARVO_TTS_MATCHA_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| katalog_modeli("matcha-pl"));
    let pod = if glos == "damski" { "damski" } else { "meski" };
    kat.join(pod).join("matcha_pl_t2.onnx")
}

fn katalog_modeli(nazwa: &str) -> PathBuf {
    if let Ok(home) = std::env::var("HERMES_HOME") {
        if !home.is_empty() {
            let p = system::rozwin_dom(OsStr::new(&home)).unwrap_or_else(|_| PathBuf::from(home));
            return p.join("jarvo").join("models").join(nazwa);
        }
    }
    if let Ok(root) = std::env::var("JARVO_ROOT") {
        if !root.is_empty() {
            let p = system::rozwin_dom(OsStr::new(&root)).unwrap_or_else(|_| PathBuf::from(root));
            return p.join("dane").join("jarvo").join("models").join(nazwa);
        }
    }
    let dane = if cfg!(windows) {
        let baza = std::env::var("LOCALAPPDATA")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let profil = std::env::var("USERPROFILE")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .or_else(|| system::dom().ok())
                    .unwrap_or_default();
                profil.join("AppData").join("Local")
            });
        baza.join("Jarvo").join("dane")
    } else if cfg!(target_os = "macos") {
        system::dom()
            .unwrap_or_default()
            .join(".jarvo")
            .join("dane")
    } else {
        let baza = std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                system::dom()
                    .unwrap_or_default()
                    .join(".local")
                    .join("share")
            });
        baza.join("jarvo").join("dane")
    };
    dane.join("jarvo").join("models").join(nazwa)
}

fn rutyny_dzialaja() -> bool {
    let Some(root) = std::env::var("JARVO_ROOT").ok().filter(|s| !s.is_empty()) else {
        return false;
    };
    let Some(app_env) = std::env::var("JARVO_REPO").ok().filter(|s| !s.is_empty()) else {
        return false;
    };
    let app_path = PathBuf::from(&app_env);
    if !app_path.join("jarvo").join("wiedza_cli.py").is_file() {
        return false;
    }
    let root_p = system::rozwin_dom(OsStr::new(&root)).unwrap_or_else(|_| PathBuf::from(root));
    let jobs_path = root_p
        .join("dane")
        .join("profiles")
        .join("jarvo")
        .join("cron")
        .join("jobs.json");
    let Ok(tekst) = przenosne::czytaj_tekst(&jobs_path, Kodowanie::Utf8Sig, 1) else {
        return false;
    };
    let Ok(Value::Object(dane_jobs)) = serde_json::from_str::<Value>(&tekst) else {
        return false;
    };
    let mut zadania: HashMap<String, Map<String, Value>> = HashMap::new();
    let jobs_val = dane_jobs.get("jobs").cloned().unwrap_or(Value::Null);
    let jobs: Vec<Value> = match jobs_val {
        Value::Array(a) => a,
        v if prawdziwa(&v) => match v {
            Value::String(s) => s
                .chars()
                .map(|c| Value::String(c.to_string()))
                .collect(),
            Value::Object(m) => m.keys().map(|k| Value::String(k.clone())).collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    for j in jobs {
        if let Value::Object(m) = j {
            let id = m
                .get("id")
                .map(tekst_pythona)
                .unwrap_or_else(|| "None".to_owned());
            zadania.insert(id, m);
        }
    }
    let app = aktywna_aplikacja(&root_p).unwrap_or(app_path);
    let Some(ids) = rutyny_ids(&app) else {
        return false;
    };
    ids.iter()
        .any(|id| zadania.get(id).is_some_and(uruchamialna))
}

fn aktywna_aplikacja(root: &Path) -> Option<PathBuf> {
    let plik = root.join("program").join("current.json");
    let tekst = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8Sig, 1).ok()?;
    let Value::Object(m) = serde_json::from_str::<Value>(&tekst).ok()? else {
        return None;
    };
    let app = m.get("app").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let p = PathBuf::from(app);
    if p.join("jarvo").join("start.py").is_file() {
        Some(p)
    } else {
        None
    }
}

fn rutyny_ids(app: &Path) -> Option<Vec<String>> {
    let plik = app
        .join("profiles")
        .join("jarvo")
        .join("cron")
        .join("jobs.yaml");
    let tekst = match fs::read(&plik) {
        Ok(dane) => match String::from_utf8(dane) {
            Ok(t) => przenosne::nowe_linie(&t).into_owned(),
            Err(_) => return None,
        },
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
        Some(vec![
            "jarvo-patrol".to_owned(),
            "jarvo-daily-brief".to_owned(),
            "jarvo-weekly-review".to_owned(),
            "jarvo-knowledge-freshness".to_owned(),
        ])
    } else {
        Some(ids)
    }
}

fn uruchamialna(job: &Map<String, Value>) -> bool {
    let enabled = job.get("enabled").map_or(true, prawdziwa);
    let state = match job.get("state") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let state = system::py_strip(&state);
    let paused_at = job.get("paused_at").is_some_and(prawdziwa);
    enabled && state != "paused" && !paused_at
}

impl Gotowosc {
    fn nowa(
        home: PathBuf,
        profil: PathBuf,
        user_md: PathBuf,
        pierwsza: PathBuf,
        api_base: String,
    ) -> Self {
        Gotowosc {
            home,
            profil,
            user_md,
            pierwsza,
            api_base,
            stan: Mutex::new(StanGotowosci::default()),
        }
    }

    fn odswiez(&self) {
        let mut st = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        st.model = None;
        st.brama = None;
        st.pokolenie += 1;
    }

    fn licz_model(&self) -> Value {
        let pok = {
            let st = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            st.pokolenie
        };
        let m = stan_modelu(&self.profil);
        let teraz = czas_teraz();
        {
            let mut st = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            if pok == st.pokolenie {
                st.model = Some((teraz, m.clone()));
            }
            st.model_liczy = false;
        }
        m
    }

    fn brama(&self) -> String {
        let teraz = czas_teraz();
        {
            let st = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((t, b)) = &st.brama
                && teraz - *t < BRAMA_CACHE_S
            {
                return b.clone();
            }
        }
        let teraz = czas_teraz();
        let b = if zdrowie_bramy(&self.api_base) {
            let mut st = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            st.brama_ok_at = Some(teraz);
            "ok".to_owned()
        } else {
            let po_ok = {
                let st = self.stan.lock().unwrap_or_else(|e| e.into_inner());
                st.brama_ok_at
                    .is_some_and(|t| teraz - t < BRAMA_PO_OK_S)
            };
            let wstaje = po_ok
                || brama_mloda(&self.home, teraz)
                || stan_bramy_wstaje(&self.home, teraz);
            if wstaje {
                "startuje".to_owned()
            } else {
                "niedostepna".to_owned()
            }
        };
        {
            let mut st = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            st.brama = Some((czas_teraz(), b.clone()));
        }
        b
    }

    fn wlasciciel(&self) -> Value {
        wlasciciel_sciezka(&self.user_md)
    }

    fn zapisz_poznanie(&self, dane: &PoznanieDane) -> io::Result<Value> {
        let dzis = format_date_local(czas_teraz());
        zapisz_poznanie_sciezka(&self.user_md, dane, &dzis)
    }

    fn historia(&self, engine_on: bool, db: Option<&Rozmowy<BazaSqlite>>) -> bool {
        if pierwsza_sesja(&self.pierwsza).is_some() {
            return true;
        }
        let teraz = czas_teraz();
        {
            let st = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((t, wynik)) = st.historia
                && (wynik || teraz - t < HISTORIA_CACHE_S)
            {
                return wynik;
            }
        }
        if !engine_on {
            return false;
        }
        let Some(db) = db else {
            return false;
        };
        let wynik = match db.watki_z_odpowiedzia(
            db.polaczenie(),
            teraz - HISTORIA_DNI as f64 * 86400.0,
            HISTORIA_WATKI,
        ) {
            Ok(n) => n >= HISTORIA_WATKI,
            Err(_) => return false,
        };
        let mut st = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        st.historia = Some((teraz, wynik));
        wynik
    }

}

fn gotowosc_model(g: &Arc<Gotowosc>) -> Value {
    let (jest, w_tle) = {
        let mut st = g.stan.lock().unwrap_or_else(|e| e.into_inner());
        let jest = st.model.clone();
        let teraz = czas_teraz();
        let w_tle = match &jest {
            Some((t, _)) => teraz - *t >= MODEL_CACHE_S && !st.model_liczy,
            None => false,
        };
        if jest.is_none() || w_tle {
            st.model_liczy = true;
        }
        (jest, w_tle)
    };
    if let Some((_, m)) = &jest {
        if !w_tle {
            return m.clone();
        }
        let this = Arc::clone(g);
        let zadanie = std::thread::Builder::new()
            .name("jarvo-gotowosc-model".to_owned())
            .spawn(move || {
                this.licz_model();
            });
        if zadanie.is_err() {
            let mut st = g.stan.lock().unwrap_or_else(|e| e.into_inner());
            st.model_liczy = false;
        }
        return m.clone();
    }
    g.licz_model()
}

fn gotowosc_calosc(
    g: &Arc<Gotowosc>,
    engine_on: bool,
    db: Option<&Rozmowy<BazaSqlite>>,
) -> (Value, Value) {
    let w = g.wlasciciel();
    let ps = pierwsza_sesja(&g.pierwsza);
    let model = gotowosc_model(g);
    let brama = g.brama();
    let profil = w
        .get("imie")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let pierwsza_id = ps
        .as_ref()
        .and_then(|m| m.get("watek_id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let rutyny = rutyny_dzialaja();
    let historia = g.historia(engine_on, db);
    let mut got = Map::new();
    got.insert("model".to_owned(), model);
    got.insert("brama".to_owned(), Value::String(brama));
    got.insert("profil_wlasciciela".to_owned(), Value::Bool(profil));
    got.insert("pierwsza_sesja".to_owned(), Value::String(pierwsza_id));
    got.insert("rutyny".to_owned(), Value::Bool(rutyny));
    got.insert("historia".to_owned(), Value::Bool(historia));
    (w, Value::Object(got))
}

fn czas_teraz() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn format_date_local(ts: f64) -> String {
    let secs = ts.trunc() as i64;
    Local
        .timestamp_opt(secs, 0)
        .single()
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

fn czytaj_lossy(sciezka: &Path) -> io::Result<String> {
    let dane = fs::read(sciezka)?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

fn lstrip_py(s: &str) -> &str {
    s.trim_start_matches(system::py_isspace)
}

fn split_whitespace_py(s: &str) -> Vec<&str> {
    s.split(system::py_isspace).filter(|x| !x.is_empty()).collect()
}

fn _pole(tekst: &str, etykieta: &str) -> Option<String> {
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
        let wartosc = system::py_strip(po.trim_start_matches(|c| c == ' ' || c == ':'));
        if wartosc.starts_with('<') && wartosc.ends_with('>') {
            return Some(String::new());
        }
        return Some(wartosc.to_owned());
    }
    None
}

fn _czysty(s: &str, maks: usize) -> String {
    let wyczyszczone: String = s
        .chars()
        .filter(|c| {
            let k = *c as u32;
            !(k <= 0x1f
                || k == 0x7f
                || matches!(*c, '*' | '_' | '`' | '#' | '<' | '>' | '[' | ']'))
        })
        .collect();
    let przyciete: String = wyczyszczone
        .trim_matches(|c| matches!(c, ' ' | '.' | ',' | ';'))
        .chars()
        .take(maks)
        .collect();
    system::py_strip(&przyciete).to_owned()
}

fn wlasciciel_sciezka(sciezka: &Path) -> Value {
    let mut imie = String::new();
    let mut firma = String::new();
    if let Ok(tekst) = czytaj_lossy(sciezka) {
        let tekst: String = tekst.chars().take(20_000).collect();
        let imie_raw = _pole(&tekst, "Imię / jak się zwracać").unwrap_or_default();
        let imie_czesc = imie_raw
            .split(',')
            .next()
            .unwrap_or("")
            .split('(')
            .next()
            .unwrap_or("");
        imie = _czysty(imie_czesc, IMIE_MAKS);
        let firma_raw = match _pole(&tekst, "Firma / marki (nazwa → strona → brand kit)") {
            Some(v) => v,
            None => _pole(&tekst, "Firma / marki").unwrap_or_default(),
        };
        let pierwsza = FIRMA_SPLIT_RE.split(&firma_raw).next().unwrap_or("");
        firma = _czysty(pierwsza, FIRMA_MAKS);
    }
    let mut out = Map::new();
    out.insert("imie".to_owned(), Value::String(imie));
    out.insert("firma".to_owned(), Value::String(firma));
    Value::Object(out)
}

fn wiersz_poznania(s: &str, maks: usize) -> String {
    let kontrolne: String = s
        .chars()
        .map(|c| {
            let k = c as u32;
            if k <= 0x1f || k == 0x7f { ' ' } else { c }
        })
        .collect();
    let bez_markdownu: String = kontrolne
        .chars()
        .filter(|c| !matches!(*c, '`' | '<' | '>' | '[' | ']' | '*' | '_' | '#' | '|' | '→'))
        .collect();
    let zlozone = split_whitespace_py(&bez_markdownu).join(" ");
    let przyciete = zlozone
        .trim_matches(|c| matches!(c, ' ' | '-' | '.' | ',' | ';' | ':'))
        .chars()
        .take(maks)
        .collect::<String>();
    system::py_strip(&przyciete).to_owned()
}

fn link_poznania(s: &str) -> String {
    let oczyszczone: String = s
        .chars()
        .filter(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    *c,
                    '@' | '.' | '_' | '~' | ':' | '/' | '?' | '#' | '&' | '=' | '%' | '+' | '-'
                )
                || "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ".contains(*c)
        })
        .collect();
    oczyszczone
        .trim_matches(|c| matches!(c, '.' | ',' | ';' | ':'))
        .chars()
        .take(POZNANIE_LINK_MAKS)
        .collect()
}

fn _ustaw_pole(linie: &mut [String], etykieta: &str, wartosc: &str) -> bool {
    let etykieta_mala = etykieta.to_lowercase();
    for linia in linie.iter_mut() {
        let s = system::py_strip(linia.as_str()).to_owned();
        if !s.starts_with('-') {
            continue;
        }
        let rest = lstrip_py(&s[1..]);
        if !rest.to_lowercase().starts_with(&etykieta_mala) {
            continue;
        }
        let pelna = rest
            .split(':')
            .next()
            .unwrap_or("")
            .trim_end_matches(system::py_isspace);
        *linia = format!("- {pelna}: {wartosc}");
        return true;
    }
    false
}

fn _dopisz_liste(linie: &mut Vec<String>, naglowek: &str, pozycje: &[String]) {
    let prefiks = format!("## {}", naglowek.to_lowercase());
    let mut start = linie
        .iter()
        .position(|l| system::py_strip(l).to_lowercase().starts_with(&prefiks));
    if start.is_none() {
        linie.push(String::new());
        linie.push(format!("## {naglowek}"));
        start = Some(linie.len() - 1);
    }
    let start = start.unwrap_or(0);
    let koniec = (start + 1..linie.len())
        .find(|&i| linie[i].starts_with("## "))
        .unwrap_or(linie.len());
    let mut sekcja: Vec<String> = linie[start + 1..koniec].to_vec();
    let mut jest: Vec<String> = sekcja
        .iter()
        .filter_map(|l| {
            let s = system::py_strip(l);
            if s.starts_with('-') {
                Some(system::py_strip(&s[1..]).to_lowercase())
            } else {
                None
            }
        })
        .collect();
    sekcja.retain(|l| system::py_strip(l) != "-");
    while sekcja
        .last()
        .is_some_and(|l| system::py_strip(l).is_empty())
    {
        sekcja.pop();
    }
    let mut nowe: Vec<String> = Vec::new();
    for p in pozycje {
        if !p.is_empty() && !jest.contains(&p.to_lowercase()) {
            jest.push(p.to_lowercase());
            nowe.push(format!("- {p}"));
        }
    }
    sekcja.extend(nowe);
    if koniec < linie.len() {
        sekcja.push(String::new());
    }
    linie.splice(start + 1..koniec, sekcja);
}

fn zapisz_poznanie_sciezka(
    sciezka: &Path,
    dane: &PoznanieDane,
    dzis: &str,
) -> io::Result<Value> {
    let tekst = match czytaj_lossy(sciezka) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let tekst = if !tekst.contains("Imię / jak się zwracać") {
        let stare = system::py_strip(&tekst);
        if stare.is_empty() {
            SZABLON_USER.to_owned()
        } else {
            format!("{SZABLON_USER}\n## Wcześniejsze notatki\n{stare}\n")
        }
    } else {
        tekst
    };
    let mut linie: Vec<String> = ftekst::linie(&tekst)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let imie = wiersz_poznania(&dane.imie, IMIE_MAKS);
    let firma = wiersz_poznania(&dane.firma, FIRMA_MAKS);
    let zajecie = wiersz_poznania(&dane.zajecie, POZNANIE_POLE_MAKS);
    let mut linki: Vec<(String, String)> = Vec::new();
    for l in dane.linki.iter().take(POZNANIE_LISTA_MAKS) {
        let wartosc = link_poznania(&l.wartosc);
        if LINKI.iter().any(|(r, _)| *r == l.rodzaj.as_str()) && !wartosc.is_empty() {
            linki.push((l.rodzaj.clone(), wartosc));
        }
    }
    let cele: Vec<String> = dane
        .cele
        .iter()
        .take(POZNANIE_LISTA_MAKS)
        .map(|c| wiersz_poznania(c, POZNANIE_POLE_MAKS))
        .filter(|c| !c.is_empty())
        .collect();
    if !imie.is_empty() {
        _ustaw_pole(&mut linie, "Imię / jak się zwracać", &imie);
    }
    if !zajecie.is_empty() {
        _ustaw_pole(&mut linie, "Czym się zajmuję", &zajecie);
    }
    if !firma.is_empty() {
        let strona = linki
            .iter()
            .find(|(r, _)| r.as_str() == "strona")
            .map(|(_, w)| w.as_str())
            .unwrap_or("");
        let wartosc = if strona.is_empty() {
            firma.clone()
        } else {
            format!("{firma} → {strona}")
        };
        _ustaw_pole(&mut linie, "Firma / marki", &wartosc);
    }
    if !cele.is_empty() {
        _dopisz_liste(&mut linie, "Cele", &cele);
    }
    if !linki.is_empty() {
        let pozycje: Vec<String> = linki
            .iter()
            .map(|(r, w)| {
                let etykieta = LINKI
                    .iter()
                    .find(|(k, _)| *k == r.as_str())
                    .map(|(_, v)| *v)
                    .unwrap_or("");
                format!("{etykieta}: {w}")
            })
            .collect();
        _dopisz_liste(&mut linie, "Narzędzia i konta", &pozycje);
    }
    for linia in linie.iter_mut() {
        if linia.starts_with("updated:") {
            *linia = format!("updated: {dzis}");
            break;
        }
    }
    let rodzic = rodzic_pathlib(sciezka);
    fs::create_dir_all(&rodzic)?;
    let nazwa = sciezka.file_name().unwrap_or_default();
    let mut tmp_nazwa = OsString::from(".");
    tmp_nazwa.push(nazwa);
    let koncowka = format!(".{}.tmp", std::process::id());
    tmp_nazwa.push(koncowka.as_str());
    let tmp = sciezka.with_file_name(tmp_nazwa);
    let tresc = format!("{}\n", linie.join("\n").trim_end_matches('\n'));
    zapisz_i_zastap(&tmp, sciezka, tresc.as_bytes())?;
    Ok(wlasciciel_sciezka(sciezka))
}

fn zapisz_i_zastap(tmp: &Path, cel: &Path, dane: &[u8]) -> io::Result<()> {
    {
        let mut plik = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(tmp)?;
        plik.write_all(dane)?;
    }
    for proba in 0..40 {
        match przenosne::zamien(tmp, cel) {
            Ok(()) => return Ok(()),
            Err(e)
                if przenosne::WINDOWS
                    && e.kind() == io::ErrorKind::PermissionDenied
                    && proba < 39 =>
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("nie udało się podmienić pliku"))
}

fn pierwsza_sesja(sciezka: &Path) -> Option<Map<String, Value>> {
    let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 1).ok()?;
    let Ok(Value::Object(d)) = serde_json::from_str::<Value>(&tekst) else {
        return None;
    };
    let watek_id = match d.get("watek_id") {
        Some(Value::String(s)) => s.clone(),
        _ => return None,
    };
    let mut out = Map::new();
    out.insert("watek_id".to_owned(), Value::String(watek_id));
    out.insert("at".to_owned(), d.get("at").cloned().unwrap_or(Value::Null));
    Some(out)
}

fn zapisz_pierwsza_sesja(sciezka: &Path, watek_id: &str, at: f64) -> io::Result<()> {
    let rodzic = rodzic_pathlib(sciezka);
    fs::create_dir_all(&rodzic)?;
    let nazwa = sciezka.file_name().unwrap_or_default();
    let mut tmp_nazwa = nazwa.to_os_string();
    tmp_nazwa.push(".tmp");
    let tmp = sciezka.with_file_name(tmp_nazwa);
    let mut m = Map::new();
    m.insert(
        "watek_id".to_owned(),
        Value::String(watek_id.to_owned()),
    );
    m.insert("at".to_owned(), Value::from(at));
    let tekst = fjson::dumps(&Value::Object(m), true, false, None);
    zapisz_i_zastap(&tmp, sciezka, tekst.as_bytes())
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
        && -5.0 <= wiek
        && wiek < BRAMA_MLODA_S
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
    let (adresy, host_naglowek): (Vec<std::net::SocketAddr>, String) = match host_obj {
        url::Host::Ipv4(ip) => {
            let hh = if url.port().is_some() {
                format!("{host}:{port}")
            } else {
                host.to_owned()
            };
            (
                vec![std::net::SocketAddr::new(IpAddr::V4(ip), port)],
                hh,
            )
        }
        url::Host::Ipv6(ip) => {
            let hh = if url.port().is_some() {
                format!("[{ip}]:{port}")
            } else {
                format!("[{ip}]")
            };
            (
                vec![std::net::SocketAddr::new(IpAddr::V6(ip), port)],
                hh,
            )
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
    matches!(czesci.next().and_then(|s| s.parse::<u16>().ok()), Some(200))
}

fn status_hermesa(profil: &Path, dostawca: &str) -> Option<StatusHermesa> {
    let dane = serde_json::json!({
        "profil": tekst_sciezki(profil),
        "dostawca": dostawca
    });
    let out = crate::hermes::wywolaj("status", dane).ok()?;
    let Value::Object(mapa) = out else {
        return None;
    };
    if mapa.get("blad").and_then(Value::as_str) == Some("ModuleNotFoundError") {
        return None;
    }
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

fn stan_modelu(profil: &Path) -> Value {
    let (d, base_url) = dostawca(profil);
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
                    && yaml_get(l, "enabled").map_or(true, yaml_prawdziwa)
                    && yaml_get(l, "base_url").is_some_and(yaml_prawdziwa)
            });
        out.insert("dostawca".to_owned(), Value::String("local-ai".to_owned()));
        out.insert("polaczony".to_owned(), Value::Bool(ok));
        out.insert("sposob".to_owned(), Value::String("lokalny".to_owned()));
        return Value::Object(out);
    }
    let h = status_hermesa(profil, &d);
    let mut zmienne: Vec<String> = klucze_dostawcy(&d)
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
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
            vec![format!(
                "{}_API_KEY",
                d.to_uppercase().replace('-', "_")
            )]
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

fn klucze_dostawcy(d: &str) -> &'static [&'static str] {
    for (nazwa, zmienne) in KLUCZE_DOSTAWCOW {
        if nazwa == d {
            return zmienne;
        }
    }
    &[]
}

fn dostawca(profil: &Path) -> (String, String) {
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
    m.iter().find_map(|(k, v)| match k {
        Yaml::String(s) if s.as_str() == klucz => Some(v),
        _ => None,
    })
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
        Yaml::Bool(b) => if *b { "True".to_owned() } else { "False".to_owned() },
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
        Yaml::Bool(b) => if *b { "True".to_owned() } else { "False".to_owned() },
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
        if let Ok(v) = std::env::var(*n) {
            if !system::py_strip(&v).is_empty() {
                return true;
            }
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
        let wartosc = system::py_strip(
            system::py_strip(v).trim_matches(|c| c == '\'' || c == '"'),
        );
        if nazwy.contains(&klucz) && !wartosc.is_empty() {
            return true;
        }
    }
    false
}

fn podpowiedz_wzor(pid: &str) -> bool {
    let s = pid.strip_suffix('\n').unwrap_or(pid);
    let Some(reszta) = s.strip_prefix("pd_") else {
        return false;
    };
    reszta.len() == 21
        && reszta
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn pid_reakcji(sciezka: &str) -> Option<String> {
    let czesci: Vec<&str> = sciezka
        .strip_prefix('/')
        .unwrap_or(sciezka)
        .split('/')
        .collect();
    if czesci.len() != 3 || czesci[0] != "podpowiedzi" || czesci[2] != "reakcja" {
        return None;
    }
    let pid = percent_decode_str(czesci[1]).decode_utf8_lossy().into_owned();
    if pid.contains('/') {
        None
    } else {
        Some(pid)
    }
}

fn pary_zapytania(query: Option<&str>) -> Vec<(String, String)> {
    match query {
        Some(q) => url::form_urlencoded::parse(q.as_bytes())
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect(),
        None => Vec::new(),
    }
}

fn parametr<'a>(pary: &'a [(String, String)], nazwa: &str) -> Option<&'a str> {
    pary.iter()
        .rev()
        .find(|(k, _)| k.as_str() == nazwa)
        .map(|(_, v)| v.as_str())
}

fn domyslny_404() -> Response {
    crate::odpowiedz_json(404, &serde_json::json!({"detail": "Not Found"}))
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn bez_tresci() -> Response {
    let mut odp = Response::new(Body::empty());
    *odp.status_mut() = StatusCode::NO_CONTENT;
    odp
}

fn blad_zle_dane(pole: &str) -> Response {
    let (pl, en) = if pole.is_empty() {
        (
            "Niepoprawne dane (treść).".to_owned(),
            "Invalid data (body).".to_owned(),
        )
    } else {
        (
            format!("Niepoprawne dane ({pole})."),
            format!("Invalid data ({pole})."),
        )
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

async fn czytaj_cialo<T>(
    naglowki: &HeaderMap,
    cialo: Body,
    maks: usize,
    waliduj: fn(&Value) -> Result<T, String>,
) -> Result<T, Response> {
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
    let wartosc: Value = if bajty.is_empty() {
        Value::Object(Map::new())
    } else {
        match parsuj_json(&bajty) {
            Some(v) => v,
            None => return Err(blad_zle_dane("")),
        }
    };
    waliduj(&wartosc).map_err(|pole| blad_zle_dane(&pole))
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
            && m.get("\u{0}jarvo_niefinit")
                .is_some_and(|x| x.as_bool() == Some(true))
    })
}

fn pole_z(prefiks: &str, nazwa: &str) -> String {
    if prefiks.is_empty() {
        nazwa.to_owned()
    } else {
        format!("{prefiks}.{nazwa}")
    }
}

fn waliduj_tekst(
    v: Option<&Value>,
    domyslny: &str,
    prefiks: &str,
    nazwa: &str,
    min: usize,
    max: usize,
) -> Result<String, String> {
    match v {
        None => Ok(domyslny.to_owned()),
        Some(Value::String(s)) => {
            let dlugosc = s.chars().count();
            if dlugosc < min || dlugosc > max {
                Err(pole_z(prefiks, nazwa))
            } else {
                Ok(s.clone())
            }
        }
        Some(_) => Err(pole_z(prefiks, nazwa)),
    }
}

fn waliduj_reakcje(v: &Value) -> Result<ReakcjaDane, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let rodzaj = match mapa.get("rodzaj") {
        Some(Value::String(s)) if RODZAJE_REAKCJI.contains(&s.as_str()) => s.clone(),
        _ => return Err("rodzaj".to_owned()),
    };
    let klucz = match mapa.get("klucz") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            if s.chars().count() <= PODPOWIEDZ_MAKS && REAKCJA_KLUCZ_RE.is_match(s) {
                Some(s.clone())
            } else {
                return Err("klucz".to_owned());
            }
        }
        Some(_) => return Err("klucz".to_owned()),
    };
    Ok(ReakcjaDane { rodzaj, klucz })
}

fn waliduj_poznanie(v: &Value) -> Result<PoznanieDane, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let imie = match mapa.get("imie") {
        Some(Value::String(s)) if (1..=IMIE_MAKS).contains(&s.chars().count()) => s.clone(),
        _ => return Err("imie".to_owned()),
    };
    let firma = waliduj_tekst(mapa.get("firma"), "", "", "firma", 0, 80)?;
    let zajecie = waliduj_tekst(mapa.get("zajecie"), "", "", "zajecie", 0, 120)?;
    let linki = match mapa.get("linki") {
        None => Vec::new(),
        Some(Value::Array(lista)) => {
            let mut wynik: Vec<LinkDane> = Vec::with_capacity(lista.len());
            for (i, item) in lista.iter().enumerate() {
                let prefiks = format!("linki.{i}");
                if czy_niefinit(item) {
                    return Err(prefiks);
                }
                let Some(m) = item.as_object() else {
                    return Err(prefiks);
                };
                let rodzaj = match m.get("rodzaj") {
                    Some(Value::String(s)) if RODZAJE_LINKOW.contains(&s.as_str()) => s.clone(),
                    _ => return Err(format!("{prefiks}.rodzaj")),
                };
                let wartosc = match m.get("wartosc") {
                    Some(Value::String(s)) if (1..=POZNANIE_LINK_MAKS).contains(&s.chars().count()) => {
                        s.clone()
                    }
                    _ => return Err(format!("{prefiks}.wartosc")),
                };
                wynik.push(LinkDane { rodzaj, wartosc });
            }
            if wynik.len() > POZNANIE_LISTA_MAKS {
                return Err("linki".to_owned());
            }
            wynik
        }
        Some(_) => return Err("linki".to_owned()),
    };
    let cele = match mapa.get("cele") {
        None => Vec::new(),
        Some(Value::Array(lista)) => {
            let mut wynik: Vec<String> = Vec::with_capacity(lista.len());
            for (i, item) in lista.iter().enumerate() {
                match item {
                    Value::String(s) => wynik.push(s.clone()),
                    _ => return Err(format!("cele.{i}")),
                }
            }
            if wynik.len() > POZNANIE_LISTA_MAKS {
                return Err("cele".to_owned());
            }
            wynik
        }
        Some(_) => return Err("cele".to_owned()),
    };
    Ok(PoznanieDane {
        imie,
        firma,
        zajecie,
        linki,
        cele,
    })
}

fn waliduj_pierwsza(v: &Value) -> Result<PierwszaDane, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let jezyk = match mapa.get("jezyk") {
        None => "pl".to_owned(),
        Some(Value::String(s)) if s == "pl" || s == "en" => s.clone(),
        Some(_) => return Err("jezyk".to_owned()),
    };
    Ok(PierwszaDane { jezyk })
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
