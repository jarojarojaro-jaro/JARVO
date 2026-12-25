//! Modele na tym komputerze w panelu Jarva (hq/plugin/lokalne.py + trasy z trasy_aplikacji.py):
//! `GET/POST /app/lokalne`, `GET /app/lokalne/plan`, `GET /app/lokalne/hf`, `POST /app/lokalne/zainstaluj`
//! i `POST /app/lokalne/uruchom`. Ścieżki bez prefiksu wtyczki; rodzic dokłada prefiks, klucz panelu i globalny
//! CSRF zapisu. `home` to korzeń danych Hermesa (`HERMES_HOME`), katalog Jarva z `JARVO_DATA_DIR` albo `home/jarvo`.
//! Wykrywanie serwerów i podpięcie działają bez Pythona; instalacja modelu idzie przez `jarvo local-ai zainstaluj`
//! tej samej wersji, start i samonaprawa serwera przez `jarvo-local-ai`, a plan i Hugging Face mają własną logikę. `router` zwraca też uchwyt
//! `Lokalne` (Clone) z metodami serwerów, rozmiarów, trybu lekkiego i metryk; ten sam stan widzi `komendy.rs`.

use crate::aplikacja::{
    _czysty, OAUTH_ZNANI, config_yaml, klucze_dostawcy, parametr, yaml_get, yaml_prawdziwa, zdrowie_bramy,
    zmienna_obecna,
};
use jarvo_fundament::wspolne::GGUF_POLA;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, TcpStream, ToSocketAddrs};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use axum::Router;
use axum::body::to_bytes;
use axum::extract::{RawQuery, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, wczytaj_json, zaokraglij};
use jarvo_fundament::otoczenie::Proces;
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezki::{self, Uklad};
use jarvo_fundament::system;
use jarvo_fundament::tekst as ftekst;
use jarvo_fundament::wzor_py::wzor_py;
use jarvo_install_fleet::envfile::klucz_local_ai;
use jarvo_logika_instalacji::lokalny_instalator::{BladL, parsuj_link_hf};
use jarvo_logika_instalacji::telefon::karty_w_toku;
use jarvo_logika_panelu::hq_hq_core;
use regex::Regex;
use serde_json::{Map, Value};
use serde_yaml::Value as Yaml;
use url::form_urlencoded;

