//! Modele na tym komputerze w panelu Jarva (hq/plugin/lokalne.py + trasy z trasy_aplikacji.py):
//! `GET/POST /app/lokalne`, `GET /app/lokalne/plan`, `GET /app/lokalne/hf`, `POST /app/lokalne/zainstaluj`
//! i `POST /app/lokalne/uruchom`. Ścieżki bez prefiksu wtyczki; rodzic dokłada prefiks, klucz panelu i globalny
//! CSRF zapisu. `home` to korzeń danych Hermesa (`HERMES_HOME`), katalog Jarva z `JARVO_DATA_DIR` albo `home/jarvo`.
//! Wykrywanie serwerów i podpięcie działają bez Pythona; instalacja modelu idzie przez `jarvo local-ai zainstaluj`
//! z PATH, a plan, Hugging Face i uruchomienie mają własną logikę w Ruście. `router` zwraca też uchwyt
//! `Lokalne` (Clone) z metodami serwerów, rozmiarów, trybu lekkiego i metryk; ten sam stan widzi `komendy.rs`.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::to_bytes;
use axum::extract::{RawQuery, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use jarvo_rdzen::fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, wczytaj_json, zaokraglij};
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::fundament::tekst as ftekst;
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::hq_prace;
use jarvo_rdzen::manifest;
use jarvo_rdzen::otoczenie::Proces;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::sciezki::{self, Uklad};
use jarvo_rdzen::system;
use percent_encoding::percent_decode_str;
use regex::Regex;
use serde_json::{Map, Value};
use serde_yaml::Value as Yaml;
use url::form_urlencoded;

const PORTY: [(u16, &str); 7] = [
    (8080, "llama-server"),
    (8091, "MLX"),
    (9931, "llama-server"),
    (11434, "Ollama"),
    (1234, "LM Studio"),
    (8000, "vLLM"),
    (18080, "llama-swap"),
];
const DOSTAWCA: &str = "local-ai";
const CZAS_WYKRYCIA_S: f64 = 0.5;
const PAMIEC_S: f64 = 45.0;
const CZAS_SPRAWDZENIA_S: f64 = 5.0;
const MODELE_MAKS: usize = 200;
const ODPOWIEDZ_MAKS: usize = 2_000_000;
const KLUCZ_ENV: &str = "LOCAL_AI_API_KEY";
const PORT: u16 = 8080;
const ADRES: &str = "http://127.0.0.1:8080/v1";
const PLIK_USLUGI: &str = "llama-server.json";
const PLIK_LOCAL_AI: &str = "local-ai.json";
const NAZWA: &str = "Local AI";
const KONTEKST_MIN: i64 = 65536;
const LIMIT_PROBY_ODPOWIEDZI_S: f64 = 60.0;
const OKNA: [i64; 3] = [262144, 131072, KONTEKST_MIN];
const ZAJETE_MAKS_GB: f64 = 1.5;
const WOLNE_ZMIERZONE_MIN_GB: f64 = 0.01;
const HF_HOST: &str = "huggingface.co";
const HF_ODPOWIEDZ_MAKS: usize = 10_000_000;
const ZNACZNIK_MODELU: &str = ".jarvo-model.json";
const PROFIL_LEKKI: &str = "jarvo-lekki";
const WTYCZKA_STYLU: &str = "jarvo-styl";
const TYPY_KV: [(&str, f64); 3] = [("q4_0", 4.5 / 16.0), ("q8_0", 8.5 / 16.0), ("f16", 1.0)];
const TYPY_KV_MLX: [(&str, f64, &[&str]); 3] = [
    ("q4_0", 0.25, &["--kv-bits", "4"]),
    ("q8_0", 0.5, &["--kv-bits", "8"]),
    ("f16", 1.0, &[]),
];
const KOLEJNOSC_8B: [&str; 3] = ["qwen3-8b", "qwen3-4b", "qwen3-1-7b"];
const KOLEJNOSC_4B: [&str; 2] = ["qwen3-4b", "qwen3-1-7b"];
const SOUL: &str = "# Jarvo (tryb lekki)\n\n\
Jesteś Jarvo, osobistym asystentem właściciela w aplikacji Jarvo.\n\
Odpowiadasz po polsku (albo w języku wiadomości właściciela), krótko, rzeczowo i naturalnie.\n\
Działasz w trybie lekkim na lokalnym modelu: odpowiadasz bezpośrednio na pytania, pomagasz myśleć,\n\
redagować i planować, bez uruchamiania narzędzi i bez delegowania zadań do innych agentów floty.\n\
Gdy właściciel prosi o pracę floty, operacje na plikach, terminalu, ekranie lub w internecie,\n\
napisz wprost jednym zdaniem, że wymaga to przełączenia na tryb pełny (`/tryb pelny`) albo modelu w chmurze.\n";
const WSKAZOWKA_PLATFORMY: &str = "Rozmawiasz z właścicielem w aplikacji Jarvo (Markdown działa).";
const KLUCZ_API_RE: &str = r"^API_SERVER_KEY=.{16,}";
const LOCAL_KEY_RE: &str = r"^LOCAL_AI_API_KEY=(.+)$";
const PROSTY_KLUCZ_RE: &str = r"^[A-Za-z0-9_.-]+$";
const HF_NAZWA_RE: &str = r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$";
const HF_REW_RE: &str = r"^[A-Za-z0-9._-]{1,128}$";
const HF_KWANT_ARG_RE: &str = r"^[A-Za-z0-9._-]{1,64}$";
const HF_SHA256_RE: &str = r"^[0-9a-f]{64}$";
const HF_PODZIAL_WZOR: &str = r"(?i)^(.+)-(\d{5})-of-(\d{5})\.gguf$";
const HF_KWANT_WZOR: &str = r"(?i)(?:^|[-_. /])((?:UD-)?(?:IQ[1-4]_(?:XXS|XS|S|M|NL)|Q[2-8]_(?:K_(?:XXS|XS|S|M|L|XL)|K|0|1)|TQ[12]_0|MXFP4(?:_MOE)?|BF16|F16|F32))(?:$|[-_. /])";
const HF_MOE_WZOR: &str =
    r"(?i)(?:^|[-_./])(?:a\d+(?:\.\d+)?b|\d+x\d+(?:\.\d+)?b|\d+e|moe|mixtral|gpt-oss)(?:$|[-_./])";
const MLX_KWANT_WZOR: &str = r"(?i)(?:^|[-_. /])(\d+bit|bf16|fp16|f16)(?:$|[-_. /])";
const HF_MLX_PLIKI_ROZSZ: [&str; 7] = [".safetensors", ".json", ".txt", ".jinja", ".model", ".tiktoken", ".spm"];
const HF_MLX_POMIN_NAZWY: [&str; 8] = [
    "readme.md",
    "license",
    "license.txt",
    "license.md",
    "notice",
    ".gitattributes",
    ".gitignore",
    "",
];
const HF_NIE_MODEL: [&str; 7] = [
    "datasets",
    "spaces",
    "models",
    "docs",
    "settings",
    "organizations",
    "api",
];
const NEVER_SHARED: [&str; 3] = [
    "API_SERVER_KEY",
    "HERMES_DASHBOARD_BASIC_AUTH_PASSWORD",
    "SUDO_PASSWORD",
];
const SHARE_SUFFIXES: [&str; 6] = [
    "_API_KEY",
    "_API_TOKEN",
    "_BASE_URL",
    "_API_URL",
    "_ACCESS_KEY",
    "_SECRET_KEY",
];
const SHARE_BEGIN: &str =
    "# >>> Jarvo: klucze wspólne z głównego .env (zarządzane automatycznie, nie edytuj tego bloku)";
const SHARE_END: &str = "# <<< Jarvo: klucze wspólne";
const SHARE_STATE: &str = ".jarvo-shared-keys.json";

const BLEDY_BRAK_INSTALACJI_PL: &str =
    "Ta instalacja nie ma kodu Jarva do zapisu ustawień modelu (testy albo brak instalacji).";
const BLEDY_BRAK_INSTALACJI_EN: &str =
    "This installation has no Jarvo code to save model settings (container or tests).";

#[derive(Debug, Clone)]
struct BladLokalnego {
    kod: &'static str,
    pl: String,
    en: String,
}

impl BladLokalnego {
    fn nowy(kod: &'static str, adres: &str) -> Self {
        let (pl, en) = bledy_lokalnego(kod);
        BladLokalnego {
            kod,
            pl: pl.replace("{adres}", adres),
            en: en.replace("{adres}", adres),
        }
    }

    fn brak_instalacji() -> Self {
        BladLokalnego::nowy("brak_instalacji", "")
    }
}

fn bledy_lokalnego(kod: &str) -> (&'static str, &'static str) {
    match kod {
        "zly_adres" => (
            "To nie jest adres serwera modelu. Wpisz na przykład http://127.0.0.1:8080/v1.",
            "This is not a model server address. Enter for example http://127.0.0.1:8080/v1.",
        ),
        "adres_zewnetrzny" => (
            "Bez https łączę się tylko z tym komputerem i siecią prywatną (Tailscale, 192.168.x.x, \
             10.x.x.x). Inny adres podaj z https.",
            "Without https I only connect to this computer and the private network (Tailscale, \
             192.168.x.x, 10.x.x.x). Give any other address with https.",
        ),
        "brak_serwera" => (
            "Pod {adres} nic nie odpowiada. Sprawdź, czy serwer modelu działa (np. llama-server --port 8080).",
            "Nothing answers at {adres}. Check that the model server is running (e.g. llama-server --port 8080).",
        ),
        "klucz" => (
            "Serwer pod {adres} nie wpuszcza bez klucza albo odrzucił ten klucz. Wpisz klucz API serwera.",
            "The server at {adres} needs a key or rejected this one. Enter the server's API key.",
        ),
        "nie_openai" => (
            "Pod {adres} działa coś innego niż API zgodne z OpenAI (nie ma listy /models).",
            "Something other than an OpenAI compatible API runs at {adres} (no /models list).",
        ),
        "brak_modeli" => (
            "Serwer pod {adres} odpowiada, ale nie ma żadnego modelu. Wczytaj model i spróbuj jeszcze raz.",
            "The server at {adres} answers but has no model. Load a model and try again.",
        ),
        "brak_instalacji" => (BLEDY_BRAK_INSTALACJI_PL, BLEDY_BRAK_INSTALACJI_EN),
        _ => (BLEDY_BRAK_INSTALACJI_PL, BLEDY_BRAK_INSTALACJI_EN),
    }
}

fn restart_zdanie(wynik: &str) -> (&'static str, &'static str) {
    let (pl, en) = match wynik {
        "zrestartowana" => (
            "Brama Jarva wstała na nowo z tym serwerem: modele działają od następnej wiadomości.",
            "Jarvo's gateway restarted with this server: the models work from the next message.",
        ),
        "bez_zmian" => ("Ten serwer był już podłączony.", "This server was already connected."),
        "nie_dziala" => (
            "Brama Jarva teraz nie działa: modele zadziałają, gdy wstanie.",
            "Jarvo's gateway is not running: the models work once it starts.",
        ),
        "bez_nadzorcy" => (
            "Brama Jarva działa bez nadzorcy: modele zadziałają po jej restarcie.",
            "Jarvo's gateway runs without the supervisor: the models work after it restarts.",
        ),
        "karty" => (
            "Agenci teraz pracują ({opis}), więc brama zostaje bez restartu. Modele zadziałają po jej następnym \
             restarcie.",
            "Agents are working ({opis}), so the gateway is not restarted. The models work after its next restart.",
        ),
        "praca" => (
            "Agenci teraz pracują ({opis}), więc brama zostaje bez restartu. Modele zadziałają po jej następnym \
             restarcie.",
            "Agents are working ({opis}), so the gateway is not restarted. The models work after its next restart.",
        ),
        "nie_sprawdze" => (
            "Nie sprawdziłem pracy agentów, więc brama zostaje bez restartu. Modele zadziałają po jej następnym \
             restarcie.",
            "I could not check the agents' work, so the gateway is not restarted. The models work after its next \
             restart.",
        ),
        _ => (
            "Restart bramy się nie udał ({opis}). Modele zadziałają po jej następnym restarcie.",
            "The gateway restart failed ({opis}). The models work after its next restart.",
        ),
    };
    (pl, en)
}

#[derive(Debug, Clone)]
struct BladInstalacji {
    kod: String,
    pl: String,
    en: String,
}

impl BladInstalacji {
    fn nowy(kod: &str, pl: &str, en: &str) -> Self {
        BladInstalacji {
            kod: kod.to_owned(),
            pl: pl.to_owned(),
            en: if en.is_empty() { pl.to_owned() } else { en.to_owned() },
        }
    }
}

#[derive(Debug)]
enum BladAkcji {
    Lokalny(BladLokalnego),
    Instalacji(BladInstalacji),
    Wewnetrzny,
}

impl From<BladLokalnego> for BladAkcji {
    fn from(b: BladLokalnego) -> Self {
        BladAkcji::Lokalny(b)
    }
}

impl From<BladInstalacji> for BladAkcji {
    fn from(b: BladInstalacji) -> Self {
        BladAkcji::Instalacji(b)
    }
}

struct Stan {
    home: PathBuf,
    #[allow(dead_code)]
    _hub: crate::strumien::Hub,
    app: Option<PathBuf>,
    dostepne: bool,
    jarvo_dir: PathBuf,
    http: reqwest::Client,
    serwery_cache: Mutex<Option<(Instant, Vec<Value>)>>,
    serwery_zamek: tokio::sync::Mutex<()>,
    rozmiary_cache: Mutex<Option<(Instant, Map<String, Value>)>>,
    plan_cache: Mutex<Option<(Instant, Value)>>,
    instalacja: Mutex<Value>,
    podlacz_zamek: tokio::sync::Mutex<()>,
}

impl Stan {
    fn nowy(home: PathBuf, hub: crate::strumien::Hub) -> Self {
        let home = system::pathlib(home.as_os_str());
        let jarvo_dir = hq_hq_core::jarvo_dir(&home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
        let root = std::env::var_os("JARVO_ROOT").filter(|v| !v.is_empty());
        let app_raw = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty());
        let app = match (root, app_raw) {
            (Some(_), Some(raw)) => {
                let p = PathBuf::from(raw);
                if p.join("jarvo").join("local_ai.py").is_file() {
                    Some(p)
                } else {
                    None
                }
            }
            _ => None,
        };
        let dostepne = app.is_some();
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Stan {
            home,
            _hub: hub,
            app,
            dostepne,
            jarvo_dir,
            http,
            serwery_cache: Mutex::new(None),
            serwery_zamek: tokio::sync::Mutex::new(()),
            rozmiary_cache: Mutex::new(None),
            plan_cache: Mutex::new(None),
            instalacja: Mutex::new(stan_instalacji_poczatkowy()),
            podlacz_zamek: tokio::sync::Mutex::new(()),
        }
    }
}

/// Uchwyt do wspólnego stanu modeli lokalnych: trasy `/app/lokalne` i komendy panelu (`komendy.rs`) widzą
/// te same cache serwerów, rozmiarów i ustawień.
#[derive(Clone)]
pub(crate) struct Lokalne {
    stan: Arc<Stan>,
}

impl Lokalne {
    pub(crate) async fn serwery(&self, odswiez: bool) -> Vec<Value> {
        serwery(&self.stan, odswiez).await
    }

    pub(crate) fn ustawienie(&self) -> Value {
        ustawienie(&self.stan)
    }

    pub(crate) async fn sprawdz_adres(&self, adres: &str, czas: f64) -> bool {
        sprawdz_http(self.stan.http.clone(), adres.to_owned(), String::new(), czas)
            .await
            .is_ok()
    }

    pub(crate) async fn sprawdz_podlaczony(&self) -> Map<String, Value> {
        let d = self.ustawienie();
        if !d.get("wlaczony").is_some_and(prawdziwa) {
            return Map::new();
        }
        let adres = d
            .get("adres")
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_default();
        let adres = system::py_strip(&adres).to_owned();
        if adres.is_empty() {
            return Map::new();
        }
        sprawdz_http(self.stan.http.clone(), adres, String::new(), 1.5)
            .await
            .unwrap_or_default()
    }

    fn stan_uslugi(&self) -> Value {
        if !self.stan.dostepne {
            return Value::Object(Map::new());
        }
        let Some(u) = uklad_instalacji() else {
            return Value::Object(Map::new());
        };
        let stan = wczytaj_json(&u.stan.join(PLIK_USLUGI));
        if stan.is_object() {
            stan
        } else {
            Value::Object(Map::new())
        }
    }

    pub(crate) async fn rozmiary_podlaczonego(&self, odswiez: bool) -> Map<String, Value> {
        {
            let cache = self
                .stan
                .rozmiary_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if !odswiez
                && let Some((kiedy, mapa)) = cache.as_ref()
                && kiedy.elapsed().as_secs_f64() < PAMIEC_S
            {
                return mapa.clone();
            }
        }
        let d = self.ustawienie();
        let mut adres = if d.get("wlaczony").is_some_and(prawdziwa) {
            d.get("adres")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default()
        } else {
            String::new()
        };
        adres = system::py_strip(&adres).to_owned();
        let stan = self.stan_uslugi();
        if adres.is_empty()
            && let Some(port) = stan.get("port").and_then(int_pythona).filter(|p| *p > 0)
        {
            adres = format!("http://127.0.0.1:{port}/v1");
        }
        let wynik = if adres.is_empty() {
            Map::new()
        } else {
            rozmiary(&self.stan.http, &adres, "", 1.5, Some(&stan))
                .await
                .unwrap_or_default()
        };
        {
            let mut cache = self
                .stan
                .rozmiary_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *cache = Some((Instant::now(), wynik.clone()));
        }
        wynik
    }

    pub(crate) async fn tryb_dla(&self, model: &str, dostawca: &str, wybor: &str) -> Value {
        let dost = system::py_strip(dostawca).to_lowercase();
        let dost = dost.strip_prefix("custom:").unwrap_or(dost.as_str()).to_owned();
        let mut info: Option<Map<String, Value>> = None;
        if dost == DOSTAWCA {
            let mapa = self.rozmiary_podlaczonego(false).await;
            let mut inf = mapa.get(model).and_then(Value::as_object).cloned();
            if inf.is_none() && mapa.len() == 1 {
                inf = mapa.values().next().and_then(Value::as_object).cloned();
            }
            if let Some(pp) = self.prefill_z_metryk(model).await {
                let mut m = inf.unwrap_or_default();
                m.insert("prefill_ts".to_owned(), Value::from(pp));
                inf = Some(m);
            }
            info = inf;
        }
        tryb_dla_z_info(model, dostawca, wybor, info.as_ref())
    }

    async fn iter_metryki(&self, model: &str) -> Vec<Map<String, Value>> {
        let d = self.ustawienie();
        let adres = if d.get("wlaczony").is_some_and(prawdziwa) {
            let a = d
                .get("adres")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            system::py_strip(&a).trim_end_matches('/').to_owned()
        } else {
            String::new()
        };
        if adres.is_empty() {
            return Vec::new();
        }
        let baza = adres.strip_suffix("/v1").unwrap_or(&adres).to_owned();
        let mut sciezki = Vec::new();
        if !model.is_empty() {
            sciezki.push(format!("/upstream/{}/metrics", quote_hf(model, false)));
        }
        sciezki.push("/metrics".to_owned());
        let mut out = Vec::new();
        let naglowki: [(&str, String); 0] = [];
        for sciezka in sciezki {
            let url = format!("{baza}{sciezka}");
            let Ok((status, bajty)) = http_get(
                &self.stan.http,
                &url,
                &naglowki,
                Duration::from_secs_f64(1.0),
                ODPOWIEDZ_MAKS,
            )
            .await
            else {
                continue;
            };
            if !(200..300).contains(&status) {
                continue;
            }
            let tekst = String::from_utf8_lossy(&bajty);
            let mut wartosci = Map::new();
            for linia in ftekst::linie(tekst.as_ref()) {
                if linia.starts_with('#') || !linia.contains(' ') {
                    continue;
                }
                let Some((nazwa, liczba)) = linia.rsplit_once(' ') else {
                    continue;
                };
                let Ok(v) = liczba.parse::<f64>() else {
                    continue;
                };
                let klucz = nazwa
                    .split('{')
                    .next()
                    .unwrap_or("")
                    .rsplit(':')
                    .next()
                    .unwrap_or("")
                    .to_owned();
                wartosci.insert(klucz, Value::from(v));
            }
            if !wartosci.is_empty() {
                out.push(wartosci);
            }
        }
        out
    }

    pub(crate) async fn prefill_z_metryk(&self, model: &str) -> Option<f64> {
        if model.is_empty() {
            return None;
        }
        for wartosci in self.iter_metryki(model).await {
            let tokeny = wartosci
                .iter()
                .find(|(k, _)| k.ends_with("prompt_tokens_total"))
                .and_then(|(_, v)| v.as_f64())
                .unwrap_or(0.0);
            let sekundy = wartosci
                .iter()
                .find(|(k, _)| k.ends_with("prompt_seconds_total"))
                .and_then(|(_, v)| v.as_f64())
                .unwrap_or(0.0);
            if tokeny >= PREFILL_METRYKI_MIN && sekundy > 0.0 {
                return Some(zaokr(tokeny / sekundy, 1));
            }
        }
        None
    }

    pub(crate) async fn metryki_generowania(&self, model: &str) -> Option<Map<String, Value>> {
        for wartosci in self.iter_metryki(model).await {
            let tokeny = pierwsza_metryka(&wartosci, &GEN_TOKENY_SUFIKSY);
            let sekundy = pierwsza_metryka(&wartosci, &GEN_SEKUNDY_SUFIKSY);
            let tempo = pierwsza_metryka(&wartosci, &GEN_TEMPO_SUFIKSY);
            if tokeny.is_some() || tempo.is_some() {
                let mut out = Map::new();
                out.insert("tokeny".to_owned(), tokeny.map(Value::from).unwrap_or(Value::Null));
                out.insert("sekundy".to_owned(), sekundy.map(Value::from).unwrap_or(Value::Null));
                out.insert("tempo".to_owned(), tempo.map(Value::from).unwrap_or(Value::Null));
                return Some(out);
            }
        }
        None
    }

    pub(crate) async fn model_lokalny(&self, chciany: &str) -> Option<Map<String, Value>> {
        let d = self.ustawienie();
        if !d.get("wlaczony").is_some_and(prawdziwa) {
            return None;
        }
        let modele = self.sprawdz_podlaczony().await;
        if modele.is_empty() {
            return None;
        }
        let wyb = d
            .get("model")
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_default();
        let model = if !chciany.is_empty() && modele.contains_key(chciany) {
            chciany.to_owned()
        } else if modele.contains_key(&wyb) {
            wyb
        } else {
            modele.keys().next().cloned().unwrap_or_default()
        };
        let mut out = Map::new();
        out.insert("provider".to_owned(), Value::String(DOSTAWCA.to_owned()));
        out.insert("model".to_owned(), Value::String(model));
        Some(out)
    }
}

fn stan_instalacji_poczatkowy() -> Value {
    let mut m = Map::new();
    m.insert("trwa".to_owned(), Value::Bool(false));
    m.insert("etap".to_owned(), Value::String(String::new()));
    m.insert("opis".to_owned(), Value::String(String::new()));
    m.insert("opis_en".to_owned(), Value::String(String::new()));
    m.insert("procent".to_owned(), Value::from(0));
    m.insert("pobrano".to_owned(), Value::from(0));
    m.insert("razem".to_owned(), Value::from(0));
    m.insert("predkosc_bps".to_owned(), Value::from(0));
    m.insert("eta_s".to_owned(), Value::Null);
    m.insert("blad".to_owned(), Value::String(String::new()));
    m.insert("blad_en".to_owned(), Value::String(String::new()));
    m.insert("kod_bledu".to_owned(), Value::String(String::new()));
    m.insert("wynik".to_owned(), Value::Null);
    Value::Object(m)
}

fn czas_teraz() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn int_pythona(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f.trunc() as i64)),
        Value::String(s) => parsuj::<i64>(s),
        _ => None,
    }
}

fn bool_pydantic(v: &Value) -> Option<bool> {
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
        Value::String(s) => match system::py_strip(s).to_ascii_lowercase().as_str() {
            "0" | "false" | "f" | "no" | "n" | "off" => Some(false),
            "1" | "true" | "t" | "yes" | "y" | "on" => Some(true),
            _ => None,
        },
        _ => None,
    }
}

fn zaokr(x: f64, miejsca: usize) -> f64 {
    zaokraglij(x, miejsca)
}

fn format_gb(bajty: i64) -> (String, String) {
    let gb = bajty as f64 / 1e9;
    if gb >= 10.0 {
        let n = zaokr(gb, 0) as i64;
        (format!("{n} GB"), format!("{n} GB"))
    } else {
        let pl = format!("{:.1}", gb).replace('.', ",");
        let en = format!("{:.1}", gb);
        (format!("{pl} GB"), format!("{en} GB"))
    }
}

fn format_rozmiar(bajty: i64) -> (String, String) {
    if bajty >= 1_000_000_000 {
        return format_gb(bajty);
    }
    if bajty >= 1_000_000 {
        let mb = format!("{} MB", zaokr(bajty as f64 / 1e6, 0) as i64);
        return (mb.clone(), mb);
    }
    let kb = format!("{} KB", (zaokr(bajty as f64 / 1e3, 0) as i64).max(1));
    (kb.clone(), kb)
}

struct UrlPy {
    scheme: String,
    netloc: String,
    path: String,
    query: String,
    fragment: String,
    hostname: Option<String>,
    port: Option<u16>,
    auth: bool,
}

fn parsuj_url_py(tekst: &str) -> Result<UrlPy, ()> {
    let mut scheme = String::new();
    let mut rest = tekst;
    if let Some(i) = tekst.find(':') {
        let prefix = &tekst[..i];
        let mut ok = !prefix.is_empty();
        for (n, c) in prefix.chars().enumerate() {
            if n == 0 {
                if !c.is_ascii_alphabetic() {
                    ok = false;
                    break;
                }
            } else if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
                ok = false;
                break;
            }
        }
        if ok {
            scheme = prefix.to_ascii_lowercase();
            rest = &tekst[i + 1..];
        }
    }
    let mut netloc = String::new();
    let mut path_part = rest;
    if let Some(after) = rest.strip_prefix("//") {
        let koniec = after.find(['/', '?', '#']).unwrap_or(after.len());
        netloc = after[..koniec].to_owned();
        path_part = &after[koniec..];
    }
    let (bez_fragmentu, fragment) = match path_part.find('#') {
        Some(i) => (&path_part[..i], path_part[i + 1..].to_owned()),
        None => (path_part, String::new()),
    };
    let (path, query) = match bez_fragmentu.find('?') {
        Some(i) => (bez_fragmentu[..i].to_owned(), bez_fragmentu[i + 1..].to_owned()),
        None => (bez_fragmentu.to_owned(), String::new()),
    };
    let (userinfo, hostport) = match netloc.rfind('@') {
        Some(i) => (&netloc[..i], &netloc[i + 1..]),
        None => ("", netloc.as_str()),
    };
    let mut auth = false;
    if !userinfo.is_empty() {
        let (u, p) = match userinfo.find(':') {
            Some(i) => (&userinfo[..i], Some(&userinfo[i + 1..])),
            None => (userinfo, None),
        };
        auth = !u.is_empty() || p.is_some_and(|x| !x.is_empty());
    }
    let (host, port) = if let Some(bez) = hostport.strip_prefix('[') {
        let Some(koniec) = bez.find(']') else {
            return Err(());
        };
        let host = bez[..koniec].to_owned();
        let reszta = &bez[koniec + 1..];
        if reszta.is_empty() {
            (host, None)
        } else if let Some(p) = reszta.strip_prefix(':') {
            let port = if p.is_empty() {
                None
            } else {
                if !p.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(());
                }
                Some(p.parse::<u16>().map_err(|_| ())?)
            };
            (host, port)
        } else {
            return Err(());
        }
    } else if let Some(i) = hostport.rfind(':') {
        let host = hostport[..i].to_owned();
        let p = &hostport[i + 1..];
        if host.contains(':') || p.contains(':') {
            return Err(());
        }
        let port = if p.is_empty() {
            None
        } else {
            if !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err(());
            }
            Some(p.parse::<u16>().map_err(|_| ())?)
        };
        (host, port)
    } else {
        (hostport.to_owned(), None)
    };
    let hostname = if host.is_empty() {
        None
    } else {
        Some(host.to_ascii_lowercase())
    };
    Ok(UrlPy {
        scheme,
        netloc,
        path,
        query,
        fragment,
        hostname,
        port,
        auth,
    })
}

fn prywatny_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => prywatny_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                prywatny_v4(v4)
            } else {
                v6.is_loopback()
            }
        }
    }
}

fn prywatny_v4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    v4.is_loopback() || (o[0] == 100 && (64..=127).contains(&o[1])) || o[0] == 10 || (o[0] == 192 && o[1] == 168)
}

fn host_lokalny(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let bez_strefy = host.split('%').next().unwrap_or(host);
    if let Ok(ip) = bez_strefy.parse::<IpAddr>() {
        return prywatny_ip(ip);
    }
    let Ok(adresy) = (host, 0u16).to_socket_addrs() else {
        return false;
    };
    let mut zbior: HashSet<IpAddr> = HashSet::new();
    for a in adresy {
        zbior.insert(a.ip());
    }
    !zbior.is_empty() && zbior.iter().all(|ip| prywatny_ip(*ip))
}

fn adres_serwera(tekst: &str) -> Result<String, BladLokalnego> {
    let t0 = system::py_strip(tekst);
    if t0.is_empty() || t0.chars().count() > 300 || t0.chars().any(system::py_isspace) {
        return Err(BladLokalnego::nowy("zly_adres", ""));
    }
    let t = if t0.contains("://") {
        t0.to_owned()
    } else {
        format!("http://{t0}")
    };
    let p = parsuj_url_py(&t).map_err(|_| BladLokalnego::nowy("zly_adres", ""))?;
    let host = p.hostname.as_deref().unwrap_or("");
    if !matches!(p.scheme.as_str(), "http" | "https")
        || host.is_empty()
        || p.auth
        || !p.query.is_empty()
        || !p.fragment.is_empty()
    {
        return Err(BladLokalnego::nowy("zly_adres", ""));
    }
    if p.scheme == "http" && !host_lokalny(host) {
        return Err(BladLokalnego::nowy("adres_zewnetrzny", ""));
    }
    let path = p.path.trim_end_matches('/');
    let path = if path.is_empty() { "/v1" } else { path };
    Ok(format!("{}://{}{}", p.scheme, p.netloc, path))
}

fn bezpieczna_sciezka_hf(sciezka: &str) -> bool {
    if sciezka.is_empty()
        || sciezka.starts_with('/')
        || sciezka.contains('\\')
        || sciezka.chars().any(|c| (c as u32) < 32)
    {
        return false;
    }
    sciezka.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

fn waliduj_czlon_hf(wartosc: &str, wzor: &Regex) -> bool {
    !wartosc.is_empty() && wartosc != "." && wartosc != ".." && !wartosc.contains("..") && wzor.is_match(wartosc)
}

#[derive(Debug, Clone)]
struct SpecHF {
    org: String,
    repo: String,
    rewizja: String,
    plik: String,
    kwantyzacja: String,
}

impl SpecHF {
    fn repo_id(&self) -> String {
        format!("{}/{}", self.org, self.repo)
    }
}

fn parsuj_link_hf(tekst: &str) -> Result<SpecHF, BladInstalacji> {
    static NAZWA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(HF_NAZWA_RE).unwrap());
    static REW_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(HF_REW_RE).unwrap());
    static KWANT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(HF_KWANT_ARG_RE).unwrap());
    let blad_link = || {
        BladInstalacji::nowy(
            "zly_link_hf",
            "Podaj link https://huggingface.co/autor/repo, link do pliku .gguf albo skrót autor/repo \
             (np. Qwen/Qwen3-8B-GGUF:Q4_K_M).",
            "Enter an https://huggingface.co/owner/repo link, a .gguf file link, or owner/repo \
             (e.g. Qwen/Qwen3-8B-GGUF:Q4_K_M).",
        )
    };
    let t = system::py_strip(tekst);
    if t.is_empty() || t.chars().count() > 300 || t.chars().any(|c| system::py_isspace(c) || (c as u32) < 32) {
        return Err(blad_link());
    }
    let org;
    let mut repo;
    let mut kwant = String::new();
    let mut plik = String::new();
    let mut rewizja = "main".to_owned();
    if t.contains("://") {
        let p = parsuj_url_py(t).map_err(|_| blad_link())?;
        let host = p.hostname.as_deref().unwrap_or("");
        if p.scheme != "https" || !host.eq_ignore_ascii_case(HF_HOST) || !matches!(p.port, None | Some(443)) || p.auth {
            return Err(BladInstalacji::nowy(
                "tylko_hf_https",
                "Obsługuję tylko adresy z huggingface.co przez https (albo skrót autor/repo).",
                "Only https links from huggingface.co (or owner/repo) are supported.",
            ));
        }
        let czesci: Vec<String> = p
            .path
            .split('/')
            .filter(|c| !c.is_empty())
            .map(|c| percent_decode_str(c).decode_utf8_lossy().into_owned())
            .collect();
        if czesci.len() < 2
            || czesci
                .iter()
                .any(|c| c == "." || c == ".." || c.contains('\\') || c.chars().any(|x| (x as u32) < 32))
        {
            return Err(blad_link());
        }
        if HF_NIE_MODEL.contains(&czesci[0].to_ascii_lowercase().as_str()) {
            return Err(BladInstalacji::nowy(
                "zly_link_hf",
                "To nie jest repozytorium modelu na Hugging Face. Wklej adres repozytorium albo pliku .gguf.",
                "This is not a Hugging Face model repository. Paste a model repository or .gguf file link.",
            ));
        }
        org = czesci[0].clone();
        repo = czesci[1].clone();
        if czesci.len() == 2 {
            if let Some((r, k)) = repo.split_once(':') {
                let r = r.to_owned();
                let k = k.to_owned();
                if k.is_empty() {
                    return Err(blad_link());
                }
                repo = r;
                kwant = k;
            }
        } else if (czesci[2] == "resolve" || czesci[2] == "blob") && czesci.len() >= 5 {
            rewizja = czesci[3].clone();
            plik = czesci[4..].join("/");
            let nazwa_p = plik.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
            if !(nazwa_p.ends_with(".gguf") || nazwa_p.ends_with(".safetensors") || nazwa_p == "config.json") {
                return Err(BladInstalacji::nowy(
                    "zly_link_hf",
                    "Ten link wskazuje plik bez rozszerzenia .gguf ani .safetensors.",
                    "This link points to a file without the .gguf or .safetensors extension.",
                ));
            }
        } else if czesci[2] == "tree" && czesci.len() >= 4 {
            rewizja = czesci[3].clone();
            if czesci.len() > 4 {
                let ostatni = czesci.last().map(String::as_str).unwrap_or("");
                if waliduj_czlon_hf(ostatni, &KWANT_RE) {
                    kwant = ostatni.to_owned();
                }
            }
        } else {
            return Err(blad_link());
        }
    } else {
        let mala = t.to_ascii_lowercase();
        if mala.starts_with("http:")
            || mala.starts_with("https:")
            || mala.starts_with("ftp:")
            || mala.starts_with("file:")
            || mala.starts_with("huggingface.co/")
            || mala.starts_with("www.")
        {
            return Err(BladInstalacji::nowy(
                "tylko_hf_https",
                "Obsługuję tylko adresy z huggingface.co przez https (albo skrót autor/repo).",
                "Only https links from huggingface.co (or owner/repo) are supported.",
            ));
        }
        if t.matches('/').count() != 1 {
            return Err(blad_link());
        }
        let (o, reszta) = t.split_once('/').unwrap_or((t, ""));
        if HF_NIE_MODEL.contains(&o.to_ascii_lowercase().as_str()) || o.contains(':') {
            return Err(blad_link());
        }
        org = o.to_owned();
        if let Some((r, k)) = reszta.split_once(':') {
            if k.is_empty() {
                return Err(blad_link());
            }
            repo = r.to_owned();
            kwant = k.to_owned();
        } else {
            repo = reszta.to_owned();
        }
    }
    if !waliduj_czlon_hf(&org, &NAZWA_RE)
        || !waliduj_czlon_hf(&repo, &NAZWA_RE)
        || !waliduj_czlon_hf(&rewizja, &REW_RE)
        || (!kwant.is_empty() && !waliduj_czlon_hf(&kwant, &KWANT_RE))
        || (!plik.is_empty() && !bezpieczna_sciezka_hf(&plik))
    {
        return Err(blad_link());
    }
    Ok(SpecHF {
        org,
        repo,
        rewizja,
        plik,
        kwantyzacja: kwant,
    })
}

