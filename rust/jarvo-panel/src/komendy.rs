//! Komendy po `/` w panelu Jarvo (`hq/plugin/komendy.py`): `GET /komendy`, `POST /komendy`,
//! `GET /rozmowy/{wid}/licznik`, `GET /rozmowy/{wid}/opcje` i `GET /opcje`, bez prefiksu wtyczki.
//! Rodzic dokłada prefiks, klucz panelu i globalny CSRF zapisu; tu jest odczyt tylko z panelu
//! (`crate::odmowa_odczytu`). Stan rozmów jest w bazie
//! `hq_rozmowy`, sesje omp w `hq_omp_sesje`, a rzeczy blokujące (SQLite, `state.db`, `omp`, pliki)
//! idą w `spawn_blocking`. Wywołania Hermesa w procesie panelu idą przez `crate::hermes::wywolaj`
//! (pomocnik w Pythonie), a okno modelu z lokalnego `config.yaml` profilu i cache; pomocnik `model_info`
//! zasila cache przy starcie i zmianie/wyborze modelu, nigdy w gorącej ścieżce licznika. Tryb rozmowy,
//! dostawcy lokalni i sekcja „Na tym komputerze” korzystają z uchwytu `crate::lokalne::Lokalne`.

use crate::aplikacja::{CIALO_MAKS, fleet_file, parametr, pary_zapytania};
use crate::cialo;
use crate::czytnik;
use crate::lokalne::PROFIL_LEKKI;
use crate::zapisy::{BRAK_ROZMOWY_EN, BRAK_ROZMOWY_PL, W_KOSZU_EN, W_KOSZU_PL, segment_sciezki};
use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant, UNIX_EPOCH};

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps as json_dumps, prawdziwa, tekst_pythona, zaokraglij};
use jarvo_fundament::proba;
use jarvo_fundament::system;
use jarvo_fundament::wzor_py::wzor_py;
use jarvo_logika_panelu::hq_agenci::{self, Agenci};
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_omp_sesje::{self, BrakZaleznosci, Wpis};
use jarvo_logika_panelu::hq_rozmowy::{self, BazaSqlite, BladSqlite, Kontekst as KontekstDb, Rozmowy};
use jarvo_logika_panelu::hq_wzmianki;
use regex::Regex;
use rusqlite::params_from_iter;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex as TokioMutex, watch};

const INNE_HERMES: (&str, &str) = (
    "Tej komendy Hermesa panel nie wykonuje (brama nie ma dla niej API). Użyj jej w terminalu (`hermes`).",
    "The panel does not run this Hermes command (the gateway has no API for it). Use it in the terminal (`hermes`).",
);

const TEKST_MAKS: usize = 2000;
const MODELE_NA_DOSTAWCE: usize = 16;
const MODELE_W_OKNIE: usize = 400;
const KATALOG_ODSWIEZ_S: f64 = 6.0 * 3600.0;
const DOSTAWCY_MAKS: usize = 8;
const KANDYDACI_MAKS: usize = 12;
const DO_ZATRZYMANIA: [&str; 6] = [
    "wysylanie",
    "przyjety",
    "pracuje",
    "czeka_na_ture",
    "czeka_na_zgode",
    "zatrzymywanie",
];
const KOMENDA_CZEKAJ_S: f64 = 2.0;
const OKNO_PAMIEC_S: f64 = 600.0;
const KATALOG_OMP_S: f64 = 3600.0;
const KATALOG_OMP_WYBOR_S: f64 = 300.0;
const ODSWIEZ_OMP_S: f64 = 30.0;
pub(crate) const WYSILKI_HERMESA: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
pub(crate) const TRYBY_WYBOR: [&str; 2] = ["lekki", "pelny"];
const LOKALNY: &str = "local-ai";
const LOKALNI_DOSTAWCY: [&str; 5] = ["local-ai", "ollama", "lmstudio", "llamacpp", "vllm"];
const ZEWNETRZNE_ACP: [&str; 3] = ["agy-acp", "omp-acp", "copilot-acp"];
const NIEZALOGOWANI_GLOWNI: [&str; 5] = ["openai-codex", "anthropic", "openrouter", "gemini", "deepseek"];
const KATALOG_CODEX: [&str; 8] = [
    "gpt-6-sol",
    "gpt-6-luna",
    "gpt-5.6-sol",
    "gpt-5.6-terra",
    "gpt-5.6-luna",
    "gpt-5.5",
    "gpt-5.4-mini",
    "gpt-5.4",
];
const LOG_PROMPT_OGON: u64 = 400_000;

static KOMENDA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&wzor_py(
        r"(?s)\A/([A-Za-z][A-Za-z0-9_-]{0,31})(?:@[\w.-]+)?(?:\s+(.*))?\z",
    ))
    .expect("wzór komendy")
});
static KLUCZ_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_-]{1,64}\z").expect("wzór klucza"));
static SCIEZKA_LOKALNA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[A-Za-z]:[\\/]|[~.]?[\\/]|\\\\)|\\").expect("wzór ścieżki lokalnej"));
static LOKALNY_URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^https?://(?:127\.0\.0\.1|localhost|\[::1\])(?::\d+)?(?:/|$)").expect("wzór lokalnego adresu")
});
static DATOWANY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-\d{8}\z").expect("wzór daty modelu"));
static ZMIENNA_ENV_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[A-Z_][A-Z0-9_]*\z").expect("wzór zmiennej"));
static LOG_PROMPT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"API call #\d+: .*?\bin=(\d+)").expect("wzór wywołania API"));

type MapaWartosci = Map<String, Value>;
type ParaMap = (MapaWartosci, MapaWartosci);
type KluczZuzycia = (String, Vec<String>);
type WartoscZuzycia = (Vec<String>, Zuzycie);
type PamiecZuzycia = HashMap<KluczZuzycia, WartoscZuzycia>;
type KluczPromptu = (String, String);
type WartoscPromptu = (i128, u64, i64);
type PamiecPromptow = HashMap<KluczPromptu, WartoscPromptu>;
type StatusyDostawcow = HashMap<String, Option<MapaWartosci>>;
type KandydatModelu = (String, String, String);

static ODSWIEZONE_OMP: LazyLock<Mutex<HashMap<(String, String), Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static ODSWIEZ_OMP_ZAMKI: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static PAMIEC_ZUZYCIA: LazyLock<Mutex<PamiecZuzycia>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static PAMIEC_PROMPTOW: LazyLock<Mutex<PamiecPromptow>> = LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Copy)]
struct Def {
    nazwa: &'static str,
    opis: &'static str,
    opis_en: &'static str,
    argumenty: &'static str,
    aliasy: &'static [&'static str],
    zaplecza: &'static [&'static str],
    powody: &'static [(&'static str, &'static str, &'static str)],
}

const OBA: &[&str] = &["hermes", "omp"];
const TYLKO_HERMES: &[&str] = &["hermes"];
const TYLKO_OMP: &[&str] = &["omp"];
const POWOD_OMP_NEW: &[(&str, &str, &str)] = &[(
    "omp",
    "Sesja omp jest stała we wpisie sesje.json; nową zaczyna się w terminalu omp.",
    "The omp session is fixed in its sesje.json entry; start a new one in the omp terminal.",
)];
const POWOD_HERMES_COMPACT: &[(&str, &str, &str)] = &[(
    "hermes",
    "Brama Hermesa nie ma kompresji na żądanie dla sesji z panelu (tylko automatyczną przy progu kontekstu); ręczne /compress działa w terminalu (`hermes`). Czysta sesja: /new.",
    "The Hermes gateway has no on-demand compression for panel sessions (only the automatic one at the context threshold); a manual /compress works in the terminal (`hermes`). For a clean session: /new.",
)];
const POWOD_OMP_TRYB: &[(&str, &str, &str)] = &[(
    "omp",
    "Tryb lekki dotyczy tylko rozmowy z Jarvem.",
    "Light mode applies only to conversations with Jarvo.",
)];
const POWOD_HERMES_SILNIK: &[(&str, &str, &str)] = &[(
    "hermes",
    "Silnik tury wybiera się tylko w rozmowach sesji omp.",
    "The turn engine is chosen only in omp session conversations.",
)];

const PANEL: [Def; 12] = [
    Def {
        nazwa: "model",
        opis: "Pokaż model albo zmień go w tej rozmowie",
        opis_en: "Show the model or switch it in this conversation",
        argumenty: "[model] [--provider nazwa] [--global]",
        aliasy: &[],
        zaplecza: OBA,
        powody: &[],
    },
    Def {
        nazwa: "new",
        opis: "Nowa sesja agenta: zaczyna bez wcześniejszej historii",
        opis_en: "New agent session: starts without the earlier history",
        argumenty: "",
        aliasy: &["reset"],
        zaplecza: TYLKO_HERMES,
        powody: POWOD_OMP_NEW,
    },
    Def {
        nazwa: "stop",
        opis: "Zatrzymaj trwającą pracę w tej rozmowie",
        opis_en: "Stop the work running in this conversation",
        argumenty: "",
        aliasy: &[],
        zaplecza: OBA,
        powody: &[],
    },
    Def {
        nazwa: "usage",
        opis: "Zużycie tokenów w tej rozmowie",
        opis_en: "Token usage in this conversation",
        argumenty: "",
        aliasy: &[],
        zaplecza: OBA,
        powody: &[],
    },
    Def {
        nazwa: "status",
        opis: "Sesja, model i zużycie agenta",
        opis_en: "Agent session, model and usage",
        argumenty: "",
        aliasy: &[],
        zaplecza: OBA,
        powody: &[],
    },
    Def {
        nazwa: "context",
        opis: "Kontekst: model, tokeny i % okna, cache, koszt",
        opis_en: "Context: model, tokens and % of the window, cache, cost",
        argumenty: "",
        aliasy: &["ctx"],
        zaplecza: OBA,
        powody: &[],
    },
    Def {
        nazwa: "compact",
        opis: "Skompresuj kontekst sesji (opcjonalnie: na czym się skupić)",
        opis_en: "Compact the session context (optionally: what to focus on)",
        argumenty: "[instrukcje]",
        aliasy: &["compress"],
        zaplecza: TYLKO_OMP,
        powody: POWOD_HERMES_COMPACT,
    },
    Def {
        nazwa: "effort",
        opis: "Wysiłek myślenia modelu w tej rozmowie",
        opis_en: "Model thinking effort in this conversation",
        argumenty: "[poziom]",
        aliasy: &["thinking", "reasoning"],
        zaplecza: OBA,
        powody: &[],
    },
    Def {
        nazwa: "fast",
        opis: "Tryb szybki modelu (wyższy priorytet u dostawcy)",
        opis_en: "Model fast mode (higher priority at the provider)",
        argumenty: "[on|off]",
        aliasy: &[],
        zaplecza: OBA,
        powody: &[],
    },
    Def {
        nazwa: "tryb",
        opis: "Tryb rozmowy z Jarvem: lekki, pelny albo auto",
        opis_en: "Jarvo conversation mode: lekki (light), pelny (full) or auto",
        argumenty: "[lekki|pelny|auto]",
        aliasy: &["mode"],
        zaplecza: TYLKO_HERMES,
        powody: POWOD_OMP_TRYB,
    },
    Def {
        nazwa: "silnik",
        opis: "Silnik następnych tur sesji omp: omp, grok albo agy",
        opis_en: "Engine of the omp session's next turns: omp, grok or agy",
        argumenty: "[omp|grok|agy]",
        aliasy: &[],
        zaplecza: TYLKO_OMP,
        powody: POWOD_HERMES_SILNIK,
    },
    Def {
        nazwa: "help",
        opis: "Komendy dostępne w tej rozmowie",
        opis_en: "Commands available in this conversation",
        argumenty: "",
        aliasy: &["commands"],
        zaplecza: OBA,
        powody: &[],
    },
];

fn panel_def(nazwa: &str) -> Option<&'static Def> {
    PANEL.iter().find(|d| d.nazwa == nazwa || d.aliasy.contains(&nazwa))
}

// ------------------------------------------------------------------------------------------- narzędzia

fn zablokuj<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn czas_systemowy() -> f64 {
    crate::teraz()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn monotonic_s() -> f64 {
    static POCZATEK: LazyLock<Instant> = LazyLock::new(Instant::now);
    POCZATEK.elapsed().as_secs_f64()
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn domyslny_404() -> Response {
    crate::odpowiedz_json(404, &json!({"detail": "Not Found"}))
}

fn blad_pole(pole: &str) -> Response {
    let (pl, en) = if pole.is_empty() {
        ("treść", "body")
    } else {
        (pole, pole)
    };
    let mut wew = Map::new();
    wew.insert("kod".to_owned(), Value::String("zle_dane".to_owned()));
    wew.insert(
        "komunikat".to_owned(),
        Value::String(format!("Niepoprawne dane ({pl}).")),
    );
    wew.insert(
        "komunikat_en".to_owned(),
        Value::String(format!("Invalid data ({en}).")),
    );
    wew.insert("pole".to_owned(), Value::String(pole.to_owned()));
    let mut m = Map::new();
    m.insert("blad".to_owned(), Value::Object(wew));
    crate::odpowiedz_json(422, &Value::Object(m))
}

fn prawda(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

fn vstr(v: Option<&Value>) -> String {
    match v {
        Some(x) => hq_rozmowy::tekst_z_value(x),
        None => String::new(),
    }
}

fn int_value(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn int_or_zero(v: Option<&Value>) -> i64 {
    v.filter(|x| prawdziwa(x)).and_then(int_value).unwrap_or(0)
}

fn float_value(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn float_or_zero(v: Option<&Value>) -> f64 {
    v.filter(|x| prawdziwa(x)).and_then(float_value).unwrap_or(0.0)
}

fn liczba_i(n: i64) -> String {
    let neg = n < 0;
    let cyfry = n.unsigned_abs().to_string();
    let len = cyfry.len();
    let mut out = String::with_capacity(len + len / 3 + 1);
    if neg {
        out.push('-');
    }
    for (i, c) in cyfry.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

fn liczba_z(v: Option<&Value>) -> String {
    liczba_i(int_or_zero(v))
}

fn kod(s: &str) -> String {
    format!("`{}`", s.replace('`', "'"))
}

fn skroc_znaki(s: &str, maks: usize) -> String {
    s.chars().take(maks).collect()
}

fn blad_nazwa(blad: &Blad) -> String {
    let rodzaj = match blad {
        Blad::Komunikat { rodzaj, .. } => *rodzaj,
        Blad::System { .. } => Rodzaj::System,
        Blad::Utf8 { .. } => Rodzaj::ZlaWartosc,
        Blad::Json { .. } => Rodzaj::ZlaWartosc,
    };
    let nazwa = match rodzaj {
        Rodzaj::SqliteZajety | Rodzaj::Sqlite => "OperationalError",
        Rodzaj::SqliteDane => "DataError",
        Rodzaj::SqliteWewnetrzny => "InternalError",
        Rodzaj::SqliteInterfejs => "InterfaceError",
        Rodzaj::SqliteProgramowanie => "ProgrammingError",
        Rodzaj::SqliteBaza => "DatabaseError",
        Rodzaj::SqliteIntegralnosc => "IntegrityError",
        Rodzaj::BrakPliku => "FileNotFoundError",
        Rodzaj::ZlaWartosc => "ValueError",
        Rodzaj::BrakKlucza => "KeyError",
        Rodzaj::ZlyTyp => "TypeError",
        Rodzaj::BrakAtrybutu => "AttributeError",
        _ => "RuntimeError",
    };
    let tekst = blad.to_string();
    if tekst.is_empty() { nazwa.to_owned() } else { tekst }
}

fn waliduj_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => {
            let f = n.as_f64()?;
            if f == 0.0 {
                Some(false)
            } else if f == 1.0 {
                Some(true)
            } else {
                None
            }
        }
        Value::String(s) => match s.to_lowercase().as_str() {
            "0" | "off" | "f" | "false" | "n" | "no" => Some(false),
            "1" | "on" | "t" | "true" | "y" | "yes" => Some(true),
            _ => None,
        },
        _ => None,
    }
}

struct Wynik {
    obserwacja: Option<Obserwacja>,
    ok: bool,
    pl: Vec<String>,
    en: Vec<String>,
    wybor: Vec<Value>,
    dodatki: Map<String, Value>,
}

impl Wynik {
    fn nowy() -> Self {
        Wynik {
            obserwacja: None,
            ok: true,
            pl: Vec::new(),
            en: Vec::new(),
            wybor: Vec::new(),
            dodatki: Map::new(),
        }
    }

    fn blad(pl: &str, en: &str) -> Self {
        let mut w = Self::nowy();
        w.ok = false;
        w.pl.push(pl.to_owned());
        w.en.push(en.to_owned());
        w
    }

    fn linia(mut self, pl: &str, en: &str) -> Self {
        self.pl.push(pl.to_owned());
        self.en.push(en.to_owned());
        self
    }

    fn dodaj(&mut self, pl: &str, en: &str) {
        self.pl.push(pl.to_owned());
        self.en.push(en.to_owned());
    }

    fn dane(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("ok".to_owned(), Value::Bool(self.ok));
        m.insert(
            "wynik".to_owned(),
            Value::String(system::py_strip(&self.pl.join("\n")).to_owned()),
        );
        m.insert(
            "wynik_en".to_owned(),
            Value::String(system::py_strip(&self.en.join("\n")).to_owned()),
        );
        m.insert("wybor".to_owned(), Value::Array(self.wybor.clone()));
        for (k, v) in &self.dodatki {
            m.insert(k.clone(), v.clone());
        }
        m
    }
}

fn parsuj(tekst: &str) -> Option<(String, String)> {
    let stripped = system::py_strip(tekst);
    let caps = KOMENDA_RE.captures(stripped)?;
    let nazwa = caps.get(1)?.as_str().to_lowercase();
    let args = caps
        .get(2)
        .map(|m| system::py_strip(m.as_str()).to_owned())
        .unwrap_or_default();
    Some((nazwa, args))
}

// ------------------------------------------------------------------------------------------- dostawcy

fn dostawca_opis(s: &str) -> Option<(&'static str, &'static str)> {
    match s {
        "anthropic" => Some(("Claude", "subskrypcja")),
        "anthropic-api" => Some(("Anthropic API", "klucz")),
        "anthropic-klucz" => Some(("Anthropic API (klucz z panelu)", "klucz")),
        "google" => Some(("Gemini API", "klucz")),
        "commandcode" => Some(("Command Code", "subskrypcja")),
        "openai-codex" => Some(("ChatGPT", "subskrypcja")),
        "google-antigravity" => Some(("Antigravity", "subskrypcja")),
        "google-gemini-cli" => Some(("Gemini CLI", "subskrypcja")),
        "openrouter" => Some(("OpenRouter", "klucz")),
        "openai" => Some(("OpenAI API", "klucz")),
        "openai-api" => Some(("OpenAI API", "klucz")),
        "deepseek" => Some(("DeepSeek API", "klucz")),
        "xai" => Some(("xAI API", "klucz")),
        "gemini" => Some(("Gemini API", "klucz")),
        "nous" => Some(("Nous Portal", "subskrypcja")),
        "xai-oauth" => Some(("xAI Grok", "subskrypcja")),
        "qwen-oauth" => Some(("Qwen", "subskrypcja")),
        "minimax-oauth" => Some(("MiniMax", "subskrypcja")),
        "agy-acp" => Some(("Antigravity (agy)", "zewnetrzny")),
        "omp-acp" => Some(("omp", "zewnetrzny")),
        "copilot-acp" => Some(("GitHub Copilot", "zewnetrzny")),
        _ => None,
    }
}

fn bazowy_slug(slug: &str) -> String {
    let s = system::py_strip(slug).to_lowercase();
    s.strip_prefix("custom:").unwrap_or(s.as_str()).to_owned()
}

fn czy_zewnetrzny(slug: &str, wiersz: Option<&Map<String, Value>>) -> bool {
    let s = system::py_strip(slug).to_lowercase();
    if s.is_empty() {
        return false;
    }
    if ZEWNETRZNE_ACP.contains(&s.as_str()) || s.ends_with("-acp") {
        return true;
    }
    if let Some(w) = wiersz {
        let typ = system::py_strip(&vstr(w.get("auth_type"))).to_lowercase();
        if typ == "external_process" {
            return true;
        }
        let url = system::py_strip(&vstr(w.get("api_url"))).to_lowercase();
        if url.starts_with("acp://") {
            return true;
        }
    }
    false
}

fn nazwa_dostawcy(slug: &str) -> String {
    let s = bazowy_slug(slug);
    if let Some((n, _)) = dostawca_opis(&s) {
        return n.to_owned();
    }
    if s == LOKALNY || s.starts_with("local-ai@") {
        return "Local AI".to_owned();
    }
    if !slug.is_empty() {
        slug.to_owned()
    } else {
        "Dostawca".to_owned()
    }
}

pub(crate) fn komunikat_braku_logowania(slug: &str, sposob: &str) -> (String, String) {
    let nazwa = nazwa_dostawcy(slug);
    let s = bazowy_slug(slug);
    if sposob == "lokalny" || LOKALNI_DOSTAWCY.contains(&s.as_str()) || s.starts_with("local-ai@") {
        return (
            format!(
                "Serwer modelu {nazwa} na tym komputerze nie odpowiada: uruchom go ponownie w Ustawienia › Model albo wybierz inny model."
            ),
            format!(
                "The {nazwa} model server on this computer is not responding: restart it in Settings › Model or pick another model."
            ),
        );
    }
    if sposob == "klucz" {
        return (
            format!("{nazwa} nie ma klucza API: dodaj klucz w Ustawienia › Model albo wybierz inny model."),
            format!("{nazwa} has no API key: add a key in Settings › Model or pick another model."),
        );
    }
    (
        format!("{nazwa} nie jest zalogowany: zaloguj się w Ustawienia › Model albo wybierz inny model."),
        format!("{nazwa} is not signed in: sign in under Settings › Model or pick another model."),
    )
}

fn modele_wiersza(w: &Map<String, Value>) -> Vec<String> {
    let mut out = Vec::new();
    match w.get("models") {
        Some(Value::Array(lista)) => {
            for m in lista {
                let mid = match m {
                    Value::Object(mapa) => mapa.get("id"),
                    inne => Some(inne),
                };
                if let Some(Value::String(s)) = mid
                    && !s.is_empty()
                {
                    out.push(s.clone());
                }
            }
        }
        Some(Value::Object(mapa)) => {
            for k in mapa.keys() {
                if !k.is_empty() {
                    out.push(k.clone());
                }
            }
        }
        _ => {}
    }
    out
}

#[derive(Clone, Debug)]
struct Dostawca {
    slug: String,
    nazwa: String,
    modele: Vec<String>,
    razem: i64,
    biezacy: bool,
    zewnetrzny: bool,
    api_url: String,
    auth_type: String,
}

fn dostawcy_bramy(opcje: &Value) -> Vec<Dostawca> {
    let Some(root) = opcje.as_object() else {
        return Vec::new();
    };
    let Some(Value::Array(providers)) = root.get("providers") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for wv in providers {
        let Some(w) = wv.as_object() else {
            continue;
        };
        if !prawda(w.get("slug")) {
            continue;
        }
        if matches!(w.get("authenticated"), Some(Value::Bool(false))) {
            continue;
        }
        let slug = vstr(w.get("slug"));
        let modele = modele_wiersza(w);
        let source = vstr(w.get("source"));
        if modele.is_empty() && source == "canonical" {
            continue;
        }
        let api_url = vstr(w.get("api_url"));
        if !prawda(w.get("is_current"))
            && (slug.to_lowercase() == "moa" || (source == "user-config" && api_url.is_empty()))
        {
            continue;
        }
        let total = w
            .get("total_models")
            .filter(|v| prawdziwa(v))
            .and_then(int_value)
            .unwrap_or(modele.len() as i64);
        let name = vstr(w.get("name"));
        out.push(Dostawca {
            slug: slug.clone(),
            nazwa: if name.is_empty() { slug } else { name },
            razem: total,
            biezacy: prawda(w.get("is_current")),
            zewnetrzny: czy_zewnetrzny(&vstr(w.get("slug")), Some(w)),
            modele,
            api_url,
            auth_type: vstr(w.get("auth_type")),
        });
    }
    out
}

fn niezalogowani_bramy(opcje: &Value, dzialajace: &HashSet<String>) -> Vec<Map<String, Value>> {
    let Some(root) = opcje.as_object() else {
        return Vec::new();
    };
    let Some(Value::Array(providers)) = root.get("providers") else {
        return Vec::new();
    };
    let aktywne: HashSet<String> = dzialajace.iter().map(|s| system::py_strip(s).to_lowercase()).collect();
    let mut widziani: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for wv in providers {
        let Some(w) = wv.as_object() else {
            continue;
        };
        if !prawda(w.get("slug")) {
            continue;
        }
        let slug = vstr(w.get("slug"));
        let sl = slug.to_lowercase();
        if aktywne.contains(&sl) || widziani.contains(&sl) || sl == "moa" {
            continue;
        }
        let modele = modele_wiersza(w);
        let source = vstr(w.get("source"));
        let niezal =
            matches!(w.get("authenticated"), Some(Value::Bool(false))) || (modele.is_empty() && source == "canonical");
        if !niezal {
            continue;
        }
        let istotny = prawda(w.get("is_current"))
            || source == "configured-current"
            || NIEZALOGOWANI_GLOWNI.contains(&sl.as_str());
        if !istotny {
            continue;
        }
        widziani.insert(sl);
        let auth_type = system::py_strip(&vstr(w.get("auth_type"))).to_lowercase();
        let sposob = if auth_type == "api_key" { "klucz" } else { "oauth" };
        let name = vstr(w.get("name"));
        let mut m = Map::new();
        m.insert("slug".to_owned(), Value::String(slug.clone()));
        m.insert(
            "nazwa".to_owned(),
            Value::String(if name.is_empty() { slug.clone() } else { name }),
        );
        m.insert("sposob".to_owned(), Value::String(sposob.to_owned()));
        m.insert("zewnetrzny".to_owned(), Value::Bool(czy_zewnetrzny(&slug, Some(w))));
        m.insert("biezacy".to_owned(), Value::Bool(prawda(w.get("is_current"))));
        out.push(m);
    }
    out
}

fn wybor_modelu(d: &Dostawca, m: &str) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("model".to_owned(), Value::String(m.to_owned()));
    out.insert("provider".to_owned(), Value::String(d.slug.clone()));
    out.insert("nazwa".to_owned(), Value::String(d.nazwa.clone()));
    out
}

type WynikZnajdzModelu = (Option<MapaWartosci>, Vec<MapaWartosci>);

fn znajdz_model(dostawcy: &[Dostawca], cel: &str, dostawca: &str) -> WynikZnajdzModelu {
    let mut c = system::py_strip(cel).to_lowercase();
    let mut wiersze: Vec<&Dostawca> = dostawcy
        .iter()
        .filter(|d| dostawca.is_empty() || d.slug.to_lowercase() == dostawca.to_lowercase())
        .collect();
    if dostawca.is_empty()
        && let Some((przed, po)) = c.clone().split_once('/')
        && let Some(d) = dostawcy.iter().find(|d| d.slug.to_lowercase() == przed)
        && d.modele.iter().any(|m| m.to_lowercase() == po)
    {
        wiersze = vec![d];
        c = po.to_owned();
    }
    let mut dokladne: Vec<(&Dostawca, &String)> = Vec::new();
    for d in wiersze.iter().copied() {
        for m in &d.modele {
            if m.to_lowercase() == c {
                dokladne.push((d, m));
            }
        }
    }
    if !dokladne.is_empty() {
        dokladne.sort_by_key(|x| !x.0.biezacy);
        let (d, m) = dokladne[0];
        return (Some(wybor_modelu(d, m.as_str())), Vec::new());
    }
    if !dostawca.is_empty()
        && let Some(d) = wiersze.first()
        && (d.modele.is_empty() || d.razem > d.modele.len() as i64)
    {
        return (Some(wybor_modelu(d, system::py_strip(cel))), Vec::new());
    }
    let mut fragment: Vec<(&Dostawca, &String)> = Vec::new();
    for d in wiersze.iter().copied() {
        for m in &d.modele {
            if m.to_lowercase().contains(c.as_str()) {
                fragment.push((d, m));
            }
        }
    }
    if fragment.len() == 1 {
        let (d, m) = fragment[0];
        return (Some(wybor_modelu(d, m.as_str())), Vec::new());
    }
    let kandydaci = fragment
        .iter()
        .take(KANDYDACI_MAKS)
        .map(|(d, m)| wybor_modelu(d, m.as_str()))
        .collect();
    (None, kandydaci)
}

/// `model_startu` w `trasy_rozmow.py`: „klucz”/„oauth”, gdy wiersz dostawcy w opcjach bramy jest wylogowany.
pub(crate) fn problem_dostawcy_w_opcjach(opcje: &Value, provider: &str) -> Option<String> {
    let sl_w = system::py_strip(provider).to_lowercase();
    let providers = opcje.as_object()?.get("providers")?.as_array()?;
    let wiersz = providers
        .iter()
        .filter_map(Value::as_object)
        .find(|w| system::py_strip(&vstr(w.get("slug"))).to_lowercase() == sl_w)?;
    let niezal = matches!(wiersz.get("authenticated"), Some(Value::Bool(false)))
        || (!wiersz.get("models").is_some_and(prawdziwa) && vstr(wiersz.get("source")) == "canonical");
    if !niezal {
        return None;
    }
    let sposob = if system::py_strip(&vstr(wiersz.get("auth_type"))).to_lowercase() == "api_key" {
        "klucz"
    } else {
        "oauth"
    };
    Some(sposob.to_owned())
}

/// `znajdz_model(dostawcy_bramy(opcje), cel, dostawca).0` z `komendy.py`.
pub(crate) fn znajdz_model_z_opcji(opcje: &Value, cel: &str, dostawca: &str) -> Option<Map<String, Value>> {
    znajdz_model(&dostawcy_bramy(opcje), cel, dostawca).0
}

fn argumenty_modelu(args: &str) -> ArgModelu {
    let mut a = ArgModelu::default();
    let slowa: Vec<&str> = args.split_whitespace().collect();
    let mut i = 0usize;
    while i < slowa.len() {
        let s = slowa[i];
        if (s == "--provider" || s == "-p") && i + 1 < slowa.len() {
            a.dostawca = slowa[i + 1].to_owned();
            i += 2;
            continue;
        }
        if let Some(wart) = s.strip_prefix("--provider=") {
            a.dostawca = wart.to_owned();
        } else if s == "--global" {
            a.globalnie = true;
        } else if s == "--session" {
            a.globalnie = false;
        } else if s == "--refresh" {
            a.odswiez = true;
        } else if s.starts_with('-') || !a.cel.is_empty() {
            a.bledy.push(s.to_owned());
        } else {
            a.cel = s.to_owned();
        }
        i += 1;
    }
    a
}

#[derive(Default)]
struct ArgModelu {
    cel: String,
    dostawca: String,
    globalnie: bool,
    odswiez: bool,
    bledy: Vec<String>,
}

fn nazwa_lokalna(model: &str) -> String {
    let mut s = system::py_strip(model).trim_end_matches(['/', '\\']).to_owned();
    if s.is_empty() {
        return s;
    }
    if SCIEZKA_LOKALNA_RE.is_match(&s) {
        if let Some(last) = s.split(['/', '\\']).rfind(|p| !p.is_empty()) {
            s = last.to_owned();
        }
        if s.contains("--")
            && !s.to_lowercase().ends_with(".gguf")
            && let Some((_, po)) = s.split_once("--")
            && !po.is_empty()
        {
            s = po.to_owned();
        }
    }
    if s.to_lowercase().ends_with(".gguf") && s.chars().count() > 5 {
        let n = s.chars().count() - 5;
        s = s.chars().take(n).collect();
    }
    s
}

async fn hermes_wywolaj(operacja: &'static str, dane: Value) -> Result<Value, String> {
    match tokio::task::spawn_blocking(move || crate::hermes::wywolaj(operacja, dane)).await {
        Ok(v) => v,
        Err(_) => Err("RuntimeError".to_owned()),
    }
}

const POMOCNIK_TTL_S: f64 = 300.0;

#[derive(Clone)]
struct WpisPomocnika {
    odcisk: String,
    wynik: Arc<Value>,
    at: f64,
    odswieza: bool,
    /// Lista startu: jedno odświeżenie naraz, następni pytający czekają na jego wynik.
    zamek: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Clone, Copy)]
enum RodzajPomocnika {
    Start,
    Brama,
    Opcje,
    Rejestr,
}

#[derive(Default)]
struct PamiecPomocnika {
    start: HashMap<String, WpisPomocnika>,
    brama: HashMap<String, WpisPomocnika>,
    opcje: HashMap<String, WpisPomocnika>,
    rejestr: HashMap<String, WpisPomocnika>,
}

impl PamiecPomocnika {
    fn mapa(&mut self, rodzaj: RodzajPomocnika) -> &mut HashMap<String, WpisPomocnika> {
        match rodzaj {
            RodzajPomocnika::Start => &mut self.start,
            RodzajPomocnika::Brama => &mut self.brama,
            RodzajPomocnika::Opcje => &mut self.opcje,
            RodzajPomocnika::Rejestr => &mut self.rejestr,
        }
    }
}

fn odcisk_konfiguracji_hermesa(stan: &Stan, profil: &str) -> String {
    let home = stan.rej.home();
    let baza = home.join("profiles").join(profil);
    let mut odcisk = [
        home.join("config.yaml"),
        baza.join("config.yaml"),
        baza.join("auth.json"),
        home.join("auth.json"),
        home.join(".env"),
        baza.join(".env"),
    ]
    .iter()
    .map(|p| odcisk_pliku(Some(p.as_path())))
    .collect::<Vec<_>>()
    .join("|");
    odcisk.push_str(&odcisk_pliku(stan.plik_lokalnego.as_deref()));
    odcisk
}

/// Odpowiedź Hermesa pamiętana dla profilu i odcisku plików konfiguracji. Trafienie wraca od razu, a po TTL jedno
/// pytanie w tle ją odświeża; bez trafienia pytający czeka. Nieudane pytanie nie zostaje w pamięci ani jej nie kasuje.
/// Lista startu po TTL też czeka: otwarty wybierak pyta raz, więc nowego modelu z tła już by nie dostał. Katalog bramy
/// ma w niej własną pamięć, więc czeka się na sprawdzenie logowań i serwerów lokalnych, a nie na bramę.
async fn pamietana_odpowiedz<P, F>(
    pamiec: &Arc<Mutex<PamiecPomocnika>>,
    rodzaj: RodzajPomocnika,
    profil: &str,
    odcisk: String,
    pytanie: P,
) -> Option<Arc<Value>>
where
    P: FnOnce() -> F,
    F: Future<Output = Option<Value>> + Send + 'static,
{
    let start = matches!(rodzaj, RodzajPomocnika::Start);
    let ttl = if start { 30.0 } else { POMOCNIK_TTL_S };
    let pelna = |v: &Value| v["opcje"]["niepelne"] != true;
    let trafienie = {
        let mut g = zablokuj(pamiec);
        match g.mapa(rodzaj).get_mut(profil) {
            Some(w) if w.odcisk == odcisk => {
                let odswiez = monotonic_s() - w.at > ttl && !w.odswieza;
                w.odswieza |= odswiez && !start;
                Some((w.wynik.clone(), odswiez, w.zamek.clone()))
            }
            _ => None,
        }
    };
    if let Some((wynik, odswiez, zamek)) = trafienie {
        if odswiez && start {
            let _jedno = zamek.lock().await;
            let poprzedni = match zablokuj(pamiec).mapa(rodzaj).get(profil) {
                Some(w) if w.odcisk == odcisk => {
                    if monotonic_s() - w.at <= ttl {
                        return Some(w.wynik.clone());
                    }
                    w.wynik.clone()
                }
                _ => wynik,
            };
            let nowy = pytanie().await.filter(pelna).map(Arc::new);
            // W trakcie pytania mógł wejść nowszy wpis. Po awarii następne pytanie dopiero po TTL.
            if let Some(w) = zablokuj(pamiec).mapa(rodzaj).get_mut(profil)
                && w.odcisk == odcisk
                && Arc::ptr_eq(&w.wynik, &poprzedni)
            {
                w.at = monotonic_s();
                if let Some(n) = &nowy {
                    w.wynik = n.clone();
                }
            }
            return nowy.or(Some(poprzedni));
        }
        if odswiez {
            let (pamiec, profil, pytanie) = (pamiec.clone(), profil.to_owned(), pytanie());
            // Ręczne odświeżenie zastępuje Arc także wtedy, gdy konfiguracja profilu się nie zmienia.
            let poprzedni = wynik.clone();
            tokio::spawn(async move {
                let nowy = pytanie.await;
                let mut g = zablokuj(&pamiec);
                let Some(w) = g.mapa(rodzaj).get_mut(&profil) else {
                    return;
                };
                if w.odcisk == odcisk && Arc::ptr_eq(&w.wynik, &poprzedni) {
                    w.odswieza = false;
                    w.at = monotonic_s();
                    match nowy.filter(pelna) {
                        Some(v) => w.wynik = Arc::new(v),
                        None => w.at -= ttl - 30.0,
                    }
                }
            });
        }
        return Some(wynik);
    }
    let wynik = Arc::new(pytanie().await?);
    if pelna(&wynik) {
        zapamietaj_odpowiedz(pamiec, rodzaj, profil, odcisk, wynik.clone());
    }
    Some(wynik)
}

fn zapamietaj_odpowiedz(
    pamiec: &Mutex<PamiecPomocnika>,
    rodzaj: RodzajPomocnika,
    profil: &str,
    odcisk: String,
    wynik: Arc<Value>,
) {
    let mut g = zablokuj(pamiec);
    let mapa = g.mapa(rodzaj);
    if mapa.len() >= 64 {
        mapa.clear();
    }
    let wpis = WpisPomocnika {
        odcisk,
        wynik,
        at: monotonic_s(),
        odswieza: false,
        zamek: Arc::default(),
    };
    mapa.insert(profil.to_owned(), wpis);
}

async fn wynik_pomocnika(
    stan: &Stan,
    rodzaj: RodzajPomocnika,
    operacja: &'static str,
    profil: &str,
    dane: Value,
) -> Option<Value> {
    let odcisk = odcisk_konfiguracji_hermesa(stan, profil);
    let pytanie = || async move { hermes_wywolaj(operacja, dane).await.ok() };
    pamietana_odpowiedz(&stan.pomocnik, rodzaj, profil, odcisk, pytanie)
        .await
        .map(Arc::unwrap_or_clone)
}

/// Lista modeli z bramy Hermesa. Brama składa ją 0,7 s, a pod obciążeniem kilka sekund, więc wybierak na starcie
/// i pod rozmową bierze ją z pamięci. `odswiez` pyta bramę zawsze.
async fn opcje_bramy(stan: &Stan, profil: &str, odswiez: bool) -> Option<Value> {
    let odcisk = odcisk_konfiguracji_hermesa(stan, profil);
    let (brama, agent) = (stan.rej.brama().clone(), profil.to_owned());
    let pytanie = move || async move { brama.opcje_modeli(&agent, odswiez).await.ok() };
    if odswiez {
        let wynik = pytanie().await?;
        zapamietaj_odpowiedz(
            &stan.pomocnik,
            RodzajPomocnika::Brama,
            profil,
            odcisk,
            Arc::new(wynik.clone()),
        );
        return Some(wynik);
    }
    pamietana_odpowiedz(&stan.pomocnik, RodzajPomocnika::Brama, profil, odcisk, pytanie)
        .await
        .map(Arc::unwrap_or_clone)
}

async fn katalog_dostawcy_hermesa(slug: &str) -> Vec<String> {
    let s = system::py_strip(slug).to_lowercase();
    if s.is_empty() {
        return Vec::new();
    }
    if let Ok(Value::Array(lista)) = hermes_wywolaj("modele", json!({"dostawca": s.clone()})).await {
        let wynik: Vec<String> = lista
            .iter()
            .filter_map(|v| match v {
                Value::String(x) if !x.is_empty() => Some(x.clone()),
                _ => None,
            })
            .collect();
        if !wynik.is_empty() {
            return wynik;
        }
    }
    if s == "openai-codex" {
        return KATALOG_CODEX.iter().map(|x| (*x).to_owned()).collect();
    }
    Vec::new()
}

async fn sprawdz_dostawce(
    profil: &str,
    slug: &str,
    zewnetrzny: bool,
    api_url: &str,
    auth_type: &str,
    lokalne: &crate::lokalne::Lokalne,
) -> Option<Map<String, Value>> {
    let s = system::py_strip(slug).to_lowercase();
    if s.is_empty() || s == "moa" {
        return None;
    }
    let s_baz = bazowy_slug(&s);
    let zewn = zewnetrzny
        || czy_zewnetrzny(&s, None)
        || system::py_strip(auth_type).to_lowercase() == "external_process"
        || system::py_strip(api_url).to_lowercase().starts_with("acp://");
    let url = system::py_strip(api_url);
    let lokalny_url = !url.is_empty() && LOKALNY_URL_RE.is_match(url);
    if LOKALNI_DOSTAWCY.contains(&s_baz.as_str()) || lokalny_url {
        let serwery = lokalne.serwery(false).await;
        let ust = lokalne.ustawienie();
        let cel = {
            let u = url.trim_end_matches('/').to_owned();
            if !u.is_empty() {
                u
            } else if ust.get("wlaczony").is_some_and(prawdziwa) {
                let a = ust
                    .get("adres")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_default();
                system::py_strip(&a).trim_end_matches('/').to_owned()
            } else {
                String::new()
            }
        };
        let zywe: HashSet<String> = serwery
            .iter()
            .filter_map(|x| x.get("adres"))
            .filter(|v| prawdziwa(v))
            .map(|v| tekst_pythona(v).trim_end_matches('/').to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        let dziala = if !cel.is_empty() && zywe.contains(&cel) {
            true
        } else if cel.is_empty() {
            !zywe.is_empty()
        } else {
            lokalne.sprawdz_adres(&cel, 1.5).await
        };
        let mut out = Map::new();
        out.insert("dziala".to_owned(), Value::Bool(dziala));
        out.insert("sposob".to_owned(), Value::String("lokalny".to_owned()));
        out.insert("zewnetrzny".to_owned(), Value::Bool(false));
        return Some(out);
    }
    let Ok(Value::Object(obj)) = hermes_wywolaj(
        "dostawca",
        json!({"profil": profil, "dostawca": s, "zewnetrzny": zewn, "auth_type": auth_type}),
    )
    .await
    else {
        return None;
    };
    let sposob = obj.get("sposob").and_then(Value::as_str).unwrap_or("");
    let zewn_wynik = match sposob {
        "oauth" | "klucz" => false,
        "zewnetrzny" => true,
        _ => return None,
    };
    let mut out = Map::new();
    out.insert("dziala".to_owned(), Value::Bool(prawda(obj.get("polaczony"))));
    out.insert("sposob".to_owned(), Value::String(sposob.to_owned()));
    out.insert("zewnetrzny".to_owned(), Value::Bool(zewn_wynik));
    Some(out)
}

/// `sprawdz_dostawce_hermesa(profil, slug, lokalne)`: czy dostawca działa (bez wiersza bramy).
pub(crate) async fn sprawdz_dostawce_hermesa(
    profil: &str,
    slug: &str,
    lokalne: &crate::lokalne::Lokalne,
) -> Option<Map<String, Value>> {
    sprawdz_dostawce(profil, slug, false, "", "", lokalne).await
}

// ------------------------------------------------------------------------------------------- omp: katalog modeli

fn plik_models_yml() -> PathBuf {
    let baza = match std::env::var("PI_CODING_AGENT_DIR") {
        Ok(s) if !s.is_empty() => PathBuf::from(s),
        _ => match system::dom() {
            Ok(d) => d.join(".omp").join("agent"),
            Err(_) => PathBuf::from(".omp").join("agent"),
        },
    };
    baza.join("models.yml")
}

fn stat_odcisk(p: &Path) -> Option<(u64, i128, u64)> {
    let meta = std::fs::metadata(p).ok()?;
    let (_, ino) = system::identyfikator_pliku(p, &meta).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .map(|t| match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        })
        .unwrap_or(0);
    Some((ino, mtime, meta.len()))
}

fn odcisk_pliku(p: Option<&Path>) -> String {
    let Some(p) = p else {
        return String::new();
    };
    match stat_odcisk(p) {
        Some((ino, mtime, size)) => format!("{}:{ino}:{mtime}:{size}", p.to_string_lossy()),
        None => format!("{}:None:None:None", p.to_string_lossy()),
    }
}

fn odcisk_konfigu_omp(w: Option<&Wpis>) -> Vec<String> {
    let models = plik_models_yml();
    let mut pliki = vec![odcisk_pliku(Some(models.as_path()))];
    if let Some(w) = w {
        pliki.push(odcisk_pliku(w.konfig.as_deref()));
        let mut sekrety: Vec<&(String, PathBuf)> = w.sekrety.iter().collect();
        sekrety.sort_by(|a, b| a.0.cmp(&b.0));
        for (nazwa, p) in sekrety {
            pliki.push(format!("{nazwa}:{}", odcisk_pliku(Some(p.as_path()))));
        }
    }
    pliki
}

fn yaml_key_str(v: &serde_yaml::Value) -> Option<String> {
    match v {
        serde_yaml::Value::String(s) => Some(s.clone()),
        serde_yaml::Value::Number(n) => Some(
            n.as_i64()
                .map(|i| i.to_string())
                .or_else(|| n.as_u64().map(|u| u.to_string()))
                .or_else(|| n.as_f64().map(|f| f.to_string()))
                .unwrap_or_default(),
        ),
        serde_yaml::Value::Bool(b) => Some((if *b { "True" } else { "False" }).to_owned()),
        serde_yaml::Value::Null => Some("None".to_owned()),
        _ => None,
    }
}

fn yaml_get<'a>(v: &'a serde_yaml::Value, klucz: &str) -> Option<&'a serde_yaml::Value> {
    let mapa = v.as_mapping()?;
    for (k, wartosc) in mapa {
        if yaml_key_str(k).as_deref() == Some(klucz) {
            return Some(wartosc);
        }
    }
    None
}