mod samonaprawa;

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
pub(crate) const PROFIL_LEKKI: &str = "jarvo-lekki";
const WTYCZKA_STYLU: &str = "jarvo-styl";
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
    podlacz_zamek: Arc<tokio::sync::Mutex<()>>,
    naprawa_trwa: Mutex<bool>,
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
                if crate::jarvo_bin::jest_katalog_jarva(&p) {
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
            podlacz_zamek: Arc::default(),
            naprawa_trwa: Mutex::new(false),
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
        let klucz = klucz_local_ai(&self.ustawienie(), &self.stan.home, adres);
        sprawdz_http(self.stan.http.clone(), adres.to_owned(), klucz, czas)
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
        let klucz = klucz_local_ai(&d, &self.stan.home, &adres);
        sprawdz_http(self.stan.http.clone(), adres, klucz, 1.5)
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
            let cache = self.stan.rozmiary_cache.lock().unwrap_or_else(|e| e.into_inner());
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
            let klucz = klucz_local_ai(&d, &self.stan.home, &adres);
            rozmiary(&self.stan.http, &adres, &klucz, 1.5, Some(&stan))
                .await
                .unwrap_or_default()
        };
        {
            let mut cache = self.stan.rozmiary_cache.lock().unwrap_or_else(|e| e.into_inner());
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
        let klucz = klucz_local_ai(&d, &self.stan.home, &adres);
        let mut naglowki: Vec<(&str, String)> = Vec::new();
        if !klucz.is_empty() {
            naglowki.push(("Authorization", format!("Bearer {klucz}")));
        }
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

    pub(crate) async fn zapewnij_lekki(&self) -> bool {
        if !self.stan.dostepne {
            return false;
        }
        let Some(u) = uklad_instalacji() else {
            return false;
        };
        tokio::task::spawn_blocking(move || {
            let d = wczytaj_json(&u.stan.join(PLIK_LOCAL_AI));
            let lista = Map::new();
            lekki_profil_zapewnij(&u, &d, &lista).unwrap_or(false)
        })
        .await
        .unwrap_or(false)
    }

    pub(crate) fn samonapraw_w_tle(&self, powod: &str) -> bool {
        samonaprawa::samonapraw_w_tle(&self.stan, powod)
    }

    pub(crate) fn przerwij_czytanie_w_tle(&self) {
        samonaprawa::przerwij_czytanie_w_tle(&self.stan);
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
    match crate::teraz().duration_since(UNIX_EPOCH) {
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

struct UrlPy {
    scheme: String,
    netloc: String,
    path: String,
    query: String,
    fragment: String,
    hostname: Option<String>,
    auth: bool,
}

fn port_poprawny(p: &str) -> bool {
    p.is_empty() || p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok()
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
    let (host, port) = match hostport.strip_prefix('[') {
        Some(bez) => {
            let (host, reszta) = bez.split_once(']').ok_or(())?;
            let port = if reszta.is_empty() {
                ""
            } else {
                reszta.strip_prefix(':').ok_or(())?
            };
            (host, port)
        }
        None => hostport.rsplit_once(':').unwrap_or((hostport, "")),
    };
    if !port_poprawny(port) || !hostport.starts_with('[') && host.contains(':') {
        return Err(());
    }
    let hostname = (!host.is_empty()).then(|| host.to_ascii_lowercase());
    Ok(UrlPy {
        scheme,
        netloc,
        path,
        query,
        fragment,
        hostname,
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
    static MOE_NAZWA: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(\d+(?:[.,]\d+)?)\s*b[-_ ]+a(\d+(?:[.,]\d+)?)\s*b").expect("wzór MoE"));
    static MOE_AKTYWNE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)a(\d+(?:[.,]\d+)?)\s*b").expect("wzór aktywnych"));
    static MOE_RAZY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(\d+)\s*x\s*(\d+(?:[.,]\d+)?)\s*b").expect("wzór 8x7B"));
    static MYSLNIK_B: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(\d+)-(\d+)\s*b").expect("wzór myślnika"));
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
        && let Some(v) = caps.get(1).and_then(|m| liczba_mld(m.as_str()))
        && v >= 50.0
    {
        cal = Some(zaokr(v / 1000.0, 3));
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
    int_z_map(txt, klucz).or_else(|| int_z_map(cfg, klucz)).unwrap_or(0)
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
    let txt = cfg.get("text_config").and_then(Value::as_object).unwrap_or(cfg);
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
                Ok(i64::try_from(v).map(WartoscGguf::Int).unwrap_or(WartoscGguf::Inne))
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
        4..=6 => Some(4),
        10..=12 => Some(8),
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
        static ARCH_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[\w.-]{1,40}\z").expect("wzór architektury"));
        for _ in 0..ile.min(10_000) {
            let klucz = r.napis()?;
            let typ = r.u32()?;
            let w = r.wartosc(typ, 0)?;
            match (&klucz, &w) {
                (k, WartoscGguf::Str(s)) if k.as_str() == "general.architecture" && ARCH_RE.is_match(s) => {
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
            let pole = GGUF_POLA
                .iter()
                .find_map(|(k, pole)| if klucz_w_polu(&klucz, k) { Some(*pole) } else { None });
            let Some(pole) = pole else {
                continue;
            };
            let wartosc = match w {
                WartoscGguf::Int(v) if v > 0 => Some(v),
                WartoscGguf::Lista(lista) => lista.into_iter().flatten().filter(|v| *v > 0).max(),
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
    !klucz.starts_with("tokenizer.") && !klucz.starts_with("general.") && klucz.ends_with(&format!(".{pole}"))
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
        if i > 0 && (s.len() - i).is_multiple_of(3) {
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
                format!("model {}, {} aktywnych", fmt_mld(p, true), fmt_mld(a, true))
            } else {
                format!("{} model, {} active", fmt_mld(p, false), fmt_mld(a, false))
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

fn tryb_dla_z_info(model: &str, dostawca: &str, wybor: &str, info: Option<&Map<String, Value>>) -> Value {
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
    let okno_ur = inf.get("okno_uruchomione").and_then(|v| int_dodatni_json(Some(v)));
    let okno_tr = inf.get("okno_treningowe").and_then(|v| int_dodatni_json(Some(v)));
    let okno = okno_ur.or(okno_tr);
    let efektywne = akt.or(param);
    let prefill = prefill_z_info(inf.get("prefill_ts"));
    let rozm_pl = etykieta_rozmiaru(param, akt, szac, true);
    let rozm_en = etykieta_rozmiaru(param, akt, szac, false);
    let mut nieznany = false;
    let (auto_tryb, auto_kod, auto_pl, auto_en) = if dost != DOSTAWCA {
        ("pelny", "chmura", "Pełny Jarvo".to_owned(), "Full Jarvo".to_owned())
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
            format!("Tryb lekki: okno {} tokenów (poniżej 64 000)", fmt_okno(o, true)),
            format!("Light mode: window {} tokens (below 64,000)", fmt_okno(o, false)),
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
    out.insert(
        "parametry_mld".to_owned(),
        param.map(Value::from).unwrap_or(Value::Null),
    );
    out.insert(
        "aktywne_mld".to_owned(),
        akt.or(param).map(Value::from).unwrap_or(Value::Null),
    );
    out.insert("okno".to_owned(), okno.map(Value::from).unwrap_or(Value::Null));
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
    out.insert("prefill_ts".to_owned(), prefill.map(Value::from).unwrap_or(Value::Null));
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
            if let Some(pos) = argv[..argv.len() - 1].iter().position(|x| x.as_str() == Some(flaga)) {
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
    let sciezka_stanu = stan_obiekt.map(sciezka_modelu_ze_stanu).unwrap_or_default();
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
        let pasuje_stan =
            ma_stan && (mid == &alias_stanu || mid == &sciezka_stanu || (ile == 1 && !sciezka_stanu.is_empty()));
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
            let nazwa = sciezka_stanu.rsplit(['/', '\\']).next().unwrap_or("");
            let (c, a) = parsuj_parametry_z_nazwy(nazwa);
            naz_cal = c;
            naz_akt = a;
        }
        if param.is_none() && naz_cal.is_some() {
            param = naz_cal;
            akt = naz_akt;
            zrodlo = "szacunek".to_owned();
            szacunek = true;
        } else if param.is_some() && akt == param && naz_akt.is_some() && naz_cal.is_some() && naz_akt < naz_cal {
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
    let ust = ustawienie(stan);
    let porty = tokio::task::spawn_blocking(move || porty_skanowania(dostepne))
        .await
        .unwrap_or_else(|_| porty_skanowania(false));
    let mut zadania = Vec::with_capacity(porty.len());
    for (port, nazwa) in porty {
        let client = stan.http.clone();
        let adres = format!("http://127.0.0.1:{port}/v1");
        let klucz = klucz_local_ai(&ust, &stan.home, &adres);
        zadania.push(tokio::spawn(async move {
            let lista = sprawdz_http(client, adres.clone(), klucz, CZAS_WYKRYCIA_S).await.ok()?;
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

/// Układ instalacji, do której należy ten panel. `None` przy panelu uruchomionym ręcznie, bez `JARVO_ROOT` i
/// `JARVO_REPO` (jak `Stan::dostepne`): domyślny katalog może wtedy należeć do innego, żywego Jarva.
pub(crate) fn uklad_panelu() -> Option<Uklad> {
    app_repo()?;
    uklad_instalacji()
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
        } else if !jarvo_fundament::sciezki::WINDOWS {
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

type WynikWlaczenia = Result<(Vec<String>, Vec<String>, (String, String)), ()>;

pub(crate) fn wlacz_local_ai(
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
    jarvo_install_fleet::envfile::share_keys(home, &HashSet::new())
        .map(|_| ())
        .map_err(|_| ())
}

async fn podlacz(stan: Arc<Stan>, adres: String, klucz: String, domyslny: bool) -> Result<Value, BladAkcji> {
    let adres = tokio::task::spawn_blocking(move || adres_serwera(&adres))
        .await
        .map_err(|_| BladAkcji::Wewnetrzny)?
        .map_err(BladAkcji::Lokalny)?;
    let klucz = match system::py_strip(&klucz) {
        "" => klucz_local_ai(&ustawienie(&stan), &stan.home, &adres),
        podany => podany.to_owned(),
    };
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
    let ma_nadzorce = klucz.is_file() && (gniazdo.exists() || jarvo_fundament::sciezki::WINDOWS);
    if ma_nadzorce {
        let mut cmd = crate::jarvo_bin::polecenie();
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
        Err(e) => return ("nie_sprawdze".to_owned(), e.to_string()),
    };
    if !karty.is_empty() {
        let opis = karty
            .iter()
            .take(3)
            .map(|k| {
                let pole = |p: &str| k[p].as_str().unwrap_or_default();
                let wykonawca = if pole("wykonawca").is_empty() {
                    "?"
                } else {
                    pole("wykonawca")
                };
                format!("„{}” ({wykonawca})", pole("tytul"))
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

fn wlasciciel_sciezka(sciezka: &Path) -> Value {
    static FIRMA_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(r"\s*(?:→|->|\||;)\s*")).unwrap());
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
                jarvo_fundament::json::repr_float(f)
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
    if crate::jarvo_bin::jest_katalog_jarva(&p) {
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
    let mut cmd = crate::jarvo_bin::polecenie();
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
        "SELECT count(*) FROM (SELECT 1 FROM watki w WHERE w.rodzaj != 'test' AND w.czat = 0 AND substr(w.id, 1, 3) != 'wp_' \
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
    let api_base = crate::brama::adres_api(home);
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

fn typ_bledu_rdzenia(blad: &jarvo_fundament::Blad) -> String {
    match blad {
        jarvo_fundament::Blad::System { zrodlo, .. } => match zrodlo.kind() {
            std::io::ErrorKind::NotFound => "FileNotFoundError".to_owned(),
            std::io::ErrorKind::PermissionDenied => "PermissionError".to_owned(),
            _ => "OSError".to_owned(),
        },
        jarvo_fundament::Blad::Komunikat { rodzaj, .. } => match rodzaj {
            jarvo_fundament::Rodzaj::BrakNarzedzia => "BrakNarzedzia".to_owned(),
            jarvo_fundament::Rodzaj::BrakKlucza => "KeyError".to_owned(),
            jarvo_fundament::Rodzaj::ZlaWartosc => "ValueError".to_owned(),
            jarvo_fundament::Rodzaj::ZlyTyp => "TypeError".to_owned(),
            jarvo_fundament::Rodzaj::BrakAtrybutu => "AttributeError".to_owned(),
            _ => "RuntimeError".to_owned(),
        },
        jarvo_fundament::Blad::Utf8 { .. } => "UnicodeDecodeError".to_owned(),
        jarvo_fundament::Blad::Json { .. } => "JSONDecodeError".to_owned(),
    }
}

/// Błąd wspólnej logiki modeli jako błąd trasy.
fn blad_logiki(e: BladL) -> BladInstalacji {
    match e {
        BladL::Instalacji(b) => BladInstalacji::nowy(&b.kod, &b.pl, &b.en),
        BladL::Rdzen(b) => BladInstalacji::nowy(
            "start_serwera",
            &format!("Model lokalny: {b}"),
            "The local model server failed.",
        ),
        BladL::Zewnetrzny(t) => BladInstalacji::nowy("start_serwera", &t, "The local model server failed."),
        BladL::Przerwane => BladInstalacji::nowy("start_serwera", "Przerwano.", "Interrupted."),
    }
}

fn plan_instalacji(app: &Path, u: &Uklad) -> Result<Value, String> {
    jarvo_local_ai::plan_instalacji(u, app).map_err(|e| match e {
        BladL::Rdzen(b) => typ_bledu_rdzenia(&b),
        BladL::Instalacji(_) => "BladInstalacjiLokalnej".to_owned(),
        BladL::Zewnetrzny(_) | BladL::Przerwane => "RuntimeError".to_owned(),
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

/// Prędkość pobierania z kolejnych zgłoszeń postępu, wygładzona, żeby czas do końca nie skakał.
struct Tempo {
    od: Instant,
    pobrano: i64,
    bps: f64,
}

impl Tempo {
    /// Stan instalacji (`GET /app/lokalne/plan`, pole `instalacja`) po zgłoszeniu `dane` z instalatora. Etap „gotowe”
    /// wpisuje dopiero koniec `zainstaluj_w_tle`, razem z wynikiem: po zgłoszeniu instalatora włączają się jeszcze rutyny.
    fn zapisz_postep(&mut self, inst: &mut Value, mut dane: Value) {
        if dane["etap"] == "gotowe" {
            return;
        }
        let bajty = |v: &Value, k: &str| v[k].as_i64().unwrap_or(0);
        let (pobrano, razem) = (bajty(&dane, "pobrano"), bajty(&dane, "razem"));
        let pobiera = matches!(dane["etap"].as_str(), Some("silnik" | "model"));
        let minelo = self.od.elapsed().as_secs_f64();
        // mniej niż przedtem: duży model nie zmieścił się w pamięci i mniejszy pobiera się od zera
        if !pobiera || pobrano < self.pobrano {
            self.bps = 0.0;
            self.od = Instant::now();
            self.pobrano = pobrano;
        } else if pobrano > self.pobrano && minelo >= 0.4 {
            let chwilowa = (pobrano - self.pobrano) as f64 / minelo;
            self.bps = if self.bps > 0.0 {
                0.35 * chwilowa + 0.65 * self.bps
            } else {
                chwilowa
            };
            self.od = Instant::now();
            self.pobrano = pobrano;
        }
        let eta = (self.bps > 1000.0 && razem > pobrano)
            .then(|| (((razem - pobrano) as f64 / self.bps).round() as i64).max(1));
        dane["predkosc_bps"] = Value::from(self.bps.round() as i64);
        dane["eta_s"] = Value::from(eta);
        if let (Some(stan), Value::Object(nowe)) = (inst.as_object_mut(), dane) {
            stan.extend(nowe);
        }
    }
}

/// Praca w tle po `POST /app/lokalne/zainstaluj`. Bez wspólnego limitu czasu: duży model na wolnym łączu pobiera się
/// godzinami, a zawieszone połączenie przerywa samo pobieranie.
fn zainstaluj_w_tle(
    stan: &Stan,
    domyslny: bool,
    instaluj: impl FnOnce(&mut dyn FnMut(Value) -> Result<(), BladL>) -> Result<Value, BladL>,
) {
    let mut tempo = Tempo {
        od: Instant::now(),
        pobrano: 0,
        bps: 0.0,
    };
    let mut postep = |dane| {
        let mut inst = stan.instalacja.lock().unwrap_or_else(|e| e.into_inner());
        tempo.zapisz_postep(&mut inst, dane);
        Ok(())
    };
    // panika nie może zostawić instalacji „w toku”: następna nie dałaby się zacząć
    let wynik = catch_unwind(AssertUnwindSafe(|| instaluj(&mut postep))).unwrap_or_else(|_| {
        Err(BladL::Zewnetrzny(
            "Instalację modelu przerwał błąd programu.".to_owned(),
        ))
    });
    *stan.serwery_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *stan.rozmiary_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *stan.plan_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let koniec = match wynik.map_err(blad_logiki) {
        Ok(mut wynik) => {
            if domyslny {
                rutyny_po_mozgu(&stan.home, &stan.jarvo_dir);
                wynik["gotowosc"] = gotowosc_calosc(&stan.home, &stan.jarvo_dir);
            }
            let (model, model_en) = match wynik["model"].as_str() {
                None | Some("") => ("model lokalny", "the local model"),
                Some(nazwa) => (nazwa, nazwa),
            };
            serde_json::json!({
                "trwa": false, "etap": "gotowe", "procent": 100, "predkosc_bps": 0, "eta_s": null,
                "opis": format!("Gotowe: {model} działa."), "opis_en": format!("Ready: {model_en} is running."),
                "blad": "", "blad_en": "", "kod_bledu": "", "wynik": wynik,
            })
        }
        Err(e) => serde_json::json!({
            "trwa": false, "etap": "blad", "predkosc_bps": 0, "eta_s": null,
            "blad": e.pl, "blad_en": e.en, "kod_bledu": e.kod,
        }),
    };
    let mut inst = stan.instalacja.lock().unwrap_or_else(|e| e.into_inner());
    if let (Some(stary), Value::Object(koniec)) = (inst.as_object_mut(), koniec) {
        stary.extend(koniec);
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

pub(crate) fn czy_niefinit(v: &Value) -> bool {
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

pub(crate) fn parametry_zapytania(query: Option<&str>) -> Vec<(String, String)> {
    match query {
        Some(q) => form_urlencoded::parse(q.as_bytes())
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect(),
        None => Vec::new(),
    }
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

/// Zmiana serwera lokalnego, jedna naraz. Osobne zadanie z zamkiem w środku: zerwane połączenie nie przerywa jej w
/// połowie i nie wpuszcza następnej.
async fn pod_zamkiem(stan: &Stan, praca: impl Future<Output = Response> + Send + 'static) -> Response {
    let zamek = stan.podlacz_zamek.clone().lock_owned().await;
    tokio::spawn(async move {
        let _zamek = zamek;
        praca.await
    })
    .await
    .unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response())
}

async fn lokalne_podlacz(State(stan): State<Arc<Stan>>, req: Request) -> Response {
    let body = match czytaj_cialo(req, 2048, waliduj_lokalny).await {
        Ok(b) => b,
        Err(odp) => return odp,
    };
    let praca = podlacz(stan.clone(), body.adres, body.klucz, body.domyslny);
    pod_zamkiem(&stan, async move {
        match praca.await {
            Ok(v) => crate::odpowiedz_json(200, &v),
            Err(b) => odpowiedz_bledu_akcji(b, false),
        }
    })
    .await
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
                let plan = move || match uklad_instalacji() {
                    Some(u) => plan_instalacji(&app, &u),
                    None => Err("RuntimeError".to_owned()),
                };
                match tokio::task::spawn_blocking(plan).await {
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
    let Some(u) = uklad_instalacji() else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response();
    };
    let link = link.to_owned();
    let wynik = tokio::task::spawn_blocking(move || jarvo_local_ai::sprawdz_hf(&u, &link)).await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(BladL::Instalacji(e))) => {
            let status = if e.kod == "hf_blad_polaczenia" { 503 } else { 422 };
            crate::blad(status, &e.kod, &e.pl, &e.en)
        }
        _ => crate::blad(
            503,
            "hf_blad_polaczenia",
            "Nie udało się sprawdzić linku Hugging Face.",
            "Could not check the Hugging Face link.",
        ),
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
    let Some(u) = uklad_instalacji() else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response();
    };
    let model_id = system::py_strip(&body.model).to_owned();
    let hf = system::py_strip(&body.hf).to_owned();
    let kwantyzacja = system::py_strip(&body.kwantyzacja).to_owned();
    if !hf.is_empty()
        && let Err(e) = parsuj_link_hf(&hf).map_err(blad_logiki)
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
    let app = stan.app.clone().unwrap_or_default();
    drop(tokio::task::spawn_blocking(move || {
        zainstaluj_w_tle(&stan2, domyslny, |postep| {
            jarvo_local_ai::zainstaluj(&u, &app, &model_id, &hf, &kwantyzacja, domyslny, postep)
        });
    }));
    crate::odpowiedz_json(200, &serde_json::json!({"instalacja": stan_pocz}))
}

async fn lokalne_uruchom(State(stan): State<Arc<Stan>>, req: Request) -> Response {
    if let Err(odp) = czytaj_cialo(req, 256, waliduj_puste).await {
        return odp;
    }
    pod_zamkiem(&stan.clone(), uruchom(stan)).await
}

async fn uruchom(stan: Arc<Stan>) -> Response {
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
    match tokio::task::spawn_blocking(move || jarvo_local_ai::uruchom_zainstalowany(&u))
        .await
        .unwrap_or_else(|e| Err(BladL::Zewnetrzny(e.to_string())))
        .map_err(blad_logiki)
    {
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

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn podlaczenie_serwera_lokalnego_nie_zabiera_agentom_innych_kluczy() {
        let dom = tempfile::tempdir().unwrap();
        let home = dom.path();
        let profil = home.join("profiles/jarvo");
        fs::create_dir_all(&profil).unwrap();
        fs::write(profil.join("config.yaml"), "").unwrap();
        fs::write(home.join(".env"), "FOO_TOKEN=b\n").unwrap();
        let skrot: String = jarvo_fundament::skrot::sha256_hex(b"b").chars().take(16).collect();
        fs::write(
            home.join(".jarvo-shared-keys.json"),
            serde_json::json!({"jarvo": {"FOO_TOKEN": skrot}}).to_string(),
        )
        .unwrap();
        fs::write(
            profil.join(".env"),
            "# >>> Jarvo: klucze wspólne z głównego .env (zarządzane automatycznie, nie edytuj tego bloku)\n\
             FOO_TOKEN=b\n# <<< Jarvo: klucze wspólne\n",
        )
        .unwrap();
        zapisz_klucz(home, "k").unwrap();
        let env = fs::read_to_string(profil.join(".env")).unwrap();
        assert!(env.contains("\nFOO_TOKEN=b\nLOCAL_AI_API_KEY=k\n"), "{env}");
    }

    fn uklad_proby(root: &Path) -> Uklad {
        let p = |n: &str| root.join(n);
        let u = Uklad {
            root: root.to_path_buf(),
            program: p("program"),
            dane: p("dane"),
            stan: p("stan"),
            logi: p("logi"),
            cache: p("cache"),
            build: p("build"),
        };
        fs::create_dir_all(&u.dane).unwrap();
        fs::create_dir_all(&u.stan).unwrap();
        u
    }

    #[test]
    fn uszkodzony_kanban_wstrzymuje_restart_bramy() {
        let dom = tempfile::tempdir().unwrap();
        let u = uklad_proby(dom.path());
        fs::write(u.dane.join("kanban.db"), "uszkodzona baza ".repeat(100)).unwrap();
        let (wynik, opis) = restart_bramy_gdy_wolno(&u);
        assert_eq!(wynik, "nie_sprawdze", "{opis}");
        assert!(opis.contains("kanban.db"), "{opis}");
    }

    /// Serwer modeli, który wpuszcza tylko z kluczem `dobry` (lista modeli i liczniki).
    async fn serwer_z_kluczem() -> String {
        let trasa = |tresc: &'static str| {
            get(move |naglowki: HeaderMap| async move {
                if naglowki.get("authorization").is_some_and(|v| v == "Bearer dobry") {
                    (StatusCode::OK, tresc)
                } else {
                    (StatusCode::UNAUTHORIZED, "{}")
                }
            })
        };
        let trasy = Router::new()
            .route(
                "/v1/models",
                trasa(r#"{"data": [{"id": "qwen-8b", "context_length": 4096}]}"#),
            )
            .route("/metrics", trasa("prompt_tokens_total 9000\nprompt_seconds_total 3\n"));
        let gniazdo = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let adres = format!("http://{}/v1", gniazdo.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(gniazdo, trasy).await });
        adres
    }

    /// Układ instalacji jest w zmiennych procesu, więc próba `nazwa` idzie w osobnym: tam wraca jej katalog główny,
    /// a w procesie testów `None` po udanej próbie.
    fn w_osobnym_procesie(nazwa: &str) -> Option<PathBuf> {
        if std::env::var_os("JARVO_PROBA_UKLADU").is_some() {
            return std::env::var_os("JARVO_ROOT").map(PathBuf::from);
        }
        let dom = tempfile::tempdir().unwrap();
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let wynik = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", nazwa, "--nocapture"])
            .env("JARVO_PROBA_UKLADU", "1")
            .env("JARVO_ROOT", dom.path())
            .env("JARVO_REPO", repo)
            .output()
            .unwrap();
        assert!(wynik.status.success(), "{}", String::from_utf8_lossy(&wynik.stderr));
        None
    }

    #[test]
    fn serwer_z_kluczem_dziala_w_kazdym_sprawdzeniu_panelu() {
        let Some(root) = w_osobnym_procesie("lokalne::testy::serwer_z_kluczem_dziala_w_kazdym_sprawdzeniu_panelu")
        else {
            return;
        };
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let u = uklad_instalacji().unwrap();
            assert!(u.stan.starts_with(&root));
            fs::create_dir_all(&u.dane).unwrap();
            fs::create_dir_all(&u.stan).unwrap();
            fs::write(u.dane.join(".env"), "LOCAL_AI_API_KEY=dobry\n").unwrap();
            let adres = serwer_z_kluczem().await;
            let ust = serde_json::json!({"wlaczony": true, "adres": adres, "z_kluczem": true, "model": "qwen-8b"});
            fs::write(u.stan.join(PLIK_LOCAL_AI), ust.to_string()).unwrap();
            let port: u16 = adres.split([':', '/']).nth(4).unwrap().parse().unwrap();
            fs::write(u.stan.join(PLIK_USLUGI), format!("{{\"port\": {port}}}")).unwrap();
            let (_, lokalne) = router(u.dane.clone(), crate::strumien::Hub::default());
            assert!(lokalne.sprawdz_adres(&adres, 5.0).await, "sprawdzenie dostawcy");
            assert!(lokalne.sprawdz_podlaczony().await.contains_key("qwen-8b"), "modele");
            assert_eq!(lokalne.model_lokalny("").await.unwrap()["model"], "qwen-8b");
            assert!(
                lokalne.rozmiary_podlaczonego(true).await.contains_key("qwen-8b"),
                "rozmiary"
            );
            assert_eq!(lokalne.prefill_z_metryk("qwen-8b").await, Some(3000.0));
            let serwery = lokalne.serwery(true).await;
            assert!(serwery.iter().any(|s| s["adres"] == adres.as_str()), "{serwery:?}");
            // ponowne podłączenie tym samym adresem bez wpisywania klucza (menu modeli podaje sam adres)
            podlacz(lokalne.stan.clone(), adres.clone(), String::new(), false)
                .await
                .map_err(|e| odpowiedz_bledu_akcji(e, false).status())
                .unwrap();
            assert_eq!(lokalne.ustawienie()["z_kluczem"], true);
        });
    }

    /// Odświeżona strona zrywa żądanie, a „Podłącz” i „Uruchom” kończą zaczętą pracę, zanim ruszy następna.
    #[cfg(unix)]
    #[test]
    fn zerwane_polaczenie_nie_wpuszcza_drugiej_pracy_z_serwerem_lokalnym() {
        use std::os::unix::fs::PermissionsExt;
        let Some(root) =
            w_osobnym_procesie("lokalne::testy::zerwane_polaczenie_nie_wpuszcza_drugiej_pracy_z_serwerem_lokalnym")
        else {
            return;
        };
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let u = uklad_instalacji().unwrap();
            fs::create_dir_all(&u.dane).unwrap();
            fs::create_dir_all(&u.stan).unwrap();
            let stan = Arc::new(Stan::nowy(u.dane.clone(), crate::strumien::Hub::default()));
            let zadanie = |tresc: Value| {
                Request::builder()
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(tresc.to_string()))
                    .unwrap()
            };

            let (pytany, odpowiedz) = (
                Arc::new(tokio::sync::Notify::new()),
                Arc::new(tokio::sync::Semaphore::new(0)),
            );
            let (pytany2, odpowiedz2) = (pytany.clone(), odpowiedz.clone());
            let modele = move || async move {
                pytany2.notify_one();
                let _wolno = odpowiedz2.acquire().await;
                r#"{"data": [{"id": "qwen-8b", "context_length": 4096}]}"#
            };
            let gniazdo = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let adres = format!("http://{}/v1", gniazdo.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(gniazdo, Router::new().route("/v1/models", get(modele))).await });
            let klik = tokio::spawn(lokalne_podlacz(
                State(stan.clone()),
                zadanie(serde_json::json!({"adres": adres})),
            ));
            pytany.notified().await;
            klik.abort();
            let _ = klik.await;
            assert!(
                stan.podlacz_zamek.try_lock().is_err(),
                "podłączanie trwa, a drugie może ruszyć"
            );
            odpowiedz.add_permits(1);
            drop(stan.podlacz_zamek.lock().await);
            assert_eq!(
                ustawienie(&stan)["adres"],
                adres.as_str(),
                "podłączanie urwane w połowie"
            );

            let (serwer, slad) = (root.join("llama-server"), root.join("slad"));
            let skrypt = format!(
                "#!/bin/sh\necho start >> '{0}'\nsleep 2\necho koniec >> '{0}'\nexit 3\n",
                slad.display()
            );
            fs::write(&serwer, skrypt).unwrap();
            fs::set_permissions(&serwer, fs::Permissions::from_mode(0o755)).unwrap();
            let usluga = serde_json::json!({"argv": [serwer], "binarka": serwer, "adres": "http://127.0.0.1:9/v1"});
            fs::write(u.stan.join(PLIK_USLUGI), usluga.to_string()).unwrap();
            let uruchom = || tokio::spawn(lokalne_uruchom(State(stan.clone()), zadanie(serde_json::json!({}))));
            let klik = uruchom();
            while !slad.exists() {
                assert!(!klik.is_finished());
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            klik.abort();
            let _ = klik.await;
            uruchom().await.unwrap();
            let slad = fs::read_to_string(&slad).unwrap();
            let kroki: Vec<&str> = slad.lines().collect();
            assert!(
                kroki.chunks(2).all(|k| k == ["start", "koniec"]),
                "dwa serwery naraz: {kroki:?}"
            );
        });
    }

    #[test]
    fn predkosc_i_czas_wracaja_przy_mniejszym_modelu() {
        let dom = tempfile::tempdir().unwrap();
        let stan = Stan::nowy(dom.path().to_path_buf(), crate::strumien::Hub::default());
        let widac = |pole: &str| stan.instalacja.lock().unwrap()[pole].clone();
        let porcja = |etap: &str, gb: i64, razem: i64| {
            serde_json::json!({"etap": etap, "opis": "", "opis_en": "",
                "pobrano": gb * 1_000_000_000, "razem": razem * 1_000_000_000})
        };
        zainstaluj_w_tle(&stan, false, |postep| {
            std::thread::sleep(Duration::from_millis(420));
            postep(porcja("model", 14, 14))?;
            postep(porcja("uruchamianie", 14, 14))?;
            // 14 GB nie zmieściło się w pamięci, więc instalator pobiera od zera model 7 GB
            postep(porcja("model", 0, 7))?;
            assert_eq!((widac("predkosc_bps"), widac("eta_s")), (Value::from(0), Value::Null));
            std::thread::sleep(Duration::from_millis(420));
            postep(porcja("model", 3, 7))?;
            assert!(
                widac("predkosc_bps").as_i64().unwrap() > 1_000_000,
                "{}",
                widac("predkosc_bps")
            );
            assert!(widac("eta_s").as_i64().is_some_and(|s| s >= 1), "{}", widac("eta_s"));
            Ok(serde_json::json!({"ok": true, "model": "Qwen", "adres": ADRES}))
        });
        assert_eq!(widac("etap"), "gotowe");
    }

    #[test]
    fn instalacja_jest_gotowa_dopiero_razem_z_wynikiem() {
        let dom = tempfile::tempdir().unwrap();
        let stan = Stan::nowy(dom.path().to_path_buf(), crate::strumien::Hub::default());
        let widac = |pole: &str| stan.instalacja.lock().unwrap()[pole].clone();
        for (model, opis, opis_en) in [
            ("Qwen", "Gotowe: Qwen działa.", "Ready: Qwen is running."),
            (
                "",
                "Gotowe: model lokalny działa.",
                "Ready: the local model is running.",
            ),
        ] {
            *stan.instalacja.lock().unwrap() = serde_json::json!({"trwa": true, "etap": "start", "wynik": null});
            zainstaluj_w_tle(&stan, false, |postep| {
                for etap in ["podpinanie", "gotowe"] {
                    postep(serde_json::json!({"etap": etap, "opis": etap, "opis_en": etap,
                        "pobrano": 7, "razem": 7, "procent": 100}))?;
                    // rutyny i gotowość liczą się po ostatnim zgłoszeniu instalatora, więc panel czeka na wynik
                    assert_eq!(
                        (widac("trwa"), widac("etap"), widac("wynik")),
                        (Value::from(true), Value::from("podpinanie"), Value::Null)
                    );
                }
                Ok(serde_json::json!({"ok": true, "model": model, "adres": ADRES}))
            });
            assert_eq!(
                (widac("trwa"), widac("etap")),
                (Value::from(false), Value::from("gotowe"))
            );
            assert_eq!(widac("wynik")["model"], model);
            assert_eq!(
                (widac("opis"), widac("opis_en")),
                (Value::from(opis), Value::from(opis_en))
            );
        }
    }

    #[test]
    fn postep_instalacji_modelu_rosnie_a_blad_ma_obie_wersje_jezykowe() {
        let dom = tempfile::tempdir().unwrap();
        let stan = Stan::nowy(dom.path().to_path_buf(), crate::strumien::Hub::default());
        let widac = |pole: &str| stan.instalacja.lock().unwrap()[pole].clone();
        let porcja = |gb: i64| {
            serde_json::json!({"etap": "model", "opis": "Pobieram model Qwen…", "opis_en": "Downloading model Qwen…",
                "pobrano": gb * 1_000_000_000, "razem": 40_000_000_000_i64, "procent": gb * 100 / 40})
        };
        zainstaluj_w_tle(&stan, false, |postep| {
            postep(porcja(4))?;
            assert_eq!(
                (widac("procent"), widac("etap")),
                (Value::from(10), Value::from("model"))
            );
            assert_eq!(widac("opis_en"), "Downloading model Qwen…");
            std::thread::sleep(Duration::from_millis(420));
            postep(porcja(20))?;
            assert_eq!(
                (widac("procent"), widac("pobrano")),
                (Value::from(50), Value::from(20_000_000_000_i64))
            );
            assert!(
                widac("predkosc_bps").as_i64().unwrap() > 1_000_000,
                "{}",
                widac("predkosc_bps")
            );
            assert!(widac("eta_s").as_i64().is_some_and(|s| s >= 1));
            Ok(serde_json::json!({"ok": true, "model": "Qwen", "adres": ADRES}))
        });
        assert_eq!(
            (widac("trwa"), widac("procent")),
            (Value::from(false), Value::from(100))
        );
        assert_eq!(
            (widac("opis_en"), widac("eta_s")),
            (Value::from("Ready: Qwen is running."), Value::Null)
        );

        zainstaluj_w_tle(&stan, false, |_| {
            Err(BladL::Instalacji(
                jarvo_logika_instalacji::lokalny_instalator::BladInstalacji::nowy(
                    "za_slaby_sprzet",
                    "Za mało pamięci.",
                    "Not enough memory.",
                ),
            ))
        });
        assert_eq!(
            (widac("blad"), widac("blad_en")),
            (Value::from("Za mało pamięci."), Value::from("Not enough memory."))
        );
        assert_eq!(
            (widac("trwa"), widac("kod_bledu")),
            (Value::from(false), Value::from("za_slaby_sprzet"))
        );

        stan.instalacja.lock().unwrap()["trwa"] = Value::from(true);
        zainstaluj_w_tle(&stan, false, |_| panic!("próba"));
        assert_eq!(
            (widac("trwa"), widac("etap")),
            (Value::from(false), Value::from("blad"))
        );
    }
}