fn quote_hf(s: &str, safe_slash: bool) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC};
    const BEZPIECZNE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');
    if safe_slash {
        const Z_SLASH: &AsciiSet = &BEZPIECZNE.remove(b'/');
        percent_encoding::utf8_percent_encode(s, Z_SLASH).to_string()
    } else {
        percent_encoding::utf8_percent_encode(s, BEZPIECZNE).to_string()
    }
}

fn url_pliku_hf(spec: &SpecHF, sciezka: &str) -> String {
    let org = quote_hf(&spec.org, false);
    let repo = quote_hf(&spec.repo, false);
    let rew = quote_hf(&spec.rewizja, false);
    let sc = quote_hf(sciezka, true);
    format!("https://{HF_HOST}/{org}/{repo}/resolve/{rew}/{sc}")
}

fn okno_z_katalogu_mlx(model_id: &str) -> i64 {
    if model_id.is_empty() || model_id.contains('\n') || model_id.contains('\0') {
        return 0;
    }
    let absolutna = model_id.starts_with('/') || (model_id.chars().count() > 2 && model_id.chars().nth(1) == Some(':'));
    if !absolutna {
        return 0;
    }
    let cfg_p = Path::new(model_id).join("config.json");
    if !cfg_p.is_file() {
        return 0;
    }
    let Ok(tekst) = przenosne::czytaj_tekst(&cfg_p, Kodowanie::Utf8, 10) else {
        return 0;
    };
    let Ok(Value::Object(cfg)) = serde_json::from_str::<Value>(&tekst) else {
        return 0;
    };
    let txt = match cfg.get("text_config") {
        Some(Value::Object(m)) => m,
        _ => &cfg,
    };
    for zrodlo in [txt, &cfg] {
        let n = zrodlo
            .get("max_position_embeddings")
            .filter(|v| prawdziwa(v))
            .or_else(|| zrodlo.get("max_sequence_length").filter(|v| prawdziwa(v)));
        if let Some(v) = n {
            let wartosc = match v {
                Value::Number(num) => num
                    .as_i64()
                    .or_else(|| num.as_u64().and_then(|u| i64::try_from(u).ok())),
                _ => None,
            };
            if let Some(w) = wartosc
                && w > 0
            {
                return w;
            }
        }
    }
    0
}

fn parsuj_modele(bajty: &[u8], adres: &str) -> Result<Map<String, Value>, BladLokalnego> {
    let ograniczone = if bajty.len() > ODPOWIEDZ_MAKS {
        &bajty[..ODPOWIEDZ_MAKS]
    } else {
        bajty
    };
    let tekst = std::str::from_utf8(ograniczone).map_err(|_| BladLokalnego::nowy("nie_openai", adres))?;
    let dane: Value = serde_json::from_str(tekst).map_err(|_| BladLokalnego::nowy("nie_openai", adres))?;
    let Value::Object(mapa) = dane else {
        return Err(BladLokalnego::nowy("nie_openai", adres));
    };
    let Some(Value::Array(lista)) = mapa.get("data") else {
        return Err(BladLokalnego::nowy("nie_openai", adres));
    };
    let mut out = Map::new();
    for m in lista.iter().take(MODELE_MAKS) {
        let Some(obiekt) = m.as_object() else {
            continue;
        };
        let Some(Value::String(id)) = obiekt.get("id") else {
            continue;
        };
        if system::py_strip(id).is_empty() {
            continue;
        }
        let meta = obiekt
            .get("meta")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let n = obiekt
            .get("context_length")
            .filter(|v| prawdziwa(v))
            .or_else(|| obiekt.get("context_window").filter(|v| prawdziwa(v)))
            .or_else(|| meta.get("n_ctx").filter(|v| prawdziwa(v)))
            .or_else(|| meta.get("n_ctx_train").filter(|v| prawdziwa(v)));
        let mut n_int: Option<i64> = match n {
            Some(Value::Bool(b)) => {
                if *b {
                    Some(1)
                } else {
                    None
                }
            }
            Some(Value::Number(num)) => num
                .as_i64()
                .or_else(|| num.as_u64().and_then(|u| i64::try_from(u).ok()))
                .filter(|v| *v > 0),
            _ => None,
        };
        if n_int.is_none() {
            let okno = okno_z_katalogu_mlx(id);
            if okno > 0 {
                n_int = Some(okno);
            }
        }
        let wartosc = match n_int {
            Some(n) => {
                let mut w = Map::new();
                w.insert("context_length".to_owned(), Value::from(n));
                Value::Object(w)
            }
            None => Value::Object(Map::new()),
        };
        out.insert(id.clone(), wartosc);
    }
    if out.is_empty() {
        return Err(BladLokalnego::nowy("brak_modeli", adres));
    }
    Ok(out)
}

async fn pobierz_ograniczone(mut odp: reqwest::Response, limit: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while let Some(kawalek) = odp.chunk().await.map_err(|e| e.to_string())? {
        if out.len() >= limit {
            break;
        }
        let pozostalo = limit - out.len();
        if kawalek.len() > pozostalo {
            out.extend_from_slice(&kawalek[..pozostalo]);
            break;
        }
        out.extend_from_slice(&kawalek);
    }
    Ok(out)
}

async fn http_get(
    client: &reqwest::Client,
    url: &str,
    naglowki: &[(&str, String)],
    timeout: Duration,
    limit: usize,
) -> Result<(u16, Vec<u8>), String> {
    let mut req = client.get(url).timeout(timeout);
    for (k, v) in naglowki {
        req = req.header(*k, v.as_str());
    }
    let odp = req.send().await.map_err(|e| e.to_string())?;
    let status = odp.status().as_u16();
    if status >= 400 {
        return Ok((status, Vec::new()));
    }
    let body = pobierz_ograniczone(odp, limit).await?;
    Ok((status, body))
}

async fn sprawdz_http(
    client: reqwest::Client,
    adres: String,
    klucz: String,
    czas: f64,
) -> Result<Map<String, Value>, BladLokalnego> {
    let url = format!("{}/models", adres.trim_end_matches('/'));
    let mut naglowki: Vec<(&str, String)> = vec![("Accept", "application/json".to_owned())];
    if !klucz.is_empty() {
        naglowki.push(("Authorization", format!("Bearer {klucz}")));
    }
    let wynik = http_get(
        &client,
        &url,
        &naglowki,
        Duration::from_secs_f64(czas),
        ODPOWIEDZ_MAKS + 1,
    )
    .await;
    let (status, bajty) = match wynik {
        Ok(v) => v,
        Err(_) => return Err(BladLokalnego::nowy("brak_serwera", &adres)),
    };
    if status == 401 || status == 403 {
        return Err(BladLokalnego::nowy("klucz", &adres));
    }
    if !(200..300).contains(&status) {
        return Err(BladLokalnego::nowy("nie_openai", &adres));
    }
    let adres_klon = adres.clone();
    match tokio::task::spawn_blocking(move || parsuj_modele(&bajty, &adres_klon)).await {
        Ok(wynik) => wynik,
        Err(_) => Err(BladLokalnego::nowy("nie_openai", &adres)),
    }
}

const PROG_PARAMETROW_MLD: f64 = 8.0;
const PROG_OKNA_LEKKI: i64 = 64_000;
const PROG_PREFILL_PELNY: f64 = 800.0;
const PREFILL_METRYKI_MIN: f64 = 2000.0;
const GEN_TOKENY_SUFIKSY: [&str; 6] = [
    "tokens_predicted_total",
    "predicted_tokens_total",
    "generation_tokens_total",
    "completion_tokens_total",
    "output_tokens_total",
    "decode_tokens_total",
];
const GEN_SEKUNDY_SUFIKSY: [&str; 6] = [
    "tokens_predicted_seconds_total",
    "predicted_tokens_seconds_total",
    "generation_seconds_total",
    "completion_seconds_total",
    "output_seconds_total",
    "decode_seconds_total",
];
const GEN_TEMPO_SUFIKSY: [&str; 3] = [
    "predicted_tokens_seconds",
    "generation_tokens_per_second",
    "decode_tokens_per_second",
];
const GGUF_POLA: [(&str, &str); 12] = [
    ("block_count", "warstwy"),
    ("embedding_length", "wymiar"),
    ("attention.head_count", "glowy"),
    ("attention.head_count_kv", "glowy_kv"),
    ("attention.key_length", "wymiar_klucza"),
    ("attention.value_length", "wymiar_wartosci"),
    ("context_length", "okno_treningu"),
    ("feed_forward_length", "ffn"),
    ("expert_count", "eksperci"),
    ("expert_used_count", "eksperci_aktywni"),
    ("expert_feed_forward_length", "ffn_eksperta"),
    ("expert_shared_feed_forward_length", "ffn_wspolny"),
];

fn pierwsza_metryka(wartosci: &Map<String, Value>, sufiksy: &[&str]) -> Option<f64> {
    for suf in sufiksy {
        for (k, v) in wartosci {
            if k.ends_with(suf) {
                return v.as_f64();
            }
        }
    }
    None
}

fn liczba_mld(tekst: &str) -> Option<f64> {
    let v = tekst.replace(',', ".").trim().parse::<f64>().ok()?;
    (0.05..=10000.0).contains(&v).then_some(v)
}

fn znak_przed(s: &str, start: usize) -> Option<char> {
    s[..start].chars().next_back()
}

fn znak_po(s: &str, end: usize) -> Option<char> {
    s[end..].chars().next()
}

fn granica_alnum(s: &str, start: usize, end: usize) -> bool {
    !znak_przed(s, start).is_some_and(|c| c.is_ascii_alphanumeric())
        && !znak_po(s, end).is_some_and(|c| c.is_ascii_alphanumeric())
}

fn granica_myslnika(s: &str, start: usize, end: usize) -> bool {
    !znak_przed(s, start).is_some_and(|c| c.is_ascii_alphanumeric() || c == '.' || c == ',')
        && !znak_po(s, end).is_some_and(|c| c.is_ascii_alphanumeric())
}

pub(crate) fn parsuj_parametry_z_nazwy(tekst: &str) -> (Option<f64>, Option<f64>) {
    static MOE_NAZWA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(\d+(?:[.,]\d+)?)\s*b[-_ ]+a(\d+(?:[.,]\d+)?)\s*b").expect("wzór MoE")
    });
    static MOE_AKTYWNE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)a(\d+(?:[.,]\d+)?)\s*b").expect("wzór aktywnych"));
    static MOE_RAZY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(\d+)\s*x\s*(\d+(?:[.,]\d+)?)\s*b").expect("wzór 8x7B"));
    static MYSLNIK_B: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(\d+)-(\d+)\s*b").expect("wzór myślnika"));
    static ROZMIAR_B: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(\d+(?:[.,]\d+)?)\s*b").expect("wzór rozmiaru B"));
    static ROZMIAR_M: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(\d+(?:[.,]\d+)?)\s*m").expect("wzór rozmiaru M"));
    let s = tekst.trim();
    if s.is_empty() {
        return (None, None);
    }
    if let Some(caps) = MOE_NAZWA.captures_iter(s).find(|c| {
        let m = c.get(0).expect("całe dopasowanie");
        granica_alnum(s, m.start(), m.end())
    }) {
        let c = caps.get(1).and_then(|m| liczba_mld(m.as_str()));
        let a = caps.get(2).and_then(|m| liczba_mld(m.as_str()));
        if let (Some(c), Some(a)) = (c, a)
            && a <= c
        {
            return (Some(c), Some(a));
        }
    }
    if let Some(caps) = MOE_RAZY.captures_iter(s).find(|c| {
        let m = c.get(0).expect("całe dopasowanie");
        granica_alnum(s, m.start(), m.end())
    }) {
        let ile = caps.get(1).and_then(|m| m.as_str().parse::<i64>().ok());
        let szt = caps.get(2).and_then(|m| liczba_mld(m.as_str()));
        if let (Some(ile), Some(szt)) = (ile, szt)
            && ile >= 2
        {
            let cal = zaokr(ile as f64 * szt, 2);
            let akt = zaokr(cal.min(2.0 * szt), 2);
            return (Some(cal), Some(akt));
        }
    }
    let mut cal = None;
    if let Some(caps) = MYSLNIK_B.captures_iter(s).find(|c| {
        let m = c.get(0).expect("całe dopasowanie");
        granica_myslnika(s, m.start(), m.end())
    }) && let (Some(a), Some(b)) = (
        caps.get(1).and_then(|m| m.as_str().parse::<i64>().ok()),
        caps.get(2).and_then(|m| m.as_str().parse::<i64>().ok()),
    ) {
        cal = liczba_mld(&format!("{a}.{b}"));
    }
    if cal.is_none()
        && let Some(caps) = ROZMIAR_B.captures_iter(s).find(|c| {
            let m = c.get(0).expect("całe dopasowanie");
            granica_alnum(s, m.start(), m.end())
        })
    {
        cal = caps.get(1).and_then(|m| liczba_mld(m.as_str()));
    }
    if cal.is_none()
        && let Some(caps) = ROZMIAR_M.captures_iter(s).find(|c| {
            let m = c.get(0).expect("całe dopasowanie");
            granica_alnum(s, m.start(), m.end())
        })
    {
        if let Some(v) = caps.get(1).and_then(|m| liczba_mld(m.as_str()))
            && v >= 50.0
        {
            cal = Some(zaokr(v / 1000.0, 3));
        }
    }
    let Some(cal) = cal else {
        return (None, None);
    };
    if let Some(caps) = MOE_AKTYWNE.captures_iter(s).find(|c| {
        let m = c.get(0).expect("całe dopasowanie");
        granica_alnum(s, m.start(), m.end())
    }) && let Some(akt) = caps.get(1).and_then(|m| liczba_mld(m.as_str()))
        && akt <= cal
    {
        return (Some(cal), Some(akt));
    }
    (Some(cal), Some(cal))
}

struct ArchParametry {
    warstwy: i64,
    wymiar: i64,
    glowy: i64,
    glowy_kv: i64,
    wymiar_glowy: i64,
    ffn: i64,
    vocab: i64,
    eksperci: i64,
    eksperci_aktywni: i64,
    ffn_eksperta: i64,
    ffn_wspolny: i64,
    tied: bool,
}

fn parametry_z_architektury(a: &ArchParametry) -> (Option<f64>, Option<f64>) {
    if a.warstwy <= 0 || a.wymiar <= 0 {
        return (None, None);
    }
    let hd = if a.wymiar_glowy > 0 {
        a.wymiar_glowy
    } else if a.glowy > 0 {
        a.wymiar / a.glowy
    } else {
        0
    };
    let nh = if a.glowy > 0 {
        a.glowy
    } else if hd > 0 {
        a.wymiar / hd
    } else {
        1
    };
    let nkv = if a.glowy_kv > 0 { a.glowy_kv } else { nh };
    let attn = if hd > 0 {
        a.wymiar * (nh * hd + 2 * nkv * hd + nh * hd)
    } else {
        4 * a.wymiar * a.wymiar
    };
    let (mlp_all, mlp_act) = if a.eksperci > 1 && a.eksperci_aktywni > 0 {
        let ef = if a.ffn_eksperta > 0 { a.ffn_eksperta } else { a.ffn };
        if ef <= 0 {
            return (None, None);
        }
        let wspolny = if a.ffn_wspolny > 0 {
            3 * a.wymiar * a.ffn_wspolny
        } else {
            0
        };
        let all = a.eksperci * 3 * a.wymiar * ef + wspolny;
        let act = a.eksperci.min(a.eksperci_aktywni) * 3 * a.wymiar * ef + wspolny;
        (all, act)
    } else {
        if a.ffn <= 0 {
            return (None, None);
        }
        let mlp = 3 * a.wymiar * a.ffn;
        (mlp, mlp)
    };
    let emb = (if a.tied { 1 } else { 2 }) * a.vocab.max(32_000) * a.wymiar;
    let cal = (a.warstwy * (attn + mlp_all) + emb) as f64 / 1e9;
    let akt = (a.warstwy * (attn + mlp_act) + emb) as f64 / 1e9;
    (Some(zaokr(cal, 2)), Some(zaokr(akt, 2)))
}

fn int_dodatni_json(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n
            .as_i64()
            .filter(|x| *x > 0)
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()).filter(|x| *x > 0)),
        _ => None,
    }
}

fn int_z_map(m: &Map<String, Value>, klucz: &str) -> Option<i64> {
    m.get(klucz).filter(|v| prawdziwa(v)).and_then(int_pythona)
}

fn int_txt_cfg(txt: &Map<String, Value>, cfg: &Map<String, Value>, klucz: &str) -> i64 {
    int_z_map(txt, klucz)
        .or_else(|| int_z_map(cfg, klucz))
        .unwrap_or(0)
}

#[derive(Default)]
struct ParametryPliku {
    okno_treningowe: Option<i64>,
    parametry_mld: Option<f64>,
    aktywne_mld: Option<f64>,
    zrodlo: Option<&'static str>,
}

impl ParametryPliku {
    fn is_empty(&self) -> bool {
        self.okno_treningowe.is_none() && self.parametry_mld.is_none()
    }
}

fn parametry_z_configu_mlx(katalog: &Path) -> ParametryPliku {
    let plik = katalog.join("config.json");
    let Ok(tekst) = fs::read_to_string(&plik) else {
        return ParametryPliku::default();
    };
    let Ok(cfg_val) = serde_json::from_str::<Value>(&tekst) else {
        return ParametryPliku::default();
    };
    let Some(cfg) = cfg_val.as_object() else {
        return ParametryPliku::default();
    };
    let txt = cfg
        .get("text_config")
        .and_then(Value::as_object)
        .unwrap_or(cfg);
    let mut out = ParametryPliku::default();
    for zrodlo in [txt, cfg] {
        let wybor = zrodlo
            .get("max_position_embeddings")
            .filter(|v| prawdziwa(v))
            .or_else(|| zrodlo.get("max_sequence_length").filter(|v| prawdziwa(v)));
        if let Some(n) = wybor.and_then(|v| int_dodatni_json(Some(v))) {
            out.okno_treningowe = Some(n);
            break;
        }
    }
    let warstwy = int_txt_cfg(txt, cfg, "num_hidden_layers");
    let wymiar = int_txt_cfg(txt, cfg, "hidden_size");
    let glowy = int_txt_cfg(txt, cfg, "num_attention_heads");
    let glowy_kv = int_z_map(txt, "num_key_value_heads")
        .or_else(|| int_z_map(cfg, "num_key_value_heads"))
        .unwrap_or(glowy);
    let hd = int_txt_cfg(txt, cfg, "head_dim");
    let ffn = int_txt_cfg(txt, cfg, "intermediate_size");
    let eksperci = int_z_map(txt, "num_experts")
        .or_else(|| int_z_map(txt, "num_local_experts"))
        .or_else(|| int_z_map(cfg, "num_experts"))
        .or_else(|| int_z_map(cfg, "num_local_experts"))
        .unwrap_or(0);
    let akt_e = int_txt_cfg(txt, cfg, "num_experts_per_tok");
    let ffn_e = int_txt_cfg(txt, cfg, "moe_intermediate_size");
    let ffn_w = int_txt_cfg(txt, cfg, "shared_expert_intermediate_size");
    let vocab = int_z_map(txt, "vocab_size")
        .or_else(|| int_z_map(cfg, "vocab_size"))
        .unwrap_or(128_000);
    let tied = if let Some(v) = txt.get("tie_word_embeddings") {
        prawdziwa(v)
    } else {
        cfg.get("tie_word_embeddings").is_some_and(prawdziwa)
    };
    let (cal, akt) = parametry_z_architektury(&ArchParametry {
        warstwy,
        wymiar,
        glowy,
        glowy_kv,
        wymiar_glowy: hd,
        ffn,
        vocab,
        eksperci,
        eksperci_aktywni: akt_e,
        ffn_eksperta: ffn_e,
        ffn_wspolny: ffn_w,
        tied,
    });
    if cal.is_some() {
        out.parametry_mld = cal;
        out.aktywne_mld = akt;
        out.zrodlo = Some("mlx");
    }
    out
}

#[derive(Default)]
struct GgufMeta {
    architektura: Option<String>,
    rozmiar_etykieta: Option<String>,
    warstwy: i64,
    wymiar: i64,
    glowy: i64,
    glowy_kv: i64,
    wymiar_klucza: i64,
    wymiar_wartosci: i64,
    okno_treningu: i64,
    ffn: i64,
    eksperci: i64,
    eksperci_aktywni: i64,
    ffn_eksperta: i64,
    ffn_wspolny: i64,
}

impl GgufMeta {
    fn is_empty(&self) -> bool {
        self.architektura.is_none()
            && self.rozmiar_etykieta.is_none()
            && self.warstwy == 0
            && self.wymiar == 0
            && self.glowy == 0
            && self.glowy_kv == 0
            && self.wymiar_klucza == 0
            && self.wymiar_wartosci == 0
            && self.okno_treningu == 0
            && self.ffn == 0
            && self.eksperci == 0
            && self.eksperci_aktywni == 0
            && self.ffn_eksperta == 0
            && self.ffn_wspolny == 0
    }
}

fn ustaw_pole_gguf(w: &mut GgufMeta, pole: &str, v: i64) {
    let slot = match pole {
        "warstwy" => &mut w.warstwy,
        "wymiar" => &mut w.wymiar,
        "glowy" => &mut w.glowy,
        "glowy_kv" => &mut w.glowy_kv,
        "wymiar_klucza" => &mut w.wymiar_klucza,
        "wymiar_wartosci" => &mut w.wymiar_wartosci,
        "okno_treningu" => &mut w.okno_treningu,
        "ffn" => &mut w.ffn,
        "eksperci" => &mut w.eksperci,
        "eksperci_aktywni" => &mut w.eksperci_aktywni,
        "ffn_eksperta" => &mut w.ffn_eksperta,
        "ffn_wspolny" => &mut w.ffn_wspolny,
        _ => return,
    };
    if *slot == 0 {
        *slot = v;
    }
}

struct CzytnikGguf<R: Read + Seek> {
    r: R,
}

impl<R: Read + Seek> CzytnikGguf<R> {
    fn czytaj_buf(&mut self, buf: &mut [u8]) -> Result<(), ()> {
        self.r.read_exact(buf).map_err(|_| ())
    }

    fn pomin(&mut self, n: u64) -> Result<(), ()> {
        let n = i64::try_from(n).map_err(|_| ())?;
        self.r.seek(SeekFrom::Current(n)).map_err(|_| ())?;
        Ok(())
    }

    fn u8(&mut self) -> Result<u8, ()> {
        let mut b = [0u8; 1];
        self.czytaj_buf(&mut b)?;
        Ok(b[0])
    }

    fn u16(&mut self) -> Result<u16, ()> {
        let mut b = [0u8; 2];
        self.czytaj_buf(&mut b)?;
        Ok(u16::from_le_bytes(b))
    }

    fn u32(&mut self) -> Result<u32, ()> {
        let mut b = [0u8; 4];
        self.czytaj_buf(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }

    fn i32(&mut self) -> Result<i32, ()> {
        Ok(self.u32()? as i32)
    }

    fn u64(&mut self) -> Result<u64, ()> {
        let mut b = [0u8; 8];
        self.czytaj_buf(&mut b)?;
        Ok(u64::from_le_bytes(b))
    }

    fn i64(&mut self) -> Result<i64, ()> {
        Ok(self.u64()? as i64)
    }

    fn napis(&mut self) -> Result<String, ()> {
        let n = self.u64()?;
        if n > (1 << 24) {
            return Err(());
        }
        let mut b = vec![0u8; n as usize];
        self.czytaj_buf(&mut b)?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }

    fn wartosc(&mut self, typ: u32, glebokosc: usize) -> Result<WartoscGguf, ()> {
        if glebokosc > 64 {
            return Err(());
        }
        match typ {
            0 => Ok(WartoscGguf::Int(self.u8()? as i64)),
            1 => Ok(WartoscGguf::Int(self.u8()? as i8 as i64)),
            2 => Ok(WartoscGguf::Int(self.u16()? as i64)),
            3 => Ok(WartoscGguf::Int(self.u16()? as i16 as i64)),
            4 => Ok(WartoscGguf::Int(self.u32()? as i64)),
            5 => Ok(WartoscGguf::Int(self.i32()? as i64)),
            6 => {
                self.pomin(4)?;
                Ok(WartoscGguf::Float)
            }
            7 => {
                let _ = self.u8()?;
                Ok(WartoscGguf::Bool)
            }
            8 => Ok(WartoscGguf::Str(self.napis()?)),
            9 => {
                let typ_el = self.u32()?;
                let ile = self.u64()?;
                if let Some(rozm) = wielkosc_skalara(typ_el) {
                    let pierwsze = ile.min(256) as usize;
                    let mut lista = Vec::with_capacity(pierwsze);
                    for _ in 0..pierwsze {
                        let w = self.wartosc(typ_el, glebokosc + 1)?;
                        lista.push(match w {
                            WartoscGguf::Int(v) => Some(v),
                            _ => None,
                        });
                    }
                    let pozostale = ile - pierwsze as u64;
                    let bajty = pozostale.checked_mul(rozm).ok_or(())?;
                    self.pomin(bajty)?;
                    Ok(WartoscGguf::Lista(lista))
                } else {
                    for _ in 0..ile {
                        let _ = self.wartosc(typ_el, glebokosc + 1)?;
                    }
                    Ok(WartoscGguf::Inne)
                }
            }
            10 => {
                let v = self.u64()?;
                Ok(i64::try_from(v)
                    .map(WartoscGguf::Int)
                    .unwrap_or(WartoscGguf::Inne))
            }
            11 => Ok(WartoscGguf::Int(self.i64()?)),
            12 => {
                self.pomin(8)?;
                Ok(WartoscGguf::Float)
            }
            _ => Err(()),
        }
    }
}

enum WartoscGguf {
    Int(i64),
    Bool,
    Float,
    Str(String),
    Lista(Vec<Option<i64>>),
    Inne,
}

fn wielkosc_skalara(typ: u32) -> Option<u64> {
    match typ {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4 | 5 | 6 => Some(4),
        10 | 11 | 12 => Some(8),
        _ => None,
    }
}

fn metadane_gguf(sciezka: &Path) -> GgufMeta {
    let Ok(plik) = fs::File::open(sciezka) else {
        return GgufMeta::default();
    };
    let mut r = CzytnikGguf { r: plik };
    let czytaj_meta = |r: &mut CzytnikGguf<fs::File>| -> Result<GgufMeta, ()> {
        let mut magic = [0u8; 4];
        r.czytaj_buf(&mut magic)?;
        if &magic != b"GGUF" {
            return Err(());
        }
        let wersja = r.u32()?;
        if wersja < 2 {
            return Err(());
        }
        let _tensory = r.u64()?;
        let ile = r.u64()?;
        let mut wynik = GgufMeta::default();
        static ARCH_RE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\A[\w.-]{1,40}\z").expect("wzór architektury"));
        for _ in 0..ile.min(10_000) {
            let klucz = r.napis()?;
            let typ = r.u32()?;
            let w = r.wartosc(typ, 0)?;
            match (&klucz, &w) {
                (k, WartoscGguf::Str(s))
                    if k.as_str() == "general.architecture" && ARCH_RE.is_match(s) =>
                {
                    wynik.architektura = Some(s.to_owned());
                }
                (k, WartoscGguf::Str(s)) if k.as_str() == "general.size_label" => {
                    let t = s.trim();
                    if !t.is_empty() && t.chars().count() <= 40 {
                        wynik.rozmiar_etykieta = Some(t.to_owned());
                    }
                }
                _ => {}
            }
            let pole = GGUF_POLA.iter().find_map(|(k, pole)| {
                if klucz_w_polu(&klucz, *k) {
                    Some(*pole)
                } else {
                    None
                }
            });
            let Some(pole) = pole else {
                continue;
            };
            let wartosc = match w {
                WartoscGguf::Int(v) if v > 0 => Some(v),
                WartoscGguf::Lista(lista) => lista
                    .into_iter()
                    .flatten()
                    .filter(|v| *v > 0)
                    .max(),
                _ => None,
            };
            if let Some(v) = wartosc {
                ustaw_pole_gguf(&mut wynik, pole, v);
            }
        }
        Ok(wynik)
    };
    czytaj_meta(&mut r).unwrap_or_default()
}

fn klucz_w_polu(klucz: &str, pole: &str) -> bool {
    !klucz.starts_with("tokenizer.")
        && !klucz.starts_with("general.")
        && klucz.ends_with(&format!(".{pole}"))
}

fn parametry_z_gguf(sciezka: &Path) -> ParametryPliku {
    if !sciezka.is_file() {
        return ParametryPliku::default();
    }
    let meta = metadane_gguf(sciezka);
    if meta.is_empty() {
        return ParametryPliku::default();
    }
    let mut out = ParametryPliku::default();
    if meta.okno_treningu > 0 {
        out.okno_treningowe = Some(meta.okno_treningu);
    }
    let eksperci = meta.eksperci;
    let akt_e = meta.eksperci_aktywni;
    let mut cal = None;
    let mut akt = None;
    if let Some(etykieta) = meta.rozmiar_etykieta.as_deref() {
        let (c, a) = parsuj_parametry_z_nazwy(etykieta);
        cal = c;
        akt = a;
    }
    if cal.is_none() {
        let (c, a) = parametry_z_architektury(&ArchParametry {
            warstwy: meta.warstwy,
            wymiar: meta.wymiar,
            glowy: meta.glowy,
            glowy_kv: meta.glowy_kv,
            wymiar_glowy: meta.wymiar_klucza,
            ffn: meta.ffn,
            vocab: 128_000,
            eksperci,
            eksperci_aktywni: akt_e,
            ffn_eksperta: meta.ffn_eksperta,
            ffn_wspolny: meta.ffn_wspolny,
            tied: false,
        });
        cal = c;
        akt = a;
    } else if eksperci > 1 && akt_e > 0 && akt == cal {
        let udzial = (0.12 + 0.88 * (akt_e as f64 / eksperci as f64)).min(1.0);
        akt = cal.map(|c| zaokr(c * udzial, 2));
    }
    if let Some(c) = cal {
        out.parametry_mld = Some(c);
        out.aktywne_mld = akt;
        out.zrodlo = Some("gguf");
    }
    out
}

fn fmt_mld(v: f64, pl: bool) -> String {
    let mut s = format!("{v:.1}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if pl {
        format!("{} mld", s.replace('.', ","))
    } else {
        format!("{s}B")
    }
}

fn fmt_okno(n: i64, pl: bool) -> String {
    let znak = if n < 0 { "-" } else { "" };
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(if pl { ' ' } else { ',' });
        }
        out.push(c);
    }
    format!("{znak}{out}")
}

fn etykieta_rozmiaru(param: Option<f64>, akt: Option<f64>, szacunek: bool, pl: bool) -> String {
    let Some(p) = param else {
        return String::new();
    };
    let mut baza = if let Some(a) = akt {
        if a < p - 0.05 {
            if pl {
                format!(
                    "model {}, {} aktywnych",
                    fmt_mld(p, true),
                    fmt_mld(a, true)
                )
            } else {
                format!(
                    "{} model, {} active",
                    fmt_mld(p, false),
                    fmt_mld(a, false)
                )
            }
        } else if pl {
            format!("model {}", fmt_mld(p, true))
        } else {
            format!("{} model", fmt_mld(p, false))
        }
    } else if pl {
        format!("model {}", fmt_mld(p, true))
    } else {
        format!("{} model", fmt_mld(p, false))
    };
    if szacunek {
        baza.push_str(if pl { ", szacunek" } else { ", estimate" });
    }
    baza
}

fn liczba_z_info(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => system::py_strip(s).parse::<f64>().ok(),
        _ => None,
    }
}

fn prefill_z_info(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    if !prawdziwa(v) {
        return None;
    }
    let x = match v {
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => system::py_strip(s).parse::<f64>().ok()?,
        _ => return None,
    };
    if x == 0.0 { None } else { Some(x) }
}