fn yaml_str(v: Option<&serde_yaml::Value>) -> String {
    match v {
        Some(serde_yaml::Value::String(s)) => s.clone(),
        Some(serde_yaml::Value::Number(n)) => n
            .as_i64()
            .map(|i| i.to_string())
            .or_else(|| n.as_u64().map(|u| u.to_string()))
            .or_else(|| n.as_f64().map(|f| f.to_string()))
            .unwrap_or_default(),
        Some(serde_yaml::Value::Bool(b)) => (if *b { "True" } else { "False" }).to_owned(),
        Some(serde_yaml::Value::Null) | None => String::new(),
        Some(inne) => serde_yaml::to_string(inne).unwrap_or_default().trim().to_owned(),
    }
}

fn yaml_int(v: Option<&serde_yaml::Value>) -> Option<i64> {
    match v? {
        serde_yaml::Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        serde_yaml::Value::String(s) => s.trim().parse::<i64>().ok(),
        serde_yaml::Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        _ => None,
    }
}

fn yaml_truthy(v: &serde_yaml::Value) -> bool {
    match v {
        serde_yaml::Value::Null => false,
        serde_yaml::Value::Bool(b) => *b,
        serde_yaml::Value::Number(n) => n.as_f64() != Some(0.0),
        serde_yaml::Value::String(s) => !s.is_empty(),
        serde_yaml::Value::Sequence(a) => !a.is_empty(),
        serde_yaml::Value::Mapping(m) => !m.is_empty(),
        _ => true,
    }
}

fn dostawcy_odkrywani_omp(plik: Option<&Path>) -> Vec<String> {
    let p = plik.map(Path::to_path_buf).unwrap_or_else(plik_models_yml);
    let Ok(tekst) = std::fs::read_to_string(&p) else {
        return Vec::new();
    };
    let Ok(dane) = serde_yaml::from_str::<serde_yaml::Value>(&tekst) else {
        return Vec::new();
    };
    let Some(providers) = yaml_get(&dane, "providers") else {
        return Vec::new();
    };
    let Some(mapa) = providers.as_mapping() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (k, v) in mapa {
        if v.as_mapping().is_some()
            && yaml_get(v, "discovery").is_some_and(yaml_truthy)
            && let Some(nazwa) = yaml_key_str(k)
        {
            out.push(nazwa);
        }
    }
    out
}