fn tryb_dla_z_info(
    model: &str,
    dostawca: &str,
    wybor: &str,
    info: Option<&Map<String, Value>>,
) -> Value {
    let dost_raw = system::py_strip(dostawca).to_lowercase();
    let dost = dost_raw.strip_prefix("custom:").unwrap_or(dost_raw.as_str());
    let mut wyb = system::py_strip(wybor).to_lowercase();
    if !matches!(wyb.as_str(), "lekki" | "pelny") || dost != DOSTAWCA {
        wyb.clear();
    }
    let mut inf = info.cloned().unwrap_or_default();
    let mut param = liczba_z_info(inf.get("parametry_mld"));
    let mut akt = liczba_z_info(inf.get("aktywne_mld"));
    if param.is_none() && dost == DOSTAWCA && !model.is_empty() {
        let (c, a) = parsuj_parametry_z_nazwy(model);
        if let Some(c) = c {
            param = Some(c);
            akt = a;
            inf.insert("szacunek".to_owned(), Value::Bool(true));
            inf.insert("zrodlo".to_owned(), Value::String("szacunek".to_owned()));
        }
    }
    let szac = inf.get("szacunek").is_some_and(prawdziwa);
    let okno_ur = inf
        .get("okno_uruchomione")
        .and_then(|v| int_dodatni_json(Some(v)));
    let okno_tr = inf
        .get("okno_treningowe")
        .and_then(|v| int_dodatni_json(Some(v)));
    let okno = okno_ur.or(okno_tr);
    let efektywne = akt.or(param);
    let prefill = prefill_z_info(inf.get("prefill_ts"));
    let rozm_pl = etykieta_rozmiaru(param, akt, szac, true);
    let rozm_en = etykieta_rozmiaru(param, akt, szac, false);
    let mut nieznany = false;
    let (auto_tryb, auto_kod, auto_pl, auto_en) = if dost != DOSTAWCA {
        (
            "pelny",
            "chmura",
            "Pełny Jarvo".to_owned(),
            "Full Jarvo".to_owned(),
        )
    } else if okno_ur.is_some_and(|o| o < PROG_OKNA_LEKKI)
        || (okno_ur.is_none() && okno_tr.is_some_and(|o| o < PROG_OKNA_LEKKI))
    {
        let o = okno_ur.or(okno_tr).unwrap_or(0);
        let kod = if okno_ur.is_some() {
            "male_okno"
        } else {
            "male_okno_treningu"
        };
        (
            "lekki",
            kod,
            format!(
                "Tryb lekki: okno {} tokenów (poniżej 64 000)",
                fmt_okno(o, true)
            ),
            format!(
                "Light mode: window {} tokens (below 64,000)",
                fmt_okno(o, false)
            ),
        )
    } else if prefill.is_some_and(|p| p >= PROG_PREFILL_PELNY) {
        let p = prefill.unwrap_or(0.0);
        (
            "pelny",
            "szybki_prefill",
            format!("Pełny Jarvo: model czyta {p:.0} tokenów na sekundę"),
            format!("Full Jarvo: the model reads {p:.0} tokens per second"),
        )
    } else if prefill.is_some() {
        let p = prefill.unwrap_or(0.0);
        let min = 47000.0 / p / 60.0;
        (
            "lekki",
            "wolny_prefill",
            format!(
                "Tryb lekki: model czyta {p:.0} tokenów na sekundę, pełna instrukcja (ok. 47 tys.) zajęłaby ok. {min:.0} min"
            ),
            format!(
                "Light mode: the model reads {p:.0} tokens per second, the full prompt (about 47k) would take about {min:.0} min"
            ),
        )
    } else if efektywne.is_some_and(|e| e < PROG_PARAMETROW_MLD) {
        (
            "lekki",
            "maly_model",
            format!("Tryb lekki: krótka instrukcja, bez narzędzi floty ({rozm_pl})"),
            format!("Light mode: short prompt, no fleet tools ({rozm_en})"),
        )
    } else if efektywne.is_none() {
        nieznany = true;
        (
            "pelny",
            "nieznany_rozmiar",
            "Nie znam rozmiaru modelu lokalnego, więc używam trybu pełnego. Możesz przełączyć przez /tryb lekki."
                .to_owned(),
            "Local model size is unknown, so full mode is used. You can switch with /tryb lekki.".to_owned(),
        )
    } else {
        (
            "pelny",
            "duzy_model",
            if rozm_pl.is_empty() {
                "Pełny Jarvo".to_owned()
            } else {
                format!("Pełny Jarvo ({rozm_pl})")
            },
            if rozm_en.is_empty() {
                "Full Jarvo".to_owned()
            } else {
                format!("Full Jarvo ({rozm_en})")
            },
        )
    };
    let mut ostrzezenie_pl = String::new();
    let mut ostrzezenie_en = String::new();
    let (tryb, zrodlo, kod, pl, en) = if wyb == "lekki" {
        let dod_pl = if rozm_pl.is_empty() {
            String::new()
        } else {
            format!(": {rozm_pl}")
        };
        let dod_en = if rozm_en.is_empty() {
            String::new()
        } else {
            format!(": {rozm_en}")
        };
        nieznany = false;
        (
            "lekki",
            "reczny",
            "reczny_lekki",
            format!("Tryb lekki (wybrany ręcznie{dod_pl})"),
            format!("Light mode (manual{dod_en})"),
        )
    } else if wyb == "pelny" {
        let dod_pl = if rozm_pl.is_empty() {
            String::new()
        } else {
            format!(": {rozm_pl}")
        };
        let dod_en = if rozm_en.is_empty() {
            String::new()
        } else {
            format!(": {rozm_en}")
        };
        nieznany = false;
        if auto_tryb == "lekki" {
            ostrzezenie_pl = "Uwaga: pełny Jarvo wysyła modelowi ok. 47 tys. tokenów instrukcji i narzędzi. Na małym modelu lokalnym czytanie może trwać kilka minut.".to_owned();
            ostrzezenie_en = "Warning: full Jarvo sends about 47k tokens of instructions and tools. On a small local model reading the prompt may take several minutes.".to_owned();
        }
        (
            "pelny",
            "reczny",
            "reczny_pelny",
            format!("Pełny Jarvo (wybrany ręcznie{dod_pl})"),
            format!("Full Jarvo (manual{dod_en})"),
        )
    } else {
        (auto_tryb, "auto", auto_kod, auto_pl, auto_en)
    };
    let wybor_out = if wyb.is_empty() { "auto" } else { wyb.as_str() };
    let zrodlo_rozmiaru = inf
        .get("zrodlo")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| "nieznane".to_owned());
    let mut out = Map::new();
    out.insert("tryb".to_owned(), Value::String(tryb.to_owned()));
    out.insert("wybor".to_owned(), Value::String(wybor_out.to_owned()));
    out.insert("zrodlo".to_owned(), Value::String(zrodlo.to_owned()));
    out.insert("powod_kod".to_owned(), Value::String(kod.to_owned()));
    out.insert("powod".to_owned(), Value::String(pl));
    out.insert("powod_en".to_owned(), Value::String(en));
    out.insert("ostrzezenie".to_owned(), Value::String(ostrzezenie_pl));
    out.insert("ostrzezenie_en".to_owned(), Value::String(ostrzezenie_en));
    out.insert(
        "parametry_mld".to_owned(),
        param.map(Value::from).unwrap_or(Value::Null),
    );
    out.insert(
        "aktywne_mld".to_owned(),
        akt.or(param).map(Value::from).unwrap_or(Value::Null),
    );
    out.insert(
        "okno".to_owned(),
        okno.map(Value::from).unwrap_or(Value::Null),
    );
    out.insert(
        "okno_uruchomione".to_owned(),
        okno_ur.map(Value::from).unwrap_or(Value::Null),
    );
    out.insert(
        "okno_treningowe".to_owned(),
        okno_tr.map(Value::from).unwrap_or(Value::Null),
    );
    out.insert("szacunek".to_owned(), Value::Bool(szac));
    out.insert("nieznany_rozmiar".to_owned(), Value::Bool(nieznany));
    out.insert("zrodlo_rozmiaru".to_owned(), Value::String(zrodlo_rozmiaru));
    out.insert(
        "prefill_ts".to_owned(),
        prefill.map(Value::from).unwrap_or(Value::Null),
    );
    out.insert("lokalny".to_owned(), Value::Bool(dost == DOSTAWCA));
    Value::Object(out)
}

fn sciezka_modelu_ze_stanu(m: &Map<String, Value>) -> String {
    if let Some(v) = m.get("model_plik").filter(|v| prawdziwa(v)) {
        return tekst_pythona(v);
    }
    if let Some(Value::Array(argv)) = m.get("argv")
        && argv.len() >= 2
    {
        for flaga in ["--model", "-m"] {
            if let Some(pos) = argv[..argv.len() - 1]
                .iter()
                .position(|x| x.as_str() == Some(flaga))
            {
                return tekst_pythona(&argv[pos + 1]);
            }
        }
    }
    String::new()
}

fn alias_ze_stanu(m: &Map<String, Value>) -> String {
    if let Some(Value::Array(argv)) = m.get("argv")
        && argv.len() >= 2
        && let Some(pos) = argv[..argv.len() - 1]
            .iter()
            .position(|x| x.as_str() == Some("--alias"))
    {
        return tekst_pythona(&argv[pos + 1]);
    }
    if let Some(v) = m.get("model_api_id").filter(|v| prawdziwa(v)) {
        return tekst_pythona(v);
    }
    if let Some(v) = m.get("model_id").filter(|v| prawdziwa(v)) {
        return tekst_pythona(v);
    }
    String::new()
}

fn parsuj_modele_raw(bajty: &[u8], adres: &str) -> Result<Vec<Value>, BladLokalnego> {
    let ograniczone = if bajty.len() > ODPOWIEDZ_MAKS {
        &bajty[..ODPOWIEDZ_MAKS]
    } else {
        bajty
    };
    let tekst = std::str::from_utf8(ograniczone).map_err(|_| BladLokalnego::nowy("nie_openai", adres))?;
    let dane: Value = serde_json::from_str(tekst).map_err(|_| BladLokalnego::nowy("nie_openai", adres))?;
    let Value::Object(mapa) = dane else {
        return Err(BladLokalnego::nowy("nie_openai", adres));
    };
    let Some(Value::Array(lista)) = mapa.get("data") else {
        return Err(BladLokalnego::nowy("nie_openai", adres));
    };
    Ok(lista.clone())
}

async fn modele_raw(
    client: &reqwest::Client,
    adres: &str,
    klucz: &str,
    czas: f64,
) -> Result<Vec<Value>, BladLokalnego> {
    let url = format!("{}/models", adres.trim_end_matches('/'));
    let mut naglowki: Vec<(&str, String)> = vec![("Accept", "application/json".to_owned())];
    if !klucz.is_empty() {
        naglowki.push(("Authorization", format!("Bearer {klucz}")));
    }
    let wynik = http_get(
        client,
        &url,
        &naglowki,
        Duration::from_secs_f64(czas),
        ODPOWIEDZ_MAKS + 1,
    )
    .await;
    let (status, bajty) = match wynik {
        Ok(v) => v,
        Err(_) => return Err(BladLokalnego::nowy("brak_serwera", adres)),
    };
    if status == 401 || status == 403 {
        return Err(BladLokalnego::nowy("klucz", adres));
    }
    if !(200..300).contains(&status) {
        return Err(BladLokalnego::nowy("nie_openai", adres));
    }
    let adres_klon = adres.to_owned();
    match tokio::task::spawn_blocking(move || parsuj_modele_raw(&bajty, &adres_klon)).await {
        Ok(wynik) => wynik,
        Err(_) => Err(BladLokalnego::nowy("nie_openai", adres)),
    }
}

fn przetworz_rozmiary(dane: &[Value], stan_uslugi: &Value) -> Map<String, Value> {
    let stan_obiekt = stan_uslugi.as_object();
    let ma_stan = stan_obiekt.is_some_and(|m| !m.is_empty());
    let sciezka_stanu = stan_obiekt
        .map(sciezka_modelu_ze_stanu)
        .unwrap_or_default();
    let alias_stanu = stan_obiekt.map(alias_ze_stanu).unwrap_or_default();
    let okno_stanu = stan_obiekt
        .and_then(|m| m.get("kontekst"))
        .and_then(|v| int_dodatni_json(Some(v)));
    let ile = dane.len();
    let mut out = Map::new();
    for m in dane.iter().take(MODELE_MAKS) {
        let Some(obiekt) = m.as_object() else {
            continue;
        };
        let Some(Value::String(mid)) = obiekt.get("id") else {
            continue;
        };
        if system::py_strip(mid).is_empty() {
            continue;
        }
        let meta = obiekt
            .get("meta")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut okno_ur = int_dodatni_json(obiekt.get("context_length"))
            .or_else(|| int_dodatni_json(obiekt.get("context_window")))
            .or_else(|| int_dodatni_json(meta.get("n_ctx")));
        let mut okno_tr = int_dodatni_json(meta.get("n_ctx_train"));
        let pasuje_stan = ma_stan
            && (mid == &alias_stanu
                || mid == &sciezka_stanu
                || (ile == 1 && !sciezka_stanu.is_empty()));
        if okno_ur.is_none() && pasuje_stan && okno_stanu.is_some() {
            okno_ur = okno_stanu;
        }
        let mut param: Option<f64> = None;
        let mut akt: Option<f64> = None;
        let mut zrodlo = "nieznane".to_owned();
        let mut szacunek = false;
        let n_params = meta
            .get("n_params")
            .filter(|v| prawdziwa(v))
            .or_else(|| obiekt.get("n_params").filter(|v| prawdziwa(v)))
            .or_else(|| obiekt.get("parameters").filter(|v| prawdziwa(v)));
        if let Some(Value::Number(n)) = n_params
            && let Some(f) = n.as_f64()
            && f > 1e6
        {
            let p = zaokr(f / 1e9, 2);
            param = Some(p);
            akt = Some(p);
            zrodlo = "serwer".to_owned();
        }
        let mut kandydaci = vec![mid.clone()];
        if pasuje_stan && !sciezka_stanu.is_empty() && &sciezka_stanu != mid {
            kandydaci.push(sciezka_stanu.clone());
        }
        for k in kandydaci {
            if k.is_empty() || k.contains('\n') || k.contains('\0') {
                continue;
            }
            let kp = Path::new(&k);
            let inf = if kp.is_file()
                && kp
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("gguf"))
            {
                parametry_z_gguf(kp)
            } else if kp.is_dir() && kp.join("config.json").is_file() {
                parametry_z_configu_mlx(kp)
            } else {
                ParametryPliku::default()
            };
            if inf.is_empty() {
                continue;
            }
            if okno_tr.is_none() && inf.okno_treningowe.is_some() {
                okno_tr = inf.okno_treningowe;
            }
            if let Some(p) = inf.parametry_mld
                && (param.is_none() || inf.aktywne_mld != Some(p))
            {
                param = Some(p);
                akt = inf.aktywne_mld.or(Some(p));
                zrodlo = inf.zrodlo.unwrap_or("nieznane").to_owned();
                szacunek = false;
            }
            break;
        }
        let (mut naz_cal, mut naz_akt) = parsuj_parametry_z_nazwy(mid);
        if naz_cal.is_none()
            && let Some(Value::String(nazwa)) = obiekt.get("name")
        {
            let (c, a) = parsuj_parametry_z_nazwy(nazwa);
            naz_cal = c;
            naz_akt = a;
        }
        if naz_cal.is_none() && pasuje_stan && !sciezka_stanu.is_empty() {
            let nazwa = sciezka_stanu
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("");
            let (c, a) = parsuj_parametry_z_nazwy(nazwa);
            naz_cal = c;
            naz_akt = a;
        }
        if param.is_none() && naz_cal.is_some() {
            param = naz_cal;
            akt = naz_akt;
            zrodlo = "szacunek".to_owned();
            szacunek = true;
        } else if param.is_some()
            && akt == param
            && naz_akt.is_some()
            && naz_cal.is_some()
            && naz_akt < naz_cal
        {
            akt = naz_akt;
        }
        let mut wpis = Map::new();
        wpis.insert(
            "okno_uruchomione".to_owned(),
            okno_ur.map(Value::from).unwrap_or(Value::Null),
        );
        wpis.insert(
            "okno_treningowe".to_owned(),
            okno_tr.map(Value::from).unwrap_or(Value::Null),
        );
        wpis.insert(
            "parametry_mld".to_owned(),
            param.map(Value::from).unwrap_or(Value::Null),
        );
        wpis.insert(
            "aktywne_mld".to_owned(),
            akt.or(param).map(Value::from).unwrap_or(Value::Null),
        );
        wpis.insert("zrodlo".to_owned(), Value::String(zrodlo));
        wpis.insert("szacunek".to_owned(), Value::Bool(szacunek));
        out.insert(mid.clone(), Value::Object(wpis));
    }
    out
}

async fn rozmiary(
    client: &reqwest::Client,
    adres: &str,
    klucz: &str,
    czas: f64,
    stan_uslugi: Option<&Value>,
) -> Result<Map<String, Value>, BladLokalnego> {
    let dane = modele_raw(client, adres, klucz, czas).await?;
    let stan = stan_uslugi.cloned().unwrap_or(Value::Null);
    let out = tokio::task::spawn_blocking(move || przetworz_rozmiary(&dane, &stan))
        .await
        .unwrap_or_default();
    Ok(out)
}

fn porty_skanowania(dostepne: bool) -> Vec<(u16, String)> {
    let mut lista: Vec<(u16, String)> = PORTY.iter().map(|(p, n)| (*p, (*n).to_owned())).collect();
    if !dostepne {
        return lista;
    }
    let Some(u) = uklad_instalacji() else {
        return lista;
    };
    let stan = wczytaj_json(&u.stan.join(PLIK_USLUGI));
    let port = stan.get("port").and_then(int_pythona).unwrap_or(0);
    if port <= 0 || port > u16::MAX as i64 {
        return lista;
    }
    let port = port as u16;
    let mlx = stan.get("silnik").and_then(Value::as_str) == Some("mlx");
    let et = if mlx { "MLX" } else { "llama-server" };
    if let Some(idx) = lista.iter().position(|(p, _)| *p == port) {
        if mlx {
            lista[idx].1 = et.to_owned();
        }
        return lista;
    }
    lista.insert(0, (port, et.to_owned()));
    lista
}

async fn serwery(stan: &Stan, odswiez: bool) -> Vec<Value> {
    let _guard = stan.serwery_zamek.lock().await;
    {
        let cache = stan.serwery_cache.lock().unwrap_or_else(|e| e.into_inner());
        if !odswiez
            && let Some((kiedy, lista)) = cache.as_ref()
            && kiedy.elapsed().as_secs_f64() < PAMIEC_S
        {
            return lista.clone();
        }
    }
    let dostepne = stan.dostepne;
    let porty = tokio::task::spawn_blocking(move || porty_skanowania(dostepne))
        .await
        .unwrap_or_else(|_| porty_skanowania(false));
    let mut zadania = Vec::with_capacity(porty.len());
    for (port, nazwa) in porty {
        let client = stan.http.clone();
        zadania.push(tokio::spawn(async move {
            let adres = format!("http://127.0.0.1:{port}/v1");
            let lista = sprawdz_http(client, adres.clone(), String::new(), CZAS_WYKRYCIA_S)
                .await
                .ok()?;
            let mut wpis = Map::new();
            wpis.insert("adres".to_owned(), Value::String(adres));
            wpis.insert("nazwa".to_owned(), Value::String(nazwa));
            wpis.insert("port".to_owned(), Value::from(port));
            let modele: Vec<Value> = lista.keys().map(|k| Value::String(k.clone())).collect();
            wpis.insert("modele".to_owned(), Value::Array(modele));
            let mut okna = Map::new();
            for (k, v) in &lista {
                if let Some(c) = v.get("context_length")
                    && prawdziwa(c)
                {
                    okna.insert(k.clone(), c.clone());
                }
            }
            wpis.insert("okna".to_owned(), Value::Object(okna));
            Some(Value::Object(wpis))
        }));
    }
    let mut wynik = Vec::new();
    for zadanie in zadania {
        if let Ok(Some(wpis)) = zadanie.await {
            wynik.push(wpis);
        }
    }
    {
        let mut cache = stan.serwery_cache.lock().unwrap_or_else(|e| e.into_inner());
        *cache = Some((Instant::now(), wynik.clone()));
    }
    wynik
}

fn ustawienie(stan: &Stan) -> Value {
    if !stan.dostepne {
        return Value::Object(Map::new());
    }
    let Some(u) = uklad_instalacji() else {
        return Value::Object(Map::new());
    };
    wczytaj_json(&u.stan.join(PLIK_LOCAL_AI))
}

fn podlaczony_z_ustawienia(d: &Value) -> String {
    if d.get("wlaczony").is_some_and(prawdziwa) {
        match d.get("adres") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        }
    } else {
        String::new()
    }
}

fn uklad_instalacji() -> Option<Uklad> {
    let mut u = sciezki::uklad(&Proces).ok()?;
    let zapis = wczytaj_json(&u.stan.join("srodowisko.json"));
    if let Some(Value::String(s)) = zapis.get("UV_CACHE_DIR") {
        let p = Path::new(s);
        if p.is_absolute()
            && p.file_name() == Some(OsStr::new("uv"))
            && let Some(cache) = p.parent()
        {
            let a = system::abspath(cache.as_os_str()).ok();
            let b = system::abspath(u.cache.as_os_str()).ok();
            if let (Some(a), Some(b)) = (a, b)
                && system::normcase(a.as_os_str()) != system::normcase(b.as_os_str())
            {
                u.cache = cache.to_path_buf();
            }
        }
    }
    Some(u)
}

fn model_zapasowy(u: &Uklad, d: &Value, lista: Option<&Map<String, Value>>) -> String {
    if let Some(l) = lista
        && !l.is_empty()
        && let Some((k, _)) = l.iter().next()
    {
        return k.clone();
    }
    if let Some(v) = d.get("model")
        && prawdziwa(v)
    {
        return tekst_pythona(v);
    }
    let stan_u = wczytaj_json(&u.stan.join(PLIK_USLUGI));
    if let Some(Value::Array(argv)) = stan_u.get("argv")
        && argv.len() >= 2
        && let Some(pos) = argv[..argv.len() - 1]
            .iter()
            .position(|x| x.as_str() == Some("--alias"))
    {
        return tekst_pythona(&argv[pos + 1]);
    }
    if let Some(v) = stan_u.get("model_api_id")
        && prawdziwa(v)
    {
        return tekst_pythona(v);
    }
    if let Some(Value::Array(argv)) = stan_u.get("argv")
        && argv.len() >= 2
        && let Some(pos) = argv[..argv.len() - 1]
            .iter()
            .position(|x| x.as_str() == Some("--model"))
    {
        return tekst_pythona(&argv[pos + 1]);
    }
    String::new()
}

fn wpis_local_ai(d: &Value, lista: Option<&Map<String, Value>>, z_kluczem: bool) -> Value {
    let nazwa = d
        .get("nazwa")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| NAZWA.to_owned());
    let adres = d
        .get("adres")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| ADRES.to_owned());
    let wlaczony = d.get("wlaczony").is_some_and(prawdziwa);
    let mut w = Map::new();
    w.insert("name".to_owned(), Value::String(nazwa));
    w.insert("base_url".to_owned(), Value::String(adres));
    w.insert("api_mode".to_owned(), Value::String("chat_completions".to_owned()));
    w.insert("discover_models".to_owned(), Value::Bool(true));
    w.insert("enabled".to_owned(), Value::Bool(wlaczony));
    if z_kluczem {
        w.insert("key_env".to_owned(), Value::String(KLUCZ_ENV.to_owned()));
    }
    if let Some(l) = lista
        && !l.is_empty()
    {
        w.insert("models".to_owned(), Value::Object(l.clone()));
    }
    Value::Object(w)
}

fn linia_env_nazwa(linia: &str) -> Option<String> {
    let mut s = linia.trim_start_matches(system::py_isspace);
    if let Some(reszta) = s.strip_prefix("export")
        && reszta.starts_with(system::py_isspace)
    {
        s = reszta.trim_start_matches(system::py_isspace);
    }
    let mut znaki = s.char_indices();
    let (_, pierwszy) = znaki.next()?;
    if !(pierwszy.is_ascii_alphabetic() || pierwszy == '_') {
        return None;
    }
    let mut koniec = pierwszy.len_utf8();
    for (i, c) in znaki {
        if c.is_ascii_alphanumeric() || c == '_' {
            koniec = i + c.len_utf8();
        } else {
            break;
        }
    }
    let nazwa = &s[..koniec];
    let reszta = s[koniec..].trim_start_matches(system::py_isspace);
    if reszta.starts_with('=') {
        Some(nazwa.to_owned())
    } else {
        None
    }
}

fn linia_env_rozbij(linia: &str) -> Option<(String, String)> {
    let mut s = linia.trim_start_matches(system::py_isspace);
    if s.starts_with('#') {
        return None;
    }
    if let Some(reszta) = s.strip_prefix("export")
        && reszta.starts_with(system::py_isspace)
    {
        s = reszta.trim_start_matches(system::py_isspace);
    }
    let mut znaki = s.char_indices();
    let (_, pierwszy) = znaki.next()?;
    if !(pierwszy.is_ascii_alphabetic() || pierwszy == '_') {
        return None;
    }
    let mut koniec = pierwszy.len_utf8();
    for (i, c) in znaki {
        if c.is_ascii_alphanumeric() || c == '_' {
            koniec = i + c.len_utf8();
        } else {
            break;
        }
    }
    let nazwa = &s[..koniec];
    let reszta = s[koniec..].trim_start_matches(system::py_isspace);
    let reszta = reszta.strip_prefix('=')?;
    Some((nazwa.to_owned(), system::py_strip(reszta).to_owned()))
}

fn ustaw_zmienna(env_path: &Path, nazwa: &str, wartosc: &str) -> Result<(), ()> {
    let tekst = match fs::read(env_path) {
        Ok(dane) => String::from_utf8(dane).map_err(|_| ())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return Err(()),
    };
    let mut wynik: Vec<String> = Vec::new();
    let mut jest = false;
    for linia in ftekst::linie(&tekst) {
        if linia_env_nazwa(linia).as_deref() == Some(nazwa) {
            if !jest {
                wynik.push(format!("{nazwa}={wartosc}"));
                jest = true;
            }
            continue;
        }
        wynik.push(linia.to_owned());
    }
    if !jest {
        wynik.push(format!("{nazwa}={wartosc}"));
    }
    let tresc = format!("{}\n", wynik.join("\n"));
    przenosne::zapisz_atomowo(env_path, tresc.as_bytes(), Some(0o600), 20).map_err(|_| ())?;
    przenosne::chron(env_path, Some(false)).map_err(|_| ())
}

fn podziel_blok_env(tekst: &str) -> (Vec<String>, Vec<String>) {
    let mut outside = Vec::new();
    let mut inside = Vec::new();
    let mut w_bloku = false;
    for linia in ftekst::linie(tekst) {
        let s = system::py_strip(linia);
        if s == SHARE_BEGIN {
            w_bloku = true;
        } else if s == SHARE_END {
            w_bloku = false;
        } else if w_bloku {
            inside.push(linia.to_owned());
        } else {
            outside.push(linia.to_owned());
        }
    }
    (outside, inside)
}

fn przypisania_env(linie: &[String]) -> Map<String, Value> {
    let mut out = Map::new();
    for linia in linie {
        if let Some((nazwa, wartosc)) = linia_env_rozbij(linia) {
            let mut wpis = Map::new();
            wpis.insert("linia".to_owned(), Value::String(system::py_strip(linia).to_owned()));
            wpis.insert("wartosc".to_owned(), Value::String(wartosc));
            out.insert(nazwa, Value::Object(wpis));
        }
    }
    out
}

fn czy_dzielony(klucz: &str) -> bool {
    !NEVER_SHARED.contains(&klucz) && SHARE_SUFFIXES.iter().any(|s| klucz.ends_with(*s))
}

fn skrot_klucza(wartosc: &str) -> String {
    let skrot = jarvo_rdzen::fundament::skrot::sha256_hex(wartosc.as_bytes());
    skrot.chars().take(16).collect()
}

fn share_keys_sync(home: &Path, nadpisz: &HashSet<String>) -> Result<(), ()> {
    let mut root_tekst = String::new();
    let root_env = home.join(".env");
    if root_env.exists() {
        root_tekst = String::from_utf8(fs::read(&root_env).map_err(|_| ())?).map_err(|_| ())?;
    }
    let (root_outside, _) = podziel_blok_env(&root_tekst);
    let root_przypisania = przypisania_env(&root_outside);
    let mut shared: Map<String, Value> = Map::new();
    for (klucz, wpis) in &root_przypisania {
        let wartosc = wpis.get("wartosc").and_then(Value::as_str).unwrap_or("");
        if !wartosc.is_empty() && czy_dzielony(klucz) {
            shared.insert(klucz.clone(), wpis.clone());
        }
    }
    let state_path = home.join(SHARE_STATE);
    let mut state: Map<String, Value> = match wczytaj_json(&state_path) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let profiles_dir = home.join("profiles");
    let mut profile: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = fs::read_dir(&profiles_dir) {
        for wpis in rd.flatten() {
            let p = wpis.path();
            if p.is_dir() && p.join("config.yaml").exists() {
                profile.push(p);
            }
        }
    }
    profile.sort_by(|a, b| {
        let na = a
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let nb = b
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        na.cmp(&nb)
    });
    for prof in &profile {
        let nazwa = prof
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let env_path = prof.join(".env");
        let tekst_raw = if env_path.exists() {
            String::from_utf8(fs::read(&env_path).map_err(|_| ())?).map_err(|_| ())?
        } else {
            String::new()
        };
        let tekst = przenosne::nowe_linie(&tekst_raw).into_owned();
        let (outside, inside) = podziel_blok_env(&tekst);
        let mut outside: Vec<String> = outside
            .into_iter()
            .filter(|linia| {
                let Some((k, _)) = linia_env_rozbij(linia) else {
                    return true;
                };
                !(nadpisz.contains(&k) && shared.contains_key(&k))
            })
            .collect();
        let przyp_out = przypisania_env(&outside);
        let mut own: HashSet<String> = HashSet::new();
        for (k, v) in &przyp_out {
            let wartosc = v.get("wartosc").and_then(Value::as_str).unwrap_or("");
            if !wartosc.is_empty() {
                own.insert(k.clone());
            }
        }
        let last: Map<String, Value> = match state.get(&nazwa) {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        let przyp_in = przypisania_env(&inside);
        for (k, v) in &przyp_in {
            let wartosc = v.get("wartosc").and_then(Value::as_str).unwrap_or("");
            if wartosc.is_empty() || own.contains(k) {
                continue;
            }
            let poprzedni = last.get(k).and_then(Value::as_str);
            if let Some(poprzedni) = poprzedni
                && skrot_klucza(wartosc) != poprzedni
            {
                let w_shared = shared.get(k);
                let inna = match w_shared {
                    Some(s) => s.get("wartosc").and_then(Value::as_str).unwrap_or("") != wartosc,
                    None => true,
                };
                if inna {
                    outside.push(v.get("linia").and_then(Value::as_str).unwrap_or("").to_owned());
                    own.insert(k.clone());
                }
            }
        }
        let mut blok: Vec<String> = Vec::new();
        let mut klucze_shared: Vec<&String> = shared.keys().collect();
        klucze_shared.sort();
        for k in klucze_shared {
            if own.contains(k) {
                continue;
            }
            if let Some(linia) = shared.get(k).and_then(|v| v.get("linia")).and_then(Value::as_str) {
                blok.push(linia.to_owned());
            }
        }
        while outside.last().is_some_and(|l| system::py_strip(l).is_empty()) {
            outside.pop();
        }
        let mut nowy = format!("{}\n", outside.join("\n"));
        if !blok.is_empty() {
            nowy.push('\n');
            nowy.push_str(SHARE_BEGIN);
            nowy.push('\n');
            nowy.push_str(&blok.join("\n"));
            nowy.push('\n');
            nowy.push_str(SHARE_END);
            nowy.push('\n');
        }
        if nowy != tekst {
            przenosne::zapisz_atomowo(&env_path, nowy.as_bytes(), Some(0o600), 10).map_err(|_| ())?;
            przenosne::chron(&env_path, Some(false)).map_err(|_| ())?;
        }
        let mut stan_profilu = Map::new();
        for (k, v) in &shared {
            if own.contains(k) {
                continue;
            }
            let wartosc = v.get("wartosc").and_then(Value::as_str).unwrap_or("");
            stan_profilu.insert(k.clone(), Value::String(skrot_klucza(wartosc)));
        }
        state.insert(nazwa, Value::Object(stan_profilu));
    }
    let tresc = dumps(&Value::Object(state), false, false, Some(1));
    przenosne::zapisz_atomowo(&state_path, tresc.as_bytes(), Some(0o600), 10).map_err(|_| ())?;
    przenosne::chron(&state_path, Some(false)).map_err(|_| ())
}

fn json_do_yaml(v: &Value) -> Yaml {
    match v {
        Value::Null => Yaml::Null,
        Value::Bool(b) => Yaml::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Yaml::Number(i.into())
            } else if let Some(u) = n.as_u64() {
                Yaml::Number(u.into())
            } else if let Some(f) = n.as_f64() {
                Yaml::Number(f.into())
            } else {
                Yaml::Null
            }
        }
        Value::String(s) => Yaml::String(s.clone()),
        Value::Array(a) => Yaml::Sequence(a.iter().map(json_do_yaml).collect()),
        Value::Object(m) => {
            let mut mapa = serde_yaml::Mapping::new();
            for (k, v) in m {
                mapa.insert(Yaml::String(k.clone()), json_do_yaml(v));
            }
            Yaml::Mapping(mapa)
        }
    }
}

fn yaml_do_json(v: &Yaml) -> Value {
    match v {
        Yaml::Null => Value::Null,
        Yaml::Bool(b) => Value::Bool(*b),
        Yaml::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::from(i)
            } else if let Some(u) = n.as_u64() {
                Value::from(u)
            } else if let Some(f) = n.as_f64() {
                Value::from(f)
            } else {
                Value::Null
            }
        }
        Yaml::String(s) => Value::String(s.clone()),
        Yaml::Sequence(a) => Value::Array(a.iter().map(yaml_do_json).collect()),
        Yaml::Mapping(m) => {
            let mut mapa = Map::new();
            for (k, v) in m {
                let klucz = match k {
                    Yaml::String(s) => s.clone(),
                    inne => match yaml_do_json(inne) {
                        Value::String(s) => s,
                        inne => tekst_pythona(&inne),
                    },
                };
                mapa.insert(klucz, yaml_do_json(v));
            }
            Value::Object(mapa)
        }
        Yaml::Tagged(t) => yaml_do_json(&t.value),
    }
}

fn json_porownanie(v: &Value) -> String {
    dumps(v, false, true, None)
}

fn ustaw_sciezke_json(wezel: &mut Value, czesci: &[&str], wartosc: &Value) -> bool {
    if czesci.is_empty() {
        return false;
    }
    if !wezel.is_object() {
        *wezel = Value::Object(Map::new());
    }
    let Some(obj) = wezel.as_object_mut() else {
        return false;
    };
    if czesci.len() > 1 {
        let klucz = czesci[0];
        if !matches!(obj.get(klucz), Some(Value::Object(_))) {
            obj.insert(klucz.to_owned(), Value::Object(Map::new()));
        }
        let Some(dziecko) = obj.get_mut(klucz) else {
            return false;
        };
        return ustaw_sciezke_json(dziecko, &czesci[1..], wartosc);
    }
    let ostatni_oryg = czesci[0];
    let plus_minus = ostatni_oryg.ends_with('+') || ostatni_oryg.ends_with('-');
    let usun = ostatni_oryg.ends_with('-');
    let ostatni = if plus_minus {
        &ostatni_oryg[..ostatni_oryg.len() - 1]
    } else {
        ostatni_oryg
    };

    let nowa = if plus_minus {
        let stara_lista: Vec<Value> = match obj.get(ostatni) {
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        let stara_pusta = stara_lista.is_empty();
        let kogo: HashSet<String> = match wartosc {
            Value::Array(a) => {
                if usun {
                    a.iter()
                        .map(|x| match x {
                            Value::String(s) => s.clone(),
                            inne => tekst_pythona(inne),
                        })
                        .collect()
                } else {
                    a.iter()
                        .filter_map(|x| x.as_object())
                        .filter_map(|m| m.get("provider"))
                        .map(|p| match p {
                            Value::String(s) => s.clone(),
                            inne => tekst_pythona(inne),
                        })
                        .collect()
                }
            }
            _ => HashSet::new(),
        };
        let mut wynik: Vec<Value> = stara_lista
            .into_iter()
            .filter(|e| {
                let provider = e.as_object().and_then(|m| m.get("provider"));
                let kogo_klucz = provider.map(|p| match p {
                    Value::String(s) => s.clone(),
                    inne => tekst_pythona(inne),
                });
                !kogo_klucz.is_some_and(|k| kogo.contains(&k))
            })
            .collect();
        if !usun && let Value::Array(a) = wartosc {
            wynik.extend(a.iter().cloned());
        }
        if wynik.is_empty() && stara_pusta {
            return false;
        }
        Value::Array(wynik)
    } else {
        wartosc.clone()
    };
    let obecna = obj.get(ostatni).cloned().unwrap_or(Value::Null);
    if json_porownanie(&obecna) != json_porownanie(&nowa) {
        obj.insert(ostatni.to_owned(), nowa);
        true
    } else {
        false
    }
}

fn ustaw_klucze_json(cfg: &mut Value, klucze: &Map<String, Value>) -> bool {
    let mut zmiana = false;
    let mut pary: Vec<(&String, &Value)> = klucze.iter().collect();
    pary.sort_by(|a, b| a.0.cmp(b.0));
    for (klucz, wartosc) in pary {
        let czesci: Vec<&str> = klucz.split('.').collect();
        if czesci.is_empty() {
            continue;
        }
        if ustaw_sciezke_json(cfg, &czesci, wartosc) {
            zmiana = true;
        }
    }
    zmiana
}

fn ustaw_w_profilach(u: &Uklad, klucze: &Map<String, Value>) -> Result<Vec<String>, ()> {
    let mut agenci: Vec<&String> = klucze
        .keys()
        .filter(|a| u.dane.join("profiles").join(a.as_str()).join("config.yaml").is_file())
        .collect();
    if agenci.is_empty() {
        return Ok(Vec::new());
    }
    agenci.sort();
    let mut przed: Vec<(String, Vec<u8>)> = Vec::new();
    for agent in &agenci {
        let config = u.dane.join("profiles").join(agent.as_str()).join("config.yaml");
        przed.push(((*agent).clone(), fs::read(&config).map_err(|_| ())?));
    }
    let mut zmienione = Vec::new();
    for (agent, stare) in przed {
        let config = u.dane.join("profiles").join(agent.as_str()).join("config.yaml");
        let tekst = przenosne::czytaj_tekst(&config, Kodowanie::Utf8, 10).map_err(|_| ())?;
        let cfg_yaml = serde_yaml::from_str::<Yaml>(&tekst).map_err(|_| ())?;
        let mut cfg = if matches!(cfg_yaml, Yaml::Null) {
            Value::Object(Map::new())
        } else {
            yaml_do_json(&cfg_yaml)
        };
        let Some(Value::Object(klucze_agenta)) = klucze.get(&agent) else {
            continue;
        };
        if ustaw_klucze_json(&mut cfg, klucze_agenta) {
            let yaml_nowy = json_do_yaml(&cfg);
            let mut nowy = serde_yaml::to_string(&yaml_nowy).map_err(|_| ())?;
            if !nowy.ends_with('\n') {
                nowy.push('\n');
            }
            #[cfg(unix)]
            let tryb = {
                use std::os::unix::fs::PermissionsExt;
                fs::metadata(&config).ok().map(|m| m.permissions().mode() & 0o777)
            };
            #[cfg(not(unix))]
            let tryb: Option<u32> = None;
            przenosne::zapisz_tekst(&config, &nowy, tryb).map_err(|_| ())?;
            let po = fs::read(&config).map_err(|_| ())?;
            if po != stare {
                zmienione.push(agent);
            }
        }
    }
    Ok(zmienione)
}

fn as_posix(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn losowy_hex(ile: usize) -> String {
    let mut bajty = vec![0u8; ile];
    let _ = getrandom::getrandom(&mut bajty);
    let mut out = String::with_capacity(ile * 2);
    for b in bajty {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn yaml_skalar(v: &Value) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => (if *b { "true" } else { "false" }).to_owned(),
        Value::Number(_) => tekst_pythona(v),
        Value::String(s) => serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_owned()),
        _ => "null".to_owned(),
    }
}

fn yaml_klucz(k: &str) -> String {
    static PROSTY: LazyLock<Regex> = LazyLock::new(|| Regex::new(PROSTY_KLUCZ_RE).unwrap());
    if PROSTY.is_match(k) {
        k.to_owned()
    } else {
        serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_owned())
    }
}

fn yaml_linie(val: &Value, wciecie: usize) -> Vec<String> {
    let pref = "  ".repeat(wciecie);
    match val {
        Value::Object(m) => {
            if m.is_empty() {
                return vec![format!("{pref}{{}}")];
            }
            let mut out = Vec::new();
            for (k, v) in m {
                let kk = yaml_klucz(k);
                match v {
                    Value::Object(m2) if !m2.is_empty() => {
                        out.push(format!("{pref}{kk}:"));
                        out.extend(yaml_linie(v, wciecie + 1));
                    }
                    Value::Array(a) if !a.is_empty() => {
                        out.push(format!("{pref}{kk}:"));
                        out.extend(yaml_linie(v, wciecie + 1));
                    }
                    Value::Object(_) => out.push(format!("{pref}{kk}: {{}}")),
                    Value::Array(_) => out.push(format!("{pref}{kk}: []")),
                    _ => out.push(format!("{pref}{kk}: {}", yaml_skalar(v))),
                }
            }
            out
        }
        Value::Array(a) => {
            if a.is_empty() {
                return vec![format!("{pref}[]")];
            }
            let mut out = Vec::new();
            for item in a {
                let zlozone = matches!(item, Value::Object(m) if !m.is_empty())
                    || matches!(item, Value::Array(x) if !x.is_empty());
                if zlozone {
                    out.push(format!("{pref}-"));
                    out.extend(yaml_linie(item, wciecie + 1));
                } else {
                    out.push(format!("{pref}- {}", yaml_skalar(item)));
                }
            }
            out
        }
        _ => vec![format!("{pref}{}", yaml_skalar(val))],
    }
}

fn wpis_local_ai_lekkiego(d: &Value, lista: &Map<String, Value>) -> Value {
    let mut baza = if prawdziwa(d) {
        match wpis_local_ai(d, Some(lista), d.get("z_kluczem").is_some_and(prawdziwa)) {
            Value::Object(m) => m,
            _ => Map::new(),
        }
    } else {
        let mut m = Map::new();
        m.insert("name".to_owned(), Value::String(NAZWA.to_owned()));
        m.insert("base_url".to_owned(), Value::String(ADRES.to_owned()));
        m.insert("api_mode".to_owned(), Value::String("chat_completions".to_owned()));
        m.insert("discover_models".to_owned(), Value::Bool(true));
        m.insert("enabled".to_owned(), Value::Bool(false));
        m
    };
    let mut extra = Map::new();
    extra.insert("max_tokens".to_owned(), Value::from(1024));
    let mut chat = Map::new();
    chat.insert("enable_thinking".to_owned(), Value::Bool(false));
    extra.insert("chat_template_kwargs".to_owned(), Value::Object(chat));
    extra.insert("reasoning_budget".to_owned(), Value::from(0));
    baza.insert("extra_body".to_owned(), Value::Object(extra));
    Value::Object(baza)
}

fn konfig_lekkiego(u: &Uklad, d: &Value, lista: &Map<String, Value>) -> Value {
    let model = {
        let m = model_zapasowy(u, d, Some(lista));
        if m.is_empty() { "local-model".to_owned() } else { m }
    };
    let mut model_map = Map::new();
    model_map.insert("provider".to_owned(), Value::String(DOSTAWCA.to_owned()));
    model_map.insert("default".to_owned(), Value::String(model));
    let mut providers = Map::new();
    providers.insert(DOSTAWCA.to_owned(), wpis_local_ai_lekkiego(d, lista));
    let mut agent = Map::new();
    agent.insert("reasoning_effort".to_owned(), Value::String("none".to_owned()));
    agent.insert("max_turns".to_owned(), Value::from(4));
    agent.insert("execution_guidance".to_owned(), Value::Bool(false));
    agent.insert("task_completion_guidance".to_owned(), Value::Bool(false));
    agent.insert("parallel_tool_call_guidance".to_owned(), Value::Bool(false));
    agent.insert("tool_use_enforcement".to_owned(), Value::Bool(false));
    agent.insert("environment_probe".to_owned(), Value::Bool(false));
    agent.insert("bot_mode_protocol".to_owned(), Value::Bool(false));
    agent.insert("stall_guards".to_owned(), Value::Bool(false));
    let mut memory = Map::new();
    memory.insert("memory_enabled".to_owned(), Value::Bool(false));
    memory.insert("user_profile_enabled".to_owned(), Value::Bool(false));
    let mut skills = Map::new();
    skills.insert("creation_nudge_interval".to_owned(), Value::from(0));
    let mut toolsets = Map::new();
    toolsets.insert("api_server".to_owned(), Value::Array(Vec::new()));
    let mut hints_api = Map::new();
    hints_api.insert("replace".to_owned(), Value::String(WSKAZOWKA_PLATFORMY.to_owned()));
    let mut hints = Map::new();
    hints.insert("api_server".to_owned(), Value::Object(hints_api));
    let mut terminal = Map::new();
    terminal.insert("backend".to_owned(), Value::String("local".to_owned()));
    terminal.insert(
        "cwd".to_owned(),
        Value::String(as_posix(&u.dane.join("profiles").join(PROFIL_LEKKI))),
    );
    let mut security = Map::new();
    security.insert("protected_instruction_files".to_owned(), Value::Bool(false));
    let mut updates = Map::new();
    updates.insert("check".to_owned(), Value::Bool(false));
    let mut plugins = Map::new();
    plugins.insert(
        "enabled".to_owned(),
        Value::Array(vec![Value::String(WTYCZKA_STYLU.to_owned())]),
    );
    plugins.insert("load_timeout_seconds".to_owned(), Value::from(120));
    let mut cfg = Map::new();
    cfg.insert("model".to_owned(), Value::Object(model_map));
    cfg.insert("providers".to_owned(), Value::Object(providers));
    cfg.insert("agent".to_owned(), Value::Object(agent));
    cfg.insert("memory".to_owned(), Value::Object(memory));
    cfg.insert("skills".to_owned(), Value::Object(skills));
    cfg.insert("platform_toolsets".to_owned(), Value::Object(toolsets));
    cfg.insert("platform_hints".to_owned(), Value::Object(hints));
    cfg.insert("terminal".to_owned(), Value::Object(terminal));
    cfg.insert("security".to_owned(), Value::Object(security));
    cfg.insert("updates".to_owned(), Value::Object(updates));
    cfg.insert("plugins".to_owned(), Value::Object(plugins));
    Value::Object(cfg)
}

fn konfig_yaml_lekkiego(u: &Uklad, d: &Value, lista: &Map<String, Value>) -> String {
    let naglowek = "# Profil pomocniczy trybu lekkiego (jarvo/lekki_profil.py): nie jest agentem floty.\n\
# Krótka instrukcja, zero narzędzi, bez pamięci i skilli, wyłączone myślenie i limit max_tokens.\n";
    let cfg = konfig_lekkiego(u, d, lista);
    format!("{naglowek}{}\n", yaml_linie(&cfg, 0).join("\n"))
}

fn zapisz_jesli_inny(plik: &Path, tresc: &str, tryb: Option<u32>) -> Result<bool, ()> {
    if plik.is_file()
        && let Ok(stara) = fs::read_to_string(plik)
    {
        let stara = przenosne::nowe_linie(&stara);
        if &*stara == tresc {
            return Ok(false);
        }
    }
    if let Some(kat) = plik.parent() {
        fs::create_dir_all(kat).map_err(|_| ())?;
    }
    przenosne::zapisz_atomowo(plik, tresc.as_bytes(), None, 20).map_err(|_| ())?;
    if let Some(tryb) = tryb {
        if tryb == 0o600 {
            let _ = przenosne::chron(plik, Some(false));
        } else if !jarvo_rdzen::sciezki::WINDOWS {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(plik, fs::Permissions::from_mode(tryb));
            }
        }
    }
    Ok(true)
}

fn zapewnij_env_lekkiego(u: &Uklad, kat: &Path, d: &Value) -> Result<bool, ()> {
    static KLUCZ_API: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?m){KLUCZ_API_RE}")).unwrap());
    static LOCAL_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?m){LOCAL_KEY_RE}")).unwrap());
    let plik = kat.join(".env");
    let tekst_raw = if plik.is_file() {
        fs::read_to_string(&plik).unwrap_or_default()
    } else {
        String::new()
    };
    let tekst = przenosne::nowe_linie(&tekst_raw).into_owned();
    let mut nowy = tekst.clone();
    if !KLUCZ_API.is_match(&nowy) {
        if !nowy.is_empty() && !nowy.ends_with('\n') {
            nowy.push('\n');
        }
        nowy.push_str(&format!("API_SERVER_KEY={}\n", losowy_hex(32)));
    }
    if d.get("z_kluczem").is_some_and(prawdziwa) {
        let glowny = u.dane.join(".env");
        let g_tekst = fs::read_to_string(&glowny).unwrap_or_default();
        if let Some(m) = LOCAL_KEY.captures(&g_tekst)
            && let Some(wartosc) = m.get(1)
        {
            let linia = format!("LOCAL_AI_API_KEY={}", wartosc.as_str());
            if LOCAL_KEY.is_match(&nowy) {
                nowy = LOCAL_KEY
                    .replacen(&nowy, 1, regex::NoExpand(linia.as_str()))
                    .into_owned();
            } else {
                if !nowy.is_empty() && !nowy.ends_with('\n') {
                    nowy.push('\n');
                }
                nowy.push_str(&linia);
                nowy.push('\n');
            }
        }
    }
    if nowy == tekst {
        return Ok(false);
    }
    zapisz_jesli_inny(&plik, &nowy, Some(0o600))
}

fn lekki_profil_zapewnij(u: &Uklad, d: &Value, lista: &Map<String, Value>) -> Result<bool, ()> {
    let kat = u.dane.join("profiles").join(PROFIL_LEKKI);
    fs::create_dir_all(&kat).map_err(|_| ())?;
    let mut zm = false;
    zm |= zapisz_jesli_inny(&kat.join("SOUL.md"), SOUL, None)?;
    zm |= zapisz_jesli_inny(&kat.join("config.yaml"), &konfig_yaml_lekkiego(u, d, lista), None)?;
    zm |= zapewnij_env_lekkiego(u, &kat, d)?;
    let wtyczka = u.dane.join("plugins").join(WTYCZKA_STYLU);
    if wtyczka.is_dir()
        && let Ok(true) = przenosne::ustaw_dowiazanie(&kat.join("plugins").join(WTYCZKA_STYLU), &wtyczka)
    {
        zm = true;
    }
    let wtyczki = kat.join("plugins");
    if wtyczki.is_dir()
        && let Ok(rd) = fs::read_dir(&wtyczki)
    {
        for wpis in rd.flatten() {
            let p = wpis.path();
            if p.file_name().and_then(|s| s.to_str()) != Some(WTYCZKA_STYLU)
                && przenosne::jest_dowiazaniem(&p)
                && przenosne::usun_dowiazanie(&p).is_ok()
            {
                zm = true;
            }
        }
    }
    Ok(zm)
}

fn zapasowy_klucze(u: &Uklad, d: &Value, lista: Option<&Map<String, Value>>) -> Map<String, Value> {
    let mut out = Map::new();
    let model = if d.get("wlaczony").is_some_and(prawdziwa) {
        model_zapasowy(u, d, lista)
    } else {
        String::new()
    };
    if !model.is_empty() {
        let mut wpis = Map::new();
        wpis.insert("provider".to_owned(), Value::String(DOSTAWCA.to_owned()));
        wpis.insert("model".to_owned(), Value::String(model));
        out.insert(
            "fallback_providers+".to_owned(),
            Value::Array(vec![Value::Object(wpis)]),
        );
    } else {
        out.insert(
            "fallback_providers-".to_owned(),
            Value::Array(vec![Value::String(DOSTAWCA.to_owned())]),
        );
    }
    out
}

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

type WynikWlaczenia = Result<(Vec<String>, Vec<String>, (String, String)), ()>;

fn wlacz_local_ai(
    u: &Uklad,
    adres: &str,
    lista: &Map<String, Value>,
    z_kluczem: bool,
    domyslny: bool,
) -> WynikWlaczenia {
    let mut d = Map::new();
    d.insert("wlaczony".to_owned(), Value::Bool(true));
    d.insert("nazwa".to_owned(), Value::String(NAZWA.to_owned()));
    d.insert("adres".to_owned(), Value::String(adres.to_owned()));
    if z_kluczem {
        d.insert("z_kluczem".to_owned(), Value::Bool(true));
    }
    let d_val = Value::Object(d);
    let model = model_zapasowy(u, &d_val, Some(lista));
    let mut d_zm = match d_val {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if !model.is_empty() {
        d_zm.insert("model".to_owned(), Value::String(model.clone()));
    }
    if domyslny {
        d_zm.insert("domyslny".to_owned(), Value::Bool(true));
    }
    let d_final = Value::Object(d_zm);
    let tresc = format!("{}\n", dumps(&d_final, false, false, Some(2)));
    przenosne::zapisz_atomowo(&u.stan.join(PLIK_LOCAL_AI), tresc.as_bytes(), None, 20).map_err(|_| ())?;
    let mut agenci: Vec<String> = Vec::new();
    if let Ok(rd) = fs::read_dir(u.dane.join("profiles")) {
        for wpis in rd.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if nazwa == PROFIL_LEKKI {
                continue;
            }
            if wpis.path().join("config.yaml").symlink_metadata().is_ok() {
                agenci.push(nazwa);
            }
        }
    }
    agenci.sort();
    let w = wpis_local_ai(&d_final, Some(lista), z_kluczem);
    let mut zmiany = Map::new();
    zmiany.insert(format!("providers.{DOSTAWCA}"), w);
    for (k, v) in zapasowy_klucze(u, &d_final, Some(lista)) {
        zmiany.insert(k, v);
    }
    let mut pierwszy = lista.keys().next().cloned().unwrap_or_default();
    if pierwszy.is_empty() {
        pierwszy = model;
    }
    if domyslny && !pierwszy.is_empty() {
        zmiany.insert("model.provider".to_owned(), Value::String(DOSTAWCA.to_owned()));
        zmiany.insert("model.default".to_owned(), Value::String(pierwszy));
    }
    let mut mapa_agentow = Map::new();
    for agent in &agenci {
        mapa_agentow.insert(agent.clone(), Value::Object(zmiany.clone()));
    }
    let zmienione = ustaw_w_profilach(u, &mapa_agentow)?;
    let lekki = lekki_profil_zapewnij(u, &d_final, lista)?;
    let mut profile = zmienione;
    if lekki {
        profile.push(PROFIL_LEKKI.to_owned());
    }
    let restart = if profile.is_empty() {
        ("bez_zmian".to_owned(), String::new())
    } else {
        restart_bramy_gdy_wolno(u)
    };
    Ok((profile, agenci, restart))
}

fn zapisz_klucz(home: &Path, klucz: &str) -> Result<(), ()> {
    ustaw_zmienna(&home.join(".env"), KLUCZ_ENV, klucz)?;
    share_keys_sync(home, &HashSet::new())
}

async fn podlacz(stan: Arc<Stan>, adres: String, klucz: String, domyslny: bool) -> Result<Value, BladAkcji> {
    let adres = tokio::task::spawn_blocking(move || adres_serwera(&adres))
        .await
        .map_err(|_| BladAkcji::Wewnetrzny)?
        .map_err(BladAkcji::Lokalny)?;
    let klucz = system::py_strip(&klucz).to_owned();
    let lista = sprawdz_http(stan.http.clone(), adres.clone(), klucz.clone(), CZAS_SPRAWDZENIA_S)
        .await
        .map_err(BladAkcji::Lokalny)?;
    if !stan.dostepne {
        return Err(BladAkcji::Lokalny(BladLokalnego::brak_instalacji()));
    }
    let Some(u) = uklad_instalacji() else {
        return Err(BladAkcji::Wewnetrzny);
    };
    let home = stan.home.clone();
    let adres_k = adres.clone();
    let lista_k = lista.clone();
    let klucz_k = klucz.clone();
    let z_kluczem = !klucz.is_empty();
    let (restart, opis, _profile, _agenci) =
        tokio::task::spawn_blocking(move || -> Result<(String, String, Vec<String>, Vec<String>), ()> {
            if z_kluczem {
                zapisz_klucz(&home, &klucz_k)?;
            }
            let (profile, agenci, (wynik, opis)) = wlacz_local_ai(&u, &adres_k, &lista_k, z_kluczem, domyslny)?;
            Ok((wynik, opis, profile, agenci))
        })
        .await
        .map_err(|_| BladAkcji::Wewnetrzny)?
        .map_err(|_| BladAkcji::Wewnetrzny)?;
    {
        let mut cache = stan.serwery_cache.lock().unwrap_or_else(|e| e.into_inner());
        *cache = None;
        let mut rozmiary = stan.rozmiary_cache.lock().unwrap_or_else(|e| e.into_inner());
        *rozmiary = None;
    }
    let mut wynik = Map::new();
    wynik.insert("adres".to_owned(), Value::String(adres));
    let modele: Vec<Value> = lista.keys().map(|k| Value::String(k.clone())).collect();
    wynik.insert("modele".to_owned(), Value::Array(modele));
    wynik.insert("restart".to_owned(), Value::String(restart.clone()));
    let (pl, en) = restart_zdanie(&restart);
    wynik.insert("uwaga".to_owned(), Value::String(pl.replace("{opis}", &opis)));
    wynik.insert("uwaga_en".to_owned(), Value::String(en.replace("{opis}", &opis)));
    if domyslny {
        let home2 = stan.home.clone();
        let jd = stan.jarvo_dir.clone();
        tokio::task::spawn_blocking(move || {
            rutyny_po_mozgu(&home2, &jd);
        })
        .await
        .map_err(|_| BladAkcji::Wewnetrzny)?;
        let home3 = stan.home.clone();
        let jd2 = stan.jarvo_dir.clone();
        let got = tokio::task::spawn_blocking(move || gotowosc_calosc(&home3, &jd2))
            .await
            .map_err(|_| BladAkcji::Wewnetrzny)?;
        wynik.insert("domyslny".to_owned(), Value::Bool(true));
        wynik.insert("gotowosc".to_owned(), got);
    }
    Ok(Value::Object(wynik))
}

fn karty_w_toku(u: &Uklad) -> Result<Vec<hq_prace::Karta>, ()> {
    let mut bazy = vec![u.dane.join("kanban.db")];
    let boards = u.dane.join("kanban").join("boards");
    if let Ok(rd) = fs::read_dir(&boards) {
        let mut katalogi: Vec<PathBuf> = rd.flatten().map(|w| w.path()).filter(|p| p.is_dir()).collect();
        katalogi.sort();
        for kat in katalogi {
            let db = kat.join("kanban.db");
            if db.exists() {
                bazy.push(db);
            }
        }
    }
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    let mut karty = Vec::new();
    for db in bazy {
        let mut lista = hq_prace::karty_w_toku(&db, &mut przerwanie).map_err(|_| ())?;
        karty.append(&mut lista);
    }
    Ok(karty)
}