fn skrot_env(env: Option<&[(String, String)]>) -> String {
    let mut pary: Vec<(String, String)> = env.map(|e| e.to_vec()).unwrap_or_default();
    pary.sort();
    let mut skrot = Sha256::new();
    for (k, v) in pary {
        skrot.update(k.as_bytes());
        skrot.update(b"\0");
        skrot.update(v.as_bytes());
        skrot.update(b"\0");
    }
    let wynik = skrot.finalize();
    let mut hex = String::with_capacity(16);
    for b in wynik.iter().take(8) {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn odswiez_dostawcow_omp(program: Option<&str>, env: Option<&[(String, String)]>) {
    let klucze = skrot_env(env);
    for dostawca in dostawcy_odkrywani_omp(None) {
        let zamek = {
            let mut g = zablokuj(&ODSWIEZ_OMP_ZAMKI);
            g.entry(dostawca.clone())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let _guard = zablokuj(zamek.as_ref());
        let k = (dostawca.clone(), klucze.clone());
        {
            let g = zablokuj(&ODSWIEZONE_OMP);
            if let Some(t) = g.get(&k)
                && t.elapsed().as_secs_f64() < ODSWIEZ_OMP_S
            {
                continue;
            }
        }
        let mut cmd = Command::new(program.unwrap_or("omp"));
        cmd.args(["models", "refresh", dostawca.as_str()]);
        if let Some(env) = env {
            for (nazwa, wartosc) in env {
                cmd.env(nazwa.as_str(), wartosc.as_str());
            }
        }
        let _ = jarvo_fundament::proces::proba(&mut cmd, Duration::from_secs(30));
        let mut g = zablokuj(&ODSWIEZONE_OMP);
        g.insert(k, Instant::now());
    }
}

fn modele_omp(program: Option<&str>, env: Option<&[(String, String)]>) -> Result<Vec<Map<String, Value>>, String> {
    odswiez_dostawcow_omp(program, env);
    let mut cmd = Command::new(program.unwrap_or("omp"));
    cmd.args(["models", "--json"]);
    if let Some(env) = env {
        for (nazwa, wartosc) in env {
            cmd.env(nazwa.as_str(), wartosc.as_str());
        }
    }
    let wyjscie = jarvo_fundament::proces::proba(&mut cmd, Duration::from_secs(60)).map_err(|e| e.to_string())?;
    let Some(wyjscie) = wyjscie else {
        return Err("Command timed out after 60 seconds".to_owned());
    };
    if jarvo_fundament::proces::kod(wyjscie.status) != 0 {
        let stderr = String::from_utf8_lossy(&wyjscie.stderr);
        let mut tekst = system::py_strip(&stderr).to_owned();
        if tekst.is_empty() {
            let stdout = String::from_utf8_lossy(&wyjscie.stdout);
            tekst = system::py_strip(&stdout).to_owned();
        }
        if tekst.is_empty() {
            tekst = "omp models".to_owned();
        }
        return Err(skroc_znaki(&tekst, 200));
    }
    let stdout = String::from_utf8_lossy(&wyjscie.stdout);
    let tresc = if stdout.is_empty() { "{}" } else { stdout.as_ref() };
    let d: Value = serde_json::from_str(tresc).map_err(|e| e.to_string())?;
    let Some(root) = d.as_object() else {
        return Err("zły JSON omp models".to_owned());
    };
    let mut out = Vec::new();
    if let Some(Value::Array(models)) = root.get("models") {
        for m in models {
            let Some(mapa) = m.as_object() else {
                continue;
            };
            let id_v = mapa.get("id");
            let prov_v = mapa.get("provider");
            if !prawda(id_v) || !prawda(prov_v) {
                continue;
            }
            let kind = match mapa.get("kind") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => "chat".to_owned(),
            };
            if kind != "chat" {
                continue;
            }
            let provider = tekst_pythona(prov_v.unwrap());
            let id = tekst_pythona(id_v.unwrap());
            let model = match mapa.get("selector") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => format!("{provider}/{id}"),
            };
            let nazwa = match mapa.get("name") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => id,
            };
            let okno = int_or_zero(mapa.get("contextWindow"));
            let myslenie: Vec<Value> = match mapa.get("thinking") {
                Some(Value::Array(lista)) => lista
                    .iter()
                    .filter_map(|x| match x {
                        Value::String(s) => Some(Value::String(s.clone())),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            let mut w = Map::new();
            w.insert("model".to_owned(), Value::String(model));
            w.insert("provider".to_owned(), Value::String(provider));
            w.insert("nazwa".to_owned(), Value::String(nazwa));
            w.insert("okno".to_owned(), Value::from(okno));
            w.insert("myslenie".to_owned(), Value::Array(myslenie));
            out.push(w);
        }
    }
    Ok(out)
}

fn model_z_argumentow(arg: &[String]) -> String {
    for i in 0..arg.len() {
        let a = &arg[i];
        if a == "--model" && i + 1 < arg.len() {
            return arg[i + 1].clone();
        }
        if let Some(wart) = a.strip_prefix("--model=") {
            return wart.to_owned();
        }
    }
    String::new()
}

#[derive(Clone)]
struct KatalogOmp {
    kat: Vec<Map<String, Value>>,
    at: f64,
    konfig: Option<Vec<String>>,
    trwa: bool,
}

impl KatalogOmp {
    fn nowy() -> Self {
        KatalogOmp {
            kat: Vec::new(),
            at: 0.0,
            konfig: None,
            trwa: false,
        }
    }
}

fn katalog_klucz(w: Option<&Wpis>) -> String {
    match w {
        Some(w) if !w.sekrety.is_empty() => w.klucz.clone(),
        _ => String::new(),
    }
}

fn czytaj_katalog_omp_wewnetrznie(
    mapa: &Arc<Mutex<HashMap<String, KatalogOmp>>>,
    klucz: &str,
    w: Option<&Wpis>,
    konfig: Option<Vec<String>>,
) {
    let env = match w {
        Some(w) if !w.sekrety.is_empty() => hq_omp_sesje::env_sekretow(w),
        _ => Vec::new(),
    };
    let program = hq_omp_sesje::program_omp().ok().flatten();
    let wynik = modele_omp(
        program.as_deref(),
        if env.is_empty() { None } else { Some(env.as_slice()) },
    );
    let konfig = konfig.unwrap_or_else(|| odcisk_konfigu_omp(w));
    let mut g = zablokuj(mapa);
    let wpis = g.entry(klucz.to_owned()).or_insert_with(KatalogOmp::nowy);
    if let Ok(lista) = wynik
        && !lista.is_empty()
    {
        wpis.kat = lista;
    }
    wpis.at = monotonic_s();
    wpis.konfig = Some(konfig);
    wpis.trwa = false;
}

fn katalog_omp(stan: &Stan, w: Option<&Wpis>, najstarszy_s: f64) -> Vec<Map<String, Value>> {
    let klucz = katalog_klucz(w);
    let konfig = odcisk_konfigu_omp(w);
    let do_odswiezenia = {
        let mut g = zablokuj(&stan.omp_katalogi);
        let wpis = g.entry(klucz.clone()).or_insert_with(KatalogOmp::nowy);
        let trzeba = !wpis.trwa
            && (wpis.at == 0.0 || wpis.konfig.as_ref() != Some(&konfig) || monotonic_s() - wpis.at > najstarszy_s);
        if trzeba {
            wpis.trwa = true;
        }
        trzeba
    };
    if do_odswiezenia {
        let mapa = stan.omp_katalogi.clone();
        let klucz_own = klucz.clone();
        let w_own = w.cloned();
        let konfig_own = Some(konfig);
        std::thread::spawn(move || {
            czytaj_katalog_omp_wewnetrznie(&mapa, &klucz_own, w_own.as_ref(), konfig_own);
        });
    }
    let g = zablokuj(&stan.omp_katalogi);
    g.get(&klucz).map(|k| k.kat.clone()).unwrap_or_default()
}

async fn katalog_omp_czekaj(stan: &Stan, w: Option<&Wpis>, najstarszy_s: f64) -> Vec<Map<String, Value>> {
    let kat = katalog_omp(stan, w, najstarszy_s);
    if !kat.is_empty() {
        return kat;
    }
    let klucz = katalog_klucz(w);
    let start = Instant::now();
    loop {
        let trwa = {
            let g = zablokuj(&stan.omp_katalogi);
            g.get(&klucz).map(|k| (k.trwa, k.kat.clone()))
        };
        if let Some((trwa, lista)) = trwa {
            if !lista.is_empty() {
                return lista;
            }
            if !trwa || start.elapsed() > Duration::from_secs_f64(65.0) {
                break;
            }
        } else {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let mapa = stan.omp_katalogi.clone();
    let klucz_own = klucz.clone();
    let w_own = w.cloned();
    let _ = tokio::task::spawn_blocking(move || {
        czytaj_katalog_omp_wewnetrznie(&mapa, &klucz_own, w_own.as_ref(), None);
    })
    .await;
    let g = zablokuj(&stan.omp_katalogi);
    g.get(&klucz).map(|k| k.kat.clone()).unwrap_or_default()
}

fn model_omp(stan: &Stan, model: &str, w: Option<&Wpis>) -> Map<String, Value> {
    let kat = katalog_omp(stan, w, KATALOG_OMP_S);
    for x in &kat {
        if vstr(x.get("model")) == model {
            return x.clone();
        }
    }
    let id = model.split_once('/').map(|(_, b)| b).unwrap_or(model);
    for x in &kat {
        let m = vstr(x.get("model"));
        let m_id = m.split_once('/').map(|(_, b)| b).unwrap_or(m.as_str());
        if m_id == id {
            return x.clone();
        }
    }
    Map::new()
}

fn bez_klucza(w: &Wpis) -> HashSet<String> {
    let p = plik_models_yml();
    let Ok(tekst) = std::fs::read_to_string(&p) else {
        return HashSet::new();
    };
    let Ok(dane) = serde_yaml::from_str::<serde_yaml::Value>(&tekst) else {
        return HashSet::new();
    };
    let Some(providers) = yaml_get(&dane, "providers") else {
        return HashSet::new();
    };
    let Some(mapa) = providers.as_mapping() else {
        return HashSet::new();
    };
    let mam: HashSet<String> = w.sekrety.iter().map(|(n, _)| n.clone()).collect();
    let mut out = HashSet::new();
    for (k, v) in mapa {
        let Some(nazwa) = yaml_key_str(k) else {
            continue;
        };
        let Some(api_key) = yaml_get(v, "apiKey").and_then(|x| x.as_str()) else {
            continue;
        };
        if !ZMIENNA_ENV_RE.is_match(api_key) || mam.contains(api_key) {
            continue;
        }
        if std::env::var(api_key).ok().is_some_and(|v| !v.is_empty()) {
            continue;
        }
        out.insert(nazwa);
    }
    out
}

// ------------------------------------------------------------------------------------------- state.db i licznik Hermesa

#[derive(Clone, Default)]
struct Zuzycie {
    wejscie: i64,
    wyjscie: i64,
    cache_odczyt: i64,
    cache_zapis: i64,
    koszt: f64,
    znaki: i64,
}

fn state_db_path(home: &Path, profil: &str) -> Option<PathBuf> {
    if !czytnik::znani_agenci(home).ok()?.contains(profil) {
        return None;
    }
    czytnik::plik_state_db(home, profil)
}

fn odcisk_bazy(sciezka: &Path) -> Vec<String> {
    let mut out = vec![odcisk_pliku(Some(sciezka))];
    for sufiks in ["-wal", "-shm"] {
        let p = PathBuf::from(format!("{}{sufiks}", sciezka.to_string_lossy()));
        out.push(odcisk_pliku(Some(p.as_path())));
    }
    out
}

fn zuzycie(home: &Path, profil: &str, sesje: &[String]) -> Zuzycie {
    if sesje.is_empty() {
        return Zuzycie::default();
    }
    let Some(sciezka) = state_db_path(home, profil) else {
        return Zuzycie::default();
    };
    if !sciezka.is_file() {
        return Zuzycie::default();
    }
    let odcisk = odcisk_bazy(&sciezka);
    let klucz = (sciezka.to_string_lossy().into_owned(), sesje.to_vec());
    {
        let g = zablokuj(&PAMIEC_ZUZYCIA);
        if let Some((stary, wynik)) = g.get(&klucz)
            && stary == &odcisk
        {
            return wynik.clone();
        }
    }
    let Ok(conn) = jarvo_fundament::sqlite::otworz_ro(&sciezka, Duration::from_secs(5)) else {
        return Zuzycie::default();
    };
    let placeholders = vec!["?"; sesje.len()].join(", ");
    let sql = format!(
        "SELECT COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0), \
         COALESCE(SUM(cache_read_tokens), 0), COALESCE(SUM(cache_write_tokens), 0), \
         COALESCE(SUM(CASE WHEN actual_cost_usd > 0 THEN actual_cost_usd ELSE estimated_cost_usd END), 0) \
         FROM sessions WHERE id IN ({placeholders})"
    );
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return Zuzycie::default();
    };
    let params = sesje.iter().map(|s| s.as_str());
    let Ok((wejscie, wyjscie, cache_odczyt, cache_zapis, koszt)) = stmt.query_row(params_from_iter(params), |r| {
        Ok((
            r.get::<_, f64>(0).unwrap_or(0.0) as i64,
            r.get::<_, f64>(1).unwrap_or(0.0) as i64,
            r.get::<_, f64>(2).unwrap_or(0.0) as i64,
            r.get::<_, f64>(3).unwrap_or(0.0) as i64,
            r.get::<_, f64>(4).unwrap_or(0.0),
        ))
    }) else {
        return Zuzycie::default();
    };
    let znaki = conn
        .query_row(
            "SELECT COALESCE(SUM(LENGTH(COALESCE(content, '')) + LENGTH(COALESCE(tool_calls, ''))), 0) \
             FROM messages WHERE session_id = ? AND active = 1 AND compacted = 0",
            [sesje.last().map(String::as_str).unwrap_or("")],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0);
    let wynik = Zuzycie {
        wejscie,
        wyjscie,
        cache_odczyt,
        cache_zapis,
        koszt,
        znaki,
    };
    let mut g = zablokuj(&PAMIEC_ZUZYCIA);
    if g.len() > 128 {
        g.clear();
    }
    g.insert(klucz, (odcisk, wynik.clone()));
    wynik
}

/// `Czytnik.zuzycie(profil, sesje)["znaki"]`: rozmiar aktywnych wierszy najnowszej sesji.
pub(crate) fn znaki_rozmowy(home: &Path, profil: &str, sesje: &[String]) -> i64 {
    zuzycie(home, profil, sesje).znaki
}

fn linie_py(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < s.len() {
        let c = s[i..].chars().next().unwrap();
        let clen = c.len_utf8();
        let zlamanie = matches!(
            c,
            '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if zlamanie {
            out.push(&s[start..i]);
            i += clen;
            if c == '\r' && i < s.len() && s[i..].starts_with('\n') {
                i += 1;
            }
            start = i;
        } else {
            i += clen;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

pub(crate) fn prompt_z_logu(home: &Path, profil: &str, sesja: &str) -> i64 {
    if sesja.is_empty() {
        return 0;
    }
    if state_db_path(home, profil).is_none() {
        return 0;
    }
    let sciezka = home.join("profiles").join(profil).join("logs").join("agent.log");
    let Ok(meta) = std::fs::metadata(&sciezka) else {
        return 0;
    };
    let mtime = meta
        .modified()
        .ok()
        .map(|t| match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        })
        .unwrap_or(0);
    let rozmiar = meta.len();
    let klucz = (profil.to_owned(), sesja.to_owned());
    {
        let g = zablokuj(&PAMIEC_PROMPTOW);
        if let Some((stary_mtime, stary_rozmiar, wynik)) = g.get(&klucz)
            && *stary_mtime == mtime
            && *stary_rozmiar == rozmiar
        {
            return *wynik;
        }
    }
    let mut wynik = 0i64;
    if let Ok(mut plik) = std::fs::File::open(&sciezka) {
        let offset = rozmiar.saturating_sub(LOG_PROMPT_OGON);
        if plik.seek(SeekFrom::Start(offset)).is_ok() {
            let mut dane = Vec::new();
            if plik.read_to_end(&mut dane).is_ok() {
                let tekst = String::from_utf8_lossy(&dane);
                let znak = format!("[{sesja}]");
                for w in linie_py(&tekst).iter().rev() {
                    if w.contains(znak.as_str())
                        && w.contains("API call #")
                        && let Some(caps) = LOG_PROMPT_RE.captures(w)
                        && let Some(m) = caps.get(1)
                        && let Ok(n) = m.as_str().parse::<i64>()
                    {
                        wynik = n;
                        break;
                    }
                }
            }
        }
    }
    let mut g = zablokuj(&PAMIEC_PROMPTOW);
    if g.len() > 128 {
        g.clear();
    }
    g.insert(klucz, (mtime, rozmiar, wynik));
    wynik
}

fn opcje_puste() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("wysilek".to_owned(), Value::String(String::new()));
    m.insert("fast".to_owned(), Value::Null);
    m.insert("tryb".to_owned(), Value::String(String::new()));
    m
}

fn opcje_czlonka(
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    wid: &str,
    agent: &str,
) -> Result<Map<String, Value>, BladSqlite> {
    let klucz = format!("opcje:{wid}:{agent}");
    let surowy = db.meta(baza, &klucz, None)?.unwrap_or_default();
    let d = if surowy.is_empty() {
        Map::new()
    } else {
        match serde_json::from_str::<Value>(&surowy) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        }
    };
    let w = vstr(d.get("wysilek"));
    let f = match d.get("fast") {
        Some(Value::Bool(b)) => Value::Bool(*b),
        _ => Value::Null,
    };
    let t = vstr(d.get("tryb"));
    let mut out = Map::new();
    out.insert(
        "wysilek".to_owned(),
        Value::String(if WYSILKI_HERMESA.contains(&w.as_str()) {
            w
        } else {
            String::new()
        }),
    );
    out.insert("fast".to_owned(), f);
    out.insert(
        "tryb".to_owned(),
        Value::String(if TRYBY_WYBOR.contains(&t.as_str()) {
            t
        } else {
            String::new()
        }),
    );
    Ok(out)
}

fn ustaw_opcje_czlonka_sync(
    home: &Path,
    wid: &str,
    agent: &str,
    zmiany: &Map<String, Value>,
) -> Result<Map<String, Value>, BladAkcji> {
    z_baza(home, |db, k| {
        let baza = db.polaczenie();
        let mut d = opcje_czlonka(db, baza, wid, agent)?;
        for (klucz, wartosc) in zmiany {
            d.insert(klucz.clone(), wartosc.clone());
        }
        let mut przefiltrowane = Map::new();
        for (klucz, wartosc) in d {
            if !matches!(&wartosc, Value::Null) && !matches!(&wartosc, Value::String(s) if s.is_empty()) {
                przefiltrowane.insert(klucz, wartosc);
            }
        }
        let d = przefiltrowane;
        let klucz = format!("opcje:{wid}:{agent}");
        if d.is_empty() {
            db.usun_meta(k, &klucz)?;
        } else {
            let json = json_dumps(&Value::Object(d), true, false, None);
            db.ustaw_meta(k, &klucz, &json)?;
        }
        Ok(opcje_czlonka(db, baza, wid, agent)?)
    })
}

fn wybor_czlonka(
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    wid: &str,
    agent: &str,
) -> Result<Option<Map<String, Value>>, BladSqlite> {
    let mut d = db.model_czlonka(baza, wid, agent)?.unwrap_or_default();
    let o = opcje_czlonka(db, baza, wid, agent)?;
    for klucz in ["wysilek", "fast"] {
        if let Some(v) = o.get(klucz)
            && !matches!(v, Value::Null)
            && !matches!(v, Value::String(s) if s.is_empty())
        {
            d.insert(klucz.to_owned(), v.clone());
        }
    }
    if d.is_empty() { Ok(None) } else { Ok(Some(d)) }
}

pub(crate) fn profil_model(home: &Path, agent: &str) -> (String, String) {
    let plik = home.join("profiles").join(agent).join("config.yaml");
    let Ok(tekst) = std::fs::read_to_string(&plik) else {
        return (String::new(), String::new());
    };
    let Ok(dane) = serde_yaml::from_str::<serde_yaml::Value>(&tekst) else {
        return (String::new(), String::new());
    };
    let Some(model) = yaml_get(&dane, "model") else {
        return (String::new(), String::new());
    };
    let provider = system::py_strip(&yaml_str(yaml_get(model, "provider"))).to_lowercase();
    let domyslny = system::py_strip(&yaml_str(yaml_get(model, "default"))).to_owned();
    (provider, domyslny)
}

fn nie_jarvo_tryb() -> Value {
    let mut m = Map::new();
    m.insert("tryb".to_owned(), Value::String("pelny".to_owned()));
    m.insert("wybor".to_owned(), Value::String("auto".to_owned()));
    m.insert("zrodlo".to_owned(), Value::String("auto".to_owned()));
    m.insert("powod_kod".to_owned(), Value::String("nie_jarvo".to_owned()));
    m.insert("powod".to_owned(), Value::String("Pełny Jarvo".to_owned()));
    m.insert("powod_en".to_owned(), Value::String("Full Jarvo".to_owned()));
    m.insert("parametry_mld".to_owned(), Value::Null);
    m.insert("aktywne_mld".to_owned(), Value::Null);
    m.insert("okno".to_owned(), Value::Null);
    m.insert("szacunek".to_owned(), Value::Bool(false));
    m.insert("nieznany_rozmiar".to_owned(), Value::Bool(false));
    m.insert("lokalny".to_owned(), Value::Bool(false));
    Value::Object(m)
}

struct TrybDane {
    wybor: String,
    dost: String,
    model: String,
    mial_provider: bool,
}

fn tryb_dane_sync(
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    home: &Path,
    wid: &str,
    agent: &str,
) -> Result<Option<TrybDane>, BladSqlite> {
    if agent != "jarvo" {
        return Ok(None);
    }
    let model = wybor_czlonka(db, baza, wid, agent)?;
    let o = opcje_czlonka(db, baza, wid, agent)?;
    let wybor = vstr(o.get("tryb"));
    let mut dost = String::new();
    let mut nazwa_m = String::new();
    let mut mial_provider = false;
    if let Some(m) = model.as_ref() {
        let p_raw = vstr(m.get("provider"));
        mial_provider = !p_raw.is_empty();
        let p = system::py_strip(&p_raw).to_lowercase();
        dost = p.strip_prefix("custom:").unwrap_or(p.as_str()).to_owned();
        nazwa_m = system::py_strip(&vstr(m.get("model"))).to_owned();
    }
    if dost.is_empty() || nazwa_m.is_empty() {
        let (p_dost, p_mod) = profil_model(home, agent);
        if dost.is_empty() {
            dost = p_dost.strip_prefix("custom:").unwrap_or(p_dost.as_str()).to_owned();
        }
        if nazwa_m.is_empty() {
            nazwa_m = p_mod;
        }
    }
    Ok(Some(TrybDane {
        wybor,
        dost,
        model: nazwa_m,
        mial_provider,
    }))
}

fn status_potrzebny(stan: &Stan, dane: &TrybDane) -> bool {
    !dane.dost.is_empty()
        && dane.dost != LOKALNY
        && !dane.mial_provider
        && stan.lokalne.ustawienie().get("wlaczony").is_some_and(prawdziwa)
}

async fn tryb_z_danych(stan: &Stan, agent: &str, dane: &TrybDane) -> Value {
    let mut dost = dane.dost.clone();
    let mut model = dane.model.clone();
    if status_potrzebny(stan, dane)
        && let Some(st_d) = status_dostawcy(stan, agent, &dost)
        && matches!(st_d.get("dziala"), Some(Value::Bool(false)))
        && let Some(zast) = stan.lokalne.model_lokalny("").await
        && vstr(zast.get("provider")) == LOKALNY
    {
        let nowy = vstr(zast.get("model"));
        if !nowy.is_empty() {
            model = nowy;
        }
        dost = LOKALNY.to_owned();
    }
    stan.lokalne.tryb_dla(&model, &dost, &dane.wybor).await
}

fn status_dostawcy(stan: &Stan, agent: &str, slug: &str) -> Option<Map<String, Value>> {
    let klucz = format!("{agent}\u{0}{}", bazowy_slug(slug));
    let g = zablokuj(&stan.status_dostawcow);
    g.get(&klucz).cloned().flatten()
}

fn zapisz_status_dostawcy(stan: &Stan, agent: &str, slug: &str, wynik: &Option<Map<String, Value>>) {
    let klucz = format!("{agent}\u{0}{}", bazowy_slug(slug));
    let mut g = zablokuj(&stan.status_dostawcow);
    if g.len() > 128 {
        g.clear();
    }
    g.insert(klucz, wynik.clone());
}

async fn sprawdz_dostawce_z_cache(
    stan: &Stan,
    profil: &str,
    slug: &str,
    zewnetrzny: bool,
    api_url: &str,
    auth_type: &str,
) -> Option<Map<String, Value>> {
    let wynik = sprawdz_dostawce(profil, slug, zewnetrzny, api_url, auth_type, &stan.lokalne).await;
    zapisz_status_dostawcy(stan, profil, slug, &wynik);
    wynik
}

#[derive(Clone, Default)]
struct Uzycie {
    tury: i64,
    wejscie: i64,
    wyjscie: i64,
    razem: i64,
    cache_odczyt: i64,
    cache_zapis: i64,
}

impl Uzycie {
    fn do_map(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("tury".to_owned(), Value::from(self.tury));
        m.insert("wejscie".to_owned(), Value::from(self.wejscie));
        m.insert("wyjscie".to_owned(), Value::from(self.wyjscie));
        m.insert("razem".to_owned(), Value::from(self.razem));
        m.insert("cache_odczyt".to_owned(), Value::from(self.cache_odczyt));
        m.insert("cache_zapis".to_owned(), Value::from(self.cache_zapis));
        m
    }
}

fn uzycie_hermes_sync(
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    wid: &str,
    agent: &str,
) -> Result<Map<String, Value>, BladSqlite> {
    let czl = db.czlonek(baza, wid, agent, "rozmowa")?.unwrap_or_default();
    let tip = czl
        .get("sesja_tip")
        .filter(|v| prawdziwa(v))
        .or_else(|| czl.get("sesja_id").filter(|v| prawdziwa(v)))
        .map(tekst_pythona)
        .filter(|s| !s.is_empty());
    let mut suma = Uzycie::default();
    let mut sesja = Uzycie::default();
    for p in db.przebiegi_watku(baza, wid, false)? {
        let agent_p = vstr(p.get("agent"));
        if agent_p != agent {
            continue;
        }
        let rola = match p.get("rola") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => "rozmowa".to_owned(),
        };
        if rola != "rozmowa" {
            continue;
        }
        let Some(u) = p.get("uzycie").and_then(Value::as_object).filter(|m| !m.is_empty()) else {
            continue;
        };
        let wej = int_or_zero(u.get("input_tokens"));
        let wyj = int_or_zero(u.get("output_tokens"));
        let total = int_or_zero(u.get("total_tokens"));
        let razem = if total != 0 { total } else { wej + wyj };
        let cache_odczyt = int_or_zero(u.get("cache_read_tokens"));
        let cache_zapis = int_or_zero(u.get("cache_write_tokens"));
        let w_tip = tip.is_some() && p.get("sesja_id").and_then(Value::as_str) == tip.as_deref();
        for cel in if w_tip {
            vec![&mut suma, &mut sesja]
        } else {
            vec![&mut suma]
        } {
            cel.tury += 1;
            cel.wejscie += wej;
            cel.wyjscie += wyj;
            cel.razem += razem;
            cel.cache_odczyt += cache_odczyt;
            cel.cache_zapis += cache_zapis;
        }
    }
    let mut out = Map::new();
    out.insert("rozmowa".to_owned(), Value::Object(suma.do_map()));
    out.insert("sesja".to_owned(), Value::Object(sesja.do_map()));
    out.insert("tip".to_owned(), tip.map(Value::String).unwrap_or(Value::Null));
    Ok(out)
}

type WynikZuzyciaHermesa = Result<ParaMap, BladSqlite>;

fn zuzycie_hermes_sync(
    home: &Path,
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    wid: &str,
    agent: &str,
    lekki: bool,
) -> WynikZuzyciaHermesa {
    let aktywny = if lekki { PROFIL_LEKKI } else { agent };
    let rodowod: Vec<String> = db
        .sesje_watku(baza, wid, Some(aktywny), Some("rozmowa"))?
        .iter()
        .map(|s| vstr(s.get("sesja_id")))
        .collect();
    let z = zuzycie(home, aktywny, &rodowod);
    let mut zm = Map::new();
    zm.insert("wejscie".to_owned(), Value::from(z.wejscie));
    zm.insert("wyjscie".to_owned(), Value::from(z.wyjscie));
    zm.insert("cache_odczyt".to_owned(), Value::from(z.cache_odczyt));
    zm.insert("cache_zapis".to_owned(), Value::from(z.cache_zapis));
    zm.insert("koszt".to_owned(), Value::from(z.koszt));
    zm.insert("znaki".to_owned(), Value::from(z.znaki));
    let prompt = rodowod.last().map(|s| prompt_z_logu(home, aktywny, s)).unwrap_or(0);
    zm.insert("prompt".to_owned(), Value::from(prompt));
    if agent == "jarvo" {
        let drugi = if lekki { "jarvo" } else { PROFIL_LEKKI };
        let rodowod_drugi: Vec<String> = db
            .sesje_watku(baza, wid, Some(drugi), Some("rozmowa"))?
            .iter()
            .map(|s| vstr(s.get("sesja_id")))
            .collect();
        if !rodowod_drugi.is_empty() {
            let z2 = zuzycie(home, drugi, &rodowod_drugi);
            zm.insert("wejscie".to_owned(), Value::from(z.wejscie + z2.wejscie));
            zm.insert("wyjscie".to_owned(), Value::from(z.wyjscie + z2.wyjscie));
            zm.insert("cache_odczyt".to_owned(), Value::from(z.cache_odczyt + z2.cache_odczyt));
            zm.insert("cache_zapis".to_owned(), Value::from(z.cache_zapis + z2.cache_zapis));
            let koszt = zaokraglij(z.koszt + z2.koszt, 10);
            zm.insert("koszt".to_owned(), Value::from(koszt));
        }
    }
    let u = uzycie_hermes_sync(db, baza, wid, agent)?;
    let rozmowa = match u.get("rozmowa") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    Ok((zm, rozmowa))
}

fn odczyt_kontekstu_z_configu(dane: &serde_yaml::Value, provider: &str, model: &str) -> i64 {
    let klucz_prov = provider.strip_prefix("custom:").unwrap_or(provider);
    let Some(providers) = yaml_get(dane, "providers") else {
        return 0;
    };
    let Some(wpis) = yaml_get(providers, klucz_prov) else {
        return 0;
    };
    if let Some(models) = yaml_get(wpis, "models") {
        if let Some(mapa) = models.as_mapping() {
            for (k, v) in mapa {
                if yaml_key_str(k).as_deref() == Some(model) {
                    if let Some(n) = yaml_int(yaml_get(v, "context_length"))
                        .or_else(|| yaml_int(yaml_get(v, "context_window")))
                        .filter(|n| *n > 0)
                    {
                        return n;
                    }
                    if let Some(n) = yaml_int(Some(v)).filter(|n| *n > 0) {
                        return n;
                    }
                }
            }
        } else if let Some(lista) = models.as_sequence() {
            for el in lista {
                let id = yaml_str(yaml_get(el, "id"));
                let name = yaml_str(yaml_get(el, "name"));
                if (id == model || name == model)
                    && let Some(n) = yaml_int(yaml_get(el, "context_length"))
                        .or_else(|| yaml_int(yaml_get(el, "context_window")))
                        .filter(|n| *n > 0)
                {
                    return n;
                }
            }
        }
    }
    yaml_int(yaml_get(wpis, "context_length"))
        .or_else(|| yaml_int(yaml_get(wpis, "context_window")))
        .filter(|n| *n > 0)
        .unwrap_or(0)
}

pub(crate) fn okno_modelu(home: &Path, profil: &str, wybrany: Option<&Map<String, Value>>) -> Map<String, Value> {
    let plik = home.join("profiles").join(profil).join("config.yaml");
    let dane = std::fs::read_to_string(&plik)
        .ok()
        .and_then(|t| serde_yaml::from_str::<serde_yaml::Value>(&t).ok());
    let mut model = String::new();
    let mut provider = String::new();
    let mut okno = 0i64;
    if let Some(cfg) = dane.as_ref()
        && let Some(m) = yaml_get(cfg, "model")
    {
        provider = yaml_str(yaml_get(m, "provider"));
        model = yaml_str(yaml_get(m, "default"));
        okno = yaml_int(yaml_get(m, "context_length")).unwrap_or(0);
    }
    if let Some(w) = wybrany {
        let wm = vstr(w.get("model"));
        let wp = vstr(w.get("provider"));
        if !wm.is_empty() && (wm.as_str(), wp.as_str()) != (model.as_str(), provider.as_str()) {
            model = wm;
            provider = wp;
            okno = dane
                .as_ref()
                .map(|cfg| odczyt_kontekstu_z_configu(cfg, &provider, &model))
                .unwrap_or(0);
        }
    }
    if okno == 0
        && let Some(cfg) = dane.as_ref()
    {
        okno = odczyt_kontekstu_z_configu(cfg, &provider, &model);
    }
    let fast_dostepny = model_supports_fast_mode(&model);
    let mut out = Map::new();
    out.insert("model".to_owned(), Value::String(model));
    out.insert("provider".to_owned(), Value::String(provider));
    out.insert("okno".to_owned(), Value::from(okno));
    out.insert("fast_dostepny".to_owned(), Value::Bool(fast_dostepny));
    out
}

fn model_supports_fast_mode(model: &str) -> bool {
    let m = system::py_strip(model).to_lowercase();
    if m.is_empty() {
        return false;
    }
    m.starts_with("gpt-5")
        || m.starts_with("gpt-6")
        || m.starts_with("o3")
        || m.starts_with("o4")
        || m.starts_with("claude-opus")
        || m.starts_with("grok-")
}

async fn pobierz_model_info(agent: &str, model: &str, provider: &str) -> Option<Map<String, Value>> {
    match hermes_wywolaj(
        "model_info",
        json!({"profil": agent, "model": model, "provider": provider}),
    )
    .await
    {
        Ok(Value::Object(m)) => Some(m),
        _ => None,
    }
}

fn zapisz_model_info(stan: &Stan, klucz: KluczOkna, m: &Map<String, Value>) {
    let teraz = monotonic_s();
    let mut g = zablokuj(&stan.okna);
    let wpis = g.entry(klucz).or_insert_with(|| (teraz, Map::new()));
    for k in ["model", "provider", "okno", "fast_dostepny"] {
        if let Some(v) = m.get(k) {
            wpis.1.insert(k.to_owned(), v.clone());
        }
    }
    wpis.0 = teraz;
}

fn pomocnik_dostepny() -> bool {
    std::env::var_os("JARVO_HERMES_PYTHON").is_some_and(|p| !p.is_empty())
}

fn odswiez_model_info_w_tle(stan: &Stan, agent: &str, model: &str, provider: &str, klucz_okna: KluczOkna) {
    if !pomocnik_dostepny() {
        return;
    }
    let id = format!("{agent}\u{0}{model}\u{0}{provider}");
    {
        let mut g = zablokuj(&stan.model_info_trwa);
        if !g.insert(id.clone()) {
            return;
        }
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        zablokuj(&stan.model_info_trwa).remove(&id);
        return;
    };
    let stan2 = stan.clone();
    let agent_own = agent.to_owned();
    let model_own = model.to_owned();
    let provider_own = provider.to_owned();
    handle.spawn(async move {
        if let Some(m) = pobierz_model_info(&agent_own, &model_own, &provider_own).await {
            zapisz_model_info(&stan2, klucz_okna, &m);
        }
        zablokuj(&stan2.model_info_trwa).remove(&id);
    });
}

#[derive(Default)]
struct Podgrzanie {
    modele: Vec<KandydatModelu>,
    dostawcy: Vec<(String, String)>,
}

fn zbierz_do_podgrzania(home: &Path) -> Podgrzanie {
    let mut out = Podgrzanie::default();
    let mut widziane = HashSet::new();
    let mut widziani_dostawcy = HashSet::new();
    let profiles = home.join("profiles");
    if let Ok(entries) = std::fs::read_dir(&profiles) {
        for entry in entries.flatten() {
            let Some(agent) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !hq_agenci::profil_pasuje(&agent) {
                continue;
            }
            let dir = entry.path();
            if !dir.is_dir() || !dir.join("config.yaml").is_file() {
                continue;
            }
            let (provider, model) = profil_model(home, &agent);
            if provider.is_empty() && model.is_empty() {
                continue;
            }
            if widziane.insert((agent.clone(), String::new(), String::new())) {
                out.modele.push((agent.clone(), String::new(), String::new()));
            }
            if agent == "jarvo" {
                let slug = system::py_strip(&provider).to_lowercase();
                let slug = slug.strip_prefix("custom:").unwrap_or(slug.as_str()).to_owned();
                if !slug.is_empty() && widziani_dostawcy.insert((agent.clone(), slug.clone())) {
                    out.dostawcy.push((agent, slug));
                }
            }
        }
    }
    let sciezka = hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref())
        .join("state")
        .join("rozmowy.db");
    if sciezka.is_file()
        && let Ok(conn) = jarvo_fundament::sqlite::otworz_ro(&sciezka, Duration::from_secs(1))
        && let Ok(mut stmt) = conn.prepare("SELECT klucz, wartosc FROM meta WHERE klucz LIKE 'model:%'")
        && let Ok(wiersze) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
    {
        for (klucz, wartosc) in wiersze.flatten() {
            let Some((_, agent)) = klucz.rsplit_once(':') else {
                continue;
            };
            if !hq_agenci::profil_pasuje(agent) {
                continue;
            }
            let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(&wartosc) else {
                continue;
            };
            let model = vstr(mapa.get("model"));
            if model.is_empty() {
                continue;
            }
            let provider = vstr(mapa.get("provider"));
            if widziane.insert((agent.to_owned(), model.clone(), provider.clone())) {
                out.modele.push((agent.to_owned(), model, provider.clone()));
            }
            if agent == "jarvo" {
                let slug = system::py_strip(&provider).to_lowercase();
                let slug = slug.strip_prefix("custom:").unwrap_or(slug.as_str()).to_owned();
                if !slug.is_empty() && widziani_dostawcy.insert((agent.to_owned(), slug.clone())) {
                    out.dostawcy.push((agent.to_owned(), slug));
                }
            }
        }
    }
    out
}

fn przygotuj_cache_startowy(stan: &Stan, dane: &Podgrzanie) {
    let home = stan.rej.home();
    let teraz = monotonic_s();
    let mut wpisy: Vec<(KluczOkna, Map<String, Value>)> = Vec::new();
    for (agent, model, provider) in &dane.modele {
        let klucz = if model.is_empty() {
            (agent.clone(), None, None)
        } else {
            (agent.clone(), Some(model.clone()), Some(provider.clone()))
        };
        let wybrany = if model.is_empty() {
            None
        } else {
            let mut m = Map::new();
            m.insert("model".to_owned(), Value::String(model.clone()));
            m.insert("provider".to_owned(), Value::String(provider.clone()));
            Some(m)
        };
        let mapa = okno_modelu(home, agent, wybrany.as_ref());
        if model.is_empty() {
            let rm = vstr(mapa.get("model"));
            let rp = vstr(mapa.get("provider"));
            if !rm.is_empty() {
                wpisy.push(((agent.clone(), Some(rm), Some(rp)), mapa.clone()));
            }
        }
        wpisy.push((klucz, mapa));
    }
    let mut g = zablokuj(&stan.okna);
    for (klucz, mapa) in wpisy {
        g.entry(klucz).or_insert((teraz, mapa));
    }
}

async fn podgrzej_cache(stan: Stan, dane: Podgrzanie) {
    let Podgrzanie { modele, dostawcy } = dane;
    // Po restarcie rozgrzej również gotową odpowiedź wybieraka. Sama pigułka nie czeka na bramę.
    let stan_opcji = stan.clone();
    tokio::spawn(async move {
        for czekaj_s in [3, 10, 30] {
            tokio::time::sleep(Duration::from_secs(czekaj_s)).await;
            if let Ok((k, _)) = kontekst(&stan_opcji, None, Some("jarvo"), String::new()).await
                && let Some(v) = lista_startu(&stan_opcji, &k).await
                && v["opcje"]["niepelne"] == false
            {
                break;
            }
        }
    });
    if pomocnik_dostepny() {
        for (agent, model, provider) in modele {
            let id = format!("{agent}\u{0}{model}\u{0}{provider}");
            {
                let mut g = zablokuj(&stan.model_info_trwa);
                if !g.insert(id.clone()) {
                    continue;
                }
            }
            if let Some(m) = pobierz_model_info(&agent, &model, &provider).await {
                if model.is_empty() {
                    zapisz_model_info(&stan, (agent.clone(), None, None), &m);
                    let rm = vstr(m.get("model"));
                    let rp = vstr(m.get("provider"));
                    if !rm.is_empty() {
                        zapisz_model_info(&stan, (agent.clone(), Some(rm), Some(rp)), &m);
                    }
                } else {
                    zapisz_model_info(&stan, (agent, Some(model), Some(provider)), &m);
                }
            }
            zablokuj(&stan.model_info_trwa).remove(&id);
        }
    }
    for (agent, slug) in dostawcy {
        if slug.is_empty() || slug == "moa" || slug == LOKALNY {
            continue;
        }
        let _ = sprawdz_dostawce_z_cache(&stan, &agent, &slug, false, "", "").await;
    }
}

fn podgrzej_cache_w_tle(stan: &Stan, dane: Podgrzanie) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let stan2 = stan.clone();
    handle.spawn(async move {
        podgrzej_cache(stan2, dane).await;
    });
}

async fn zapisz_model_profilu(home: &Path, agent: &str, provider: &str, model: &str) -> Result<(), String> {
    let profil = home.join("profiles").join(agent);
    if !profil.join("config.yaml").is_file() && !profil.is_dir() {
        return Err("nie ma takiego profilu".to_owned());
    }
    let agent_own = agent.to_owned();
    let provider_own = provider.to_owned();
    let model_own = model.to_owned();
    let _ = hermes_wywolaj(
        "zapisz_model",
        json!({"profil": agent_own, "dostawca": provider_own, "model": model_own}),
    )
    .await?;
    Ok(())
}

// ------------------------------------------------------------------------------------------- stan i trasy

#[derive(Clone)]
struct Kontekst {
    watek: Option<Map<String, Value>>,
    agent: String,
    nazwa: String,
    zaplecze: &'static str,
    wpis_omp: Option<Wpis>,
    klucz: String,
}

type KluczOkna = (String, Option<String>, Option<String>);
type WartoscOkna = (f64, MapaWartosci);
type OknaMap = HashMap<KluczOkna, WartoscOkna>;
type WLocieWynik = Option<Result<Value, ()>>;
type WLocieNadawca = Arc<watch::Sender<WLocieWynik>>;
type WLocieMap = HashMap<(String, String), WLocieNadawca>;

#[derive(Clone)]
struct Stan {
    rej: Arc<crate::rejestr::Rejestr>,
    lokalne: crate::lokalne::Lokalne,
    plik_lokalnego: Option<PathBuf>,
    okna: Arc<Mutex<OknaMap>>,
    omp_katalogi: Arc<Mutex<HashMap<String, KatalogOmp>>>,
    odswiezone: Arc<Mutex<HashMap<String, f64>>>,
    status_dostawcow: Arc<Mutex<StatusyDostawcow>>,
    model_info_trwa: Arc<Mutex<HashSet<String>>>,
    pomocnik: Arc<Mutex<PamiecPomocnika>>,
    w_locie: Arc<TokioMutex<WLocieMap>>,
}

impl Stan {
    fn nowy(rej: crate::rejestr::Rejestr, lokalne: crate::lokalne::Lokalne) -> Self {
        Stan {
            rej: Arc::new(rej),
            lokalne,
            plik_lokalnego: crate::lokalne::uklad_panelu()
                .map(|u| u.stan.join(jarvo_logika_instalacji::local_ai::PLIK)),
            okna: Arc::new(Mutex::new(HashMap::new())),
            omp_katalogi: Arc::new(Mutex::new(HashMap::new())),
            odswiezone: Arc::new(Mutex::new(HashMap::new())),
            status_dostawcow: Arc::new(Mutex::new(HashMap::new())),
            model_info_trwa: Arc::new(Mutex::new(HashSet::new())),
            pomocnik: Arc::new(Mutex::new(PamiecPomocnika::default())),
            w_locie: Arc::new(TokioMutex::new(HashMap::new())),
        }
    }
}

enum BladAkcji {
    Http(Response),
    Sqlite,
}

type WynikZuzyciaAkcji = Result<ParaMap, BladAkcji>;

impl From<BladSqlite> for BladAkcji {
    fn from(_blad: BladSqlite) -> Self {
        BladAkcji::Sqlite
    }
}

fn blad_z_akcji(blad: BladAkcji) -> Response {
    match blad {
        BladAkcji::Http(r) => r,
        BladAkcji::Sqlite => blad_wewnetrzny(),
    }
}

fn z_baza<T>(
    home: &Path,
    f: impl FnOnce(&Rozmowy<BazaSqlite>, &mut KontekstDb<'_, crate::rozmowy::System>) -> Result<T, BladAkcji>,
) -> Result<T, BladAkcji> {
    let db = crate::rozmowy::baza(home).map_err(|_| BladAkcji::Sqlite)?;
    let mut ot = crate::rozmowy::System;
    let mut przerwanie = || Ok::<(), io::Error>(());
    let mut k = KontekstDb {
        ot: &mut ot,
        przerwanie: &mut przerwanie,
    };
    f(&db, &mut k)
}

async fn w_tle<T: Send + 'static>(f: impl FnOnce() -> Result<T, BladAkcji> + Send + 'static) -> Result<T, BladAkcji> {
    match tokio::task::spawn_blocking(f).await {
        Ok(v) => v,
        Err(_) => Err(BladAkcji::Http(blad_wewnetrzny())),
    }
}

fn agenci_json(home: &Path) -> PathBuf {
    let jarvo_dir = hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    jarvo_dir.join("state").join("agenci.json")
}

fn tryb_e2e() -> bool {
    hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref())
}

fn pary_aliasow(lista: &[Value]) -> Vec<(Vec<String>, String)> {
    let mut pary = Vec::new();
    for a in lista {
        let Some(m) = a.as_object() else {
            continue;
        };
        let nazwa = m
            .get("name")
            .map(|v| if prawdziwa(v) { tekst_pythona(v) } else { String::new() })
            .unwrap_or_default();
        let aliasy: Vec<String> = match m.get("aliasy") {
            Some(Value::Array(arr)) if !arr.is_empty() => arr
                .iter()
                .map(|v| if prawdziwa(v) { tekst_pythona(v) } else { String::new() })
                .collect(),
            _ => vec![
                m.get("handle")
                    .map(|v| if prawdziwa(v) { tekst_pythona(v) } else { String::new() })
                    .unwrap_or_default(),
                m.get("name")
                    .map(|v| if prawdziwa(v) { tekst_pythona(v) } else { String::new() })
                    .unwrap_or_default(),
            ],
        };
        pary.push((aliasy, nazwa));
    }
    pary
}

fn podziel_pierwsze(args: &str) -> (Option<&str>, String) {
    let t = args.trim_start_matches(system::py_isspace);
    if t.is_empty() {
        return (None, String::new());
    }
    match t.find(system::py_isspace) {
        Some(i) => {
            let reszta = t[i..].trim_start_matches(system::py_isspace).to_owned();
            (Some(&t[..i]), reszta)
        }
        None => (Some(t), String::new()),
    }
}