fn port_api_bramy(dane: &Path) -> Option<u16> {
    let tekst = przenosne::czytaj_tekst(&dane.join(".env"), Kodowanie::Utf8Sig, 10).ok()?;
    let mut wartosci: HashMap<String, String> = HashMap::new();
    for linia in ftekst::linie(&tekst) {
        let s = system::py_strip(linia);
        let s = s.strip_prefix("export ").unwrap_or(s);
        if let Some((k, v)) = s.split_once('=') {
            wartosci.insert(
                system::py_strip(k).to_owned(),
                system::py_strip(v).trim_matches(|c| c == '\'' || c == '"').to_owned(),
            );
        }
    }
    let klucz = wartosci.get("API_SERVER_KEY").map(String::as_str).unwrap_or("");
    if klucz.chars().count() < 16 {
        return None;
    }
    match wartosci.get("API_SERVER_PORT").and_then(|v| v.parse::<i64>().ok()) {
        Some(p) if (0..=u16::MAX as i64).contains(&p) => Some(p as u16),
        Some(_) => None,
        None => Some(8642),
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
            (vec![std::net::SocketAddr::new(IpAddr::V4(ip), port)], hh)
        }
        url::Host::Ipv6(ip) => {
            let hh = if url.port().is_some() {
                format!("[{ip}]:{port}")
            } else {
                format!("[{ip}]")
            };
            (vec![std::net::SocketAddr::new(IpAddr::V6(ip), port)], hh)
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

#[cfg(unix)]
fn zapytaj_brame(dane: &Path) -> Option<Value> {
    use std::os::unix::net::UnixStream;
    let bezposrednie = dane.join("gateway.sock");
    let sciezka = if bezposrednie.exists() {
        bezposrednie
    } else {
        let cel = przenosne::czytaj_tekst(&dane.join("gateway.sock.path"), Kodowanie::Utf8, 10).ok()?;
        let cel = system::py_strip(&cel);
        if cel.is_empty() {
            return None;
        }
        let p = PathBuf::from(cel);
        if p.exists() {
            p
        } else {
            return None;
        }
    };
    let mut strumien = UnixStream::connect(&sciezka).ok()?;
    let limit = Duration::from_secs(2);
    strumien.set_read_timeout(Some(limit)).ok()?;
    strumien.set_write_timeout(Some(limit)).ok()?;
    strumien
        .write_all(b"{\"verb\":\"identify\",\"id\":1,\"protocol\":1}\n")
        .ok()?;
    let mut czytnik = BufReader::new(strumien);
    let mut linia = String::new();
    czytnik.read_line(&mut linia).ok()?;
    let odp: Value = serde_json::from_str(&linia).ok()?;
    if odp.get("ok").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    odp.get("result").filter(|x| x.is_object()).cloned()
}

fn brama_gotowa(dane: &Path) -> bool {
    let port = port_api_bramy(dane);
    #[cfg(unix)]
    if zapytaj_brame(dane).is_none() {
        return false;
    }
    #[cfg(not(unix))]
    if port.is_none() {
        return false;
    }
    let Some(port) = port else {
        return true;
    };
    let adres = format!("http://127.0.0.1:{port}/health");
    match url::Url::parse(&adres) {
        Ok(url) => http_status_200(&url, Duration::from_secs(2)),
        Err(_) => false,
    }
}

fn zrestartuj_brame(u: &Uklad) -> String {
    let klucz = u.stan.join("nadzorca.klucz");
    let gniazdo = u.stan.join("nadzorca.sock");
    let ma_nadzorce = klucz.is_file() && (gniazdo.exists() || jarvo_rdzen::sciezki::WINDOWS);
    if ma_nadzorce {
        let mut cmd = Command::new("jarvo");
        cmd.args(["serwis", "--restart", "brama"]);
        cmd.stdin(Stdio::null());
        match proces::proba(&mut cmd, Duration::from_secs(30)) {
            Ok(Some(out)) if proces::kod(out.status) == 0 => "zrestartowana".to_owned(),
            Ok(Some(out)) => {
                let tekst = format!("{}{}", proces::tekst(&out.stdout), proces::tekst(&out.stderr));
                let ostatnia = ftekst::linie(&tekst)
                    .into_iter()
                    .rev()
                    .find(|l| !system::py_strip(l).is_empty())
                    .unwrap_or("")
                    .to_owned();
                format!("blad: {ostatnia}")
            }
            Ok(None) => "blad: przekroczono limit czasu".to_owned(),
            Err(e) => format!("blad: {e}"),
        }
    } else if brama_gotowa(&u.dane) {
        "bez_nadzorcy".to_owned()
    } else {
        "nie_dziala".to_owned()
    }
}

fn restart_bramy_gdy_wolno(u: &Uklad) -> (String, String) {
    let karty = match karty_w_toku(u) {
        Ok(k) => k,
        Err(_) => return ("nie_sprawdze".to_owned(), String::new()),
    };
    if !karty.is_empty() {
        let opis = karty
            .iter()
            .take(3)
            .map(|k| {
                let wykonawca = if k.wykonawca.is_empty() {
                    "?"
                } else {
                    k.wykonawca.as_str()
                };
                format!("„{}” ({wykonawca})", k.tytul)
            })
            .collect::<Vec<_>>()
            .join(", ");
        return ("karty".to_owned(), format!("{} kart(y) kanbana ({opis})", karty.len()));
    }
    let praca = wczytaj_json(&u.dane.join("jarvo").join("state").join("praca.json"));
    if let Some(mapa) = praca.as_object() {
        let trwa: Vec<String> = match mapa.get("opis") {
            Some(Value::Array(a)) => a.iter().map(tekst_pythona).collect(),
            Some(Value::String(s)) => s.chars().map(|c| c.to_string()).collect(),
            Some(Value::Object(m)) => m.keys().cloned().collect(),
            _ => Vec::new(),
        }
        .into_iter()
        .filter(|x| !x.starts_with("s:"))
        .collect();
        if !trwa.is_empty() {
            let at = mapa
                .get("at")
                .filter(|v| prawdziwa(v))
                .and_then(|v| match v {
                    Value::Number(n) => n.as_f64(),
                    Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
                    Value::String(s) => parsuj::<f64>(s),
                    _ => None,
                })
                .unwrap_or(0.0);
            if czas_teraz() - at < 120.0 {
                let opis: String = trwa.join(", ").chars().take(200).collect();
                return ("praca".to_owned(), opis);
            }
        }
    }
    let wynik = zrestartuj_brame(u);
    if matches!(wynik.as_str(), "zrestartowana" | "nie_dziala" | "bez_nadzorcy") {
        return (wynik, String::new());
    }
    let opis = wynik
        .strip_prefix("blad:")
        .map(system::py_strip)
        .unwrap_or("")
        .to_owned();
    ("blad".to_owned(), opis)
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

fn zdrowie_bramy(api_base: &str) -> bool {
    let adres = format!("{}/health", api_base.trim_end_matches('/'));
    let Ok(url) = url::Url::parse(&adres) else {
        return false;
    };
    match url.scheme() {
        "http" => http_status_200(&url, Duration::from_millis(1500)),
        "https" => {
            let Ok(klient) = jarvo_rdzen::fundament::siec::Klient::z_limitem(Duration::from_millis(1500)) else {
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
    let slowa: Vec<&str> = tekst.split(system::py_isspace).filter(|s| !s.is_empty()).collect();
    for s in slowa.iter().rev() {
        let Some(t) = parsuj::<f64>(s) else {
            continue;
        };
        return Some((teraz - t).max(0.0));
    }
    None
}

fn brama_mloda(home: &Path, teraz: f64) -> bool {
    wiek_bramy(home, teraz).is_some_and(|w| w < 120.0)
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
        Some(Value::String(s)) if s == "starting" || s == "restarting"
    ) {
        return true;
    }
    d.get("desired_state").and_then(Value::as_str) == Some("running") && (-5.0..120.0).contains(&wiek)
}

fn lstrip_py(s: &str) -> &str {
    s.trim_start_matches(system::py_isspace)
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
        let wartosc = system::py_strip(po.trim_start_matches([' ', ':']));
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

fn wlasciciel_sciezka(sciezka: &Path) -> Value {
    static FIRMA_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*(?:→|->|\||;)\s*").unwrap());
    let mut imie = String::new();
    let mut firma = String::new();
    if let Ok(dane) = fs::read(sciezka) {
        let tekst = String::from_utf8_lossy(&dane);
        let tekst = przenosne::nowe_linie(&tekst);
        let tekst: String = tekst.chars().take(20_000).collect();
        let imie_raw = _pole(&tekst, "Imię / jak się zwracać").unwrap_or_default();
        let imie_czesc = imie_raw.split(',').next().unwrap_or("").split('(').next().unwrap_or("");
        imie = _czysty(imie_czesc, 40);
        let firma_raw = match _pole(&tekst, "Firma / marki (nazwa → strona → brand kit)") {
            Some(v) => v,
            None => _pole(&tekst, "Firma / marki").unwrap_or_default(),
        };
        let pierwsza = FIRMA_SPLIT.split(&firma_raw).next().unwrap_or("");
        firma = _czysty(pierwsza, 60);
    }
    let mut out = Map::new();
    out.insert("imie".to_owned(), Value::String(imie));
    out.insert("firma".to_owned(), Value::String(firma));
    Value::Object(out)
}

fn pierwsza_sesja_id(sciezka: &Path) -> Option<String> {
    let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 1).ok()?;
    let dane: Value = serde_json::from_str(&tekst).ok()?;
    let mapa = dane.as_object()?;
    mapa.get("watek_id").and_then(Value::as_str).map(str::to_owned)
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
        Yaml::Bool(b) => (if *b { "True" } else { "False" }).to_owned(),
        Yaml::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else if let Some(f) = n.as_f64() {
                jarvo_rdzen::fundament::json::repr_float(f)
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

fn dostawca(profil: &Path) -> (String, String) {
    let cfg = config_yaml(profil);
    let Some(m) = yaml_get(&cfg, "model") else {
        return (String::new(), String::new());
    };
    if !matches!(m, Yaml::Mapping(_)) {
        return (String::new(), String::new());
    }
    let provider = yaml_get(m, "provider").map(yaml_str_or_empty).unwrap_or_default();
    let provider = system::py_strip(&provider).to_lowercase();
    let base_url = yaml_get(m, "base_url").map(yaml_str_or_empty).unwrap_or_default();
    let base_url = system::py_strip(&base_url).to_owned();
    (provider, base_url)
}

fn klucze_dostawcy(d: &str) -> &'static [&'static str] {
    for (nazwa, zmienne) in KLUCZE_DOSTAWCOW {
        if nazwa == d {
            return zmienne;
        }
    }
    &[]
}

fn zmienna_obecna(profil: &Path, nazwy: &[String]) -> bool {
    let nazwy: Vec<&str> = nazwy.iter().filter(|n| !n.is_empty()).map(|n| n.as_str()).collect();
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
                    && yaml_get(l, "enabled").is_none_or(yaml_prawdziwa)
                    && yaml_get(l, "base_url").is_some_and(yaml_prawdziwa)
            });
        out.insert("dostawca".to_owned(), Value::String("local-ai".to_owned()));
        out.insert("polaczony".to_owned(), Value::Bool(ok));
        out.insert("sposob".to_owned(), Value::String("lokalny".to_owned()));
        return Value::Object(out);
    }
    if OAUTH_ZNANI.contains(&d.as_str()) {
        let ok = profil.join("auth.json").is_file();
        out.insert("dostawca".to_owned(), Value::String(d));
        out.insert("polaczony".to_owned(), Value::Bool(ok));
        out.insert("sposob".to_owned(), Value::String("oauth".to_owned()));
        return Value::Object(out);
    }
    let mut zmienne: Vec<String> = klucze_dostawcy(&d).iter().map(|s| (*s).to_owned()).collect();
    if zmienne.is_empty() {
        zmienne.push(format!("{}_API_KEY", d.to_uppercase().replace('-', "_")));
    }
    let polaczony = zmienna_obecna(profil, &zmienne);
    out.insert("dostawca".to_owned(), Value::String(d));
    out.insert("polaczony".to_owned(), Value::Bool(polaczony));
    out.insert("sposob".to_owned(), Value::String("klucz".to_owned()));
    Value::Object(out)
}

fn app_repo() -> Option<PathBuf> {
    let _root = std::env::var_os("JARVO_ROOT").filter(|v| !v.is_empty())?;
    let raw = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty())?;
    let p = PathBuf::from(raw);
    if p.join("jarvo").join("wiedza_cli.py").is_file() {
        Some(p)
    } else {
        None
    }
}

fn dane_instalacji(home: &Path) -> PathBuf {
    uklad_instalacji().map(|u| u.dane).unwrap_or_else(|| home.to_path_buf())
}

fn rutyny_ids(app: Option<&Path>) -> Vec<String> {
    static ID_RUTYNY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?m)^\s*-\s*id:\s*["']?([A-Za-z0-9_.-]+)"#).unwrap());
    let mut ids: Vec<String> = Vec::new();
    if let Some(app) = app {
        let plik = app.join("profiles").join("jarvo").join("cron").join("jobs.yaml");
        if let Ok(dane) = fs::read(&plik) {
            let tekst = String::from_utf8_lossy(&dane);
            let tekst = przenosne::nowe_linie(&tekst);
            for caps in ID_RUTYNY.captures_iter(tekst.as_ref()) {
                if let Some(m) = caps.get(1) {
                    let s = m.as_str().to_owned();
                    if !ids.contains(&s) {
                        ids.push(s);
                    }
                }
            }
        }
    }
    if ids.is_empty() {
        ids = vec![
            "jarvo-patrol".to_owned(),
            "jarvo-daily-brief".to_owned(),
            "jarvo-weekly-review".to_owned(),
            "jarvo-knowledge-freshness".to_owned(),
        ];
    }
    ids
}

struct RutynaStan {
    jest: bool,
    wlaczona: bool,
    biegla: bool,
}

fn stan_rutyn(home: &Path, app: Option<&Path>) -> (bool, Vec<RutynaStan>) {
    let dane = dane_instalacji(home);
    let plik = dane.join("profiles").join("jarvo").join("cron").join("jobs.json");
    let dane_json = wczytaj_json(&plik);
    let jobs = match dane_json.get("jobs") {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    let mut mapa: HashMap<String, Map<String, Value>> = HashMap::new();
    for j in jobs {
        if let Value::Object(m) = j {
            let id = m.get("id").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
            mapa.insert(id, m);
        }
    }
    let mut lista = Vec::new();
    for id in rutyny_ids(app) {
        if let Some(j) = mapa.get(&id) {
            let enabled = j.get("enabled").map(prawdziwa).unwrap_or(true);
            let state = j
                .get("state")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            let paused = system::py_strip(&state) == "paused" || j.get("paused_at").is_some_and(prawdziwa);
            let wlaczona = enabled && !paused;
            let biegla = j.get("last_run_at").is_some_and(prawdziwa);
            lista.push(RutynaStan {
                jest: true,
                wlaczona,
                biegla,
            });
        } else {
            lista.push(RutynaStan {
                jest: false,
                wlaczona: false,
                biegla: false,
            });
        }
    }
    (plik.is_file(), lista)
}

fn rutyny_dzialaja(home: &Path, _jarvo_dir: &Path) -> bool {
    let Some(app) = app_repo() else {
        return false;
    };
    let (_, lista) = stan_rutyn(home, Some(&app));
    lista.iter().any(|r| r.wlaczona)
}

fn rutyny_po_mozgu(home: &Path, jarvo_dir: &Path) {
    let Some(app) = app_repo() else {
        return;
    };
    let (_, lista) = stan_rutyn(home, Some(&app));
    let jest: Vec<&RutynaStan> = lista.iter().filter(|r| r.jest).collect();
    if jest.is_empty() || jest.iter().any(|r| r.wlaczona || r.biegla) {
        return;
    }
    let zapis = wczytaj_json(&jarvo_dir.join("state").join("rutyny.json"));
    if zapis.get("wlaczone").is_some() {
        return;
    }
    let mut cmd = Command::new("jarvo");
    cmd.args(["rutyny", "on"]);
    cmd.stdin(Stdio::null());
    let _ = proces::proba(&mut cmd, Duration::from_secs(120));
}

fn historia_jest(pierwsza: &Path, jarvo_dir: &Path) -> bool {
    if pierwsza_sesja_id(pierwsza).is_some() {
        return true;
    }
    let db = jarvo_dir.join("state").join("rozmowy.db");
    let Ok(conn) = rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return false;
    };
    let przed = czas_teraz() - 7.0 * 86400.0;
    let wynik: Result<i64, _> = conn.query_row(
        "SELECT count(*) FROM (SELECT 1 FROM watki w WHERE w.rodzaj != 'test' AND w.czat = 0 \
         AND w.utworzony_at < ?1 AND EXISTS (SELECT 1 FROM przebiegi p WHERE p.watek_id = w.id \
         AND p.stan = 'gotowe') LIMIT ?2)",
        rusqlite::params![przed, 5i64],
        |row| row.get(0),
    );
    wynik.map(|n| n >= 5).unwrap_or(false)
}

fn gotowosc_calosc(home: &Path, jarvo_dir: &Path) -> Value {
    let profil = home.join("profiles").join("jarvo");
    let user_md = jarvo_dir.join("knowledge").join("user").join("USER.md");
    let pierwsza = home.join("jarvo").join("state").join("pierwsza-sesja.json");
    let api_base = api_base_z_otoczenia();
    let w = wlasciciel_sciezka(&user_md);
    let ps = pierwsza_sesja_id(&pierwsza);
    let model = stan_modelu(&profil);
    let teraz = czas_teraz();
    let brama = if zdrowie_bramy(&api_base) {
        "ok"
    } else if brama_mloda(home, teraz) || stan_bramy_wstaje(home, teraz) {
        "startuje"
    } else {
        "niedostepna"
    };
    let imie_ok = w.get("imie").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
    let pierwsza_id = ps.clone().unwrap_or_default();
    let rutyny = rutyny_dzialaja(home, jarvo_dir);
    let historia = historia_jest(&pierwsza, jarvo_dir);
    let mut got = Map::new();
    got.insert("model".to_owned(), model);
    got.insert("brama".to_owned(), Value::String(brama.to_owned()));
    got.insert("profil_wlasciciela".to_owned(), Value::Bool(imie_ok));
    got.insert("pierwsza_sesja".to_owned(), Value::String(pierwsza_id));
    got.insert("rutyny".to_owned(), Value::Bool(rutyny));
    got.insert("historia".to_owned(), Value::Bool(historia));
    Value::Object(got)
}

#[derive(Debug, Clone, Default)]
struct MetaModel {
    architektura: String,
    warstwy: i64,
    wymiar: i64,
    glowy: i64,
    glowy_kv: i64,
    wymiar_klucza: i64,
    wymiar_wartosci: i64,
    okno_treningu: i64,
    ma_wizje: bool,
    kwant_bits: i64,
}

#[derive(Debug, Clone)]
struct ModelKatalog {
    nazwa: &'static str,
    nazwa_pelna: &'static str,
    glowny_plik: &'static str,
    kontekst: i64,
    min_ram_gb: f64,
    rozmiar: i64,
    meta: Option<MetaModel>,
}

fn meta_qwen3(warstwy: i64, wymiar: i64, glowy: i64, glowy_kv: i64, wymiar_klucza: i64) -> MetaModel {
    MetaModel {
        architektura: "qwen3".to_owned(),
        warstwy,
        wymiar,
        glowy,
        glowy_kv,
        wymiar_klucza,
        wymiar_wartosci: wymiar_klucza,
        okno_treningu: 40960,
        ma_wizje: false,
        kwant_bits: 0,
    }
}

fn katalog_modelu(id: &str) -> Option<ModelKatalog> {
    match id {
        "qwen4-35b-a3b" => Some(ModelKatalog {
            nazwa: "Qwen4 35B",
            nazwa_pelna: "Qwen4 35B A3B (IQ3_XXS)",
            glowny_plik: "Qwen4-35B-A3B-Uncensored-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf",
            kontekst: 262144,
            min_ram_gb: 30.0,
            rozmiar: 0,
            meta: None,
        }),
        "qwen3-8b" => Some(ModelKatalog {
            nazwa: "Qwen3 8B",
            nazwa_pelna: "Qwen3 8B (Q4_K_M)",
            glowny_plik: "Qwen3-8B-Q4_K_M.gguf",
            kontekst: KONTEKST_MIN,
            min_ram_gb: 12.0,
            rozmiar: 5_027_783_488,
            meta: Some(meta_qwen3(36, 4096, 32, 8, 128)),
        }),
        "qwen3-4b" => Some(ModelKatalog {
            nazwa: "Qwen3 4B",
            nazwa_pelna: "Qwen3 4B (Q4_K_M)",
            glowny_plik: "Qwen3-4B-Q4_K_M.gguf",
            kontekst: KONTEKST_MIN,
            min_ram_gb: 7.8,
            rozmiar: 2_497_280_256,
            meta: Some(meta_qwen3(36, 2560, 32, 8, 128)),
        }),
        "qwen3-1-7b" => Some(ModelKatalog {
            nazwa: "Qwen3 1.7B",
            nazwa_pelna: "Qwen3 1.7B (Q4_K_M)",
            glowny_plik: "Qwen3-1.7B-Q4_K_M.gguf",
            kontekst: KONTEKST_MIN,
            min_ram_gb: 5.5,
            rozmiar: 1_107_409_472,
            meta: Some(meta_qwen3(28, 2048, 16, 8, 128)),
        }),
        _ => None,
    }
}

#[derive(Debug, Clone)]
struct Sprzet {
    system: String,
    arch: String,
    platforma: String,
    ram_gb: f64,
    gpu_typ: String,
    gpu_nazwa: String,
    vram_gb: f64,
    sterownik: String,
    wired_limit_mb: i64,
    vram_wolne_gb: f64,
}

impl Sprzet {
    fn slownik(&self) -> Value {
        let mut out = Map::new();
        out.insert("system".to_owned(), Value::String(self.system.clone()));
        out.insert("arch".to_owned(), Value::String(self.arch.clone()));
        out.insert("platforma".to_owned(), Value::String(self.platforma.clone()));
        out.insert("ram_gb".to_owned(), Value::from(zaokr(self.ram_gb, 1)));
        out.insert("gpu_typ".to_owned(), Value::String(self.gpu_typ.clone()));
        out.insert("gpu_nazwa".to_owned(), Value::String(self.gpu_nazwa.clone()));
        out.insert("vram_gb".to_owned(), Value::from(zaokr(self.vram_gb, 1)));
        out.insert("sterownik".to_owned(), Value::String(self.sterownik.clone()));
        if self.wired_limit_mb > 0 {
            out.insert("wired_limit_mb".to_owned(), Value::from(self.wired_limit_mb));
        }
        if self.vram_wolne_gb > 0.0 {
            out.insert("vram_wolne_gb".to_owned(), Value::from(zaokr(self.vram_wolne_gb, 1)));
        }
        Value::Object(out)
    }
}

fn wykonaj_cicho(argv: &[&str], timeout: f64) -> (i32, String) {
    let Some((program, reszta)) = argv.split_first() else {
        return (-1, String::new());
    };
    let mut cmd = Command::new(*program);
    cmd.args(reszta.iter().copied());
    cmd.stdin(Stdio::null());
    match proces::proba(&mut cmd, Duration::from_secs_f64(timeout)) {
        Ok(Some(out)) => {
            let tekst = proces::tekst(&out.stdout);
            (proces::kod(out.status), system::py_strip(&tekst).to_owned())
        }
        _ => (-1, String::new()),
    }
}

fn ram_gb(system_s: &str) -> f64 {
    if system_s == "linux" {
        if let Ok(tekst) = fs::read_to_string("/proc/meminfo") {
            for linia in ftekst::linie(&tekst) {
                if linia.starts_with("MemTotal:")
                    && let Some(czesc) = linia.split_whitespace().nth(1)
                    && let Ok(kb) = czesc.parse::<i64>()
                {
                    return kb as f64 / (1024.0 * 1024.0);
                }
            }
        }
    } else if system_s == "macos" {
        let (kod, wyj) = wykonaj_cicho(&["sysctl", "-n", "hw.memsize"], 5.0);
        if kod == 0
            && !wyj.is_empty()
            && wyj.bytes().all(|b| b.is_ascii_digit())
            && let Ok(bajty) = wyj.parse::<i64>()
        {
            return bajty as f64 / (1024.0 * 1024.0 * 1024.0);
        }
    } else if system_s == "windows" {
        let (kod, wyj) = wykonaj_cicho(
            &[
                "powershell",
                "-NoProfile",
                "-Command",
                "(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory",
            ],
            5.0,
        );
        if kod == 0
            && !wyj.is_empty()
            && wyj.bytes().all(|b| b.is_ascii_digit())
            && let Ok(bajty) = wyj.parse::<i64>()
        {
            return bajty as f64 / (1024.0 * 1024.0 * 1024.0);
        }
    }
    0.0
}

fn pamiec_naszego_serwera(wykonaj: &mut dyn FnMut(&[&str]) -> (i32, String)) -> Option<HashMap<String, Option<f64>>> {
    let (kod, wyj) = wykonaj(&[
        "nvidia-smi",
        "--query-compute-apps=gpu_uuid,process_name,used_memory",
        "--format=csv,noheader,nounits",
    ]);
    if kod != 0 {
        return None;
    }
    let mut out: HashMap<String, Option<f64>> = HashMap::new();
    for linia in ftekst::linie(&wyj) {
        let Some((uuid, reszta)) = linia.split_once(',') else {
            continue;
        };
        let Some((nazwa, pamiec)) = reszta.rsplit_once(',') else {
            continue;
        };
        let cz = [
            system::py_strip(uuid),
            system::py_strip(nazwa),
            system::py_strip(pamiec),
        ];
        if cz.iter().any(|x| x.is_empty()) {
            continue;
        }
        let baza = cz[1].replace('\\', "/");
        let nazwa_proc = baza.rsplit('/').next().unwrap_or("").to_lowercase();
        if !nazwa_proc.starts_with("llama-server") {
            continue;
        }
        let gb = cz[2]
            .parse::<f64>()
            .ok()
            .filter(|mb| mb.is_finite() && *mb >= 0.0)
            .map(|mb| mb / 1024.0);
        let poprzedni = out.get(cz[0]);
        let nowy = match poprzedni {
            None => gb,
            Some(None) => None,
            Some(Some(stare)) => gb.map(|g| *stare + g),
        };
        out.insert(cz[0].to_owned(), nowy);
    }
    Some(out)
}

fn wykryj_nvidia(wykonaj: &mut dyn FnMut(&[&str]) -> (i32, String)) -> Option<(String, f64, String, f64)> {
    let (kod, wyj) = wykonaj(&[
        "nvidia-smi",
        "--query-gpu=name,memory.total,driver_version,memory.used,uuid",
        "--format=csv,noheader,nounits",
    ]);
    if kod != 0 || wyj.is_empty() {
        return None;
    }
    let nasze = pamiec_naszego_serwera(&mut *wykonaj);
    let mut najlepsza: Option<(String, f64, String, f64)> = None;
    for linia in ftekst::linie(&wyj) {
        let cz: Vec<String> = linia.split(',').map(|x| system::py_strip(x).to_owned()).collect();
        if cz.len() < 2 {
            continue;
        }
        let Ok(vram_gb) = cz[1].parse::<f64>().map(|x| x / 1024.0) else {
            continue;
        };
        if !vram_gb.is_finite() || vram_gb <= 0.0 {
            continue;
        }
        let ster = if cz.len() >= 3 { cz[2].clone() } else { String::new() };
        let mut wolne = 0.0;
        if cz.len() >= 4
            && let Ok(zajete_mb) = cz[3].parse::<f64>()
            && zajete_mb.is_finite()
            && zajete_mb >= 0.0
        {
            let zajete = zajete_mb / 1024.0;
            let uuid = if cz.len() >= 5 { cz[4].as_str() } else { "" };
            let nasz: Option<Option<f64>> = match &nasze {
                None => None,
                Some(mapa) => {
                    if !uuid.is_empty() {
                        Some(mapa.get(uuid).copied().unwrap_or(Some(0.0)))
                    } else if mapa.len() == 1 {
                        Some(mapa.values().next().copied().unwrap_or(Some(0.0)))
                    } else {
                        Some(Some(0.0))
                    }
                }
            };
            let obce = match nasz {
                None => zajete.min(ZAJETE_MAKS_GB),
                Some(None) => zajete.min(ZAJETE_MAKS_GB),
                Some(Some(v)) => (zajete - v).max(0.0),
            };
            wolne = (vram_gb - obce).max(WOLNE_ZMIERZONE_MIN_GB);
        }
        let lepsza = match &najlepsza {
            None => true,
            Some((_, v, _, w)) => vram_gb > *v || (vram_gb == *v && wolne > *w),
        };
        if lepsza {
            najlepsza = Some((cz[0].clone(), vram_gb, ster, wolne));
        }
    }
    najlepsza
}

fn wykryj_inne_gpu(system_s: &str, wykonaj: &mut dyn FnMut(&[&str]) -> (i32, String)) -> Option<(String, String, f64)> {
    if system_s == "linux" {
        let drm = Path::new("/sys/class/drm");
        if drm.is_dir()
            && let Ok(rd) = fs::read_dir(drm)
        {
            let mut karty: Vec<PathBuf> = rd
                .flatten()
                .filter_map(|w| {
                    let nazwa = w.file_name().to_string_lossy().into_owned();
                    let reszta = nazwa.strip_prefix("card")?;
                    if reszta.is_empty() || !reszta.bytes().all(|b| b.is_ascii_digit()) {
                        return None;
                    }
                    let vendor = w.path().join("device").join("vendor");
                    vendor.is_file().then_some(vendor)
                })
                .collect();
            karty.sort();
            for karta in karty {
                let Ok(vend) = fs::read_to_string(&karta) else {
                    continue;
                };
                let vend = system::py_strip(&vend).to_lowercase();
                if vend == "0x1002" {
                    let mut vram = 0.0;
                    if let Some(device) = karta.parent() {
                        let p_vram = device.join("mem_info_vram_total");
                        if p_vram.is_file()
                            && let Ok(tekst) = fs::read_to_string(&p_vram)
                            && let Ok(bajty) = system::py_strip(&tekst).parse::<i64>()
                        {
                            vram = bajty as f64 / (1024.0 * 1024.0 * 1024.0);
                        }
                    }
                    return Some(("amd".to_owned(), "AMD GPU".to_owned(), vram));
                }
                if vend == "0x8086" {
                    return Some(("intel".to_owned(), "Intel GPU".to_owned(), 0.0));
                }
            }
        }
    } else if system_s == "windows" {
        let (kod, wyj) = wykonaj(&[
            "powershell",
            "-NoProfile",
            "-Command",
            "Get-CimInstance Win32_VideoController | ForEach-Object { \"$($_.Name)|$($_.AdapterRAM)\" }",
        ]);
        if kod == 0 && !wyj.is_empty() {
            for linia in ftekst::linie(&wyj) {
                let (nazwa, ram_s) = linia.split_once('|').unwrap_or((linia, ""));
                let n_low = nazwa.to_lowercase();
                let ram_gb = if !ram_s.trim().is_empty() && ram_s.trim().bytes().all(|b| b.is_ascii_digit()) {
                    ram_s
                        .trim()
                        .parse::<i64>()
                        .map(|v| v as f64 / (1024.0 * 1024.0 * 1024.0))
                        .unwrap_or(0.0)
                } else {
                    0.0
                };
                if n_low.contains("amd") || n_low.contains("radeon") {
                    return Some(("amd".to_owned(), system::py_strip(nazwa).to_owned(), ram_gb));
                }
                if n_low.contains("intel") && (n_low.contains("arc") || n_low.contains("iris")) {
                    return Some(("intel".to_owned(), system::py_strip(nazwa).to_owned(), ram_gb));
                }
            }
        }
    }
    None
}

fn apple_wired_limit_mb(wykonaj: &mut dyn FnMut(&[&str]) -> (i32, String)) -> i64 {
    let (kod, wyj) = wykonaj(&["sysctl", "-n", "iogpu.wired_limit_mb"]);
    if kod == 0 {
        let t = system::py_strip(&wyj);
        if !t.is_empty()
            && t.bytes().all(|b| b.is_ascii_digit())
            && let Ok(v) = t.parse::<i64>()
            && v > 0
        {
            return v;
        }
    }
    0
}

fn limit_gpu_apple(ram_gb: f64, wired_limit_mb: i64) -> f64 {
    if wired_limit_mb > 0 {
        return wired_limit_mb as f64 / 1024.0;
    }
    if ram_gb <= 0.0 {
        return 0.0;
    }
    ram_gb * if ram_gb <= 36.0 { 2.0 / 3.0 } else { 0.75 }
}

fn zapas_obliczen_apple(okno: i64, ub: i64) -> f64 {
    let ub_eff = if ub > 0 { ub.max(64) } else { 512 };
    1.0 + 0.5 * (ub_eff as f64 / 512.0) + (okno.max(0) as f64 * ub_eff as f64 * 5.0) / (1024.0 * 1024.0 * 1024.0)
}

fn vram_dla_modelu(sprzet: &Sprzet) -> f64 {
    if sprzet.vram_wolne_gb > 0.0 {
        sprzet.vram_gb.min(sprzet.vram_wolne_gb)
    } else {
        sprzet.vram_gb
    }
}

fn wykryj_sprzet() -> Sprzet {
    let system_s = match system::SYS_PLATFORM {
        "win32" => "windows",
        "darwin" => "macos",
        _ => "linux",
    };
    let m = system::maszyna().to_lowercase();
    let m = if m.is_empty() { "x86_64".to_owned() } else { m };
    let arch_s = if matches!(m.as_str(), "arm64" | "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let plat = format!("{system_s}-{arch_s}");
    let ram = ram_gb(system_s);
    let mut wykonaj = |argv: &[&str]| wykonaj_cicho(argv, 5.0);
    if system_s == "macos" && arch_s == "arm64" {
        let wired_mb = apple_wired_limit_mb(&mut wykonaj);
        let limit_gb = limit_gpu_apple(ram, wired_mb);
        return Sprzet {
            system: system_s.to_owned(),
            arch: arch_s.to_owned(),
            platforma: plat,
            ram_gb: ram,
            gpu_typ: "apple".to_owned(),
            gpu_nazwa: "Apple Silicon".to_owned(),
            vram_gb: zaokr(limit_gb, 1),
            sterownik: String::new(),
            wired_limit_mb: wired_mb,
            vram_wolne_gb: 0.0,
        };
    }
    if let Some((nazwa, vram, ster, wolne)) = wykryj_nvidia(&mut wykonaj) {
        return Sprzet {
            system: system_s.to_owned(),
            arch: arch_s.to_owned(),
            platforma: plat,
            ram_gb: ram,
            gpu_typ: "nvidia".to_owned(),
            gpu_nazwa: nazwa,
            vram_gb: vram,
            sterownik: ster,
            wired_limit_mb: 0,
            vram_wolne_gb: wolne,
        };
    }
    if let Some((typ, nazwa, vram)) = wykryj_inne_gpu(system_s, &mut wykonaj) {
        return Sprzet {
            system: system_s.to_owned(),
            arch: arch_s.to_owned(),
            platforma: plat,
            ram_gb: ram,
            gpu_typ: typ,
            gpu_nazwa: nazwa,
            vram_gb: vram,
            sterownik: String::new(),
            wired_limit_mb: 0,
            vram_wolne_gb: 0.0,
        };
    }
    Sprzet {
        system: system_s.to_owned(),
        arch: arch_s.to_owned(),
        platforma: plat,
        ram_gb: ram,
        gpu_typ: "brak".to_owned(),
        gpu_nazwa: String::new(),
        vram_gb: 0.0,
        sterownik: String::new(),
        wired_limit_mb: 0,
        vram_wolne_gb: 0.0,
    }
}

fn pamiec_kv_gib(meta: &MetaModel, kontekst: i64, udzial: f64, rozm_gib: f64) -> f64 {
    let w = meta.warstwy;
    let d = meta.wymiar;
    let g = meta.glowy;
    let wk = meta.wymiar_klucza;
    let wv = meta.wymiar_wartosci;
    let na_token = if w > 0 && (wk > 0 || wv > 0 || (d > 0 && g > 0)) {
        let domyslny = if d > 0 && g > 0 {
            d / g
        } else if wk > 0 {
            wk
        } else {
            wv
        };
        let dk = if wk > 0 { wk } else { domyslny };
        let dv = if wv > 0 { wv } else { dk };
        let glowy_kv = if meta.glowy_kv > 0 {
            meta.glowy_kv
        } else if g > 0 {
            g
        } else {
            1
        };
        (w * (dk + dv) * glowy_kv * 2) as f64
    } else {
        (50.0 + 20.0 * rozm_gib) * 1024.0
    };
    na_token * kontekst as f64 * udzial / (1024.0 * 1024.0 * 1024.0)
}

fn kv_kwant_dozwolony(meta: &MetaModel, fa: bool) -> bool {
    if !fa {
        return false;
    }
    let d = meta.wymiar;
    let g = meta.glowy;
    let dom = if d > 0 && g > 0 {
        d / g
    } else if meta.wymiar_klucza > 0 {
        meta.wymiar_klucza
    } else {
        meta.wymiar_wartosci
    };
    let dk = if meta.wymiar_klucza > 0 {
        meta.wymiar_klucza
    } else {
        dom
    };
    let dv = if meta.wymiar_wartosci > 0 {
        meta.wymiar_wartosci
    } else {
        dk
    };
    if dk > 0 && dk % 32 != 0 {
        return false;
    }
    if dv > 0 && dv % 32 != 0 {
        return false;
    }
    true
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct OknoKandydat {
    kontekst: i64,
    kv: String,
    pamiec_gib: f64,
    zapas_gib: f64,
    miesci_sie: bool,
    flagi: Vec<String>,
}

fn kandydaci_okna(meta: &MetaModel, rozmiar_bajty: i64, sprzet: &Sprzet, ub: i64, fa: bool) -> Vec<OknoKandydat> {
    let rozm_gib = rozmiar_bajty as f64 / (1024.0 * 1024.0 * 1024.0);
    let mut w_ram = 0.0;
    let typy: Vec<(&str, f64)> = if kv_kwant_dozwolony(meta, fa) {
        TYPY_KV.to_vec()
    } else {
        vec![("f16", 1.0)]
    };
    let mut apple_limit = 0.0;
    let (staly_zapas, staly_budzet);
    if sprzet.gpu_typ == "apple" {
        apple_limit = limit_gpu_apple(sprzet.ram_gb, sprzet.wired_limit_mb);
        if apple_limit <= 0.0 && sprzet.vram_gb > 0.0 {
            apple_limit = sprzet.vram_gb;
        }
        staly_zapas = 0.0;
        staly_budzet = 0.0;
    } else if sprzet.gpu_typ != "brak" && sprzet.vram_gb >= 1.0 && rozm_gib <= vram_dla_modelu(sprzet) * 0.90 {
        staly_zapas = 0.6;
        staly_budzet = vram_dla_modelu(sprzet) - rozm_gib - staly_zapas;
        w_ram = sprzet.ram_gb * 0.60 - 1.0;
    } else if sprzet.gpu_typ != "brak" && sprzet.vram_gb >= 1.0 {
        staly_zapas = 1.0;
        staly_budzet = vram_dla_modelu(sprzet) + sprzet.ram_gb * 0.65 - rozm_gib - staly_zapas;
    } else {
        staly_zapas = 0.5;
        staly_budzet = sprzet.ram_gb * 0.70 - rozm_gib - staly_zapas;
    }
    let budzet_dla = |okno: i64| -> (f64, f64) {
        if sprzet.gpu_typ == "apple" {
            let zapas = zapas_obliczen_apple(okno, ub);
            (apple_limit - rozm_gib - zapas, zapas)
        } else {
            (staly_budzet, staly_zapas)
        }
    };
    let sufit = meta.okno_treningu.max(KONTEKST_MIN);
    let mut zbior: HashSet<i64> = HashSet::new();
    for o in OKNA {
        zbior.insert(o.min(sufit));
    }
    let mut okna: Vec<i64> = zbior.into_iter().collect();
    okna.sort_unstable_by(|a, b| b.cmp(a));
    let wpis = |okno: i64, kv: &str, udzial: f64, nkvo: bool, miesci_sie: bool| -> OknoKandydat {
        let mut flagi: Vec<String> = vec!["-c".to_owned(), okno.to_string()];
        if kv != "f16" {
            flagi.extend(["-ctk".to_owned(), kv.to_owned(), "-ctv".to_owned(), kv.to_owned()]);
        }
        if !meta.architektura.is_empty() && meta.okno_treningu > 0 && meta.okno_treningu < okno {
            flagi.push("--override-kv".to_owned());
            flagi.push(format!("{}.context_length=int:{okno}", meta.architektura));
        }
        if nkvo {
            flagi.push("-nkvo".to_owned());
        }
        let (_b, zapas) = budzet_dla(okno);
        OknoKandydat {
            kontekst: okno,
            kv: kv.to_owned(),
            pamiec_gib: zaokr(pamiec_kv_gib(meta, okno, udzial, rozm_gib), 2),
            zapas_gib: zaokr(zapas, 2),
            miesci_sie,
            flagi,
        }
    };
    let ostatnie = okna.last().copied().unwrap_or(KONTEKST_MIN);
    let najmniejsze = wpis(ostatnie, typy[0].0, typy[0].1, false, true);
    let (budzet_min, _) = budzet_dla(ostatnie);
    let mut lista: Vec<OknoKandydat> = Vec::new();
    for (kv, udzial) in &typy {
        let mut dopasowane: Vec<OknoKandydat> = Vec::new();
        for okno in &okna {
            if zaokr(pamiec_kv_gib(meta, *okno, *udzial, rozm_gib), 2) <= budzet_dla(*okno).0 {
                dopasowane.push(wpis(*okno, kv, *udzial, false, true));
            }
        }
        if dopasowane.is_empty()
            && lista.is_empty()
            && w_ram > 0.0
            && *kv == typy[0].0
            && najmniejsze.pamiec_gib <= budzet_min + 0.3
        {
            dopasowane.push(najmniejsze.clone());
        }
        lista.extend(dopasowane);
        if w_ram > 0.0 && zaokr(pamiec_kv_gib(meta, ostatnie, *udzial, rozm_gib), 2) <= w_ram {
            lista.push(wpis(ostatnie, kv, *udzial, true, true));
        }
    }
    if lista.is_empty() {
        let mut k = najmniejsze;
        k.miesci_sie = false;
        lista.push(k);
    }
    lista
}

fn wersja_sterownika(s: &str) -> i64 {
    let t = system::py_strip(s);
    let cyfry: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    cyfry.parse::<i64>().unwrap_or(0)
}

fn plik_dostepny(narzedzia: &Value, nazwa: &str, platforma: &str) -> bool {
    let Some(wpis) = narzedzia.get(nazwa).and_then(Value::as_object) else {
        return false;
    };
    let Some(pliki) = wpis.get("pliki").and_then(Value::as_object) else {
        return false;
    };
    match pliki.get(platforma) {
        Some(Value::Object(m)) => !m.contains_key("brak"),
        _ => false,
    }
}

fn wybierz_pakiety_llama(sprzet: &Sprzet, narzedzia: &Value) -> (String, Vec<String>) {
    let plat = sprzet.platforma.as_str();
    if sprzet.gpu_typ == "apple" && plat == "macos-arm64" {
        return ("metal".to_owned(), vec!["llama-cpp".to_owned()]);
    }
    if sprzet.gpu_typ == "nvidia" {
        let ster = wersja_sterownika(&sprzet.sterownik);
        if ster > 0 && ster < 570 && plik_dostepny(narzedzia, "llama-cpp-cuda12", plat) {
            return (
                "cuda".to_owned(),
                vec!["llama-cpp-cuda12".to_owned(), "llama-cpp-cudart12".to_owned()],
            );
        }
        if plik_dostepny(narzedzia, "llama-cpp-cuda", plat) {
            return (
                "cuda".to_owned(),
                vec!["llama-cpp-cuda".to_owned(), "llama-cpp-cudart".to_owned()],
            );
        }
    }
    if matches!(sprzet.gpu_typ.as_str(), "amd" | "intel") && plik_dostepny(narzedzia, "llama-cpp-vulkan", plat) {
        return ("vulkan".to_owned(), vec!["llama-cpp-vulkan".to_owned()]);
    }
    ("cpu".to_owned(), vec!["llama-cpp".to_owned()])
}

fn parametry_modelu(model_id: &str, sprzet: &Sprzet) -> Vec<String> {
    let vram = vram_dla_modelu(sprzet);
    if model_id == "qwen4-35b-a3b" {
        if sprzet.gpu_typ == "apple" {
            return [
                "-ngl",
                "99",
                "-c",
                "131072",
                "-fa",
                "on",
                "-ctk",
                "q4_0",
                "-ctv",
                "q4_0",
                "-b",
                "2048",
                "-ub",
                "1024",
                "-np",
                "1",
                "--jinja",
                "--cache-ram",
                "0",
                "--temp",
                "1.0",
                "--top-p",
                "0.95",
                "--top-k",
                "20",
                "--min-p",
                "0.0",
            ]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        }
        let moe = if vram < 15.5 {
            "20"
        } else if vram < 23.0 {
            "10"
        } else {
            "0"
        };
        let mut args = vec![
            "-ot".to_owned(),
            "per_layer_token_embd=CPU".to_owned(),
            "-ngl".to_owned(),
            "99".to_owned(),
        ];
        if moe != "0" {
            args.push("--n-cpu-moe".to_owned());
            args.push(moe.to_owned());
        }
        for x in [
            "-c",
            "262144",
            "-fa",
            "on",
            "-ctk",
            "q4_0",
            "-ctv",
            "q4_0",
            "-b",
            "2048",
            "-ub",
            "1024",
            "-np",
            "1",
            "--jinja",
            "--cache-ram",
            "0",
            "--temp",
            "1.0",
            "--top-p",
            "0.95",
            "--top-k",
            "20",
            "--min-p",
            "0.0",
        ] {
            args.push(x.to_owned());
        }
        return args;
    }
    if model_id == "qwen3-8b" {
        let ngl = if sprzet.gpu_typ == "apple" {
            "99".to_owned()
        } else if sprzet.gpu_typ != "brak" && sprzet.vram_gb >= 1.0 {
            let rozm_gib = 5_027_783_488.0 / (1024.0 * 1024.0 * 1024.0);
            if rozm_gib <= vram * 0.90 {
                "99".to_owned()
            } else {
                let warstwy = katalog_modelu("qwen3-8b")
                    .and_then(|m| m.meta)
                    .map(|m| m.warstwy)
                    .unwrap_or(36);
                let udzial = ((vram * 0.75) / rozm_gib.max(0.1)).clamp(0.0, 0.95);
                if udzial < 0.08 {
                    "0".to_owned()
                } else {
                    (zaokr(udzial * warstwy as f64, 0) as i64).max(1).to_string()
                }
            }
        } else {
            "0".to_owned()
        };
        return [
            "-ngl",
            ngl.as_str(),
            "-fa",
            "on",
            "-np",
            "1",
            "--jinja",
            "--temp",
            "0.6",
            "--top-p",
            "0.95",
            "--top-k",
            "20",
            "--min-p",
            "0.0",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    }
    let ngl = if sprzet.gpu_typ == "apple" {
        "99".to_owned()
    } else if sprzet.gpu_typ != "brak" && sprzet.vram_gb >= 1.0 {
        let wpis = katalog_modelu(model_id);
        let rozm_gib = wpis
            .as_ref()
            .map(|m| m.rozmiar as f64 / (1024.0 * 1024.0 * 1024.0))
            .unwrap_or(0.0);
        if rozm_gib > 0.0 && rozm_gib <= vram * 0.90 {
            "99".to_owned()
        } else if rozm_gib > 0.0 && vram >= 2.0 {
            let warstwy = wpis
                .as_ref()
                .and_then(|m| m.meta.as_ref())
                .map(|m| m.warstwy)
                .unwrap_or(36);
            let udzial = ((vram * 0.75) / rozm_gib.max(0.1)).clamp(0.0, 0.95);
            if udzial < 0.08 {
                "0".to_owned()
            } else {
                (zaokr(udzial * warstwy as f64, 0) as i64).max(1).to_string()
            }
        } else {
            "0".to_owned()
        }
    } else {
        "0".to_owned()
    };
    [
        "-ngl",
        ngl.as_str(),
        "-fa",
        "on",
        "-np",
        "1",
        "--jinja",
        "--temp",
        "0.6",
        "--top-p",
        "0.95",
        "--top-k",
        "20",
        "--min-p",
        "0.0",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect()
}

fn model_miesci_sie(model_id: &str, sprzet: &Sprzet) -> bool {
    let Some(m) = katalog_modelu(model_id) else {
        return false;
    };
    if model_id == "qwen4-35b-a3b" {
        if sprzet.gpu_typ == "apple" {
            return sprzet.ram_gb >= 46.0;
        }
        return sprzet.gpu_typ != "brak" && sprzet.vram_gb >= 11.0 && sprzet.ram_gb >= 30.0;
    }
    if let Some(meta) = &m.meta
        && m.rozmiar > 0
    {
        let kand = kandydaci_okna(meta, m.rozmiar, sprzet, 512, true);
        return kand.first().is_some_and(|k| k.miesci_sie);
    }
    sprzet.ram_gb >= m.min_ram_gb
}

fn dobierz_model(sprzet: &Sprzet, wymuszony: &str) -> Result<Option<String>, String> {
    if !wymuszony.is_empty() {
        if katalog_modelu(wymuszony).is_none() {
            return Err("BladInstalacjiLokalnej".to_owned());
        }
        return Ok(Some(wymuszony.to_owned()));
    }
    let kolejnosc: &[&str] = if sprzet.gpu_typ == "apple" {
        if sprzet.ram_gb >= 46.0 {
            return Ok(Some("qwen4-35b-a3b".to_owned()));
        }
        if sprzet.ram_gb >= 15.0 {
            KOLEJNOSC_8B.as_slice()
        } else {
            KOLEJNOSC_4B.as_slice()
        }
    } else if sprzet.gpu_typ != "brak" {
        if sprzet.vram_gb >= 11.0 && sprzet.ram_gb >= 30.0 {
            return Ok(Some("qwen4-35b-a3b".to_owned()));
        }
        if vram_dla_modelu(sprzet) >= 5.5 && sprzet.ram_gb >= 11.0 {
            KOLEJNOSC_8B.as_slice()
        } else {
            KOLEJNOSC_4B.as_slice()
        }
    } else {
        KOLEJNOSC_4B.as_slice()
    };
    for mid in kolejnosc {
        if model_miesci_sie(mid, sprzet) {
            return Ok(Some((*mid).to_owned()));
        }
    }
    Ok(None)
}

fn typ_bledu_rdzenia(blad: &jarvo_rdzen::Blad) -> String {
    match blad {
        jarvo_rdzen::Blad::System { zrodlo, .. } => match zrodlo.kind() {
            std::io::ErrorKind::NotFound => "FileNotFoundError".to_owned(),
            std::io::ErrorKind::PermissionDenied => "PermissionError".to_owned(),
            _ => "OSError".to_owned(),
        },
        jarvo_rdzen::Blad::Komunikat { rodzaj, .. } => match rodzaj {
            jarvo_rdzen::Rodzaj::BrakNarzedzia => "BrakNarzedzia".to_owned(),
            jarvo_rdzen::Rodzaj::BrakKlucza => "KeyError".to_owned(),
            jarvo_rdzen::Rodzaj::ZlaWartosc => "ValueError".to_owned(),
            jarvo_rdzen::Rodzaj::ZlyTyp => "TypeError".to_owned(),
            jarvo_rdzen::Rodzaj::BrakAtrybutu => "AttributeError".to_owned(),
            _ => "RuntimeError".to_owned(),
        },
        jarvo_rdzen::Blad::Utf8 { .. } => "UnicodeDecodeError".to_owned(),
        jarvo_rdzen::Blad::Json { .. } => "JSONDecodeError".to_owned(),
    }
}

fn pole_tekst(obj: &Map<String, Value>, klucz: &str) -> Result<String, String> {
    match obj.get(klucz) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(v) => Ok(tekst_pythona(v)),
        None => Err("KeyError".to_owned()),
    }
}

fn pole_int(obj: &Map<String, Value>, klucz: &str) -> Result<i64, String> {
    let v = obj.get(klucz).ok_or_else(|| "KeyError".to_owned())?;
    int_pythona(v).ok_or_else(|| "ValueError".to_owned())
}

fn modele_gotowy(kat: &Path, m_wpis: &Map<String, Value>) -> bool {
    let rewizja = m_wpis.get("rewizja").cloned().unwrap_or(Value::Null);
    let pliki = match m_wpis.get("pliki") {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    let mut znacznik_pliki = Map::new();
    let mut oczekiwane: Vec<(String, Option<i64>)> = Vec::new();
    for p in &pliki {
        let Some(obj) = p.as_object() else {
            continue;
        };
        let cel = match obj.get("cel") {
            Some(Value::String(s)) => s.clone(),
            _ => continue,
        };
        let sha = match obj.get("sha256") {
            Some(Value::String(s)) => s.clone(),
            _ => continue,
        };
        let rozmiar = obj.get("rozmiar").cloned().unwrap_or(Value::Null);
        znacznik_pliki.insert(cel.clone(), Value::Array(vec![Value::String(sha), rozmiar]));
        let rozmiar_i = obj.get("rozmiar").and_then(int_pythona);
        oczekiwane.push((cel, rozmiar_i));
    }
    let mut znacznik = Map::new();
    znacznik.insert("rewizja".to_owned(), rewizja);
    znacznik.insert("pliki".to_owned(), Value::Object(znacznik_pliki));
    let zapis = wczytaj_json(&kat.join(ZNACZNIK_MODELU));
    if dumps(&zapis, false, true, None) != dumps(&Value::Object(znacznik), false, true, None) {
        return false;
    }
    for (cel, rozmiar) in oczekiwane {
        let plik = kat.join(&cel);
        let Ok(meta) = fs::metadata(&plik) else {
            return false;
        };
        if !meta.is_file() {
            return false;
        }
        if let Some(r) = rozmiar
            && r != 0
            && meta.len() != r as u64
        {
            return false;
        }
    }
    true
}

fn rglob_plik(kat: &Path, nazwa: &str) -> Option<PathBuf> {
    fn zbierz(kat: &Path, nazwa: &str, out: &mut Vec<PathBuf>) {
        let Ok(rd) = fs::read_dir(kat) else {
            return;
        };
        for wpis in rd.flatten() {
            let p = wpis.path();
            if p.file_name().and_then(|s| s.to_str()) == Some(nazwa) && p.is_file() {
                out.push(p);
            } else if wpis.file_type().is_ok_and(|typ| typ.is_dir()) {
                zbierz(&p, nazwa, out);
            }
        }
    }
    let mut znalezione = Vec::new();
    zbierz(kat, nazwa, &mut znalezione);
    znalezione.sort();
    znalezione.into_iter().next()
}

fn znajdz_binarke_w(katalog: &Path) -> Option<PathBuf> {
    if !katalog.is_dir() {
        return None;
    }
    let nazwy = if jarvo_rdzen::sciezki::WINDOWS {
        ["llama-server.exe", "llama-server"]
    } else {
        ["llama-server", "llama-server.exe"]
    };
    for nazwa in nazwy {
        let bezp = katalog.join(nazwa);
        if bezp.is_file() {
            return Some(bezp);
        }
        if let Some(p) = rglob_plik(katalog, nazwa) {
            return Some(p);
        }
    }
    None
}

fn krotka_nazwa_gpu(sprzet: &Sprzet) -> String {
    static GPU_PREFIKS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(?:NVIDIA\s+GeForce\s+|NVIDIA\s+|AMD\s+Radeon\s+)").unwrap());
    if sprzet.gpu_typ == "brak" {
        return format!("CPU ({} GB RAM)", zaokr_int(sprzet.ram_gb));
    }
    let nazwa = GPU_PREFIKS.replace(&sprzet.gpu_nazwa, "").trim().to_owned();
    if sprzet.gpu_typ == "apple" {
        return format!("Apple Silicon {} GB", zaokr_int(sprzet.ram_gb));
    }
    if sprzet.vram_gb >= 1.0 {
        let baza = if nazwa.is_empty() {
            sprzet.gpu_typ.to_uppercase()
        } else {
            nazwa
        };
        return format!("{baza} {} GB", zaokr_int(sprzet.vram_gb));
    }
    if nazwa.is_empty() {
        sprzet.gpu_typ.to_uppercase()
    } else {
        nazwa
    }
}

fn zaokr_int(x: f64) -> i64 {
    zaokr(x, 0) as i64
}

fn plan_instalacji(app: &Path, sprzet: Option<Sprzet>, model_id: &str, u: Option<&Uklad>) -> Result<Value, String> {
    let sprzet = sprzet.unwrap_or_else(wykryj_sprzet);
    let narz = manifest::wczytaj(app).map_err(|e| typ_bledu_rdzenia(&e))?;
    let mod_all = manifest::modele(app).map_err(|e| typ_bledu_rdzenia(&e))?;
    let wybrany = match dobierz_model(&sprzet, model_id)? {
        Some(w) => w,
        None => {
            let ram_txt = if sprzet.ram_gb > 0.0 {
                format!("{} GB RAM", zaokr_int(sprzet.ram_gb))
            } else {
                "za mało pamięci".to_owned()
            };
            let mut out = Map::new();
            out.insert("mozliwy".to_owned(), Value::Bool(false));
            out.insert("sprzet".to_owned(), sprzet.slownik());
            out.insert(
                "powod".to_owned(),
                Value::String(format!(
                    "Ten komputer ma za mało pamięci ({ram_txt}) na sensowny model lokalny. Podłącz konto ChatGPT albo klucz API."
                )),
            );
            out.insert(
                "powod_en".to_owned(),
                Value::String(format!(
                    "This computer has too little memory ({ram_txt}) for a local model. Connect ChatGPT or an API key."
                )),
            );
            out.insert(
                "zdanie".to_owned(),
                Value::String(format!(
                    "Ten komputer ma za mało pamięci ({ram_txt}) na model lokalny. Wybierz ChatGPT albo klucz API."
                )),
            );
            out.insert(
                "zdanie_en".to_owned(),
                Value::String(format!(
                    "This computer has too little memory ({ram_txt}) for a local model. Pick ChatGPT or an API key."
                )),
            );
            out.insert("model".to_owned(), Value::Null);
            out.insert("pobranie_bajty".to_owned(), Value::from(0));
            out.insert("pakiety".to_owned(), Value::Array(Vec::new()));
            out.insert("pliki_modelu".to_owned(), Value::Array(Vec::new()));
            return Ok(Value::Object(out));
        }
    };
    let (backend, nazwy_narz) = wybierz_pakiety_llama(&sprzet, &narz);
    let mut pakiety_plan = Vec::new();
    for n in &nazwy_narz {
        let p = manifest::plik::<Value>(&narz, n.as_str(), &sprzet.platforma).map_err(|e| match e {
            manifest::BladPliku::BrakNarzedzia(_) => "BrakNarzedzia".to_owned(),
            manifest::BladPliku::Wartosc(b) => typ_bledu_rdzenia(&b),
        })?;
        let obj = p.as_object().ok_or_else(|| "TypeError".to_owned())?;
        let wersja = manifest::wersja::<Value>(&narz, n.as_str()).map_err(|b| typ_bledu_rdzenia(&b))?;
        let mut wpis = Map::new();
        wpis.insert("nazwa".to_owned(), Value::String(n.clone()));
        wpis.insert("wersja".to_owned(), Value::String(wersja));
        wpis.insert("url".to_owned(), Value::String(pole_tekst(obj, "url")?));
        wpis.insert("sha256".to_owned(), Value::String(pole_tekst(obj, "sha256")?));
        wpis.insert("rozmiar".to_owned(), Value::from(pole_int(obj, "rozmiar")?));
        wpis.insert("format".to_owned(), Value::String(pole_tekst(obj, "format")?));
        pakiety_plan.push(Value::Object(wpis));
    }
    let mod_all_obj = mod_all.as_object().ok_or_else(|| "TypeError".to_owned())?;
    let m_wpis = mod_all_obj
        .get(&wybrany)
        .and_then(Value::as_object)
        .ok_or_else(|| "KeyError".to_owned())?;
    let m_meta = katalog_modelu(&wybrany).ok_or_else(|| "KeyError".to_owned())?;
    let pliki = match m_wpis.get("pliki") {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    let mut pliki_mod = Vec::new();
    let mut suma_plikow = 0i64;
    for x in &pliki {
        let obj = x.as_object().ok_or_else(|| "TypeError".to_owned())?;
        let mut wpis = Map::new();
        wpis.insert("cel".to_owned(), Value::String(pole_tekst(obj, "cel")?));
        wpis.insert("url".to_owned(), Value::String(pole_tekst(obj, "url")?));
        wpis.insert("sha256".to_owned(), Value::String(pole_tekst(obj, "sha256")?));
        let r = pole_int(obj, "rozmiar")?;
        wpis.insert("rozmiar".to_owned(), Value::from(r));
        suma_plikow += r;
        pliki_mod.push(Value::Object(wpis));
    }
    let suma_pakietow: i64 = pakiety_plan
        .iter()
        .filter_map(|p| p.get("rozmiar").and_then(int_pythona))
        .sum();
    let razem_b = suma_pakietow + suma_plikow;
    let (gb_pl, gb_en) = format_gb(razem_b);
    let sprzet_et = krotka_nazwa_gpu(&sprzet);
    let parametry = parametry_modelu(&wybrany, &sprzet);
    let mut zainstalowany = false;
    if let Some(u) = u {
        let katalog = m_wpis.get("katalog").and_then(Value::as_str).unwrap_or("");
        let kat_mod = u.jarvo_dane().join("models").join(katalog);
        let binarka = znajdz_binarke_w(&u.program.join("narzedzia").join(&nazwy_narz[0]));
        zainstalowany = modele_gotowy(&kat_mod, m_wpis) && binarka.is_some();
    }
    let katalog = m_wpis.get("katalog").map(tekst_pythona).unwrap_or_default();
    let mut model_obj = Map::new();
    model_obj.insert("id".to_owned(), Value::String(wybrany));
    model_obj.insert("nazwa".to_owned(), Value::String(m_meta.nazwa.to_owned()));
    model_obj.insert("nazwa_pelna".to_owned(), Value::String(m_meta.nazwa_pelna.to_owned()));
    model_obj.insert("katalog".to_owned(), Value::String(katalog));
    model_obj.insert("glowny_plik".to_owned(), Value::String(m_meta.glowny_plik.to_owned()));
    model_obj.insert("kontekst".to_owned(), Value::from(m_meta.kontekst));
    model_obj.insert("pliki".to_owned(), Value::from(pliki_mod.len() as i64));
    let mut out = Map::new();
    out.insert("mozliwy".to_owned(), Value::Bool(true));
    out.insert("sprzet".to_owned(), sprzet.slownik());
    out.insert("backend".to_owned(), Value::String(backend));
    out.insert("model".to_owned(), Value::Object(model_obj));
    out.insert("pakiety".to_owned(), Value::Array(pakiety_plan));
    out.insert("pliki_modelu".to_owned(), Value::Array(pliki_mod));
    out.insert("pobranie_bajty".to_owned(), Value::from(razem_b));
    out.insert("pobranie_tekst".to_owned(), Value::String(gb_pl.clone()));
    out.insert("pobranie_tekst_en".to_owned(), Value::String(gb_en.clone()));
    out.insert(
        "zdanie".to_owned(),
        Value::String(format!("{sprzet_et}: {}, pobiorę {gb_pl}", m_meta.nazwa)),
    );
    out.insert(
        "zdanie_en".to_owned(),
        Value::String(format!("{sprzet_et}: {}, I will download {gb_en}", m_meta.nazwa)),
    );
    out.insert(
        "parametry".to_owned(),
        Value::Array(parametry.into_iter().map(Value::String).collect()),
    );
    out.insert("port".to_owned(), Value::from(PORT));
    out.insert("adres".to_owned(), Value::String(ADRES.to_owned()));
    out.insert("zainstalowany".to_owned(), Value::Bool(zainstalowany));
    Ok(Value::Object(out))
}

fn typ_pliku_hf_ok(w: &Value) -> bool {
    match w.get("type") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s == "file",
        _ => false,
    }
}

fn str_wartosci(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn plik_basename_lower(s: &str) -> String {
    s.rsplit('/').next().unwrap_or("").to_lowercase()
}

fn bez_gguf(s: &str) -> String {
    if s.len() >= 5 && s.get(s.len() - 5..).is_some_and(|x| x.eq_ignore_ascii_case(".gguf")) {
        s[..s.len() - 5].to_owned()
    } else {
        s.to_owned()
    }
}

fn bity_kwantyzacji(nazwa: &str) -> i64 {
    static R1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|[^A-Z])I?Q(\d+)").unwrap());
    static R2: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+)\s*BIT").unwrap());
    static R3: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"B?F(\d+)").unwrap());
    let n = nazwa.to_uppercase();
    let m = R1.captures(&n).or_else(|| R2.captures(&n)).or_else(|| R3.captures(&n));
    m.and_then(|c| c.get(1))
        .and_then(|g| g.as_str().parse::<i64>().ok())
        .unwrap_or(0)
}

fn wykryj_kwantyzacje(sciezka: &str) -> String {
    static KWANT: LazyLock<Regex> = LazyLock::new(|| Regex::new(HF_KWANT_WZOR).unwrap());
    let nazwa = sciezka.rsplit('/').next().unwrap_or("");
    let rdzen = bez_gguf(nazwa);
    if let Some(c) = KWANT.captures(&rdzen)
        && let Some(m) = c.get(1)
    {
        return m.as_str().to_uppercase();
    }
    if let Some((kat, _)) = sciezka.rsplit_once('/')
        && let Some(c) = KWANT.captures(kat)
        && let Some(m) = c.get(1)
    {
        return m.as_str().to_uppercase();
    }
    rdzen
}

fn czy_moe(nazwa_repo: &str, nazwa_pliku: &str) -> bool {
    static MOE: LazyLock<Regex> = LazyLock::new(|| Regex::new(HF_MOE_WZOR).unwrap());
    MOE.is_match(&format!("{nazwa_repo} {nazwa_pliku}"))
}

fn int_poz(m: &Map<String, Value>, klucze: &[&str]) -> i64 {
    for k in klucze {
        if let Some(v) = m.get(*k) {
            let n = match v {
                Value::Number(num) => num
                    .as_i64()
                    .or_else(|| num.as_u64().and_then(|u| i64::try_from(u).ok())),
                _ => None,
            };
            if let Some(n) = n
                && n > 0
            {
                return n;
            }
        }
    }
    0
}

fn metadane_mlx(config: &Value) -> MetaModel {
    static ARCH_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w.-]{1,40}$").unwrap());
    let Value::Object(cfg) = config else {
        return MetaModel::default();
    };
    let txt = match cfg.get("text_config") {
        Some(Value::Object(m)) => m,
        _ => cfg,
    };
    let mut wynik = MetaModel::default();
    let arch_raw = txt
        .get("model_type")
        .filter(|v| prawdziwa(v))
        .or_else(|| cfg.get("model_type").filter(|v| prawdziwa(v)))
        .map(tekst_pythona)
        .unwrap_or_default();
    let arch = system::py_strip(&arch_raw);
    if !arch.is_empty() && ARCH_RE.is_match(arch) {
        wynik.architektura = arch.to_owned();
    }
    wynik.warstwy = int_poz(txt, &["num_hidden_layers", "n_layer", "num_layers"]);
    wynik.wymiar = int_poz(txt, &["hidden_size", "n_embd", "d_model"]);
    wynik.glowy = int_poz(txt, &["num_attention_heads", "n_head", "num_heads"]);
    wynik.glowy_kv = int_poz(txt, &["num_key_value_heads", "num_kv_heads", "n_kv_head"]);
    let head_dim = int_poz(txt, &["head_dim", "qk_nope_head_dim"]);
    let mut okno = int_poz(txt, &["max_position_embeddings", "max_sequence_length", "n_positions"]);
    if okno == 0 {
        okno = int_poz(cfg, &["max_position_embeddings", "max_sequence_length"]);
    }
    if wynik.glowy_kv == 0 {
        wynik.glowy_kv = wynik.glowy;
    }
    if head_dim > 0 {
        wynik.wymiar_klucza = head_dim;
        wynik.wymiar_wartosci = head_dim;
    } else if wynik.wymiar > 0 && wynik.glowy > 0 {
        wynik.wymiar_klucza = wynik.wymiar / wynik.glowy;
        wynik.wymiar_wartosci = wynik.wymiar / wynik.glowy;
    }
    wynik.okno_treningu = okno;
    wynik.ma_wizje = cfg.get("vision_config").is_some_and(prawdziwa) || cfg.get("vision_tower").is_some_and(prawdziwa);
    let mut q = cfg.get("quantization").filter(|v| v.is_object());
    if q.is_none()
        && let Some(Value::Object(qc)) = cfg.get("quantization_config")
        && !qc.get("quant_method").is_some_and(prawdziwa)
        && (qc.contains_key("bits") || qc.contains_key("group_size"))
    {
        q = cfg.get("quantization_config");
    }
    if let Some(q) = q
        && let Some(bits) = q.get("bits")
    {
        let b = match bits {
            Value::Number(num) => num
                .as_i64()
                .or_else(|| num.as_u64().and_then(|u| i64::try_from(u).ok())),
            _ => None,
        };
        if let Some(b) = b
            && b > 0
        {
            wynik.kwant_bits = b;
        }
    }
    wynik
}

fn config_jest_mlx(config: &Value) -> bool {
    let Some(cfg) = config.as_object() else {
        return false;
    };
    if let Some(Value::Object(q)) = cfg.get("quantization")
        && (q.contains_key("bits") || q.contains_key("group_size"))
    {
        return true;
    }
    if let Some(Value::Object(qc)) = cfg.get("quantization_config")
        && !qc.get("quant_method").is_some_and(prawdziwa)
        && qc.contains_key("bits")
        && qc.contains_key("group_size")
    {
        return true;
    }
    false
}

fn czy_repo_mlx(wpisy: &[Value], spec: &SpecHF, config: Option<&Value>, meta_repo: Option<&Value>) -> bool {
    let mut katalogi_cfg: HashSet<String> = HashSet::new();
    let mut katalogi_st: HashSet<String> = HashSet::new();
    for w in wpisy {
        if !typ_pliku_hf_ok(w) {
            continue;
        }
        let sc = str_wartosci(w.get("path"));
        if !bezpieczna_sciezka_hf(&sc) {
            continue;
        }
        let kat = match sc.rsplit_once('/') {
            Some((a, _)) => a.to_owned(),
            None => String::new(),
        };
        let nazwa = plik_basename_lower(&sc);
        if nazwa == "config.json" {
            katalogi_cfg.insert(kat);
        } else if nazwa.ends_with(".safetensors") {
            katalogi_st.insert(kat);
        }
    }
    if katalogi_cfg.intersection(&katalogi_st).next().is_none() {
        return false;
    }
    if config_jest_mlx(config.unwrap_or(&Value::Null)) {
        return true;
    }
    if spec.org.to_lowercase().contains("mlx") || spec.repo.to_lowercase().contains("mlx") {
        return true;
    }
    if let Some(Value::Object(m)) = meta_repo {
        if let Some(Value::Array(tagi)) = m.get("tags")
            && tagi.iter().any(|t| tekst_pythona(t).to_lowercase() == "mlx")
        {
            return true;
        }
        if let Some(v) = m.get("library_name")
            && tekst_pythona(v).to_lowercase() == "mlx"
        {
            return true;
        }
    }
    false
}

fn podpowiedz_gguf_dla_mlx(spec: &SpecHF) -> String {
    static SUF: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(?:[-_](?:mlx|\d+bit|bf16|fp16|f16|int\d+))+$").unwrap());
    let baza = SUF.replace(&spec.repo, "");
    let baza = baza.trim_matches(|c| c == '-' || c == '_');
    let baza = if baza.is_empty() { spec.repo.as_str() } else { baza };
    format!("{baza}-GGUF")
}

fn kwant_mlx_etykieta(config: &Value, repo: &str, podkatalog: &str) -> String {
    static MLX_KWANT: LazyLock<Regex> = LazyLock::new(|| Regex::new(MLX_KWANT_WZOR).unwrap());
    let meta = metadane_mlx(config);
    if meta.kwant_bits > 0 {
        return format!("{}bit", meta.kwant_bits);
    }
    for zrodlo in [podkatalog, repo] {
        if !zrodlo.is_empty()
            && let Some(c) = MLX_KWANT.captures(zrodlo)
            && let Some(m) = c.get(1)
        {
            return m.as_str().to_lowercase();
        }
    }
    let baza = match config.get("text_config") {
        Some(Value::Object(m)) if !m.is_empty() => m,
        _ => match config.as_object() {
            Some(m) => m,
            None => return "MLX".to_owned(),
        },
    };
    let dtype = baza
        .get("torch_dtype")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_default()
        .to_lowercase();
    if matches!(dtype.as_str(), "bfloat16" | "bf16") {
        return "bf16".to_owned();
    }
    if matches!(dtype.as_str(), "float16" | "fp16" | "f16") {
        return "fp16".to_owned();
    }
    "MLX".to_owned()
}

fn czy_plik_wspierajacy_mlx(sciezka: &str) -> bool {
    let nazwa = plik_basename_lower(sciezka);
    if nazwa.is_empty() || nazwa.starts_with('.') || HF_MLX_POMIN_NAZWY.contains(&nazwa.as_str()) {
        return false;
    }
    HF_MLX_PLIKI_ROZSZ.iter().any(|r| nazwa.ends_with(*r))
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct PlikHF {
    cel: String,
    rozmiar: i64,
    waga: bool,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct WariantHF {
    id: String,
    baza: String,
    podkatalog: String,
    kwantyzacja: String,
    pliki: Vec<PlikHF>,
    glowny_plik: String,
    mmproj_plik: String,
    czesci: usize,
    ma_wizje: bool,
    moe: bool,
    rozmiar_modelu: i64,
    rozmiar: i64,
    meta: MetaModel,
    rozmiar_tekst: String,
    rozmiar_tekst_en: String,
    miesci_sie: bool,
    z_zapasem: bool,
    tryb: String,
    pamiec_tekst: String,
    pamiec_tekst_en: String,
    polecana: bool,
}

impl WariantHF {
    #[allow(clippy::too_many_arguments)]
    fn nowy(
        baza: String,
        podkatalog: String,
        kwantyzacja: String,
        pliki: Vec<PlikHF>,
        glowny_plik: String,
        mmproj_plik: String,
        czesci: usize,
        ma_wizje: bool,
        moe: bool,
        rozmiar_modelu: i64,
        rozmiar: i64,
        meta: MetaModel,
    ) -> Self {
        WariantHF {
            id: String::new(),
            baza,
            podkatalog,
            kwantyzacja,
            pliki,
            glowny_plik,
            mmproj_plik,
            czesci,
            ma_wizje,
            moe,
            rozmiar_modelu,
            rozmiar,
            meta,
            rozmiar_tekst: String::new(),
            rozmiar_tekst_en: String::new(),
            miesci_sie: false,
            z_zapasem: false,
            tryb: String::new(),
            pamiec_tekst: String::new(),
            pamiec_tekst_en: String::new(),
            polecana: false,
        }
    }
}

fn rekord_pliku_hf(w: &Value) -> Option<PlikHF> {
    let obj = w.as_object()?;
    let sc = str_wartosci(obj.get("path"));
    if !bezpieczna_sciezka_hf(&sc) {
        return None;
    }
    let lfs = obj.get("lfs").and_then(Value::as_object).cloned().unwrap_or_default();
    let rozm = lfs
        .get("size")
        .filter(|v| prawdziwa(v))
        .or_else(|| obj.get("size").filter(|v| prawdziwa(v)))
        .and_then(int_pythona)
        .unwrap_or(0);
    if rozm <= 0 {
        return None;
    }
    let waga = sc.to_lowercase().ends_with(".safetensors");
    Some(PlikHF {
        cel: sc,
        rozmiar: rozm,
        waga,
    })
}

fn wybierz_mmproj(kandydaci: &[PlikHF]) -> Option<PlikHF> {
    if kandydaci.is_empty() {
        return None;
    }
    let waga = |p: &PlikHF| -> (i32, i64) {
        let n = plik_basename_lower(&p.cel);
        let prio = if n.contains("f16") && !n.contains("bf16") {
            0
        } else if n.contains("bf16") {
            1
        } else if n.contains("q8_0") || n.contains("q8") {
            2
        } else if n.contains("f32") {
            3
        } else {
            4
        };
        (prio, p.rozmiar)
    };
    let mut best = &kandydaci[0];
    let mut best_key = waga(best);
    for p in &kandydaci[1..] {
        let key = waga(p);
        if key < best_key {
            best = p;
            best_key = key;
        }
    }
    Some(best.clone())
}

type DzieloneHF = Vec<(String, Vec<(i64, i64, PlikHF)>)>;

fn grupuj_pliki_hf(wpisy: &[Value], spec: &SpecHF) -> Result<(Vec<WariantHF>, Option<PlikHF>), BladInstalacji> {
    static SHA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(HF_SHA256_RE).unwrap());
    static PODZIAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(HF_PODZIAL_WZOR).unwrap());
    let mut mmproj_kandydaci: Vec<PlikHF> = Vec::new();
    let mut pojedyncze: Vec<PlikHF> = Vec::new();
    let mut dzielone: DzieloneHF = Vec::new();
    let mut bylo_gguf_bez_sha = false;
    for w in wpisy {
        if !typ_pliku_hf_ok(w) {
            continue;
        }
        let sciezka = str_wartosci(w.get("path"));
        if !sciezka.to_lowercase().ends_with(".gguf") || !bezpieczna_sciezka_hf(&sciezka) {
            continue;
        }
        let nazwa_low = plik_basename_lower(&sciezka);
        if nazwa_low.contains("imatrix") {
            continue;
        }
        let lfs = w.get("lfs").and_then(Value::as_object).cloned().unwrap_or_default();
        let mut sha = str_wartosci(lfs.get("oid"));
        sha = system::py_strip(&sha).to_lowercase();
        if !SHA_RE.is_match(&sha) {
            bylo_gguf_bez_sha = true;
            continue;
        }
        let rozm = lfs
            .get("size")
            .filter(|v| prawdziwa(v))
            .or_else(|| w.get("size").filter(|v| prawdziwa(v)))
            .and_then(int_pythona)
            .unwrap_or(0);
        if rozm <= 0 {
            continue;
        }
        let rekord = PlikHF {
            cel: sciezka.clone(),
            rozmiar: rozm,
            waga: false,
        };
        if nazwa_low.contains("mmproj") {
            if !spec.plik.is_empty() && sciezka == spec.plik {
                return Err(BladInstalacji::nowy(
                    "hf_tylko_mmproj",
                    "Ten link wskazuje plik mmproj (projektor obrazu), a nie sam model. Wklej adres repozytorium albo głównego pliku GGUF.",
                    "This link points to an mmproj vision file, not the model itself. Paste the repository or main GGUF link.",
                ));
            }
            mmproj_kandydaci.push(rekord);
            continue;
        }
        if let Some(caps) = PODZIAL.captures(&sciezka) {
            let baza = caps.get(1).map(|m| m.as_str().to_owned()).unwrap_or_default();
            let nr = caps.get(2).and_then(|m| m.as_str().parse::<i64>().ok()).unwrap_or(0);
            let ile = caps.get(3).and_then(|m| m.as_str().parse::<i64>().ok()).unwrap_or(0);
            if let Some(entry) = dzielone.iter_mut().find(|(b, _)| b.as_str() == baza.as_str()) {
                entry.1.push((nr, ile, rekord));
            } else {
                dzielone.push((baza, vec![(nr, ile, rekord)]));
            }
        } else {
            pojedyncze.push(rekord);
        }
    }
    let mmproj = wybierz_mmproj(&mmproj_kandydaci);
    let mut warianty: Vec<WariantHF> = Vec::new();
    let mut dodaj_wariant = |baza_sciezki: &str, czesci_pliki: Vec<PlikHF>| {
        let glowny = czesci_pliki.first().map(|p| p.cel.clone()).unwrap_or_default();
        let rozm_mod: i64 = czesci_pliki.iter().map(|p| p.rozmiar).sum();
        let rozm_mm = mmproj.as_ref().map(|m| m.rozmiar).unwrap_or(0);
        let mut pliki_wszystkie = czesci_pliki.clone();
        if let Some(m) = &mmproj {
            pliki_wszystkie.push(m.clone());
        }
        let kwant = wykryj_kwantyzacje(baza_sciezki);
        let moe = czy_moe(&spec.repo, &glowny);
        let mmproj_plik = mmproj.as_ref().map(|m| m.cel.clone()).unwrap_or_default();
        warianty.push(WariantHF::nowy(
            baza_sciezki.to_owned(),
            String::new(),
            kwant,
            pliki_wszystkie,
            glowny,
            mmproj_plik,
            czesci_pliki.len(),
            mmproj.is_some(),
            moe,
            rozm_mod,
            rozm_mod + rozm_mm,
            MetaModel::default(),
        ));
    };
    for rek in &pojedyncze {
        let baza = bez_gguf(&rek.cel);
        dodaj_wariant(&baza, vec![rek.clone()]);
    }
    for (baza, mut elementy) in dzielone {
        elementy.sort_by_key(|x| x.0);
        let ile = elementy.first().map(|x| x.1).unwrap_or(0);
        let numery: Vec<i64> = elementy.iter().map(|x| x.0).collect();
        let poprawne = ile >= 2 && elementy.iter().all(|x| x.1 == ile) && numery == (1..=ile).collect::<Vec<_>>();
        if poprawne {
            let pliki: Vec<PlikHF> = elementy.into_iter().map(|x| x.2).collect();
            dodaj_wariant(&baza, pliki);
        }
    }
    drop(dodaj_wariant);
    if warianty.is_empty() {
        if bylo_gguf_bez_sha {
            return Err(BladInstalacji::nowy(
                "hf_brak_sha256",
                &format!(
                    "Pliki GGUF w repozytorium {} nie mają sumy kontrolnej sha256 (LFS).",
                    spec.repo_id()
                ),
                &format!("GGUF files in {} have no sha256 (LFS) checksum.", spec.repo_id()),
            ));
        }
        return Err(BladInstalacji::nowy(
            "hf_brak_gguf",
            &format!("W repozytorium {} nie znalazłem żadnych plików GGUF.", spec.repo_id()),
            &format!("No GGUF files were found in {}.", spec.repo_id()),
        ));
    }
    warianty
        .sort_by(|a, b| (a.rozmiar, &a.kwantyzacja, &a.glowny_plik).cmp(&(b.rozmiar, &b.kwantyzacja, &b.glowny_plik)));
    let mut licznik: HashMap<String, usize> = HashMap::new();
    for w in &warianty {
        *licznik.entry(w.kwantyzacja.clone()).or_insert(0) += 1;
    }
    for w in &mut warianty {
        let k = w.kwantyzacja.clone();
        let ile = licznik.get(&k).copied().unwrap_or(0);
        w.id = if ile == 1 {
            k
        } else {
            w.baza.rsplit('/').next().unwrap_or(&w.baza).to_owned()
        };
    }
    Ok((warianty, mmproj))
}

async fn pobierz_json_hf(
    client: &reqwest::Client,
    url: &str,
    spec: &SpecHF,
    timeout: f64,
) -> Result<Value, BladInstalacji> {
    let blad_polaczenia = |pl: String, en: String| BladInstalacji::nowy("hf_blad_polaczenia", &pl, &en);
    let mut current = url.to_owned();
    for _ in 0..=10 {
        let req = client
            .get(&current)
            .timeout(Duration::from_secs_f64(timeout))
            .header("User-Agent", "jarvo-instalator/1")
            .header("Accept", "application/json");
        let mut odp = match req.send().await {
            Ok(o) => o,
            Err(e) => {
                let szcz: String = e.to_string().chars().take(120).collect();
                return Err(blad_polaczenia(
                    format!("Nie udało się połączyć z Hugging Face ({szcz})."),
                    format!("Could not connect to Hugging Face ({szcz})."),
                ));
            }
        };
        let status = odp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = odp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let Some(loc) = loc else {
                return Err(blad_polaczenia(
                    format!("Hugging Face zwrócił błąd HTTP {status}. Spróbuj za chwilę."),
                    format!("Hugging Face returned HTTP {status}. Try again in a moment."),
                ));
            };
            let next = match url::Url::parse(&current).and_then(|base| base.join(&loc)) {
                Ok(u) => u,
                Err(_) => {
                    return Err(blad_polaczenia(
                        format!("Hugging Face zwrócił błąd HTTP {status}. Spróbuj za chwilę."),
                        format!("Hugging Face returned HTTP {status}. Try again in a moment."),
                    ));
                }
            };
            let host = next.host_str().unwrap_or("").to_ascii_lowercase();
            if next.scheme() != "https" || host != HF_HOST || !matches!(next.port(), None | Some(443)) {
                return Err(blad_polaczenia(
                    format!("Hugging Face zwrócił błąd HTTP {status}. Spróbuj za chwilę."),
                    format!("Hugging Face returned HTTP {status}. Try again in a moment."),
                ));
            }
            current = next.to_string();
            continue;
        }
        if status == 401 || status == 403 {
            return Err(BladInstalacji::nowy(
                "hf_wymaga_logowania",
                "To repozytorium wymaga logowania na Hugging Face (w tej wersji pobieram tylko publiczne modele).",
                "This repository requires Hugging Face sign-in (this version downloads public models only).",
            ));
        }
        if status == 404 {
            return Err(BladInstalacji::nowy(
                "hf_nie_znaleziono",
                &format!("Nie znalazłem repozytorium {} na Hugging Face.", spec.repo_id()),
                &format!("Repository {} was not found on Hugging Face.", spec.repo_id()),
            ));
        }
        if !(200..300).contains(&status) {
            return Err(blad_polaczenia(
                format!("Hugging Face zwrócił błąd HTTP {status}. Spróbuj za chwilę."),
                format!("Hugging Face returned HTTP {status}. Try again in a moment."),
            ));
        }
        let mut out: Vec<u8> = Vec::new();
        loop {
            match odp.chunk().await {
                Ok(Some(k)) => {
                    out.extend_from_slice(&k);
                    if out.len() > HF_ODPOWIEDZ_MAKS {
                        return Err(blad_polaczenia(
                            "Odpowiedź z Hugging Face jest zbyt duża.".to_owned(),
                            "Response from Hugging Face is too large.".to_owned(),
                        ));
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    let szcz: String = e.to_string().chars().take(120).collect();
                    return Err(blad_polaczenia(
                        format!("Nie udało się połączyć z Hugging Face ({szcz})."),
                        format!("Could not connect to Hugging Face ({szcz})."),
                    ));
                }
            }
        }
        let tekst = match std::str::from_utf8(&out) {
            Ok(t) => t,
            Err(_) => {
                return Err(blad_polaczenia(
                    "Hugging Face zwrócił nieczytelne dane.".to_owned(),
                    "Hugging Face returned unreadable data.".to_owned(),
                ));
            }
        };
        return serde_json::from_str::<Value>(tekst).map_err(|_| {
            blad_polaczenia(
                "Hugging Face zwrócił nieczytelne dane.".to_owned(),
                "Hugging Face returned unreadable data.".to_owned(),
            )
        });
    }
    Err(blad_polaczenia(
        "Hugging Face zwrócił błąd HTTP 302. Spróbuj za chwilę.".to_owned(),
        "Hugging Face returned HTTP 302. Try again in a moment.".to_owned(),
    ))
}

async fn pobierz_drzewo_hf(
    client: &reqwest::Client,
    spec: &SpecHF,
    timeout: f64,
) -> Result<Vec<Value>, BladInstalacji> {
    let url = format!(
        "https://{HF_HOST}/api/models/{}/{}/tree/{}?recursive=1",
        quote_hf(&spec.org, false),
        quote_hf(&spec.repo, false),
        quote_hf(&spec.rewizja, false)
    );
    let dane = pobierz_json_hf(client, &url, spec, timeout).await?;
    let Some(lista) = dane.as_array() else {
        return Err(BladInstalacji::nowy(
            "hf_blad_polaczenia",
            "Nieoczekiwana odpowiedź API Hugging Face.",
            "Unexpected Hugging Face API response.",
        ));
    };
    Ok(lista.iter().filter(|v| v.is_object()).cloned().collect())
}

async fn pobierz_config_hf(client: &reqwest::Client, spec: &SpecHF, sciezka: &str, timeout: f64) -> Value {
    let url = url_pliku_hf(spec, sciezka);
    match pobierz_json_hf(client, &url, spec, timeout).await {
        Ok(v) if v.is_object() => v,
        _ => Value::Object(Map::new()),
    }
}

async fn pobierz_meta_repo_hf(client: &reqwest::Client, spec: &SpecHF, timeout: f64) -> Value {
    let url = format!(
        "https://{HF_HOST}/api/models/{}/{}",
        quote_hf(&spec.org, false),
        quote_hf(&spec.repo, false)
    );
    match pobierz_json_hf(client, &url, spec, timeout).await {
        Ok(v) if v.is_object() => v,
        _ => Value::Object(Map::new()),
    }
}

async fn grupuj_pliki_mlx(
    client: &reqwest::Client,
    wpisy: &[Value],
    spec: &SpecHF,
) -> Result<(Vec<WariantHF>, Map<String, Value>), BladInstalacji> {
    let mut po_kat: Vec<(String, Vec<PlikHF>)> = Vec::new();
    for w in wpisy {
        if !typ_pliku_hf_ok(w) {
            continue;
        }
        let sc = str_wartosci(w.get("path"));
        if !bezpieczna_sciezka_hf(&sc) || !czy_plik_wspierajacy_mlx(&sc) {
            continue;
        }
        let Some(rek) = rekord_pliku_hf(w) else {
            continue;
        };
        let kat = match sc.rsplit_once('/') {
            Some((a, _)) => a.to_owned(),
            None => String::new(),
        };
        if let Some(entry) = po_kat.iter_mut().find(|(k, _)| k.as_str() == kat.as_str()) {
            entry.1.push(rek);
        } else {
            po_kat.push((kat, vec![rek]));
        }
    }
    let mut kandydaci_kat: Vec<String> = po_kat
        .iter()
        .filter(|(_, pliki)| {
            pliki.iter().any(|p| plik_basename_lower(&p.cel) == "config.json") && pliki.iter().any(|p| p.waga)
        })
        .map(|(k, _)| k.clone())
        .collect();
    kandydaci_kat.sort();
    if kandydaci_kat.is_empty() {
        return Ok((Vec::new(), Map::new()));
    }
    let wspolne_korzen: Vec<PlikHF> = po_kat
        .iter()
        .find(|(k, _)| k.is_empty())
        .map(|(_, pliki)| {
            pliki
                .iter()
                .filter(|p| !p.waga && p.cel.to_lowercase() != "config.json")
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let mut warianty: Vec<WariantHF> = Vec::new();
    let mut pierwszy_cfg: Option<Map<String, Value>> = None;
    for kat in kandydaci_kat {
        let pliki_kat: Vec<PlikHF> = po_kat
            .iter()
            .find(|(k, _)| k.as_str() == kat.as_str())
            .map(|(_, p)| p.clone())
            .unwrap_or_default();
        let mut wagi: Vec<PlikHF> = pliki_kat.iter().filter(|p| p.waga).cloned().collect();
        wagi.sort_by(|a, b| a.cel.cmp(&b.cel));
        let cfg_rel = if kat.is_empty() {
            "config.json".to_owned()
        } else {
            format!("{kat}/config.json")
        };
        let cfg_val = pobierz_config_hf(client, spec, &cfg_rel, 15.0).await;
        let cfg_map = cfg_val.as_object().cloned().unwrap_or_default();
        if pierwszy_cfg.is_none() && !cfg_map.is_empty() {
            pierwszy_cfg = Some(cfg_map.clone());
        }
        let meta = metadane_mlx(&cfg_val);
        let mut pliki_wsz = pliki_kat.clone();
        if !kat.is_empty() {
            let nazwy_w_kat: HashSet<String> = pliki_kat.iter().map(|p| plik_basename_lower(&p.cel)).collect();
            for wk in &wspolne_korzen {
                if !nazwy_w_kat.contains(&plik_basename_lower(&wk.cel)) {
                    pliki_wsz.push(wk.clone());
                }
            }
        }
        pliki_wsz.sort_by(|a, b| (!a.waga).cmp(&(!b.waga)).then_with(|| a.cel.cmp(&b.cel)));
        let rozm_wag: i64 = wagi.iter().map(|p| p.rozmiar).sum();
        let kwant = kwant_mlx_etykieta(&cfg_val, &spec.repo, &kat);
        let baza = if kat.is_empty() { spec.repo.clone() } else { kat.clone() };
        let glowny = wagi.first().map(|p| p.cel.clone()).unwrap_or_default();
        let moe = czy_moe(&spec.repo, &kat);
        warianty.push(WariantHF::nowy(
            baza,
            kat,
            kwant,
            pliki_wsz,
            glowny,
            String::new(),
            wagi.len(),
            meta.ma_wizje,
            moe,
            rozm_wag,
            rozm_wag,
            meta,
        ));
    }
    warianty
        .sort_by(|a, b| (a.rozmiar, &a.kwantyzacja, &a.podkatalog).cmp(&(b.rozmiar, &b.kwantyzacja, &b.podkatalog)));
    let mut licznik: HashMap<String, usize> = HashMap::new();
    for w in &warianty {
        *licznik.entry(w.kwantyzacja.clone()).or_insert(0) += 1;
    }
    for w in &mut warianty {
        let k = w.kwantyzacja.clone();
        let ile = licznik.get(&k).copied().unwrap_or(0);
        w.id = if ile == 1 {
            k
        } else if !w.podkatalog.is_empty() {
            w.podkatalog.clone()
        } else {
            k
        };
    }
    Ok((warianty, pierwszy_cfg.unwrap_or_default()))
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct OknoMlx {
    kontekst: i64,
    kv: String,
    miesci_sie: bool,
    z_zapasem: bool,
}

fn kandydaci_okna_mlx(meta: &MetaModel, rozmiar_wag_bajty: i64, sprzet: &Sprzet) -> Vec<OknoMlx> {
    let rozm_gib = rozmiar_wag_bajty as f64 / (1024.0 * 1024.0 * 1024.0);
    let mut apple_limit = limit_gpu_apple(sprzet.ram_gb, sprzet.wired_limit_mb);
    if apple_limit <= 0.0 && sprzet.vram_gb > 0.0 {
        apple_limit = sprzet.vram_gb;
    }
    let sufit = meta.okno_treningu.max(KONTEKST_MIN);
    let mut zbior: HashSet<i64> = HashSet::new();
    for o in OKNA {
        zbior.insert(o.min(sufit));
    }
    let mut okna: Vec<i64> = zbior.into_iter().collect();
    okna.sort_unstable_by(|a, b| b.cmp(a));
    let wpis = |okno: i64, kv: &str, udzial: f64, miesci: bool| -> OknoMlx {
        let kv_gib = pamiec_kv_gib(meta, okno, udzial, rozm_gib);
        let zapas = zapas_obliczen_apple(okno, 512);
        let lacznie = rozm_gib + kv_gib + zapas;
        let zapas_ok = apple_limit > 0.0 && lacznie <= apple_limit * 0.90;
        OknoMlx {
            kontekst: okno,
            kv: kv.to_owned(),
            miesci_sie: miesci,
            z_zapasem: miesci && zapas_ok,
        }
    };
    let mut lista: Vec<OknoMlx> = Vec::new();
    for (kv, udzial, _flagi) in TYPY_KV_MLX {
        for okno in &okna {
            let budzet_kv = apple_limit - rozm_gib - zapas_obliczen_apple(*okno, 512);
            if apple_limit > 0.0 && zaokr(pamiec_kv_gib(meta, *okno, udzial, rozm_gib), 2) <= budzet_kv {
                lista.push(wpis(*okno, kv, udzial, true));
            }
        }
    }
    if lista.is_empty() {
        let ostatnie = okna.last().copied().unwrap_or(KONTEKST_MIN);
        lista.push(wpis(ostatnie, TYPY_KV_MLX[0].0, TYPY_KV_MLX[0].1, false));
    }
    lista
}

fn wybor_kwantyzacji_indeks(lista: &[WariantHF], indeksy: &[usize]) -> Option<usize> {
    if indeksy.is_empty() {
        return None;
    }
    let lekkie: Vec<usize> = indeksy
        .iter()
        .copied()
        .filter(|&i| {
            let nazwa = if !lista[i].kwantyzacja.is_empty() {
                &lista[i].kwantyzacja
            } else {
                &lista[i].id
            };
            let b = bity_kwantyzacji(nazwa);
            b > 0 && b <= 4
        })
        .collect();
    let kandydaci: Vec<usize> = if lekkie.is_empty() { indeksy.to_vec() } else { lekkie };
    let mut best = *kandydaci.first()?;
    for &i in &kandydaci[1..] {
        if lista[i].rozmiar > lista[best].rozmiar {
            best = i;
        }
    }
    Some(best)
}

fn ocen_kwantyzacje_hf(kwantyzacje: Vec<WariantHF>, sprzet: &Sprzet) -> (Vec<WariantHF>, WariantHF) {
    let (glowny_zapas, glowny_maks, hybryda_zapas, hybryda_maks, glowny_tryb): (f64, f64, f64, f64, &str) =
        if sprzet.gpu_typ == "apple" {
            let gpu_gb = if sprzet.vram_gb > 0.0 {
                sprzet.vram_gb
            } else {
                sprzet.ram_gb * 0.75
            };
            (gpu_gb * 0.80, gpu_gb * 0.92, 0.0, 0.0, "gpu")
        } else if sprzet.gpu_typ != "brak" && sprzet.vram_gb >= 1.0 {
            let gpu_gb = vram_dla_modelu(sprzet);
            (
                gpu_gb * 0.80,
                gpu_gb * 0.92,
                (gpu_gb + sprzet.ram_gb * 0.65) * 0.85,
                gpu_gb + sprzet.ram_gb * 0.70,
                "gpu",
            )
        } else {
            (sprzet.ram_gb * 0.65, sprzet.ram_gb * 0.78, 0.0, 0.0, "cpu")
        };
    let mut ocenione = kwantyzacje;
    for w in &mut ocenione {
        let rozm_gib = w.rozmiar as f64 / (1024.0 * 1024.0 * 1024.0);
        let (r_pl, r_en) = format_rozmiar(w.rozmiar);
        let (miesci, zapas, tryb, et_pl, et_en): (bool, bool, String, String, String) =
            if glowny_zapas > 0.0 && rozm_gib <= glowny_zapas {
                if glowny_tryb == "gpu" {
                    (true, true, "gpu".to_owned(), "Mieści się".to_owned(), "Fits".to_owned())
                } else {
                    (
                        true,
                        true,
                        "cpu".to_owned(),
                        "Mieści się (CPU)".to_owned(),
                        "Fits (CPU)".to_owned(),
                    )
                }
            } else if glowny_maks > 0.0 && rozm_gib <= glowny_maks {
                if glowny_tryb == "gpu" {
                    (
                        true,
                        false,
                        "gpu".to_owned(),
                        "Na styk".to_owned(),
                        "Tight fit".to_owned(),
                    )
                } else {
                    (
                        true,
                        false,
                        "cpu".to_owned(),
                        "Na styk (CPU)".to_owned(),
                        "Tight fit (CPU)".to_owned(),
                    )
                }
            } else if hybryda_zapas > 0.0 && rozm_gib <= hybryda_zapas {
                (
                    true,
                    true,
                    "gpu+ram".to_owned(),
                    "GPU + RAM".to_owned(),
                    "GPU + RAM".to_owned(),
                )
            } else if hybryda_maks > 0.0 && rozm_gib <= hybryda_maks {
                (
                    true,
                    false,
                    "gpu+ram".to_owned(),
                    "GPU + RAM (na styk)".to_owned(),
                    "GPU + RAM (tight)".to_owned(),
                )
            } else {
                (
                    false,
                    false,
                    "za_duzy".to_owned(),
                    "Za duży".to_owned(),
                    "Too large".to_owned(),
                )
            };
        w.rozmiar_tekst = r_pl;
        w.rozmiar_tekst_en = r_en;
        w.miesci_sie = miesci;
        w.z_zapasem = zapas;
        w.tryb = tryb;
        w.pamiec_tekst = et_pl;
        w.pamiec_tekst_en = et_en;
        w.polecana = false;
    }
    let grupy: Vec<Vec<usize>> = vec![
        ocenione
            .iter()
            .enumerate()
            .filter(|(_, w)| w.tryb == glowny_tryb && w.z_zapasem)
            .map(|(i, _)| i)
            .collect(),
        ocenione
            .iter()
            .enumerate()
            .filter(|(_, w)| w.tryb == glowny_tryb && w.miesci_sie)
            .map(|(i, _)| i)
            .collect(),
        ocenione
            .iter()
            .enumerate()
            .filter(|(_, w)| w.tryb == "gpu+ram" && w.z_zapasem)
            .map(|(i, _)| i)
            .collect(),
        ocenione
            .iter()
            .enumerate()
            .filter(|(_, w)| w.tryb == "gpu+ram" && w.miesci_sie)
            .map(|(i, _)| i)
            .collect(),
    ];
    let mut idx = 0usize;
    for g in &grupy {
        if let Some(i) = wybor_kwantyzacji_indeks(&ocenione, g) {
            idx = i;
            break;
        }
    }
    if ocenione.is_empty() {
        return (
            Vec::new(),
            WariantHF::nowy(
                String::new(),
                String::new(),
                String::new(),
                Vec::new(),
                String::new(),
                String::new(),
                0,
                false,
                false,
                0,
                0,
                MetaModel::default(),
            ),
        );
    }
    ocenione[idx].polecana = true;
    let domyslna = ocenione[idx].clone();
    (ocenione, domyslna)
}

fn ocen_kwantyzacje_mlx(warianty: Vec<WariantHF>, sprzet: &Sprzet) -> (Vec<WariantHF>, WariantHF) {
    let jest_apple = sprzet.system == "macos" && sprzet.arch == "arm64";
    let mut ocenione = warianty;
    for w in &mut ocenione {
        let (r_pl, r_en) = format_rozmiar(w.rozmiar);
        let kand = kandydaci_okna_mlx(&w.meta, w.rozmiar_modelu, sprzet);
        let k0 = kand.first().cloned().unwrap_or(OknoMlx {
            kontekst: KONTEKST_MIN,
            kv: "q4_0".to_owned(),
            miesci_sie: false,
            z_zapasem: false,
        });
        let (miesci, zapas, tryb, et_pl, et_en): (bool, bool, String, String, String) = if !jest_apple {
            (
                false,
                false,
                "nieobslugiwany".to_owned(),
                "Tylko Mac Apple Silicon".to_owned(),
                "Apple Silicon Mac only".to_owned(),
            )
        } else if k0.miesci_sie && k0.z_zapasem {
            (true, true, "gpu".to_owned(), "Mieści się".to_owned(), "Fits".to_owned())
        } else if k0.miesci_sie {
            (
                true,
                false,
                "gpu".to_owned(),
                "Na styk".to_owned(),
                "Tight fit".to_owned(),
            )
        } else {
            (
                false,
                false,
                "za_duzy".to_owned(),
                "Za duży".to_owned(),
                "Too large".to_owned(),
            )
        };
        w.rozmiar_tekst = r_pl;
        w.rozmiar_tekst_en = r_en;
        w.miesci_sie = miesci;
        w.z_zapasem = zapas;
        w.tryb = tryb;
        w.pamiec_tekst = et_pl;
        w.pamiec_tekst_en = et_en;
        w.polecana = false;
    }
    let grupy: Vec<Vec<usize>> = vec![
        ocenione
            .iter()
            .enumerate()
            .filter(|(_, w)| w.miesci_sie && w.z_zapasem)
            .map(|(i, _)| i)
            .collect(),
        ocenione
            .iter()
            .enumerate()
            .filter(|(_, w)| w.miesci_sie)
            .map(|(i, _)| i)
            .collect(),
    ];
    let mut idx = 0usize;
    for g in &grupy {
        if let Some(i) = wybor_kwantyzacji_indeks(&ocenione, g) {
            idx = i;
            break;
        }
    }
    if ocenione.is_empty() {
        return (
            Vec::new(),
            WariantHF::nowy(
                String::new(),
                String::new(),
                String::new(),
                Vec::new(),
                String::new(),
                String::new(),
                0,
                false,
                false,
                0,
                0,
                MetaModel::default(),
            ),
        );
    }
    ocenione[idx].polecana = true;
    let domyslna = ocenione[idx].clone();
    (ocenione, domyslna)
}

fn dopasuj_wariant_hf(
    kwantyzacje: &[WariantHF],
    spec: &SpecHF,
    wymuszona_kwant: &str,
) -> Result<Option<WariantHF>, BladInstalacji> {
    if !wymuszona_kwant.is_empty() {
        let szuk = system::py_strip(wymuszona_kwant).to_lowercase();
        for w in kwantyzacje {
            if w.id.to_lowercase() == szuk || w.kwantyzacja.to_lowercase() == szuk {
                return Ok(Some(w.clone()));
            }
        }
        for w in kwantyzacje {
            if w.glowny_plik.to_lowercase().contains(&szuk) {
                return Ok(Some(w.clone()));
            }
        }
        let dost = kwantyzacje
            .iter()
            .take(8)
            .map(|w| w.id.clone())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(BladInstalacji::nowy(
            "brak_kwantyzacji_hf",
            &format!(
                "Nie znalazłem wariantu {wymuszona_kwant} w {}. Dostępne: {dost}.",
                spec.repo_id()
            ),
            &format!(
                "Quantization {wymuszona_kwant} was not found in {}. Available: {dost}.",
                spec.repo_id()
            ),
        ));
    }
    if !spec.plik.is_empty() {
        for w in kwantyzacje {
            if w.pliki.iter().any(|p| p.cel == spec.plik) {
                return Ok(Some(w.clone()));
            }
        }
        return Err(BladInstalacji::nowy(
            "brak_pliku_hf",
            &format!("Nie znalazłem pliku {} w repozytorium {}.", spec.plik, spec.repo_id()),
            &format!("File {} was not found in {}.", spec.plik, spec.repo_id()),
        ));
    }
    if !spec.kwantyzacja.is_empty() {
        return dopasuj_wariant_hf(kwantyzacje, spec, &spec.kwantyzacja);
    }
    Ok(None)
}

fn wariant_do_wyniku(w: &WariantHF) -> Value {
    let mut m = Map::new();
    m.insert("id".to_owned(), Value::String(w.id.clone()));
    m.insert("kwantyzacja".to_owned(), Value::String(w.kwantyzacja.clone()));
    m.insert("rozmiar".to_owned(), Value::from(w.rozmiar));
    m.insert("rozmiar_tekst".to_owned(), Value::String(w.rozmiar_tekst.clone()));
    m.insert("rozmiar_tekst_en".to_owned(), Value::String(w.rozmiar_tekst_en.clone()));
    m.insert("czesci".to_owned(), Value::from(w.czesci as i64));
    m.insert("ma_wizje".to_owned(), Value::Bool(w.ma_wizje));
    m.insert("miesci_sie".to_owned(), Value::Bool(w.miesci_sie));
    m.insert("z_zapasem".to_owned(), Value::Bool(w.z_zapasem));
    m.insert("tryb".to_owned(), Value::String(w.tryb.clone()));
    m.insert("pamiec_tekst".to_owned(), Value::String(w.pamiec_tekst.clone()));
    m.insert("pamiec_tekst_en".to_owned(), Value::String(w.pamiec_tekst_en.clone()));
    m.insert("polecana".to_owned(), Value::Bool(w.polecana));
    m.insert("glowny_plik".to_owned(), Value::String(w.glowny_plik.clone()));
    m.insert("mmproj_plik".to_owned(), Value::String(w.mmproj_plik.clone()));
    Value::Object(m)
}

#[allow(clippy::too_many_arguments)]
fn odpowiedz_hf(
    spec: &SpecHF,
    format: &str,
    format_etykieta: &str,
    obslugiwany: bool,
    powod: &str,
    powod_en: &str,
    podpowiedz_gguf: &str,
    ma_wizje: bool,
    moe: bool,
    sprzet: &Sprzet,
    ocenione: &[WariantHF],
    domyslna: &WariantHF,
    wybrana: &WariantHF,
    wymuszona: bool,
) -> Value {
    let mut m = Map::new();
    m.insert("repo_id".to_owned(), Value::String(spec.repo_id()));
    m.insert("org".to_owned(), Value::String(spec.org.clone()));
    m.insert("repo".to_owned(), Value::String(spec.repo.clone()));
    m.insert("rewizja".to_owned(), Value::String(spec.rewizja.clone()));
    m.insert("format".to_owned(), Value::String(format.to_owned()));
    m.insert("format_etykieta".to_owned(), Value::String(format_etykieta.to_owned()));
    m.insert("obslugiwany".to_owned(), Value::Bool(obslugiwany));
    m.insert("powod".to_owned(), Value::String(powod.to_owned()));
    m.insert("powod_en".to_owned(), Value::String(powod_en.to_owned()));
    m.insert("podpowiedz_gguf".to_owned(), Value::String(podpowiedz_gguf.to_owned()));
    m.insert("ma_wizje".to_owned(), Value::Bool(ma_wizje));
    m.insert("moe".to_owned(), Value::Bool(moe));
    m.insert("sprzet".to_owned(), sprzet.slownik());
    m.insert("sprzet_etykieta".to_owned(), Value::String(krotka_nazwa_gpu(sprzet)));
    let kwanty: Vec<Value> = ocenione.iter().map(wariant_do_wyniku).collect();
    m.insert("kwantyzacje".to_owned(), Value::Array(kwanty));
    m.insert("domyslna".to_owned(), Value::String(domyslna.id.clone()));
    m.insert("wybrana".to_owned(), Value::String(wybrana.id.clone()));
    m.insert("wymuszona".to_owned(), Value::Bool(wymuszona));
    Value::Object(m)
}

async fn sprawdz_hf_async(client: &reqwest::Client, spec: &SpecHF, sprzet: Sprzet) -> Result<Value, BladInstalacji> {
    let wpisy = pobierz_drzewo_hf(client, spec, 15.0).await?;
    let ma_gguf = wpisy.iter().any(|w| {
        if !typ_pliku_hf_ok(w) {
            return false;
        }
        let p = str_wartosci(w.get("path")).to_lowercase();
        p.ends_with(".gguf") && !plik_basename_lower(&p).contains("imatrix")
    });
    let chce_mlx = !spec.plik.is_empty()
        && (spec.plik.to_lowercase().ends_with(".safetensors") || plik_basename_lower(&spec.plik) == "config.json");
    if !ma_gguf || chce_mlx {
        let (warianty_mlx, cfg_mlx) = grupuj_pliki_mlx(client, &wpisy, spec).await?;
        if !warianty_mlx.is_empty() {
            let cfg_val = Value::Object(cfg_mlx);
            let mut meta_repo: Option<Value> = None;
            if !czy_repo_mlx(&wpisy, spec, Some(&cfg_val), None) {
                meta_repo = Some(pobierz_meta_repo_hf(client, spec, 15.0).await);
            }
            if czy_repo_mlx(&wpisy, spec, Some(&cfg_val), meta_repo.as_ref()) {
                let (ocenione, domyslna) = ocen_kwantyzacje_mlx(warianty_mlx, &sprzet);
                let wybrana = match dopasuj_wariant_hf(&ocenione, spec, "")? {
                    Some(w) => w,
                    None => domyslna.clone(),
                };
                let obslugiwany = sprzet.system == "macos" && sprzet.arch == "arm64";
                let gguf_podp = podpowiedz_gguf_dla_mlx(spec);
                let (powod, powod_en): (String, String) = if obslugiwany {
                    (String::new(), String::new())
                } else {
                    (
                        format!(
                            "Modele MLX działają tylko na Macu z Apple Silicon (M1-M4). Na tym komputerze użyj wersji GGUF (szukaj np. {gguf_podp} na Hugging Face)."
                        ),
                        format!(
                            "MLX models only work on Apple Silicon Macs (M1-M4). On this computer use a GGUF version (e.g. search for {gguf_podp} on Hugging Face)."
                        ),
                    )
                };
                let wymuszona = !spec.plik.is_empty() || !spec.kwantyzacja.is_empty();
                return Ok(odpowiedz_hf(
                    spec,
                    "mlx",
                    "MLX (Apple Silicon)",
                    obslugiwany,
                    &powod,
                    &powod_en,
                    &gguf_podp,
                    wybrana.ma_wizje,
                    wybrana.moe,
                    &sprzet,
                    &ocenione,
                    &domyslna,
                    &wybrana,
                    wymuszona,
                ));
            }
        }
    }
    let (kwantyzacje, mmproj) = grupuj_pliki_hf(&wpisy, spec)?;
    let (ocenione, domyslna) = ocen_kwantyzacje_hf(kwantyzacje, &sprzet);
    let wybrana = match dopasuj_wariant_hf(&ocenione, spec, "")? {
        Some(w) => w,
        None => domyslna.clone(),
    };
    let wymuszona = !spec.plik.is_empty() || !spec.kwantyzacja.is_empty();
    Ok(odpowiedz_hf(
        spec,
        "gguf",
        "GGUF",
        true,
        "",
        "",
        "",
        mmproj.is_some(),
        wybrana.moe,
        &sprzet,
        &ocenione,
        &domyslna,
        &wybrana,
        wymuszona,
    ))
}

fn blad_pamieci_w_tekscie(tekst: &str) -> Option<String> {
    static WZOR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)insufficient memory|kiogpucommandbuffercallbackerroroutofmemory|command buffer[^\n]*failed|backend is in error state|compute error|failed to allocate|out of memory|outofdevicememory|device memory allocation[^\n]*failed|mlx_lm\.server generation thread died|metal[^\n]*memory|memory limit",
        )
        .unwrap()
    });
    for linia in ftekst::linie(tekst) {
        if WZOR.is_match(linia) {
            let normal: String = linia.split_whitespace().collect::<Vec<_>>().join(" ");
            return Some(normal.chars().take(200).collect());
        }
    }
    None
}

fn blad_za_malo_pamieci(szczegol: &str) -> BladInstalacji {
    let dop = if szczegol.is_empty() {
        String::new()
    } else {
        format!(" ({szczegol})")
    };
    BladInstalacji::nowy(
        "za_malo_pamieci",
        &format!("Serwer modelu zgłosił brak pamięci karty albo błąd obliczeń podczas próby odpowiedzi{dop}."),
        &format!("The model server reported out of memory or a compute error during the response check{dop}."),
    )
}

async fn sprawdz_odpowiedz_serwera(
    client: &reqwest::Client,
    adres: &str,
    model: &str,
    timeout: f64,
    max_tokens: i64,
) -> Result<(), BladInstalacji> {
    let url = format!("{}/chat/completions", adres.trim_end_matches('/'));
    let cialo = serde_json::json!({
        "model": if model.is_empty() { "local" } else { model },
        "messages": [{"role": "user", "content": "ok"}],
        "max_tokens": max_tokens.max(1),
        "stream": false,
    });
    let bajty = serde_json::to_vec(&cialo).unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs_f64(timeout.max(1.0));
    loop {
        let zostalo = deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_secs(1));
        let req = client
            .post(&url)
            .timeout(zostalo)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .body(bajty.clone());
        let odp = match req.send().await {
            Ok(o) => o,
            Err(e) => {
                return Err(BladInstalacji::nowy(
                    "serwer_timeout",
                    &format!(
                        "llama-server nie wygenerował próbnej odpowiedzi w {} s ({e}).",
                        timeout as i64
                    ),
                    &format!(
                        "llama-server did not generate a test reply within {} s ({e}).",
                        timeout as i64
                    ),
                ));
            }
        };
        let status = odp.status().as_u16();
        let mut odpowiedz = odp;
        if status >= 400 {
            let mut bl = Vec::new();
            while let Ok(Some(k)) = odpowiedz.chunk().await {
                bl.extend_from_slice(&k);
                if bl.len() > 65536 {
                    break;
                }
            }
            let tresc = String::from_utf8_lossy(&bl);
            let przyciete: String = tresc.chars().take(140).collect();
            if let Some(szcz) = blad_pamieci_w_tekscie(&tresc) {
                return Err(blad_za_malo_pamieci(&szcz));
            }
            if status == 503 && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
            return Err(BladInstalacji::nowy(
                "serwer_blad",
                &format!("llama-server zwrócił błąd HTTP {status} na próbnej wiadomości ({przyciete})."),
                &format!("llama-server returned HTTP {status} on the test message ({przyciete})."),
            ));
        }
        let mut surowe = Vec::new();
        while let Ok(Some(k)) = odpowiedz.chunk().await {
            surowe.extend_from_slice(&k);
            if surowe.len() > 256 * 1024 {
                break;
            }
        }
        let tekst = String::from_utf8_lossy(&surowe);
        if let Some(szcz) = blad_pamieci_w_tekscie(&tekst) {
            return Err(blad_za_malo_pamieci(&szcz));
        }
        let dane: Value = match serde_json::from_str(tekst.as_ref()) {
            Ok(v) => v,
            Err(_) => {
                return Err(BladInstalacji::nowy(
                    "serwer_blad",
                    "llama-server zwrócił nieczytelny wynik na próbnej wiadomości.",
                    "llama-server returned unreadable output on the test message.",
                ));
            }
        };
        if let Some(err) = dane.get("error")
            && prawdziwa(err)
        {
            let err_txt = tekst_pythona(err);
            if let Some(szcz) = blad_pamieci_w_tekscie(&err_txt) {
                return Err(blad_za_malo_pamieci(&szcz));
            }
            let przyciete: String = err_txt.chars().take(140).collect();
            return Err(BladInstalacji::nowy(
                "serwer_blad",
                &format!("llama-server zgłosił błąd na próbnej wiadomości: {przyciete}"),
                &format!("llama-server reported an error on the test message: {przyciete}"),
            ));
        }
        let Some(choices) = dane.get("choices").and_then(Value::as_array) else {
            return Err(BladInstalacji::nowy(
                "serwer_blad",
                "Serwer modelu nie zwrócił odpowiedzi na próbnej wiadomości.",
                "The model server returned no choices on the test message.",
            ));
        };
        let Some(pierwszy) = choices.first() else {
            return Err(BladInstalacji::nowy(
                "serwer_blad",
                "Serwer modelu nie zwrócił odpowiedzi na próbnej wiadomości.",
                "The model server returned no choices on the test message.",
            ));
        };
        if let Some(wiad) = pierwszy.get("message").and_then(Value::as_object) {
            let ma_tresc = ["content", "reasoning", "reasoning_content", "tool_calls"]
                .iter()
                .any(|k| wiad.get(*k).is_some_and(prawdziwa));
            let ma_text = pierwszy.get("text").is_some_and(prawdziwa);
            if !ma_tresc && !ma_text {
                return Err(BladInstalacji::nowy(
                    "serwer_blad",
                    "Serwer modelu zwrócił pustą odpowiedź na próbnej wiadomości.",
                    "The model server returned an empty reply on the test message.",
                ));
            }
        }
        return Ok(());
    }
}