async fn kontekst(
    stan: &Stan,
    wid: Option<&str>,
    agent: Option<&str>,
    args: String,
) -> Result<(Kontekst, String), Response> {
    let home = stan.rej.home().to_path_buf();
    let wid_s = wid.map(str::to_owned);
    let agent_s = agent.map(str::to_owned);
    let args_s = args;
    let wynik = tokio::task::spawn_blocking(move || -> Result<(Kontekst, String), BladAkcji> {
        let db = crate::rozmowy::baza(&home).map_err(|_| BladAkcji::Sqlite)?;
        let baza = db.polaczenie();
        let tryb = tryb_e2e();
        let mut agenci = Agenci::nowy(fleet_file(&home), agenci_json(&home));
        let nazwy = agenci.nazwy_wyswietlane(tryb).unwrap_or_default();
        let mut watek: Option<Map<String, Value>> = None;
        if let Some(wid) = wid_s.as_deref() {
            if !proba::id_watku(wid) {
                return Err(BladAkcji::Http(crate::blad(
                    404,
                    "brak",
                    BRAK_ROZMOWY_PL,
                    BRAK_ROZMOWY_EN,
                )));
            }
            let Some(w) = db.watek_baza(baza, wid).map_err(|_| BladAkcji::Sqlite)? else {
                return Err(BladAkcji::Http(crate::blad(
                    404,
                    "brak",
                    BRAK_ROZMOWY_PL,
                    BRAK_ROZMOWY_EN,
                )));
            };
            watek = Some(w);
        }
        let rozmowca = match watek.as_ref().and_then(|w| w.get("rozmowca")).filter(|v| prawdziwa(v)) {
            Some(v) => {
                let klucz = tekst_pythona(v);
                db.rozmowca(baza, &klucz).map_err(|_| BladAkcji::Sqlite)?
            }
            None => None,
        };
        if let Some(r) = rozmowca.as_ref()
            && vstr(r.get("zaplecze")) == "omp"
        {
            let cel = vstr(r.get("cel"));
            let klucz = vstr(r.get("klucz"));
            let nazwa_r = vstr(r.get("nazwa"));
            let wpisy = hq_omp_sesje::wpisy(&home, None, &BrakZaleznosci).unwrap_or_default();
            let wpis = wpisy
                .into_iter()
                .find(|(k, w)| k == &cel || w.klucz == cel)
                .map(|(_, w)| w);
            return Ok((
                Kontekst {
                    watek,
                    agent: klucz.clone(),
                    nazwa: if nazwa_r.is_empty() { klucz } else { nazwa_r },
                    zaplecze: "omp",
                    wpis_omp: wpis,
                    klucz: String::new(),
                },
                args_s,
            ));
        }
        let mut args_out = args_s;
        let cel = if let Some(r) = rozmowca.as_ref() {
            vstr(r.get("cel"))
        } else {
            let mut cel = String::new();
            if let Some(a) = agent_s.as_deref().filter(|a| !a.is_empty())
                && matches!(agenci.agent(&Value::String(a.to_owned()), tryb), Ok(Some(_)))
            {
                cel = a.to_owned();
            }
            if cel.is_empty() {
                cel = watek
                    .as_ref()
                    .and_then(|w| w.get("koordynator"))
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "jarvo".to_owned());
            }
            let (pierwsze, reszta) = podziel_pierwsze(&args_out);
            if let Some(p) = pierwsze
                && let Some(uchwyt) = p.strip_prefix('@')
            {
                let lista = agenci.lista(tryb).unwrap_or_default();
                let mapa: HashMap<String, String> =
                    hq_wzmianki::mapa_aliasow(&pary_aliasow(&lista)).into_iter().collect();
                let Some(znany) = mapa.get(&hq_wzmianki::zloz(uchwyt)).cloned() else {
                    return Err(BladAkcji::Http(crate::blad(
                        422,
                        "nieznany_agent",
                        "Nie ma takiego agenta.",
                        "No such agent.",
                    )));
                };
                cel = znany;
                args_out = reszta;
            }
            cel
        };
        if !matches!(agenci.agent(&Value::String(cel.clone()), tryb), Ok(Some(_))) {
            return Err(BladAkcji::Http(crate::blad(
                409,
                "nieznany_agent",
                "Agent tej rozmowy nie jest już dostępny.",
                "This conversation's agent is no longer available.",
            )));
        }
        let nazwa = nazwy.get(&cel).map(tekst_pythona).unwrap_or_else(|| cel.clone());
        Ok((
            Kontekst {
                watek,
                agent: cel,
                nazwa,
                zaplecze: "hermes",
                wpis_omp: None,
                klucz: String::new(),
            },
            args_out,
        ))
    })
    .await;
    match wynik {
        Ok(v) => v.map_err(blad_z_akcji),
        Err(_) => Err(blad_wewnetrzny()),
    }
}

async fn hermes_rejestr(stan: &Stan, profil: &str) -> Vec<Map<String, Value>> {
    let Some(Value::Array(items)) = wynik_pomocnika(stan, RodzajPomocnika::Rejestr, "rejestr", profil, json!({})).await
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let Some(m) = item.as_object() else {
            continue;
        };
        if prawda(m.get("cli_only")) {
            continue;
        }
        let aliasy = match m.get("aliasy") {
            Some(Value::Array(a)) => Value::Array(a.iter().map(|x| Value::String(tekst_pythona(x))).collect()),
            _ => Value::Array(Vec::new()),
        };
        let mut w = Map::new();
        w.insert("nazwa".to_owned(), Value::String(vstr(m.get("nazwa"))));
        w.insert("aliasy".to_owned(), aliasy);
        w.insert("opis_en".to_owned(), Value::String(vstr(m.get("opis_en"))));
        w.insert("argumenty".to_owned(), Value::String(vstr(m.get("argumenty"))));
        out.push(w);
    }
    out
}

async fn katalog(
    stan: &Stan,
    zaplecze: &str,
    rejestr: Option<Vec<Map<String, Value>>>,
    omp: Vec<Map<String, Value>>,
    profil: &str,
) -> Vec<Map<String, Value>> {
    let mut dzialaja = Vec::new();
    let mut nie = Vec::new();
    for d in &PANEL {
        let powod = d
            .powody
            .iter()
            .find(|(z, _, _)| *z == zaplecze)
            .map(|(_, pl, en)| (*pl, *en))
            .unwrap_or(("", ""));
        let dziala = d.zaplecza.contains(&zaplecze);
        let mut w = Map::new();
        w.insert("nazwa".to_owned(), Value::String(d.nazwa.to_owned()));
        w.insert(
            "aliasy".to_owned(),
            Value::Array(d.aliasy.iter().map(|a| Value::String((*a).to_owned())).collect()),
        );
        w.insert("opis".to_owned(), Value::String(d.opis.to_owned()));
        w.insert("opis_en".to_owned(), Value::String(d.opis_en.to_owned()));
        w.insert("panel".to_owned(), Value::Bool(true));
        w.insert("argumenty".to_owned(), Value::String(d.argumenty.to_owned()));
        w.insert("dziala".to_owned(), Value::Bool(dziala));
        w.insert("powod".to_owned(), Value::String(powod.0.to_owned()));
        w.insert("powod_en".to_owned(), Value::String(powod.1.to_owned()));
        if dziala {
            dzialaja.push(w);
        } else {
            nie.push(w);
        }
    }
    if zaplecze == "omp" {
        for c in omp {
            let nazwa = vstr(c.get("nazwa"));
            if !nazwa.is_empty() && panel_def(&nazwa).is_none() {
                let opis = vstr(c.get("opis"));
                let mut w = Map::new();
                w.insert("nazwa".to_owned(), Value::String(nazwa));
                w.insert("aliasy".to_owned(), Value::Array(Vec::new()));
                w.insert("opis".to_owned(), Value::String(opis.clone()));
                w.insert("opis_en".to_owned(), Value::String(opis));
                w.insert("panel".to_owned(), Value::Bool(false));
                w.insert("argumenty".to_owned(), Value::String(String::new()));
                w.insert("dziala".to_owned(), Value::Bool(true));
                w.insert("powod".to_owned(), Value::String(String::new()));
                w.insert("powod_en".to_owned(), Value::String(String::new()));
                dzialaja.push(w);
            }
        }
    }
    if zaplecze == "hermes" {
        let lista = match rejestr {
            Some(r) => r,
            None => hermes_rejestr(stan, profil).await,
        };
        let mut znane: HashSet<String> = HashSet::new();
        for d in &PANEL {
            znane.insert(d.nazwa.to_owned());
            for a in d.aliasy {
                znane.insert((*a).to_owned());
            }
        }
        for c in lista {
            let nazwa = vstr(c.get("nazwa"));
            if znane.contains(&nazwa) {
                continue;
            }
            znane.insert(nazwa.clone());
            let aliasy = match c.get("aliasy") {
                Some(Value::Array(a)) => Value::Array(a.clone()),
                _ => Value::Array(Vec::new()),
            };
            let opis = vstr(c.get("opis_en"));
            let mut w = Map::new();
            w.insert("nazwa".to_owned(), Value::String(nazwa));
            w.insert("aliasy".to_owned(), aliasy);
            w.insert("opis".to_owned(), Value::String(opis.clone()));
            w.insert("opis_en".to_owned(), Value::String(opis));
            w.insert("argumenty".to_owned(), Value::String(vstr(c.get("argumenty"))));
            w.insert("dziala".to_owned(), Value::Bool(false));
            w.insert("panel".to_owned(), Value::Bool(false));
            w.insert("powod".to_owned(), Value::String(INNE_HERMES.0.to_owned()));
            w.insert("powod_en".to_owned(), Value::String(INNE_HERMES.1.to_owned()));
            nie.push(w);
        }
    }
    dzialaja.extend(nie);
    dzialaja
}

async fn komendy_omp(k: &Kontekst) -> Vec<Map<String, Value>> {
    if k.zaplecze != "omp" {
        return Vec::new();
    }
    let Some(w) = k.wpis_omp.clone().filter(|w| w.blad.is_empty()) else {
        return Vec::new();
    };
    let wynik = tokio::task::spawn_blocking(move || hq_omp_sesje::komendy_omp(&w))
        .await
        .unwrap_or_default();
    wynik
        .into_iter()
        .filter_map(|v| match v {
            Value::Object(m) if prawda(m.get("nazwa")) => Some(m),
            _ => None,
        })
        .collect()
}

// ------------------------------------------------------------------------------------------- licznik i /context

fn licznik_zero() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("model".to_owned(), Value::String(String::new()));
    m.insert("kontekst".to_owned(), Value::from(0));
    m.insert("okno".to_owned(), Value::from(0));
    m.insert("procent".to_owned(), Value::from(0.0));
    m.insert("wejscie".to_owned(), Value::from(0));
    m.insert("wyjscie".to_owned(), Value::from(0));
    m.insert("cache_odczyt".to_owned(), Value::from(0));
    m.insert("cache_zapis".to_owned(), Value::from(0));
    m.insert("koszt".to_owned(), Value::from(0.0));
    m.insert("koszt_dzis".to_owned(), Value::from(0.0));
    m.insert("czas".to_owned(), Value::from(0.0));
    m
}

fn zuzycie_zero_map() -> Map<String, Value> {
    let mut m = Map::new();
    for klucz in ["wejscie", "wyjscie", "cache_odczyt", "cache_zapis", "znaki", "prompt"] {
        m.insert(klucz.to_owned(), Value::from(0));
    }
    m.insert("koszt".to_owned(), Value::from(0.0));
    m
}

async fn licznik_omp(stan: &Stan, k: &Kontekst) -> Map<String, Value> {
    let wpis = k.wpis_omp.clone().filter(|w| w.blad.is_empty());
    let d = match wpis.clone() {
        Some(w) => tokio::task::spawn_blocking(move || hq_omp_sesje::licznik(&w, &BrakZaleznosci))
            .await
            .unwrap_or_else(|_| Value::Object(Map::new())),
        None => Value::Object(Map::new()),
    };
    let d_obj = d.as_object();
    let zero = licznik_zero();
    let mut out = Map::new();
    for (klucz, domyslna) in &zero {
        let wartosc = d_obj
            .and_then(|m| m.get(klucz))
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| domyslna.clone());
        out.insert(klucz.clone(), wartosc);
    }
    if let Some(w) = wpis.as_ref() {
        let w_own = w.clone();
        let z_licznika = d.clone();
        let model = tokio::task::spawn_blocking(move || hq_omp_sesje::model_rozmowy(&w_own, || z_licznika))
            .await
            .unwrap_or_default();
        if !model.is_empty() && vstr(out.get("model")) != model {
            out.insert("model".to_owned(), Value::String(model));
            out.insert("okno".to_owned(), Value::from(0));
        }
    }
    if !prawda(out.get("okno")) && prawda(out.get("model")) {
        let model = vstr(out.get("model"));
        let m = model_omp(stan, &model, k.wpis_omp.as_ref());
        let okno = int_or_zero(m.get("okno"));
        out.insert("okno".to_owned(), Value::from(okno));
        let kontekst = int_or_zero(out.get("kontekst"));
        let procent = if okno != 0 {
            zaokraglij(100.0 * kontekst as f64 / okno as f64, 1)
        } else {
            0.0
        };
        out.insert("procent".to_owned(), Value::from(procent));
    }
    let wysilek = d_obj.map(|m| vstr(m.get("myslenie"))).unwrap_or_default();
    let fast = match d_obj.and_then(|m| m.get("fast")) {
        Some(Value::Bool(b)) => Value::Bool(*b),
        _ => Value::Null,
    };
    let kompresja = match d_obj.and_then(|m| m.get("kompresja")) {
        Some(Value::Object(m)) => Value::Object(m.clone()),
        _ => Value::Null,
    };
    let model = vstr(out.get("model"));
    let dostawca = model.split_once('/').map(|(a, _)| a.to_owned()).unwrap_or_default();
    out.insert("wysilek".to_owned(), Value::String(wysilek));
    out.insert("fast".to_owned(), fast);
    out.insert("fast_dostepny".to_owned(), Value::Bool(true));
    out.insert("zaplecze".to_owned(), Value::String("omp".to_owned()));
    out.insert("szacunek".to_owned(), Value::Bool(false));
    out.insert("dostawca".to_owned(), Value::String(dostawca));
    out.insert("kompresja".to_owned(), kompresja);
    out
}

struct SnapHermes {
    wybrany: Option<Map<String, Value>>,
    tryb_dane: Option<TrybDane>,
    o: Map<String, Value>,
}

async fn licznik(stan: &Stan, k: &Kontekst) -> Map<String, Value> {
    if k.zaplecze == "omp" {
        return licznik_omp(stan, k).await;
    }
    let home = stan.rej.home().to_path_buf();
    let wid = k
        .watek
        .as_ref()
        .and_then(|w| w.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let agent = k.agent.clone();
    let wid_own = wid.clone();
    let snap = match w_tle(move || -> Result<SnapHermes, BladAkcji> {
        if let Some(wid) = wid_own.as_deref() {
            z_baza(&home, |db, _k| -> Result<SnapHermes, BladAkcji> {
                let baza = db.polaczenie();
                let wybrany = db.model_czlonka(baza, wid, &agent)?;
                let tryb_dane = if agent == "jarvo" {
                    tryb_dane_sync(db, baza, &home, wid, &agent)?
                } else {
                    None
                };
                let o = opcje_czlonka(db, baza, wid, &agent)?;
                Ok(SnapHermes { wybrany, tryb_dane, o })
            })
        } else {
            Ok(SnapHermes {
                wybrany: None,
                tryb_dane: None,
                o: opcje_puste(),
            })
        }
    })
    .await
    {
        Ok(v) => v,
        Err(_) => SnapHermes {
            wybrany: None,
            tryb_dane: None,
            o: opcje_puste(),
        },
    };
    let tryb_info = match snap.tryb_dane.as_ref() {
        Some(d) => Some(tryb_z_danych(stan, &k.agent, d).await),
        None => None,
    };
    let lekki = tryb_info
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|m| m.get("tryb"))
        .and_then(Value::as_str)
        == Some("lekki");
    let (z, u) = match wid.as_deref() {
        Some(wid) => {
            let home2 = stan.rej.home().to_path_buf();
            let wid2 = wid.to_owned();
            let agent2 = k.agent.clone();
            w_tle(move || {
                z_baza(&home2, |db, _k| -> WynikZuzyciaAkcji {
                    Ok(zuzycie_hermes_sync(&home2, db, db.polaczenie(), &wid2, &agent2, lekki)?)
                })
            })
            .await
            .unwrap_or_else(|_| (zuzycie_zero_map(), Map::new()))
        }
        None => (zuzycie_zero_map(), Map::new()),
    };
    let model_wybrany = snap.wybrany.as_ref().map(|m| vstr(m.get("model")));
    let provider_wybrany = snap.wybrany.as_ref().map(|m| vstr(m.get("provider")));
    let klucz_okna = (k.agent.clone(), model_wybrany.clone(), provider_wybrany);
    let teraz = monotonic_s();
    let trzeba_okna = {
        let g = zablokuj(&stan.okna);
        !matches!(g.get(&klucz_okna), Some((t, _)) if teraz - *t <= OKNO_PAMIEC_S)
    };
    let okno_mapa = if trzeba_okna {
        let home2 = stan.rej.home().to_path_buf();
        let agent2 = k.agent.clone();
        let wybrany2 = snap.wybrany.clone();
        let mut m = tokio::task::spawn_blocking(move || okno_modelu(&home2, &agent2, wybrany2.as_ref()))
            .await
            .unwrap_or_else(|_| Map::new());
        if m.is_empty() {
            let mut fallback = Map::new();
            fallback.insert(
                "model".to_owned(),
                Value::String(model_wybrany.clone().unwrap_or_default()),
            );
            fallback.insert("okno".to_owned(), Value::from(0));
            m = fallback;
        }
        let mut g = zablokuj(&stan.okna);
        g.insert(klucz_okna.clone(), (teraz, m.clone()));
        m
    } else {
        let g = zablokuj(&stan.okna);
        g.get(&klucz_okna).map(|(_, m)| m.clone()).unwrap_or_default()
    };
    let model = vstr(okno_mapa.get("model"));
    let provider = vstr(okno_mapa.get("provider"));
    let mut okno = int_or_zero(okno_mapa.get("okno"));
    let fast_dostepny = prawda(okno_mapa.get("fast_dostepny"));
    if let Some(uruchomione) = tryb_info
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|m| m.get("okno_uruchomione"))
        .and_then(|v| match v {
            Value::Number(n) => n.as_i64().filter(|x| *x > 0),
            _ => None,
        })
    {
        okno = uruchomione;
    }
    let prawdziwy = int_or_zero(z.get("prompt"));
    let kontekst = if prawdziwy != 0 {
        prawdziwy
    } else {
        (int_or_zero(z.get("znaki")) + 3) / 4
    };
    let procent = if okno != 0 {
        zaokraglij(100.0 * kontekst as f64 / okno as f64, 1)
    } else {
        0.0
    };
    let wysilek = vstr(snap.o.get("wysilek"));
    let fast = snap.o.get("fast").cloned().unwrap_or(Value::Null);
    let mut out = licznik_zero();
    out.insert("model".to_owned(), Value::String(model));
    out.insert("kontekst".to_owned(), Value::from(kontekst));
    out.insert("okno".to_owned(), Value::from(okno));
    out.insert("procent".to_owned(), Value::from(procent));
    for pole in ["wejscie", "wyjscie", "cache_odczyt", "cache_zapis"] {
        let wartosc = int_or_zero(z.get(pole)).max(int_or_zero(u.get(pole)));
        out.insert(pole.to_owned(), Value::from(wartosc));
    }
    out.insert("koszt".to_owned(), Value::from(float_or_zero(z.get("koszt"))));
    out.insert("czas".to_owned(), Value::from(czas_systemowy()));
    out.insert("zaplecze".to_owned(), Value::String("hermes".to_owned()));
    out.insert("szacunek".to_owned(), Value::Bool(prawdziwy == 0));
    out.insert("wysilek".to_owned(), Value::String(wysilek));
    out.insert("fast".to_owned(), fast);
    out.insert("fast_dostepny".to_owned(), Value::Bool(fast_dostepny));
    out.insert("dostawca".to_owned(), Value::String(provider));
    out.insert("tryb".to_owned(), tryb_info.unwrap_or(Value::Null));
    out
}

async fn context(stan: &Stan, k: &Kontekst) -> Result<Wynik, Response> {
    if k.watek.is_none() {
        return Ok(Wynik::blad(
            "Kontekst liczę dla rozmowy: otwórz rozmowę.",
            "Context is counted per conversation: open one.",
        ));
    }
    let d = licznik(stan, k).await;
    let szacunek = prawda(d.get("szacunek"));
    let ok_ = if szacunek { "≈ " } else { "" };
    let okno = int_or_zero(d.get("okno"));
    let procent = float_or_zero(d.get("procent"));
    let okno_pl = if okno != 0 {
        format!(" z {} ({:.0}%)", liczba_i(okno), procent)
    } else {
        String::new()
    };
    let okno_en = if okno != 0 {
        format!(" of {} ({:.0}%)", liczba_i(okno), procent)
    } else {
        String::new()
    };
    let koszt = float_or_zero(d.get("koszt"));
    let koszt_pl = if koszt != 0.0 {
        format!(" · koszt ${koszt:.2}")
    } else {
        String::new()
    };
    let koszt_en = koszt_pl.replace("koszt", "cost");
    let model = vstr(d.get("model"));
    let model_kod = kod(if model.is_empty() { "?" } else { model.as_str() });
    let kontekst = int_or_zero(d.get("kontekst"));
    let wejscie = int_or_zero(d.get("wejscie"));
    let wyjscie = int_or_zero(d.get("wyjscie"));
    let cache_odczyt = int_or_zero(d.get("cache_odczyt"));
    let cache_zapis = int_or_zero(d.get("cache_zapis"));
    let mut w = Wynik::nowy().linia(
        &format!("**{}** · {model_kod}", k.nazwa),
        &format!("**{}** · {model_kod}", k.nazwa),
    );
    w.dodaj(
        &format!("- Kontekst: {ok_}{} tokenów{okno_pl}", liczba_i(kontekst)),
        &format!("- Context: {ok_}{} tokens{okno_en}", liczba_i(kontekst)),
    );
    w.dodaj(
        &format!(
            "- Wejście {} · wyjście {} · cache {} odczyt, {} zapis{koszt_pl}",
            liczba_i(wejscie),
            liczba_i(wyjscie),
            liczba_i(cache_odczyt),
            liczba_i(cache_zapis)
        ),
        &format!(
            "- Input {} · output {} · cache {} read, {} write{koszt_en}",
            liczba_i(wejscie),
            liczba_i(wyjscie),
            liczba_i(cache_odczyt),
            liczba_i(cache_zapis)
        ),
    );
    if szacunek {
        w.dodaj(
            "Kontekst Hermesa to szacunek z treści sesji (bez promptu systemowego i narzędzi).",
            "The Hermes context is an estimate from the session content (without the system prompt and tools).",
        );
    }
    Ok(w)
}

fn poziomy(stan: &Stan, k: &Kontekst, model: &str) -> Vec<String> {
    if k.zaplecze == "omp" {
        let m: Vec<String> = match model_omp(stan, model, k.wpis_omp.as_ref()).get("myslenie") {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|x| x.as_str())
                .filter(|x| hq_omp_sesje::MYSLENIE.contains(x))
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        };
        if m.is_empty() {
            return hq_omp_sesje::MYSLENIE.iter().map(|x| (*x).to_owned()).collect();
        }
        let mut out = vec!["off".to_owned()];
        out.extend(m.into_iter().filter(|x| x.as_str() != "off"));
        return out;
    }
    WYSILKI_HERMESA.iter().map(|x| (*x).to_owned()).collect()
}

async fn ustaw_opcje(stan: &Stan, k: &Kontekst, zmiany: Map<String, Value>) -> Result<String, Response> {
    if k.zaplecze == "omp" {
        let Some(w) = k.wpis_omp.clone().filter(|w| w.blad.is_empty()) else {
            return Err(blad_wewnetrzny());
        };
        let mut nowe = Map::new();
        for (klucz, wartosc) in zmiany {
            let k2 = if klucz == "wysilek" {
                "myslenie".to_owned()
            } else {
                klucz
            };
            nowe.insert(k2, wartosc);
        }
        let wynik = tokio::task::spawn_blocking(move || {
            hq_omp_sesje::ustaw_opcje_skrzynki(&w, &Value::Object(nowe), &BrakZaleznosci)
        })
        .await
        .ok()
        .and_then(Result::ok);
        if wynik.is_none() {
            return Err(blad_wewnetrzny());
        }
        return Ok("od następnej tury skrzynki (terminal zostaje przy swoim)".to_owned());
    }
    let Some(wid) = k
        .watek
        .as_ref()
        .and_then(|w| w.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Err(blad_wewnetrzny());
    };
    let agent = k.agent.clone();
    let home = stan.rej.home().to_path_buf();
    let wynik = w_tle(move || ustaw_opcje_czlonka_sync(&home, &wid, &agent, &zmiany)).await;
    match wynik {
        Ok(_) => Ok("od następnej wiadomości".to_owned()),
        Err(e) => Err(blad_z_akcji(e)),
    }
}

fn bez_opcji(k: &Kontekst) -> Option<Wynik> {
    if k.watek.is_none() {
        return Some(Wynik::blad(
            "To ustawia się w rozmowie: otwórz rozmowę.",
            "This is set inside a conversation: open one.",
        ));
    }
    if k.zaplecze == "omp" && !matches!(k.wpis_omp.as_ref(), Some(w) if w.blad.is_empty()) {
        return Some(Wynik::blad(
            "Sesja omp tej rozmowy jest niedostępna.",
            "This conversation's omp session is unavailable.",
        ));
    }
    None
}

async fn effort(stan: &Stan, k: &Kontekst, args: &str) -> Result<Wynik, Response> {
    if let Some(b) = bez_opcji(k) {
        return Ok(b);
    }
    let d = licznik(stan, k).await;
    let model = vstr(d.get("model"));
    let poziomy_l = poziomy(stan, k, &model);
    let a = system::py_strip(args).to_lowercase();
    let lista = poziomy_l.iter().map(|p| kod(p)).collect::<Vec<_>>().join(", ");
    if a.is_empty() {
        let wys = vstr(d.get("wysilek"));
        let wys_pl = if wys.is_empty() { "domyślny" } else { wys.as_str() };
        let wys_en = if wys.is_empty() { "default" } else { wys.as_str() };
        return Ok(Wynik::nowy().linia(
            &format!(
                "Wysiłek myślenia ({}): **{wys_pl}**. Poziomy: {lista}; {} wraca do ustawienia agenta.",
                k.nazwa,
                kod("/effort domyslny")
            ),
            &format!(
                "Thinking effort ({}): **{wys_en}**. Levels: {lista}; {} returns to the agent's setting.",
                k.nazwa,
                kod("/effort default")
            ),
        ));
    }
    let nowy = if matches!(a.as_str(), "domyslny" | "domyślny" | "default" | "reset") {
        String::new()
    } else if poziomy_l.contains(&a) {
        a.clone()
    } else {
        let model_nazwa = if model.is_empty() {
            k.nazwa.clone()
        } else {
            model.clone()
        };
        return Ok(Wynik::blad(
            &format!(
                "Nie ma poziomu {} dla {}. Poziomy: {lista}.",
                kod(&a),
                kod(&model_nazwa)
            ),
            &format!("No level {} for {}. Levels: {lista}.", kod(&a), kod(&model_nazwa)),
        ));
    };
    let mut zmiany = Map::new();
    zmiany.insert("wysilek".to_owned(), Value::String(nowy.clone()));
    let gdy = ustaw_opcje(stan, k, zmiany).await?;
    let nowy_pl = if nowy.is_empty() { "domyślny" } else { nowy.as_str() };
    let nowy_en = if nowy.is_empty() { "default" } else { nowy.as_str() };
    Ok(Wynik::nowy().linia(
        &format!("Wysiłek myślenia: **{nowy_pl}**, działa {gdy}."),
        &format!("Thinking effort: **{nowy_en}**, applies from the next turn."),
    ))
}

async fn fast(stan: &Stan, k: &Kontekst, args: &str) -> Result<Wynik, Response> {
    if let Some(b) = bez_opcji(k) {
        return Ok(b);
    }
    let d = licznik(stan, k).await;
    let a = system::py_strip(args).to_lowercase();
    let fast_teraz = prawda(d.get("fast"));
    if a == "status" || a == "?" {
        let stan_pl = if fast_teraz { "włączony" } else { "wyłączony" };
        let stan_en = if fast_teraz { "on" } else { "off" };
        return Ok(Wynik::nowy().linia(
            &format!("Tryb szybki: **{stan_pl}**."),
            &format!("Fast mode: **{stan_en}**."),
        ));
    }
    let nowy: Option<bool> = if matches!(a.as_str(), "" | "toggle" | "przelacz" | "przełącz") {
        Some(!fast_teraz)
    } else if matches!(a.as_str(), "on" | "wl" | "wł" | "tak" | "fast" | "1") {
        Some(true)
    } else if matches!(a.as_str(), "off" | "wyl" | "wył" | "nie" | "normal" | "0") {
        Some(false)
    } else if matches!(a.as_str(), "domyslny" | "domyślny" | "default" | "reset") {
        None
    } else {
        return Ok(Wynik::blad(
            &format!("Składnia: {}.", kod("/fast [on|off|domyslny]")),
            &format!("Syntax: {}.", kod("/fast [on|off|default]")),
        ));
    };
    if nowy == Some(true) && !prawda(d.get("fast_dostepny")) {
        let model = vstr(d.get("model"));
        let model_k = kod(if model.is_empty() { "?" } else { model.as_str() });
        return Ok(Wynik::blad(
            &format!(
                "Model {model_k} nie ma trybu szybkiego w Hermesie (Anthropic Opus, modele OpenAI i xAI u bezpośredniego dostawcy)."
            ),
            &format!(
                "Model {model_k} has no fast mode in Hermes (Anthropic Opus, OpenAI and xAI models at the direct provider)."
            ),
        ));
    }
    let mut zmiany = Map::new();
    zmiany.insert("fast".to_owned(), nowy.map(Value::Bool).unwrap_or(Value::Null));
    let gdy = ustaw_opcje(stan, k, zmiany).await?;
    let stan_pl = if nowy.is_none() {
        "domyślny"
    } else if nowy == Some(true) {
        "włączony"
    } else {
        "wyłączony"
    };
    let stan_en = if nowy.is_none() {
        "default"
    } else if nowy == Some(true) {
        "on"
    } else {
        "off"
    };
    Ok(Wynik::nowy().linia(
        &format!("Tryb szybki: **{stan_pl}**, działa {gdy}."),
        &format!("Fast mode: **{stan_en}**, applies from the next turn."),
    ))
}

async fn tryb_watku_async(stan: &Stan, wid: &str, agent: &str) -> Result<Value, Response> {
    let home = stan.rej.home().to_path_buf();
    let wid_own = wid.to_owned();
    let agent_own = agent.to_owned();
    let wynik = w_tle(move || {
        z_baza(&home, |db, _k| -> Result<Option<TrybDane>, BladAkcji> {
            Ok(tryb_dane_sync(db, db.polaczenie(), &home, &wid_own, &agent_own)?)
        })
    })
    .await;
    match wynik {
        Ok(Some(dane)) => {
            if status_potrzebny(stan, &dane) {
                let _ = sprawdz_dostawce_z_cache(stan, agent, &dane.dost, false, "", "").await;
            }
            Ok(tryb_z_danych(stan, agent, &dane).await)
        }
        Ok(None) => Ok(nie_jarvo_tryb()),
        Err(e) => Err(blad_z_akcji(e)),
    }
}

async fn tryb_cmd(stan: &Stan, k: &Kontekst, args: &str) -> Result<Wynik, Response> {
    if let Some(b) = bez_opcji(k) {
        return Ok(b);
    }
    if k.agent != "jarvo" {
        return Ok(Wynik::blad(
            "Tryb lekki dotyczy tylko rozmowy z Jarvem (specjaliści zawsze pracują w trybie pełnym).",
            "Light mode applies only to conversations with Jarvo (specialists always run in full mode).",
        ));
    }
    let wid = k
        .watek
        .as_ref()
        .and_then(|w| w.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let a = system::py_strip(args).to_lowercase();
    if matches!(a.as_str(), "" | "status" | "?") {
        let inf = tryb_watku_async(stan, &wid, &k.agent).await?;
        let pl = {
            let x = vstr(inf.get("powod"));
            if x.is_empty() { "Pełny Jarvo".to_owned() } else { x }
        };
        let en = {
            let x = vstr(inf.get("powod_en"));
            if x.is_empty() { "Full Jarvo".to_owned() } else { x }
        };
        return Ok(Wynik::nowy().linia(
            &format!(
                "{pl}. Zmień: {}, {} albo {}.",
                kod("/tryb lekki"),
                kod("/tryb pelny"),
                kod("/tryb auto")
            ),
            &format!(
                "{en}. Change: {}, {} or {}.",
                kod("/tryb lekki"),
                kod("/tryb pelny"),
                kod("/tryb auto")
            ),
        ));
    }
    let nowy = if matches!(a.as_str(), "lekki" | "light") {
        "lekki"
    } else if matches!(a.as_str(), "pelny" | "pełny" | "full") {
        "pelny"
    } else if matches!(a.as_str(), "auto" | "domyslny" | "domyślny" | "default" | "reset") {
        ""
    } else {
        return Ok(Wynik::blad(
            &format!("Składnia: {}.", kod("/tryb [lekki|pelny|auto]")),
            &format!("Syntax: {}.", kod("/tryb [lekki|pelny|auto]")),
        ));
    };
    let mut zmiany = Map::new();
    zmiany.insert("tryb".to_owned(), Value::String(nowy.to_owned()));
    ustaw_opcje(stan, k, zmiany).await?;
    let inf = tryb_watku_async(stan, &wid, &k.agent).await?;
    if !nowy.is_empty() && matches!(inf.get("lokalny"), Some(Value::Bool(false))) {
        let tryb_pl = if nowy == "lekki" { "tryb lekki" } else { "pełny Jarvo" };
        let tryb_en = if nowy == "lekki" { "light mode" } else { "full Jarvo" };
        return Ok(Wynik::nowy().linia(
            &format!(
                "Zapisane: {tryb_pl} zadziała przy modelu lokalnym. Model w chmurze zawsze pracuje jako pełny Jarvo."
            ),
            &format!("Saved: {tryb_en} applies to a local model. A cloud model always runs as full Jarvo."),
        ));
    }
    if nowy == "lekki" {
        return Ok(Wynik::nowy().linia(
            "Tryb lekki włączony od następnej wiadomości: krótka instrukcja, bez narzędzi floty. Mały model widzi tylko tekst rozmowy (bez wyników narzędzi z trybu pełnego).",
            "Light mode enabled from the next message: short prompt, no fleet tools. The local model only sees conversation text (without tool outputs from full mode).",
        ));
    }
    if nowy == "pelny" {
        return Ok(Wynik::nowy().linia(
            "Pełny Jarvo włączony od następnej wiadomości.",
            "Full Jarvo enabled from the next message.",
        ));
    }
    let pl = {
        let x = vstr(inf.get("powod"));
        if x.is_empty() { "Pełny Jarvo".to_owned() } else { x }
    };
    let en = {
        let x = vstr(inf.get("powod_en"));
        if x.is_empty() { "Full Jarvo".to_owned() } else { x }
    };
    Ok(Wynik::nowy().linia(
        &format!("Tryb automatyczny: teraz **{pl}**."),
        &format!("Automatic mode: currently **{en}**."),
    ))
}

// ------------------------------------------------------------------------------------------- stopka /opcje

fn model_entry(
    model: &str,
    provider: &str,
    grupa: &str,
    nazwa: &str,
    okno: i64,
    myslenie: bool,
    biezacy: bool,
) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("model".to_owned(), Value::String(model.to_owned()));
    m.insert("provider".to_owned(), Value::String(provider.to_owned()));
    m.insert("grupa".to_owned(), Value::String(grupa.to_owned()));
    m.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    m.insert("okno".to_owned(), Value::from(okno));
    m.insert("myslenie".to_owned(), Value::Bool(myslenie));
    m.insert("biezacy".to_owned(), Value::Bool(biezacy));
    m
}