fn sciezka_logu_serwera(u: &Uklad, silnik: &str) -> PathBuf {
    u.stan.join("logs").join(if silnik == "mlx" {
        "mlx-server.log"
    } else {
        "llama-server.log"
    })
}

fn argv_ze_stanu(d: &Value) -> Vec<String> {
    match d.get("argv") {
        Some(Value::Array(a)) => a.iter().map(tekst_pythona).collect(),
        Some(Value::String(s)) => s.chars().map(|c| c.to_string()).collect(),
        _ => Vec::new(),
    }
}

fn zapisz_stan_uslugi(u: &Uklad, dane: &Value) -> Result<(), ()> {
    let tresc = format!("{}\n", dumps(dane, false, false, Some(2)));
    przenosne::zapisz_atomowo(&u.stan.join(PLIK_USLUGI), tresc.as_bytes(), None, 20).map_err(|_| ())
}

async fn uruchom_zainstalowany(client: &reqwest::Client, u: &Uklad) -> Result<Value, BladInstalacji> {
    let d = wczytaj_json(&u.stan.join(PLIK_USLUGI));
    let argv = argv_ze_stanu(&d);
    let silnik = d
        .get("silnik")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| "llama".to_owned());
    let binarka_str = d
        .get("binarka")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .or_else(|| argv.first().cloned())
        .unwrap_or_default();
    let binarka = PathBuf::from(&binarka_str);
    if argv.is_empty() || !binarka.is_file() {
        return Err(BladInstalacji::nowy(
            "brak_instalacji",
            "Na tym komputerze nie ma jeszcze zainstalowanego modelu lokalnego.",
            "No local model is installed on this computer yet.",
        ));
    }
    let adres = d
        .get("adres")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| ADRES.to_owned());
    let nazwa = d
        .get("nazwa")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .or_else(|| d.get("model_id").filter(|v| prawdziwa(v)).map(tekst_pythona))
        .unwrap_or_else(|| "model lokalny".to_owned());
    let log_plik = d
        .get("log_plik")
        .filter(|v| prawdziwa(v))
        .map(|v| PathBuf::from(tekst_pythona(v)))
        .unwrap_or_else(|| sciezka_logu_serwera(u, &silnik));
    if let Some(kat) = log_plik.parent() {
        fs::create_dir_all(kat).map_err(|_| {
            BladInstalacji::nowy(
                "start_serwera",
                "Nie udało się utworzyć katalogu dziennika serwera.",
                "Could not create the server log directory.",
            )
        })?;
    }
    let max_tok = if silnik == "mlx" { 16 } else { 1 };
    if let Ok(lista) = sprawdz_http(client.clone(), adres.clone(), String::new(), 1.5).await
        && !lista.is_empty()
    {
        let pierwszy = lista.keys().next().cloned().unwrap_or_default();
        sprawdz_odpowiedz_serwera(client, &adres, &pierwszy, LIMIT_PROBY_ODPOWIEDZI_S, max_tok).await?;
        let model_juz = d
            .get("nazwa")
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .or_else(|| d.get("model_id").filter(|v| prawdziwa(v)).map(tekst_pythona))
            .unwrap_or(pierwszy);
        let mut out = Map::new();
        out.insert("ok".to_owned(), Value::Bool(true));
        out.insert("juz_dzialal".to_owned(), Value::Bool(true));
        out.insert("adres".to_owned(), Value::String(adres));
        out.insert("silnik".to_owned(), Value::String(silnik));
        out.insert("model".to_owned(), Value::String(model_juz));
        return Ok(Value::Object(out));
    }
    let mut argv = argv;
    if silnik != "mlx" && !argv.iter().any(|a| a == "--log-file") {
        argv.push("--log-file".to_owned());
        argv.push(tekst_sciezki(&log_plik));
    }
    let katalog = d
        .get("katalog")
        .filter(|v| prawdziwa(v))
        .map(|v| PathBuf::from(tekst_pythona(v)))
        .or_else(|| binarka.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    let mut stan_u = d.as_object().cloned().unwrap_or_default();
    stan_u.insert(
        "argv".to_owned(),
        Value::Array(argv.iter().map(|s| Value::String(s.clone())).collect()),
    );
    stan_u.insert("log_plik".to_owned(), Value::String(tekst_sciezki(&log_plik)));
    stan_u.insert("wlaczony".to_owned(), Value::Bool(true));
    zapisz_stan_uslugi(u, &Value::Object(stan_u)).map_err(|_| {
        BladInstalacji::nowy(
            "start_serwera",
            "Nie udało się zapisać stanu usługi modelu.",
            "Could not save the model service state.",
        )
    })?;
    let logi = u.stan.join("logs");
    fs::create_dir_all(&logi).map_err(|_| {
        BladInstalacji::nowy(
            "start_serwera",
            "Nie udało się utworzyć katalogu dziennika serwera.",
            "Could not create the server log directory.",
        )
    })?;
    let cel_logu = if silnik == "mlx" {
        log_plik.clone()
    } else if argv.iter().any(|a| a == "--log-file") {
        logi.join("llama-server.err.log")
    } else {
        logi.join("llama-server.log")
    };
    let plik_logu = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&cel_logu)
        .map_err(|e| {
            BladInstalacji::nowy(
                "start_serwera",
                &format!("Nie udało się otworzyć dziennika serwera: {e}"),
                &format!("Could not open the server log: {e}"),
            )
        })?;
    let plik_bledow = plik_logu.try_clone().map_err(|e| {
        BladInstalacji::nowy(
            "start_serwera",
            &format!("Nie udało się otworzyć dziennika serwera: {e}"),
            &format!("Could not open the server log: {e}"),
        )
    })?;
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    cmd.current_dir(&katalog);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::from(plik_logu));
    cmd.stderr(Stdio::from(plik_bledow));
    if silnik == "mlx" {
        let hf = u.cache.join("hf");
        let _ = fs::create_dir_all(hf.join("hub"));
        cmd.env("HF_HOME", &hf);
        cmd.env("HF_HUB_OFFLINE", "1");
        cmd.env("PYTHONUNBUFFERED", "1");
    } else if cfg!(target_os = "linux") {
        let mut ld = katalog.to_string_lossy().into_owned();
        if let Ok(stare) = std::env::var("LD_LIBRARY_PATH")
            && !stare.is_empty()
        {
            ld.push(':');
            ld.push_str(&stare);
        }
        cmd.env("LD_LIBRARY_PATH", ld);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(przenosne::flagi_tla());
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let nazwa_s = if silnik == "mlx" { "mlx_lm" } else { "llama-server" };
    let mut dziecko = cmd.spawn().map_err(|e| {
        BladInstalacji::nowy(
            "start_serwera",
            &format!("Nie udało się uruchomić {nazwa_s}: {e}"),
            &format!("Could not start {nazwa_s}: {e}"),
        )
    })?;
    let deadline = Instant::now() + Duration::from_secs(90);
    let pierwszy_model;
    loop {
        if Instant::now() >= deadline {
            let _ = dziecko.kill();
            let _ = dziecko.wait();
            return Err(BladInstalacji::nowy(
                "serwer_timeout",
                &format!("llama-server nie odpowiedział pod {adres} w 90 s. Model może się jeszcze wczytywać."),
                &format!("llama-server did not respond at {adres} within 90 s. The model may still be loading."),
            ));
        }
        if let Ok(Some(status)) = dziecko.try_wait() {
            let kod = proces::kod(status);
            return Err(BladInstalacji::nowy(
                "serwer_padl",
                &format!("llama-server zamknął się podczas startu (kod {kod}). Sprawdź dziennik llama-server.log."),
                &format!("llama-server exited during startup (code {kod}). Check llama-server.log."),
            ));
        }
        match sprawdz_http(client.clone(), adres.clone(), String::new(), 2.0).await {
            Ok(lista) if !lista.is_empty() => {
                pierwszy_model = lista.keys().next().cloned().unwrap_or_default();
                break;
            }
            _ => {}
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let wynik_prob =
        sprawdz_odpowiedz_serwera(client, &adres, &pierwszy_model, LIMIT_PROBY_ODPOWIEDZI_S, max_tok).await;
    if wynik_prob.is_err() {
        let _ = dziecko.kill();
        let _ = dziecko.wait();
    }
    wynik_prob?;
    let mut out = Map::new();
    out.insert("ok".to_owned(), Value::Bool(true));
    out.insert("juz_dzialal".to_owned(), Value::Bool(false));
    out.insert("adres".to_owned(), Value::String(adres));
    out.insert("silnik".to_owned(), Value::String(silnik));
    out.insert("model".to_owned(), Value::String(nazwa));
    out.insert("usluga".to_owned(), Value::String("proces".to_owned()));
    Ok(Value::Object(out))
}

fn parsuj_gotowe(tekst: &str) -> (String, String, String) {
    let linia = ftekst::linie(tekst)
        .into_iter()
        .rev()
        .find(|l| system::py_strip(l).starts_with("Gotowe: "))
        .map(system::py_strip)
        .unwrap_or("");
    if let Some(reszta) = linia.strip_prefix("Gotowe: ")
        && let Some((model, dalej)) = reszta.split_once(" działa pod ")
    {
        let (adres, usluga) = match dalej.split_once(" (usługa: ") {
            Some((a, u)) => (a.to_owned(), u.trim_end_matches(')').to_owned()),
            None => (dalej.to_owned(), String::new()),
        };
        return (model.to_owned(), adres, usluga);
    }
    (String::new(), String::new(), String::new())
}

fn zainstaluj_w_tle(stan: Arc<Stan>, domyslny: bool, model_id: String, hf: String, kwantyzacja: String) {
    let mut args: Vec<String> = vec!["local-ai".to_owned(), "zainstaluj".to_owned()];
    if !model_id.is_empty() {
        args.push("--model".to_owned());
        args.push(model_id);
    }
    if !hf.is_empty() {
        let hf_arg = if !kwantyzacja.is_empty() && !hf.contains("://") {
            let baza = hf.split_once(':').map(|(b, _)| b).unwrap_or(&hf);
            format!("{baza}:{kwantyzacja}")
        } else {
            hf.clone()
        };
        args.push("--hf".to_owned());
        args.push(hf_arg);
    }
    if domyslny {
        args.push("--domyslny".to_owned());
    }
    let mut cmd = Command::new("jarvo");
    cmd.args(args.iter().map(String::as_str));
    cmd.stdin(Stdio::null());
    let wynik_proc = proces::proba(&mut cmd, Duration::from_secs(3600));
    let (sukces, tekst) = match wynik_proc {
        Ok(Some(out)) => {
            let kod = proces::kod(out.status);
            let stdout = proces::tekst(&out.stdout);
            let stderr = proces::tekst(&out.stderr);
            (kod == 0, if kod == 0 { stdout } else { format!("{stdout}{stderr}") })
        }
        Ok(None) => (false, "Instalacja przekroczyła limit czasu.".to_owned()),
        Err(e) => (false, format!("Nie udało się uruchomić instalatora: {e}")),
    };
    if sukces {
        let (model, adres, usluga) = parsuj_gotowe(&tekst);
        let mut wynik = Map::new();
        wynik.insert("ok".to_owned(), Value::Bool(true));
        wynik.insert("adres".to_owned(), Value::String(adres));
        wynik.insert("model".to_owned(), Value::String(model.clone()));
        wynik.insert("usluga".to_owned(), Value::String(usluga));
        wynik.insert("domyslny".to_owned(), Value::Bool(domyslny));
        if domyslny {
            rutyny_po_mozgu(&stan.home, &stan.jarvo_dir);
            let got = gotowosc_calosc(&stan.home, &stan.jarvo_dir);
            wynik.insert("gotowosc".to_owned(), got);
        }
        {
            let mut cache = stan.serwery_cache.lock().unwrap_or_else(|e| e.into_inner());
            *cache = None;
            let mut rozmiary = stan.rozmiary_cache.lock().unwrap_or_else(|e| e.into_inner());
            *rozmiary = None;
            let mut plan = stan.plan_cache.lock().unwrap_or_else(|e| e.into_inner());
            *plan = None;
        }
        let opis_pl = if model.is_empty() {
            "Gotowe: model lokalny działa.".to_owned()
        } else {
            format!("Gotowe: {model} działa.")
        };
        let opis_en = if model.is_empty() {
            "Ready: local model is running.".to_owned()
        } else {
            format!("Ready: {model} is running.")
        };
        let mut inst = stan.instalacja.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = inst.as_object_mut() {
            m.insert("trwa".to_owned(), Value::Bool(false));
            m.insert("etap".to_owned(), Value::String("gotowe".to_owned()));
            m.insert("procent".to_owned(), Value::from(100));
            m.insert("predkosc_bps".to_owned(), Value::from(0));
            m.insert("eta_s".to_owned(), Value::Null);
            m.insert("opis".to_owned(), Value::String(opis_pl));
            m.insert("opis_en".to_owned(), Value::String(opis_en));
            m.insert("blad".to_owned(), Value::String(String::new()));
            m.insert("blad_en".to_owned(), Value::String(String::new()));
            m.insert("kod_bledu".to_owned(), Value::String(String::new()));
            m.insert("wynik".to_owned(), Value::Object(wynik));
        }
    } else {
        let linia = ftekst::linie(&tekst)
            .into_iter()
            .rev()
            .find(|l| !system::py_strip(l).is_empty())
            .map(|l| system::py_strip(l).to_owned())
            .unwrap_or_default();
        let mut inst = stan.instalacja.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = inst.as_object_mut() {
            m.insert("trwa".to_owned(), Value::Bool(false));
            m.insert("etap".to_owned(), Value::String("blad".to_owned()));
            m.insert("predkosc_bps".to_owned(), Value::from(0));
            m.insert("eta_s".to_owned(), Value::Null);
            m.insert("blad".to_owned(), Value::String(linia.clone()));
            m.insert("blad_en".to_owned(), Value::String(linia));
            m.insert("kod_bledu".to_owned(), Value::String("blad_instalacji".to_owned()));
        }
    }
}

struct LokalnyBody {
    adres: String,
    klucz: String,
    domyslny: bool,
}

struct LokalnyInstalujBody {
    domyslny: bool,
    model: String,
    hf: String,
    kwantyzacja: String,
}

fn waliduj_lokalny(v: &Value) -> Result<LokalnyBody, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(obj) = v.as_object() else {
        return Err(String::new());
    };
    let adres = match obj.get("adres") {
        Some(Value::String(s)) => {
            let dl = s.chars().count();
            if !(1..=300).contains(&dl) {
                return Err("adres".to_owned());
            }
            s.clone()
        }
        _ => return Err("adres".to_owned()),
    };
    let klucz = match obj.get("klucz") {
        None => String::new(),
        Some(Value::String(s)) => {
            if s.chars().count() > 400 {
                return Err("klucz".to_owned());
            }
            s.clone()
        }
        _ => return Err("klucz".to_owned()),
    };
    let domyslny = match obj.get("domyslny") {
        None => false,
        Some(v) => bool_pydantic(v).ok_or_else(|| "domyslny".to_owned())?,
    };
    Ok(LokalnyBody { adres, klucz, domyslny })
}

fn waliduj_instaluj(v: &Value) -> Result<LokalnyInstalujBody, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(obj) = v.as_object() else {
        return Err(String::new());
    };
    let domyslny = match obj.get("domyslny") {
        None => false,
        Some(v) => bool_pydantic(v).ok_or_else(|| "domyslny".to_owned())?,
    };
    let model = match obj.get("model") {
        None => String::new(),
        Some(Value::String(s)) => {
            if s.chars().count() > 80 {
                return Err("model".to_owned());
            }
            s.clone()
        }
        _ => return Err("model".to_owned()),
    };
    let hf = match obj.get("hf") {
        None => String::new(),
        Some(Value::String(s)) => {
            if s.chars().count() > 300 {
                return Err("hf".to_owned());
            }
            s.clone()
        }
        _ => return Err("hf".to_owned()),
    };
    let kwantyzacja = match obj.get("kwantyzacja") {
        None => String::new(),
        Some(Value::String(s)) => {
            if s.chars().count() > 120 {
                return Err("kwantyzacja".to_owned());
            }
            s.clone()
        }
        _ => return Err("kwantyzacja".to_owned()),
    };
    Ok(LokalnyInstalujBody {
        domyslny,
        model,
        hf,
        kwantyzacja,
    })
}