async fn odfiltruj_dostawcow(
    stan: &Stan,
    profil: &str,
    surowi: Vec<Dostawca>,
) -> (Vec<Dostawca>, Vec<Map<String, Value>>) {
    let mut dzialaja = Vec::new();
    let mut niezal = Vec::new();
    for mut dost in surowi {
        let st = sprawdz_dostawce_z_cache(
            stan,
            profil,
            &dost.slug,
            dost.zewnetrzny,
            &dost.api_url,
            &dost.auth_type,
        )
        .await;
        if let Some(st) = st.as_ref()
            && !prawda(st.get("dziala"))
        {
            let sposob = {
                let x = vstr(st.get("sposob"));
                if x.is_empty() { "oauth".to_owned() } else { x }
            };
            let mut m = Map::new();
            m.insert("slug".to_owned(), Value::String(dost.slug.clone()));
            m.insert("nazwa".to_owned(), Value::String(dost.nazwa.clone()));
            m.insert("sposob".to_owned(), Value::String(sposob));
            m.insert(
                "zewnetrzny".to_owned(),
                Value::Bool(prawda(st.get("zewnetrzny")) || dost.zewnetrzny),
            );
            m.insert("biezacy".to_owned(), Value::Bool(dost.biezacy));
            niezal.push(m);
        } else {
            if st.as_ref().is_some_and(|m| prawda(m.get("zewnetrzny"))) {
                dost.zewnetrzny = true;
            }
            dzialaja.push(dost);
        }
    }
    (dzialaja, niezal)
}

fn odswiez_katalogi_w_tle(stan: &Stan, agent: &str) {
    let teraz = monotonic_s();
    {
        let mut g = zablokuj(&stan.odswiezone);
        if let Some(t) = g.get(agent)
            && teraz - *t < KATALOG_ODSWIEZ_S
        {
            return;
        }
        g.insert(agent.to_owned(), teraz);
    }
    let (stan, agent) = (stan.clone(), agent.to_owned());
    tokio::spawn(async move {
        if opcje_bramy(&stan, &agent, true).await.is_none() {
            zablokuj(&stan.odswiezone).remove(&agent);
        }
    });
}

async fn opcje_hermesa(stan: &Stan, k: &Kontekst, odswiez: bool, dostawca: &str) -> Option<Value> {
    let z_bramy = opcje_bramy(stan, &k.agent, odswiez).await;
    if !odswiez {
        odswiez_katalogi_w_tle(stan, &k.agent);
    }
    let wiersze_b = z_bramy.as_ref().map(dostawcy_bramy).unwrap_or_default();
    let ma_dost = !wiersze_b.is_empty()
        && (dostawca.is_empty()
            || wiersze_b
                .iter()
                .any(|d| d.slug.to_lowercase() == dostawca.to_lowercase()));
    if z_bramy.is_some() && ma_dost {
        return z_bramy;
    }
    let z_dysku = wynik_pomocnika(
        stan,
        RodzajPomocnika::Opcje,
        "opcje",
        &k.agent,
        json!({"profil": k.agent.clone()}),
    )
    .await;
    if let Some(z) = z_dysku.as_ref() {
        let wiersze_d = dostawcy_bramy(z);
        if !wiersze_d.is_empty()
            && (wiersze_b.is_empty()
                || (!dostawca.is_empty()
                    && wiersze_d
                        .iter()
                        .any(|d| d.slug.to_lowercase() == dostawca.to_lowercase())))
        {
            return z_dysku.clone();
        }
    }
    z_bramy.or(z_dysku)
}

async fn opcje(stan: &Stan, k: &Kontekst) -> Result<Map<String, Value>, Response> {
    let d = if k.watek.is_some() {
        licznik(stan, k).await
    } else {
        model_startu(stan, &k.agent).await?
    };
    let d_model = vstr(d.get("model"));
    let d_dostawca = vstr(d.get("dostawca"));
    let aktywny_slug = bazowy_slug(&d_dostawca);
    let mut modele: Vec<Map<String, Value>> = Vec::new();
    let mut nazwy: HashMap<String, String> = HashMap::new();
    let mut opisy: HashMap<String, (String, String)> = HashMap::new();
    let mut zewnetrzni: HashSet<String> = HashSet::new();
    let mut niezalogowani: Vec<Map<String, Value>> = Vec::new();
    let mut niepelne = false;
    if k.zaplecze == "omp" {
        let kat = katalog_omp_czekaj(stan, k.wpis_omp.as_ref(), KATALOG_OMP_WYBOR_S).await;
        let ukryte = match k.wpis_omp.as_ref().filter(|w| w.blad.is_empty()) {
            Some(w) => bez_klucza(w),
            None => HashSet::new(),
        };
        for x in &kat {
            let model_x = vstr(x.get("model"));
            let provider_x = vstr(x.get("provider"));
            let id_ = model_x
                .split_once('/')
                .map(|(_, b)| b)
                .unwrap_or(model_x.as_str())
                .to_owned();
            if DATOWANY_RE.is_match(&id_) {
                let bez = DATOWANY_RE.replace(&id_, "");
                let szukaj = format!("{provider_x}/{bez}");
                if kat.iter().any(|y| vstr(y.get("model")) == szukaj) {
                    continue;
                }
            }
            if ukryte.contains(&provider_x) && model_x != d_model {
                continue;
            }
            let nazwa = {
                let n = vstr(x.get("nazwa"));
                if n.is_empty() { model_x.clone() } else { n }
            };
            modele.push(model_entry(
                &model_x,
                "",
                &provider_x,
                &nazwa,
                int_or_zero(x.get("okno")),
                prawda(x.get("myslenie")),
                model_x == d_model,
            ));
        }
        if !d_model.is_empty() && !modele.iter().any(|m| prawda(m.get("biezacy"))) {
            let m = model_omp(stan, &d_model, k.wpis_omp.as_ref());
            let nazwa = {
                let n = vstr(m.get("nazwa"));
                if n.is_empty() { d_model.clone() } else { n }
            };
            let grupa = d_model
                .split_once('/')
                .map(|(a, _)| a)
                .unwrap_or(d_model.as_str())
                .to_owned();
            modele.insert(
                0,
                model_entry(
                    &d_model,
                    "",
                    &grupa,
                    &nazwa,
                    int_or_zero(m.get("okno")),
                    prawda(m.get("myslenie")),
                    true,
                ),
            );
        }
    } else {
        let opcje_opt = opcje_hermesa(stan, k, false, &aktywny_slug).await;
        niepelne = opcje_opt.is_none();
        let surowi = opcje_opt.as_ref().map(dostawcy_bramy).unwrap_or_default();
        let (dostawcy, odrzuceni) = odfiltruj_dostawcow(stan, &k.agent, surowi).await;
        for dost in dostawcy.iter().take(DOSTAWCY_MAKS) {
            nazwy.insert(dost.slug.clone(), dost.nazwa.clone());
            if dost.zewnetrzny || czy_zewnetrzny(&dost.slug, None) {
                zewnetrzni.insert(dost.slug.clone());
            }
            let mut wycinek: Vec<String> = dost.modele.iter().take(MODELE_W_OKNIE).cloned().collect();
            if !d_model.is_empty()
                && dost.modele.iter().any(|m| m == &d_model)
                && !wycinek.iter().any(|m| m == &d_model)
            {
                wycinek.insert(0, d_model.clone());
            }
            let ten_dost = aktywny_slug.is_empty() || bazowy_slug(&dost.slug) == aktywny_slug;
            let lok = LOKALNI_DOSTAWCY.contains(&bazowy_slug(&dost.slug).as_str());
            for mm in wycinek {
                let nazwa = if lok { nazwa_lokalna(&mm) } else { mm.clone() };
                modele.push(model_entry(
                    &mm,
                    &dost.slug,
                    &dost.slug,
                    &nazwa,
                    0,
                    false,
                    mm == d_model && ten_dost,
                ));
            }
        }
        let serwery_lok = stan.lokalne.serwery(false).await;
        let ust_lok = stan.lokalne.ustawienie();
        let podpiety = if ust_lok.get("wlaczony").is_some_and(prawdziwa) {
            let a = ust_lok
                .get("adres")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            system::py_strip(&a).trim_end_matches('/').to_owned()
        } else {
            String::new()
        };
        let ma_wiersz = modele.iter().any(|x| vstr(x.get("grupa")) == LOKALNY);
        if !podpiety.is_empty() && ma_wiersz {
            let znane: HashSet<String> = modele
                .iter()
                .filter(|x| vstr(x.get("grupa")) == LOKALNY)
                .map(|x| vstr(x.get("model")))
                .collect();
            let z_serwera = stan.lokalne.sprawdz_podlaczony().await;
            for x in modele.iter_mut() {
                if vstr(x.get("grupa")) == LOKALNY && !prawda(x.get("okno")) {
                    let okno = z_serwera
                        .get(&vstr(x.get("model")))
                        .and_then(Value::as_object)
                        .and_then(|m| m.get("context_length"))
                        .filter(|v| prawdziwa(v))
                        .and_then(int_value)
                        .unwrap_or(0);
                    x.insert("okno".to_owned(), Value::from(okno));
                }
            }
            for (mm, meta) in &z_serwera {
                if znane.contains(mm) {
                    continue;
                }
                let okno = meta
                    .as_object()
                    .and_then(|m| m.get("context_length"))
                    .filter(|v| prawdziwa(v))
                    .and_then(int_value)
                    .unwrap_or(0);
                modele.push(model_entry(
                    mm,
                    LOKALNY,
                    LOKALNY,
                    &nazwa_lokalna(mm),
                    okno,
                    false,
                    false,
                ));
            }
        }
        for s in &serwery_lok {
            let Some(so) = s.as_object() else {
                continue;
            };
            let adres = vstr(so.get("adres"));
            let nazwa_s = vstr(so.get("nazwa"));
            let port = int_or_zero(so.get("port"));
            let opis = (format!("Na tym komputerze · {nazwa_s}"), "lokalny".to_owned());
            if ma_wiersz && adres.trim_end_matches('/') == podpiety {
                opisy.insert(LOKALNY.to_owned(), opis);
                continue;
            }
            let grupa = format!("{LOKALNY}@{port}");
            opisy.insert(grupa.clone(), opis);
            let lista: Vec<String> = so
                .get("modele")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            let okna = so.get("okna").and_then(Value::as_object);
            for mm in lista.into_iter().take(MODELE_NA_DOSTAWCE) {
                let okno = okna
                    .and_then(|m| m.get(&mm))
                    .filter(|v| prawdziwa(v))
                    .and_then(int_value)
                    .unwrap_or(0);
                let mut e = model_entry(&mm, LOKALNY, &grupa, &nazwa_lokalna(&mm), okno, false, false);
                e.insert("podlacz".to_owned(), Value::String(adres.clone()));
                modele.push(e);
            }
        }
        let dzialajace_slugi: HashSet<String> = dostawcy.iter().map(|d| bazowy_slug(&d.slug)).collect();
        niezalogowani = odrzuceni;
        let mut widz_niezal: HashSet<String> = niezalogowani
            .iter()
            .map(|x| bazowy_slug(&vstr(x.get("slug"))))
            .collect();
        let mut aktywne = dzialajace_slugi;
        aktywne.extend(widz_niezal.iter().cloned());
        for n in niezalogowani_bramy(opcje_opt.as_ref().unwrap_or(&Value::Null), &aktywne) {
            let slug = vstr(n.get("slug"));
            widz_niezal.insert(bazowy_slug(&slug));
            niezalogowani.push(n);
        }
        if !d_model.is_empty() && !modele.iter().any(|x| prawda(x.get("biezacy"))) {
            let slug = d_dostawca.clone();
            let sl = bazowy_slug(&slug);
            let st_biez = if widz_niezal.contains(&sl) {
                let mut m = Map::new();
                m.insert("dziala".to_owned(), Value::Bool(false));
                Some(m)
            } else if !slug.is_empty() {
                sprawdz_dostawce_z_cache(stan, &k.agent, &slug, czy_zewnetrzny(&slug, None), "", "").await
            } else {
                None
            };
            let nie_dziala = st_biez.as_ref().is_some_and(|st| !prawda(st.get("dziala")));
            if let Some(st) = st_biez.as_ref().filter(|_| nie_dziala) {
                if !slug.is_empty() && !widz_niezal.contains(&sl) {
                    let sposob = {
                        let x = vstr(st.get("sposob"));
                        if x.is_empty() { "oauth".to_owned() } else { x }
                    };
                    let mut m = Map::new();
                    m.insert(
                        "slug".to_owned(),
                        Value::String(if sl.is_empty() { slug.clone() } else { sl.clone() }),
                    );
                    m.insert("nazwa".to_owned(), Value::String(nazwa_dostawcy(&slug)));
                    m.insert("sposob".to_owned(), Value::String(sposob));
                    m.insert(
                        "zewnetrzny".to_owned(),
                        Value::Bool(prawda(st.get("zewnetrzny")) || czy_zewnetrzny(&slug, None)),
                    );
                    m.insert("biezacy".to_owned(), Value::Bool(true));
                    niezalogowani.insert(0, m);
                    widz_niezal.insert(sl.clone());
                }
            } else {
                let pozycja = modele.iter().position(|x| {
                    vstr(x.get("model")) == d_model && (sl.is_empty() || bazowy_slug(&vstr(x.get("provider"))) == sl)
                });
                if let Some(pos) = pozycja {
                    modele[pos].insert("biezacy".to_owned(), Value::Bool(true));
                } else {
                    if czy_zewnetrzny(&slug, None) {
                        zewnetrzni.insert(slug.clone());
                    }
                    let grupa_szukana = if slug.is_empty() { "?" } else { slug.as_str() };
                    let znane: HashSet<String> = modele
                        .iter()
                        .filter(|x| {
                            vstr(x.get("grupa")) == grupa_szukana
                                || (!sl.is_empty() && bazowy_slug(&vstr(x.get("provider"))) == sl)
                        })
                        .map(|x| vstr(x.get("model")))
                        .collect();
                    if !(LOKALNI_DOSTAWCY.contains(&sl.as_str()) && !znane.is_empty()) {
                        let szukany_dost = if sl.is_empty() { slug.as_str() } else { sl.as_str() };
                        let katalog_d: Vec<String> = katalog_dostawcy_hermesa(szukany_dost)
                            .await
                            .into_iter()
                            .filter(|m| !znane.contains(m))
                            .collect();
                        let mut kand: Vec<String> = Vec::new();
                        for m in std::iter::once(d_model.clone()).chain(katalog_d) {
                            if !kand.contains(&m) {
                                kand.push(m);
                            }
                            if kand.len() >= MODELE_NA_DOSTAWCE {
                                break;
                            }
                        }
                        let lok_f = LOKALNI_DOSTAWCY.contains(&sl.as_str()) || sl.is_empty();
                        let provider_out = if sl.is_empty() { slug.clone() } else { sl.clone() };
                        let grupa_out = if provider_out.is_empty() {
                            "?".to_owned()
                        } else {
                            provider_out.clone()
                        };
                        let okno_d = int_or_zero(d.get("okno"));
                        let mut dodane = Vec::new();
                        for mm in kand {
                            if znane.contains(&mm) {
                                continue;
                            }
                            let nazwa = if lok_f { nazwa_lokalna(&mm) } else { mm.clone() };
                            dodane.push(model_entry(
                                &mm,
                                &provider_out,
                                &grupa_out,
                                &nazwa,
                                if mm == d_model { okno_d } else { 0 },
                                false,
                                mm == d_model,
                            ));
                        }
                        dodane.extend(modele);
                        modele = dodane;
                    }
                }
            }
        }
    }
    let mut grupy = Vec::new();
    let mut grupy_widz: HashSet<String> = HashSet::new();
    let mut widziane_slugi: HashSet<String> = HashSet::new();
    for x in &modele {
        let slug = vstr(x.get("grupa"));
        if !widziane_slugi.insert(slug.clone()) {
            continue;
        }
        let sl_g = bazowy_slug(&slug);
        let (nazwa, mut rodzaj) = if let Some((n, r)) = opisy.get(&slug) {
            (n.clone(), r.clone())
        } else if let Some((n, r)) = dostawca_opis(&sl_g) {
            (n.to_owned(), r.to_owned())
        } else {
            let n = nazwy
                .get(&slug)
                .cloned()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| slug.clone());
            (n, String::new())
        };
        if rodzaj.is_empty() {
            rodzaj = if LOKALNI_DOSTAWCY.contains(&sl_g.as_str()) || sl_g.starts_with("local-ai@") {
                "lokalny".to_owned()
            } else if czy_zewnetrzny(&slug, None) {
                "zewnetrzny".to_owned()
            } else if sl_g.ends_with("-api") {
                "klucz".to_owned()
            } else {
                "subskrypcja".to_owned()
            };
        }
        let mut wpis = Map::new();
        wpis.insert("slug".to_owned(), Value::String(slug.clone()));
        wpis.insert("nazwa".to_owned(), Value::String(nazwa));
        wpis.insert("rodzaj".to_owned(), Value::String(rodzaj));
        if zewnetrzni.contains(&slug) || czy_zewnetrzny(&slug, None) {
            wpis.insert("zewnetrzny".to_owned(), Value::Bool(true));
        }
        grupy.push(Value::Object(wpis));
        grupy_widz.insert(sl_g);
    }
    for n in &niezalogowani {
        let slug = vstr(n.get("slug"));
        let sl_n = bazowy_slug(&slug);
        if grupy_widz.contains(&sl_n) {
            continue;
        }
        let (nazwa, mut rodzaj) = match dostawca_opis(&sl_n) {
            Some((nz, r)) => (nz.to_owned(), r.to_owned()),
            None => {
                let nn = vstr(n.get("nazwa"));
                (if nn.is_empty() { slug.clone() } else { nn }, String::new())
            }
        };
        if rodzaj.is_empty() {
            rodzaj = if LOKALNI_DOSTAWCY.contains(&sl_n.as_str()) {
                "lokalny".to_owned()
            } else if prawda(n.get("zewnetrzny")) {
                "zewnetrzny".to_owned()
            } else if vstr(n.get("sposob")) == "klucz" {
                "klucz".to_owned()
            } else {
                "subskrypcja".to_owned()
            };
        }
        let sposob = vstr(n.get("sposob"));
        let mut wpis = Map::new();
        wpis.insert("slug".to_owned(), Value::String(slug.clone()));
        wpis.insert("nazwa".to_owned(), Value::String(nazwa));
        wpis.insert("rodzaj".to_owned(), Value::String(rodzaj));
        wpis.insert("zalogowany".to_owned(), Value::Bool(false));
        wpis.insert(
            "powod".to_owned(),
            Value::String((if sposob == "lokalny" { "serwer" } else { "zaloguj" }).to_owned()),
        );
        if prawda(n.get("zewnetrzny")) || czy_zewnetrzny(&slug, None) {
            wpis.insert("zewnetrzny".to_owned(), Value::Bool(true));
        }
        let biezacy = if !aktywny_slug.is_empty() {
            sl_n == aktywny_slug
        } else {
            prawda(n.get("biezacy"))
        };
        if biezacy {
            wpis.insert("biezacy".to_owned(), Value::Bool(true));
        }
        grupy.push(Value::Object(wpis));
        grupy_widz.insert(sl_n);
    }
    let sesja = match k.zaplecze {
        "omp" => match k.wpis_omp.as_ref().filter(|w| w.blad.is_empty()) {
            Some(w) => {
                let mut zmienne: Vec<String> = w.sekrety.iter().map(|(n, _)| n.clone()).collect();
                zmienne.sort();
                let mut s = Map::new();
                s.insert("klucz".to_owned(), Value::String(w.klucz.clone()));
                s.insert("nazwa".to_owned(), Value::String(k.nazwa.clone()));
                s.insert(
                    "zmienne".to_owned(),
                    Value::Array(zmienne.into_iter().map(Value::String).collect()),
                );
                Value::Object(s)
            }
            None => Value::Null,
        },
        _ => Value::Null,
    };
    let poziomy_v: Vec<Value> = poziomy(stan, k, &d_model).into_iter().map(Value::String).collect();
    let mut out = Map::new();
    out.insert("zaplecze".to_owned(), Value::String(k.zaplecze.to_owned()));
    out.insert("model".to_owned(), Value::String(d_model));
    out.insert(
        "modele".to_owned(),
        Value::Array(modele.into_iter().map(Value::Object).collect()),
    );
    out.insert("grupy".to_owned(), Value::Array(grupy));
    out.insert(
        "wysilek".to_owned(),
        d.get("wysilek")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new())),
    );
    out.insert("poziomy".to_owned(), Value::Array(poziomy_v));
    out.insert("fast".to_owned(), d.get("fast").cloned().unwrap_or(Value::Null));
    out.insert(
        "fast_dostepny".to_owned(),
        d.get("fast_dostepny").cloned().unwrap_or(Value::Bool(false)),
    );
    out.insert("sesja".to_owned(), sesja);
    out.insert("niepelne".to_owned(), Value::Bool(niepelne));
    out.insert("agent".to_owned(), Value::String(k.agent.clone()));
    out.insert("agent_nazwa".to_owned(), Value::String(k.nazwa.clone()));
    out.insert("agent_floty".to_owned(), Value::Bool(k.zaplecze == "hermes"));
    Ok(out)
}

// ------------------------------------------------------------------------------------------- /model

async fn model_cmd(stan: &Stan, k: &Kontekst, args: &str) -> Result<Wynik, Response> {
    let a = argumenty_modelu(args);
    if !a.bledy.is_empty() {
        let opcje = a.bledy.join(" ");
        return Ok(Wynik::blad(
            &format!(
                "Tej opcji panel nie obsługuje: {}. Składnia: {}.",
                kod(&opcje),
                kod("/model [model] [--provider nazwa] [--global]")
            ),
            &format!(
                "The panel does not support this option: {}. Syntax: {}.",
                kod(&opcje),
                kod("/model [model] [--provider name] [--global]")
            ),
        ));
    }
    if k.zaplecze == "omp" {
        return model_omp_cmd(k, &a).await;
    }
    let mut opcje_opt = opcje_hermesa(stan, k, a.odswiez, &a.dostawca).await;
    let surowi = opcje_opt.as_ref().map(dostawcy_bramy).unwrap_or_default();
    let (mut dostawcy, odrzuceni) = odfiltruj_dostawcow(stan, &k.agent, surowi).await;
    let mut niezal_mapa: HashMap<String, Map<String, Value>> = HashMap::new();
    for x in &odrzuceni {
        niezal_mapa.insert(vstr(x.get("slug")).to_lowercase(), x.clone());
    }
    let mut aktywne: HashSet<String> = dostawcy.iter().map(|d| d.slug.to_lowercase()).collect();
    aktywne.extend(niezal_mapa.keys().cloned());
    for n in niezalogowani_bramy(opcje_opt.as_ref().unwrap_or(&Value::Null), &aktywne) {
        niezal_mapa.insert(vstr(n.get("slug")).to_lowercase(), n);
    }
    if !a.dostawca.is_empty() {
        let sl_a = system::py_strip(&a.dostawca).to_lowercase();
        let mut st_a = niezal_mapa.get(&sl_a).cloned();
        if st_a.is_none()
            && !dostawcy.iter().any(|x| x.slug.to_lowercase() == sl_a)
            && let Some(sp) =
                sprawdz_dostawce_z_cache(stan, &k.agent, &a.dostawca, czy_zewnetrzny(&a.dostawca, None), "", "").await
            && !prawda(sp.get("dziala"))
        {
            let mut m = Map::new();
            m.insert("slug".to_owned(), Value::String(a.dostawca.clone()));
            let sposob = {
                let x = vstr(sp.get("sposob"));
                if x.is_empty() { "oauth".to_owned() } else { x }
            };
            m.insert("sposob".to_owned(), Value::String(sposob));
            st_a = Some(m);
        }
        if let Some(st) = st_a {
            let slug = vstr(st.get("slug"));
            let sposob = {
                let x = vstr(st.get("sposob"));
                if x.is_empty() { "oauth".to_owned() } else { x }
            };
            let (pl, en) = komunikat_braku_logowania(&slug, &sposob);
            return Ok(Wynik::blad(&pl, &en));
        }
    }
    if !dostawcy.iter().any(|d| d.slug == LOKALNY) {
        let serwery = stan.lokalne.serwery(false).await;
        let mut lok_modele: Vec<String> = Vec::new();
        for s in &serwery {
            if let Some(lista) = s.get("modele").and_then(Value::as_array) {
                for m in lista {
                    if let Some(mm) = m.as_str()
                        && !mm.is_empty()
                        && !lok_modele.iter().any(|x| x == mm)
                    {
                        lok_modele.push(mm.to_owned());
                    }
                }
            }
        }
        if !lok_modele.is_empty() {
            let razem = lok_modele.len() as i64;
            dostawcy.push(Dostawca {
                slug: LOKALNY.to_owned(),
                nazwa: "Local AI".to_owned(),
                modele: lok_modele,
                razem,
                biezacy: false,
                zewnetrzny: false,
                api_url: String::new(),
                auth_type: String::new(),
            });
        }
    }
    if opcje_opt.is_none() && dostawcy.is_empty() {
        let d_licz = licznik(stan, k).await;
        let surowy_slug = if !a.dostawca.is_empty() {
            a.dostawca.clone()
        } else {
            vstr(d_licz.get("dostawca"))
        };
        let slug_ak = system::py_strip(&surowy_slug).to_owned();
        let d_model = vstr(d_licz.get("model"));
        let d_prov = vstr(d_licz.get("dostawca"));
        let mut kat = katalog_dostawcy_hermesa(&slug_ak).await;
        if !d_model.is_empty() && !kat.contains(&d_model) && slug_ak == d_prov {
            kat.insert(0, d_model.clone());
        }
        if !slug_ak.is_empty() && !kat.is_empty() {
            let nazwa_d = dostawca_opis(&slug_ak.to_lowercase())
                .map(|(n, _)| n.to_owned())
                .unwrap_or_else(|| slug_ak.clone());
            let razem = kat.len() as i64;
            dostawcy.push(Dostawca {
                slug: slug_ak.clone(),
                nazwa: nazwa_d,
                modele: kat,
                razem,
                biezacy: true,
                zewnetrzny: false,
                api_url: String::new(),
                auth_type: String::new(),
            });
            let mut op = Map::new();
            op.insert("model".to_owned(), Value::String(d_model));
            op.insert("provider".to_owned(), Value::String(slug_ak));
            op.insert("providers".to_owned(), Value::Array(Vec::new()));
            opcje_opt = Some(Value::Object(op));
        }
    }
    let Some(opcje_val) = opcje_opt else {
        return Ok(Wynik::blad(
            "Brama Hermesa nie podała listy modeli, a Hermes w panelu też jej nie zna. Spróbuj za chwilę.",
            "The Hermes gateway did not return the model list and the panel's Hermes has none either. Try again shortly.",
        ));
    };
    let opcje_obj = opcje_val.as_object();
    let mut domyslny = Map::new();
    domyslny.insert(
        "model".to_owned(),
        Value::String(vstr(opcje_obj.and_then(|m| m.get("model")))),
    );
    domyslny.insert(
        "provider".to_owned(),
        Value::String(vstr(opcje_obj.and_then(|m| m.get("provider")))),
    );
    let wid = k
        .watek
        .as_ref()
        .and_then(|w| w.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let wybrany = match wid.as_deref() {
        Some(wid) => {
            let home = stan.rej.home().to_path_buf();
            let wid_own = wid.to_owned();
            let agent = k.agent.clone();
            let r = w_tle(move || {
                z_baza(&home, |db, _k| -> Result<Option<Map<String, Value>>, BladAkcji> {
                    Ok(db.model_czlonka(db.polaczenie(), &wid_own, &agent)?)
                })
            })
            .await;
            match r {
                Ok(v) => v,
                Err(e) => return Err(blad_z_akcji(e)),
            }
        }
        None => None,
    };
    let nazwy: HashMap<String, String> = dostawcy.iter().map(|d| (d.slug.clone(), d.nazwa.clone())).collect();
    let opis = |x: &Map<String, Value>| -> String {
        let m = {
            let x = vstr(x.get("model"));
            if x.is_empty() { "?".to_owned() } else { x }
        };
        let p = vstr(x.get("provider"));
        let nazwa = nazwy
            .get(&p)
            .cloned()
            .unwrap_or_else(|| if p.is_empty() { "?".to_owned() } else { p.clone() });
        format!("**{m}** ({nazwa})")
    };
    if a.cel.is_empty() {
        let mut w = Wynik::nowy();
        if let Some(wyb) = wybrany.as_ref() {
            w = w.linia(
                &format!(
                    "Model tej rozmowy: {}, wybrany w panelu. Domyślny agenta: {}.",
                    opis(wyb),
                    opis(&domyslny)
                ),
                &format!(
                    "Model of this conversation: {}, picked in the panel. Agent default: {}.",
                    opis(wyb),
                    opis(&domyslny)
                ),
            );
        } else {
            w = w.linia(
                &format!("Model: {}, domyślny agenta {}.", opis(&domyslny), k.nazwa),
                &format!("Model: {}, {}'s default.", opis(&domyslny), k.nazwa),
            );
        }
        w.dodaj("", "");
        let biezacy = wybrany.clone().unwrap_or_else(|| domyslny.clone());
        let bm = vstr(biezacy.get("model"));
        let bp = vstr(biezacy.get("provider"));
        for d in dostawcy.iter().take(DOSTAWCY_MAKS) {
            let modele_d: Vec<&String> = d.modele.iter().take(MODELE_NA_DOSTAWCE).collect();
            let reszta = (d.razem - modele_d.len() as i64).max(0);
            let naglowek = format!("**{}** {}", d.nazwa, kod(&format!("--provider {}", d.slug)));
            let pl = if reszta > 0 {
                format!("{naglowek}, jeszcze {reszta}")
            } else {
                naglowek.clone()
            };
            let en = if reszta > 0 {
                format!("{naglowek}, {reszta} more")
            } else {
                naglowek
            };
            w.dodaj(&pl, &en);
            for mm in modele_d {
                let mut e = Map::new();
                e.insert("model".to_owned(), Value::String(mm.clone()));
                e.insert("provider".to_owned(), Value::String(d.slug.clone()));
                e.insert("nazwa".to_owned(), Value::String(d.nazwa.clone()));
                e.insert("biezacy".to_owned(), Value::Bool(mm == &bm && d.slug == bp));
                w.wybor.push(Value::Object(e));
            }
        }
        if dostawcy.is_empty() {
            w.dodaj(
                "Brama nie zna żadnego zalogowanego dostawcy: Ustawienia › Model.",
                "The gateway knows no signed-in provider: Settings › Model.",
            );
        }
        w.dodaj("", "");
        w.dodaj(
            &format!(
                "{} zmienia model tej rozmowy, {} wybiera dostawcę, {} zapisuje na stałe dla agenta.",
                kod("/model <nazwa>"),
                kod("--provider <dostawca>"),
                kod("--global")
            ),
            &format!(
                "{} switches this conversation's model, {} picks the provider, {} saves it permanently for the agent.",
                kod("/model <name>"),
                kod("--provider <provider>"),
                kod("--global")
            ),
        );
        return Ok(w);
    }
    let (cel_opt, kandydaci) = znajdz_model(&dostawcy, &a.cel, &a.dostawca);
    let Some(cel) = cel_opt else {
        if !kandydaci.is_empty() {
            let mut w = Wynik::blad(
                &format!("„{}” pasuje do kilku modeli, wybierz jeden:", a.cel),
                &format!("“{}” matches several models, pick one:", a.cel),
            );
            w.wybor = kandydaci.into_iter().map(Value::Object).collect();
            return Ok(w);
        }
        let u_dost = if a.dostawca.is_empty() {
            String::new()
        } else {
            format!(" u {}", a.dostawca)
        };
        let at_dost = if a.dostawca.is_empty() {
            String::new()
        } else {
            format!(" at {}", a.dostawca)
        };
        return Ok(Wynik::blad(
            &format!(
                "Nie znalazłem modelu „{}”{u_dost} u dostawców agenta {}. Lista: {}.",
                a.cel,
                k.nazwa,
                kod("/model")
            ),
            &format!(
                "No model “{}”{at_dost} among {}'s providers. List: {}.",
                a.cel,
                k.nazwa,
                kod("/model")
            ),
        ));
    };
    if a.globalnie {
        let provider = vstr(cel.get("provider"));
        let model = vstr(cel.get("model"));
        let wynik = zapisz_model_profilu(stan.rej.home(), &k.agent, &provider, &model).await;
        if let Err(e) = wynik {
            let err = if e.is_empty() {
                "RuntimeError".to_owned()
            } else {
                skroc_znaki(&e, 200)
            };
            return Ok(Wynik::blad(
                &format!("Nie zapisałem modelu na stałe: {err}."),
                &format!("Could not save the model permanently: {err}."),
            ));
        }
        if let Some(wid) = wid.as_deref() {
            let home = stan.rej.home().to_path_buf();
            let wid_own = wid.to_owned();
            let agent = k.agent.clone();
            let r = w_tle(move || {
                z_baza(&home, |db, kdb| -> Result<(), BladAkcji> {
                    db.ustaw_model_czlonka(kdb, &wid_own, &agent, None)?;
                    Ok(())
                })
            })
            .await;
            if let Err(e) = r {
                return Err(blad_z_akcji(e));
            }
        }
        let klucz = (k.agent.clone(), None, None);
        zablokuj(&stan.okna).remove(&klucz);
        odswiez_model_info_w_tle(stan, &k.agent, &model, &provider, klucz);
        return Ok(Wynik::nowy().linia(
            &format!(
                "Domyślny model agenta {}: {}. Działa od następnej wiadomości we wszystkich rozmowach z nim.",
                k.nazwa,
                opis(&cel)
            ),
            &format!(
                "{}'s default model: {}. Applies from the next message in all conversations with the agent.",
                k.nazwa,
                opis(&cel)
            ),
        ));
    }
    let Some(wid) = wid.as_deref() else {
        return Ok(Wynik::blad(
            &format!(
                "Model rozmowy zmienia się w rozmowie: napisz pierwszą wiadomość albo dodaj {}, żeby zmienić domyślny model agenta.",
                kod("--global")
            ),
            &format!(
                "A conversation's model is switched inside the conversation: send the first message or add {} to change the agent's default model.",
                kod("--global")
            ),
        ));
    };
    let domyslny_wybor = vstr(cel.get("model")) == vstr(domyslny.get("model"))
        && vstr(cel.get("provider")) == vstr(domyslny.get("provider"));
    let home = stan.rej.home().to_path_buf();
    let wid_own = wid.to_owned();
    let agent = k.agent.clone();
    let cel_own = cel.clone();
    let r = w_tle(move || {
        z_baza(&home, |db, kdb| -> Result<(), BladAkcji> {
            if domyslny_wybor {
                db.ustaw_model_czlonka(kdb, &wid_own, &agent, None)?;
            } else {
                db.ustaw_model_czlonka(kdb, &wid_own, &agent, Some(&cel_own))?;
            }
            Ok(())
        })
    })
    .await;
    if let Err(e) = r {
        return Err(blad_z_akcji(e));
    }
    let cel_model = vstr(cel.get("model"));
    let cel_provider = vstr(cel.get("provider"));
    let klucz = if domyslny_wybor {
        (k.agent.clone(), None, None)
    } else {
        (k.agent.clone(), Some(cel_model.clone()), Some(cel_provider.clone()))
    };
    if domyslny_wybor {
        zablokuj(&stan.okna).remove(&klucz);
    }
    odswiez_model_info_w_tle(stan, &k.agent, &cel_model, &cel_provider, klucz);
    let na_stale = kod(&format!(
        "/model {} --provider {} --global",
        vstr(cel.get("model")),
        vstr(cel.get("provider"))
    ));
    let dom_pl = if domyslny_wybor { " (domyślny agenta)" } else { "" };
    let dom_en = if domyslny_wybor { " (agent default)" } else { "" };
    Ok(Wynik::nowy().linia(
        &format!(
            "Model tej rozmowy: {}{dom_pl}. Działa od następnej wiadomości. Na stałe: {na_stale}.",
            opis(&cel)
        ),
        &format!(
            "Model of this conversation: {}{dom_en}. Applies from the next message. Permanently: {na_stale}.",
            opis(&cel)
        ),
    ))
}

async fn model_omp_cmd(k: &Kontekst, a: &ArgModelu) -> Result<Wynik, Response> {
    let Some(w) = k.wpis_omp.clone().filter(|w| w.blad.is_empty()) else {
        return Ok(Wynik::blad(
            "Sesja omp tej rozmowy jest niedostępna.",
            "This conversation's omp session is unavailable.",
        ));
    };
    if a.globalnie {
        return Ok(Wynik::blad(
            "Model na stałe dla sesji omp ustawia się w `omp_arg` jej wpisu w sesje.json.",
            "An omp session's permanent model is set in `omp_arg` of its sesje.json entry.",
        ));
    }
    let w_own = w.clone();
    let wybrany = tokio::task::spawn_blocking(move || hq_omp_sesje::model_skrzynki(&w_own))
        .await
        .map_err(|_| blad_wewnetrzny())?
        .map_err(|_| blad_wewnetrzny())?;
    let w_own = w.clone();
    let sesja = tokio::task::spawn_blocking(move || hq_omp_sesje::podsumowanie_sesji(&w_own, &BrakZaleznosci))
        .await
        .map_err(|_| blad_wewnetrzny())?
        .map_err(|_| blad_wewnetrzny())?;
    let sdost = vstr(sesja.get("dostawca"));
    let smodel = vstr(sesja.get("model"));
    let ostatni = if smodel.is_empty() {
        String::new()
    } else {
        format!("{sdost}/{smodel}")
    };
    let arg_model = model_z_argumentow(&w.omp_arg);
    let biezacy = if !wybrany.is_empty() {
        wybrany.clone()
    } else if !arg_model.is_empty() {
        arg_model.clone()
    } else {
        ostatni.clone()
    };
    let w_own = w.clone();
    let wynik_modeli = tokio::task::spawn_blocking(move || {
        let program = hq_omp_sesje::program_omp().ok().flatten();
        let env = if !w_own.sekrety.is_empty() {
            hq_omp_sesje::env_sekretow(&w_own)
        } else {
            Vec::new()
        };
        modele_omp(
            program.as_deref(),
            if env.is_empty() { None } else { Some(env.as_slice()) },
        )
    })
    .await
    .map_err(|_| blad_wewnetrzny())?;
    let mut modele = match wynik_modeli {
        Ok(v) => v,
        Err(e) => {
            let err = if e.is_empty() {
                "RuntimeError".to_owned()
            } else {
                skroc_znaki(&e, 120)
            };
            return Ok(Wynik::blad(
                &format!("omp nie podał listy modeli ({err})."),
                &format!("omp did not return the model list ({err})."),
            ));
        }
    };
    if !a.dostawca.is_empty() {
        modele.retain(|x| vstr(x.get("provider")).to_lowercase() == a.dostawca.to_lowercase());
    }
    if a.cel.is_empty() {
        let mut r = Wynik::nowy();
        let biez_pl = if biezacy.is_empty() {
            "domyślny omp"
        } else {
            biezacy.as_str()
        };
        let biez_en = if biezacy.is_empty() {
            "omp default"
        } else {
            biezacy.as_str()
        };
        let wybrany_pl = if !wybrany.is_empty() {
            ", wybrany w panelu."
        } else {
            "."
        };
        let ostatni_pl = if !ostatni.is_empty() && ostatni != biezacy {
            format!(" Ostatnia odpowiedź: {}.", kod(&ostatni))
        } else {
            String::new()
        };
        let wybrany_en = if !wybrany.is_empty() {
            ", picked in the panel."
        } else {
            "."
        };
        let ostatni_en = if !ostatni.is_empty() && ostatni != biezacy {
            format!(" Last reply: {}.", kod(&ostatni))
        } else {
            String::new()
        };
        r = r.linia(
            &format!("Model sesji omp: **{biez_pl}**{wybrany_pl}{ostatni_pl}"),
            &format!("omp session model: **{biez_en}**{wybrany_en}{ostatni_en}"),
        );
        let mut grupy: Vec<(String, Vec<&Map<String, Value>>)> = Vec::new();
        for x in &modele {
            let p = vstr(x.get("provider"));
            let pozycja = grupy.iter().position(|(n, _)| n == &p);
            if let Some(pos) = pozycja {
                grupy[pos].1.push(x);
            } else {
                grupy.push((p, vec![x]));
            }
        }
        for (dost, lista) in grupy.iter().take(DOSTAWCY_MAKS) {
            let reszta = (lista.len() as i64 - MODELE_NA_DOSTAWCE as i64).max(0);
            let pl = if reszta > 0 {
                format!("**{dost}**, jeszcze {reszta}")
            } else {
                format!("**{dost}**")
            };
            let en = if reszta > 0 {
                format!("**{dost}**, {reszta} more")
            } else {
                format!("**{dost}**")
            };
            r.dodaj(&pl, &en);
            for x in lista.iter().take(MODELE_NA_DOSTAWCE) {
                let mut e = Map::new();
                e.insert("model".to_owned(), x.get("model").cloned().unwrap_or(Value::Null));
                e.insert("provider".to_owned(), Value::String(String::new()));
                e.insert("nazwa".to_owned(), x.get("nazwa").cloned().unwrap_or(Value::Null));
                e.insert("biezacy".to_owned(), Value::Bool(vstr(x.get("model")) == biezacy));
                r.wybor.push(Value::Object(e));
            }
        }
        r.dodaj("", "");
        r.dodaj(
            &format!(
                "{} zmienia model kolejnych tur tej sesji ({} albo fragment nazwy).",
                kod("/model <wzorzec>"),
                kod("dostawca/model")
            ),
            &format!(
                "{} switches the model of the session's next turns ({} or part of the name).",
                kod("/model <pattern>"),
                kod("provider/model")
            ),
        );
        return Ok(r);
    }
    let c = a.cel.to_lowercase();
    let dokladne: Vec<&Map<String, Value>> = modele
        .iter()
        .filter(|x| {
            let m = vstr(x.get("model")).to_lowercase();
            let id = m.split_once('/').map(|(_, b)| b).unwrap_or(m.as_str());
            c == m || c == id
        })
        .collect();
    let pasujace: Vec<&Map<String, Value>> = if !dokladne.is_empty() {
        dokladne
    } else {
        modele
            .iter()
            .filter(|x| {
                vstr(x.get("model")).to_lowercase().contains(c.as_str())
                    || vstr(x.get("nazwa")).to_lowercase().contains(c.as_str())
            })
            .collect()
    };
    if pasujace.len() != 1 {
        if !pasujace.is_empty() {
            let mut r = Wynik::blad(
                &format!("„{}” pasuje do kilku modeli, wybierz jeden:", a.cel),
                &format!("“{}” matches several models, pick one:", a.cel),
            );
            for x in pasujace.iter().take(KANDYDACI_MAKS) {
                let mut e = Map::new();
                e.insert("model".to_owned(), x.get("model").cloned().unwrap_or(Value::Null));
                e.insert("provider".to_owned(), Value::String(String::new()));
                e.insert("nazwa".to_owned(), x.get("nazwa").cloned().unwrap_or(Value::Null));
                r.wybor.push(Value::Object(e));
            }
            return Ok(r);
        }
        return Ok(Wynik::blad(
            &format!("omp nie zna modelu „{}”. Lista: {}.", a.cel, kod("/model")),
            &format!("omp does not know the model “{}”. List: {}.", a.cel, kod("/model")),
        ));
    }
    let cel = vstr(pasujace[0].get("model"));
    let do_zapisu = if cel == arg_model { String::new() } else { cel.clone() };
    let w_own = w.clone();
    tokio::task::spawn_blocking(move || hq_omp_sesje::ustaw_model_skrzynki(&w_own, &do_zapisu, &BrakZaleznosci))
        .await
        .map_err(|_| blad_wewnetrzny())?
        .map_err(|_| blad_wewnetrzny())?;
    Ok(Wynik::nowy().linia(
        &format!("Model sesji omp: **{cel}**. Działa od następnej tury skrzynki (terminal zostaje przy swoim)."),
        &format!("omp session model: **{cel}**. Applies from the mailbox's next turn (the terminal keeps its own)."),
    ))
}

// ------------------------------------------------------------------------------------------- /silnik i /help

async fn silnik_cmd(k: &Kontekst, args: &str) -> Result<Wynik, Response> {
    let Some(w) = k.wpis_omp.clone().filter(|w| w.blad.is_empty()) else {
        return Ok(Wynik::blad(
            "Sesja omp tej rozmowy jest niedostępna.",
            "This conversation's omp session is unavailable.",
        ));
    };
    let znane = hq_omp_sesje::SILNIKI
        .iter()
        .map(|s| kod(s))
        .collect::<Vec<_>>()
        .join(", ");
    let a = system::py_strip(args).to_lowercase();
    if a.is_empty() {
        let w_own = w.clone();
        let s = tokio::task::spawn_blocking(move || hq_omp_sesje::silnik_skrzynki(&w_own))
            .await
            .map_err(|_| blad_wewnetrzny())?
            .map_err(|_| blad_wewnetrzny())?;
        let sil = vstr(s.get("silnik"));
        return Ok(Wynik::nowy().linia(
            &format!("Następna tura pójdzie na silniku **{sil}**. Dostępne: {znane}."),
            &format!("The next turn will run on the **{sil}** engine. Available: {znane}."),
        ));
    }
    let w_own = w.clone();
    let a_own = a.clone();
    let wynik = tokio::task::spawn_blocking(move || hq_omp_sesje::ustaw_silnik(&w_own, &a_own, &BrakZaleznosci))
        .await
        .map_err(|_| blad_wewnetrzny())?;
    match wynik {
        Ok(_) => Ok(Wynik::nowy().linia(
            &format!("Silnik: **{a}**, działa od następnej tury skrzynki."),
            &format!("Engine: **{a}**, applies from the mailbox's next turn."),
        )),
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::ZlaWartosc,
            ..
        }) => Ok(Wynik::blad(
            &format!("Nie ma silnika {}. Dostępne: {znane}.", kod(&a)),
            &format!("No engine {}. Available: {znane}.", kod(&a)),
        )),
        Err(_) => Err(blad_wewnetrzny()),
    }
}

async fn help_cmd(stan: &Stan, k: &Kontekst) -> Result<Wynik, Response> {
    let zap = if k.zaplecze == "omp" { "omp" } else { "Hermes" };
    let mut w = Wynik::nowy().linia(
        &format!("**Komendy w tej rozmowie** ({} · {zap})", k.nazwa),
        &format!("**Commands in this conversation** ({} · {zap})", k.nazwa),
    );
    let omp = komendy_omp(k).await;
    let lista = katalog(stan, k.zaplecze, Some(Vec::new()), omp, &k.agent).await;
    for c in lista {
        let nazwa = {
            let mut czesci = vec![format!("/{}", vstr(c.get("nazwa")))];
            let arg = vstr(c.get("argumenty"));
            if !arg.is_empty() {
                czesci.push(arg);
            }
            czesci.join(" ")
        };
        if prawda(c.get("dziala")) {
            w.dodaj(
                &format!("- {}: {}", kod(&nazwa), vstr(c.get("opis"))),
                &format!("- {}: {}", kod(&nazwa), vstr(c.get("opis_en"))),
            );
        } else {
            let n = vstr(c.get("nazwa"));
            w.dodaj(
                &format!("- ~~/{n}~~: {}", vstr(c.get("powod"))),
                &format!("- ~~/{n}~~: {}", vstr(c.get("powod_en"))),
            );
        }
    }
    if k.zaplecze == "hermes" {
        w.dodaj("", "");
        w.dodaj(
            "Pozostałe komendy Hermesa działają w terminalu (`hermes`); panel pokaże je w menu jako niedostępne. Tekst od „//” idzie do agenta jak zwykła wiadomość.",
            "Other Hermes commands work in the terminal (`hermes`); the panel menu shows them as unavailable. Text starting with “//” goes to the agent as a normal message.",
        );
    }
    Ok(w)
}

// ------------------------------------------------------------------------------------------- komendy skrzynki omp

fn trwa_klucz(w: &Wpis, nazwa: &str) -> (String, String) {
    let klucz = if !w.klucz.is_empty() {
        w.klucz.clone()
    } else if !w.sesja.is_empty() {
        w.sesja.clone()
    } else {
        w.nazwa.clone()
    };
    (klucz, nazwa.to_owned())
}

/// Jeden obserwator na sesję i komendę, także gdy po restarcie rozmowę otwarto w kilku kartach.
struct Obserwacja {
    rej: crate::rejestr::Rejestr,
    trwa: (String, String),
}

impl Obserwacja {
    fn zacznij(rej: &crate::rejestr::Rejestr, w: &Wpis, nazwa: &str) -> Option<Self> {
        let trwa = trwa_klucz(w, nazwa);
        zablokuj(&rej.omp_trwa)
            .insert(trwa.clone())
            .then(|| Self { rej: rej.clone(), trwa })
    }
}

impl Drop for Obserwacja {
    fn drop(&mut self) {
        zablokuj(&self.rej.omp_trwa).remove(&self.trwa);
    }
}

async fn czekaj_na_komende(w: &Wpis, klucz: &str, nazwa: &str, od: f64, ile_s: Option<f64>) -> Option<Wynik> {
    let pozostalo = (od + hq_omp_sesje::KOMENDA_MAKS_S - czas_systemowy()).clamp(0.0, hq_omp_sesje::KOMENDA_MAKS_S);
    let koniec = monotonic_s() + ile_s.unwrap_or(pozostalo);
    let dane = Arc::new((w.clone(), klucz.to_owned()));
    let mut brak_od = None;
    loop {
        let d = dane.clone();
        let odczyt = tokio::task::spawn_blocking(move || hq_omp_sesje::wynik_komendy(&d.0, &d.1)).await;
        let teraz = monotonic_s();
        match odczyt {
            Ok(Ok(st)) if matches!(st["stan"].as_str(), Some("gotowe" | "blad")) => {
                return Some(wynik_omp(nazwa, &st));
            }
            Ok(Ok(st)) if st["stan"] == "brak" => {
                if teraz - *brak_od.get_or_insert(teraz) >= KOMENDA_CZEKAJ_S {
                    return Some(wynik_omp(nazwa, &st));
                }
            }
            // Błąd odczytu nie potwierdza braku pliku. Zachowaj obserwację do jej terminu.
            _ => brak_od = None,
        }
        if teraz >= koniec {
            return ile_s.is_none().then(|| wynik_omp(nazwa, &json!({"stan": "brak"})));
        }
        tokio::time::sleep(Duration::from_secs_f64(0.5)).await;
    }
}

fn wynik_omp(nazwa: &str, st: &Value) -> Wynik {
    let kk = kod(&format!("/{nazwa}"));
    let niepewna = st["stan"] == "brak" || st["blad"] == "komenda_niepotwierdzona";
    if niepewna || st["blad"] == "komenda_przerwana" {
        let mut wynik = if nazwa == "compact" && niepewna {
            Wynik::blad(
                "Brak potwierdzenia kompresji. Możesz spróbować ponownie.",
                "Compaction was not confirmed. You can try again.",
            )
        } else if nazwa == "compact" {
            Wynik::blad(
                "Kompresja nie doszła do skutku. Możesz spróbować ponownie.",
                "Context was not compacted. You can try again.",
            )
        } else {
            Wynik::blad(
                &format!("Brak wyniku {kk}. Możesz spróbować ponownie."),
                &format!("No result for {kk}. You can try again."),
            )
        };
        wynik.dodatki.insert("ponow".into(), Value::Bool(true));
        return wynik;
    }
    if st.get("stan").and_then(Value::as_str) == Some("blad") {
        let surowy = vstr(st.get("blad"));
        let surowy = if surowy.is_empty() {
            "nieznany błąd".to_owned()
        } else {
            surowy
        };
        let b = skroc_znaki(&crate::utajnij(&surowy), 300);
        return Wynik::blad(&format!("{kk} się nie udała: {b}"), &format!("{kk} failed: {b}"));
    }
    let utajniony = crate::utajnij(&vstr(st.get("wynik")));
    let tekst = skroc_znaki(system::py_strip(&utajniony), 2000).to_owned();
    if nazwa == "compact" {
        let liczby = st
            .get("kompresja")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let (pl, en) = if liczby.contains_key("przed") && liczby.contains_key("po") {
            let przed = liczba_z(liczby.get("przed"));
            let po = liczba_z(liczby.get("po"));
            let mut pl = format!("Kontekst skompresowany: {przed} → {po} tokenów");
            let mut en = format!("Context compacted: {przed} → {po} tokens");
            if let Some(proc) = liczby.get("procent").and_then(Value::as_f64) {
                pl.push_str(&format!(" ({proc:.1}% okna)").replace('.', ","));
                en.push_str(&format!(" ({proc:.1}% of the window)"));
            }
            (format!("{pl}."), format!("{en}."))
        } else {
            let pl = if tekst.is_empty() {
                "Kontekst skompresowany.".to_owned()
            } else {
                tekst
            };
            (pl, "Context compacted.".to_owned())
        };
        let mut w = Wynik::nowy();
        if let Some(czas) = liczby.get("czas") {
            w.dodatki.insert("koniec_at".into(), czas.clone());
        }
        if !liczby.is_empty() {
            w.dodatki.insert("kompresja".to_owned(), Value::Object(liczby));
        }
        return w.linia(&pl, &en);
    }
    let pl = if tekst.is_empty() { "gotowe" } else { tekst.as_str() };
    let en = if tekst.is_empty() { "done" } else { tekst.as_str() };
    Wynik::nowy().linia(&format!("{kk}: {pl}"), &format!("{kk}: {en}"))
}

async fn omp_komenda(stan: &Stan, k: &Kontekst, nazwa: &str, args: &str) -> Result<Wynik, Response> {
    let Some(w) = k.wpis_omp.clone().filter(|w| w.blad.is_empty()) else {
        return Ok(Wynik::blad(
            "Sesja omp tej rozmowy jest niedostępna.",
            "This conversation's omp session is unavailable.",
        ));
    };
    let Some(obserwacja) = Obserwacja::zacznij(&stan.rej, &w, nazwa) else {
        let kk = kod(&format!("/{nazwa}"));
        return Ok(Wynik::nowy().linia(
            &format!("{kk} już trwa w sesji omp {}; wynik pojawi się tutaj.", k.nazwa),
            &format!(
                "{kk} is already running in {}'s omp session; the result will appear here.",
                k.nazwa
            ),
        ));
    };
    let od = czas_systemowy();
    let klucz = if !k.klucz.is_empty() {
        k.klucz.clone()
    } else {
        let mut los = [0u8; 8];
        getrandom::getrandom(&mut los).map_err(|_| blad_wewnetrzny())?;
        los.iter().map(|b| format!("{b:02x}")).collect()
    };
    let w_own = w.clone();
    let nazwa_own = nazwa.to_owned();
    let args_own = args.to_owned();
    let klucz_own = klucz.clone();
    let wynik = tokio::task::spawn_blocking(move || {
        let mut przerwanie = || Ok::<(), io::Error>(());
        hq_omp_sesje::komenda(
            &w_own,
            &nazwa_own,
            &Value::String(args_own),
            &klucz_own,
            &mut przerwanie,
            &BrakZaleznosci,
        )
    })
    .await
    .map_err(|_| blad_wewnetrzny())?;
    if let Err(e) = wynik {
        let err = {
            let x = blad_nazwa(&e);
            if x.is_empty() {
                "RuntimeError".to_owned()
            } else {
                skroc_znaki(&x, 120)
            }
        };
        let kk = kod(&format!("/{nazwa}"));
        return Ok(Wynik::blad(
            &format!("Skrzynka sesji nie przyjęła {kk} ({err})."),
            &format!("The session inbox did not accept {kk} ({err})."),
        ));
    }
    if let Some(wynik) = czekaj_na_komende(&w, &klucz, nazwa, od, Some(KOMENDA_CZEKAJ_S)).await {
        return Ok(wynik);
    }
    let kk = kod(&format!("/{nazwa}"));
    if k.watek.is_none() {
        return Ok(Wynik::nowy().linia(
            &format!("{kk} trwa w sesji omp {}; wynik zobaczysz w jej rozmowie.", k.nazwa),
            &format!(
                "{kk} is running in {}'s omp session; the result will show in its conversation.",
                k.nazwa
            ),
        ));
    };
    let mut w = Wynik::nowy();
    w.obserwacja = Some(obserwacja);
    w.dodatki.insert("trwa".to_owned(), Value::Bool(true));
    w.dodatki.insert("start_at".into(), Value::from(od));
    Ok(w.linia(
        &format!("{kk} trwa w sesji omp {}.", k.nazwa),
        &format!("{kk} is running in {}'s omp session.", k.nazwa),
    ))
}

// ------------------------------------------------------------------------------------------- /stop, /new, /usage, /status

async fn aktywne(stan: &Stan, k: &Kontekst, agent_filter: Option<&str>) -> Result<Vec<Map<String, Value>>, Response> {
    let Some(wid) = k
        .watek
        .as_ref()
        .and_then(|w| w.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Ok(Vec::new());
    };
    let home = stan.rej.home().to_path_buf();
    let filtr = agent_filter.map(str::to_owned);
    let r = w_tle(move || {
        z_baza(&home, |db, _k| -> Result<Vec<Map<String, Value>>, BladAkcji> {
            let lista = db.przebiegi_watku(db.polaczenie(), &wid, true)?;
            Ok(lista
                .into_iter()
                .filter(|p| {
                    let stan_s = vstr(p.get("stan"));
                    DO_ZATRZYMANIA.contains(&stan_s.as_str())
                        && filtr.as_deref().is_none_or(|f| vstr(p.get("agent")) == f)
                })
                .collect())
        })
    })
    .await;
    match r {
        Ok(v) => Ok(v),
        Err(e) => Err(blad_z_akcji(e)),
    }
}

async fn zatrzymaj(stan: &Stan, k: &Kontekst, lista: &[Map<String, Value>]) -> Result<usize, Response> {
    let mut n = 0usize;
    for p in lista {
        match stop_przebieg(stan, k, p).await {
            Ok(true) => n += 1,
            Ok(false) => {}
            Err(e) => return Err(e),
        }
    }
    if n > 0 {
        stan.rej.obudz();
    }
    Ok(n)
}

async fn stop_cmd(stan: &Stan, k: &Kontekst) -> Result<Wynik, Response> {
    if k.watek.is_none() {
        return Ok(Wynik::blad(
            "Tu nic nie pracuje: zatrzymać można pracę w otwartej rozmowie.",
            "Nothing runs here: work can be stopped in an open conversation.",
        ));
    }
    let lista = aktywne(stan, k, None).await?;
    let n = zatrzymaj(stan, k, &lista).await?;
    if n == 0 {
        return Ok(Wynik::nowy().linia(
            "Nic teraz nie pracuje w tej rozmowie.",
            "Nothing is running in this conversation.",
        ));
    }
    Ok(Wynik::nowy().linia(
        &format!("Zatrzymuję pracę ({n}). Wiadomości w kolejce czekają na „Wyślij teraz”."),
        &format!("Stopping work ({n}). Queued messages wait for “Send now”."),
    ))
}

enum NowaSesjaBlad {
    Brama(String),
    Wewnetrzny,
}