fn waliduj_puste(v: &Value) -> Result<(), String> {
    if v.is_object() && !czy_niefinit(v) {
        Ok(())
    } else {
        Err(String::new())
    }
}

fn czy_niefinit(v: &Value) -> bool {
    v.as_object()
        .is_some_and(|m| m.len() == 1 && m.get("__jarvo_niefinit").is_some_and(|x| x.as_bool() == Some(true)))
}

fn parsuj_json_cialo(bajty: &[u8]) -> Option<Value> {
    if bajty.is_empty() {
        return Some(Value::Object(Map::new()));
    }
    if let Ok(v) = serde_json::from_slice::<Value>(bajty) {
        return Some(v);
    }
    let tekst = std::str::from_utf8(bajty).ok()?;
    let mut out = String::with_capacity(tekst.len());
    let b = tekst.as_bytes();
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
            let przed_ok = i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'\n' | b'\r' | b'[' | b'{' | b',' | b':');
            let koniec = i + token.len();
            let po_ok =
                koniec >= b.len() || matches!(b[koniec], b' ' | b'\t' | b'\n' | b'\r' | b']' | b'}' | b',' | b':');
            if przed_ok && po_ok {
                out.push_str("{\"__jarvo_niefinit\":true}");
                i = koniec;
                continue;
            }
        }
        out.push(c);
        i += c.len_utf8();
    }
    serde_json::from_str::<Value>(&out).ok()
}