fn los_hex(n: usize) -> Option<String> {
    let mut b = vec![0u8; n];
    getrandom::getrandom(&mut b).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

async fn nowa_sesja(stan: &Stan, k: &Kontekst) -> Result<Option<String>, NowaSesjaBlad> {
    let wid = k
        .watek
        .as_ref()
        .and_then(|w| w.get("id"))
        .and_then(Value::as_str)
        .ok_or(NowaSesjaBlad::Wewnetrzny)?
        .to_owned();
    let agent = k.agent.clone();
    let home = stan.rej.home().to_path_buf();
    let agent_names = agent.clone();
    let wid_names = wid.clone();
    let dane = w_tle(move || {
        z_baza(&home, |db, _k| -> Result<(Map<String, Value>, String), BladAkcji> {
            let w = db.watek_baza(db.polaczenie(), &wid_names)?.unwrap_or_default();
            let mut agenci = Agenci::nowy(fleet_file(&home), agenci_json(&home));
            let tryb = tryb_e2e();
            let nazwy = agenci.nazwy_wyswietlane(tryb).unwrap_or_default();
            let nazwa = nazwy
                .get(&agent_names)
                .map(tekst_pythona)
                .unwrap_or_else(|| agent_names.clone());
            Ok((w, nazwa))
        })
    })
    .await
    .map_err(|_| NowaSesjaBlad::Wewnetrzny)?;
    let (watek, nazwa) = dane;
    let raw_tytul = {
        let t = vstr(watek.get("tytul"));
        if t.is_empty() { "Rozmowa".to_owned() } else { t }
    };
    let tytul: String = raw_tytul
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(60)
        .collect();
    let baza = if prawda(watek.get("rozmowca")) {
        format!("jarvo_r_{agent}")
    } else {
        format!("jarvo_{wid}_{agent}")
    };
    let brama = stan.rej.brama().clone();
    let mut nowa_l: Option<String> = None;
    if agent == "jarvo" {
        let home2 = stan.rej.home().to_path_buf();
        let wid2 = wid.clone();
        let sesje_l = w_tle(move || {
            z_baza(&home2, |db, _k| -> Result<Vec<Map<String, Value>>, BladAkcji> {
                Ok(db.sesje_watku(db.polaczenie(), &wid2, Some(PROFIL_LEKKI), Some("rozmowa"))?)
            })
        })
        .await
        .map_err(|_| NowaSesjaBlad::Wewnetrzny)?;
        if let Some(ostatnia) = sesje_l.last() {
            let rodzic_l = vstr(ostatnia.get("sesja_id"));
            let los = los_hex(3).ok_or(NowaSesjaBlad::Wewnetrzny)?;
            let sid_l = format!("{baza}-lekki-v1-n{los}");
            let tytul_sesji = format!("Jarvo · {tytul} · {nazwa} · lekki · nowa sesja");
            brama
                .utworz_sesje(PROFIL_LEKKI, &sid_l, &tytul_sesji)
                .await
                .map_err(|e| NowaSesjaBlad::Brama(e.kod))?;
            let pola_pin = json!({"pinned": true});
            let przypieta = brama.zmien_sesje(PROFIL_LEKKI, &sid_l, &pola_pin).await.is_ok();
            let home3 = stan.rej.home().to_path_buf();
            let wid3 = wid.clone();
            let sid_l3 = sid_l.clone();
            let r = w_tle(move || {
                z_baza(&home3, |db, kdb| -> Result<(), BladAkcji> {
                    db.dodaj_sesje_profilu(
                        kdb,
                        &wid3,
                        PROFIL_LEKKI,
                        &sid_l3,
                        "rozmowa",
                        "rotacja",
                        Some(rodzic_l.as_str()),
                        false,
                    )?;
                    if przypieta {
                        db.ustaw_przypieta(kdb, PROFIL_LEKKI, &sid_l3, true)?;
                    }
                    Ok(())
                })
            })
            .await;
            if r.is_err() {
                return Err(NowaSesjaBlad::Wewnetrzny);
            }
            nowa_l = Some(sid_l);
        }
    }
    let home4 = stan.rej.home().to_path_buf();
    let wid4 = wid.clone();
    let agent4 = agent.clone();
    let czl = w_tle(move || {
        z_baza(&home4, |db, _k| -> Result<Option<Map<String, Value>>, BladAkcji> {
            Ok(db.czlonek(db.polaczenie(), &wid4, &agent4, "rozmowa")?)
        })
    })
    .await
    .map_err(|_| NowaSesjaBlad::Wewnetrzny)?;
    let tip = czl.and_then(|c| {
        c.get("sesja_tip")
            .filter(|v| prawdziwa(v))
            .or_else(|| c.get("sesja_id").filter(|v| prawdziwa(v)))
            .map(tekst_pythona)
            .filter(|s| !s.is_empty())
    });
    let Some(tip) = tip else {
        return Ok(nowa_l);
    };
    let los = los_hex(3).ok_or(NowaSesjaBlad::Wewnetrzny)?;
    let sid = format!("{baza}_n{los}");
    let tytul_sesji = format!("Jarvo · {tytul} · {nazwa} · nowa sesja");
    brama
        .utworz_sesje(&agent, &sid, &tytul_sesji)
        .await
        .map_err(|e| NowaSesjaBlad::Brama(e.kod))?;
    let pola_pin = json!({"pinned": true});
    let przypieta = brama.zmien_sesje(&agent, &sid, &pola_pin).await.is_ok();
    let home5 = stan.rej.home().to_path_buf();
    let wid5 = wid.clone();
    let agent5 = agent.clone();
    let sid5 = sid.clone();
    let r = w_tle(move || {
        z_baza(&home5, |db, kdb| -> Result<(), BladAkcji> {
            db.ustaw_sesje(
                kdb,
                &wid5,
                &agent5,
                &sid5,
                "rozmowa",
                "rotacja",
                Some(tip.as_str()),
                false,
            )?;
            if przypieta {
                db.ustaw_przypieta(kdb, &agent5, &sid5, true)?;
            }
            Ok(())
        })
    })
    .await;
    if r.is_err() {
        return Err(NowaSesjaBlad::Wewnetrzny);
    }
    Ok(Some(sid))
}

async fn new_cmd(stan: &Stan, k: &Kontekst) -> Result<Wynik, Response> {
    if k.watek.is_none() {
        return Ok(Wynik::blad(
            "Nowa rozmowa zaczyna się od pierwszej wiadomości: tu sesji jeszcze nie ma.",
            "A new conversation starts with the first message: there is no session here yet.",
        ));
    }
    let lista = aktywne(stan, k, Some(k.agent.as_str())).await?;
    let lista: Vec<Map<String, Value>> = lista
        .into_iter()
        .filter(|p| {
            let rola = match p.get("rola") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => "rozmowa".to_owned(),
            };
            rola == "rozmowa"
        })
        .collect();
    let n = zatrzymaj(stan, k, &lista).await?;
    let sid = match nowa_sesja(stan, k).await {
        Ok(v) => v,
        Err(NowaSesjaBlad::Brama(kod_b)) => {
            return Ok(Wynik::blad(
                &format!("Brama Hermesa nie założyła nowej sesji ({kod_b}). Spróbuj za chwilę."),
                &format!("The Hermes gateway did not create a new session ({kod_b}). Try again shortly."),
            ));
        }
        Err(NowaSesjaBlad::Wewnetrzny) => return Err(blad_wewnetrzny()),
    };
    let Some(sid) = sid else {
        return Ok(Wynik::nowy().linia(
            &format!(
                "{} nie ma jeszcze sesji w tej rozmowie, następna wiadomość i tak zacznie czystą.",
                k.nazwa
            ),
            &format!(
                "{} has no session in this conversation yet, the next message starts a clean one anyway.",
                k.nazwa
            ),
        ));
    };
    let _ = sid;
    let pref_pl = if n > 0 { "Zatrzymałem trwającą pracę. " } else { "" };
    let pref_en = if n > 0 { "Stopped the running work. " } else { "" };
    Ok(Wynik::nowy().linia(
        &format!(
            "{pref_pl}Nowa sesja: {} zaczyna od następnej wiadomości bez wcześniejszej historii (oś rozmowy zostaje).",
            k.nazwa
        ),
        &format!(
            "{pref_en}New session: {} starts from the next message without the earlier history (the timeline stays).",
            k.nazwa
        ),
    ))
}

async fn uzycie_hermes_async(stan: &Stan, k: &Kontekst) -> Result<Map<String, Value>, Response> {
    let wid = k
        .watek
        .as_ref()
        .and_then(|w| w.get("id"))
        .and_then(Value::as_str)
        .ok_or_else(blad_wewnetrzny)?
        .to_owned();
    let home = stan.rej.home().to_path_buf();
    let agent = k.agent.clone();
    let r = w_tle(move || {
        z_baza(&home, |db, _k| -> Result<Map<String, Value>, BladAkcji> {
            Ok(uzycie_hermes_sync(db, db.polaczenie(), &wid, &agent)?)
        })
    })
    .await;
    match r {
        Ok(v) => Ok(v),
        Err(e) => Err(blad_z_akcji(e)),
    }
}

async fn usage_cmd(stan: &Stan, k: &Kontekst) -> Result<Wynik, Response> {
    if k.watek.is_none() {
        return Ok(Wynik::blad(
            "Zużycie liczę dla rozmowy: otwórz rozmowę.",
            "Usage is counted per conversation: open one.",
        ));
    }
    if k.zaplecze == "omp" {
        let Some(w) = k.wpis_omp.clone() else {
            return Err(blad_wewnetrzny());
        };
        let s = tokio::task::spawn_blocking(move || hq_omp_sesje::podsumowanie_sesji(&w, &BrakZaleznosci))
            .await
            .map_err(|_| blad_wewnetrzny())?
            .map_err(|_| blad_wewnetrzny())?;
        let odpowiedzi = int_or_zero(s.get("odpowiedzi"));
        let wej = int_or_zero(s.get("wejscie"));
        let wyj = int_or_zero(s.get("wyjscie"));
        let co = int_or_zero(s.get("cache_odczyt"));
        let cz = int_or_zero(s.get("cache_zapis"));
        let koszt = float_or_zero(s.get("koszt"));
        let kontekst = int_or_zero(s.get("kontekst"));
        return Ok(Wynik::nowy().linia(
            &format!(
                "**Sesja omp {}**: {odpowiedzi} odpowiedzi · wejście {} · wyjście {} · cache {} odczyt / {} zapis · koszt ${koszt:.2}. Kontekst ostatniej odpowiedzi: {} tokenów.",
                k.nazwa,
                liczba_i(wej),
                liczba_i(wyj),
                liczba_i(co),
                liczba_i(cz),
                liczba_i(kontekst)
            ),
            &format!(
                "**omp session {}**: {odpowiedzi} replies · input {} · output {} · cache {} read / {} write · cost ${koszt:.2}. Context of the last reply: {} tokens.",
                k.nazwa,
                liczba_i(wej),
                liczba_i(wyj),
                liczba_i(co),
                liczba_i(cz),
                liczba_i(kontekst)
            ),
        ));
    }
    let u = uzycie_hermes_async(stan, k).await?;
    let r = u.get("rozmowa").and_then(Value::as_object).cloned().unwrap_or_default();
    let s = u.get("sesja").and_then(Value::as_object).cloned().unwrap_or_default();
    let rt = int_or_zero(r.get("tury"));
    let rw = int_or_zero(r.get("wejscie"));
    let ro = int_or_zero(r.get("wyjscie"));
    let rr = int_or_zero(r.get("razem"));
    let mut w = Wynik::nowy().linia(
        &format!(
            "**{} w tej rozmowie**: {rt} tur · wejście {} · wyjście {} · razem {} tokenów.",
            k.nazwa,
            liczba_i(rw),
            liczba_i(ro),
            liczba_i(rr)
        ),
        &format!(
            "**{} in this conversation**: {rt} turns · input {} · output {} · total {} tokens.",
            k.nazwa,
            liczba_i(rw),
            liczba_i(ro),
            liczba_i(rr)
        ),
    );
    let st = int_or_zero(s.get("tury"));
    if st != rt {
        let sr = int_or_zero(s.get("razem"));
        w.dodaj(
            &format!("Bieżąca sesja: {st} tur · razem {} tokenów.", liczba_i(sr)),
            &format!("Current session: {st} turns · total {} tokens.", liczba_i(sr)),
        );
    }
    w.dodaj(
        "Limity konta dostawcy pokazuje `/usage` w terminalu (`hermes`).",
        "Provider account limits: `/usage` in the terminal (`hermes`).",
    );
    Ok(w)
}

async fn status_cmd(stan: &Stan, k: &Kontekst) -> Result<Wynik, Response> {
    let zap = if k.zaplecze == "omp" { "omp" } else { "Hermes" };
    let mut w = Wynik::nowy().linia(&format!("**{}** · {zap}", k.nazwa), &format!("**{}** · {zap}", k.nazwa));
    if k.zaplecze == "omp" {
        let Some(wpis) = k.wpis_omp.clone() else {
            return Err(blad_wewnetrzny());
        };
        let w_own = wpis.clone();
        let s = tokio::task::spawn_blocking(move || hq_omp_sesje::podsumowanie_sesji(&w_own, &BrakZaleznosci))
            .await
            .map_err(|_| blad_wewnetrzny())?
            .map_err(|_| blad_wewnetrzny())?;
        let w_own = wpis.clone();
        let wybrany = tokio::task::spawn_blocking(move || hq_omp_sesje::model_skrzynki(&w_own))
            .await
            .map_err(|_| blad_wewnetrzny())?
            .unwrap_or_default();
        let arg = model_z_argumentow(&wpis.omp_arg);
        let smodel = vstr(s.get("model"));
        let model = if !wybrany.is_empty() {
            wybrany
        } else if !arg.is_empty() {
            arg
        } else if !smodel.is_empty() {
            format!("{}/{}", vstr(s.get("dostawca")), smodel)
        } else {
            "?".to_owned()
        };
        let sesja = kod(&wpis.sesja);
        w.dodaj(&format!("- Sesja: {sesja}"), &format!("- Session: {sesja}"));
        let model_k = kod(&model);
        w.dodaj(&format!("- Model: {model_k}"), &format!("- Model: {model_k}"));
        let odpowiedzi = int_or_zero(s.get("odpowiedzi"));
        let kontekst = int_or_zero(s.get("kontekst"));
        w.dodaj(
            &format!("- Odpowiedzi: {odpowiedzi} · kontekst {} tokenów", liczba_i(kontekst)),
            &format!("- Replies: {odpowiedzi} · context {} tokens", liczba_i(kontekst)),
        );
    } else {
        let wid = k
            .watek
            .as_ref()
            .and_then(|x| x.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let wybrany = match wid.as_deref() {
            Some(wid) => {
                let home = stan.rej.home().to_path_buf();
                let wid_own = wid.to_owned();
                let agent = k.agent.clone();
                let r = w_tle(move || {
                    z_baza(&home, |db, _k| -> Result<Option<Map<String, Value>>, BladAkcji> {
                        Ok(db.model_czlonka(db.polaczenie(), &wid_own, &agent)?)
                    })
                })
                .await;
                match r {
                    Ok(v) => v,
                    Err(e) => return Err(blad_z_akcji(e)),
                }
            }
            None => None,
        };
        let znany = if let Some(m) = wybrany.as_ref() {
            Some(format!(
                "{} ({}) · panel",
                vstr(m.get("model")),
                vstr(m.get("provider"))
            ))
        } else {
            opcje_hermesa(stan, k, false, "").await.map(|o| {
                let mm = vstr(o.get("model"));
                let pp = vstr(o.get("provider"));
                format!(
                    "{} ({})",
                    if mm.is_empty() { "?" } else { mm.as_str() },
                    if pp.is_empty() { "?" } else { pp.as_str() }
                )
            })
        };
        match znany {
            Some(m) => {
                let model_k = kod(&m);
                w.dodaj(&format!("- Model: {model_k}"), &format!("- Model: {model_k}"));
            }
            None => w.dodaj(
                "- Model: nie wiadomo, brama nie odpowiada",
                "- Model: unknown, the gateway is not responding",
            ),
        }
        if wid.is_some() {
            let u = uzycie_hermes_async(stan, k).await?;
            let tip = vstr(u.get("tip"));
            let tip_pl = if tip.is_empty() { "brak" } else { tip.as_str() };
            let tip_en = if tip.is_empty() { "none" } else { tip.as_str() };
            w.dodaj(
                &format!("- Sesja: {}", kod(tip_pl)),
                &format!("- Session: {}", kod(tip_en)),
            );
            let r = u.get("rozmowa").and_then(Value::as_object).cloned().unwrap_or_default();
            let tury = int_or_zero(r.get("tury"));
            let razem = int_or_zero(r.get("razem"));
            w.dodaj(
                &format!("- Tury w rozmowie: {tury} · razem {} tokenów", liczba_i(razem)),
                &format!("- Turns in the conversation: {tury} · total {} tokens", liczba_i(razem)),
            );
        }
    }
    if k.watek.is_some() {
        let lista = aktywne(stan, k, None).await?;
        let n = lista.len();
        if n > 0 {
            w.dodaj(&format!("- Praca w toku: {n}"), &format!("- Work running: {n}"));
        } else {
            w.dodaj("- Nic teraz nie pracuje", "- Nothing running");
        }
    }
    Ok(w)
}

// ------------------------------------------------------------------------------------------- zatrzymywanie przebiegów

async fn stop_przebieg(stan: &Stan, _k: &Kontekst, p: &Map<String, Value>) -> Result<bool, Response> {
    let pid = vstr(p.get("id"));
    if pid.is_empty() {
        return Ok(false);
    }
    match stan.rej.stop(&pid).await {
        Ok(_) => Ok(true),
        Err(_) => Ok(false),
    }
}

// ------------------------------------------------------------------------------------------- wykonanie komend

async fn wykonaj(stan: &Stan, k: &Kontekst, nazwa: &str, args: &str) -> Result<Wynik, Response> {
    if let Some(d) = panel_def(nazwa) {
        if !d.zaplecza.contains(&k.zaplecze) {
            let (pl, en) = d
                .powody
                .iter()
                .find(|(z, _, _)| *z == k.zaplecze)
                .map(|(_, p, e)| (*p, *e))
                .unwrap_or(INNE_HERMES);
            let kk = kod(&format!("/{}", d.nazwa));
            return Ok(Wynik::blad(&format!("{kk}: {pl}"), &format!("{kk}: {en}")));
        }
        return match d.nazwa {
            "model" => model_cmd(stan, k, args).await,
            "new" => new_cmd(stan, k).await,
            "stop" => stop_cmd(stan, k).await,
            "usage" => usage_cmd(stan, k).await,
            "status" => status_cmd(stan, k).await,
            "context" => context(stan, k).await,
            "compact" => omp_komenda(stan, k, "compact", args).await,
            "effort" => effort(stan, k, args).await,
            "fast" => fast(stan, k, args).await,
            "tryb" => tryb_cmd(stan, k, args).await,
            "silnik" => silnik_cmd(k, args).await,
            "help" => help_cmd(stan, k).await,
            _ => Err(blad_wewnetrzny()),
        };
    }
    if k.zaplecze == "omp" {
        let lista = komendy_omp(k).await;
        if lista.iter().any(|c| vstr(c.get("nazwa")) == nazwa) {
            return omp_komenda(stan, k, nazwa, args).await;
        }
    }
    if k.zaplecze == "hermes" {
        let rej = hermes_rejestr(stan, &k.agent).await;
        let mut znane: HashSet<String> = HashSet::new();
        for c in rej {
            let n = vstr(c.get("nazwa"));
            if !n.is_empty() {
                znane.insert(n);
            }
            if let Some(Value::Array(aliasy)) = c.get("aliasy") {
                for a in aliasy {
                    if let Value::String(s) = a {
                        znane.insert(s.clone());
                    }
                }
            }
        }
        if znane.contains(nazwa) {
            let kk = kod(&format!("/{nazwa}"));
            return Ok(Wynik::blad(
                &format!("{kk}: {}", INNE_HERMES.0),
                &format!("{kk}: {}", INNE_HERMES.1),
            ));
        }
    }
    let kk = kod(&format!("/{nazwa}"));
    Ok(Wynik::blad(
        &format!(
            "Nie znam komendy {kk}. Lista: {}. Tekst zaczynający się od „//” idzie do agenta jak zwykła wiadomość.",
            kod("/help")
        ),
        &format!(
            "Unknown command {kk}. List: {}. Text starting with “//” goes to the agent as a normal message.",
            kod("/help")
        ),
    ))
}

// ------------------------------------------------------------------------------------------- trasy i treść żądania

struct KomendaBody {
    tekst: String,
    klucz: String,
    watek: Option<String>,
    agent: Option<String>,
    cicho: bool,
}

fn waliduj_komende(v: &Value) -> Result<KomendaBody, String> {
    if cialo::czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let tekst = match mapa.get("tekst") {
        Some(Value::String(s)) => {
            let n = s.chars().count();
            if !(2..=TEKST_MAKS).contains(&n) {
                return Err("tekst".to_owned());
            }
            s.clone()
        }
        _ => return Err("tekst".to_owned()),
    };
    let klucz = match mapa.get("klucz") {
        Some(Value::String(s)) if KLUCZ_RE.is_match(s) => s.clone(),
        _ => return Err("klucz".to_owned()),
    };
    let watek = match mapa.get("watek") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        _ => return Err("watek".to_owned()),
    };
    let agent = match mapa.get("agent") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.chars().count() <= 64 => Some(s.clone()),
        _ => return Err("agent".to_owned()),
    };
    let cicho = match mapa.get("cicho") {
        None => false,
        Some(v) => match waliduj_bool(v) {
            Some(b) => b,
            None => return Err("cicho".to_owned()),
        },
    };
    Ok(KomendaBody {
        tekst,
        klucz,
        watek,
        agent,
        cicho,
    })
}

async fn czytaj_komende(naglowki: &HeaderMap, cialo: Body) -> Result<KomendaBody, Response> {
    let Some(wartosc) = cialo::json(naglowki, cialo, CIALO_MAKS).await? else {
        return Err(blad_pole(""));
    };
    waliduj_komende(&wartosc).map_err(|pole| blad_pole(&pole))
}

fn odpowiedz_powtorka(jest: &Map<String, Value>) -> Value {
    let dane = jest.get("dane").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut wynik = Map::new();
    for klucz in ["ok", "wynik", "wynik_en", "wybor"] {
        wynik.insert(klucz.to_owned(), dane.get(klucz).cloned().unwrap_or(Value::Null));
    }
    wynik.insert(
        "polecenie".to_owned(),
        dane.get("polecenie").cloned().unwrap_or(Value::Null),
    );
    wynik.insert("agent".to_owned(), dane.get("agent").cloned().unwrap_or(Value::Null));
    let mut out = Map::new();
    out.insert("wynik".to_owned(), Value::Object(wynik));
    out.insert("wpis".to_owned(), Value::Object(jest.clone()));
    Value::Object(out)
}

fn zakoncz_wpis(
    rej: &crate::rejestr::Rejestr,
    wid: &str,
    wpis: &Map<String, Value>,
    wynik: Wynik,
) -> Result<Option<Map<String, Value>>, BladSqlite> {
    let db = rej.db()?;
    let id = vstr(wpis.get("id"));
    let mut dane = wpis["dane"].as_object().cloned().unwrap_or_default();
    dane.remove("trwa");
    dane.extend(wynik.dane());
    dane.entry("koniec_at").or_insert_with(|| Value::from(czas_systemowy()));
    let mut k = KontekstDb {
        ot: &mut crate::rozmowy::System,
        przerwanie: &mut || Ok(()),
    };
    let nowy = db.zmien_dane_wpisu(&mut k, &id, &dane)?;
    if let Some(w) = &nowy {
        rej.hub()
            .nadaj("watek.wpis", json!({"watek_id": wid, "wpis": w}), Some(wid));
    }
    Ok(nowy)
}

fn sledz_komende(obserwacja: Obserwacja, w: Wpis, wid: String, wpis: Map<String, Value>) {
    // Rozgrzewanie osi na wątku bez Tokio nie zastępuje otwarcia rozmowy.
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    handle.spawn(async move {
        let klucz = vstr(wpis.get("klucz"));
        let nazwa = &obserwacja.trwa.1;
        let od = wpis["dane"]["start_at"]
            .as_f64()
            .unwrap_or_else(|| float_or_zero(wpis.get("utworzony_at")));
        if let Some(wynik) = czekaj_na_komende(&w, &klucz, nazwa, od, None).await {
            let _ = tokio::task::spawn_blocking(move || zakoncz_wpis(&obserwacja.rej, &wid, &wpis, wynik)).await;
        }
    });
}

/// Po restarcie nie ma zadania czekającego na wynik. Zwróć poprawioną stronę już w tym odczycie,
/// a jeżeli komenda nadal jest w skrzynce, przejmij oczekiwanie na jej wynik.
pub(crate) fn odtworz_komendy(rej: &crate::rejestr::Rejestr, wid: &str, strona: &mut Value) -> Result<(), BladSqlite> {
    let Some(pozycje) = strona["pozycje"].as_array_mut() else {
        return Ok(());
    };
    let mut sesja = None;
    for x in pozycje {
        if x["rodzaj"] != "system" || x["wpis"]["dane"]["typ"] != "komenda" || x["wpis"]["dane"]["trwa"] != true {
            continue;
        }
        let Some(wpis) = x["wpis"].as_object() else { continue };
        let d = &wpis["dane"];
        let nazwa = d["komenda"].as_str().unwrap_or_default();
        let klucz = vstr(wpis.get("klucz"));
        if sesja.is_none() {
            let db = rej.db()?;
            if let Some(r) = db.rozmowca_watku(db.polaczenie(), wid)? {
                let cel = vstr(r.get("cel"));
                let Ok(wpisy) = hq_omp_sesje::wpisy_do_komend(rej.home()) else {
                    return Ok(());
                };
                sesja = wpisy.into_iter().find(|(k, _)| k == &cel).map(|(_, w)| w);
            }
        }
        let st = if let Some(w) = &sesja {
            if !w.blad.is_empty() || zablokuj(&rej.omp_trwa).contains(&trwa_klucz(w, nazwa)) {
                continue;
            }
            let Ok(st) = hq_omp_sesje::wynik_komendy(w, &klucz) else {
                continue;
            };
            st
        } else {
            json!({"stan": "brak"})
        };
        if matches!(st["stan"].as_str(), Some("kolejka" | "pracuje")) {
            if let Some(w) = &sesja
                && let Some(obserwacja) = Obserwacja::zacznij(rej, w, nazwa)
            {
                sledz_komende(obserwacja, w.clone(), wid.to_owned(), wpis.clone());
            }
        } else if let Some(nowy) = zakoncz_wpis(rej, wid, wpis, wynik_omp(nazwa, &st))? {
            x["wpis"] = Value::Object(nowy);
        }
    }
    Ok(())
}

async fn komenda_raz(
    stan: &Stan,
    k: &Kontekst,
    body: &KomendaBody,
    nazwa: &str,
    args: &str,
    polecenie: &str,
    wspolne: &Map<String, Value>,
) -> Result<Value, Response> {
    let wynik = wykonaj(stan, k, nazwa, args).await?;
    let dane_wynik = wynik.dane();
    let mut dane = wspolne.clone();
    dane.insert("agent".to_owned(), Value::String(k.agent.clone()));
    for (klucz, wartosc) in &dane_wynik {
        dane.insert(klucz.clone(), wartosc.clone());
    }
    let cicha = body.cicho && panel_def(nazwa).is_some_and(|d| matches!(d.nazwa, "model" | "effort" | "fast"));
    if k.watek.is_none() || cicha {
        let mut wynik_m = dane_wynik;
        wynik_m.insert("polecenie".to_owned(), Value::String(polecenie.to_owned()));
        wynik_m.insert("agent".to_owned(), Value::String(k.agent.clone()));
        let mut out = Map::new();
        out.insert("wynik".to_owned(), Value::Object(wynik_m));
        out.insert("wpis".to_owned(), Value::Null);
        return Ok(Value::Object(out));
    }
    let wid = k
        .watek
        .as_ref()
        .and_then(|w| w.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let home = stan.rej.home().to_path_buf();
    let wid_own = wid.clone();
    let polecenie_own = polecenie.to_owned();
    let klucz_own = body.klucz.clone();
    let wpis = w_tle(move || {
        z_baza(&home, |db, kdb| -> Result<Map<String, Value>, BladAkcji> {
            Ok(db.dodaj_wpis(
                kdb,
                &wid_own,
                "system",
                &polecenie_own,
                "",
                &[],
                "jarvo",
                &[],
                &[],
                &dane,
                Some(klucz_own.as_str()),
                None,
            )?)
        })
    })
    .await;
    let wpis = match wpis {
        Ok(w) => w,
        Err(e) => return Err(blad_z_akcji(e)),
    };
    if !prawda(wpis.get("powtorzony")) {
        let mut ev = Map::new();
        ev.insert("watek_id".to_owned(), Value::String(wid.clone()));
        ev.insert("wpis".to_owned(), Value::Object(wpis.clone()));
        stan.rej
            .hub()
            .nadaj("watek.wpis", Value::Object(ev), Some(wid.as_str()));
    }
    if let Some(obserwacja) = wynik.obserwacja
        && let Some(w) = &k.wpis_omp
    {
        sledz_komende(obserwacja, w.clone(), wid, wpis.clone());
    }
    let mut wynik_m = dane_wynik;
    wynik_m.insert("polecenie".to_owned(), Value::String(polecenie.to_owned()));
    wynik_m.insert("agent".to_owned(), Value::String(k.agent.clone()));
    let mut out = Map::new();
    out.insert("wynik".to_owned(), Value::Object(wynik_m));
    out.insert("wpis".to_owned(), Value::Object(wpis));
    Ok(Value::Object(out))
}

async fn lista_komend(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(r) = crate::odmowa_odczytu(request.headers()) {
        return r;
    }
    let pary = pary_zapytania(request.uri().query());
    let watek = parametr(&pary, "watek").unwrap_or("").to_owned();
    let agent = parametr(&pary, "agent").unwrap_or("").to_owned();
    let wid = if watek.is_empty() { None } else { Some(watek.as_str()) };
    let ag = if agent.is_empty() { None } else { Some(agent.as_str()) };
    let (k, _) = match kontekst(&stan, wid, ag, String::new()).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let kom = komendy_omp(&k).await;
    let lista = katalog(&stan, k.zaplecze, None, kom, &k.agent).await;
    let mut out = Map::new();
    out.insert("zaplecze".to_owned(), Value::String(k.zaplecze.to_owned()));
    out.insert("agent".to_owned(), Value::String(k.agent.clone()));
    out.insert("nazwa".to_owned(), Value::String(k.nazwa.clone()));
    out.insert(
        "komendy".to_owned(),
        Value::Array(lista.into_iter().map(Value::Object).collect()),
    );
    crate::odpowiedz_json(200, &Value::Object(out))
}

/// Nazwa modelu z paska pod rozmową, taka jak w `GET /rozmowy/{id}/licznik`.
#[cfg(test)]
pub(crate) async fn model_pod_rozmowa(
    rej: &crate::rejestr::Rejestr,
    lokalne: crate::lokalne::Lokalne,
    wid: &str,
) -> String {
    let stan = Stan::nowy(rej.clone(), lokalne);
    let Ok((k, _)) = kontekst(&stan, Some(wid), None, String::new()).await else {
        panic!("rozmowa {wid} bez kontekstu");
    };
    vstr(licznik(&stan, &k).await.get("model"))
}

async fn licznik_route(State(stan): State<Stan>, request: Request) -> Response {
    let wid = segment_sciezki(request.uri().path(), 1);
    if wid.contains('/') {
        return domyslny_404();
    }
    if let Some(r) = crate::odmowa_odczytu(request.headers()) {
        return r;
    }
    let (k, _) = match kontekst(&stan, Some(wid.as_str()), None, String::new()).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let d = licznik(&stan, &k).await;
    let mut out = Map::new();
    out.insert("licznik".to_owned(), Value::Object(d));
    crate::odpowiedz_json(200, &Value::Object(out))
}

async fn opcje_rozmowy(State(stan): State<Stan>, request: Request) -> Response {
    let wid = segment_sciezki(request.uri().path(), 1);
    if wid.contains('/') {
        return domyslny_404();
    }
    if let Some(r) = crate::odmowa_odczytu(request.headers()) {
        return r;
    }
    let (k, _) = match kontekst(&stan, Some(wid.as_str()), None, String::new()).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    match opcje(&stan, &k).await {
        Ok(o) => {
            let mut out = Map::new();
            out.insert("opcje".to_owned(), Value::Object(o));
            crate::odpowiedz_json(200, &Value::Object(out))
        }
        Err(r) => r,
    }
}

/// Model startu jest domyślnym modelem profilu. Nie potrzeba licznika wątku ani katalogów dostawców.
/// Czytamy profil niezależnie od pamięci okna licznika (10 min), także po włączeniu lokalnego modelu.
async fn model_startu(stan: &Stan, agent: &str) -> Result<Map<String, Value>, Response> {
    let home = stan.rej.home().to_owned();
    let profil = agent.to_owned();
    let mut d = tokio::task::spawn_blocking(move || okno_modelu(&home, &profil, None))
        .await
        .map_err(|_| blad_wewnetrzny())?;
    if let Some(provider) = d.remove("provider") {
        d.insert("dostawca".into(), provider);
    }
    Ok(d)
}

async fn lista_startu(stan: &Stan, k: &Kontekst) -> Option<Arc<Value>> {
    let odcisk = odcisk_konfiguracji_hermesa(stan, &k.agent);
    let pytaj = || {
        let (stan, k) = (stan.clone(), k.clone());
        async move {
            let o = opcje(&stan, &k).await.ok()?;
            Some(Value::Object(Map::from_iter([("opcje".into(), Value::Object(o))])))
        }
    };
    pamietana_odpowiedz(&stan.pomocnik, RodzajPomocnika::Start, &k.agent, odcisk, pytaj).await
}

async fn opcje_startu(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(r) = crate::odmowa_odczytu(request.headers()) {
        return r;
    }
    let pary = pary_zapytania(request.uri().query());
    let agent = parametr(&pary, "agent").unwrap_or("").to_owned();
    let ag = if agent.is_empty() { None } else { Some(agent.as_str()) };
    let (k, _) = match kontekst(&stan, None, ag, String::new()).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    if parametr(&pary, "tylko") == Some("model") {
        return match model_startu(&stan, &k.agent).await {
            Ok(d) => crate::odpowiedz_json(200, &json!({"opcje": {"model": d.get("model")}})),
            Err(r) => r,
        };
    }
    match lista_startu(&stan, &k).await {
        Some(wynik) => crate::odpowiedz_json(200, &wynik),
        None => blad_wewnetrzny(),
    }
}

/// Odpowiedź komendy o tym kluczu, gdy już się wykonała.
async fn powtorka(stan: &Stan, watek: &str, klucz: &str) -> Result<Option<Value>, Response> {
    let home = stan.rej.home().to_path_buf();
    let (watek, klucz) = (watek.to_owned(), klucz.to_owned());
    let jest = w_tle(move || {
        z_baza(&home, |db, _k| -> Result<Option<Map<String, Value>>, BladAkcji> {
            Ok(db.wpis_po_kluczu_baza(db.polaczenie(), &watek, &klucz)?)
        })
    })
    .await
    .map_err(blad_z_akcji)?;
    Ok(jest.map(|j| odpowiedz_powtorka(&j)))
}

async fn komenda_route(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let naglowki = czesci.headers;
    let body = match czytaj_komende(&naglowki, cialo).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Some((nazwa, args)) = parsuj(&body.tekst) else {
        return crate::blad(
            422,
            "nie_komenda",
            "To nie jest komenda (komenda zaczyna się od „/”).",
            "This is not a command (a command starts with “/”).",
        );
    };
    let watek_val = body.watek.as_deref().filter(|w| !w.is_empty());
    if let Some(w) = watek_val
        && proba::id_watku(w)
    {
        match powtorka(&stan, w, &body.klucz).await {
            Ok(None) => {}
            Ok(Some(v)) => return crate::odpowiedz_json(200, &v),
            Err(r) => return r,
        }
    }
    let agent_val = body.agent.as_deref().filter(|a| !a.is_empty());
    let (mut k, args) = match kontekst(&stan, watek_val, agent_val, args).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    if k.watek.as_ref().is_some_and(|w| prawda(w.get("usuniety_at"))) {
        return crate::blad(409, "w_koszu", W_KOSZU_PL, W_KOSZU_EN);
    }
    let polecenie: String = body
        .tekst
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect();
    let komenda_nazwa = panel_def(&nazwa)
        .map(|d| d.nazwa.to_owned())
        .unwrap_or_else(|| nazwa.clone());
    let mut wspolne = Map::new();
    wspolne.insert("typ".to_owned(), Value::String("komenda".to_owned()));
    wspolne.insert("komenda".to_owned(), Value::String(komenda_nazwa));
    wspolne.insert("polecenie".to_owned(), Value::String(polecenie.clone()));
    k.klucz = body.klucz.clone();
    if k.watek.is_none() {
        return match komenda_raz(&stan, &k, &body, &nazwa, &args, &polecenie, &wspolne).await {
            Ok(v) => crate::odpowiedz_json(200, &v),
            Err(r) => r,
        };
    }
    let wid = k
        .watek
        .as_ref()
        .and_then(|w| w.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let klucz_w = (wid.clone(), body.klucz.clone());
    // Sprawdzenie i wpis pod jedną blokadą: dwa żądania z tym samym kluczem to jedna komenda.
    let tx = Arc::new(watch::channel(None).0);
    let istniejaca = {
        let mut g = stan.w_locie.lock().await;
        let jest = g.get(&klucz_w).map(|tx| tx.subscribe());
        if jest.is_none() {
            g.insert(klucz_w.clone(), tx.clone());
        }
        jest
    };
    if let Some(mut trwa) = istniejaca {
        return match trwa.wait_for(Option::is_some).await.map(|v| v.clone()) {
            Ok(Some(Ok(wartosc))) => crate::odpowiedz_json(200, &wartosc),
            _ => blad_wewnetrzny(),
        };
    }
    // Osobne zadanie: zerwane połączenie nie przerywa komendy w połowie i nie zostawia jej „w toku” na zawsze.
    let praca = tokio::spawn(async move {
        let w_locie = stan.w_locie.clone();
        let wynik = tokio::spawn(async move {
            // Pierwsza komenda mogła skończyć się między sprawdzeniem na początku a wpisem w `w_locie`.
            if let Some(v) = powtorka(&stan, &wid, &body.klucz).await? {
                return Ok(v);
            }
            komenda_raz(&stan, &k, &body, &nazwa, &args, &polecenie, &wspolne).await
        })
        .await
        .unwrap_or_else(|_| Err(blad_wewnetrzny()));
        tx.send_replace(Some(wynik.as_ref().map(Value::clone).map_err(|_| ())));
        w_locie.lock().await.remove(&klucz_w);
        wynik
    });
    match praca.await {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(r)) => r,
        Err(_) => blad_wewnetrzny(),
    }
}

/// Trasy komend bez prefiksu wtyczki: `GET /komendy`, `POST /komendy`, `GET /rozmowy/{wid}/licznik`,
/// `GET /rozmowy/{wid}/opcje` i `GET /opcje`.
pub(crate) fn router(rej: crate::rejestr::Rejestr, lokalne: crate::lokalne::Lokalne) -> Router {
    let home = rej.home().to_path_buf();
    let stan = Stan::nowy(rej, lokalne);
    let dane = zbierz_do_podgrzania(&home);
    przygotuj_cache_startowy(&stan, &dane);
    podgrzej_cache_w_tle(&stan, dane);
    Router::new()
        .route("/komendy", get(lista_komend).post(komenda_route))
        .route("/rozmowy/{wid}/licznik", get(licznik_route))
        .route("/rozmowy/{wid}/opcje", get(opcje_rozmowy))
        .route("/opcje", get(opcje_startu))
        .with_state(stan)
}

#[cfg(all(test, unix))]
mod testy {
    use super::*;

    /// Wybierak modelu na starcie czekał na bramę Hermesa przy każdym wejściu (0,7 s, pod obciążeniem do 8 s).
    #[tokio::test]
    async fn lista_modeli_wraca_z_pamieci_a_brama_odpowiada_w_tle() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let pamiec = Arc::new(Mutex::new(PamiecPomocnika::default()));
        let pytania = Arc::new(AtomicUsize::new(0));
        let pytaj = |odcisk: &str, udane: bool| {
            let (pamiec, pytania, odcisk) = (pamiec.clone(), pytania.clone(), odcisk.to_owned());
            async move {
                let pytanie = move || async move {
                    let n = pytania.fetch_add(1, SeqCst) + 1;
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    udane.then(|| json!(n))
                };
                pamietana_odpowiedz(&pamiec, RodzajPomocnika::Brama, "jarvo", odcisk, pytanie)
                    .await
                    .map(Arc::unwrap_or_clone)
            }
        };
        let postarz = || zablokuj(&pamiec).brama.get_mut("jarvo").unwrap().at -= POMOCNIK_TTL_S + 1.0;
        assert_eq!(pytaj("a", false).await, None);
        assert_eq!(pytaj("a", true).await, Some(json!(2)));
        assert_eq!(pytaj("a", true).await, Some(json!(2)));
        assert_eq!(pytania.load(SeqCst), 2);
        // po TTL stara lista od razu i jedno pytanie w tle, także gdy pyta kilka kart naraz
        postarz();
        assert_eq!(pytaj("a", true).await, Some(json!(2)));
        assert_eq!(pytaj("a", true).await, Some(json!(2)));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(pytania.load(SeqCst), 3);
        assert_eq!(pytaj("a", true).await, Some(json!(3)));
        // brama nie odpowiada: zostaje ostatnia lista
        postarz();
        assert_eq!(pytaj("a", false).await, Some(json!(3)));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(pytaj("a", false).await, Some(json!(3)));
        assert_eq!(pytania.load(SeqCst), 4);
        // zmieniona konfiguracja albo nowy klucz: pyta od nowa
        assert_eq!(pytaj("b", true).await, Some(json!(5)));
    }

    /// Właściciel dodał model w swoim serwerze lokalnym: odcisk plików Jarva bez zmian, lista sprzed godzin.
    #[tokio::test]
    async fn pierwsze_otwarcie_listy_startu_po_ttl_ma_nowy_model() {
        let pamiec = Arc::new(Mutex::new(PamiecPomocnika::default()));
        let pytaj = async |odpowiedz: Option<Value>| {
            let pytanie = || async move { odpowiedz };
            pamietana_odpowiedz(&pamiec, RodzajPomocnika::Start, "jarvo", "a".into(), pytanie)
                .await
                .map(Arc::unwrap_or_clone)
        };
        let lista = |modele: &[&str], niepelne: bool| json!({"opcje": {"modele": modele, "niepelne": niepelne}});
        let (stara, nowa) = (lista(&["a"], false), lista(&["a", "b"], false));
        let postarz = || zablokuj(&pamiec).start.get_mut("jarvo").unwrap().at -= 31.0;
        assert_eq!(pytaj(Some(stara.clone())).await, Some(stara.clone()));
        assert_eq!(pytaj(Some(nowa.clone())).await, Some(stara));
        postarz();
        assert_eq!(pytaj(Some(nowa.clone())).await, Some(nowa.clone()));
        // świeża lista zostaje w pamięci, a awaria bramy nie zabiera ostatniej pełnej
        assert_eq!(pytaj(None).await, Some(nowa.clone()));
        for awaria in [None, Some(lista(&[], true))] {
            postarz();
            assert_eq!(pytaj(awaria).await, Some(nowa.clone()));
        }
    }

    /// Dwie karty otwierają listę naraz: jedno złożenie, obie dostają świeżą.
    #[tokio::test]
    async fn rownoczesne_otwarcia_listy_startu_pytaja_raz() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let pamiec = Arc::new(Mutex::new(PamiecPomocnika::default()));
        let rodzaj = RodzajPomocnika::Start;
        zapamietaj_odpowiedz(&pamiec, rodzaj, "jarvo", "a".into(), Arc::new(json!(0)));
        zablokuj(&pamiec).start.get_mut("jarvo").unwrap().at -= 31.0;
        let pytania = Arc::new(AtomicUsize::new(0));
        let pytaj = async || {
            let pytania = pytania.clone();
            let pytanie = || async move {
                let n = pytania.fetch_add(1, SeqCst) + 1;
                tokio::time::sleep(Duration::from_millis(20)).await;
                Some(json!(n))
            };
            pamietana_odpowiedz(&pamiec, rodzaj, "jarvo", "a".into(), pytanie).await
        };
        let (a, b) = tokio::join!(pytaj(), pytaj());
        assert_eq!((a.as_deref(), b.as_deref()), (Some(&json!(1)), Some(&json!(1))));
        assert_eq!(pytania.load(SeqCst), 1);
    }

    /// Awaria bramy: jedna próba dla wszystkich czekających, a nie kolejka prób.
    #[tokio::test]
    async fn nieudana_lista_startu_obsluguje_wszystkich_czekajacych() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let rodzaj = RodzajPomocnika::Start;
        for awaria in [None, Some(json!({"opcje": {"niepelne": true}}))] {
            let pamiec = Arc::new(Mutex::new(PamiecPomocnika::default()));
            zapamietaj_odpowiedz(&pamiec, rodzaj, "jarvo", "a".into(), Arc::new(json!("ostatnia")));
            zablokuj(&pamiec).start.get_mut("jarvo").unwrap().at -= 31.0;
            let pytania = Arc::new(AtomicUsize::new(0));
            let pytaj = async || {
                let (pytania, awaria) = (pytania.clone(), awaria.clone());
                let pytanie = || async move {
                    pytania.fetch_add(1, SeqCst);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    awaria
                };
                pamietana_odpowiedz(&pamiec, rodzaj, "jarvo", "a".into(), pytanie).await
            };
            let (a, b, c) = tokio::join!(pytaj(), pytaj(), pytaj());
            for w in [a, b, c] {
                assert_eq!(w.as_deref(), Some(&json!("ostatnia")));
            }
            assert_eq!(pytania.load(SeqCst), 1);
        }
    }

    /// Gdy pytający czekał na zamek, weszła inna lista i też zdążyła się zestarzeć: świeża odpowiedź ją zastępuje.
    #[tokio::test]
    async fn po_czekaniu_na_zamek_swieza_lista_startu_zostaje_w_pamieci() {
        let rodzaj = RodzajPomocnika::Start;
        let pamiec = Arc::new(Mutex::new(PamiecPomocnika::default()));
        let stara = |model: &str| {
            zapamietaj_odpowiedz(&pamiec, rodzaj, "jarvo", "a".into(), Arc::new(json!(model)));
            zablokuj(&pamiec).start.get_mut("jarvo").unwrap().at -= 31.0;
        };
        stara("pierwsza");
        let zamek = zablokuj(&pamiec).start["jarvo"].zamek.clone();
        let zajety = zamek.lock().await;
        let pytanie = || async { Some(json!("swieza")) };
        let czekajacy = pamietana_odpowiedz(&pamiec, rodzaj, "jarvo", "a".into(), pytanie);
        let (wynik, ()) = tokio::join!(czekajacy, async {
            stara("druga");
            drop(zajety);
        });
        assert_eq!(wynik.as_deref(), Some(&json!("swieza")));
        assert_eq!(*zablokuj(&pamiec).start["jarvo"].wynik, json!("swieza"));
    }

    /// Konfiguracja zmieniła się albo lista weszła na nowo, gdy starsze pytanie jeszcze trwało.
    #[tokio::test]
    async fn spozniona_lista_startu_nie_zastepuje_nowszej() {
        let rodzaj = RodzajPomocnika::Start;
        for odcisk in ["a", "b"] {
            let pamiec = Arc::new(Mutex::new(PamiecPomocnika::default()));
            let zapisz = |odcisk: &str, model: &str| {
                zapamietaj_odpowiedz(&pamiec, rodzaj, "jarvo", odcisk.into(), Arc::new(json!(model)));
            };
            zapisz("a", "pierwszy");
            zablokuj(&pamiec).start.get_mut("jarvo").unwrap().at -= 31.0;
            let pytanie = || {
                zapisz(odcisk, "nowszy");
                async { Some(json!("spozniony")) }
            };
            pamietana_odpowiedz(&pamiec, rodzaj, "jarvo", "a".into(), pytanie).await;
            let g = zablokuj(&pamiec);
            assert_eq!(*g.start["jarvo"].wynik, json!("nowszy"));
            assert_eq!(g.start["jarvo"].odcisk, odcisk);
        }
    }

    #[tokio::test]
    async fn spoznione_odswiezenie_nie_cofa_recznego_wyboru() {
        let rodzaj = RodzajPomocnika::Brama;
        for odpowiedz in [Some(json!("stary")), None] {
            let pamiec = Arc::new(Mutex::new(PamiecPomocnika::default()));
            let zapisz = |model: &str| {
                zapamietaj_odpowiedz(&pamiec, rodzaj, "jarvo", "a".into(), Arc::new(json!(model)));
            };
            zapisz("pierwszy");
            zablokuj(&pamiec).brama.get_mut("jarvo").unwrap().at -= POMOCNIK_TTL_S + 1.0;
            let (wznow, czekaj) = tokio::sync::oneshot::channel();
            let (koniec, zakonczono) = tokio::sync::oneshot::channel();
            let pytanie = move || async move {
                czekaj.await.unwrap();
                koniec.send(()).unwrap();
                odpowiedz
            };
            let stary = pamietana_odpowiedz(&pamiec, rodzaj, "jarvo", "a".into(), pytanie).await;
            assert_eq!(stary.as_deref(), Some(&json!("pierwszy")));
            zapisz("wybrany");
            let kiedy = zablokuj(&pamiec).brama["jarvo"].at;
            wznow.send(()).unwrap();
            zakonczono.await.unwrap();
            let g = zablokuj(&pamiec);
            assert_eq!(*g.brama["jarvo"].wynik, json!("wybrany"));
            assert_eq!(g.brama["jarvo"].at, kiedy);
        }
    }

    #[tokio::test]
    async fn start_bierze_tylko_model_i_widzi_zmiane_profilu_bez_czekania_na_ttl() {
        let proba = Proba::nowa();
        let home = proba.kat.path();
        let flota = home.join("plugins/jarvo-hq/dashboard");
        let profil = home.join("profiles/jarvo");
        std::fs::create_dir_all(&flota).unwrap();
        std::fs::create_dir_all(&profil).unwrap();
        std::fs::write(flota.join("fleet.json"), r#"{"agents": [{"name": "jarvo"}]}"#).unwrap();
        let mut stan = proba.stan;
        let lokalny = home.join("local-ai.json");
        stan.plik_lokalnego = Some(lokalny.clone());
        let odcisk = || odcisk_konfiguracji_hermesa(&stan, "jarvo");
        let pytaj = async |model: &str| {
            let req = Request::get("/opcje?agent=jarvo&tylko=model")
                .body(Body::empty())
                .unwrap();
            let odp = opcje_startu(State(stan.clone()), req).await;
            assert_eq!(odp.status(), StatusCode::OK);
            let dane = axum::body::to_bytes(odp.into_body(), 256).await.unwrap();
            let v: Value = serde_json::from_slice(&dane).unwrap();
            assert_eq!(v, json!({"opcje":{"model":model}}));
        };
        let mut stary = odcisk();
        for model in ["pierwszy", "nowy"] {
            std::fs::write(profil.join("config.yaml"), format!("model:\n  default: {model}\n")).unwrap();
            pytaj(model).await;
            assert_ne!(stary, odcisk());
            stary = odcisk();
        }
        std::fs::write(lokalny, r#"{"wlaczony":true}"#).unwrap();
        assert_ne!(stary, odcisk());
        let g = zablokuj(&stan.pomocnik);
        assert!(g.brama.is_empty() && g.start.is_empty());
    }

    #[test]
    fn prompt_z_ostatniego_wywolania_sesji_w_ogonie_logu() {
        let kat = tempfile::tempdir().unwrap();
        let home = kat.path();
        let flota = home.join("plugins/jarvo-hq/dashboard");
        let logi = home.join("profiles/jarvo/logs");
        std::fs::create_dir_all(&flota).unwrap();
        std::fs::create_dir_all(&logi).unwrap();
        std::fs::write(flota.join("fleet.json"), r#"{"agents": [{"name": "jarvo"}]}"#).unwrap();
        let log = logi.join("agent.log");
        assert_eq!(prompt_z_logu(home, "jarvo", "a"), 0);
        std::fs::write(
            &log,
            "[a] API call #1: model=m in=50\n[a] API call #2: model=m in=695313 out=4\n[b] API call #3: model=m in=12\n",
        )
        .unwrap();
        assert_eq!(prompt_z_logu(home, "jarvo", "a"), 695_313);
        assert_eq!(prompt_z_logu(home, "jarvo", "b"), 12);
        assert_eq!(prompt_z_logu(home, "jarvo", ""), 0);
        assert_eq!(prompt_z_logu(home, "obcy", "a"), 0);
        // wywołanie sprzed ogona nie jest bieżącym rozmiarem rozmowy
        let ogon = "x".repeat(LOG_PROMPT_OGON as usize);
        std::fs::write(&log, format!("[a] API call #3: model=m in=1\n{ogon}")).unwrap();
        assert_eq!(prompt_z_logu(home, "jarvo", "a"), 0);
    }

    /// Rozmowa z agentem omp, którego własna komenda `/licz` dopisuje linię i pracuje sekundę.
    struct Proba {
        kat: tempfile::TempDir,
        stan: Stan,
        watek: String,
    }

    impl Proba {
        fn nowa() -> Self {
            let kat = tempfile::tempdir_in(std::env::var("HOME").unwrap()).unwrap();
            let p = |s: &str| kat.path().join(s);
            std::fs::create_dir_all(p("jarvo/konfig")).unwrap();
            std::fs::create_dir_all(p("sesje")).unwrap();
            let skrypt = format!("echo x >> '{}'; sleep 1; echo policzone", p("ile").display());
            let sesje = json!({"op": {"nazwa": "Operator", "skrzynka": p("skrzynka"), "panel": {"zaplecze": "omp",
                "sesje": p("sesje"), "sesja": "01a13b13-14db", "komendy": {"licz": {"polecenie": ["sh", "-c", skrypt]}}}}});
            std::fs::write(p("jarvo/konfig/sesje.json"), sesje.to_string()).unwrap();
            let home = kat.path().to_path_buf();
            let hub = crate::strumien::Hub::default();
            let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
            let brama = crate::brama::Brama::z_profilami(home.clone());
            let rej = crate::rejestr::Rejestr::nowy(home, hub, brama, lokalne.clone());
            rej.omp_synchronizuj();
            let watek = {
                let db = rej.db().unwrap();
                vstr(db.rozmowca(db.polaczenie(), "s:op").unwrap().unwrap().get("watek_id"))
            };
            Proba {
                kat,
                stan: Stan::nowy(rej, lokalne),
                watek,
            }
        }

        fn wpis_trwa(&self, klucz: &str, od: f64) -> Value {
            let db = self.stan.rej.db().unwrap();
            let mut k = KontekstDb {
                ot: &mut crate::rozmowy::System,
                przerwanie: &mut || Ok(()),
            };
            let d = json!({"typ": "komenda", "komenda": "compact", "polecenie": "/compact", "agent": "s:op",
                           "trwa": true, "start_at": od});
            let wpis = db
                .dodaj_wpis(
                    &mut k,
                    &self.watek,
                    "system",
                    "/compact",
                    "",
                    &[],
                    "jarvo",
                    &[],
                    &[],
                    d.as_object().unwrap(),
                    Some(klucz),
                    Some(od),
                )
                .unwrap();
            json!({"pozycje": [{"rodzaj": "system", "wpis": wpis}]})
        }

        fn wyslij(&self) -> tokio::task::JoinHandle<Response> {
            let cialo = json!({"tekst": "/licz", "watek": self.watek, "klucz": "k1"}).to_string();
            let zadanie = Request::builder()
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(cialo))
                .unwrap();
            tokio::spawn(komenda_route(State(self.stan.clone()), zadanie))
        }

        fn ile(&self) -> usize {
            std::fs::read_to_string(self.kat.path().join("ile"))
                .unwrap_or_default()
                .lines()
                .count()
        }
    }

    async fn tresc(zadanie: tokio::task::JoinHandle<Response>) -> String {
        let odp = tokio::time::timeout(Duration::from_secs(8), zadanie)
            .await
            .expect("komenda czeka bez końca")
            .unwrap();
        String::from_utf8(axum::body::to_bytes(odp.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap()
    }

    #[tokio::test]
    async fn licznik_rozmowy_probnej_pokazuje_wybrany_model() {
        let p = Proba::nowa();
        let flota = fleet_file(p.kat.path());
        std::fs::create_dir_all(flota.parent().unwrap()).unwrap();
        std::fs::write(flota, r#"{"agents": [{"name": "jarvo"}]}"#).unwrap();
        let db = p.stan.rej.db().unwrap();
        let w =
            crate::rejestr::z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, true)).unwrap();
        let wid = vstr(w.get("id"));
        let model = json!({"model": "gpt-6.3-astra", "provider": "openai-codex"});
        crate::rejestr::z_k(|k| db.ustaw_model_czlonka(k, &wid, "jarvo", model.as_object())).unwrap();
        let zadanie = Request::builder()
            .uri(format!("/rozmowy/{wid}/licznik"))
            .body(Body::empty())
            .unwrap();
        let odp = licznik_route(State(p.stan), zadanie).await;
        assert_eq!(odp.status(), StatusCode::OK);
        let dane = axum::body::to_bytes(odp.into_body(), 1 << 20).await.unwrap();
        let d: Value = serde_json::from_slice(&dane).unwrap();
        assert_eq!(d["licznik"]["model"], model["model"]);
    }

    #[tokio::test]
    async fn przeglad_322_odmowa_rpc_ma_pierwszenstwo_przed_pozniejsza_kompresja() {
        let p = Proba::nowa();
        let czas = chrono::DateTime::parse_from_rfc3339("2026-12-27T18:15:07Z")
            .unwrap()
            .timestamp() as f64;
        let home = p.kat.path();
        let wpis = json!({"type": "compaction", "id": "a", "parentId": null, "timestamp": "2026-12-27T18:15:07Z",
                          "tokensBefore": 90000, "tokensAfter": 10000});
        std::fs::write(home.join("sesje/test_01a13b13-14db.jsonl"), format!("{wpis}\n")).unwrap();
        hq_omp_sesje::zapisz_atomowo(
            &home.join("skrzynka/komendy/zrobione/odmowa.json"),
            &json!({"stan": "blad", "blad": "RPC denied", "koniec": "2026-12-27T18:15:06Z"}),
        )
        .unwrap();
        hq_omp_sesje::zapisz_atomowo(
            &home.join("skrzynka/komendy/zerwana.json"),
            &json!({"nazwa": "compact", "czas": "2026-12-27T18:15:04Z", "stan": "pracuje", "skrzynka_pid": 0}),
        )
        .unwrap();
        for klucz in ["odmowa", "zerwana", "utrata"] {
            let mut strona = p.wpis_trwa(klucz, czas - 3.0);
            odtworz_komendy(&p.stan.rej, &p.watek, &mut strona).unwrap();
            let d = &strona["pozycje"][0]["wpis"]["dane"];
            assert_eq!(d["ok"], false, "{klucz}");
            assert!(d.get("kompresja").is_none());
            if klucz == "odmowa" {
                assert!(d["wynik"].as_str().unwrap().contains("RPC denied"));
                assert!(d["wynik_en"].as_str().unwrap().contains("RPC denied"));
            } else {
                assert!(d["wynik"].as_str().unwrap().contains("Brak potwierdzenia"));
                assert!(d["wynik_en"].as_str().unwrap().contains("not confirmed"));
            }
        }
    }

    #[tokio::test]
    async fn kompresja_przed_koncem_tury_podmienia_wpis_w_otwartej_rozmowie() {
        use futures_util::StreamExt;
        let p = Proba::nowa();
        let home = p.kat.path();
        let pid = std::process::id();
        let stan = json!({"rpc": {"pid": pid, "skrzynka": pid}, "tura": {"id": "t1", "pid": pid}});
        hq_omp_sesje::zapisz_atomowo(&home.join("skrzynka/stan.json"), &stan).unwrap();
        hq_omp_sesje::zapisz_atomowo(&home.join("skrzynka/licznik.json"), &json!({"okno": 100000})).unwrap();
        let req = Request::builder()
            .method("POST")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"tekst": "/compact", "watek": p.watek, "klucz": "komp"}).to_string(),
            ))
            .unwrap();
        let odp = tresc(tokio::spawn(komenda_route(State(p.stan.clone()), req))).await;
        let start: Value = serde_json::from_str(&odp).unwrap();
        assert_eq!(start["wpis"]["dane"]["trwa"], true);
        let mut strumien = p
            .stan
            .rej
            .hub()
            .polacz("proba", [&p.watek], None)
            .strumien()
            .into_data_stream();
        let komp = json!({"type": "compaction", "id": "a", "parentId": null,
                          "timestamp": chrono::Utc::now().to_rfc3339(), "tokensBefore": 90000, "tokensAfter": 10000});
        std::fs::write(home.join("sesje/test_01a13b13-14db.jsonl"), format!("{komp}\n")).unwrap();
        let koniec: Value = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let b = strumien.next().await.unwrap().unwrap();
                if let Some((_, dane)) = std::str::from_utf8(&b).unwrap().split_once("event: watek.wpis\ndata: ") {
                    break serde_json::from_str(dane).unwrap();
                }
            }
        })
        .await
        .expect("brak wyniku przed końcem tury");
        assert_eq!(koniec["wpis"]["id"], start["wpis"]["id"]);
        assert!(koniec["wpis"]["dane"].get("trwa").is_none());
        assert_eq!(koniec["wpis"]["dane"]["kompresja"]["procent"], 10.0);
    }

    #[tokio::test]
    async fn przeglad_322_awaria_odczytu_nie_konczy_komendy() {
        let p = Proba::nowa();
        let mut strona = p.wpis_trwa("awaria", czas_systemowy());
        let konfig = p.kat.path().join("jarvo/konfig/sesje.json");
        let kopia = konfig.with_extension("kopia");
        std::fs::rename(&konfig, &kopia).unwrap();
        odtworz_komendy(&p.stan.rej, &p.watek, &mut strona).unwrap();
        assert_eq!(strona["pozycje"][0]["wpis"]["dane"]["trwa"], true);
        std::fs::rename(&kopia, &konfig).unwrap();
        let w = hq_omp_sesje::wpisy_do_komend(p.kat.path()).unwrap().remove(0).1;
        let obserwacja = Obserwacja::zacznij(&p.stan.rej, &w, "compact").unwrap();
        odtworz_komendy(&p.stan.rej, &p.watek, &mut strona).unwrap();
        assert_eq!(strona["pozycje"][0]["wpis"]["dane"]["trwa"], true);
        drop(obserwacja);
        let wynik = p.kat.path().join("skrzynka/komendy/zrobione/awaria.json");
        std::fs::create_dir_all(&wynik).unwrap();
        odtworz_komendy(&p.stan.rej, &p.watek, &mut strona).unwrap();
        assert_eq!(strona["pozycje"][0]["wpis"]["dane"]["trwa"], true);
        std::fs::remove_dir(&wynik).unwrap();
        hq_omp_sesje::zapisz_atomowo(&wynik, &json!({"stan":"gotowe", "wynik":"ok"})).unwrap();
        odtworz_komendy(&p.stan.rej, &p.watek, &mut strona).unwrap();
        assert_eq!(strona["pozycje"][0]["wpis"]["dane"]["ok"], true);
    }

    #[tokio::test]
    async fn odczyt_osi_po_restarcie_odzyskuje_kompresje_i_zamyka_zgubione_komendy() {
        use tower::ServiceExt;
        let p = Proba::nowa();
        let home = p.kat.path();
        let czas = chrono::DateTime::parse_from_rfc3339("2026-12-27T18:15:07Z")
            .unwrap()
            .timestamp() as f64;
        let sesja = home.join("sesje/test_01a13b13-14db.jsonl");
        let wpis = json!({"type": "compaction", "id": "a", "parentId": null, "timestamp": "2026-12-27T18:15:07Z",
                          "tokensBefore": 90000, "tokensAfter": 10000});
        std::fs::write(sesja, format!("{wpis}\n")).unwrap();
        hq_omp_sesje::zapisz_atomowo(&home.join("skrzynka/licznik.json"), &json!({"okno": 100000})).unwrap();
        // Zlecenie `a` czekało w skrzynce, gdy panel nie działał; po `b` i `c` nie został żaden plik.
        hq_omp_sesje::zapisz_atomowo(
            &home.join("skrzynka/komendy/a.json"),
            &json!({"nazwa": "compact", "czas": "2026-12-27T18:15:06Z", "stan": "kolejka"}),
        )
        .unwrap();
        let db = p.stan.rej.db().unwrap();
        let mut k = KontekstDb {
            ot: &mut crate::rozmowy::System,
            przerwanie: &mut || Ok(()),
        };
        for (klucz, nazwa, at) in [
            ("a", "compact", czas - 1.0),
            ("b", "compact", czas + 1.0),
            ("c", "licz", czas + 2.0),
        ] {
            let tekst = format!("/{nazwa}");
            let d = json!({"typ": "komenda", "komenda": nazwa, "polecenie": tekst, "agent": "s:op", "trwa": true});
            db.dodaj_wpis(
                &mut k,
                &p.watek,
                "system",
                &tekst,
                "",
                &[],
                "jarvo",
                &[],
                &[],
                d.as_object().unwrap(),
                Some(klucz),
                Some(at),
            )
            .unwrap();
        }
        let app = crate::os_rozmowy::router(home.to_path_buf(), (*p.stan.rej).clone());
        let req = Request::builder()
            .uri(format!("/rozmowy/{}/os", p.watek))
            .body(Body::empty())
            .unwrap();
        let odp = app.oneshot(req).await.unwrap();
        assert_eq!(odp.status(), StatusCode::OK);
        let dane = axum::body::to_bytes(odp.into_body(), 1 << 20).await.unwrap();
        let strona: Value = serde_json::from_slice(&dane).unwrap();
        for klucz in ["a", "b", "c"] {
            let zapis = db
                .wpis_po_kluczu_baza(db.polaczenie(), &p.watek, klucz)
                .unwrap()
                .unwrap();
            let x = strona["pozycje"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["id"] == zapis["id"])
                .unwrap();
            let d = &x["wpis"]["dane"];
            assert_eq!(d, &zapis["dane"]);
            assert!(d.get("trwa").is_none());
            if klucz == "a" {
                assert_eq!(d["koniec_at"], czas);
                assert_eq!(
                    d["wynik"],
                    "Kontekst skompresowany: 90 000 → 10 000 tokenów (10,0% okna)."
                );
                assert_eq!(
                    d["wynik_en"],
                    "Context compacted: 90 000 → 10 000 tokens (10.0% of the window)."
                );
            } else {
                assert_eq!(d["ok"], false);
                assert_eq!(d["ponow"], true);
                assert!(d["wynik"].as_str().unwrap().contains("ponownie"));
                assert!(d["wynik_en"].as_str().unwrap().contains("try again"));
            }
        }
        assert_eq!(p.ile(), 0);
    }

    #[tokio::test]
    async fn przeglad_322_chwilowy_brak_pliku_podczas_oczekiwania() {
        let p = Proba::nowa();
        let mut w = Wpis::nowy("op", "Operator");
        w.skrzynka = Some(p.kat.path().join("skrzynka"));
        let zadanie = czekaj_na_komende(&w, "chwila", "compact", czas_systemowy(), Some(2.0));
        tokio::pin!(zadanie);
        assert!(
            tokio::time::timeout(Duration::from_millis(100), &mut zadanie)
                .await
                .is_err()
        );
        let plik = p.kat.path().join("skrzynka/komendy/zrobione/chwila.json");
        hq_omp_sesje::zapisz_atomowo(&plik, &json!({"stan":"gotowe", "wynik":"ok"})).unwrap();
        assert!(zadanie.await.unwrap().ok);
    }

    #[tokio::test]
    async fn po_zerwaniu_polaczenia_powtorka_dostaje_wynik_tej_samej_komendy() {
        let p = Proba::nowa();
        let zerwane = p.wyslij();
        while p.ile() == 0 {
            assert!(!zerwane.is_finished());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        zerwane.abort();
        let _ = zerwane.await;
        assert!(tresc(p.wyslij()).await.contains("policzone"));
        assert_eq!(p.ile(), 1);
        assert!(p.stan.w_locie.lock().await.is_empty());
    }

    #[tokio::test]
    async fn dwa_zadania_z_tym_samym_kluczem_to_jedna_komenda() {
        let p = Proba::nowa();
        // blokada trzyma oba żądania w tym samym miejscu, więc ruszają razem
        let blokada = p.stan.w_locie.clone().lock_owned().await;
        let (a, b) = (p.wyslij(), p.wyslij());
        tokio::time::sleep(Duration::from_millis(700)).await;
        drop(blokada);
        assert!(tresc(a).await.contains("policzone") && tresc(b).await.contains("policzone"));
        assert_eq!(p.ile(), 1);
    }
}