fn blad_415() -> Response {
    crate::blad(415, "zly_typ", "Treść musi być w JSON.", "The body must be JSON.")
}

fn blad_413() -> Response {
    crate::blad(
        413,
        "za_duze",
        "Za duża wiadomość: wyślij mniejsze albo mniej obrazów.",
        "The message is too large: send smaller or fewer images.",
    )
}

fn blad_pole(pole: &str) -> Response {
    let (pl, en) = if pole.is_empty() {
        ("treść", "body")
    } else {
        (pole, pole)
    };
    let mut wewnatrz = Map::new();
    wewnatrz.insert("kod".to_owned(), Value::String("zle_dane".to_owned()));
    wewnatrz.insert(
        "komunikat".to_owned(),
        Value::String(format!("Niepoprawne dane ({pl}).")),
    );
    wewnatrz.insert(
        "komunikat_en".to_owned(),
        Value::String(format!("Invalid data ({en}).")),
    );
    wewnatrz.insert("pole".to_owned(), Value::String(pole.to_owned()));
    let mut mapa = Map::new();
    mapa.insert("blad".to_owned(), Value::Object(wewnatrz));
    crate::odpowiedz_json(422, &Value::Object(mapa))
}

async fn czytaj_cialo<T>(req: Request, maks: usize, waliduj: fn(&Value) -> Result<T, String>) -> Result<T, Response> {
    let (czesci, body) = req.into_parts();
    let typ = czesci
        .headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let typ = typ.split(';').next().unwrap_or("").trim().to_lowercase();
    if typ != "application/json" {
        return Err(blad_415());
    }
    let dlugosc = czesci
        .headers
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .map(|s| parsuj::<i128>(s).unwrap_or(0))
        .unwrap_or(0);
    if dlugosc > maks as i128 {
        return Err(blad_413());
    }
    let bajty = match to_bytes(body, maks).await {
        Ok(b) => b,
        Err(_) => return Err(blad_413()),
    };
    let Some(wartosc) = parsuj_json_cialo(&bajty) else {
        return Err(blad_pole(""));
    };
    waliduj(&wartosc).map_err(|pole| blad_pole(&pole))
}

fn odpowiedz_bledu_akcji(blad: BladAkcji, hf: bool) -> Response {
    match blad {
        BladAkcji::Lokalny(e) => {
            let status = if e.kod == "brak_instalacji" { 503 } else { 422 };
            crate::blad(status, e.kod, &e.pl, &e.en)
        }
        BladAkcji::Instalacji(e) => {
            let status = if hf && e.kod == "hf_blad_polaczenia" { 503 } else { 422 };
            crate::blad(status, &e.kod, &e.pl, &e.en)
        }
        BladAkcji::Wewnetrzny => (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response(),
    }
}

fn parametry_zapytania(query: Option<&str>) -> Vec<(String, String)> {
    match query {
        Some(q) => form_urlencoded::parse(q.as_bytes())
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

fn plan_brak_instalacji() -> Value {
    let mut m = Map::new();
    m.insert("mozliwy".to_owned(), Value::Bool(false));
    m.insert("dostepne".to_owned(), Value::Bool(false));
    m.insert("sprzet".to_owned(), Value::Null);
    m.insert("model".to_owned(), Value::Null);
    m.insert("pobranie_bajty".to_owned(), Value::from(0));
    m.insert("pobranie_tekst".to_owned(), Value::String(String::new()));
    m.insert("pobranie_tekst_en".to_owned(), Value::String(String::new()));
    m.insert("zdanie".to_owned(), Value::String(BLEDY_BRAK_INSTALACJI_PL.to_owned()));
    m.insert(
        "zdanie_en".to_owned(),
        Value::String(BLEDY_BRAK_INSTALACJI_EN.to_owned()),
    );
    m.insert("powod".to_owned(), Value::String(BLEDY_BRAK_INSTALACJI_PL.to_owned()));
    m.insert(
        "powod_en".to_owned(),
        Value::String(BLEDY_BRAK_INSTALACJI_EN.to_owned()),
    );
    m.insert("zainstalowany".to_owned(), Value::Bool(false));
    Value::Object(m)
}

fn plan_z_bledu(typ: &str) -> Value {
    let pl = format!("Nie sprawdziłem sprzętu ({typ}).");
    let en = format!("Could not inspect hardware ({typ}).");
    let mut m = Map::new();
    m.insert("mozliwy".to_owned(), Value::Bool(false));
    m.insert("dostepne".to_owned(), Value::Bool(false));
    m.insert("sprzet".to_owned(), Value::Null);
    m.insert("model".to_owned(), Value::Null);
    m.insert("pobranie_bajty".to_owned(), Value::from(0));
    m.insert("pobranie_tekst".to_owned(), Value::String(String::new()));
    m.insert("pobranie_tekst_en".to_owned(), Value::String(String::new()));
    m.insert("zdanie".to_owned(), Value::String(pl.clone()));
    m.insert("zdanie_en".to_owned(), Value::String(en.clone()));
    m.insert("powod".to_owned(), Value::String(pl));
    m.insert("powod_en".to_owned(), Value::String(en));
    m.insert("zainstalowany".to_owned(), Value::Bool(false));
    Value::Object(m)
}

fn plan_do_bufora(p: &Value) -> Value {
    let mut m = Map::new();
    m.insert(
        "mozliwy".to_owned(),
        Value::Bool(p.get("mozliwy").is_some_and(prawdziwa)),
    );
    m.insert("dostepne".to_owned(), Value::Bool(true));
    m.insert("sprzet".to_owned(), p.get("sprzet").cloned().unwrap_or(Value::Null));
    m.insert(
        "backend".to_owned(),
        Value::String(
            p.get("backend")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default(),
        ),
    );
    m.insert("model".to_owned(), p.get("model").cloned().unwrap_or(Value::Null));
    m.insert(
        "pobranie_bajty".to_owned(),
        Value::from(p.get("pobranie_bajty").and_then(int_pythona).unwrap_or(0)),
    );
    m.insert(
        "pobranie_tekst".to_owned(),
        Value::String(
            p.get("pobranie_tekst")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default(),
        ),
    );
    m.insert(
        "pobranie_tekst_en".to_owned(),
        Value::String(
            p.get("pobranie_tekst_en")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default(),
        ),
    );
    for klucz in ["zdanie", "zdanie_en", "powod", "powod_en"] {
        m.insert(
            klucz.to_owned(),
            Value::String(
                p.get(klucz)
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_default(),
            ),
        );
    }
    m.insert(
        "port".to_owned(),
        Value::from(
            p.get("port")
                .and_then(int_pythona)
                .filter(|n| *n != 0)
                .unwrap_or(PORT as i64),
        ),
    );
    m.insert(
        "adres".to_owned(),
        Value::String(
            p.get("adres")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_else(|| ADRES.to_owned()),
        ),
    );
    m.insert(
        "zainstalowany".to_owned(),
        Value::Bool(p.get("zainstalowany").is_some_and(prawdziwa)),
    );
    Value::Object(m)
}

async fn lokalne_stan(State(stan): State<Arc<Stan>>, headers: HeaderMap) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(&headers) {
        return odmowa;
    }
    let stan2 = stan.clone();
    let d = tokio::task::spawn_blocking(move || ustawienie(&stan2))
        .await
        .unwrap_or_else(|_| Value::Object(Map::new()));
    let lista = serwery(&stan, false).await;
    let mut m = Map::new();
    m.insert("serwery".to_owned(), Value::Array(lista));
    m.insert("dostepne".to_owned(), Value::Bool(stan.dostepne));
    m.insert("podlaczony".to_owned(), Value::String(podlaczony_z_ustawienia(&d)));
    crate::odpowiedz_json(200, &Value::Object(m))
}

async fn lokalne_podlacz(State(stan): State<Arc<Stan>>, req: Request) -> Response {
    let body = match czytaj_cialo(req, 2048, waliduj_lokalny).await {
        Ok(b) => b,
        Err(odp) => return odp,
    };
    let _zamek = stan.podlacz_zamek.lock().await;
    match podlacz(stan.clone(), body.adres, body.klucz, body.domyslny).await {
        Ok(v) => crate::odpowiedz_json(200, &v),
        Err(b) => odpowiedz_bledu_akcji(b, false),
    }
}

async fn lokalne_plan(State(stan): State<Arc<Stan>>, headers: HeaderMap, RawQuery(query): RawQuery) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(&headers) {
        return odmowa;
    }
    let pary = parametry_zapytania(query.as_deref());
    let odswiez = matches!(parametr(&pary, "odswiez"), Some("1" | "true" | "tak"));
    let inst_stan = {
        let g = stan.instalacja.lock().unwrap_or_else(|e| e.into_inner());
        g.clone()
    };
    let teraz = Instant::now();
    let bufor = {
        let cache = stan.plan_cache.lock().unwrap_or_else(|e| e.into_inner());
        if !odswiez
            && let Some((kiedy, wartosc)) = cache.as_ref()
            && kiedy.elapsed().as_secs_f64() < 60.0
        {
            Some(wartosc.clone())
        } else {
            None
        }
    };
    let bufor = match bufor {
        Some(v) => v,
        None => {
            let wartosc = if !stan.dostepne {
                plan_brak_instalacji()
            } else {
                let app = stan.app.clone().unwrap_or_default();
                let u = uklad_instalacji();
                match tokio::task::spawn_blocking(move || plan_instalacji(&app, None, "", u.as_ref())).await {
                    Ok(Ok(p)) => plan_do_bufora(&p),
                    Ok(Err(typ)) => plan_z_bledu(&typ),
                    Err(_) => plan_z_bledu("RuntimeError"),
                }
            };
            let mut cache = stan.plan_cache.lock().unwrap_or_else(|e| e.into_inner());
            *cache = Some((teraz, wartosc.clone()));
            wartosc
        }
    };
    let trwa = inst_stan.get("trwa").is_some_and(prawdziwa);
    let lista_serwerow = if trwa { Vec::new() } else { serwery(&stan, false).await };
    let ust = if trwa {
        Value::Object(Map::new())
    } else {
        let stan2 = stan.clone();
        tokio::task::spawn_blocking(move || ustawienie(&stan2))
            .await
            .unwrap_or_else(|_| Value::Object(Map::new()))
    };
    let mut wynik = match bufor {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    wynik.insert("dziala".to_owned(), Value::Bool(!lista_serwerow.is_empty()));
    wynik.insert("serwery".to_owned(), Value::Array(lista_serwerow));
    wynik.insert("podlaczony".to_owned(), Value::String(podlaczony_z_ustawienia(&ust)));
    wynik.insert("instalacja".to_owned(), inst_stan);
    crate::odpowiedz_json(200, &Value::Object(wynik))
}

async fn lokalne_hf(State(stan): State<Arc<Stan>>, headers: HeaderMap, RawQuery(query): RawQuery) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(&headers) {
        return odmowa;
    }
    let pary = parametry_zapytania(query.as_deref());
    let link = system::py_strip(parametr(&pary, "link").unwrap_or(""));
    if link.is_empty() || link.chars().count() > 300 {
        return crate::blad(
            422,
            "zly_link_hf",
            "Wklej link do modelu na Hugging Face (np. Qwen/Qwen3-8B-GGUF).",
            "Paste a Hugging Face model link (e.g. Qwen/Qwen3-8B-GGUF).",
        );
    }
    if !stan.dostepne {
        return crate::blad(
            503,
            "brak_instalacji",
            BLEDY_BRAK_INSTALACJI_PL,
            BLEDY_BRAK_INSTALACJI_EN,
        );
    }
    let spec = match parsuj_link_hf(link) {
        Ok(s) => s,
        Err(e) => {
            let status = if e.kod == "hf_blad_polaczenia" { 503 } else { 422 };
            return crate::blad(status, &e.kod, &e.pl, &e.en);
        }
    };
    let sprzet = match tokio::task::spawn_blocking(wykryj_sprzet).await {
        Ok(s) => s,
        Err(_) => {
            return crate::blad(
                503,
                "hf_blad_polaczenia",
                "Nie udało się sprawdzić linku Hugging Face.",
                "Could not check the Hugging Face link.",
            );
        }
    };
    match sprawdz_hf_async(&stan.http, &spec, sprzet).await {
        Ok(v) => crate::odpowiedz_json(200, &v),
        Err(e) => {
            let status = if e.kod == "hf_blad_polaczenia" { 503 } else { 422 };
            crate::blad(status, &e.kod, &e.pl, &e.en)
        }
    }
}

async fn lokalne_zainstaluj(State(stan): State<Arc<Stan>>, req: Request) -> Response {
    let body = match czytaj_cialo(req, 1024, waliduj_instaluj).await {
        Ok(b) => b,
        Err(odp) => return odp,
    };
    if !stan.dostepne {
        return crate::blad(
            503,
            "brak_instalacji",
            BLEDY_BRAK_INSTALACJI_PL,
            BLEDY_BRAK_INSTALACJI_EN,
        );
    }
    let model_id = system::py_strip(&body.model).to_owned();
    let hf = system::py_strip(&body.hf).to_owned();
    let kwantyzacja = system::py_strip(&body.kwantyzacja).to_owned();
    if !hf.is_empty()
        && let Err(e) = parsuj_link_hf(&hf)
    {
        return crate::blad(422, &e.kod, &e.pl, &e.en);
    }
    let stan_pocz = {
        let mut inst = stan.instalacja.lock().unwrap_or_else(|e| e.into_inner());
        if inst.get("trwa").is_some_and(prawdziwa) {
            return crate::odpowiedz_json(200, &serde_json::json!({"instalacja": (*inst).clone()}));
        }
        let mut nowy = Map::new();
        nowy.insert("trwa".to_owned(), Value::Bool(true));
        nowy.insert("etap".to_owned(), Value::String("start".to_owned()));
        nowy.insert("opis".to_owned(), Value::String("Przygotowuję instalację…".to_owned()));
        nowy.insert(
            "opis_en".to_owned(),
            Value::String("Preparing installation…".to_owned()),
        );
        nowy.insert("procent".to_owned(), Value::from(0));
        nowy.insert("pobrano".to_owned(), Value::from(0));
        nowy.insert("razem".to_owned(), Value::from(0));
        nowy.insert("predkosc_bps".to_owned(), Value::from(0));
        nowy.insert("eta_s".to_owned(), Value::Null);
        nowy.insert("blad".to_owned(), Value::String(String::new()));
        nowy.insert("blad_en".to_owned(), Value::String(String::new()));
        nowy.insert("kod_bledu".to_owned(), Value::String(String::new()));
        nowy.insert("wynik".to_owned(), Value::Null);
        let wartosc = Value::Object(nowy);
        *inst = wartosc.clone();
        wartosc
    };
    let stan2 = stan.clone();
    let domyslny = body.domyslny;
    drop(tokio::task::spawn_blocking(move || {
        zainstaluj_w_tle(stan2, domyslny, model_id, hf, kwantyzacja);
    }));
    crate::odpowiedz_json(200, &serde_json::json!({"instalacja": stan_pocz}))
}

async fn lokalne_uruchom(State(stan): State<Arc<Stan>>, req: Request) -> Response {
    if let Err(odp) = czytaj_cialo(req, 256, waliduj_puste).await {
        return odp;
    }
    let _zamek = stan.podlacz_zamek.lock().await;
    if !stan.dostepne {
        return crate::blad(
            503,
            "brak_instalacji",
            BLEDY_BRAK_INSTALACJI_PL,
            BLEDY_BRAK_INSTALACJI_EN,
        );
    }
    let Some(u) = uklad_instalacji() else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response();
    };
    match uruchom_zainstalowany(&stan.http, &u).await {
        Ok(v) => {
            let mut cache = stan.serwery_cache.lock().unwrap_or_else(|e| e.into_inner());
            *cache = None;
            let mut rozmiary = stan.rozmiary_cache.lock().unwrap_or_else(|e| e.into_inner());
            *rozmiary = None;
            let mut plan = stan.plan_cache.lock().unwrap_or_else(|e| e.into_inner());
            *plan = None;
            crate::odpowiedz_json(200, &v)
        }
        Err(e) => crate::blad(422, &e.kod, &e.pl, &e.en),
    }
}

pub(crate) fn router(home: PathBuf, hub: crate::strumien::Hub) -> (axum::Router, Lokalne) {
    let stan = Arc::new(Stan::nowy(home, hub));
    let lokalne = Lokalne { stan: stan.clone() };
    let router = Router::new()
        .route("/app/lokalne", get(lokalne_stan).post(lokalne_podlacz))
        .route("/app/lokalne/plan", get(lokalne_plan))
        .route("/app/lokalne/hf", get(lokalne_hf))
        .route("/app/lokalne/zainstaluj", post(lokalne_zainstaluj))
        .route("/app/lokalne/uruchom", post(lokalne_uruchom))
        .with_state(stan);
    (router, lokalne)
}
