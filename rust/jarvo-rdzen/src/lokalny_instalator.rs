//! Instalacja lokalnego modelu jednym kliknięciem (`jarvo local-ai zainstaluj` i panel Jarva).
//!
//! Logika w Ruście bez Pythona: wykrywanie sprzętu, dobór modelu i okna, plany z manifestu i Hugging Face
//! (GGUF oraz MLX), polecenia serwera, usługa systemd/nadzorca, sprawdzanie odpowiedzi i samonaprawa.
//! Zależności spoza tego modułu (local_ai, modele, nadzorca, przy_uzyciu, zmiany_hosta, pobieracz, venvy,
//! mlx_serwer) i wołania biblioteki Pythona idą przez interfejs zwrotny `Swiat` w wiązaniu PyO3.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use crate::{manifest, otoczenie, przenosne, sciezki, srodowisko, system, Blad, Rodzaj};

pub const PORT: u16 = 8080;
pub const PORT_MLX: u16 = 8091;
pub const HOST: &str = "127.0.0.1";
pub const ADRES: &str = "http://127.0.0.1:8080/v1";
pub const PLIK_USLUGI: &str = "llama-server.json";
pub const WERSJA_LLAMA: &str = "b13077";
pub const VENV_MLX: &str = "mlx-lm";
pub const WERSJA_MLX_LM: &str = "0.32.2";
pub const KOD_SMART_APP_CONTROL: [i64; 3] = [0xC0E9_0002, -1_058_439_166, 4551];

pub const KOMUNIKAT_SMART_APP_CONTROL_PL: &str = "Windows zablokował llama-server przez Inteligentną kontrolę aplikacji. Wyłącz ją w: Zabezpieczenia Windows › Kontrola aplikacji i przeglądarki › Inteligentna kontrola aplikacji.";
pub const KOMUNIKAT_SMART_APP_CONTROL_EN: &str = "Windows blocked llama-server with Smart App Control. Turn it off in: Windows Security › App & browser control › Smart App Control.";

pub const ZAJETE_MAKS_GB: f64 = 1.5;
pub const WOLNE_ZMIERZONE_MIN_GB: f64 = 0.01;
pub const KONTEKST_MIN: i64 = 65536;
pub const LIMIT_STOPU_SERWERA: f64 = 20.0;
pub const LIMIT_PROBY_ODPOWIEDZI_S: f64 = 60.0;
pub const COOLDOWN_SAMONAPRAWY_S: f64 = 600.0;
pub const OKNA: [i64; 3] = [262144, 131072, KONTEKST_MIN];

const TYPY_KV: [(&str, f64); 3] = [("q4_0", 4.5 / 16.0), ("q8_0", 8.5 / 16.0), ("f16", 1.0)];
const RANGA_KV: [(&str, i64); 3] = [("f16", 2), ("q8_0", 1), ("q4_0", 0)];
const FLAGI_OKNA: [(&str, usize); 5] = [
    ("-c", 1),
    ("-ctk", 1),
    ("-ctv", 1),
    ("-nkvo", 0),
    ("--override-kv", 1),
];

pub const HF_HOST: &str = "huggingface.co";
pub const HF_ODPOWIEDZ_MAKS: usize = 10_000_000;
const HF_NIE_MODEL: [&str; 7] = [
    "datasets",
    "spaces",
    "models",
    "docs",
    "settings",
    "organizations",
    "api",
];
const HF_MLX_PLIKI_ROZSZ: [&str; 7] = [
    ".safetensors",
    ".json",
    ".txt",
    ".jinja",
    ".model",
    ".tiktoken",
    ".spm",
];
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
const TYPY_KV_MLX: [(&str, f64, &[&str]); 3] = [
    ("q4_0", 0.25, &["--kv-bits", "4"]),
    ("q8_0", 0.5, &["--kv-bits", "8"]),
    ("f16", 1.0, &[]),
];
const FLAGI_OKNA_MLX: [(&str, usize); 4] = [
    ("--kv-bits", 1),
    ("--kv-group-size", 1),
    ("--prefill-step-size", 1),
    ("--prompt-cache-size", 1),
];
const KOLEJNOSC_MODELI: [&str; 4] = ["qwen4-35b-a3b", "qwen3-8b", "qwen3-4b", "qwen3-1-7b"];
const GGUF_SKALARY: [(&str, i64); 12] = [
    ("B", 0),
    ("b", 1),
    ("H", 2),
    ("h", 3),
    ("I", 4),
    ("i", 5),
    ("f", 6),
    ("?", 7),
    ("Q", 10),
    ("q", 11),
    ("d", 12),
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

/// Błąd instalacji albo uruchomienia lokalnego modelu (kod, tekst PL i EN).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BladInstalacji {
    pub kod: String,
    pub pl: String,
    pub en: String,
}

impl BladInstalacji {
    pub fn nowy(kod: &str, pl: impl Into<String>, en: impl Into<String>) -> Self {
        BladInstalacji {
            kod: kod.to_owned(),
            pl: pl.into(),
            en: en.into(),
        }
    }

    /// Komunikat po angielsku tak, jak w konstruktorze `BladInstalacjiLokalnej` (`en or pl`).
    pub fn en_efektywny(&self) -> &str {
        if self.en.is_empty() {
            &self.pl
        } else {
            &self.en
        }
    }

    /// Błąd rdzenia z zakodowanym kodem, polskim i angielskim komunikatem (tłumaczony w wiązaniu).
    pub fn do_blada(&self) -> Blad {
        let tekst = json!({"kod": self.kod, "pl": self.pl, "en": self.en}).to_string();
        Blad::komunikat(Rodzaj::LokalnyInstalator, tekst)
    }

    pub fn z_blada(blad: &Blad) -> Option<Self> {
        let Blad::Komunikat { rodzaj: Rodzaj::LokalnyInstalator, tekst } = blad else {
            return None;
        };
        let v: Value = serde_json::from_str(tekst).ok()?;
        Some(BladInstalacji {
            kod: v.get("kod")?.as_str()?.to_owned(),
            pl: v.get("pl")?.as_str()?.to_owned(),
            en: v.get("en")?.as_str()?.to_owned(),
        })
    }
}

/// Błąd funkcji rdzenia: lokalny błąd instalatora, błąd ogólny rdzenia, wyjątek zależności do opakowania
/// przez wołającego albo przerwanie sygnałem Pythona (przechwycony wyjątek trzyma wiązanie).
#[derive(Debug)]
pub enum BladL {
    Instalacji(BladInstalacji),
    Rdzen(Blad),
    Zewnetrzny(String),
    Przerwane,
}

impl From<Blad> for BladL {
    fn from(blad: Blad) -> Self {
        BladL::Rdzen(blad)
    }
}

impl From<BladInstalacji> for BladL {
    fn from(blad: BladInstalacji) -> Self {
        BladL::Instalacji(blad)
    }
}

fn blad_i(kod: &str, pl: impl Into<String>, en: impl Into<String>) -> BladL {
    BladL::Instalacji(BladInstalacji::nowy(kod, pl, en))
}

/// Błąd uruchomienia procesu w tle.
#[derive(Debug)]
pub enum BladUruchomienia {
    OsError { tekst: String, winerror: Option<i64> },
    Przerwane,
}

/// Opis procesu do uruchomienia przez warstwę zależną (Popen w wiązaniu).
#[derive(Debug, Clone)]
pub struct OpisProcesu {
    pub argv: Vec<String>,
    pub katalog: PathBuf,
    pub env: Vec<(String, String)>,
    pub log_plik: PathBuf,
    pub creationflags: Option<u32>,
    pub start_new_session: bool,
}

/// Wynik zapytania HTTP z wiązania.
#[derive(Debug)]
pub enum BladHttp {
    Http { kod: i64, tresc: Vec<u8>, tekst: String },
    Polaczenie { tekst: String, powod: String },
    Przerwane,
}

/// Proces w tle widziany przez rdzeń (Popen w Pythonie, atrapa w testach).
pub trait Proces {
    fn poll(&mut self) -> Result<Option<i32>, BladL>;
    fn terminate(&mut self) -> Result<bool, BladL>;
    fn kill(&mut self) -> Result<bool, BladL>;
    /// Czeka do `timeout` sekund; `true` = proces się skończył, `false` = upłynął limit.
    fn wait(&mut self, timeout: f64, przerwanie: &mut dyn FnMut() -> Result<(), BladL>) -> Result<bool, BladL>;
}

/// Sprzęt wykryty na komputerze.
#[derive(Debug, Clone, PartialEq)]
pub struct Sprzet {
    pub system: String,
    pub arch: String,
    pub platforma: String,
    pub ram_gb: f64,
    pub gpu_typ: String,
    pub gpu_nazwa: String,
    pub vram_gb: f64,
    pub sterownik: String,
    pub wired_limit_mb: i64,
    pub vram_wolne_gb: f64,
}

impl Sprzet {
    pub fn slownik(&self) -> Value {
        let mut out = Map::new();
        out.insert("system".into(), json!(self.system));
        out.insert("arch".into(), json!(self.arch));
        out.insert("platforma".into(), json!(self.platforma));
        out.insert("ram_gb".into(), json!(round_py_nd(self.ram_gb, 1)));
        out.insert("gpu_typ".into(), json!(self.gpu_typ));
        out.insert("gpu_nazwa".into(), json!(self.gpu_nazwa));
        out.insert("vram_gb".into(), json!(round_py_nd(self.vram_gb, 1)));
        out.insert("sterownik".into(), json!(self.sterownik));
        if self.wired_limit_mb > 0 {
            out.insert("wired_limit_mb".into(), json!(self.wired_limit_mb));
        }
        if self.vram_wolne_gb > 0.0 {
            out.insert("vram_wolne_gb".into(), json!(round_py_nd(self.vram_wolne_gb, 1)));
        }
        Value::Object(out)
    }
}

/// Specyfikacja modelu z Hugging Face.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecHF {
    pub org: String,
    pub repo: String,
    pub rewizja: String,
    pub plik: String,
    pub kwantyzacja: String,
}

impl SpecHF {
    pub fn repo_id(&self) -> String {
        format!("{}/{}", self.org, self.repo)
    }
}

/// Katalog modeli lokalnych (klucz = nazwa w `vendor/natywne.yaml` sekcji `modele`).
pub fn katalog_modeli() -> Value {
    json!({
        "qwen4-35b-a3b": {
            "nazwa": "Qwen4 35B",
            "nazwa_pelna": "Qwen4 35B A3B (IQ3_XXS)",
            "glowny_plik": "Qwen4-35B-A3B-Uncensored-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf",
            "kontekst": 262144,
            "min_ram_gb": 30.0,
        },
        "qwen3-8b": {
            "nazwa": "Qwen3 8B",
            "nazwa_pelna": "Qwen3 8B (Q4_K_M)",
            "glowny_plik": "Qwen3-8B-Q4_K_M.gguf",
            "kontekst": KONTEKST_MIN,
            "min_ram_gb": 12.0,
            "rozmiar": 5027783488i64,
            "meta": {"architektura": "qwen3", "warstwy": 36, "wymiar": 4096, "glowy": 32, "glowy_kv": 8,
                     "wymiar_klucza": 128, "wymiar_wartosci": 128, "okno_treningu": 40960},
        },
        "qwen3-4b": {
            "nazwa": "Qwen3 4B",
            "nazwa_pelna": "Qwen3 4B (Q4_K_M)",
            "glowny_plik": "Qwen3-4B-Q4_K_M.gguf",
            "kontekst": KONTEKST_MIN,
            "min_ram_gb": 7.8,
            "rozmiar": 2497280256i64,
            "meta": {"architektura": "qwen3", "warstwy": 36, "wymiar": 2560, "glowy": 32, "glowy_kv": 8,
                     "wymiar_klucza": 128, "wymiar_wartosci": 128, "okno_treningu": 40960},
        },
        "qwen3-1-7b": {
            "nazwa": "Qwen3 1.7B",
            "nazwa_pelna": "Qwen3 1.7B (Q4_K_M)",
            "glowny_plik": "Qwen3-1.7B-Q4_K_M.gguf",
            "kontekst": KONTEKST_MIN,
            "min_ram_gb": 5.5,
            "rozmiar": 1107409472i64,
            "meta": {"architektura": "qwen3", "warstwy": 28, "wymiar": 2048, "glowy": 16, "glowy_kv": 8,
                     "wymiar_klucza": 128, "wymiar_wartosci": 128, "okno_treningu": 40960},
        },
    })
}

/// Interfejs zwrotny do zależności i wywołań z wiązania PyO3.
pub trait Swiat {
    type Proces: Proces;

    fn os_name(&mut self) -> Result<String, BladL>;
    fn sys_platform(&mut self) -> String;
    fn env_os(&mut self) -> Result<Vec<(String, String)>, BladL>;
    fn which(&mut self, nazwa: &str) -> Result<Option<PathBuf>, BladL>;
    fn flagi_tla(&mut self) -> Result<u32, BladL>;
    fn zabij_proces(&mut self, pid: i32, twardo: bool);
    fn port_wolny(&mut self, host: &str, port: u16) -> Result<bool, BladL>;
    fn uruchom_proces(&mut self, opis: &OpisProcesu) -> Result<Self::Proces, BladUruchomienia>;
    fn ram_gb(&mut self, system: &str) -> Result<f64, BladL>;
    fn domyslna_sciezka_mlx(&mut self) -> PathBuf;
    fn mlx_krok_prefillu(&mut self) -> i64;

    fn http_get_json(
        &mut self,
        url: &str,
        naglowki: &[(String, String)],
        timeout: f64,
        limit: usize,
        tylko_hf: bool,
    ) -> Result<Vec<u8>, BladHttp>;
    fn http_get_bytes(
        &mut self,
        url: &str,
        naglowki: &[(String, String)],
        timeout: f64,
        limit: usize,
        tylko_hf: bool,
    ) -> Result<Vec<u8>, BladHttp>;
    fn http_post(
        &mut self,
        url: &str,
        cialo: &[u8],
        naglowki: &[(String, String)],
        timeout: f64,
        limit: usize,
    ) -> Result<Vec<u8>, BladHttp>;

    fn modele_katalog(&mut self, katalog_modeli: &Path, model: &Value) -> Result<PathBuf, BladL>;
    fn modele_gotowy(&mut self, kat: &Path, model: &Value) -> Result<bool, BladL>;
    fn modele_zainstaluj(
        &mut self,
        nazwa: &str,
        model: &Value,
        katalog_modeli: &Path,
        pasek: bool,
        postep: Option<&mut dyn FnMut(i64, i64, &str) -> Result<(), BladL>>,
    ) -> Result<(), BladL>;
    fn modele_znacznik(&mut self) -> Result<String, BladL>;
    fn modele_zrodlo(&mut self) -> Result<String, BladL>;
    fn modele_opis(&mut self, nazwa: &str, model: &Value) -> Result<String, BladL>;

    fn pobieracz_agent(&mut self) -> Result<String, BladL>;
    fn pobieracz_zainstaluj(
        &mut self,
        nazwa: &str,
        wersja: &str,
        plik: &Value,
        katalog_narzedzi: &Path,
        pobrane: &Path,
        pasek: bool,
        usun_archiwum: bool,
        postep: Option<&mut dyn FnMut(i64, i64, &str) -> Result<(), BladL>>,
    ) -> Result<PathBuf, BladL>;
    fn pobieracz_pobierz(
        &mut self,
        url: &str,
        cel: &Path,
        sha256: &str,
        rozmiar: Option<i64>,
        nazwa: &str,
        pasek: bool,
        postep: Option<&mut dyn FnMut(i64, i64, &str) -> Result<(), BladL>>,
    ) -> Result<PathBuf, BladL>;
    fn pobieracz_w_srodku(&mut self, katalog: &Path, nazwa: &str) -> Result<PathBuf, BladL>;

    fn local_ai_modele(&mut self, adres: &str, czas: f64) -> Result<Value, BladL>;
    fn local_ai_wlacz(&mut self, adres: &str, nazwa: &str, lista: &Value, domyslny: bool) -> Result<Value, BladL>;
    fn local_ai_ustawienie(&mut self) -> Result<Value, BladL>;
    fn local_ai_zapisz(&mut self, ust: &Value, lista: &Value) -> Result<(), BladL>;

    fn nadzorca_stan(&mut self) -> Result<Value, BladL>;
    fn nadzorca_llama(&mut self) -> Result<String, BladL>;
    fn nadzorca_restart(&mut self) -> Result<(), BladL>;
    fn przy_uzyciu_natywnie(&mut self) -> Result<bool, BladL>;
    fn przy_uzyciu_zapisz_wpis(&mut self, klucz: &str, wpis: &Value) -> Result<bool, BladL>;
    fn zmiany_hosta_dopisz(&mut self, rodzaj: &str, sciezka: &str, opis: &str) -> Result<(), BladL>;

    fn venvy_katalog_dla(&mut self, nazwa: &str, wpis: &Value, python: &Path) -> Result<PathBuf, BladL>;
    fn venvy_gotowy(&mut self, kat: &Path, wpis: &Value, python: &Path) -> Result<bool, BladL>;
    fn venvy_python_venvu(&mut self, kat: &Path) -> Result<PathBuf, BladL>;
    fn venvy_katalog(&mut self, nazwa: &str, wpis: &Value) -> Result<PathBuf, BladL>;
    fn venvy_zainstalowany(&mut self, kat: &Path, wpis: &Value) -> Result<bool, BladL>;
    fn venvy_zainstaluj(
        &mut self,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
        log: Option<&mut dyn FnMut(&str) -> Result<(), BladL>>,
    ) -> Result<Value, BladL>;

    fn wykryj_sprzet_hook(&mut self) -> Result<Sprzet, BladL>;
    fn pobierz_drzewo_hf_hook(
        &mut self,
        spec: &SpecHF,
        timeout: f64,
        pobierz_json: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>>,
    ) -> Result<Vec<Value>, BladL>;
    fn zatrzymaj_poprzedni_serwer_hook(&mut self, u: &sciezki::Uklad) -> Result<(), BladL>;
    fn nadzorca_pilnuje_hook(&mut self, u: &sciezki::Uklad) -> Result<bool, BladL>;
    #[allow(clippy::too_many_arguments)]
    fn uruchom_z_doborem_okna_hook(
        &mut self,
        u: &sciezki::Uklad,
        binarka: &Path,
        sciezka_modelu: &Path,
        baza: &[String],
        kandydaci: &[Value],
        alias: &str,
        mmproj: Option<&Path>,
        limit_s: f64,
    ) -> Result<(Self::Proces, Vec<String>, Value, Value), BladL>;
    fn rozmiar_modelu_z_argv_hook(&mut self, argv: &[String]) -> Result<(Option<PathBuf>, i64), BladL>;
    #[allow(clippy::too_many_arguments)]
    fn uruchom_proces_w_tle_hook(
        &mut self,
        u: &sciezki::Uklad,
        argv: &[String],
        katalog: &Path,
        silnik: Option<&str>,
        log_plik: Option<&Path>,
    ) -> Result<Self::Proces, BladL>;
    fn czekaj_na_serwer_hook(
        &mut self,
        adres: &str,
        proc: Option<&mut Self::Proces>,
        limit_s: f64,
    ) -> Result<Value, BladL>;
    #[allow(clippy::too_many_arguments)]
    fn sprawdz_odpowiedz_serwera_hook(
        &mut self,
        adres: &str,
        model: &str,
        timeout: f64,
        proc: Option<&mut Self::Proces>,
        logi_od: Option<&[(PathBuf, i64)]>,
        max_tokens: Option<i64>,
    ) -> Result<Value, BladL>;
    fn url_pliku_hf_hook(&mut self, spec: &SpecHF, sciezka: &str) -> Result<String, BladL>;
    fn zapewnij_venv_mlx_hook(
        &mut self,
        u: &sciezki::Uklad,
        app: &Path,
        sprzet: &Sprzet,
        pasek: bool,
    ) -> Result<PathBuf, BladL>;
}

// ----------------------------------------------------------------------------------------------- pomocnicze

fn round_py_nd(x: f64, n: i32) -> f64 {
    let m = 10f64.powi(n);
    (x * m).round_ties_even() / m
}

fn round_py_int(x: f64) -> i64 {
    x.round_ties_even() as i64
}

fn truthy(v: &Value) -> bool {
    manifest::prawdziwa(v)
}

fn get<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    v.as_object().and_then(|m| m.get(klucz))
}

fn get_or_null(v: &Value, klucz: &str) -> Value {
    get(v, klucz).cloned().unwrap_or(Value::Null)
}

fn get_str(v: &Value, klucz: &str) -> String {
    match get(v, klucz) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(inne) => manifest::tekst_pythona(inne),
    }
}

fn get_str_or(v: &Value, klucz: &str, domyslny: &str) -> String {
    match get(v, klucz) {
        Some(Value::Null) | None => domyslny.to_owned(),
        Some(Value::String(s)) => s.clone(),
        Some(inne) => manifest::tekst_pythona(inne),
    }
}

fn value_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(inne) => manifest::tekst_pythona(inne),
    }
}

fn value_truthy(v: Option<&Value>) -> bool {
    v.is_some_and(truthy)
}

fn int_z(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else {
                n.as_f64().filter(|f| f.is_finite()).map(|f| f.trunc() as i64)
            }
        }
        Value::Bool(b) => Some(i64::from(*b)),
        Value::String(s) => parse_int_py(s),
        _ => None,
    }
}

fn get_int(v: &Value, klucz: &str, domyslny: i64) -> i64 {
    get(v, klucz).and_then(int_z).unwrap_or(domyslny)
}

fn get_int_opt(v: &Value, klucz: &str) -> Option<i64> {
    get(v, klucz).and_then(int_z)
}

fn get_float(v: &Value, klucz: &str) -> Option<f64> {
    get(v, klucz).and_then(|w| match w {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => parse_float_py(s),
        _ => None,
    })
}

fn parse_int_py(s: &str) -> Option<i64> {
    let t = system::py_strip(s);
    if t.is_empty() {
        return None;
    }
    let (znak, reszta) = match t.as_bytes()[0] {
        b'+' => (1i64, &t[1..]),
        b'-' => (-1i64, &t[1..]),
        _ => (1i64, t),
    };
    if reszta.is_empty() || !reszta.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    reszta.parse::<i64>().ok().map(|x| znak * x)
}

fn parse_float_py(s: &str) -> Option<f64> {
    let t = system::py_strip(s);
    if t.is_empty() {
        return None;
    }
    let low = t.to_ascii_lowercase();
    match low.as_str() {
        "nan" => Some(f64::NAN),
        "inf" | "+inf" | "infinity" | "+infinity" => Some(f64::INFINITY),
        "-inf" | "-infinity" => Some(f64::NEG_INFINITY),
        _ => t.parse::<f64>().ok(),
    }
}

fn char_len(s: &str) -> usize {
    s.chars().count()
}

fn skroc(s: &str, maks: usize) -> String {
    s.chars().take(maks).collect()
}

fn lista_napisow(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(lista)) => lista.iter().map(|x| value_str(Some(x))).collect(),
        _ => Vec::new(),
    }
}

fn basename(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

fn bez_gguf(s: &str) -> String {
    if s.len() >= 5 && s[s.len() - 5..].eq_ignore_ascii_case(".gguf") {
        s[..s.len() - 5].to_owned()
    } else {
        s.to_owned()
    }
}

fn rodzic_py(s: &str) -> String {
    if s.is_empty() {
        return ".".to_owned();
    }
    let p = system::pathlib(std::ffi::OsStr::new(s));
    match p.parent() {
        None => {
            if p.has_root() {
                p.to_string_lossy().into_owned()
            } else {
                ".".to_owned()
            }
        }
        Some(par) if par.as_os_str().is_empty() => ".".to_owned(),
        Some(par) => par.to_string_lossy().into_owned(),
    }
}

fn sciezka_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn realpath_str(p: &Path) -> String {
    match system::realpath(p.as_os_str()) {
        Ok(r) => r.to_string_lossy().into_owned(),
        Err(_) => sciezka_str(p),
    }
}

fn zlacz(p: &Path, el: &str) -> PathBuf {
    system::pathlib(p.join(el).as_os_str())
}

fn zlacz_wiele(p: &Path, els: &[&str]) -> PathBuf {
    let mut wynik = p.to_path_buf();
    for e in els {
        wynik = zlacz(&wynik, e);
    }
    wynik
}

fn json_dumps_indent(v: &Value) -> String {
    let mut s = serde_json::to_string_pretty(v).unwrap_or_else(|_| "null".into());
    s.push('\n');
    s
}

// ----------------------------------------------------------------------------------------------- wykrywanie sprzętu

fn wykonaj_cicho_rdzen(
    argv: &[String],
    timeout: f64,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<(i32, String), BladL> {
    if argv.is_empty() {
        return Ok((-1, String::new()));
    }
    let mut polecenie = Command::new(&argv[0]);
    polecenie.args(&argv[1..]);
    polecenie.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        polecenie.creation_flags(0x0800_0000);
    }
    let mut dziecko = match polecenie.spawn() {
        Ok(d) => d,
        Err(_) => return Ok((-1, String::new())),
    };
    let stdout = dziecko.stdout.take();
    let stderr = dziecko.stderr.take();
    let watek_out = stdout.map(|mut r| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = r.read_to_end(&mut b);
            b
        })
    });
    let watek_err = stderr.map(|mut r| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = r.read_to_end(&mut b);
            b
        })
    });
    let start = Instant::now();
    let limit = Duration::from_secs_f64(timeout.max(0.0));
    let status = loop {
        match dziecko.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if start.elapsed() >= limit {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    break None;
                }
                if let Err(e) = przerwanie() {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    return Err(e);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break None,
        }
    };
    let out = watek_out.and_then(|w| w.join().ok()).unwrap_or_default();
    let _err = watek_err.and_then(|w| w.join().ok()).unwrap_or_default();
    let Some(status) = status else {
        return Ok((-1, String::new()));
    };
    let kod = status.code().unwrap_or(-1);
    let tekst = String::from_utf8_lossy(&out);
    Ok((kod, pytanie_strip(&tekst).to_owned()))
}

pub fn wykonaj_cicho(
    argv: &[String],
    timeout: f64,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<(i32, String), BladL> {
    wykonaj_cicho_rdzen(argv, timeout, przerwanie)
}

fn ram_gb_rdzen(system_s: &str) -> f64 {
    if system_s == "linux" {
        if let Ok(tekst) = fs::read_to_string("/proc/meminfo") {
            for linia in tekst.lines() {
                if linia.starts_with("MemTotal:") {
                    if let Some(kb) = linia.split_whitespace().nth(1).and_then(|x| x.parse::<i64>().ok()) {
                        return kb as f64 / (1024.0 * 1024.0);
                    }
                }
            }
        }
    } else if system_s == "macos" {
        let argv = vec!["sysctl".to_owned(), "-n".to_owned(), "hw.memsize".to_owned()];
        let mut nic = || Ok(());
        if let Ok((kod, wyj)) = wykonaj_cicho_rdzen(&argv, 5.0, &mut nic) {
            if kod == 0 && !wyj.is_empty() && wyj.bytes().all(|b| b.is_ascii_digit()) {
                if let Ok(n) = wyj.parse::<i64>() {
                    return n as f64 / 1024f64.powi(3);
                }
            }
        }
    } else if system_s == "windows" {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
            // SAFETY: wypełniamy strukturę systemu zgodnie z rozmiarem oczekiwanym przez API.
            unsafe {
                let mut stan: MEMORYSTATUSEX = std::mem::zeroed();
                stan.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
                if GlobalMemoryStatusEx(&mut stan) != 0 {
                    return stan.ullTotalPhys as f64 / 1024f64.powi(3);
                }
            }
        }
    }
    0.0
}

pub fn ram_gb(system_s: &str) -> f64 {
    ram_gb_rdzen(system_s)
}

pub fn pamiec_naszego_serwera(
    wykonaj: &mut dyn FnMut(&[String]) -> Result<(i32, String), BladL>,
) -> Result<Option<HashMap<String, Option<f64>>>, BladL> {
    let argv: Vec<String> = [
        "nvidia-smi",
        "--query-compute-apps=gpu_uuid,process_name,used_memory",
        "--format=csv,noheader,nounits",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    let (kod, wyj) = wykonaj(&argv)?;
    if kod != 0 {
        return Ok(None);
    }
    let mut out: HashMap<String, Option<f64>> = HashMap::new();
    for linia in wyj.lines() {
        let (uuid, reszta) = match linia.split_once(',') {
            Some(x) => x,
            None => continue,
        };
        let (nazwa, pamiec) = match reszta.rsplit_once(',') {
            Some(x) => x,
            None => continue,
        };
        let cz = [pytanie_strip(uuid), pytanie_strip(nazwa), pytanie_strip(pamiec)];
        if cz.iter().any(|x| x.is_empty()) {
            continue;
        }
        let nazwa_low = cz[1].replace('\\', "/").rsplit('/').next().unwrap_or("").to_lowercase();
        if !nazwa_low.starts_with("llama-server") {
            continue;
        }
        let mb = parse_float_py(cz[2]).unwrap_or(f64::NAN);
        let gb = if mb.is_finite() && mb >= 0.0 { Some(mb / 1024.0) } else { None };
        let stare = out.get(cz[0]).cloned().unwrap_or(Some(0.0));
        let nowe = match (gb, stare) {
            (Some(g), Some(s)) => Some(s + g),
            _ => None,
        };
        out.insert(cz[0].to_owned(), nowe);
    }
    Ok(Some(out))
}

pub fn vram_dla_modelu(sprzet: &Sprzet) -> f64 {
    if sprzet.vram_wolne_gb > 0.0 {
        sprzet.vram_gb.min(sprzet.vram_wolne_gb)
    } else {
        sprzet.vram_gb
    }
}

pub fn wykryj_nvidia(
    wykonaj: &mut dyn FnMut(&[String]) -> Result<(i32, String), BladL>,
) -> Result<Option<(String, f64, String, f64)>, BladL> {
    let argv: Vec<String> = [
        "nvidia-smi",
        "--query-gpu=name,memory.total,driver_version,memory.used,uuid",
        "--format=csv,noheader,nounits",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    let (kod, wyj) = wykonaj(&argv)?;
    if kod != 0 || wyj.is_empty() {
        return Ok(None);
    }
    let nasze = pamiec_naszego_serwera(wykonaj)?;
    let mut najlepsza: Option<(String, f64, String, f64)> = None;
    for linia in wyj.lines() {
        let cz: Vec<String> = linia.split(',').map(|x| pytanie_strip(x).to_owned()).collect();
        if cz.len() < 2 {
            continue;
        }
        let vram_gb = match parse_float_py(&cz[1]) {
            Some(x) => x / 1024.0,
            None => continue,
        };
        if !vram_gb.is_finite() || vram_gb <= 0.0 {
            continue;
        }
        let ster = if cz.len() >= 3 { cz[2].clone() } else { String::new() };
        let mut wolne = 0.0;
        if cz.len() >= 4 {
            if let Some(zajete_mb) = parse_float_py(&cz[3]) {
                if zajete_mb.is_finite() && zajete_mb >= 0.0 {
                    let zajete = zajete_mb / 1024.0;
                    let uuid = if cz.len() >= 5 { cz[4].clone() } else { String::new() };
                    let nasz: Option<f64> = match &nasze {
                        None => None,
                        Some(mapa) => {
                            if !uuid.is_empty() {
                                mapa.get(&uuid).cloned().unwrap_or(Some(0.0))
                            } else if mapa.len() == 1 {
                                mapa.values().next().cloned().unwrap_or(Some(0.0))
                            } else {
                                Some(0.0)
                            }
                        }
                    };
                    let obce = match nasz {
                        None => zajete.min(ZAJETE_MAKS_GB),
                        Some(n) => (zajete - n).max(0.0),
                    };
                    wolne = (vram_gb - obce).max(WOLNE_ZMIERZONE_MIN_GB);
                }
            }
        }
        let lepsza = match &najlepsza {
            None => true,
            Some((_, v, _, w)) => {
                vram_gb > *v || (vram_gb == *v && wolne > *w)
            }
        };
        if lepsza {
            najlepsza = Some((cz[0].clone(), vram_gb, ster, wolne));
        }
    }
    Ok(najlepsza)
}

pub fn wykryj_inne_gpu(
    system_s: &str,
    wykonaj: &mut dyn FnMut(&[String]) -> Result<(i32, String), BladL>,
) -> Result<Option<(String, String, f64)>, BladL> {
    if system_s == "linux" {
        let drm = Path::new("/sys/class/drm");
        if drm.is_dir() {
            let mut karty: Vec<PathBuf> = Vec::new();
            if let Ok(rd) = fs::read_dir(drm) {
                for wpis in rd.flatten() {
                    let nazwa = wpis.file_name().to_string_lossy().into_owned();
                    if let Some(reszta) = nazwa.strip_prefix("card") {
                        if reszta.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                            karty.push(wpis.path().join("device").join("vendor"));
                        }
                    }
                }
            }
            karty.sort();
            for karta in karty {
                let Ok(tekst) = fs::read_to_string(&karta) else { continue };
                let vend = pytanie_strip(&tekst).to_lowercase();
                if vend == "0x1002" {
                    let mut vram = 0.0;
                    let p_vram = karta.parent().map(|p| p.join("mem_info_vram_total"));
                    if let Some(p) = p_vram {
                        if p.is_file() {
                            if let Ok(t) = fs::read_to_string(&p) {
                                if let Ok(n) = pytanie_strip(&t).parse::<i64>() {
                                    vram = n as f64 / 1024f64.powi(3);
                                }
                            }
                        }
                    }
                    return Ok(Some(("amd".into(), "AMD GPU".into(), vram)));
                }
                if vend == "0x8086" {
                    return Ok(Some(("intel".into(), "Intel GPU".into(), 0.0)));
                }
            }
        }
    } else if system_s == "windows" {
        let argv: Vec<String> = [
            "powershell",
            "-NoProfile",
            "-Command",
            "Get-CimInstance Win32_VideoController | ForEach-Object { \"$($_.Name)|$($_.AdapterRAM)\" }",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let (kod, wyj) = wykonaj(&argv)?;
        if kod == 0 && !wyj.is_empty() {
            for linia in wyj.lines() {
                let (nazwa, ram_s) = match linia.split_once('|') {
                    Some(x) => x,
                    None => (linia, ""),
                };
                let n_low = nazwa.to_lowercase();
                if n_low.contains("amd") || n_low.contains("radeon") {
                    let vram = if ram_s.trim().bytes().all(|b| b.is_ascii_digit()) && !ram_s.trim().is_empty() {
                        ram_s.trim().parse::<i64>().map(|n| n as f64 / 1024f64.powi(3)).unwrap_or(0.0)
                    } else {
                        0.0
                    };
                    return Ok(Some(("amd".into(), pytanie_strip(nazwa).into(), vram)));
                }
                if n_low.contains("intel") && (n_low.contains("arc") || n_low.contains("iris")) {
                    let vram = if ram_s.trim().bytes().all(|b| b.is_ascii_digit()) && !ram_s.trim().is_empty() {
                        ram_s.trim().parse::<i64>().map(|n| n as f64 / 1024f64.powi(3)).unwrap_or(0.0)
                    } else {
                        0.0
                    };
                    return Ok(Some(("intel".into(), pytanie_strip(nazwa).into(), vram)));
                }
            }
        }
    }
    Ok(None)
}

pub fn apple_wired_limit_mb(
    wykonaj: &mut dyn FnMut(&[String]) -> Result<(i32, String), BladL>,
) -> Result<i64, BladL> {
    let argv: Vec<String> = ["sysctl", "-n", "iogpu.wired_limit_mb"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let (kod, wyj) = wykonaj(&argv)?;
    if kod == 0 {
        let t = pytanie_strip(&wyj);
        if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(v) = t.parse::<i64>() {
                if v > 0 {
                    return Ok(v);
                }
            }
        }
    }
    Ok(0)
}

pub fn limit_gpu_apple(ram_gb: f64, wired_limit_mb: i64) -> f64 {
    if wired_limit_mb > 0 {
        return wired_limit_mb as f64 / 1024.0;
    }
    if ram_gb <= 0.0 {
        return 0.0;
    }
    ram_gb * if ram_gb <= 36.0 { 2.0 / 3.0 } else { 0.75 }
}

pub fn zapas_obliczen_apple(okno: i64, ub: i64) -> f64 {
    let ub_eff = if ub == 0 { 512 } else { ub.max(64) };
    1.0 + 0.5 * (ub_eff as f64 / 512.0)
        + (okno.max(0) as f64 * ub_eff as f64 * 5.0) / 1024f64.powi(3)
}

pub fn ub_z_argv(parametry: &[String], domyslne: i64) -> i64 {
    for flaga in ["-ub", "--ubatch-size"] {
        if let Some(idx) = parametry.iter().position(|x| x == flaga) {
            if idx + 1 < parametry.len() {
                if let Some(val) = parse_int_py(&parametry[idx + 1]) {
                    if val > 0 {
                        return val;
                    }
                }
            }
        }
    }
    domyslne
}

pub fn wykryj_sprzet<S: Swiat>(
    swiat: &mut S,
    system_arg: Option<&str>,
    arch_arg: Option<&str>,
    wykonaj: Option<&mut dyn FnMut(&[String]) -> Result<(i32, String), BladL>>,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Sprzet, BladL> {
    let sys_s = match system_arg {
        Some(s) if !s.is_empty() => s.to_owned(),
        _ => match swiat.sys_platform().as_str() {
            "win32" => "windows".into(),
            "darwin" => "macos".into(),
            _ => "linux".into(),
        },
    };
    let m = match arch_arg {
        Some(a) if !a.is_empty() => a.to_lowercase(),
        _ => {
            let masz = system::maszyna().to_lowercase();
            if masz.is_empty() { "x86_64".into() } else { masz }
        }
    };
    let arch_s = if m == "arm64" || m == "aarch64" { "arm64" } else { "x64" };
    let plat = format!("{sys_s}-{arch_s}");
    let ram = swiat.ram_gb(&sys_s)?;
    let mut domyslny = |argv: &[String]| wykonaj_cicho_rdzen(argv, 5.0, przerwanie);
    let mut fn_wykonaj: &mut dyn FnMut(&[String]) -> Result<(i32, String), BladL> =
        match wykonaj {
            Some(f) => f,
            None => &mut domyslny,
        };

    if sys_s == "macos" && arch_s == "arm64" {
        let wired_mb = apple_wired_limit_mb(fn_wykonaj)?;
        let limit_gb = limit_gpu_apple(ram, wired_mb);
        return Ok(Sprzet {
            system: sys_s,
            arch: arch_s.into(),
            platforma: plat,
            ram_gb: ram,
            gpu_typ: "apple".into(),
            gpu_nazwa: "Apple Silicon".into(),
            vram_gb: round_py_nd(limit_gb, 1),
            sterownik: String::new(),
            wired_limit_mb: wired_mb,
            vram_wolne_gb: 0.0,
        });
    }
    if let Some(nv) = wykryj_nvidia(fn_wykonaj)? {
        return Ok(Sprzet {
            system: sys_s,
            arch: arch_s.into(),
            platforma: plat,
            ram_gb: ram,
            gpu_typ: "nvidia".into(),
            gpu_nazwa: nv.0,
            vram_gb: nv.1,
            sterownik: nv.2,
            wired_limit_mb: 0,
            vram_wolne_gb: nv.3,
        });
    }
    if let Some(inne) = wykryj_inne_gpu(&sys_s, fn_wykonaj)? {
        return Ok(Sprzet {
            system: sys_s,
            arch: arch_s.into(),
            platforma: plat,
            ram_gb: ram,
            gpu_typ: inne.0,
            gpu_nazwa: inne.1,
            vram_gb: inne.2,
            sterownik: String::new(),
            wired_limit_mb: 0,
            vram_wolne_gb: 0.0,
        });
    }
    Ok(Sprzet {
        system: sys_s,
        arch: arch_s.into(),
        platforma: plat,
        ram_gb: ram,
        gpu_typ: "brak".into(),
        gpu_nazwa: String::new(),
        vram_gb: 0.0,
        sterownik: String::new(),
        wired_limit_mb: 0,
        vram_wolne_gb: 0.0,
    })
}

// ----------------------------------------------------------------------------------------------- dobór modelu i plan

fn pytanie_strip(s: &str) -> &str {
    system::py_strip(s)
}

pub fn wersja_sterownika(s: &str) -> i64 {
    let t = pytanie_strip(s);
    let mut n = String::new();
    for c in t.chars() {
        if c.is_ascii_digit() {
            n.push(c);
        } else {
            break;
        }
    }
    n.parse::<i64>().unwrap_or(0)
}

pub fn krotka_nazwa_gpu(sprzet: &Sprzet) -> String {
    if sprzet.gpu_typ == "brak" {
        return format!("CPU ({} GB RAM)", round_py_int(sprzet.ram_gb));
    }
    let nazwa = bez_prefix_gpu(&sprzet.gpu_nazwa);
    if sprzet.gpu_typ == "apple" {
        return format!("Apple Silicon {} GB", round_py_int(sprzet.ram_gb));
    }
    if sprzet.vram_gb >= 1.0 {
        let naz = if nazwa.is_empty() { sprzet.gpu_typ.to_uppercase() } else { nazwa };
        return format!("{naz} {} GB", round_py_int(sprzet.vram_gb));
    }
    if nazwa.is_empty() {
        sprzet.gpu_typ.to_uppercase()
    } else {
        nazwa
    }
}

fn dopasuj_prefiks_gpu(nazwa: &str, slowa: &[&str]) -> Option<usize> {
    let znaki: Vec<(usize, char)> = nazwa.char_indices().collect();
    let mut idx = 0;
    for slowo in slowa {
        let lc: Vec<char> = slowo.chars().collect();
        if idx + lc.len() > znaki.len() {
            return None;
        }
        for (k, c) in lc.iter().enumerate() {
            if znaki[idx + k].1.to_ascii_lowercase() != *c {
                return None;
            }
        }
        idx += lc.len();
        let start = idx;
        while idx < znaki.len() && system::py_isspace(znaki[idx].1) {
            idx += 1;
        }
        if idx == start {
            return None;
        }
    }
    Some(if idx < znaki.len() { znaki[idx].0 } else { nazwa.len() })
}

fn bez_prefix_gpu(nazwa: &str) -> String {
    for slowa in [&["nvidia", "geforce"][..], &["nvidia"][..], &["amd", "radeon"][..]] {
        if let Some(pozycja) = dopasuj_prefiks_gpu(nazwa, slowa) {
            return pytanie_strip(&nazwa[pozycja..]).to_owned();
        }
    }
    pytanie_strip(nazwa).to_owned()
}

pub fn format_gb(bajty: i64) -> (String, String) {
    let gb = bajty as f64 / 1e9;
    if gb >= 10.0 {
        let n = round_py_int(gb);
        return (format!("{n} GB"), format!("{n} GB"));
    }
    let pl = format!("{gb:.1}").replace('.', ",") + " GB";
    let en = format!("{gb:.1} GB");
    (pl, en)
}

pub fn format_rozmiar(bajty: i64) -> (String, String) {
    if bajty >= 1_000_000_000 {
        return format_gb(bajty);
    }
    if bajty >= 1_000_000 {
        let mb = format!("{} MB", round_py_int(bajty as f64 / 1e6));
        return (mb.clone(), mb);
    }
    let kb = format!("{} KB", round_py_int(bajty as f64 / 1e3).max(1));
    (kb.clone(), kb)
}

fn format_rozmiar_str(bajty: i64) -> (String, String) {
    format_rozmiar(bajty)
}

pub fn wybierz_pakiety_llama(sprzet: &Sprzet, narzedzia: &Value) -> (String, Vec<String>) {
    let plat = &sprzet.platforma;
    if sprzet.gpu_typ == "apple" && plat == "macos-arm64" {
        return ("metal".into(), vec!["llama-cpp".into()]);
    }
    if sprzet.gpu_typ == "nvidia" {
        let ster = wersja_sterownika(&sprzet.sterownik);
        let uzyj_12 = ster > 0
            && ster < 570
            && !platforma_brak(narzedzia, "llama-cpp-cuda12", plat);
        if uzyj_12 {
            return (
                "cuda".into(),
                vec!["llama-cpp-cuda12".into(), "llama-cpp-cudart12".into()],
            );
        }
        if !platforma_brak(narzedzia, "llama-cpp-cuda", plat) {
            return ("cuda".into(), vec!["llama-cpp-cuda".into(), "llama-cpp-cudart".into()]);
        }
    }
    if sprzet.gpu_typ == "amd" || sprzet.gpu_typ == "intel" {
        if !platforma_brak(narzedzia, "llama-cpp-vulkan", plat) {
            return ("vulkan".into(), vec!["llama-cpp-vulkan".into()]);
        }
    }
    ("cpu".into(), vec!["llama-cpp".into()])
}

fn platforma_brak(narzedzia: &Value, nazwa: &str, plat: &str) -> bool {
    let wpis = match get(narzedzia, nazwa) {
        Some(w) if truthy(w) => w,
        _ => return true,
    };
    let pliki = match get(wpis, "pliki") {
        Some(p) if truthy(p) => p,
        _ => return true,
    };
    let wart = match get(pliki, plat) {
        Some(w) if truthy(w) => w,
        _ => return true,
    };
    match wart {
        Value::Object(m) => m.contains_key("brak"),
        Value::String(s) => s.contains("brak"),
        Value::Array(lista) => lista.iter().any(|x| x.as_str() == Some("brak")),
        _ => false,
    }
}

pub fn parametry_modelu(model_id: &str, sprzet: &Sprzet) -> Vec<String> {
    let vram = vram_dla_modelu(sprzet);
    if model_id == "qwen4-35b-a3b" {
        if sprzet.gpu_typ == "apple" {
            return vec![
                "-ngl", "99", "-c", "131072", "-fa", "on", "-ctk", "q4_0", "-ctv", "q4_0",
                "-b", "2048", "-ub", "1024", "-np", "1", "--jinja", "--cache-ram", "0",
                "--temp", "1.0", "--top-p", "0.95", "--top-k", "20", "--min-p", "0.0",
            ]
            .into_iter()
            .map(String::from)
            .collect();
        }
        let moe = if vram < 15.5 { "20" } else if vram < 23.0 { "10" } else { "0" };
        let mut args: Vec<String> = vec![
            "-ot".into(),
            "per_layer_token_embd=CPU".into(),
            "-ngl".into(),
            "99".into(),
        ];
        if moe != "0" {
            args.push("--n-cpu-moe".into());
            args.push(moe.into());
        }
        args.extend(
            [
                "-c", "262144", "-fa", "on", "-ctk", "q4_0", "-ctv", "q4_0",
                "-b", "2048", "-ub", "1024", "-np", "1", "--jinja", "--cache-ram", "0",
                "--temp", "1.0", "--top-p", "0.95", "--top-k", "20", "--min-p", "0.0",
            ]
            .into_iter()
            .map(String::from),
        );
        return args;
    }
    if model_id == "qwen3-8b" {
        let ngl = if sprzet.gpu_typ == "apple" {
            "99".to_owned()
        } else if sprzet.gpu_typ != "brak" && sprzet.vram_gb >= 1.0 {
            let rozm_gib = 5027783488f64 / 1024f64.powi(3);
            if rozm_gib <= vram * 0.90 {
                "99".into()
            } else {
                let warstwy = 36i64;
                let udzial = (0.95f64).min(((vram * 0.75) / rozm_gib.max(0.1)).max(0.0));
                if udzial < 0.08 {
                    "0".into()
                } else {
                    round_py_int(udzial * warstwy as f64).max(1).to_string()
                }
            }
        } else {
            "0".into()
        };
        return vec![
            "-ngl".into(), ngl, "-fa".into(), "on".into(), "-np".into(), "1".into(), "--jinja".into(),
            "--temp".into(), "0.6".into(), "--top-p".into(), "0.95".into(), "--top-k".into(), "20".into(),
            "--min-p".into(), "0.0".into(),
        ];
    }
    let katalog = katalog_modeli();
    let wpis = get(&katalog, model_id).cloned().unwrap_or_else(|| json!({}));
    let ngl = if sprzet.gpu_typ == "apple" {
        "99".to_owned()
    } else if sprzet.gpu_typ != "brak" && sprzet.vram_gb >= 1.0 {
        let rozm_gib = get_int(&wpis, "rozmiar", 0) as f64 / 1024f64.powi(3);
        if rozm_gib > 0.0 && rozm_gib <= vram * 0.90 {
            "99".into()
        } else if rozm_gib > 0.0 && vram >= 2.0 {
            let warstwy = get(wpis, "meta")
                .and_then(|m| get_int_opt(m, "warstwy"))
                .filter(|&x| x > 0)
                .unwrap_or(36);
            let udzial = (0.95f64).min(((vram * 0.75) / rozm_gib.max(0.1)).max(0.0));
            if udzial < 0.08 {
                "0".into()
            } else {
                round_py_int(udzial * warstwy as f64).max(1).to_string()
            }
        } else {
            "0".into()
        }
    } else {
        "0".into()
    };
    vec![
        "-ngl".into(), ngl, "-fa".into(), "on".into(), "-np".into(), "1".into(), "--jinja".into(),
        "--temp".into(), "0.6".into(), "--top-p".into(), "0.95".into(), "--top-k".into(), "20".into(),
        "--min-p".into(), "0.0".into(),
    ]
}

pub fn model_miesci_sie(model_id: &str, sprzet: &Sprzet) -> bool {
    let katalog = katalog_modeli();
    let Some(m) = get(&katalog, model_id) else { return false };
    if model_id == "qwen4-35b-a3b" {
        if sprzet.gpu_typ == "apple" {
            return sprzet.ram_gb >= 46.0;
        }
        return sprzet.gpu_typ != "brak" && sprzet.vram_gb >= 11.0 && sprzet.ram_gb >= 30.0;
    }
    let meta = get(m, "meta");
    let rozmiar = get_int(m, "rozmiar", 0);
    if let Some(meta) = meta {
        if truthy(meta) && rozmiar > 0 {
            let k = kandydaci_okna(meta, rozmiar, sprzet, 512, true);
            return k.first().and_then(|x| get(x, "miesci_sie")).is_some_and(truthy);
        }
    }
    let min_ram = get_float(m, "min_ram_gb").filter(|x| *x != 0.0).unwrap_or(8.0);
    sprzet.ram_gb >= min_ram
}

pub fn mniejsze_modele(model_id: &str) -> Vec<String> {
    match KOLEJNOSC_MODELI.iter().position(|x| *x == model_id) {
        Some(i) => KOLEJNOSC_MODELI[i + 1..].iter().map(|s| (*s).to_owned()).collect(),
        None => Vec::new(),
    }
}

pub fn dobierz_model(sprzet: &Sprzet, wymuszony: &str) -> Result<Option<String>, BladL> {
    if !wymuszony.is_empty() {
        if !KOLEJNOSC_MODELI.contains(&wymuszony) {
            return Err(blad_i(
                "nieznany_model",
                format!(
                    "Nie znam modelu lokalnego {wymuszony}. Dostępne: {}.",
                    KOLEJNOSC_MODELI.join(", ")
                ),
                "",
            ));
        }
        return Ok(Some(wymuszony.to_owned()));
    }
    let kolejnosc: Vec<&str> = if sprzet.gpu_typ == "apple" {
        if sprzet.ram_gb >= 46.0 {
            return Ok(Some("qwen4-35b-a3b".into()));
        }
        if sprzet.ram_gb >= 15.0 {
            vec!["qwen3-8b", "qwen3-4b", "qwen3-1-7b"]
        } else {
            vec!["qwen3-4b", "qwen3-1-7b"]
        }
    } else if sprzet.gpu_typ != "brak" {
        if sprzet.vram_gb >= 11.0 && sprzet.ram_gb >= 30.0 {
            return Ok(Some("qwen4-35b-a3b".into()));
        }
        if vram_dla_modelu(sprzet) >= 5.5 && sprzet.ram_gb >= 11.0 {
            vec!["qwen3-8b", "qwen3-4b", "qwen3-1-7b"]
        } else {
            vec!["qwen3-4b", "qwen3-1-7b"]
        }
    } else {
        vec!["qwen3-4b", "qwen3-1-7b"]
    };
    for mid in kolejnosc {
        if model_miesci_sie(mid, sprzet) {
            return Ok(Some(mid.to_owned()));
        }
    }
    Ok(None)
}

pub fn plan_instalacji<S: Swiat>(
    swiat: &mut S,
    app: &Path,
    sprzet: Option<&Sprzet>,
    model_id: &str,
    u: Option<&sciezki::Uklad>,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Value, BladL> {
    let sprzet = match sprzet {
        Some(s) => s.clone(),
        None => swiat.wykryj_sprzet_hook()?,
    };
    let _ = przerwanie;
    let narz = manifest::wczytaj(app)?;
    let mod_all = manifest::modele(app)?;
    let wybrany = match dobierz_model(&sprzet, model_id)? {
        Some(m) => m,
        None => {
            let ram_txt = if sprzet.ram_gb > 0.0 {
                format!("{} GB RAM", round_py_int(sprzet.ram_gb))
            } else {
                "za mało pamięci".to_owned()
            };
            return Ok(json!({
                "mozliwy": false,
                "sprzet": sprzet.slownik(),
                "powod": format!("Ten komputer ma za mało pamięci ({ram_txt}) na sensowny model lokalny. Podłącz konto ChatGPT albo klucz API."),
                "powod_en": format!("This computer has too little memory ({ram_txt}) for a local model. Connect ChatGPT or an API key."),
                "zdanie": format!("Ten komputer ma za mało pamięci ({ram_txt}) na model lokalny. Wybierz ChatGPT albo klucz API."),
                "zdanie_en": format!("This computer has too little memory ({ram_txt}) for a local model. Pick ChatGPT or an API key."),
                "model": null,
                "pobranie_bajty": 0,
                "pakiety": [],
                "pliki_modelu": [],
            }));
        }
    };
    let (backend, nazwy_narz) = wybierz_pakiety_llama(&sprzet, &narz);
    let mut pakiety_plan: Vec<Value> = Vec::new();
    for n in &nazwy_narz {
        let p = match manifest::plik(&narz, n, &sprzet.platforma) {
            Ok(p) => p,
            Err(manifest::BladPliku::BrakNarzedzia(msg)) => {
                return Err(BladL::Rdzen(Blad::komunikat(Rodzaj::BrakNarzedzia, msg)));
            }
            Err(manifest::BladPliku::Wartosc(b)) => return Err(b.into()),
        };
        let wersja = manifest::wersja(&narz, n)?;
        let rozm = get_int(&p, "rozmiar", 0);
        pakiety_plan.push(json!({
            "nazwa": n,
            "wersja": wersja,
            "url": get_or_null(&p, "url"),
            "sha256": get_or_null(&p, "sha256"),
            "rozmiar": rozm,
            "format": get_or_null(&p, "format"),
        }));
    }
    let m_wpis = get(&mod_all, &wybrany)
        .cloned()
        .ok_or_else(|| BladL::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, wybrany.clone())))?;
    let katalog = katalog_modeli();
    let m_meta = get(&katalog, &wybrany).cloned().unwrap_or_else(|| json!({}));
    let pliki_mod: Vec<Value> = get(&m_wpis, "pliki")
        .and_then(|x| x.as_array())
        .map(|lista| {
            lista
                .iter()
                .map(|x| {
                    json!({
                        "cel": get_or_null(x, "cel"),
                        "url": get_or_null(x, "url"),
                        "sha256": get_or_null(x, "sha256"),
                        "rozmiar": get_int(x, "rozmiar", 0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let sum_pak: i64 = pakiety_plan.iter().map(|p| get_int(p, "rozmiar", 0)).sum();
    let sum_mod: i64 = pliki_mod.iter().map(|p| get_int(p, "rozmiar", 0)).sum();
    let razem_b = sum_pak + sum_mod;
    let (gb_pl, gb_en) = format_gb(razem_b);
    let sprzet_et = krotka_nazwa_gpu(&sprzet);
    let parametry = parametry_modelu(&wybrany, &sprzet);
    let mut zainstalowany = false;
    if let Some(u) = u {
        let kat_mod = swiat.modele_katalog(&u.jarvo_dane().join("models"), &m_wpis)?;
        let bin = zlacz_wiele(&u.program, &["narzedzia", &nazwy_narz[0]]);
        zainstalowany = swiat.modele_gotowy(&kat_mod, &m_wpis)?
            && znajdz_binarke_w(swiat, &bin)?.is_some();
    }
    Ok(json!({
        "mozliwy": true,
        "sprzet": sprzet.slownik(),
        "backend": backend,
        "model": {
            "id": wybrany,
            "nazwa": get_or_null(&m_meta, "nazwa"),
            "nazwa_pelna": get_or_null(&m_meta, "nazwa_pelna"),
            "katalog": get_or_null(&m_wpis, "katalog"),
            "glowny_plik": get_or_null(&m_meta, "glowny_plik"),
            "kontekst": get_or_null(&m_meta, "kontekst"),
            "pliki": pliki_mod.len(),
        },
        "pakiety": pakiety_plan,
        "pliki_modelu": pliki_mod,
        "pobranie_bajty": razem_b,
        "pobranie_tekst": gb_pl,
        "pobranie_tekst_en": gb_en,
        "zdanie": format!("{sprzet_et}: {}, pobiorę {gb_pl}", get_str(&m_meta, "nazwa")),
        "zdanie_en": format!("{sprzet_et}: {}, I will download {gb_en}", get_str(&m_meta, "nazwa")),
        "parametry": parametry,
        "port": PORT,
        "adres": ADRES,
        "zainstalowany": zainstalowany,
    }))
}

// ----------------------------------------------------------------------------------------------- Hugging Face

pub fn bezpieczna_sciezka_hf(sciezka: &str) -> bool {
    if sciezka.is_empty()
        || sciezka.starts_with('/')
        || sciezka.contains('\\')
        || sciezka.chars().any(|c| (c as u32) < 32)
    {
        return false;
    }
    sciezka
        .split('/')
        .all(|c| !c.is_empty() && c != "." && c != "..")
}

pub fn waliduj_czlon_hf(wartosc: &str, wzor: fn(&str) -> bool) -> bool {
    !wartosc.is_empty()
        && wartosc != "."
        && wartosc != ".."
        && !wartosc.contains("..")
        && wzor(wartosc)
}

fn wzor_nazwa_hf(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(pierwszy) = chars.next() else { return false };
    if !(pierwszy.is_ascii_alphanumeric()) {
        return false;
    }
    let reszta: Vec<char> = chars.collect();
    reszta.len() <= 127
        && reszta
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn wzor_rew_hf(s: &str) -> bool {
    let n = s.chars().count();
    (1..=128).contains(&n)
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn wzor_kwant_arg_hf(s: &str) -> bool {
    let n = s.chars().count();
    (1..=64).contains(&n)
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = (b[i + 1] as char).to_digit(16);
            let l = (b[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (h, l) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn percent_encode(s: &str, safe: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        let c = *b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '~') || (c.is_ascii() && safe.contains(c)) {
            out.push(c);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

#[derive(Debug)]
struct UrlCzesci {
    scheme: String,
    hostname: String,
    port: Option<i64>,
    ma_uzytkownika: bool,
    path: String,
}

fn urlsplit_prosty(url: &str) -> Result<UrlCzesci, ()> {
    let (scheme, reszta) = url.split_once("://").ok_or(())?;
    let bez_fragmentu = reszta.split('#').next().unwrap_or("");
    let bez_query = bez_fragmentu.split('?').next().unwrap_or("");
    let (authority, path) = match bez_query.find('/') {
        Some(i) => (&bez_query[..i], &bez_query[i..]),
        None => (bez_query, ""),
    };
    let (userinfo, hostport) = match authority.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, authority),
    };
    let ma_uzytkownika = userinfo.is_some_and(|u| !u.is_empty());
    let (host, port_s) = if hostport.starts_with('[') {
        let end = hostport.find(']').ok_or(())?;
        let host = &hostport[1..end];
        let reszta = &hostport[end + 1..];
        let port_s = if let Some(r) = reszta.strip_prefix(':') { Some(r) } else if reszta.is_empty() { None } else { return Err(()) };
        (host, port_s)
    } else {
        match hostport.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        }
    };
    let port = match port_s {
        None => None,
        Some(p) => {
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err(());
            }
            Some(p.parse::<i64>().map_err(|_| ())?)
        }
    };
    Ok(UrlCzesci {
        scheme: scheme.to_lowercase(),
        hostname: host.to_lowercase(),
        port,
        ma_uzytkownika,
        path: path.to_owned(),
    })
}

pub fn parsuj_link_hf(tekst: &str) -> Result<SpecHF, BladL> {
    let blad_link = || {
        blad_i(
            "zly_link_hf",
            "Podaj link https://huggingface.co/autor/repo, link do pliku .gguf albo skrót autor/repo (np. Qwen/Qwen3-8B-GGUF:Q4_K_M).",
            "Enter an https://huggingface.co/owner/repo link, a .gguf file link, or owner/repo (e.g. Qwen/Qwen3-8B-GGUF:Q4_K_M).",
        )
    };
    let t = pytanie_strip(tekst);
    if t.is_empty()
        || char_len(t) > 300
        || t.chars().any(|c| system::py_isspace(c) || (c as u32) < 32)
    {
        return Err(blad_link());
    }
    let mut org = String::new();
    let mut repo = String::new();
    let mut kwant = String::new();
    let mut plik = String::new();
    let mut rewizja = "main".to_owned();

    if t.contains("://") {
        let p = urlsplit_prosty(t).map_err(|_| blad_link())?;
        if p.scheme != "https"
            || p.hostname != HF_HOST
            || !(p.port.is_none() || p.port == Some(443))
            || p.ma_uzytkownika
        {
            return Err(blad_i(
                "tylko_hf_https",
                "Obsługuję tylko adresy z huggingface.co przez https (albo skrót autor/repo).",
                "Only https links from huggingface.co (or owner/repo) are supported.",
            ));
        }
        let czesci: Vec<String> = p
            .path
            .split('/')
            .filter(|c| !c.is_empty())
            .map(percent_decode)
            .collect();
        if czesci.len() < 2
            || czesci.iter().any(|c| {
                c == "." || c == ".." || c.contains('\\') || c.chars().any(|x| (x as u32) < 32)
            })
        {
            return Err(blad_link());
        }
        if HF_NIE_MODEL.contains(&czesci[0].to_lowercase().as_str()) {
            return Err(blad_i(
                "zly_link_hf",
                "To nie jest repozytorium modelu na Hugging Face. Wklej adres repozytorium albo pliku .gguf.",
                "This is not a Hugging Face model repository. Paste a model repository or .gguf file link.",
            ));
        }
        org = czesci[0].clone();
        repo = czesci[1].clone();
        if czesci.len() == 2 {
            if let Some((r, k)) = repo.split_once(':') {
                repo = r.to_owned();
                kwant = k.to_owned();
                if kwant.is_empty() {
                    return Err(blad_link());
                }
            }
        } else if (czesci[2] == "resolve" || czesci[2] == "blob") && czesci.len() >= 5 {
            rewizja = czesci[3].clone();
            plik = czesci[4..].join("/");
            let nazwa_p = basename(&plik).to_lowercase();
            if !(nazwa_p.ends_with(".gguf")
                || nazwa_p.ends_with(".safetensors")
                || nazwa_p == "config.json")
            {
                return Err(blad_i(
                    "zly_link_hf",
                    "Ten link wskazuje plik bez rozszerzenia .gguf ani .safetensors.",
                    "This link points to a file without the .gguf or .safetensors extension.",
                ));
            }
        } else if czesci[2] == "tree" && czesci.len() >= 4 {
            rewizja = czesci[3].clone();
            if czesci.len() > 4 {
                let ostatni = czesci.last().unwrap();
                if waliduj_czlon_hf(ostatni, wzor_kwant_arg_hf) {
                    kwant = ostatni.clone();
                }
            }
        } else {
            return Err(blad_link());
        }
    } else {
        let low = t.to_lowercase();
        if low.starts_with("http:")
            || low.starts_with("https:")
            || low.starts_with("ftp:")
            || low.starts_with("file:")
            || low.starts_with("huggingface.co/")
            || low.starts_with("www.")
        {
            return Err(blad_i(
                "tylko_hf_https",
                "Obsługuję tylko adresy z huggingface.co przez https (albo skrót autor/repo).",
                "Only https links from huggingface.co (or owner/repo) are supported.",
            ));
        }
        if t.matches('/').count() != 1 {
            return Err(blad_link());
        }
        let (o, reszta) = t.split_once('/').unwrap();
        if HF_NIE_MODEL.contains(&o.to_lowercase().as_str()) || o.contains(':') {
            return Err(blad_link());
        }
        org = o.to_owned();
        if let Some((r, k)) = reszta.split_once(':') {
            repo = r.to_owned();
            kwant = k.to_owned();
            if kwant.is_empty() {
                return Err(blad_link());
            }
        } else {
            repo = reszta.to_owned();
        }
    }
    if !waliduj_czlon_hf(&org, wzor_nazwa_hf) || !waliduj_czlon_hf(&repo, wzor_nazwa_hf) {
        return Err(blad_link());
    }
    if !waliduj_czlon_hf(&rewizja, wzor_rew_hf) {
        return Err(blad_link());
    }
    if !kwant.is_empty() && !waliduj_czlon_hf(&kwant, wzor_kwant_arg_hf) {
        return Err(blad_link());
    }
    if !plik.is_empty() && !bezpieczna_sciezka_hf(&plik) {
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

pub fn czy_przekierowanie_hf_ok(url: &str) -> bool {
    match urlsplit_prosty(url) {
        Ok(p) => p.scheme == "https" && p.hostname == HF_HOST && (p.port.is_none() || p.port == Some(443)),
        Err(_) => false,
    }
}

pub fn pobierz_json_hf<S: Swiat>(
    swiat: &mut S,
    url: &str,
    spec: &SpecHF,
    timeout: f64,
    pobierz_json: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>>,
) -> Result<Value, BladL> {
    if let Some(cb) = pobierz_json {
        return cb(url);
    }
    let agent = swiat.pobieracz_agent()?;
    let naglowki = vec![
        ("User-Agent".to_owned(), agent),
        ("Accept".to_owned(), "application/json".to_owned()),
    ];
    let surowe = match swiat.http_get_json(url, &naglowki, timeout, HF_ODPOWIEDZ_MAKS, true) {
        Ok(d) => d,
        Err(BladHttp::Http { kod, .. }) => {
            if kod == 401 || kod == 403 {
                return Err(blad_i(
                    "hf_wymaga_logowania",
                    "To repozytorium wymaga logowania na Hugging Face (w tej wersji pobieram tylko publiczne modele).",
                    "This repository requires Hugging Face sign-in (this version downloads public models only).",
                ));
            }
            if kod == 404 {
                return Err(blad_i(
                    "hf_nie_znaleziono",
                    format!("Nie znalazłem repozytorium {} na Hugging Face.", spec.repo_id()),
                    format!("Repository {} was not found on Hugging Face.", spec.repo_id()),
                ));
            }
            return Err(blad_i(
                "hf_blad_polaczenia",
                format!("Hugging Face zwrócił błąd HTTP {kod}. Spróbuj za chwilę."),
                format!("Hugging Face returned HTTP {kod}. Try again in a moment."),
            ));
        }
        Err(BladHttp::Polaczenie { powod, .. }) => {
            let szcz = skroc(&powod, 120);
            return Err(blad_i(
                "hf_blad_polaczenia",
                format!("Nie udało się połączyć z Hugging Face ({szcz})."),
                format!("Could not connect to Hugging Face ({szcz})."),
            ));
        }
        Err(BladHttp::Przerwane) => return Err(BladL::Przerwane),
    };
    if surowe.len() > HF_ODPOWIEDZ_MAKS_POPRAWKA {
        return Err(blad_i(
            "hf_blad_polaczenia",
            "Odpowiedź z Hugging Face jest zbyt duża.",
            "Response from Hugging Face is too large.",
        ));
    }
    let tekst = match std::str::from_utf8(&surowe) {
        Ok(t) => t,
        Err(_) => {
            return Err(blad_i(
                "hf_blad_polaczenia",
                "Hugging Face zwrócił nieczytelne dane.",
                "Hugging Face returned unreadable data.",
            ));
        }
    };
    serde_json::from_str::<Value>(tekst).map_err(|_| {
        blad_i(
            "hf_blad_polaczenia",
            "Hugging Face zwrócił nieczytelne dane.",
            "Hugging Face returned unreadable data.",
        )
    })
}

const HF_ODPOWIEDZ_MAKS_POPRAWKA: usize = HF_ODPOWIEDZ_MAKS;

pub fn pobierz_drzewo_hf<S: Swiat>(
    swiat: &mut S,
    spec: &SpecHF,
    timeout: f64,
    pobierz_json: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>>,
) -> Result<Vec<Value>, BladL> {
    let url = format!(
        "https://{}/api/models/{}/{}/tree/{}?recursive=1",
        HF_HOST,
        percent_encode(&spec.org, ""),
        percent_encode(&spec.repo, ""),
        percent_encode(&spec.rewizja, "")
    );
    let dane = pobierz_json_hf(swiat, &url, spec, timeout, pobierz_json)?;
    let Some(lista) = dane.as_array() else {
        return Err(blad_i(
            "hf_blad_polaczenia",
            "Nieoczekiwana odpowiedź API Hugging Face.",
            "Unexpected Hugging Face API response.",
        ));
    };
    Ok(lista.iter().filter(|w| w.is_object()).cloned().collect())
}

pub fn url_pliku_hf(spec: &SpecHF, sciezka: &str) -> String {
    format!(
        "https://{}/{}/{}/resolve/{}/{}",
        HF_HOST,
        percent_encode(&spec.org, ""),
        percent_encode(&spec.repo, ""),
        percent_encode(&spec.rewizja, ""),
        percent_encode(sciezka, "/")
    )
}

pub fn pobierz_config_hf<S: Swiat>(
    swiat: &mut S,
    spec: &SpecHF,
    sciezka: &str,
    timeout: f64,
    pobierz_json: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>>,
) -> Result<Value, BladL> {
    let url = swiat.url_pliku_hf_hook(spec, sciezka)?;
    match pobierz_json_hf(swiat, &url, spec, timeout, pobierz_json) {
        Ok(dane) => Ok(if dane.is_object() { dane } else { json!({}) }),
        Err(BladL::Przerwane) => Err(BladL::Przerwane),
        Err(_) => Ok(json!({})),
    }
}

pub fn pobierz_meta_repo_hf<S: Swiat>(
    swiat: &mut S,
    spec: &SpecHF,
    timeout: f64,
    pobierz_json: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>>,
) -> Result<Value, BladL> {
    let url = format!(
        "https://{}/api/models/{}/{}",
        HF_HOST,
        percent_encode(&spec.org, ""),
        percent_encode(&spec.repo, "")
    );
    match pobierz_json_hf(swiat, &url, spec, timeout, pobierz_json) {
        Ok(dane) => Ok(if dane.is_object() { dane } else { json!({}) }),
        Err(BladL::Przerwane) => Err(BladL::Przerwane),
        Err(_) => Ok(json!({})),
    }
}

pub fn czy_moe(nazwa_repo: &str, nazwa_pliku: &str) -> bool {
    let tekst = format!("{nazwa_repo} {nazwa_pliku}");
    let bytes = tekst.as_bytes();
    let low: Vec<char> = tekst.chars().map(|c| c.to_ascii_lowercase()).collect();
    let _ = bytes;
    let n = low.len();
    let delimiter = |c: char| matches!(c, '-' | '_' | '.' | '/');
    let mut i = 0;
    while i < n {
        if i > 0 && !delimiter(low[i - 1]) {
            i += 1;
            continue;
        }
        if let Some(len) = dopasuj_moe(&low[i..]) {
            let koniec = i + len;
            if koniec == n || delimiter(low[koniec]) {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn dopasuj_moe(s: &[char]) -> Option<usize> {
    // a<digits>[.<digits>]b | <digits>x<digits>[.<digits>]b | <digits>e | moe | mixtral | gpt-oss
    for (lit, len) in [("moe", 3usize), ("mixtral", 7), ("gpt-oss", 7)] {
        if s.len() >= len && s[..len].iter().collect::<String>() == lit {
            return Some(len);
        }
    }
    let mut i = 0;
    if s.first() == Some(&'a') {
        i = 1;
        let start = i;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
        if i < s.len() && s[i] == '.' {
            let p = i + 1;
            let mut j = p;
            while j < s.len() && s[j].is_ascii_digit() {
                j += 1;
            }
            if j > p {
                i = j;
            }
        }
        if i < s.len() && s[i] == 'b' {
            return Some(i + 1);
        }
        return None;
    }
    if s.first().is_some_and(|c| c.is_ascii_digit()) {
        let mut i = 0;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
        }
        if i < s.len() && s[i] == 'x' {
            let p = i + 1;
            let mut j = p;
            while j < s.len() && s[j].is_ascii_digit() {
                j += 1;
            }
            if j > p {
                i = j;
                if i < s.len() && s[i] == '.' {
                    let q = i + 1;
                    let mut k = q;
                    while k < s.len() && s[k].is_ascii_digit() {
                        k += 1;
                    }
                    if k > q {
                        i = k;
                    }
                }
                if i < s.len() && s[i] == 'b' {
                    return Some(i + 1);
                }
            }
        }
        if i < s.len() && s[i] == 'e' {
            return Some(i + 1);
        }
    }
    None
}

fn znajdz_kwant(s: &str) -> Option<String> {
    let low: Vec<char> = s.chars().map(|c| c.to_ascii_lowercase()).collect();
    let orig: Vec<char> = s.chars().collect();
    let delimiter = |c: char| matches!(c, '-' | '_' | '.' | ' ' | '/');
    let mut i = 0;
    while i < low.len() {
        if i > 0 && !delimiter(low[i - 1]) {
            i += 1;
            continue;
        }
        if let Some(len) = dopasuj_kwant(&low[i..]) {
            let koniec = i + len;
            if koniec == low.len() || delimiter(low[koniec]) {
                let tekst: String = orig[i..koniec].iter().collect();
                return Some(tekst.to_uppercase());
            }
        }
        i += 1;
    }
    None
}

fn dopasuj_kwant(s: &[char]) -> Option<usize> {
    // (?:UD-)?(?:IQ[1-4]_(?:XXS|XS|S|M|NL)|Q[2-8]_(?:K_(?:XXS|XS|S|M|L|XL)|K|0|1)|TQ[12]_0|MXFP4(?:_MOE)?|BF16|F16|F32)
    if s.len() >= 3 && s[0] == 'u' && s[1] == 'd' && s[2] == '-' {
        if let Some(len) = dopasuj_kwant_bez_ud(&s[3..]) {
            return Some(3 + len);
        }
    }
    dopasuj_kwant_bez_ud(s)
}

fn dopasuj_kwant_bez_ud(s: &[char]) -> Option<usize> {
    let lit = |s: &[char], w: &str| -> bool {
        let wc: Vec<char> = w.chars().collect();
        s.len() >= wc.len() && s[..wc.len()] == wc[..]
    };
    if lit(s, "bf16") {
        return Some(4);
    }
    if lit(s, "f16") {
        return Some(3);
    }
    if lit(s, "f32") {
        return Some(3);
    }
    if lit(s, "mxfp4") {
        if lit(s, "mxfp4_moe") {
            return Some(9);
        }
        return Some(5);
    }
    if lit(s, "tq1_0") || lit(s, "tq2_0") {
        return Some(5);
    }
    if s.len() >= 3 && s[0] == 'i' && s[1] == 'q' && ('1'..='4').contains(&s[2]) && s.len() >= 4 && s[3] == '_' {
        let reszta = &s[4..];
        for suf in ["xxs", "xs", "s", "m", "nl"] {
            if lit(reszta, suf) {
                return Some(4 + suf.chars().count());
            }
        }
    }
    if s.len() >= 3 && s[0] == 'q' && ('2'..='8').contains(&s[1]) && s[2] == '_' {
        let reszta = &s[3..];
        if lit(reszta, "k_xxs") {
            return Some(3 + 5);
        }
        if lit(reszta, "k_xs") {
            return Some(3 + 4);
        }
        if lit(reszta, "k_s") {
            return Some(3 + 3);
        }
        if lit(reszta, "k_m") {
            return Some(3 + 3);
        }
        if lit(reszta, "k_l") {
            return Some(3 + 3);
        }
        if lit(reszta, "k_xl") {
            return Some(3 + 4);
        }
        if lit(reszta, "k") {
            return Some(4);
        }
        if lit(reszta, "0") || lit(reszta, "1") {
            return Some(4);
        }
    }
    None
}

pub fn wykryj_kwantyzacje(sciezka: &str) -> String {
    let nazwa = basename(sciezka);
    let rdzen = bez_gguf(nazwa);
    if let Some(m) = znajdz_kwant(&rdzen) {
        return m;
    }
    if let Some((kat, _)) = sciezka.rsplit_once('/') {
        if let Some(m) = znajdz_kwant(kat) {
            return m;
        }
    }
    rdzen
}

pub fn wybierz_mmproj(kandydaci: &[Value]) -> Option<Value> {
    if kandydaci.is_empty() {
        return None;
    }
    let waga = |p: &Value| -> (i64, i64) {
        let n = basename(&get_str(p, "cel")).to_lowercase();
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
        (prio, get_int(p, "rozmiar", 0))
    };
    let mut najlepszy: Option<&Value> = None;
    let mut najlepsza_waga: Option<(i64, i64)> = None;
    for p in kandydaci {
        let w = waga(p);
        if najlepsza_waga.is_none_or(|nw| w < nw) {
            najlepsza_waga = Some(w);
            najlepszy = Some(p);
        }
    }
    najlepszy.cloned()
}

fn podzial_hf(sciezka: &str) -> Option<(String, i64, i64)> {
    let low = sciezka.to_lowercase();
    if !low.ends_with(".gguf") {
        return None;
    }
    let baza_tekst = &sciezka[..sciezka.len() - 5];
    // ...-<5 cyfr>-of-<5 cyfr>
    if baza_tekst.len() < 14 {
        return None;
    }
    let (przed_ile, ile_s) = baza_tekst.rsplit_once("-of-")?;
    if ile_s.len() != 5 || !ile_s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (baza, nr_s) = przed_ile.rsplit_once('-')?;
    if nr_s.len() != 5 || !nr_s.bytes().all(|b| b.is_ascii_digit()) || baza.is_empty() {
        return None;
    }
    Some((
        baza.to_owned(),
        nr_s.parse::<i64>().ok()?,
        ile_s.parse::<i64>().ok()?,
    ))
}

pub fn grupuj_pliki_hf<S: Swiat>(
    swiat: &mut S,
    wpisy: &[Value],
    spec: &SpecHF,
) -> Result<(Vec<Value>, Option<Value>), BladL> {
    let mut mmproj_kandydaci: Vec<Value> = Vec::new();
    let mut pojedyncze: Vec<Value> = Vec::new();
    let mut dzielone: Vec<(String, Vec<(i64, i64, Value)>)> = Vec::new();
    let mut bylo_gguf_bez_sha = false;

    for w in wpisy {
        let typ = get(w, "type");
        if typ.is_some_and(|t| !t.is_null() && t.as_str() != Some("file")) {
            continue;
        }
        let sciezka = value_str(get(w, "path"));
        if !sciezka.to_lowercase().ends_with(".gguf") || !bezpieczna_sciezka_hf(&sciezka) {
            continue;
        }
        let nazwa_low = basename(&sciezka).to_lowercase();
        if nazwa_low.contains("imatrix") {
            continue;
        }
        let lfs = get(w, "lfs").filter(|x| x.is_object()).cloned().unwrap_or_else(|| json!({}));
        let sha = get_str(&lfs, "oid").trim().to_lowercase();
        if !(sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())) {
            bylo_gguf_bez_sha = true;
            continue;
        }
        let rozm = get_int(&lfs, "size", 0);
        let rozm = if rozm != 0 { rozm } else { get_int(w, "size", 0) };
        if rozm <= 0 {
            continue;
        }
        let url = swiat.url_pliku_hf_hook(spec, &sciezka)?;
        let rekord = json!({
            "cel": sciezka,
            "url": url,
            "sha256": sha,
            "rozmiar": rozm,
        });
        if nazwa_low.contains("mmproj") {
            if !spec.plik.is_empty() && sciezka == spec.plik {
                return Err(blad_i(
                    "hf_tylko_mmproj",
                    "Ten link wskazuje plik mmproj (projektor obrazu), a nie sam model. Wklej adres repozytorium albo głównego pliku GGUF.",
                    "This link points to an mmproj vision file, not the model itself. Paste the repository or main GGUF link.",
                ));
            }
            mmproj_kandydaci.push(rekord);
            continue;
        }
        if let Some((baza, nr, ile)) = podzial_hf(&sciezka) {
            if let Some((_, lista)) = dzielone.iter_mut().find(|(b, _)| *b == baza) {
                lista.push((nr, ile, rekord));
            } else {
                dzielone.push((baza, vec![(nr, ile, rekord)]));
            }
        } else {
            pojedyncze.push(rekord);
        }
    }
    let mmproj = wybierz_mmproj(&mmproj_kandydaci);
    let mut warianty: Vec<Value> = Vec::new();

    let mut dodaj_wariant = |baza_sciezki: &str, czesci: &[Value]| {
        if czesci.is_empty() {
            return;
        }
        let glowny = get_str(&czesci[0], "cel");
        let rozm_mod: i64 = czesci.iter().map(|p| get_int(p, "rozmiar", 0)).sum();
        let rozm_mm = mmproj.as_ref().map_or(0, |m| get_int(m, "rozmiar", 0));
        let mut pliki_wszystkie: Vec<Value> = czesci.to_vec();
        if let Some(mm) = &mmproj {
            pliki_wszystkie.push(mm.clone());
        }
        let kwant = wykryj_kwantyzacje(baza_sciezki);
        warianty.push(json!({
            "baza": baza_sciezki,
            "kwantyzacja": kwant,
            "pliki": pliki_wszystkie,
            "glowny_plik": glowny,
            "mmproj_plik": mmproj.as_ref().map_or(String::new(), |m| get_str(m, "cel")),
            "czesci": czesci.len(),
            "ma_wizje": mmproj.is_some(),
            "moe": czy_moe(&spec.repo, &glowny),
            "rozmiar_modelu": rozm_mod,
            "rozmiar_mmproj": rozm_mm,
            "rozmiar": rozm_mod + rozm_mm,
        }));
    };

    for rek in &pojedyncze {
        dodaj_wariant(&bez_gguf(&get_str(rek, "cel")), std::slice::from_ref(rek));
    }
    for (baza, mut elementy) in dzielone {
        elementy.sort_by_key(|x| x.0);
        if elementy.is_empty() {
            continue;
        }
        let ile = elementy[0].1;
        let dobre = ile >= 2
            && elementy.len() == ile as usize
            && elementy.iter().all(|x| x.1 == ile)
            && elementy.iter().enumerate().all(|(i, x)| x.0 == i as i64 + 1);
        if !dobre {
            continue;
        }
        let czesci: Vec<Value> = elementy.into_iter().map(|x| x.2).collect();
        dodaj_wariant(&baza, &czesci);
    }
    if warianty.is_empty() {
        if bylo_gguf_bez_sha_flag(bylo_gguf_bez_sha) {
            return Err(blad_i(
                "hf_brak_sha256",
                format!("Pliki GGUF w repozytorium {} nie mają sumy kontrolnej sha256 (LFS).", spec.repo_id()),
                format!("GGUF files in {} have no sha256 (LFS) checksum.", spec.repo_id()),
            ));
        }
        return Err(blad_i(
            "hf_brak_gguf",
            format!("W repozytorium {} nie znalazłem żadnych plików GGUF.", spec.repo_id()),
            format!("No GGUF files were found in {}.", spec.repo_id()),
        ));
    }
    warianty.sort_by(|a, b| {
        let ra = get_int(a, "rozmiar", 0);
        let rb = get_int(b, "rozmiar", 0);
        ra.cmp(&rb)
            .then_with(|| get_str(a, "kwantyzacja").cmp(&get_str(b, "kwantyzacja")))
            .then_with(|| get_str(a, "glowny_plik").cmp(&get_str(b, "glowny_plik")))
    });
    let mut licznik: HashMap<String, i64> = HashMap::new();
    for w in &warianty {
        *licznik.entry(get_str(w, "kwantyzacja")).or_insert(0) += 1;
    }
    for w in &mut warianty {
        let k = get_str(w, "kwantyzacja");
        let id = if licznik.get(&k) == Some(&1) {
            k
        } else {
            basename(&get_str(w, "baza")).to_owned()
        };
        if let Some(m) = w.as_object_mut() {
            m.insert("id".into(), Value::String(id));
        }
    }
    Ok((warianty, mmproj))
}

fn bylo_gguf_bez_sha_flag(b: bool) -> bool {
    b
}

pub fn bity_kwantyzacji(nazwa: &str) -> i64 {
    let n = nazwa.to_uppercase();
    let chars: Vec<char> = n.chars().collect();
    // (?:^|[^A-Z])I?Q(\d+)
    for i in 0..chars.len() {
        let przed = if i == 0 { None } else { Some(chars[i - 1]) };
        if przed.is_none_or(|c| !c.is_ascii_uppercase()) {
            let mut j = i;
            if j < chars.len() && chars[j] == 'I' {
                j += 1;
            }
            if j < chars.len() && chars[j] == 'Q' {
                let start = j + 1;
                let mut k = start;
                while k < chars.len() && chars[k].is_ascii_digit() {
                    k += 1;
                }
                if k > start {
                    let s: String = chars[start..k].iter().collect();
                    if let Ok(v) = s.parse::<i64>() {
                        return v;
                    }
                }
            }
        }
    }
    // (\d+)\s*BIT
    for i in 0..chars.len() {
        if chars[i].is_ascii_digit() && (i == 0 || !chars[i - 1].is_ascii_digit()) {
            let mut k = i;
            while k < chars.len() && chars[k].is_ascii_digit() {
                k += 1;
            }
            let start = i;
            let mut j = k;
            while j < chars.len() && system::py_isspace(chars[j]) {
                j += 1;
            }
            if j + 3 <= chars.len() && chars[j..j + 3] == ['B', 'I', 'T'] {
                let s: String = chars[start..k].iter().collect();
                if let Ok(v) = s.parse::<i64>() {
                    return v;
                }
            }
        }
    }
    // B?F(\d+)
    for i in 0..chars.len() {
        let mut j = i;
        if chars[j] == 'B' {
            j += 1;
        }
        if j < chars.len() && chars[j] == 'F' {
            let start = j + 1;
            let mut k = start;
            while k < chars.len() && chars[k].is_ascii_digit() {
                k += 1;
            }
            if k > start {
                let s: String = chars[start..k].iter().collect();
                if let Ok(v) = s.parse::<i64>() {
                    return v;
                }
            }
        }
    }
    0
}

pub fn wybor_kwantyzacji(grupa: &[Value]) -> Value {
    let lekkie: Vec<&Value> = grupa
        .iter()
        .filter(|x| {
            let nazwa = {
                let k = get(x, "kwantyzacja");
                if k.is_some_and(truthy) {
                    value_str(k)
                } else {
                    value_str(get(x, "id"))
                }
            };
            let b = bity_kwantyzacji(&nazwa);
            b > 0 && b <= 4
        })
        .collect();
    let wybrane: Vec<&Value> = if lekkie.is_empty() {
        grupa.iter().collect()
    } else {
        lekkie
    };
    let mut najlepszy: Option<&Value> = None;
    let mut najlepszy_rozmiar = i64::MIN;
    for x in wybrane {
        let r = get_int(x, "rozmiar", 0);
        if najlepszy.is_none() || r > najlepszy_rozmiar {
            najlepszy_rozmiar = r;
            najlepszy = Some(x);
        }
    }
    najlepszy.cloned().unwrap_or_else(|| json!({}))
}

pub fn ocen_kwantyzacje_hf(kwantyzacje: &[Value], sprzet: &Sprzet) -> (Vec<Value>, Value) {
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
    let mut ocenione: Vec<Value> = Vec::new();
    for w in kwantyzacje {
        let rozm = get_int(w, "rozmiar", 0);
        let rozm_gib = rozm as f64 / 1024f64.powi(3);
        let (r_pl, r_en) = format_rozmiar_str(rozm);
        let (miesci, zapas, tryb, et_pl, et_en): (bool, bool, &str, &str, &str) =
            if glowny_zapas > 0.0 && rozm_gib <= glowny_zapas {
                if glowny_tryb == "gpu" {
                    (true, true, glowny_tryb, "Mieści się", "Fits")
                } else {
                    (true, true, glowny_tryb, "Mieści się (CPU)", "Fits (CPU)")
                }
            } else if glowny_maks > 0.0 && rozm_gib <= glowny_maks {
                if glowny_tryb == "gpu" {
                    (true, false, glowny_tryb, "Na styk", "Tight fit")
                } else {
                    (true, false, glowny_tryb, "Na styk (CPU)", "Tight fit (CPU)")
                }
            } else if hybryda_zapas > 0.0 && rozm_gib <= hybryda_zapas {
                (true, true, "gpu+ram", "GPU + RAM", "GPU + RAM")
            } else if hybryda_maks > 0.0 && rozm_gib <= hybryda_maks {
                (true, false, "gpu+ram", "GPU + RAM (na styk)", "GPU + RAM (tight)")
            } else {
                (false, false, "za_duzy", "Za duży", "Too large")
            };
        let mut obj = w.as_object().cloned().unwrap_or_default();
        obj.insert("rozmiar_tekst".into(), json!(r_pl));
        obj.insert("rozmiar_tekst_en".into(), json!(r_en));
        obj.insert("miesci_sie".into(), json!(miesci));
        obj.insert("z_zapasem".into(), json!(zapas));
        obj.insert("tryb".into(), json!(tryb));
        obj.insert("pamiec_tekst".into(), json!(et_pl));
        obj.insert("pamiec_tekst_en".into(), json!(et_en));
        obj.insert("polecana".into(), json!(false));
        ocenione.push(Value::Object(obj));
    }
    let grupy: [Vec<&Value>; 4] = [
        ocenione
            .iter()
            .filter(|x| get_str(x, "tryb") == glowny_tryb && value_truthy(get(x, "z_zapasem")))
            .collect(),
        ocenione
            .iter()
            .filter(|x| get_str(x, "tryb") == glowny_tryb && value_truthy(get(x, "miesci_sie")))
            .collect(),
        ocenione
            .iter()
            .filter(|x| get_str(x, "tryb") == "gpu+ram" && value_truthy(get(x, "z_zapasem")))
            .collect(),
        ocenione
            .iter()
            .filter(|x| get_str(x, "tryb") == "gpu+ram" && value_truthy(get(x, "miesci_sie")))
            .collect(),
    ];
    let mut domyslna = Value::Null;
    for g in &grupy {
        if !g.is_empty() {
            let lista: Vec<Value> = g.iter().map(|x| (*x).clone()).collect();
            domyslna = wybor_kwantyzacji(&lista);
            break;
        }
    }
    if domyslna.is_null() {
        domyslna = ocenione.first().cloned().unwrap_or_else(|| json!({}));
    }
    let wybrane_id = get_str(&domyslna, "id");
    let wybrane_kw = get_str(&domyslna, "kwantyzacja");
    for x in &mut ocenione {
        let to = (!wybrane_id.is_empty() && get_str(x, "id") == wybrane_id)
            || (!wybrane_kw.is_empty() && get_str(x, "kwantyzacja") == wybrane_kw);
        if to {
            if let Some(m) = x.as_object_mut() {
                m.insert("polecana".into(), json!(true));
            }
        }
    }
    if let Some(m) = domyslna.as_object_mut() {
        m.insert("polecana".into(), json!(true));
    }
    (ocenione, domyslna)
}

pub fn parametry_ogolne(rozmiar_bajty: i64, sprzet: &Sprzet, moe: bool) -> (Vec<String>, i64) {
    let rozm_gib = rozmiar_bajty as f64 / 1024f64.powi(3);
    let mut args: Vec<String> = Vec::new();
    if sprzet.gpu_typ == "apple" {
        args.extend(["-ngl", "99"].into_iter().map(String::from));
    } else if sprzet.gpu_typ != "brak" && sprzet.vram_gb >= 1.0 {
        let vram = vram_dla_modelu(sprzet);
        if rozm_gib <= vram * 0.90 {
            args.extend(["-ngl", "99"].into_iter().map(String::from));
        } else if moe {
            let nadmiar = ((rozm_gib - vram * 0.70) / rozm_gib.max(0.1)).max(0.0);
            let n_cpu_moe = round_py_int(nadmiar * 48.0).clamp(8, 48);
            args.extend(["-ngl", "99", "--n-cpu-moe"].into_iter().map(String::from));
            args.push(n_cpu_moe.to_string());
        } else {
            let udzial = (0.95f64).min(((vram * 0.75) / rozm_gib.max(0.1)).max(0.0));
            let ngl = if udzial < 0.08 {
                0
            } else {
                round_py_int(udzial * 40.0).max(1)
            };
            args.push("-ngl".into());
            args.push(ngl.to_string());
        }
    } else {
        args.extend(["-ngl", "0"].into_iter().map(String::from));
    }
    args.extend(["-fa", "on", "-np", "1", "--jinja"].into_iter().map(String::from));
    (args, KONTEKST_MIN)
}

// ----------------------------------------------------------------------------------------------- GGUF

#[derive(Debug, Clone)]
enum GgufVal {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    List(Vec<GgufVal>),
    Null,
}

fn gguf_rozmiar(typ: u32) -> Option<(usize, bool, bool)> {
    // (rozmiar, czy int, czy float)
    match typ {
        0 | 1 => Some((1, true, false)),
        2 | 3 => Some((2, true, false)),
        4 | 5 => Some((4, true, false)),
        6 => Some((4, false, true)),
        7 => Some((1, false, false)),
        10 | 11 => Some((8, true, false)),
        12 => Some((8, false, true)),
        _ => None,
    }
}

fn gguf_czytaj_wartosc(f: &mut fs::File, typ: u32) -> Result<GgufVal, ()> {
    if let Some((rozm, czy_int, czy_float)) = gguf_rozmiar(typ) {
        let mut b = vec![0u8; rozm];
        f.read_exact(&mut b).map_err(|_| ())?;
        if czy_float {
            let x = match rozm {
                4 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                _ => f64::from_le_bytes(b.try_into().map_err(|_| ())?),
            };
            return Ok(GgufVal::Float(x));
        }
        if typ == 7 {
            return Ok(GgufVal::Bool(b[0] != 0));
        }
        if czy_int {
            let x: i64 = match typ {
                0 => b[0] as i64,
                1 => (b[0] as i8) as i64,
                2 => u16::from_le_bytes([b[0], b[1]]) as i64,
                3 => i16::from_le_bytes([b[0], b[1]]) as i64,
                4 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64,
                5 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64,
                10 => u64::from_le_bytes(b[..8].try_into().map_err(|_| ())?) as i64,
                11 => i64::from_le_bytes(b[..8].try_into().map_err(|_| ())?),
                _ => 0,
            };
            return Ok(GgufVal::Int(x));
        }
    }
    if typ == 8 {
        let mut nb = [0u8; 8];
        f.read_exact(&mut nb).map_err(|_| ())?;
        let n = u64::from_le_bytes(nb);
        if n > (1u64 << 24) {
            return Err(());
        }
        let mut dane = vec![0u8; n as usize];
        f.read_exact(&mut dane).map_err(|_| ())?;
        return Ok(GgufVal::Str(String::from_utf8_lossy(&dane).into_owned()));
    }
    if typ == 9 {
        let mut b4 = [0u8; 4];
        f.read_exact(&mut b4).map_err(|_| ())?;
        let typ_el = u32::from_le_bytes(b4);
        let mut b8 = [0u8; 8];
        f.read_exact(&mut b8).map_err(|_| ())?;
        let ile = u64::from_le_bytes(b8);
        if let Some((rozm, _, _)) = gguf_rozmiar(typ_el) {
            let pierwsze_ile = ile.min(256) as usize;
            let mut pierwsze = Vec::with_capacity(pierwsze_ile);
            for _ in 0..pierwsze_ile {
                pierwsze.push(gguf_czytaj_wartosc(f, typ_el)?);
            }
            let pomin = rozm as u64 * (ile - pierwsze_ile as u64);
            if pomin > 0 {
                f.seek(SeekFrom::Current(pomin as i64)).map_err(|_| ())?;
            }
            return Ok(GgufVal::List(pierwsze));
        }
        for _ in 0..ile {
            let _ = gguf_czytaj_wartosc(f, typ_el)?;
        }
        return Ok(GgufVal::Null);
    }
    Err(())
}

pub fn metadane_gguf(sciezka: &Path) -> Value {
    let mut wynik = Map::new();
    let Ok(mut f) = fs::File::open(sciezka) else { return json!({}) };
    let mut magia = [0u8; 4];
    if f.read_exact(&mut magia).is_err() || &magia != b"GGUF" {
        return json!({});
    }
    let mut b4 = [0u8; 4];
    if f.read_exact(&mut b4).is_err() {
        return json!({});
    }
    let wersja = u32::from_le_bytes(b4);
    if wersja < 2 {
        return json!({});
    }
    let mut b16 = [0u8; 16];
    if f.read_exact(&mut b16).is_err() {
        return json!({});
    }
    let Ok(tensory_b) = b16[..8].try_into() else { return json!({}) };
    let _tensory = u64::from_le_bytes(tensory_b);
    let Ok(ile_b) = b16[8..].try_into() else { return json!({}) };
    let ile = u64::from_le_bytes(ile_b);
    for _ in 0..ile.min(10_000) {
        let klucz = match gguf_czytaj_wartosc(&mut f, 8) {
            Ok(GgufVal::Str(s)) => s,
            _ => return json!({}),
        };
        let mut bt = [0u8; 4];
        if f.read_exact(&mut bt).is_err() {
            return json!({});
        }
        let typ = u32::from_le_bytes(bt);
        let w = match gguf_czytaj_wartosc(&mut f, typ) {
            Ok(w) => w,
            Err(_) => return json!({}),
        };
        if klucz == "general.architecture" {
            if let GgufVal::Str(s) = &w {
                if wzor_arch(s) {
                    wynik.insert("architektura".into(), json!(s));
                }
            }
        } else if klucz == "general.size_label" {
            if let GgufVal::Str(s) = &w {
                let t = pytanie_strip(s);
                let n = char_len(t);
                if (1..=40).contains(&n) {
                    wynik.insert("rozmiar_etykieta".into(), json!(t));
                }
            }
        }
        let pole = GGUF_POLA.iter().find_map(|(k, v)| {
            if klucz.ends_with(&format!(".{k}"))
                && !klucz.starts_with("tokenizer.")
                && !klucz.starts_with("general.")
            {
                Some(*v)
            } else {
                None
            }
        });
        let Some(pole) = pole else { continue };
        if wynik.contains_key(pole) {
            continue;
        }
        let wartosc = match w {
            GgufVal::List(lista) => {
                let mut maks = 0i64;
                for x in lista {
                    if let GgufVal::Int(n) = x {
                        if n > maks {
                            maks = n;
                        }
                    }
                }
                Some(maks)
            }
            GgufVal::Int(n) if n > 0 => Some(n),
            _ => None,
        };
        if let Some(n) = wartosc {
            wynik.insert(pole.into(), json!(n));
        }
    }
    Value::Object(wynik)
}

fn wzor_arch(s: &str) -> bool {
    let n = char_len(s);
    (1..=40).contains(&n)
        && s.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '-')
}

pub fn pamiec_kv_gib(meta: &Value, kontekst: i64, udzial: f64, rozm_gib: f64) -> f64 {
    let w = get_int_opt(meta, "warstwy");
    let d = get_int_opt(meta, "wymiar");
    let g = get_int_opt(meta, "glowy");
    let wk = get_int_opt(meta, "wymiar_klucza");
    let wv = get_int_opt(meta, "wymiar_wartosci");
    let na_token: f64 = if w.is_some_and(|x| x != 0)
        && (wk.is_some_and(|x| x != 0)
            || wv.is_some_and(|x| x != 0)
            || (d.is_some_and(|x| x != 0) && g.is_some_and(|x| x != 0)))
    {
        let domyslny = if let (Some(dd), Some(gg)) = (d, g) {
            if dd != 0 && gg != 0 {
                Some(dd / gg)
            } else {
                wk.filter(|x| *x != 0).or_else(|| wv.filter(|x| *x != 0))
            }
        } else {
            wk.filter(|x| *x != 0).or_else(|| wv.filter(|x| *x != 0))
        }
        .unwrap_or(0);
        let dk = wk.filter(|x| *x != 0).unwrap_or(domyslny);
        let dv = wv.filter(|x| *x != 0).unwrap_or(dk);
        let glowy_kv = get_int_opt(meta, "glowy_kv")
            .filter(|x| *x != 0)
            .or_else(|| g.filter(|x| *x != 0))
            .unwrap_or(1);
        (w.unwrap_or(0) * (dk + dv) * glowy_kv * 2) as f64
    } else {
        (50.0 + 20.0 * rozm_gib) * 1024.0
    };
    na_token * kontekst as f64 * udzial / 1024f64.powi(3)
}

pub fn kv_kwant_dozwolony(meta: &Value, fa: bool) -> bool {
    if !fa {
        return false;
    }
    let wk = get_int_opt(meta, "wymiar_klucza");
    let wv = get_int_opt(meta, "wymiar_wartosci");
    let d = get_int_opt(meta, "wymiar");
    let g = get_int_opt(meta, "glowy");
    let dom = if let (Some(dd), Some(gg)) = (d, g) {
        if dd != 0 && gg != 0 {
            dd / gg
        } else {
            wk.filter(|x| *x != 0).or_else(|| wv.filter(|x| *x != 0)).unwrap_or(0)
        }
    } else {
        wk.filter(|x| *x != 0).or_else(|| wv.filter(|x| *x != 0)).unwrap_or(0)
    };
    let dk = wk.filter(|x| *x != 0).unwrap_or(dom);
    let dv = wv.filter(|x| *x != 0).unwrap_or(dk);
    if dk != 0 && dk % 32 != 0 {
        return false;
    }
    if dv != 0 && dv % 32 != 0 {
        return false;
    }
    true
}

pub fn fa_wlaczone(argv: &[String]) -> bool {
    for flaga in ["-fa", "--flash-attn"] {
        if let Some(idx) = argv.iter().position(|x| x == flaga) {
            if idx + 1 < argv.len() {
                let t = pytanie_strip(&argv[idx + 1]).to_lowercase();
                if matches!(t.as_str(), "off" | "0" | "false" | "no") {
                    return false;
                }
            }
        }
    }
    true
}

pub fn kandydaci_okna(meta: &Value, rozmiar_bajty: i64, sprzet: &Sprzet, ub: i64, fa: bool) -> Vec<Value> {
    let rozm_gib = rozmiar_bajty as f64 / 1024f64.powi(3);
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
    let okno_treningu = get_int_opt(meta, "okno_treningu").filter(|x| *x != 0).unwrap_or(KONTEKST_MIN);
    let sufit = okno_treningu.max(KONTEKST_MIN);
    let mut zbior: BTreeSet<i64> = BTreeSet::new();
    for o in OKNA {
        zbior.insert(o.min(sufit));
    }
    let okna: Vec<i64> = zbior.into_iter().rev().collect();
    let arch = get_str(meta, "architektura");
    let wpis = |okno: i64, kv: &str, udzial: f64, nkvo: bool, miesci: bool| -> Value {
        let szersze = if !arch.is_empty()
            && get_int_opt(meta, "okno_treningu").is_some_and(|x| x > 0 && x < okno)
        {
            json!(["--override-kv", format!("{arch}.context_length=int:{okno}")])
        } else {
            json!([])
        };
        let (_b, zapas) = budzet_dla(okno);
        let mut flagi: Vec<String> = vec!["-c".into(), okno.to_string()];
        if kv != "f16" {
            flagi.extend(["-ctk", kv, "-ctv", kv].into_iter().map(String::from));
        }
        if let Some(arr) = szersze.as_array() {
            for x in arr {
                if let Some(s) = x.as_str() {
                    flagi.push(s.to_owned());
                }
            }
        }
        if nkvo {
            flagi.push("-nkvo".into());
        }
        json!({
            "kontekst": okno,
            "kv": kv,
            "pamiec_gib": round_py_nd(pamiec_kv_gib(meta, okno, udzial, rozm_gib), 2),
            "zapas_gib": round_py_nd(zapas, 2),
            "miesci_sie": miesci,
            "flagi": flagi,
        })
    };
    let najmniejsze = wpis(okna[okna.len() - 1], typy[0].0, typy[0].1, false, true);
    let (budzet_min, _) = budzet_dla(okna[okna.len() - 1]);
    let mut lista: Vec<Value> = Vec::new();
    for (kv, udzial) in &typy {
        let mut dopasowane: Vec<Value> = Vec::new();
        for okno in &okna {
            if round_py_nd(pamiec_kv_gib(meta, *okno, *udzial, rozm_gib), 2) <= budzet_dla(*okno).0 {
                dopasowane.push(wpis(*okno, kv, *udzial, false, true));
            }
        }
        if dopasowane.is_empty()
            && lista.is_empty()
            && w_ram > 0.0
            && *kv == typy[0].0
            && get_float(&najmniejsze, "pamiec_gib").unwrap_or(0.0) <= budzet_min + 0.3
        {
            dopasowane.push(najmniejsze.clone());
        }
        lista.extend(dopasowane);
        if w_ram > 0.0
            && round_py_nd(pamiec_kv_gib(meta, okna[okna.len() - 1], *udzial, rozm_gib), 2) <= w_ram
        {
            lista.push(wpis(okna[okna.len() - 1], kv, *udzial, true, true));
        }
    }
    if lista.is_empty() {
        let mut x = najmniejsze;
        if let Some(m) = x.as_object_mut() {
            m.insert("miesci_sie".into(), json!(false));
        }
        lista.push(x);
    }
    lista
}

pub fn okno_z_argv(argv: &[String]) -> i64 {
    let Some(idx) = argv.iter().position(|x| x == "-c") else { return 0 };
    match argv.get(idx + 1).and_then(|s| parse_int_py(s)) {
        Some(v) => v,
        None => 0,
    }
}

pub fn kv_z_argv(argv: &[String]) -> String {
    let Some(idx) = argv.iter().position(|x| x == "-ctk") else { return "f16".into() };
    match argv.get(idx + 1) {
        Some(s) => pytanie_strip(s).to_lowercase(),
        None => "f16".into(),
    }
}

pub fn bez_flag_okna(parametry: &[String]) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut i = 0;
    while i < parametry.len() {
        if let Some((_, ile)) = FLAGI_OKNA.iter().find(|(f, _)| *f == parametry[i]) {
            i += 1 + *ile;
            continue;
        }
        wynik.push(parametry[i].clone());
        i += 1;
    }
    wynik
}

pub fn dopasuj_wariant_hf(
    kwantyzacje: &[Value],
    spec: &SpecHF,
    wymuszona_kwant: &str,
) -> Result<Option<Value>, BladL> {
    if !wymuszona_kwant.is_empty() {
        let szuk = pytanie_strip(wymuszona_kwant).to_lowercase();
        for w in kwantyzacje {
            if get_str(w, "id").to_lowercase() == szuk || get_str(w, "kwantyzacja").to_lowercase() == szuk {
                return Ok(Some(w.clone()));
            }
        }
        for w in kwantyzacje {
            if get_str(w, "glowny_plik").to_lowercase().contains(&szuk) {
                return Ok(Some(w.clone()));
            }
        }
        let dost: Vec<String> = kwantyzacje.iter().take(8).map(|w| get_str(w, "id")).collect();
        let dost = dost.join(", ");
        return Err(blad_i(
            "brak_kwantyzacji_hf",
            format!("Nie znalazłem wariantu {wymuszona_kwant} w {}. Dostępne: {dost}.", spec.repo_id()),
            format!("Quantization {wymuszona_kwant} was not found in {}. Available: {dost}.", spec.repo_id()),
        ));
    }
    if !spec.plik.is_empty() {
        for w in kwantyzacje {
            if get(w, "pliki")
                .and_then(|p| p.as_array())
                .is_some_and(|lista| lista.iter().any(|p| get_str(p, "cel") == spec.plik))
            {
                return Ok(Some(w.clone()));
            }
        }
        return Err(blad_i(
            "brak_pliku_hf",
            format!("Nie znalazłem pliku {} w repozytorium {}.", spec.plik, spec.repo_id()),
            format!("File {} was not found in {}.", spec.plik, spec.repo_id()),
        ));
    }
    if !spec.kwantyzacja.is_empty() {
        return dopasuj_wariant_hf(kwantyzacje, spec, &spec.kwantyzacja);
    }
    Ok(None)
}

// ----------------------------------------------------------------------------------------------- MLX

fn int_tylko(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else {
                n.as_u64().and_then(|u| i64::try_from(u).ok())
            }
        }
        _ => None,
    }
}

fn int_pos(mapa: &Value, klucze: &[&str]) -> i64 {
    for k in klucze {
        if let Some(v) = get(mapa, k) {
            if let Some(n) = int_tylko(v) {
                if n > 0 {
                    return n;
                }
            }
        }
    }
    0
}

pub fn metadane_mlx(config: &Value) -> Value {
    if !config.is_object() {
        return json!({});
    }
    let txt = get(config, "text_config")
        .filter(|x| x.is_object())
        .unwrap_or(config);
    let mut wynik = Map::new();
    let arch = {
        let a = get(txt, "model_type").filter(|x| truthy(x)).cloned();
        let a = a.or_else(|| get(config, "model_type").filter(|x| truthy(x)).cloned());
        a.map(|v| value_str(Some(&v))).unwrap_or_default()
    };
    let arch = pytanie_strip(&arch).to_owned();
    if !arch.is_empty() && wzor_arch(&arch) {
        wynik.insert("architektura".into(), json!(arch));
    }
    let warstwy = int_pos(txt, &["num_hidden_layers", "n_layer", "num_layers"]);
    let wymiar = int_pos(txt, &["hidden_size", "n_embd", "d_model"]);
    let glowy = int_pos(txt, &["num_attention_heads", "n_head", "num_heads"]);
    let glowy_kv = int_pos(txt, &["num_key_value_heads", "num_kv_heads", "n_kv_head"]);
    let head_dim = int_pos(txt, &["head_dim", "qk_nope_head_dim"]);
    let okno = {
        let a = int_pos(txt, &["max_position_embeddings", "max_sequence_length", "n_positions"]);
        if a != 0 { a } else { int_pos(config, &["max_position_embeddings", "max_sequence_length"]) }
    };
    if warstwy != 0 {
        wynik.insert("warstwy".into(), json!(warstwy));
    }
    if wymiar != 0 {
        wynik.insert("wymiar".into(), json!(wymiar));
    }
    if glowy != 0 {
        wynik.insert("glowy".into(), json!(glowy));
    }
    if glowy_kv != 0 {
        wynik.insert("glowy_kv".into(), json!(glowy_kv));
    } else if glowy != 0 {
        wynik.insert("glowy_kv".into(), json!(glowy));
    }
    if head_dim != 0 {
        wynik.insert("wymiar_klucza".into(), json!(head_dim));
        wynik.insert("wymiar_wartosci".into(), json!(head_dim));
    } else if wymiar != 0 && glowy != 0 {
        wynik.insert("wymiar_klucza".into(), json!(wymiar / glowy));
        wynik.insert("wymiar_wartosci".into(), json!(wymiar / glowy));
    }
    if okno != 0 {
        wynik.insert("okno_treningu".into(), json!(okno));
    }
    if value_truthy(get(config, "vision_config")) || value_truthy(get(config, "vision_tower")) {
        wynik.insert("ma_wizje".into(), json!(true));
    }
    let mut q = get(config, "quantization").filter(|x| x.is_object()).cloned();
    if q.is_none() {
        if let Some(qc) = get(config, "quantization_config").filter(|x| x.is_object()) {
            if !value_truthy(get(qc, "quant_method"))
                && (get(qc, "bits").is_some() || get(qc, "group_size").is_some())
            {
                q = Some(qc.clone());
            }
        }
    }
    if let Some(q) = q {
        if let Some(bits) = get(&q, "bits") {
            if let Some(n) = int_tylko(bits) {
                if n > 0 {
                    wynik.insert("kwant_bits".into(), json!(n));
                }
            }
        }
    }
    Value::Object(wynik)
}

pub fn config_jest_mlx(config: &Value) -> bool {
    if !config.is_object() {
        return false;
    }
    if let Some(q) = get(config, "quantization").filter(|x| x.is_object()) {
        if get(q, "bits").is_some() || get(q, "group_size").is_some() {
            return true;
        }
    }
    if let Some(qc) = get(config, "quantization_config").filter(|x| x.is_object()) {
        if !value_truthy(get(qc, "quant_method"))
            && get(qc, "bits").is_some()
            && get(qc, "group_size").is_some()
        {
            return true;
        }
    }
    false
}

pub fn czy_repo_mlx(
    wpisy: &[Value],
    spec: &SpecHF,
    config: Option<&Value>,
    meta_repo: Option<&Value>,
) -> bool {
    let mut katalogi_cfg: HashSet<String> = HashSet::new();
    let mut katalogi_st: HashSet<String> = HashSet::new();
    for w in wpisy {
        let typ = get(w, "type");
        if typ.is_some_and(|t| !t.is_null() && t.as_str() != Some("file")) {
            continue;
        }
        let sc = value_str(get(w, "path"));
        if !bezpieczna_sciezka_hf(&sc) {
            continue;
        }
        let kat = match sc.rsplit_once('/') {
            Some((k, _)) => k.to_owned(),
            None => String::new(),
        };
        let nazwa = basename(&sc).to_lowercase();
        if nazwa == "config.json" {
            katalogi_cfg.insert(kat);
        } else if nazwa.ends_with(".safetensors") {
            katalogi_st.insert(kat);
        }
    }
    if katalogi_cfg.intersection(&katalogi_st).next().is_none() {
        return false;
    }
    if config_jest_mlx(config.unwrap_or(&json!({}))) {
        return true;
    }
    if spec.org.to_lowercase().contains("mlx") || spec.repo.to_lowercase().contains("mlx") {
        return true;
    }
    if let Some(meta) = meta_repo.filter(|x| x.is_object()) {
        let tagi: Vec<String> = match get(meta, "tags") {
            Some(Value::Array(lista)) => lista.iter().map(|t| manifest::tekst_pythona(t).to_lowercase()).collect(),
            Some(Value::String(s)) => s.chars().map(|c| c.to_string().to_lowercase()).collect(),
            _ => Vec::new(),
        };
        if tagi.iter().any(|t| t == "mlx") {
            return true;
        }
        if get_str(meta, "library_name").to_lowercase() == "mlx" {
            return true;
        }
    }
    false
}

pub fn podpowiedz_gguf_dla_mlx(spec: &SpecHF) -> String {
    let mut baza = spec.repo.clone();
    loop {
        let low = baza.to_lowercase();
        let Some(pozycja) = low.rfind(['-', '_']) else { break };
        let suf = &low[pozycja + 1..];
        let pasuje = suf == "mlx"
            || suf == "bf16"
            || suf == "fp16"
            || suf == "f16"
            || (suf.ends_with("bit") && suf[..suf.len() - 3].chars().all(|c| c.is_ascii_digit()) && suf.len() > 3)
            || (suf.starts_with("int")
                && suf.len() > 3
                && suf[3..].chars().all(|c| c.is_ascii_digit()));
        if pasuje {
            baza.truncate(pozycja);
        } else {
            break;
        }
    }
    let baza = baza.trim_matches(['-', '_']).to_owned();
    let baza = if baza.is_empty() { spec.repo.clone() } else { baza };
    format!("{baza}-GGUF")
}

pub fn mlx_kwant_etykieta(config: &Value, repo: &str, podkatalog: &str) -> String {
    let meta = metadane_mlx(config);
    if let Some(bits) = get_int_opt(&meta, "kwant_bits").filter(|x| *x != 0) {
        return format!("{bits}bit");
    }
    for zrodlo in [podkatalog, repo] {
        if zrodlo.is_empty() {
            continue;
        }
        if let Some(m) = znajdz_mlx_kwant(zrodlo) {
            return m.to_lowercase();
        }
    }
    let txt = get(config, "text_config").filter(|x| truthy(x)).unwrap_or(config);
    let dtype = get_str(txt, "torch_dtype").to_lowercase();
    if dtype == "bfloat16" || dtype == "bf16" {
        return "bf16".into();
    }
    if dtype == "float16" || dtype == "fp16" || dtype == "f16" {
        return "fp16".into();
    }
    "MLX".into()
}

fn znajdz_mlx_kwant(s: &str) -> Option<String> {
    let low: Vec<char> = s.chars().map(|c| c.to_ascii_lowercase()).collect();
    let orig: Vec<char> = s.chars().collect();
    let delimiter = |c: char| matches!(c, '-' | '_' | '.' | ' ' | '/');
    let mut i = 0;
    while i < low.len() {
        if i > 0 && !delimiter(low[i - 1]) {
            i += 1;
            continue;
        }
        let mut dopasowane: Option<usize> = None;
        for lit in ["bf16", "fp16", "f16"] {
            let lc: Vec<char> = lit.chars().collect();
            if low.len() >= i + lc.len() && low[i..i + lc.len()] == lc[..] {
                dopasowane = Some(lc.len());
                break;
            }
        }
        if dopasowane.is_none() && low[i].is_ascii_digit() {
            let mut j = i;
            while j < low.len() && low[j].is_ascii_digit() {
                j += 1;
            }
            if j + 3 <= low.len() && low[j..j + 3] == ['b', 'i', 't'] {
                dopasowane = Some(j + 3 - i);
            }
        }
        if let Some(len) = dopasowane {
            let koniec = i + len;
            if koniec == low.len() || delimiter(low[koniec]) {
                return Some(orig[i..koniec].iter().collect());
            }
        }
        i += 1;
    }
    None
}

pub fn rekord_pliku_hf<S: Swiat>(
    swiat: &mut S,
    w: &Value,
    spec: &SpecHF,
) -> Result<Option<Value>, BladL> {
    let sc = value_str(get(w, "path"));
    if !bezpieczna_sciezka_hf(&sc) {
        return Ok(None);
    }
    let lfs = get(w, "lfs").filter(|x| x.is_object()).cloned().unwrap_or_else(|| json!({}));
    let mut sha = get_str(&lfs, "oid").trim().to_lowercase();
    if !(sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())) {
        sha = String::new();
    }
    let mut git_oid = get_str(w, "oid").trim().to_lowercase();
    if !(git_oid.len() == 40 && git_oid.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())) {
        git_oid = String::new();
    }
    let rozm = get_int(&lfs, "size", 0);
    let rozm = if rozm != 0 { rozm } else { get_int(w, "size", 0) };
    if rozm <= 0 {
        return Ok(None);
    }
    let url = swiat.url_pliku_hf_hook(spec, &sc)?;
    Ok(Some(json!({
        "cel": sc,
        "url": url,
        "sha256": sha,
        "git_oid": git_oid,
        "rozmiar": rozm,
        "waga": sc.to_lowercase().ends_with(".safetensors"),
    })))
}

pub fn czy_plik_wspierajacy_mlx(sciezka: &str) -> bool {
    let nazwa = basename(sciezka).to_lowercase();
    if nazwa.is_empty()
        || nazwa.starts_with('.')
        || HF_MLX_POMIN_NAZWY.contains(&nazwa.as_str())
    {
        return false;
    }
    HF_MLX_PLIKI_ROZSZ.iter().any(|s| nazwa.ends_with(s))
}

pub fn grupuj_pliki_mlx<S: Swiat>(
    swiat: &mut S,
    wpisy: &[Value],
    spec: &SpecHF,
    mut pobierz_json: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>>,
) -> Result<(Vec<Value>, Value), BladL> {
    let mut po_kat: Vec<(String, Vec<Value>)> = Vec::new();
    for w in wpisy {
        let typ = get(w, "type");
        if typ.is_some_and(|t| !t.is_null() && t.as_str() != Some("file")) {
            continue;
        }
        let sc = value_str(get(w, "path"));
        if !bezpieczna_sciezka_hf(&sc) || !czy_plik_wspierajacy_mlx(&sc) {
            continue;
        }
        let Some(rek) = rekord_pliku_hf(swiat, w, spec)? else { continue };
        let kat = match sc.rsplit_once('/') {
            Some((k, _)) => k.to_owned(),
            None => String::new(),
        };
        if let Some((_, lista)) = po_kat.iter_mut().find(|(k, _)| *k == kat) {
            lista.push(rek);
        } else {
            po_kat.push((kat, vec![rek]));
        }
    }
    let mut kandydaci: Vec<String> = po_kat
        .iter()
        .filter(|(_, pliki)| {
            pliki.iter().any(|p| basename(&get_str(p, "cel")).to_lowercase() == "config.json")
                && pliki.iter().any(|p| value_truthy(get(p, "waga")))
        })
        .map(|(k, _)| k.clone())
        .collect();
    kandydaci.sort();
    if kandydaci.is_empty() {
        return Ok((Vec::new(), json!({})));
    }
    let wspolne_korzen: Vec<Value> = po_kat
        .iter()
        .find(|(k, _)| k.is_empty())
        .map(|(_, pliki)| {
            pliki
                .iter()
                .filter(|p| !value_truthy(get(p, "waga")) && get_str(p, "cel").to_lowercase() != "config.json")
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let mut warianty: Vec<Value> = Vec::new();
    let mut pierwszy_cfg = json!({});
    for kat in &kandydaci {
        let pliki_kat = po_kat
            .iter()
            .find(|(k, _)| k == kat)
            .map(|(_, p)| p.clone())
            .unwrap_or_default();
        let mut wagi: Vec<Value> = pliki_kat
            .iter()
            .filter(|p| value_truthy(get(p, "waga")))
            .cloned()
            .collect();
        wagi.sort_by(|a, b| get_str(a, "cel").cmp(&get_str(b, "cel")));
        let cfg_rel = if kat.is_empty() {
            "config.json".to_owned()
        } else {
            format!("{kat}/config.json")
        };
        let cfg = pobierz_config_hf(swiat, spec, &cfg_rel, 15.0, pobierz_json.as_deref_mut())?;
        if !truthy(&pierwszy_cfg) && truthy(&cfg) {
            pierwszy_cfg = cfg.clone();
        }
        let meta = metadane_mlx(&cfg);
        let mut pliki_wsz = pliki_kat.clone();
        if !kat.is_empty() {
            let nazwy_w_kat: HashSet<String> = pliki_kat
                .iter()
                .map(|p| basename(&get_str(p, "cel")).to_lowercase())
                .collect();
            for wk in &wspolne_korzen {
                if !nazwy_w_kat.contains(&basename(&get_str(wk, "cel")).to_lowercase()) {
                    pliki_wsz.push(wk.clone());
                }
            }
        }
        pliki_wsz.sort_by(|a, b| {
            let wa = value_truthy(get(a, "waga"));
            let wb = value_truthy(get(b, "waga"));
            (!wa).cmp(&(!wb)).then_with(|| get_str(a, "cel").cmp(&get_str(b, "cel")))
        });
        let rozm_wag: i64 = wagi.iter().map(|p| get_int(p, "rozmiar", 0)).sum();
        let rozm_pobr: i64 = pliki_wsz.iter().map(|p| get_int(p, "rozmiar", 0)).sum();
        let kwant = mlx_kwant_etykieta(&cfg, &spec.repo, kat);
        let glowny_plik = wagi.first().map(|p| get_str(p, "cel")).unwrap_or_default();
        warianty.push(json!({
            "baza": if kat.is_empty() { spec.repo.clone() } else { kat.clone() },
            "podkatalog": kat,
            "kwantyzacja": kwant,
            "pliki": pliki_wsz,
            "glowny_plik": glowny_plik,
            "mmproj_plik": "",
            "czesci": wagi.len(),
            "ma_wizje": value_truthy(get(&meta, "ma_wizje")),
            "moe": czy_moe(&spec.repo, kat),
            "rozmiar_modelu": rozm_wag,
            "rozmiar_mmproj": 0,
            "rozmiar": rozm_wag,
            "rozmiar_pobrania": rozm_pobr,
            "meta": meta,
            "config": cfg,
            "format": "mlx",
        }));
    }
    warianty.sort_by(|a, b| {
        get_int(a, "rozmiar", 0)
            .cmp(&get_int(b, "rozmiar", 0))
            .then_with(|| get_str(a, "kwantyzacja").cmp(&get_str(b, "kwantyzacja")))
            .then_with(|| get_str(a, "podkatalog").cmp(&get_str(b, "podkatalog")))
    });
    let mut licznik: HashMap<String, i64> = HashMap::new();
    for w in &warianty {
        *licznik.entry(get_str(w, "kwantyzacja")).or_insert(0) += 1;
    }
    for w in &mut warianty {
        let k = get_str(w, "kwantyzacja");
        let pod = get_str(w, "podkatalog");
        let id = if licznik.get(&k) == Some(&1) {
            k
        } else if pod.is_empty() {
            k
        } else {
            pod
        };
        if let Some(m) = w.as_object_mut() {
            m.insert("id".into(), Value::String(id));
        }
    }
    Ok((warianty, pierwszy_cfg))
}

pub fn kandydaci_okna_mlx(meta: &Value, rozmiar_wag_bajty: i64, sprzet: &Sprzet) -> Vec<Value> {
    let rozm_gib = rozmiar_wag_bajty_f64(rozmiar_wag_bajty);
    let mut apple_limit = limit_gpu_apple(sprzet.ram_gb, sprzet.wired_limit_mb);
    if apple_limit <= 0.0 && sprzet.vram_gb > 0.0 {
        apple_limit = sprzet.vram_gb;
    }
    let sufit = get_int_opt(meta, "okno_treningu").unwrap_or(0).max(KONTEKST_MIN);
    let mut zbior: BTreeSet<i64> = BTreeSet::new();
    for o in OKNA {
        zbior.insert(o.min(sufit));
    }
    let okna: Vec<i64> = zbior.into_iter().rev().collect();
    let wpis = |okno: i64, kv: &str, udzial: f64, kv_flagi: &[&str], miesci: bool| -> Value {
        let kv_gib = pamiec_kv_gib(meta, okno, udzial, rozm_gib);
        let zapas = zapas_obliczen_apple(okno, 512);
        let lacznie = rozm_gib + kv_gib + zapas;
        let zapas_ok = apple_limit > 0.0 && lacznie <= apple_limit * 0.90;
        let mut flagi: Vec<String> = vec!["--prompt-cache-size".into(), "1".into()];
        flagi.extend(kv_flagi.iter().map(|s| (*s).to_owned()));
        json!({
            "kontekst": okno,
            "kv": kv,
            "pamiec_gib": round_py_nd(kv_gib, 2),
            "zapas_gib": round_py_nd(zapas, 2),
            "lacznie_gib": round_py_nd(lacznie, 2),
            "miesci_sie": miesci,
            "z_zapasem": miesci && zapas_ok,
            "flagi": flagi,
        })
    };
    let mut lista: Vec<Value> = Vec::new();
    for (kv, udzial, kv_flagi) in TYPY_KV_MLX {
        for okno in &okna {
            let budzet_kv = apple_limit - rozm_gib - zapas_obliczen_apple(*okno, 512);
            if apple_limit > 0.0
                && round_py_nd(pamiec_kv_gib(meta, *okno, udzial, rozm_gib), 2) <= budzet_kv
            {
                lista.push(wpis(*okno, kv, udzial, kv_flagi, true));
            }
        }
    }
    if lista.is_empty() {
        let (kv, udzial, flagi) = TYPY_KV_MLX[0];
        lista.push(wpis(okna[okna.len() - 1], kv, udzial, flagi, false));
    }
    lista
}

fn rozmiar_wag_bajty_f64(x: i64) -> f64 {
    x as f64 / 1024f64.powi(3)
}

pub fn ocen_kwantyzacje_mlx(warianty: &[Value], sprzet: &Sprzet) -> (Vec<Value>, Value) {
    let jest_apple = sprzet.system == "macos" && sprzet.arch == "arm64";
    let mut ocenione: Vec<Value> = Vec::new();
    for w in warianty {
        let rozm = get_int(w, "rozmiar", 0);
        let (r_pl, r_en) = format_rozmiar_str(rozm);
        let meta = get(w, "meta").cloned().unwrap_or_else(|| json!({}));
        let rozm_modelu = get_int(w, "rozmiar_modelu", 0);
        let kand = kandydaci_okna_mlx(&meta, rozm_modelu, sprzet);
        let k0 = kand.first().cloned().unwrap_or_else(|| json!({}));
        let (miesci, zapas, tryb, et_pl, et_en): (bool, bool, &str, &str, &str) = if !jest_apple {
            (false, false, "nieobslugiwany", "Tylko Mac Apple Silicon", "Apple Silicon Mac only")
        } else {
            let m = value_truthy(get(&k0, "miesci_sie"));
            let z = value_truthy(get(&k0, "z_zapasem"));
            if m && z {
                (true, true, "gpu", "Mieści się", "Fits")
            } else if m {
                (true, false, "gpu", "Na styk", "Tight fit")
            } else {
                (false, false, "za_duzy", "Za duży", "Too large")
            }
        };
        let mut obj = w.as_object().cloned().unwrap_or_default();
        obj.insert("rozmiar_tekst".into(), json!(r_pl));
        obj.insert("rozmiar_tekst_en".into(), json!(r_en));
        obj.insert("miesci_sie".into(), json!(miesci));
        obj.insert("z_zapasem".into(), json!(zapas));
        obj.insert("tryb".into(), json!(tryb));
        obj.insert("pamiec_tekst".into(), json!(et_pl));
        obj.insert("pamiec_tekst_en".into(), json!(et_en));
        obj.insert("kontekst_plan".into(), json!(get_int(&k0, "kontekst", 0)));
        obj.insert("kv_plan".into(), json!(get_str(&k0, "kv")));
        obj.insert("polecana".into(), json!(false));
        ocenione.push(Value::Object(obj));
    }
    let grupy: [Vec<&Value>; 2] = [
        ocenione
            .iter()
            .filter(|x| value_truthy(get(x, "miesci_sie")) && value_truthy(get(x, "z_zapasem")))
            .collect(),
        ocenione
            .iter()
            .filter(|x| value_truthy(get(x, "miesci_sie")))
            .collect(),
    ];
    let mut domyslna = Value::Null;
    for g in &grupy {
        if !g.is_empty() {
            let lista: Vec<Value> = g.iter().map(|x| (*x).clone()).collect();
            domyslna = wybor_kwantyzacji(&lista);
            break;
        }
    }
    if domyslna.is_null() {
        domyslna = ocenione.first().cloned().unwrap_or_else(|| json!({}));
    }
    let id = get_str(&domyslna, "id");
    for x in &mut ocenione {
        if get_str(x, "id") == id {
            if let Some(m) = x.as_object_mut() {
                m.insert("polecana".into(), json!(true));
            }
        }
    }
    if let Some(m) = domyslna.as_object_mut() {
        m.insert("polecana".into(), json!(true));
    }
    (ocenione, domyslna)
}

pub fn sprawdz_hf<S: Swiat>(
    swiat: &mut S,
    link: &str,
    sprzet: Option<&Sprzet>,
    mut pobierz_json: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>>,
) -> Result<Value, BladL> {
    let spec = parsuj_link_hf(link)?;
    let sprzet = match sprzet {
        Some(s) => s.clone(),
        None => swiat.wykryj_sprzet_hook()?,
    };
    let wpisy = swiat.pobierz_drzewo_hf_hook(&spec, 15.0, pobierz_json.as_deref_mut())?;
    let ma_gguf = wpisy.iter().any(|w| {
        let typ = get(w, "type");
        let ok_typ = typ.is_none() || typ.is_some_and(|t| t.is_null() || t.as_str() == Some("file"));
        let sc = value_str(get(w, "path"));
        ok_typ
            && sc.to_lowercase().ends_with(".gguf")
            && !basename(&sc).to_lowercase().contains("imatrix")
    });
    let chce_mlx = !spec.plik.is_empty()
        && (spec.plik.to_lowercase().ends_with(".safetensors")
            || basename(&spec.plik).to_lowercase() == "config.json");
    if !ma_gguf || chce_mlx {
        let (warianty_mlx, cfg_mlx) =
            grupuj_pliki_mlx(swiat, &wpisy, &spec, pobierz_json.as_deref_mut())?;
        if !warianty_mlx.is_empty() {
            let mut meta_repo: Option<Value> = None;
            if !czy_repo_mlx(&wpisy, &spec, Some(&cfg_mlx), None) {
                meta_repo = Some(pobierz_meta_repo_hf(swiat, &spec, 15.0, pobierz_json.as_deref_mut())?);
            }
            if czy_repo_mlx(&wpisy, &spec, Some(&cfg_mlx), meta_repo.as_ref()) {
                let (ocenione, domyslna) = ocen_kwantyzacje_mlx(&warianty_mlx, &sprzet);
                let wybrana = match dopasuj_wariant_hf(&ocenione, &spec, "")? {
                    Some(w) => w,
                    None => domyslna.clone(),
                };
                let obslugiwany = sprzet.system == "macos" && sprzet.arch == "arm64";
                let gguf_podp = podpowiedz_gguf_dla_mlx(&spec);
                let (powod, powod_en) = if obslugiwany {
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
                return Ok(json!({
                    "repo_id": spec.repo_id(),
                    "org": spec.org,
                    "repo": spec.repo,
                    "rewizja": spec.rewizja,
                    "format": "mlx",
                    "format_etykieta": "MLX (Apple Silicon)",
                    "obslugiwany": obslugiwany,
                    "powod": powod,
                    "powod_en": powod_en,
                    "podpowiedz_gguf": gguf_podp,
                    "ma_wizje": value_truthy(get(&wybrana, "ma_wizje")),
                    "mmproj_plik": "",
                    "moe": value_truthy(get(&wybrana, "moe")),
                    "sprzet": sprzet.slownik(),
                    "sprzet_etykieta": krotka_nazwa_gpu(&sprzet),
                    "kwantyzacje": ocenione,
                    "domyslna": get_str(&domyslna, "id"),
                    "wybrana": get_str(&wybrana, "id"),
                    "wymuszona": !spec.plik.is_empty() || !spec.kwantyzacja.is_empty(),
                }));
            }
        }
    }
    let (kwantyzacje, mmproj) = grupuj_pliki_hf(swiat, &wpisy, &spec)?;
    let (ocenione, domyslna) = ocen_kwantyzacje_hf(&kwantyzacje, &sprzet);
    let wybrana = match dopasuj_wariant_hf(&ocenione, &spec, "")? {
        Some(w) => w,
        None => domyslna.clone(),
    };
    Ok(json!({
        "repo_id": spec.repo_id(),
        "org": spec.org,
        "repo": spec.repo,
        "rewizja": spec.rewizja,
        "format": "gguf",
        "format_etykieta": "GGUF",
        "obslugiwany": true,
        "powod": "",
        "powod_en": "",
        "podpowiedz_gguf": "",
        "ma_wizje": mmproj.is_some(),
        "mmproj_plik": mmproj.as_ref().map_or(String::new(), |m| get_str(m, "cel")),
        "moe": value_truthy(get(&wybrana, "moe")),
        "sprzet": sprzet.slownik(),
        "sprzet_etykieta": krotka_nazwa_gpu(&sprzet),
        "kwantyzacje": ocenione,
        "domyslna": get_str(&domyslna, "id"),
        "wybrana": get_str(&wybrana, "id"),
        "wymuszona": !spec.plik.is_empty() || !spec.kwantyzacja.is_empty(),
    }))
}

pub fn plan_hf_mlx<S: Swiat>(
    swiat: &mut S,
    app: &Path,
    spec: &SpecHF,
    info: &Value,
    wybrana: &Value,
    sprzet: &Sprzet,
    u: Option<&sciezki::Uklad>,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Value, BladL> {
    if !value_truthy(get(info, "obslugiwany")) {
        return Ok(json!({
            "mozliwy": false,
            "zrodlo": "hf",
            "format": "mlx",
            "format_etykieta": "MLX (Apple Silicon)",
            "silnik": "mlx",
            "sprzet": sprzet.slownik(),
            "backend": "mlx",
            "powod": get_or_null(info, "powod"),
            "powod_en": get_or_null(info, "powod_en"),
            "zdanie": get_or_null(info, "powod"),
            "zdanie_en": get_or_null(info, "powod_en"),
            "podpowiedz_gguf": get(info, "podpowiedz_gguf").cloned().unwrap_or_else(|| json!("")),
            "hf": info,
            "wybrana_kwantyzacja": wybrana,
            "model": null,
            "pakiety": [],
            "pliki_modelu": [],
            "pobranie_bajty": 0,
            "pobranie_tekst": "",
            "pobranie_tekst_en": "",
            "zainstalowany": false,
        }));
    }
    let meta = get(wybrana, "meta")
        .filter(|x| x.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let kand = kandydaci_okna_mlx(&meta, get_int(wybrana, "rozmiar_modelu", 0), sprzet);
    let k0 = kand.first().cloned().unwrap_or_else(|| json!({}));
    let kontekst = get_int(&k0, "kontekst", 0);
    let okno_treningu = get_int(&meta, "okno_treningu", 0);
    let pliki_mod: Vec<Value> = get(wybrana, "pliki")
        .and_then(|x| x.as_array())
        .map(|lista| {
            lista
                .iter()
                .map(|x| {
                    json!({
                        "cel": get_or_null(x, "cel"),
                        "url": get_or_null(x, "url"),
                        "sha256": get(x, "sha256").cloned().unwrap_or_else(|| json!("")),
                        "git_oid": get(x, "git_oid").cloned().unwrap_or_else(|| json!("")),
                        "rozmiar": get_int(x, "rozmiar", 0).max(get_int(x, "rozmiar", 0)),
                        "waga": value_truthy(get(x, "waga")),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let katalog_rel = format!("hf/{}--{}", spec.org, spec.repo);
    let m_wpis = json!({
        "katalog": katalog_rel,
        "podkatalog": get(wybrana, "podkatalog").filter(|x| truthy(x)).cloned().unwrap_or_else(|| json!("")),
        "zrodlo": format!("https://{}/{}", HF_HOST, spec.repo_id()),
        "rewizja": spec.rewizja,
        "licencja": "Hugging Face",
        "rola": "model lokalny MLX (Hugging Face)",
        "pliki": pliki_mod,
    });
    let venvy_man = manifest::venvy(app)?;
    let venv_wpis = get(&venvy_man, VENV_MLX)
        .filter(|x| x.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let venv_pob_mb = get(&venv_wpis, "pobranie_mb")
        .and_then(|m| get_int_opt(m, &sprzet.platforma))
        .filter(|x| *x != 0)
        .unwrap_or(120);
    let mut zainstalowany_venv = false;
    let mut zainstalowany_mod = false;
    if let Some(u) = u {
        zainstalowany_venv = znajdz_gotowy_python_mlx(swiat, u, app)?.is_some();
        let kat_mod = swiat.modele_katalog(&u.jarvo_dane().join("models"), &m_wpis)?;
        zainstalowany_mod = model_mlx_gotowy(swiat, &kat_mod, &m_wpis)?;
    }
    let rozm_venv = if zainstalowany_venv { 0 } else { venv_pob_mb * 1_000_000 };
    let rozm_mod_pob: i64 = pliki_mod.iter().map(|x| get_int(x, "rozmiar", 0)).sum();
    let razem_b = rozm_venv + rozm_mod_pob;
    let (gb_pl, gb_en) = format_rozmiar_str(razem_b);
    let sprzet_et = krotka_nazwa_gpu(sprzet);
    let port = wybierz_wolny_port(swiat, PORT_MLX, HOST, przerwanie)?;
    let adres = format!("http://{HOST}:{port}/v1");
    let mut ostrzezenie = String::new();
    let mut ostrzezenie_en = String::new();
    if !value_truthy(get(wybrana, "miesci_sie")) {
        let rpl = get_str(wybrana, "rozmiar_tekst");
        let ren = get_str(wybrana, "rozmiar_tekst_en");
        ostrzezenie = format!("Ten wariant ({rpl}) może nie zmieścić się w pamięci tego Maca.");
        ostrzezenie_en = format!("This quantization ({ren}) may not fit in this Mac's memory.");
    }
    let kwant = get_str(wybrana, "kwantyzacja");
    let podkatalog = get(wybrana, "podkatalog").filter(|x| truthy(x)).cloned().unwrap_or_else(|| json!(""));
    Ok(json!({
        "mozliwy": true,
        "zrodlo": "hf",
        "format": "mlx",
        "format_etykieta": "MLX (Apple Silicon)",
        "silnik": "mlx",
        "sprzet": sprzet.slownik(),
        "backend": "mlx",
        "model": {
            "id": spec.repo,
            "nazwa": spec.repo,
            "nazwa_pelna": format!("{} ({kwant}, MLX)", spec.repo),
            "repo_id": spec.repo_id(),
            "kwantyzacja": kwant,
            "katalog": katalog_rel,
            "podkatalog": podkatalog,
            "glowny_plik": get_or_null(wybrana, "glowny_plik"),
            "mmproj_plik": "",
            "ma_wizje": value_truthy(get(wybrana, "ma_wizje")),
            "moe": value_truthy(get(wybrana, "moe")),
            "kontekst": kontekst,
            "okno_treningu": okno_treningu,
            "meta": meta,
            "pliki": pliki_mod.len(),
            "format": "mlx",
        },
        "hf": info,
        "wybrana_kwantyzacja": wybrana,
        "m_wpis": m_wpis,
        "pakiety": [],
        "venv": VENV_MLX,
        "pliki_modelu": pliki_mod,
        "pobranie_bajty": razem_b,
        "pobranie_tekst": gb_pl,
        "pobranie_tekst_en": gb_en,
        "zdanie": format!("{sprzet_et}: {} ({kwant}, MLX), pobiorę {gb_pl}", spec.repo),
        "zdanie_en": format!("{sprzet_et}: {} ({kwant}, MLX), I will download {gb_en}", spec.repo),
        "ostrzezenie": ostrzezenie,
        "ostrzezenie_en": ostrzezenie_en,
        "parametry": get(&k0, "flagi").cloned().unwrap_or_else(|| json!([])),
        "port": port,
        "adres": adres,
        "zainstalowany": zainstalowany_mod && zainstalowany_venv,
    }))
}

pub fn plan_hf<S: Swiat>(
    swiat: &mut S,
    app: &Path,
    link: &str,
    sprzet: Option<&Sprzet>,
    kwantyzacja: &str,
    u: Option<&sciezki::Uklad>,
    mut pobierz_json: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>>,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Value, BladL> {
    let sprzet = match sprzet {
        Some(s) => s.clone(),
        None => swiat.wykryj_sprzet_hook()?,
    };
    let info = sprawdz_hf(swiat, link, Some(&sprzet), pobierz_json.as_deref_mut())?;
    let spec = parsuj_link_hf(link)?;
    let kwantyzacje = get(&info, "kwantyzacje")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    let wybrana = if !kwantyzacja.is_empty() {
        match dopasuj_wariant_hf(&kwantyzacje, &spec, kwantyzacja)? {
            Some(w) => w,
            None => return Err(blad_i("brak_kwantyzacji_hf", "Nie znalazłem wariantu.", "Quantization was not found.")),
        }
    } else {
        let szuk = get_str(&info, "wybrana");
        kwantyzacje
            .iter()
            .find(|w| get_str(w, "id") == szuk)
            .cloned()
            .ok_or_else(|| BladL::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, szuk)))?
    };
    if get_str(&info, "format") == "mlx" {
        return plan_hf_mlx(swiat, app, &spec, &info, &wybrana, &sprzet, u, przerwanie);
    }
    let narz = manifest::wczytaj(app)?;
    let (backend, nazwy_narz) = wybierz_pakiety_llama(&sprzet, &narz);
    let mut pakiety_plan: Vec<Value> = Vec::new();
    for n in &nazwy_narz {
        let p = match manifest::plik(&narz, n, &sprzet.platforma) {
            Ok(p) => p,
            Err(manifest::BladPliku::BrakNarzedzia(msg)) => {
                return Err(BladL::Rdzen(Blad::komunikat(Rodzaj::BrakNarzedzia, msg)));
            }
            Err(manifest::BladPliku::Wartosc(b)) => return Err(b.into()),
        };
        let wersja = manifest::wersja(&narz, n)?;
        pakiety_plan.push(json!({
            "nazwa": n,
            "wersja": wersja,
            "url": get_or_null(&p, "url"),
            "sha256": get_or_null(&p, "sha256"),
            "rozmiar": get_int(&p, "rozmiar", 0),
            "format": get_or_null(&p, "format"),
        }));
    }
    let pliki_mod: Vec<Value> = get(&wybrana, "pliki")
        .and_then(|x| x.as_array())
        .map(|lista| {
            lista
                .iter()
                .map(|x| {
                    json!({
                        "cel": get_or_null(x, "cel"),
                        "url": get_or_null(x, "url"),
                        "sha256": get_or_null(x, "sha256"),
                        "rozmiar": get_int(x, "rozmiar", 0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let katalog_rel = format!("hf/{}--{}", spec.org, spec.repo);
    let m_wpis = json!({
        "katalog": katalog_rel,
        "zrodlo": format!("https://{}/{}", HF_HOST, spec.repo_id()),
        "rewizja": spec.rewizja,
        "licencja": "Hugging Face",
        "rola": "model lokalny (Hugging Face)",
        "pliki": pliki_mod,
    });
    let (parametry, kontekst) = parametry_ogolne(
        get_int(&wybrana, "rozmiar", 0),
        &sprzet,
        value_truthy(get(&wybrana, "moe")),
    );
    let sum_pak: i64 = pakiety_plan.iter().map(|p| get_int(p, "rozmiar", 0)).sum();
    let sum_mod: i64 = pliki_mod.iter().map(|p| get_int(p, "rozmiar", 0)).sum();
    let razem_b = sum_pak + sum_mod;
    let (gb_pl, gb_en) = format_rozmiar_str(razem_b);
    let sprzet_et = krotka_nazwa_gpu(&sprzet);
    let mut zainstalowany = false;
    if let Some(u) = u {
        let kat_mod = swiat.modele_katalog(&u.jarvo_dane().join("models"), &m_wpis)?;
        let bin = zlacz_wiele(&u.program, &["narzedzia", &nazwy_narz[0]]);
        zainstalowany = swiat.modele_gotowy(&kat_mod, &m_wpis)?
            && znajdz_binarke_w(swiat, &bin)?.is_some();
    }
    let mut ostrzezenie = String::new();
    let mut ostrzezenie_en = String::new();
    if !value_truthy(get(&wybrana, "miesci_sie")) {
        let rpl = get_str(&wybrana, "rozmiar_tekst");
        let ren = get_str(&wybrana, "rozmiar_tekst_en");
        ostrzezenie = format!("Ten wariant ({rpl}) może nie zmieścić się w pamięci tego komputera.");
        ostrzezenie_en = format!("This quantization ({ren}) may not fit in this computer's memory.");
    }
    let kwant = get_str(&wybrana, "kwantyzacja");
    Ok(json!({
        "mozliwy": true,
        "zrodlo": "hf",
        "format": "gguf",
        "format_etykieta": "GGUF",
        "silnik": "llama",
        "sprzet": sprzet.slownik(),
        "backend": backend,
        "model": {
            "id": spec.repo,
            "nazwa": spec.repo,
            "nazwa_pelna": format!("{} ({kwant})", spec.repo),
            "repo_id": spec.repo_id(),
            "kwantyzacja": kwant,
            "katalog": katalog_rel,
            "glowny_plik": get_or_null(&wybrana, "glowny_plik"),
            "mmproj_plik": get_or_null(&wybrana, "mmproj_plik"),
            "ma_wizje": value_truthy(get(&wybrana, "ma_wizje")),
            "moe": value_truthy(get(&wybrana, "moe")),
            "kontekst": kontekst,
            "pliki": pliki_mod.len(),
            "format": "gguf",
        },
        "hf": info,
        "wybrana_kwantyzacja": wybrana,
        "m_wpis": m_wpis,
        "pakiety": pakiety_plan,
        "pliki_modelu": pliki_mod,
        "pobranie_bajty": razem_b,
        "pobranie_tekst": gb_pl,
        "pobranie_tekst_en": gb_en,
        "zdanie": format!("{sprzet_et}: {} ({kwant}), pobiorę {gb_pl}", spec.repo),
        "zdanie_en": format!("{sprzet_et}: {} ({kwant}), I will download {gb_en}", spec.repo),
        "ostrzezenie": ostrzezenie,
        "ostrzezenie_en": ostrzezenie_en,
        "parametry": parametry,
        "port": PORT,
        "adres": ADRES,
        "zainstalowany": zainstalowany,
    }))
}

// ----------------------------------------------------------------------------------------------- binarka i usługa

fn rglob_nazwa(katalog: &Path, nazwa: &str, wynik: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(katalog) else { return };
    for wpis in rd.flatten() {
        let sciezka = wpis.path();
        let nazwa_pliku = wpis.file_name().to_string_lossy().into_owned();
        let Ok(typ) = wpis.file_type() else { continue };
        if nazwa_pliku == nazwa {
            wynik.push(sciezka.clone());
        }
        if typ.is_dir() {
            rglob_nazwa(&sciezka, nazwa, wynik);
        }
    }
}

fn rglob_wszystko(katalog: &Path, wynik: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(katalog) else { return };
    for wpis in rd.flatten() {
        let sciezka = wpis.path();
        wynik.push(sciezka.clone());
        if let Ok(typ) = wpis.file_type() {
            if typ.is_dir() {
                rglob_wszystko(&sciezka, wynik);
            }
        }
    }
}

pub fn znajdz_binarke_w<S: Swiat>(swiat: &mut S, katalog: &Path) -> Result<Option<PathBuf>, BladL> {
    if !katalog.is_dir() {
        return Ok(None);
    }
    let nazwy: [&str; 2] = if swiat.os_name()? == "nt" {
        ["llama-server.exe", "llama-server"]
    } else {
        ["llama-server", "llama-server.exe"]
    };
    for nazwa in nazwy {
        let bezp = katalog.join(nazwa);
        if bezp.is_file() {
            return Ok(Some(bezp));
        }
        let mut lista = Vec::new();
        rglob_nazwa(katalog, nazwa, &mut lista);
        lista.sort();
        for p in lista {
            if p.is_file() {
                return Ok(Some(p));
            }
        }
    }
    Ok(None)
}

pub fn sciezka_logu_serwera(u: &sciezki::Uklad, silnik: &str) -> PathBuf {
    zlacz_wiele(
        &u.stan,
        &[
            "logs",
            if silnik == "mlx" { "mlx-server.log" } else { "llama-server.log" },
        ],
    )
}

pub fn sciezka_serwera_mlx<S: Swiat>(swiat: &mut S, app: Option<&Path>) -> PathBuf {
    if let Some(app) = app {
        let kand = zlacz_wiele(app, &["jarvo", "mlx_serwer.py"]);
        if kand.is_file() {
            return kand;
        }
    }
    swiat.domyslna_sciezka_mlx()
}

pub fn polecenie_serwera_mlx<S: Swiat>(
    swiat: &mut S,
    python_mlx: &str,
    katalog_modelu: &str,
    parametry: Option<&[String]>,
    host: &str,
    port: u16,
    app: Option<&Path>,
) -> Vec<String> {
    let skrypt = sciezka_str(&sciezka_serwera_mlx(swiat, app));
    let mut wynik = vec![
        python_mlx.to_owned(),
        "-u".into(),
        skrypt,
        "--model".into(),
        katalog_modelu.to_owned(),
        "--host".into(),
        host.to_owned(),
        "--port".into(),
        port.to_string(),
    ];
    if let Some(p) = parametry {
        wynik.extend(p.iter().cloned());
    }
    wynik
}

pub fn port_wolny_rdzen(host: &str, port: u16) -> bool {
    std::net::TcpListener::bind((host, port)).is_ok()
}

pub fn wybierz_wolny_port<S: Swiat>(
    swiat: &mut S,
    preferowany: u16,
    host: &str,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<u16, BladL> {
    for p in preferowany..preferowany.saturating_add(20) {
        przerwanie()?;
        if swiat.port_wolny(host, p)? {
            return Ok(p);
        }
    }
    let gniazdo = std::net::TcpListener::bind((host, 0))
        .map_err(|e| BladL::Rdzen(Blad::bez_sciezki(e)))?;
    let port = gniazdo
        .local_addr()
        .map_err(|e| BladL::Rdzen(Blad::bez_sciezki(e)))?
        .port();
    Ok(port)
}

pub fn znajdz_program_narzedzia<S: Swiat>(
    _swiat: &mut S,
    u: &sciezki::Uklad,
    nazwa: &str,
    exe: &str,
) -> Result<Option<PathBuf>, BladL> {
    let narz = srodowisko::narzedzia(u);
    if let Some(wpis) = get(&narz, nazwa).filter(|x| x.is_object()) {
        let mut kandydaci: Vec<String> = match get(wpis, "bin") {
            Some(Value::Array(lista)) if !lista.is_empty() => lista
                .iter()
                .map(|x| value_str(Some(x)))
                .collect(),
            _ => vec![get_str(wpis, "katalog")],
        };
        if kandydaci.is_empty() {
            kandydaci.push(get_str(wpis, "katalog"));
        }
        for k in kandydaci {
            let p = zlacz(Path::new(&k), exe);
            if !k.is_empty() && p.is_file() {
                return Ok(Some(p));
            }
        }
    }
    let kat = zlacz_wiele(&u.program, &["narzedzia", nazwa]);
    if kat.is_dir() {
        let mut lista = Vec::new();
        rglob_nazwa(&kat, exe, &mut lista);
        lista.sort();
        for p in lista.into_iter().rev() {
            if p.is_file() {
                return Ok(Some(p));
            }
        }
    }
    Ok(None)
}

pub fn polecenie_serwera(
    binarka: &str,
    sciezka_modelu: &str,
    parametry: &[String],
    host: &str,
    port: u16,
    alias: &str,
    mmproj: Option<&str>,
    log_plik: Option<&str>,
) -> Vec<String> {
    let mut dodatki: Vec<String> = Vec::new();
    if parametry.iter().any(|x| x == "-ctv")
        && !parametry.iter().any(|x| x == "-fa")
        && !parametry.iter().any(|x| x == "--flash-attn")
    {
        dodatki.extend(["-fa", "on"].into_iter().map(String::from));
    }
    if !parametry.iter().any(|x| x == "-fit") && !parametry.iter().any(|x| x == "--fit") {
        dodatki.extend(["-fit", "off"].into_iter().map(String::from));
    }
    if let Some(log) = log_plik.filter(|x| !x.is_empty()) {
        if !parametry.iter().any(|x| x == "--log-file") {
            dodatki.push("--log-file".into());
            dodatki.push(log.to_owned());
        }
    }
    let mut wynik = vec![
        binarka.to_owned(),
        "--host".into(),
        host.to_owned(),
        "--port".into(),
        port.to_string(),
        "-m".into(),
        sciezka_modelu.to_owned(),
    ];
    if let Some(mm) = mmproj.filter(|x| !x.is_empty()) {
        wynik.push("--mmproj".into());
        wynik.push(mm.to_owned());
    }
    if !alias.is_empty() {
        wynik.push("--alias".into());
        wynik.push(alias.to_owned());
    }
    wynik.push("--metrics".into());
    wynik.extend(dodatki);
    wynik.extend(parametry.iter().cloned());
    wynik
}

pub fn blad_inteligentnej_kontroli(
    kod: Option<i64>,
    tekst: &str,
    winerror: Option<i64>,
    exc_tekst: Option<&str>,
) -> bool {
    if kod.is_some_and(|k| KOD_SMART_APP_CONTROL.contains(&k)) {
        return true;
    }
    if winerror == Some(4551) {
        return true;
    }
    let t = format!("{tekst} {}", exc_tekst.unwrap_or("")).to_lowercase();
    [
        "4551",
        "0xc0e90002",
        "c0e90002",
        "zły obraz",
        "kontroli aplikacji",
        "application control",
        "smart app control",
    ]
    .iter()
    .any(|w| t.contains(w))
}

pub fn sciezka_stanu_uslugi(u: &sciezki::Uklad) -> PathBuf {
    zlacz(&u.stan, PLIK_USLUGI)
}

pub fn wczytaj_stan_uslugi(u: &sciezki::Uklad) -> Value {
    let d = srodowisko::wczytaj_json(&sciezka_stanu_uslugi(u));
    if d.is_object() { d } else { json!({}) }
}

pub fn zapisz_stan_uslugi(u: &sciezki::Uklad, dane: &Value) -> Result<PathBuf, BladL> {
    fs::create_dir_all(&u.stan).map_err(|e| BladL::Rdzen(Blad::systemu(e, &u.stan)))?;
    let sciezka = sciezka_stanu_uslugi(u);
    let tekst = json_dumps_indent(dane);
    przenosne::zapisz_atomowo(&sciezka, tekst.as_bytes(), None, 20)?;
    Ok(sciezka)
}

pub fn nazwa_jednostki_systemd(u: &sciezki::Uklad) -> Result<String, BladL> {
    let bez = otoczenie::Bez {
        otoczenie: &otoczenie::Proces,
        nazwa: "JARVO_ROOT",
    };
    let domyslny = sciezki::korzen(&bez)?;
    let ten_sam = match (system::realpath(u.root.as_os_str()), system::realpath(domyslny.as_os_str())) {
        (Ok(a), Ok(b)) => a == b,
        _ => sciezka_str(&u.root) == sciezka_str(&domyslny),
    };
    if ten_sam {
        return Ok("jarvo-llama.service".into());
    }
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(realpath_str(&u.root).as_bytes());
    let hex = format!("{:x}", h.finalize());
    Ok(format!("jarvo-llama-{}.service", &hex[..8]))
}

fn shlex_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    let bezpieczny = s.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(c, '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-')
    });
    if bezpieczny {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}

pub fn tresc_jednostki_systemd(argv: &[String], katalog: &Path, nazwa_modelu: &str) -> String {
    let cmd: Vec<String> = argv.iter().map(|a| shlex_quote(a)).collect();
    let cmd = cmd.join(" ");
    let opis = if nazwa_modelu.is_empty() {
        "Jarvo llama-server".to_owned()
    } else {
        format!("Jarvo llama-server ({nazwa_modelu})")
    };
    format!(
        "[Unit]\nDescription={opis}\nAfter=network.target\n\n[Service]\nType=simple\nWorkingDirectory={}\nEnvironment=LD_LIBRARY_PATH={}\nExecStart={cmd}\nRestart=on-failure\nRestartSec=5\nTimeoutStopSec=30\n\n[Install]\nWantedBy=default.target\n",
        sciezka_str(katalog),
        sciezka_str(katalog)
    )
}

pub fn uruchom_systemd<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    argv: &[String],
    katalog: &Path,
    nazwa_modelu: &str,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<(bool, String), BladL> {
    if swiat.sys_platform() != "linux" || swiat.which("systemctl")?.is_none() {
        return Ok((false, "brak systemctl".into()));
    }
    let xdg = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty());
    let baza = match xdg {
        Some(x) => PathBuf::from(x),
        None => system::dom()?.join(".config"),
    };
    let katalog_u = zlacz_wiele(&baza, &["systemd", "user"]);
    fs::create_dir_all(&katalog_u).map_err(|e| BladL::Rdzen(Blad::systemu(e, &katalog_u)))?;
    let nazwa = nazwa_jednostki_systemd(u)?;
    let plik = zlacz(&katalog_u, &nazwa);
    let tresc = tresc_jednostki_systemd(argv, katalog, nazwa_modelu);
    przenosne::zapisz_atomowo(&plik, tresc.as_bytes(), None, 20)?;
    match swiat.zmiany_hosta_dopisz(
        "plik",
        &sciezka_str(&plik),
        "usługa systemd --user dla llama-server (jarvo local-ai)",
    ) {
        Ok(()) => {}
        Err(BladL::Przerwane) => return Err(BladL::Przerwane),
        Err(_) => {}
    }
    let daemon = vec!["systemctl".to_owned(), "--user".into(), "daemon-reload".into()];
    let (kod1, _) = wykonaj_cicho_rdzen(&daemon, 10.0, przerwanie)?;
    if kod1 != 0 {
        return Ok((false, "brak user busa systemd".into()));
    }
    let enable = vec![
        "systemctl".to_owned(),
        "--user".into(),
        "enable".into(),
        "--now".into(),
        nazwa.clone(),
    ];
    let (kod2, wyj2) = wykonaj_cicho_rdzen(&enable, 15.0, przerwanie)?;
    if kod2 != 0 {
        return Ok((
            false,
            if wyj2.is_empty() {
                "systemctl enable --now nie powiodło się".into()
            } else {
                wyj2
            },
        ));
    }
    let restart = vec![
        "systemctl".to_owned(),
        "--user".into(),
        "restart".into(),
        nazwa.clone(),
    ];
    let (kod3, _) = wykonaj_cicho_rdzen(&restart, 15.0, przerwanie)?;
    Ok((kod3 == 0, format!("systemd --user ({nazwa})")))
}

pub fn uruchom_proces_w_tle<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    argv: &[String],
    katalog: &Path,
    silnik: &str,
    log_plik: Option<&Path>,
    _przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<S::Proces, BladL> {
    let logi = zlacz(&u.stan, "logs");
    fs::create_dir_all(&logi).map_err(|e| BladL::Rdzen(Blad::systemu(e, &logi)))?;
    let cel_logu = if let Some(p) = log_plik {
        let p = system::pathlib(p.as_os_str());
        if let Some(parent) = p.parent().filter(|x| !x.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|e| BladL::Rdzen(Blad::systemu(e, parent)))?;
        }
        p
    } else if silnik == "mlx" {
        sciezka_logu_serwera(u, "mlx")
    } else {
        zlacz(
            &logi,
            if argv.iter().any(|x| x == "--log-file") {
                "llama-server.err.log"
            } else {
                "llama-server.log"
            },
        )
    };
    let mut env = swiat.env_os()?;
    if silnik == "mlx" {
        let hf = katalog_hf_mlx(&u.cache)?;
        ustaw_env(&mut env, "HF_HOME", &sciezka_str(&hf));
        ustaw_env(&mut env, "HF_HUB_OFFLINE", "1");
        ustaw_env(&mut env, "PYTHONUNBUFFERED", "1");
    } else if swiat.sys_platform().starts_with("linux") {
        let stara = env
            .iter()
            .find(|(k, _)| k == "LD_LIBRARY_PATH")
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let nowa = if stara.is_empty() {
            sciezka_str(katalog)
        } else {
            format!("{}:{stara}", sciezka_str(katalog))
        };
        ustaw_env(&mut env, "LD_LIBRARY_PATH", &nowa);
    }
    let os_name = swiat.os_name()?;
    let (creationflags, start_new_session) = if os_name == "nt" {
        (Some(swiat.flagi_tla()?), false)
    } else {
        (None, true)
    };
    let opis = OpisProcesu {
        argv: argv.to_vec(),
        katalog: katalog.to_path_buf(),
        env,
        log_plik: cel_logu,
        creationflags,
        start_new_session,
    };
    match swiat.uruchom_proces(&opis) {
        Ok(p) => Ok(p),
        Err(BladUruchomienia::Przerwane) => Err(BladL::Przerwane),
        Err(BladUruchomienia::OsError { tekst, winerror }) => {
            if blad_inteligentnej_kontroli(None, "", winerror, Some(&tekst)) {
                Err(blad_i(
                    "smart_app_control",
                    KOMUNIKAT_SMART_APP_CONTROL_PL,
                    KOMUNIKAT_SMART_APP_CONTROL_EN,
                ))
            } else {
                let nazwa_s = if silnik == "mlx" { "mlx_lm" } else { "llama-server" };
                Err(blad_i(
                    "start_serwera",
                    format!("Nie udało się uruchomić {nazwa_s}: {tekst}"),
                    format!("Could not start {nazwa_s}: {tekst}"),
                ))
            }
        }
    }
}

fn ustaw_env(env: &mut Vec<(String, String)>, klucz: &str, wartosc: &str) {
    if let Some((_, v)) = env.iter_mut().find(|(k, _)| k == klucz) {
        *v = wartosc.to_owned();
    } else {
        env.push((klucz.to_owned(), wartosc.to_owned()));
    }
}

fn spij(sekundy: f64, przerwanie: &mut dyn FnMut() -> Result<(), BladL>) -> Result<(), BladL> {
    if sekundy <= 0.0 {
        return Ok(());
    }
    let koniec = Instant::now() + Duration::from_secs_f64(sekundy);
    loop {
        przerwanie()?;
        let teraz = Instant::now();
        if teraz >= koniec {
            return Ok(());
        }
        let zostalo = koniec.saturating_duration_since(teraz).min(Duration::from_millis(20));
        std::thread::sleep(zostalo);
    }
}

pub fn czekaj_na_serwer<S: Swiat>(
    swiat: &mut S,
    adres: &str,
    proc: Option<&mut S::Proces>,
    limit_s: f64,
    sprawdz_fn: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>>,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Value, BladL> {
    let mut domyslny = |a: &str| swiat.local_ai_modele(a, 2.0);
    let mut sprawdz = match sprawdz_fn {
        Some(f) => f,
        None => &mut domyslny,
    };
    let mut proc = proc;
    let koniec = Instant::now() + Duration::from_secs_f64(limit_s.max(0.0));
    while Instant::now() < koniec {
        przerwanie()?;
        if let Some(p) = proc.as_deref_mut() {
            if let Some(kod) = p.poll()? {
                if blad_inteligentnej_kontroli(Some(kod as i64), "", None, None) {
                    return Err(blad_i(
                        "smart_app_control",
                        KOMUNIKAT_SMART_APP_CONTROL_PL,
                        KOMUNIKAT_SMART_APP_CONTROL_EN,
                    ));
                }
                return Err(blad_i(
                    "serwer_padl",
                    format!("llama-server zamknął się podczas startu (kod {kod}). Sprawdź dziennik llama-server.log."),
                    format!("llama-server exited during startup (code {kod}). Check llama-server.log."),
                ));
            }
        }
        let lista = sprawdz(adres)?;
        if truthy(&lista) {
            return Ok(lista);
        }
        spij(1.0, przerwanie)?;
    }
    Err(blad_i(
        "serwer_timeout",
        format!("llama-server nie odpowiedział pod {adres} w {} s. Model może się jeszcze wczytywać.", limit_s as i64),
        format!("llama-server did not respond at {adres} within {} s. The model may still be loading.", limit_s as i64),
    ))
}

pub fn procesy_na_porcie<S: Swiat>(
    swiat: &mut S,
    port: u16,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Vec<(i32, String)>, BladL> {
    let mut pary: Vec<(String, String)> = Vec::new();
    if swiat.os_name()? == "nt" {
        let cmd = format!(
            "Get-NetTCPConnection -LocalPort {port} -State Listen -ErrorAction SilentlyContinue | ForEach-Object {{ $p = Get-Process -Id $_.OwningProcess -ErrorAction SilentlyContinue; if ($p) {{ \"$($p.Id) $($p.ProcessName)\" }} }}"
        );
        let argv = vec![
            "powershell".to_owned(),
            "-NoProfile".into(),
            "-Command".into(),
            cmd,
        ];
        let (_k, wyj) = wykonaj_cicho_rdzen(&argv, 15.0, przerwanie)?;
        for linia in wyj.lines() {
            let t = linia.trim();
            if t.is_empty() {
                continue;
            }
            if let Some(idx) = t.find(char::is_whitespace) {
                let (a, b) = t.split_at(idx);
                pary.push((a.to_owned(), pytanie_strip(b).to_owned()));
            }
        }
    } else {
        let argv = vec![
            "lsof".to_owned(),
            "-nP".into(),
            format!("-iTCP:{port}"),
            "-sTCP:LISTEN".into(),
            "-Fpc".into(),
        ];
        let (_k, wyj) = wykonaj_cicho_rdzen(&argv, 10.0, przerwanie)?;
        let mut pid = String::new();
        for linia in wyj.lines() {
            if let Some(rest) = linia.strip_prefix('p') {
                pid = rest.to_owned();
            } else if let Some(rest) = linia.strip_prefix('c') {
                if !pid.is_empty() {
                    pary.push((pid.clone(), rest.to_owned()));
                }
            }
        }
        if pary.is_empty() && swiat.sys_platform() == "linux" {
            let argv = vec![
                "ss".to_owned(),
                "-ltnpH".into(),
                format!("sport = :{port}"),
            ];
            let (_k, wyj) = wykonaj_cicho_rdzen(&argv, 10.0, przerwanie)?;
            let mut reszta = wyj.as_str();
            while let Some(i) = reszta.find("users:((\"") {
                reszta = &reszta[i + "users:((\"".len()..];
                let Some(koniec_nazwy) = reszta.find('"') else { break };
                let nazwa = reszta[..koniec_nazwy].to_owned();
                let po = &reszta[koniec_nazwy + 1..];
                if let Some(dalej) = po.strip_prefix(",pid=") {
                    let mut j = 0;
                    for c in dalej.chars() {
                        if c.is_ascii_digit() {
                            j += c.len_utf8();
                        } else {
                            break;
                        }
                    }
                    if j > 0 {
                        pary.push((dalej[..j].to_owned(), nazwa));
                        reszta = &dalej[j..];
                    } else {
                        reszta = dalej;
                    }
                } else {
                    reszta = po;
                }
            }
        }
    }
    let mut wynik: BTreeSet<(i32, String)> = BTreeSet::new();
    for (pid, nazwa) in pary {
        if !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(n) = pid.parse::<i32>() {
                wynik.insert((n, pytanie_strip(&nazwa).to_owned()));
            }
        }
    }
    Ok(wynik.into_iter().collect())
}

pub fn zatrzymaj_poprzedni_serwer<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    limit_s: f64,
    port: Option<u16>,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<(), BladL> {
    let stan = wczytaj_stan_uslugi(u);
    let silnik_pop = if get(&stan, "silnik").is_some_and(truthy) {
        get_str(&stan, "silnik")
    } else {
        "llama".to_owned()
    };
    if value_truthy(get(&stan, "wlaczony")) {
        let mut nowy = stan.clone();
        if let Some(m) = nowy.as_object_mut() {
            m.insert("wlaczony".into(), json!(false));
        }
        zapisz_stan_uslugi(u, &nowy)?;
    }
    if swiat.sys_platform() == "linux" && swiat.which("systemctl")?.is_some() {
        let argv = vec![
            "systemctl".to_owned(),
            "--user".into(),
            "stop".into(),
            nazwa_jednostki_systemd(u)?,
        ];
        let _ = wykonaj_cicho_rdzen(&argv, LIMIT_STOPU_SERWERA + 5.0, przerwanie)?;
    }
    let port_cel = match port {
        Some(p) => p,
        None => {
            let p = get_int(&stan, "port", 0);
            if p != 0 { p as u16 } else { PORT }
        }
    };
    let start = Instant::now();
    loop {
        przerwanie()?;
        if swiat.port_wolny(HOST, port_cel)? {
            return Ok(());
        }
        let minelo = start.elapsed().as_secs_f64();
        if minelo >= 2.0 {
            let procesy = procesy_na_porcie(swiat, port_cel, przerwanie)?;
            let dozwolone = |n: &str| {
                let low = n.to_lowercase();
                if silnik_pop == "mlx" {
                    low.contains("python") || low.contains("mlx") || low.contains("llama")
                } else {
                    low.contains("llama")
                }
            };
            let obce: Vec<&String> = procesy
                .iter()
                .filter(|(_, n)| !dozwolone(n))
                .map(|(_, n)| n)
                .collect();
            if let Some(first) = obce.first() {
                return Err(blad_i(
                    "port_zajety",
                    format!("Port {port_cel} na tym komputerze zajmuje inny program ({first}). Zamknij go i zainstaluj model jeszcze raz."),
                    format!("Port {port_cel} on this computer is used by another program ({first}). Close it and install the model again."),
                ));
            }
            let twardo = !(minelo < limit_s / 2.0 || swiat.os_name()? == "nt");
            for (pid, _) in procesy {
                swiat.zabij_proces(pid, twardo);
            }
        }
        if minelo >= limit_s {
            return Err(blad_i(
                "port_zajety",
                format!("Port {port_cel} na tym komputerze jest zajęty i nie udało się go zwolnić."),
                format!("Port {port_cel} on this computer is busy and could not be freed."),
            ));
        }
        spij(0.5, przerwanie)?;
    }
}

pub fn zakoncz_proces<P: Proces>(
    proc: Option<&mut P>,
    limit_s: Option<f64>,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<(), BladL> {
    let Some(proc) = proc else { return Ok(()) };
    if proc.poll()?.is_some() {
        return Ok(());
    }
    if !proc.terminate()? {
        return Ok(());
    }
    let limit = limit_s.unwrap_or(LIMIT_STOPU_SERWERA);
    if proc.wait(limit, przerwanie)? {
        return Ok(());
    }
    if !proc.kill()? {
        return Ok(());
    }
    let _ = proc.wait(10.0, przerwanie)?;
    Ok(())
}

pub fn limit_startu_s(rozmiar_bajty: i64) -> f64 {
    90.0 + 15.0 * rozmiar_bajty as f64 / 1024f64.powi(3)
}

fn linia_blad_pamieci(linia: &str) -> bool {
    let l = linia.to_lowercase();
    if l.contains("insufficient memory")
        || l.contains("kiogpucommandbuffercallbackerroroutofmemory")
        || l.contains("backend is in error state")
        || l.contains("compute error")
        || l.contains("failed to allocate")
        || l.contains("out of memory")
        || l.contains("outofdevicememory")
        || l.contains("mlx_lm.server generation thread died")
        || l.contains("memory limit")
    {
        return true;
    }
    if let Some(i) = l.find("command buffer") {
        if l[i + "command buffer".len()..].contains("failed") {
            return true;
        }
    }
    if let Some(i) = l.find("device memory allocation") {
        if l[i + "device memory allocation".len()..].contains("failed") {
            return true;
        }
    }
    if let Some(i) = l.find("metal") {
        if l[i + "metal".len()..].contains("memory") {
            return true;
        }
    }
    false
}

pub fn wykryj_blad_pamieci_w_tekscie(tekst: &str) -> String {
    for linia in tekst.lines() {
        if linia_blad_pamieci(linia) {
            let norm: Vec<&str> = linia.split_whitespace().collect();
            return skroc(&norm.join(" "), 200);
        }
    }
    String::new()
}

pub fn rozmiar_pliku(sciezka: Option<&Path>) -> i64 {
    match sciezka {
        None => 0,
        Some(p) => fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0),
    }
}

pub fn czytaj_log_od(sciezka: Option<&Path>, offset: i64, maks_bajtow: i64) -> String {
    let Some(sciezka) = sciezka else { return String::new() };
    let Ok(st) = fs::metadata(sciezka) else { return String::new() };
    let st_size = st.len() as i64;
    let start = if offset >= 0 && offset <= st_size {
        offset
    } else {
        (st_size - maks_bajtow).max(0)
    };
    let start = if st_size - start > maks_bajtow {
        st_size - maks_bajtow
    } else {
        start
    };
    if st_size <= start {
        return String::new();
    }
    let Ok(mut f) = fs::File::open(sciezka) else { return String::new() };
    if f.seek(SeekFrom::Start(start as u64)).is_err() {
        return String::new();
    }
    let mut bufor = vec![0u8; maks_bajtow as usize];
    let Ok(n) = f.read(&mut bufor) else { return String::new() };
    String::from_utf8_lossy(&bufor[..n]).into_owned()
}

pub fn migawka_logow_serwera(
    u: &sciezki::Uklad,
    log_plik: Option<&Path>,
) -> Vec<(PathBuf, i64)> {
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Some(p) = log_plik {
        kandydaci.push(p.to_path_buf());
    }
    kandydaci.push(sciezka_logu_serwera(u, "llama"));
    kandydaci.push(sciezka_logu_serwera(u, "mlx"));
    kandydaci.push(zlacz_wiele(&u.stan, &["logs", "llama-server.err.log"]));
    kandydaci.push(zlacz(&u.logi, "llama.log"));
    let mut wynik: Vec<(PathBuf, i64)> = Vec::new();
    for p in kandydaci {
        if wynik.iter().any(|(x, _)| *x == p) {
            continue;
        }
        let r = rozmiar_pliku(Some(&p));
        wynik.push((p, r));
    }
    wynik
}

pub fn blad_pamieci_w_logach(logi_od: Option<&[(PathBuf, i64)]>) -> String {
    let Some(logi_od) = logi_od else { return String::new() };
    for (sciezka, offset) in logi_od {
        let znal = wykryj_blad_pamieci_w_tekscie(&czytaj_log_od(Some(sciezka), *offset, 512 * 1024));
        if !znal.is_empty() {
            return znal;
        }
    }
    String::new()
}

pub fn blad_za_malo_pamieci(szczegol: &str) -> BladInstalacji {
    let dop = if szczegol.is_empty() {
        String::new()
    } else {
        format!(" ({szczegol})")
    };
    BladInstalacji::nowy(
        "za_malo_pamieci",
        format!("Serwer modelu zgłosił brak pamięci karty albo błąd obliczeń podczas próby odpowiedzi{dop}."),
        format!("The model server reported out of memory or a compute error during the response check{dop}."),
    )
}

pub fn sprawdz_odpowiedz_serwera<S: Swiat>(
    swiat: &mut S,
    adres: &str,
    model: &str,
    timeout: f64,
    proc: Option<&mut S::Proces>,
    logi_od: Option<&[(PathBuf, i64)]>,
    max_tokens: i64,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Value, BladL> {
    let url = format!("{}/chat/completions", adres.trim_end_matches('/'));
    let model_eff = if model.is_empty() { "local" } else { model };
    let cialo = serde_json::to_string(&json!({
        "model": model_eff,
        "messages": [{"role": "user", "content": "ok"}],
        "max_tokens": max_tokens.max(1),
        "stream": false,
    }))
    .unwrap_or_else(|_| "{}".into())
    .into_bytes();
    let koniec = Instant::now() + Duration::from_secs_f64(timeout.max(1.0));
    let mut proc = proc;
    loop {
        przerwanie()?;
        let zostalo = koniec.saturating_duration_since(Instant::now()).as_secs_f64().max(1.0);
        let naglowki = vec![
            ("Content-Type".to_owned(), "application/json".to_owned()),
            ("Accept".to_owned(), "application/json".to_owned()),
        ];
        match swiat.http_post(&url, &cialo, &naglowki, zostalo, 256 * 1024) {
            Err(BladHttp::Http { kod, tresc, .. }) => {
                let tresc_bl = String::from_utf8_lossy(&tresc).into_owned();
                let blad_log = blad_pamieci_w_logach(logi_od);
                if !blad_log.is_empty() {
                    return Err(BladL::Instalacji(blad_za_malo_pamieci(&blad_log)));
                }
                let blad_odp = wykryj_blad_pamieci_w_tekscie(&tresc_bl);
                if !blad_odp.is_empty() {
                    return Err(BladL::Instalacji(blad_za_malo_pamieci(&blad_odp)));
                }
                if kod == 503 && Instant::now() < koniec {
                    spij(0.5, przerwanie)?;
                    continue;
                }
                if let Some(p) = proc.as_deref_mut() {
                    if let Some(kod_p) = p.poll()? {
                        if blad_inteligentnej_kontroli(Some(kod_p as i64), "", None, None) {
                            return Err(blad_i(
                                "smart_app_control",
                                KOMUNIKAT_SMART_APP_CONTROL_PL,
                                KOMUNIKAT_SMART_APP_CONTROL_EN,
                            ));
                        }
                        return Err(blad_i(
                            "serwer_padl",
                            format!("llama-server zamknął się podczas próby odpowiedzi (kod {kod_p})."),
                            format!("llama-server exited during response check (code {kod_p})."),
                        ));
                    }
                }
                let krotka = skroc(&tresc_bl, 140);
                return Err(blad_i(
                    "serwer_blad",
                    format!("llama-server zwrócił błąd HTTP {kod} na próbnej wiadomości ({krotka})."),
                    format!("llama-server returned HTTP {kod} on the test message ({krotka})."),
                ));
            }
            Err(BladHttp::Polaczenie { tekst, .. }) => {
                let blad_log = blad_pamieci_w_logach(logi_od);
                if !blad_log.is_empty() {
                    return Err(BladL::Instalacji(blad_za_malo_pamieci(&blad_log)));
                }
                if let Some(p) = proc.as_deref_mut() {
                    if let Some(kod_p) = p.poll()? {
                        if blad_inteligentnej_kontroli(Some(kod_p as i64), "", None, None) {
                            return Err(blad_i(
                                "smart_app_control",
                                KOMUNIKAT_SMART_APP_CONTROL_PL,
                                KOMUNIKAT_SMART_APP_CONTROL_EN,
                            ));
                        }
                        return Err(blad_i(
                            "serwer_padl",
                            format!("llama-server zamknął się podczas próby odpowiedzi (kod {kod_p})."),
                            format!("llama-server exited during response check (code {kod_p})."),
                        ));
                    }
                }
                return Err(blad_i(
                    "serwer_timeout",
                    format!("llama-server nie wygenerował próbnej odpowiedzi w {} s ({tekst}).", timeout as i64),
                    format!("llama-server did not generate a test reply within {} s ({tekst}).", timeout as i64),
                ));
            }
            Err(BladHttp::Przerwane) => return Err(BladL::Przerwane),
            Ok(surowe) => {
                let surowe_str = String::from_utf8_lossy(&surowe).into_owned();
                let blad_log = blad_pamieci_w_logach(logi_od);
                if !blad_log.is_empty() {
                    return Err(BladL::Instalacji(blad_za_malo_pamieci(&blad_log)));
                }
                let blad_odp = wykryj_blad_pamieci_w_tekscie(&surowe_str);
                if !blad_odp.is_empty() {
                    return Err(BladL::Instalacji(blad_za_malo_pamieci(&blad_odp)));
                }
                let dane: Value = match serde_json::from_str(&surowe_str) {
                    Ok(v) => v,
                    Err(_) => {
                        return Err(blad_i(
                            "serwer_blad",
                            "llama-server zwrócił nieczytelny wynik na próbnej wiadomości.",
                            "llama-server returned unreadable output on the test message.",
                        ));
                    }
                };
                if let Some(err) = get(&dane, "error").filter(|x| truthy(x)) {
                    let err_txt = manifest::tekst_pythona(err);
                    if !wykryj_blad_pamieci_w_tekscie(&err_txt).is_empty() {
                        return Err(BladL::Instalacji(blad_za_malo_pamieci(&skroc(&err_txt, 160))));
                    }
                    let krotka = skroc(&err_txt, 140);
                    return Err(blad_i(
                        "serwer_blad",
                        format!("llama-server zgłosił błąd na próbnej wiadomości: {krotka}"),
                        format!("llama-server reported an error on the test message: {krotka}"),
                    ));
                }
                let ma_choices = dane.is_object()
                    && get(&dane, "choices")
                        .and_then(|x| x.as_array())
                        .is_some_and(|l| !l.is_empty());
                if !ma_choices {
                    return Err(blad_i(
                        "serwer_blad",
                        "Serwer modelu nie zwrócił odpowiedzi na próbnej wiadomości.",
                        "The model server returned no choices on the test message.",
                    ));
                }
                if let Some(wybor0) = dane
                    .get("choices")
                    .and_then(|x| x.as_array())
                    .and_then(|l| l.first())
                    .filter(|x| x.is_object())
                {
                    if let Some(wiad) = get(wybor0, "message").filter(|x| x.is_object()) {
                        let ma_tresc = ["content", "reasoning", "reasoning_content", "tool_calls"]
                            .iter()
                            .any(|k| value_truthy(get(wiad, k)));
                        if !ma_tresc && !value_truthy(get(wybor0, "text")) {
                            return Err(blad_i(
                                "serwer_blad",
                                "Serwer modelu zwrócił pustą odpowiedź na próbnej wiadomości.",
                                "The model server returned an empty reply on the test message.",
                            ));
                        }
                    }
                }
                return Ok(dane);
            }
        }
    }
}

pub fn uruchom_z_doborem_okna<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    binarka: &Path,
    sciezka_modelu: &Path,
    baza: &[String],
    kandydaci: &[Value],
    alias: &str,
    mmproj: Option<&Path>,
    limit_s: f64,
    limit_proby_s: f64,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<(S::Proces, Vec<String>, Value, Value), BladL> {
    let log_plik = sciezka_logu_serwera(u, "llama");
    if let Some(parent) = log_plik.parent() {
        fs::create_dir_all(parent).map_err(|e| BladL::Rdzen(Blad::systemu(e, parent)))?;
    }
    for (i, k) in kandydaci.iter().enumerate() {
        let mut parametry = baza.to_vec();
        parametry.extend(lista_napisow(get(k, "flagi")));
        let argv = polecenie_serwera(
            &sciezka_str(binarka),
            &sciezka_str(sciezka_modelu),
            &parametry,
            HOST,
            PORT,
            alias,
            mmproj.map(sciezka_str).as_deref(),
            Some(&sciezka_str(&log_plik)),
        );
        let logi_od = migawka_logow_serwera(u, Some(&log_plik));
        let mut proc = swiat.uruchom_proces_w_tle_hook(u, &argv, binarka.parent().unwrap_or(Path::new("")), None, None)?;
        let wynik = (|| -> Result<(Vec<String>, Value, Value), BladL> {
            let lista = swiat.czekaj_na_serwer_hook(ADRES, Some(&mut proc), limit_s)?;
            let pierwszy = pierwszy_klucz(&lista, if alias.is_empty() { "local" } else { alias });
            swiat.sprawdz_odpowiedz_serwera_hook(
                ADRES,
                &pierwszy,
                limit_proby_s,
                Some(&mut proc),
                Some(&logi_od),
                None,
            )?;
            Ok((argv, k.clone(), lista))
        })();
        match wynik {
            Ok((argv, k, lista)) => return Ok((proc, argv, k, lista)),
            Err(BladL::Instalacji(e)) => {
                zakoncz_proces(Some(&mut proc), None, przerwanie)?;
                if e.kod != "serwer_padl" && e.kod != "za_malo_pamieci" {
                    return Err(BladL::Instalacji(e));
                }
                for _ in 0..25 {
                    if swiat.port_wolny(HOST, PORT)? {
                        break;
                    }
                    spij(0.2, przerwanie)?;
                }
                if i == kandydaci.len().saturating_sub(1) {
                    let okno = get_int(k, "kontekst", 0);
                    return Err(blad_i(
                        "za_malo_pamieci",
                        format!("Model nie uruchomił się nawet z najmniejszym oknem, z którym pracuje Jarvo ({okno} tokenów). Najczęściej brakuje pamięci: wybierz mniejszy model albo mniejszą kwantyzację. Szczegóły w dzienniku llama-server.log."),
                        format!("The model did not start even with the smallest window Jarvo works with ({okno} tokens). Usually memory is too small: pick a smaller model or quantization. Details in llama-server.log."),
                    ));
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(blad_i(
        "start_serwera",
        "Brak ustawień okna do próby.",
        "No window settings to try.",
    ))
}

pub fn uruchom_z_doborem_okna_mlx<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    python_mlx: &Path,
    katalog_modelu: &Path,
    kandydaci: &[Value],
    port: u16,
    limit_s: f64,
    limit_proby_s: f64,
    app: Option<&Path>,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<(S::Proces, Vec<String>, Value, Value), BladL> {
    let log_plik = sciezka_logu_serwera(u, "mlx");
    if let Some(parent) = log_plik.parent() {
        fs::create_dir_all(parent).map_err(|e| BladL::Rdzen(Blad::systemu(e, parent)))?;
    }
    let adres = format!("http://{HOST}:{port}/v1");
    let mut unikalni: Vec<Value> = Vec::new();
    let mut widziane: HashSet<Vec<String>> = HashSet::new();
    for k in kandydaci {
        let klucz = lista_napisow(get(k, "flagi"));
        if widziane.insert(klucz) {
            unikalni.push(k.clone());
        }
    }
    for (i, k) in unikalni.iter().enumerate() {
        let flagi = lista_napisow(get(k, "flagi"));
        let argv = polecenie_serwera_mlx(
            swiat,
            &sciezka_str(python_mlx),
            &sciezka_str(katalog_modelu),
            Some(&flagi),
            HOST,
            port,
            app,
        );
        let logi_od = migawka_logow_serwera(u, Some(&log_plik));
        let mut proc = swiat.uruchom_proces_w_tle_hook(
            u,
            &argv,
            katalog_modelu,
            Some("mlx"),
            Some(&log_plik),
        )?;
        let wynik = (|| -> Result<(Vec<String>, Value, Value), BladL> {
            let lista = swiat.czekaj_na_serwer_hook(&adres, Some(&mut proc), limit_s.min(45.0))?;
            let domyslny = realpath_str(katalog_modelu);
            let pierwszy = pierwszy_klucz(&lista, &domyslny);
            swiat.sprawdz_odpowiedz_serwera_hook(
                &adres,
                &pierwszy,
                limit_proby_s.max(limit_s),
                Some(&mut proc),
                Some(&logi_od),
                Some(16),
            )?;
            Ok((argv, k.clone(), lista))
        })();
        match wynik {
            Ok((argv, k, lista)) => return Ok((proc, argv, k, lista)),
            Err(BladL::Instalacji(e)) => {
                zakoncz_proces(Some(&mut proc), None, przerwanie)?;
                if e.kod != "serwer_padl" && e.kod != "za_malo_pamieci" {
                    return Err(BladL::Instalacji(e));
                }
                for _ in 0..25 {
                    if swiat.port_wolny(HOST, port)? {
                        break;
                    }
                    spij(0.2, przerwanie)?;
                }
                if i == unikalni.len().saturating_sub(1) {
                    let okno = get_int(k, "kontekst", 0);
                    return Err(blad_i(
                        "za_malo_pamieci",
                        format!("Model MLX nie uruchomił się w pamięci tego Maca ({okno} tokenów). Wybierz mniejszy model albo niższą kwantyzację. Szczegóły w dzienniku mlx-server.log."),
                        format!("The MLX model did not start in this Mac's memory ({okno} tokens). Pick a smaller model or lower quantization. Details in mlx-server.log."),
                    ));
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(blad_i(
        "start_serwera",
        "Brak ustawień MLX do próby.",
        "No MLX settings to try.",
    ))
}

fn pierwszy_klucz(v: &Value, domyslny: &str) -> String {
    v.as_object()
        .and_then(|m| m.keys().next())
        .cloned()
        .unwrap_or_else(|| domyslny.to_owned())
}

fn ustaw_w_mapie(v: &mut Value, klucz: &str, wartosc: Value) {
    if let Some(m) = v.as_object_mut() {
        m.insert(klucz.to_owned(), wartosc);
    }
}

struct Zglaszacz<'a> {
    postep: Option<&'a mut dyn FnMut(Value) -> Result<(), BladL>>,
}

impl Zglaszacz<'_> {
    fn zglos(
        &mut self,
        etap: &str,
        opis: &str,
        opis_en: &str,
        pobrano: i64,
        razem: i64,
    ) -> Result<(), BladL> {
        if let Some(cb) = self.postep.as_deref_mut() {
            let procent = if razem > 0 {
                ((pobrano * 100) / razem).clamp(0, 100)
            } else {
                0
            };
            let ev = json!({
                "etap": etap,
                "opis": opis,
                "opis_en": opis_en,
                "pobrano": pobrano,
                "razem": razem,
                "procent": procent,
            });
            cb(ev)?;
        }
        Ok(())
    }
}

fn przygotuj_model<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    pasek: bool,
    zglaszacz: &mut Zglaszacz<'_>,
    plan: &Value,
    m_wpis: &Value,
    sprzet: &Sprzet,
    b_baza: i64,
    b_razem: i64,
) -> Result<(String, PathBuf, Option<PathBuf>, i64, Vec<String>, Vec<Value>), BladL> {
    let model = get(plan, "model").cloned().unwrap_or_else(|| json!({}));
    let mid = get_str(&model, "id");
    let nazwa_mod = get_str(&model, "nazwa");
    zglaszacz.zglos(
        "model",
        &format!("Pobieram model {nazwa_mod}…"),
        &format!("Downloading model {nazwa_mod}…"),
        b_baza,
        b_razem,
    )?;
    {
        let mut cb_mod = |mam: i64, _r: i64, _nm: &str| -> Result<(), BladL> {
            zglaszacz.zglos(
                "model",
                &format!("Pobieram model {nazwa_mod}…"),
                &format!("Downloading model {nazwa_mod}…"),
                b_baza + mam,
                b_razem,
            )
        };
        let postep_dyn: &mut dyn FnMut(i64, i64, &str) -> Result<(), BladL> = &mut cb_mod;
        match swiat.modele_zainstaluj(
            &mid,
            m_wpis,
            &u.jarvo_dane().join("models"),
            pasek,
            Some(postep_dyn),
        ) {
            Ok(()) => {}
            Err(BladL::Przerwane) => return Err(BladL::Przerwane),
            Err(BladL::Zewnetrzny(e)) => {
                return Err(blad_i("blad_pobierania", e.clone(), e));
            }
            Err(e) => return Err(e),
        }
    }
    let kat_modelu = swiat.modele_katalog(&u.jarvo_dane().join("models"), m_wpis)?;
    let glowny = get_str(&model, "glowny_plik");
    let sciezka_modelu = zlacz(&kat_modelu, &glowny);
    if !sciezka_modelu.is_file() {
        let nazwa = basename(&glowny);
        return Err(blad_i(
            "brak_pliku_modelu",
            format!("Brak pliku modelu {nazwa}."),
            format!("Missing model file {nazwa}."),
        ));
    }
    let mmproj_rel = get_str(&model, "mmproj_plik");
    let sciezka_mmproj = if mmproj_rel.is_empty() {
        None
    } else {
        let p = zlacz(&kat_modelu, &mmproj_rel);
        if !p.is_file() {
            let nazwa = basename(&mmproj_rel);
            return Err(blad_i(
                "brak_pliku_modelu",
                format!("Brak pliku wizji {nazwa}."),
                format!("Missing vision file {nazwa}."),
            ));
        }
        Some(p)
    };
    let mut rozm_modelu: i64 = get(plan, "pliki_modelu")
        .and_then(|x| x.as_array())
        .map(|l| l.iter().map(|x| get_int(x, "rozmiar", 0)).sum())
        .unwrap_or(0);
    if rozm_modelu == 0 {
        rozm_modelu = fs::metadata(&sciezka_modelu)
            .map_err(|e| BladL::Rdzen(Blad::systemu(e, &sciezka_modelu)))?
            .len() as i64;
    }
    let parametry = lista_napisow(get(plan, "parametry"));
    let mut baza = bez_flag_okna(&parametry);
    let okno = okno_z_argv(&parametry);
    let kandydaci = if okno >= KONTEKST_MIN {
        baza = parametry.clone();
        vec![json!({"kontekst": okno, "kv": "", "miesci_sie": true, "flagi": []})]
    } else {
        let mut meta_gguf = metadane_gguf(&sciezka_modelu);
        if !truthy(&meta_gguf) {
            meta_gguf = get(&katalog_modeli(), &mid)
                .and_then(|m| get(m, "meta"))
                .cloned()
                .unwrap_or_else(|| json!({}));
        }
        kandydaci_okna(&meta_gguf, rozm_modelu, sprzet, ub_z_argv(&baza, 512), true)
    };
    Ok((mid, sciezka_modelu, sciezka_mmproj, rozm_modelu, baza, kandydaci))
}

pub fn zainstaluj<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    app: &Path,
    sprzet: Option<&Sprzet>,
    model_id: &str,
    hf: &str,
    kwantyzacja: &str,
    domyslny: bool,
    pasek: bool,
    mut postep: Option<&mut dyn FnMut(Value) -> Result<(), BladL>>,
    uruchom_serwer: bool,
    mut pobierz_json: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>>,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Value, BladL> {
    let sprzet_eff = match sprzet {
        Some(s) => s.clone(),
        None => swiat.wykryj_sprzet_hook()?,
    };
    let mut zglaszacz = Zglaszacz { postep: postep.as_deref_mut() };
    let mut plan;
    let mut m_wpis;
    if !hf.is_empty() {
        plan = plan_hf(
            swiat,
            app,
            hf,
            Some(&sprzet_eff),
            kwantyzacja,
            Some(u),
            pobierz_json.as_deref_mut(),
            przerwanie,
        )?;
        if get_str(&plan, "silnik") == "mlx" {
            let mut zglos_mlx = |etap: &str, opis: &str, opis_en: &str, pobrano: i64, razem: i64| {
                zglaszacz.zglos(etap, opis, opis_en, pobrano, razem)
            };
            return zainstaluj_mlx(
                swiat,
                u,
                app,
                &plan,
                &sprzet_eff,
                domyslny,
                pasek,
                &mut zglos_mlx,
                uruchom_serwer,
                przerwanie,
            );
        }
        m_wpis = get(&plan, "m_wpis").cloned().unwrap_or_else(|| json!({}));
    } else {
        plan = plan_instalacji(swiat, app, Some(&sprzet_eff), model_id, Some(u), przerwanie)?;
        if !value_truthy(get(&plan, "mozliwy")) {
            return Err(blad_i(
                "za_slaby_sprzet",
                get_str(&plan, "powod"),
                get_str(&plan, "powod_en"),
            ));
        }
        let model = get(&plan, "model").cloned().unwrap_or_else(|| json!({}));
        let mid = get_str(&model, "id");
        let mod_man = manifest::modele(app)?;
        m_wpis = get(&mod_man, &mid)
            .cloned()
            .ok_or_else(|| BladL::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, mid)))?;
    }
    let narz_man = manifest::wczytaj(app)?;
    let mod_man = manifest::modele(app)?;
    let mut razem_b = get_int(&plan, "pobranie_bajty", 0);
    let mut baza_b: i64 = 0;
    zglaszacz.zglos("silnik", "Pobieram silnik…", "Downloading engine…", 0, razem_b)?;
    let pobrane_kat = zlacz(&u.cache, "pobrane");
    let mut katalogi_narz: Vec<PathBuf> = Vec::new();
    let pakiety = get(&plan, "pakiety").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    for pak in &pakiety {
        let nazwa_p = get_str(pak, "nazwa");
        let wersja_p = get_str(pak, "wersja");
        let sprzet_plan = get(&plan, "sprzet").cloned().unwrap_or_else(|| json!({}));
        let platforma = get_str(&sprzet_plan, "platforma");
        let plik_p = match manifest::plik(&narz_man, &nazwa_p, &platforma) {
            Ok(p) => p,
            Err(manifest::BladPliku::BrakNarzedzia(msg)) => {
                return Err(BladL::Rdzen(Blad::komunikat(Rodzaj::BrakNarzedzia, msg)));
            }
            Err(manifest::BladPliku::Wartosc(b)) => return Err(b.into()),
        };
        let rozm_p = get_int(pak, "rozmiar", 0);
        let b = baza_b;
        let rz = razem_b;
        let kat = {
            let mut cb = |mam: i64, _r: i64, nm: &str| -> Result<(), BladL> {
                zglaszacz.zglos(
                    "silnik",
                    &format!("Pobieram silnik ({nm})…"),
                    &format!("Downloading engine ({nm})…"),
                    b + mam,
                    rz,
                )
            };
            let postep_dyn: &mut dyn FnMut(i64, i64, &str) -> Result<(), BladL> = &mut cb;
            match swiat.pobieracz_zainstaluj(
                &nazwa_p,
                &wersja_p,
                &plik_p,
                &zlacz(&u.program, "narzedzia"),
                &pobrane_kat,
                pasek,
                true,
                Some(postep_dyn),
            ) {
                Ok(k) => k,
                Err(BladL::Przerwane) => return Err(BladL::Przerwane),
                Err(BladL::Zewnetrzny(e)) => {
                    return Err(blad_i("blad_pobierania", e.clone(), e));
                }
                Err(e) => return Err(e),
            }
        };
        katalogi_narz.push(kat);
        baza_b += rozm_p;
    }
    let binarka = match znajdz_binarke_w(swiat, katalogi_narz.first().unwrap_or(&u.program))? {
        Some(b) => b,
        None => {
            return Err(blad_i(
                "brak_binarki",
                "W pobranym archiwum llama.cpp nie znalazłem llama-server.",
                "llama-server was not found in the downloaded llama.cpp archive.",
            ));
        }
    };
    for dodatkowy in katalogi_narz.iter().skip(1) {
        scal_katalog(dodatkowy, binarka.parent().unwrap_or(Path::new("")))?;
    }
    let log_plik = sciezka_logu_serwera(u, "llama");
    if let Some(parent) = log_plik.parent() {
        fs::create_dir_all(parent).map_err(|e| BladL::Rdzen(Blad::systemu(e, parent)))?;
    }
    let mut kolejka_zapas: Vec<String> = if uruchom_serwer && hf.is_empty() && model_id.is_empty() {
        let model = get(&plan, "model").cloned().unwrap_or_else(|| json!({}));
        mniejsze_modele(&get_str(&model, "id"))
    } else {
        Vec::new()
    };
    let hf_info = get(&plan, "hf").cloned().unwrap_or_else(|| json!({}));
    let mut kolejka_kwant_hf: Vec<String> = Vec::new();
    if uruchom_serwer
        && !hf.is_empty()
        && kwantyzacja.is_empty()
        && !value_truthy(get(&hf_info, "wymuszona"))
    {
        let wyb = get(&plan, "wybrana_kwantyzacja").cloned().unwrap_or_else(|| json!({}));
        let rozm_wyb = get_int(&wyb, "rozmiar", 0);
        let mut mniejsze_k: Vec<Value> = get(&plan, "hf")
            .and_then(|h| get(h, "kwantyzacje"))
            .and_then(|x| x.as_array())
            .map(|l| l.iter().filter(|w| get_int(w, "rozmiar", 0) < rozm_wyb).cloned().collect())
            .unwrap_or_default();
        mniejsze_k.sort_by_key(|w| std::cmp::Reverse(get_int(w, "rozmiar", 0)));
        kolejka_kwant_hf = mniejsze_k.iter().map(|w| get_str(w, "id")).collect();
    }
    let wynik_przygotuj = przygotuj_model(
        swiat,
        u,
        pasek,
        &mut zglaszacz,
        &plan,
        &m_wpis,
        &sprzet_eff,
        baza_b,
        razem_b,
    )?;
    let (mut mid, mut sciezka_modelu, mut sciezka_mmproj, mut rozm_modelu, mut baza, mut kandydaci) =
        wynik_przygotuj;
    let mut model_plan = get(&plan, "model").cloned().unwrap_or_else(|| json!({}));
    let backend = get_str(&plan, "backend");
    let binarka_s = sciezka_str(&binarka);
    let katalog_binarki_s = sciezka_str(binarka.parent().unwrap_or(Path::new("")));
    let log_s = sciezka_str(&log_plik);
    let mut parametry_start = baza.clone();
    parametry_start.extend(lista_napisow(kandydaci.first().and_then(|k| get(k, "flagi"))));
    let mmproj_s = sciezka_mmproj.as_ref().map(|p| sciezka_str(p));
    let argv_start = polecenie_serwera(
        &binarka_s,
        &sciezka_str(&sciezka_modelu),
        &parametry_start,
        HOST,
        PORT,
        &mid,
        mmproj_s.as_deref(),
        Some(&log_s),
    );
    let mut stan_u = json!({
        "wlaczony": false,
        "silnik": "llama",
        "wersja": WERSJA_LLAMA,
        "backend": backend,
        "binarka": binarka_s,
        "katalog": katalog_binarki_s,
        "log_plik": log_s,
        "argv": argv_start,
        "host": HOST,
        "port": PORT,
        "adres": ADRES,
        "model_id": mid,
        "nazwa": get_or_null(&model_plan, "nazwa"),
        "kontekst": kandydaci.first().map(|k| get_int(k, "kontekst", 0)).unwrap_or(0),
    });
    if !hf.is_empty() {
        ustaw_w_mapie(&mut stan_u, "hf", get(&model_plan, "repo_id").cloned().unwrap_or_else(|| json!("")));
        ustaw_w_mapie(&mut stan_u, "kwantyzacja", get(&model_plan, "kwantyzacja").cloned().unwrap_or_else(|| json!("")));
    }
    let mut lista = json!({});
    let mut usluga_opis = "zapisana".to_owned();
    if !uruchom_serwer {
        let mut d = stan_u.clone();
        ustaw_w_mapie(&mut d, "wlaczony", json!(true));
        ustaw_w_mapie(&mut d, "nadzor", json!("nadzorca"));
        zapisz_stan_uslugi(u, &d)?;
    } else {
        swiat.zatrzymaj_poprzedni_serwer_hook(u)?;
        let mut proc_opt = None;
        let mut argv_opt = Vec::new();
        let mut ustawienie_opt = json!({});
        loop {
            let nazwa = get_str(&model_plan, "nazwa");
            zglaszacz.zglos(
                "uruchamianie",
                &format!("Uruchamiam {nazwa} na porcie {PORT}…"),
                &format!("Starting {nazwa} on port {PORT}…"),
                razem_b,
                razem_b,
            )?;
            let limit = limit_startu_s(rozm_modelu);
            match swiat.uruchom_z_doborem_okna_hook(
                u,
                &binarka,
                &sciezka_modelu,
                &baza,
                &kandydaci,
                &mid,
                sciezka_mmproj.as_deref(),
                limit,
            ) {
                Ok((proc, argv, ustawienie, l)) => {
                    proc_opt = Some(proc);
                    argv_opt = argv;
                    ustawienie_opt = ustawienie;
                    lista = l;
                    break;
                }
                Err(BladL::Instalacji(e)) => {
                    if e.kod != "za_malo_pamieci" {
                        return Err(BladL::Instalacji(e));
                    }
                    if !kolejka_kwant_hf.is_empty() {
                        let lzejsza_k = kolejka_kwant_hf.remove(0);
                        plan = plan_hf(
                            swiat,
                            app,
                            hf,
                            Some(&sprzet_eff),
                            &lzejsza_k,
                            Some(u),
                            pobierz_json.as_deref_mut(),
                            przerwanie,
                        )?;
                        m_wpis = get(&plan, "m_wpis").cloned().unwrap_or_else(|| json!({}));
                        let razem_m: i64 = get(&plan, "pliki_modelu")
                            .and_then(|x| x.as_array())
                            .map(|l| l.iter().map(|x| get_int(x, "rozmiar", 0)).sum())
                            .unwrap_or(0);
                        razem_b = baza_b + razem_m;
                        let w = przygotuj_model(
                            swiat,
                            u,
                            pasek,
                            &mut zglaszacz,
                            &plan,
                            &m_wpis,
                            &sprzet_eff,
                            baza_b,
                            razem_b,
                        )?;
                        mid = w.0;
                        sciezka_modelu = w.1;
                        sciezka_mmproj = w.2;
                        rozm_modelu = w.3;
                        baza = w.4;
                        kandydaci = w.5;
                        model_plan = get(&plan, "model").cloned().unwrap_or_else(|| json!({}));
                        ustaw_w_mapie(&mut stan_u, "model_id", json!(mid));
                        ustaw_w_mapie(&mut stan_u, "nazwa", get_or_null(&model_plan, "nazwa"));
                        ustaw_w_mapie(
                            &mut stan_u,
                            "kwantyzacja",
                            get(&model_plan, "kwantyzacja").cloned().unwrap_or_else(|| json!("")),
                        );
                        continue;
                    }
                    if kolejka_zapas.is_empty() {
                        return Err(BladL::Instalacji(e));
                    }
                    let mniejszy = kolejka_zapas.remove(0);
                    if get(&mod_man, &mniejszy).is_none() {
                        return Err(BladL::Instalacji(e));
                    }
                    plan = plan_instalacji(swiat, app, Some(&sprzet_eff), &mniejszy, Some(u), przerwanie)?;
                    m_wpis = get(&mod_man, &mniejszy).cloned().unwrap_or_else(|| json!({}));
                    let razem_m: i64 = get(&plan, "pliki_modelu")
                        .and_then(|x| x.as_array())
                        .map(|l| l.iter().map(|x| get_int(x, "rozmiar", 0)).sum())
                        .unwrap_or(0);
                    razem_b = baza_b + razem_m;
                    let w = przygotuj_model(
                        swiat,
                        u,
                        pasek,
                        &mut zglaszacz,
                        &plan,
                        &m_wpis,
                        &sprzet_eff,
                        baza_b,
                        razem_b,
                    )?;
                    mid = w.0;
                    sciezka_modelu = w.1;
                    sciezka_mmproj = w.2;
                    rozm_modelu = w.3;
                    baza = w.4;
                    kandydaci = w.5;
                    model_plan = get(&plan, "model").cloned().unwrap_or_else(|| json!({}));
                    ustaw_w_mapie(&mut stan_u, "model_id", json!(mid));
                    ustaw_w_mapie(&mut stan_u, "nazwa", get_or_null(&model_plan, "nazwa"));
                }
                Err(e) => return Err(e),
            }
        }
        ustaw_w_mapie(&mut stan_u, "argv", json!(argv_opt));
        let kontekst = get_int(&ustawienie_opt, "kontekst", 0);
        ustaw_w_mapie(&mut stan_u, "kontekst", json!(kontekst));
        ustaw_w_mapie(&mut stan_u, "wlaczony", json!(true));
        ustaw_w_mapie(&mut stan_u, "nadzor", json!("nadzorca"));
        usluga_opis = "nadzorca".to_owned();
        let przejmie_systemd = swiat.sys_platform() == "linux" && swiat.which("systemctl")?.is_some();
        let przejmie_nadzorca = !przejmie_systemd && swiat.nadzorca_pilnuje_hook(u)?;
        if przejmie_systemd || przejmie_nadzorca {
            if let Some(mut proc) = proc_opt.take() {
                zakoncz_proces(Some(&mut proc), None, przerwanie)?;
            }
            let logi_od_przej = migawka_logow_serwera(u, Some(&log_plik));
            let nazwa_modelu = get_str(&model_plan, "nazwa");
            if przejmie_systemd {
                let (ok_sd, opis_sd) = uruchom_systemd(
                    swiat,
                    u,
                    &argv_opt,
                    binarka.parent().unwrap_or(Path::new("")),
                    &nazwa_modelu,
                    przerwanie,
                )?;
                if ok_sd {
                    ustaw_w_mapie(&mut stan_u, "nadzor", json!("systemd"));
                    usluga_opis = opis_sd;
                    zapisz_stan_uslugi(u, &stan_u)?;
                    lista = swiat.czekaj_na_serwer_hook(ADRES, None, limit_startu_s(rozm_modelu))?;
                    let pierwszy = pierwszy_klucz(&lista, &mid);
                    swiat.sprawdz_odpowiedz_serwera_hook(
                        ADRES,
                        &pierwszy,
                        LIMIT_PROBY_ODPOWIEDZI_S,
                        None,
                        Some(&logi_od_przej),
                        None,
                    )?;
                } else {
                    zapisz_stan_uslugi(u, &stan_u)?;
                    let mut proc = swiat.uruchom_proces_w_tle_hook(
                        u,
                        &argv_opt,
                        binarka.parent().unwrap_or(Path::new("")),
                        None,
                        None,
                    )?;
                    lista = swiat.czekaj_na_serwer_hook(ADRES, Some(&mut proc), limit_startu_s(rozm_modelu))?;
                    let pierwszy = pierwszy_klucz(&lista, &mid);
                    swiat.sprawdz_odpowiedz_serwera_hook(
                        ADRES,
                        &pierwszy,
                        LIMIT_PROBY_ODPOWIEDZI_S,
                        Some(&mut proc),
                        Some(&logi_od_przej),
                        None,
                    )?;
                }
            } else {
                zapisz_stan_uslugi(u, &stan_u)?;
                lista = swiat.czekaj_na_serwer_hook(ADRES, None, limit_startu_s(rozm_modelu))?;
                let pierwszy = pierwszy_klucz(&lista, &mid);
                swiat.sprawdz_odpowiedz_serwera_hook(
                    ADRES,
                    &pierwszy,
                    LIMIT_PROBY_ODPOWIEDZI_S,
                    None,
                    Some(&logi_od_przej),
                    None,
                )?;
            }
        } else {
            zapisz_stan_uslugi(u, &stan_u)?;
        }
    }
    zglaszacz.zglos(
        "podpinanie",
        "Podpinam model do Jarva…",
        "Connecting the model to Jarvo…",
        razem_b,
        razem_b,
    )?;
    let kontekst = get_int(&stan_u, "kontekst", 0);
    let mapa: Map<String, Value> = {
        let zrodlo = if lista.as_object().is_some_and(|m| !m.is_empty()) {
            lista.as_object().unwrap().keys().cloned().collect::<Vec<_>>()
        } else {
            vec![mid.clone()]
        };
        let mut m = Map::new();
        for klucz in zrodlo {
            m.insert(klucz, json!({"context_length": kontekst}));
        }
        m
    };
    let lista_val = Value::Object(mapa);
    let model_plan_final = get(&plan, "model").cloned().unwrap_or_else(|| json!({}));
    let nazwa = get_str(&model_plan_final, "nazwa");
    let wynik_wlacz = swiat.local_ai_wlacz(u, ADRES, &nazwa, &lista_val, domyslny)?;
    zglaszacz.zglos(
        "gotowe",
        &format!("Gotowe: {nazwa} działa."),
        &format!("Ready: {nazwa} is running."),
        razem_b,
        razem_b,
    )?;
    let rozm_mod: i64 = get(&plan, "pliki_modelu")
        .and_then(|x| x.as_array())
        .map(|l| l.iter().map(|x| get_int(x, "rozmiar", 0)).sum())
        .unwrap_or(0);
    let (rm_pl, rm_en) = format_rozmiar_str(if rozm_mod != 0 { rozm_mod } else { razem_b });
    let nazwa_pelna = {
        let v = get(&model_plan_final, "nazwa_pelna");
        if v.is_some_and(truthy) {
            value_str(v)
        } else {
            nazwa.clone()
        }
    };
    let modele: Vec<String> = lista_val
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    Ok(json!({
        "ok": true,
        "adres": ADRES,
        "model": nazwa,
        "model_id": mid,
        "nazwa_pelna": nazwa_pelna,
        "kwantyzacja": get(&model_plan_final, "kwantyzacja").cloned().unwrap_or_else(|| json!("")),
        "rozmiar": if rozm_mod != 0 { rozm_mod } else { razem_b },
        "rozmiar_tekst": rm_pl,
        "rozmiar_tekst_en": rm_en,
        "kontekst": kontekst,
        "modele": modele,
        "usluga": usluga_opis,
        "restart": get(&wynik_wlacz, "restart").cloned().unwrap_or(Value::Null),
        "domyslny": domyslny,
        "argv": get(&stan_u, "argv").cloned().unwrap_or_else(|| json!([])),
    }))
}

pub fn scal_katalog(zrodlo: &Path, cel: &Path) -> Result<(), BladL> {
    let mut pliki = Vec::new();
    rglob_wszystko(zrodlo, &mut pliki);
    for p in pliki {
        let Ok(meta) = fs::metadata(&p) else { continue };
        if !meta.is_file() {
            continue;
        }
        let nazwa = p.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        if nazwa == ".jarvo-suma" {
            continue;
        }
        let dst = zlacz(cel, &nazwa);
        let trzeba = match fs::metadata(&dst) {
            Ok(m) => m.len() != meta.len(),
            Err(_) => true,
        };
        if trzeba {
            fs::copy(&p, &dst).map_err(|e| BladL::Rdzen(Blad::systemu2(e, &p, &dst)))?;
        }
    }
    Ok(())
}

pub fn zainstaluj_mlx<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    app: &Path,
    plan: &Value,
    sprzet: &Sprzet,
    domyslny: bool,
    pasek: bool,
    zglos: &mut dyn FnMut(&str, &str, &str, i64, i64) -> Result<(), BladL>,
    uruchom_serwer: bool,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Value, BladL> {
    if !value_truthy(get(plan, "mozliwy")) {
        return Err(blad_i(
            "mlx_tylko_apple_silicon",
            get_str(plan, "powod"),
            get_str(plan, "powod_en"),
        ));
    }
    let m_wpis = get(plan, "m_wpis").cloned().unwrap_or_else(|| json!({}));
    let model = get(plan, "model").cloned().unwrap_or_else(|| json!({}));
    let mid = get_str(&model, "id");
    let nazwa_mod = get_str(&model, "nazwa");
    let razem_mod: i64 = get(plan, "pliki_modelu")
        .and_then(|x| x.as_array())
        .map(|l| l.iter().map(|x| get_int(x, "rozmiar", 0)).sum())
        .unwrap_or(0);
    let pobr = get_int(plan, "pobranie_bajty", 0);
    let razem_b = if pobr != 0 { pobr } else { razem_mod };
    let baza_b = (razem_b - razem_mod).max(0);
    zglos(
        "silnik",
        "Przygotowuję środowisko MLX (mlx-lm)…",
        "Preparing MLX runtime (mlx-lm)…",
        0,
        razem_b,
    )?;
    let python_mlx = swiat.zapewnij_venv_mlx_hook(u, app, sprzet, pasek)?;
    zglos(
        "model",
        &format!("Pobieram model {nazwa_mod}…"),
        &format!("Downloading model {nazwa_mod}…"),
        baza_b,
        razem_b,
    )?;
    let kat_baza = {
        let mut cb_mod = |mam: i64, _r: i64, _nm: &str| -> Result<(), BladL> {
            zglos(
                "model",
                &format!("Pobieram model {nazwa_mod}…"),
                &format!("Downloading model {nazwa_mod}…"),
                baza_b + mam,
                razem_b,
            )
        };
        let cb_dyn: &mut dyn FnMut(i64, i64, &str) -> Result<(), BladL> = &mut cb_mod;
        pobierz_model_mlx(
            swiat,
            &mid,
            &m_wpis,
            &u.jarvo_dane().join("models"),
            pasek,
            Some(cb_dyn),
            przerwanie,
        )?
    };
    let podkat = get_str(&model, "podkatalog");
    let kat_modelu = if podkat.is_empty() { kat_baza } else { zlacz(&kat_baza, &podkat) };
    let cfg_sciezka = zlacz(&kat_modelu, "config.json");
    if !cfg_sciezka.is_file() {
        return Err(blad_i(
            "brak_pliku_modelu",
            "Brak pliku config.json modelu MLX.",
            "Missing MLX model config.json file.",
        ));
    }
    let cfg_dysk = fs::read_to_string(&cfg_sciezka)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .unwrap_or_else(|| json!({}));
    let mut meta_dysk = metadane_mlx(&cfg_dysk);
    if !truthy(&meta_dysk) {
        meta_dysk = get(&model, "meta").filter(|x| x.is_object()).cloned().unwrap_or_else(|| json!({}));
    }
    let mut rozm_wag: i64 = 0;
    if let Ok(rd) = fs::read_dir(&kat_modelu) {
        for wpis in rd.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if !nazwa.ends_with(".safetensors") {
                continue;
            }
            if let Ok(meta) = wpis.metadata() {
                if meta.is_file() {
                    rozm_wag += meta.len() as i64;
                }
            }
        }
    }
    if rozm_wag <= 0 {
        let wyb = get(plan, "wybrana_kwantyzacja").cloned().unwrap_or_else(|| json!({}));
        rozm_wag = get_int(&wyb, "rozmiar_modelu", 0);
    }
    let kandydaci = kandydaci_okna_mlx(&meta_dysk, rozm_wag, sprzet);
    let mut okno_treningu = get_int(&meta_dysk, "okno_treningu", 0);
    if okno_treningu == 0 {
        okno_treningu = get_int(&model, "okno_treningu", 0);
    }
    let log_plik = sciezka_logu_serwera(u, "mlx");
    if let Some(parent) = log_plik.parent() {
        fs::create_dir_all(parent).map_err(|e| BladL::Rdzen(Blad::systemu(e, parent)))?;
    }
    let port_pocz = get_int(plan, "port", 0);
    let mut port = if port_pocz == 0 { PORT_MLX } else { port_pocz as u16 };
    if uruchom_serwer {
        swiat.zatrzymaj_poprzedni_serwer_hook(u)?;
        port = wybierz_wolny_port(swiat, PORT_MLX, HOST, przerwanie)?;
    }
    let adres = format!("http://{HOST}:{port}/v1");
    let model_api_id = realpath_str(&kat_modelu);
    let flagi0 = lista_napisow(kandydaci.first().and_then(|k| get(k, "flagi")));
    let argv0 = polecenie_serwera_mlx(
        swiat,
        &sciezka_str(&python_mlx),
        &sciezka_str(&kat_modelu),
        Some(&flagi0),
        HOST,
        port,
        Some(app),
    );
    let mut stan_u = json!({
        "wlaczony": false,
        "silnik": "mlx",
        "wersja": WERSJA_MLX_LM,
        "backend": "mlx",
        "binarka": sciezka_str(&python_mlx),
        "katalog": sciezka_str(&kat_modelu),
        "log_plik": sciezka_str(&log_plik),
        "argv": argv0,
        "host": HOST,
        "port": port,
        "adres": adres,
        "model_id": mid,
        "model_api_id": model_api_id,
        "nazwa": nazwa_mod,
        "kontekst": kandydaci.first().map(|k| get_int(k, "kontekst", 0)).unwrap_or(0),
        "okno_treningu": okno_treningu,
        "kv": kandydaci.first().map(|k| get_str(k, "kv")).unwrap_or_default(),
        "hf": get(&model, "repo_id").cloned().unwrap_or_else(|| json!("")),
        "kwantyzacja": get(&model, "kwantyzacja").cloned().unwrap_or_else(|| json!("")),
    });
    let mut lista = json!({});
    let mut usluga_opis = "zapisana".to_owned();
    if !uruchom_serwer {
        let mut d = stan_u.clone();
        ustaw_w_mapie(&mut d, "wlaczony", json!(true));
        ustaw_w_mapie(&mut d, "nadzor", json!("nadzorca"));
        zapisz_stan_uslugi(u, &d)?;
    } else {
        zglos(
            "uruchamianie",
            &format!("Uruchamiam {nazwa_mod} (MLX) na porcie {port}…"),
            &format!("Starting {nazwa_mod} (MLX) on port {port}…"),
            razem_b,
            razem_b,
        )?;
        let limit = limit_startu_s(rozm_wag);
        let (mut proc, argv, ustawienie, l) = uruchom_z_doborem_okna_mlx(
            swiat,
            u,
            &python_mlx,
            &kat_modelu,
            &kandydaci,
            port,
            limit,
            LIMIT_PROBY_ODPOWIEDZI_S.max(limit),
            Some(app),
            przerwanie,
        )?;
        let model_api = pierwszy_klucz(&l, &model_api_id);
        ustaw_w_mapie(&mut stan_u, "argv", json!(argv));
        ustaw_w_mapie(&mut stan_u, "kontekst", json!(get_int(&ustawienie, "kontekst", 0)));
        ustaw_w_mapie(&mut stan_u, "kv", get(&ustawienie, "kv").cloned().unwrap_or(Value::Null));
        ustaw_w_mapie(&mut stan_u, "kv_rezerwa", json!(get_str(&ustawienie, "kv") == "f16"));
        ustaw_w_mapie(&mut stan_u, "model_api_id", json!(model_api));
        ustaw_w_mapie(&mut stan_u, "wlaczony", json!(true));
        ustaw_w_mapie(&mut stan_u, "nadzor", json!("nadzorca"));
        usluga_opis = "nadzorca".to_owned();
        lista = l;
        let przejmie_nadzorca = swiat.nadzorca_pilnuje_hook(u)?;
        if przejmie_nadzorca {
            zakoncz_proces(Some(&mut proc), None, przerwanie)?;
            let logi_od_przej = migawka_logow_serwera(u, Some(&log_plik));
            zapisz_stan_uslugi(u, &stan_u)?;
            lista = swiat.czekaj_na_serwer_hook(&adres, None, limit.min(45.0))?;
            let pierwszy = pierwszy_klucz(&lista, &model_api);
            swiat.sprawdz_odpowiedz_serwera_hook(
                &adres,
                &pierwszy,
                LIMIT_PROBY_ODPOWIEDZI_S.max(limit),
                None,
                Some(&logi_od_przej),
                Some(16),
            )?;
        } else {
            zapisz_stan_uslugi(u, &stan_u)?;
        }
    }
    zglos(
        "podpinanie",
        "Podpinam model MLX do Jarva…",
        "Connecting the MLX model to Jarvo…",
        razem_b,
        razem_b,
    )?;
    let domyslny_id = get_str(&stan_u, "model_api_id");
    let kontekst = get_int(&stan_u, "kontekst", 0);
    let mapa: Map<String, Value> = {
        let klucze: Vec<String> = if lista.as_object().is_some_and(|m| !m.is_empty()) {
            lista.as_object().unwrap().keys().cloned().collect()
        } else {
            vec![domyslny_id.clone()]
        };
        let mut m = Map::new();
        for k in klucze {
            m.insert(k, json!({"context_length": kontekst}));
        }
        m
    };
    let lista_val = Value::Object(mapa);
    let wynik_wlacz = swiat.local_ai_wlacz(u, &adres, &nazwa_mod, &lista_val, domyslny)?;
    zglos(
        "gotowe",
        &format!("Gotowe: {nazwa_mod} działa."),
        &format!("Ready: {nazwa_mod} is running."),
        razem_b,
        razem_b,
    )?;
    let (rm_pl, rm_en) = format_rozmiar_str(if rozm_wag != 0 { rozm_wag } else { razem_mod });
    let model_id_wynik = pierwszy_klucz(&lista_val, &domyslny_id);
    let modele: Vec<String> = lista_val.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    let nazwa_pelna = {
        let v = get(&model, "nazwa_pelna");
        if v.is_some_and(truthy) { value_str(v) } else { nazwa_mod.clone() }
    };
    Ok(json!({
        "ok": true,
        "silnik": "mlx",
        "format": "mlx",
        "adres": adres,
        "model": nazwa_mod,
        "model_id": model_id_wynik,
        "nazwa_pelna": nazwa_pelna,
        "kwantyzacja": get(&model, "kwantyzacja").cloned().unwrap_or_else(|| json!("")),
        "rozmiar": if rozm_wag != 0 { rozm_wag } else { razem_mod },
        "rozmiar_tekst": rm_pl,
        "rozmiar_tekst_en": rm_en,
        "kontekst": kontekst,
        "okno_treningu": okno_treningu,
        "modele": modele,
        "usluga": usluga_opis,
        "restart": get(&wynik_wlacz, "restart").cloned().unwrap_or(Value::Null),
        "domyslny": domyslny,
        "argv": get(&stan_u, "argv").cloned().unwrap_or_else(|| json!([])),
    }))
}


pub fn nadzorca_pilnuje_llamy<S: Swiat>(
    swiat: &mut S,
    _u: &sciezki::Uklad,
) -> Result<bool, BladL> {
    let stan = swiat.nadzorca_stan()?;
    let llama = swiat.nadzorca_llama()?;
    if !value_truthy(get(&stan, "dziala")) {
        return Ok(false);
    }
    let zawiera = match get(&stan, "uslugi") {
        Some(Value::Object(m)) => m.contains_key(&llama),
        Some(Value::Array(a)) => a.iter().any(|x| x.as_str() == Some(llama.as_str())),
        Some(Value::String(s)) => s.contains(&llama),
        _ => false,
    };
    Ok(zawiera)
}

pub fn pod_nadzorca<S: Swiat>(swiat: &mut S, u: &sciezki::Uklad) -> Result<bool, BladL> {
    let d = wczytaj_stan_uslugi(u);
    let argv = get(&d, "argv");
    let ma_argv = argv.and_then(|x| x.as_array()).is_some_and(|a| !a.is_empty());
    if !value_truthy(get(&d, "wlaczony"))
        || !ma_argv
        || !Path::new(&get_str(&d, "binarka")).is_file()
    {
        return Ok(false);
    }
    if value_truthy(get(&d, "nadzor")) {
        return Ok(get_str(&d, "nadzor") != "systemd");
    }
    let xdg = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty());
    let baza = match xdg {
        Some(x) => PathBuf::from(x),
        None => system::dom()?.join(".config"),
    };
    let jednostka = zlacz_wiele(&baza, &["systemd", "user"]);
    let plik = zlacz(&jednostka, &nazwa_jednostki_systemd(u)?);
    Ok(!(swiat.sys_platform() == "linux" && plik.is_file()))
}

pub fn rozmiar_modelu_z_argv(argv: &[String]) -> (Option<PathBuf>, i64) {
    let Some(idx) = argv.iter().position(|x| x == "-m") else {
        return (None, 0);
    };
    let Some(model) = argv.get(idx + 1) else {
        return (None, 0);
    };
    let model = PathBuf::from(model);
    let mut rozmiar: i64 = 0;
    let mut blad = false;
    if let Some(parent) = model.parent() {
        if let Ok(rd) = fs::read_dir(parent) {
            for wpis in rd.flatten() {
                let nazwa = wpis.file_name().to_string_lossy().into_owned();
                if !nazwa.ends_with(".gguf") || nazwa.to_lowercase().contains("mmproj") {
                    continue;
                }
                match wpis.metadata() {
                    Ok(m) => rozmiar += m.len() as i64,
                    Err(_) => {
                        blad = true;
                        break;
                    }
                }
            }
        }
    }
    if blad {
        rozmiar = 0;
    }
    if rozmiar <= 0 && model.is_file() {
        rozmiar = fs::metadata(&model).map(|m| m.len() as i64).unwrap_or(0);
    }
    (Some(model), rozmiar)
}

fn udzial_kv(kv: &str) -> f64 {
    match kv {
        "q4_0" => 4.5 / 16.0,
        "q8_0" => 8.5 / 16.0,
        "f16" => 1.0,
        _ => 1.0,
    }
}

fn ranga_kv(kv: &str) -> i64 {
    match kv {
        "f16" => 2,
        "q8_0" => 1,
        "q4_0" => 0,
        _ => 2,
    }
}

pub fn nastepny_lzejszy_kandydat<S: Swiat>(
    swiat: &mut S,
    argv: &[String],
    sprzet: Option<&Sprzet>,
    meta: Option<&Value>,
    rozmiar_bajty: Option<i64>,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Option<Value>, BladL> {
    let sprzet_eff = match sprzet {
        Some(s) => s.clone(),
        None => swiat.wykryj_sprzet_hook()?,
    };
    let (model, rozm_z_dysku) = swiat.rozmiar_modelu_z_argv_hook(argv)?;
    let rozmiar = match rozmiar_bajty {
        Some(r) => r,
        None => rozm_z_dysku,
    };
    let meta_eff = match meta {
        Some(m) => m.clone(),
        None => match &model {
            Some(p) => metadane_gguf(p),
            None => json!({}),
        },
    };
    let ub = ub_z_argv(argv, 512);
    let fa = fa_wlaczone(argv);
    let kandydaci = kandydaci_okna(&meta_eff, rozmiar, &sprzet_eff, ub, fa);
    let akt_okno = {
        let o = okno_z_argv(argv);
        if o != 0 { o } else { KONTEKST_MIN }
    };
    let akt_kv = kv_z_argv(argv);
    let akt_nkvo = argv.iter().any(|x| x == "-nkvo");
    let akt_ranga = ranga_kv(&akt_kv);
    let rozm_gib = rozmiar as f64 / 1024f64.powi(3);
    let akt_zapas = if sprzet_eff.gpu_typ == "apple" {
        zapas_obliczen_apple(akt_okno, ub)
    } else {
        0.0
    };
    let akt_pam = (if akt_nkvo {
        0.0
    } else {
        pamiec_kv_gib(&meta_eff, akt_okno, udzial_kv(&akt_kv), rozm_gib)
    }) + akt_zapas;
    let lzejszy = |k: &Value| -> bool {
        let k_nkvo = get(k, "flagi")
            .and_then(|x| x.as_array())
            .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("-nkvo")));
        let k_okno = get_int(k, "kontekst", 0);
        let k_kv = if get(k, "kv").is_some_and(truthy) {
            get_str(k, "kv")
        } else {
            "f16".to_owned()
        };
        if k_okno == akt_okno && k_kv == akt_kv && k_nkvo == akt_nkvo {
            return false;
        }
        if !akt_nkvo && k_nkvo {
            return true;
        }
        if akt_nkvo && !k_nkvo {
            return false;
        }
        let k_zapas = if sprzet_eff.gpu_typ == "apple" {
            zapas_obliczen_apple(k_okno, ub)
        } else {
            0.0
        };
        let k_pam = (if k_nkvo {
            0.0
        } else {
            pamiec_kv_gib(&meta_eff, k_okno, udzial_kv(&k_kv), rozm_gib)
        }) + k_zapas;
        if k_pam < akt_pam - 0.01 {
            return true;
        }
        k_okno <= akt_okno && ranga_kv(&k_kv) < akt_ranga
    };
    for k in &kandydaci {
        if lzejszy(k) {
            return Ok(Some(k.clone()));
        }
    }
    let sufit = get_int_opt(&meta_eff, "okno_treningu")
        .filter(|x| *x != 0)
        .unwrap_or(KONTEKST_MIN)
        .max(akt_okno)
        .max(KONTEKST_MIN);
    let mut zbior: BTreeSet<i64> = BTreeSet::new();
    for o in OKNA {
        let m = o.min(sufit);
        if m <= akt_okno {
            zbior.insert(m);
        }
    }
    let okna: Vec<i64> = zbior.into_iter().rev().collect();
    let typy_siatki: Vec<(&str, f64)> = if kv_kwant_dozwolony(&meta_eff, fa) {
        TYPY_KV.to_vec()
    } else {
        vec![("f16", 1.0)]
    };
    let arch = get_str(&meta_eff, "architektura");
    let okno_treningu = get_int_opt(&meta_eff, "okno_treningu").unwrap_or(0);
    for okno in okna {
        for (kv, udzial) in &typy_siatki {
            let szersze = if !arch.is_empty() && okno_treningu > 0 && okno_treningu < okno {
                json!(["--override-kv", format!("{arch}.context_length=int:{okno}")])
            } else {
                json!([])
            };
            let mut flagi: Vec<String> = vec!["-c".into(), okno.to_string()];
            if *kv != "f16" {
                flagi.extend(["-ctk", kv, "-ctv", kv].into_iter().map(String::from));
            }
            if let Some(arr) = szersze.as_array() {
                for x in arr {
                    if let Some(s) = x.as_str() {
                        flagi.push(s.to_owned());
                    }
                }
            }
            let k = json!({
                "kontekst": okno,
                "kv": kv,
                "pamiec_gib": round_py_nd(pamiec_kv_gib(&meta_eff, okno, *udzial, rozm_gib), 2),
                "zapas_gib": if sprzet_eff.gpu_typ == "apple" { round_py_nd(zapas_obliczen_apple(okno, ub), 2) } else { 0.0 },
                "miesci_sie": false,
                "flagi": flagi,
            });
            if lzejszy(&k) {
                return Ok(Some(k));
            }
        }
    }
    let _ = przerwanie;
    Ok(None)
}

pub fn kv_z_argv_mlx(argv: &[String]) -> String {
    let Some(idx) = argv.iter().position(|x| x == "--kv-bits") else {
        return "f16".into();
    };
    let Some(val) = argv.get(idx + 1).and_then(|s| parse_int_py(s)) else {
        return "f16".into();
    };
    if val <= 4 {
        "q4_0".into()
    } else if val <= 8 {
        "q8_0".into()
    } else {
        "f16".into()
    }
}

pub fn bez_flag_okna_mlx(parametry: &[String]) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut i = 0;
    while i < parametry.len() {
        if let Some((_, ile)) = FLAGI_OKNA_MLX.iter().find(|(f, _)| *f == parametry[i]) {
            i += 1 + *ile;
            continue;
        }
        wynik.push(parametry[i].clone());
        i += 1;
    }
    wynik
}

pub fn prefill_step_z_argv(argv: &[String], domyslny: i64) -> i64 {
    for (i, a) in argv.iter().enumerate() {
        if a == "--prefill-step-size" && i + 1 < argv.len() {
            return match parse_int_py(&argv[i + 1]) {
                Some(v) if v > 0 => v,
                _ => domyslny,
            };
        }
        if let Some(rest) = a.strip_prefix("--prefill-step-size=") {
            return match parse_int_py(rest) {
                Some(v) if v > 0 => v,
                _ => domyslny,
            };
        }
    }
    domyslny
}

pub fn nastepny_lzejszy_kandydat_mlx<S: Swiat>(
    swiat: &mut S,
    argv: &[String],
    stan: Option<&Value>,
    _sprzet: Option<&Sprzet>,
) -> Result<Option<Value>, BladL> {
    let pusty = json!({});
    let stan = stan.unwrap_or(&pusty);
    let akt_kv = kv_z_argv_mlx(argv);
    let akt_okno = {
        let o = get_int(stan, "kontekst", 0);
        if o != 0 { o } else { KONTEKST_MIN }
    }
    .max(KONTEKST_MIN);
    let akt_step = prefill_step_z_argv(argv, swiat.mlx_krok_prefillu());
    if akt_kv == "f16" {
        return Ok(Some(json!({"kontekst": akt_okno, "kv": "q8_0", "flagi": ["--prompt-cache-size", "1", "--kv-bits", "8"]})));
    }
    if akt_kv == "q8_0" {
        return Ok(Some(json!({"kontekst": akt_okno, "kv": "q4_0", "flagi": ["--prompt-cache-size", "1", "--kv-bits", "4"]})));
    }
    if akt_okno > KONTEKST_MIN {
        let mniejsze: Vec<i64> = OKNA.iter().copied().filter(|o| *o < akt_okno).collect();
        let nowe_okno = mniejsze.first().copied().unwrap_or(KONTEKST_MIN);
        return Ok(Some(json!({"kontekst": nowe_okno, "kv": "q4_0", "flagi": ["--prompt-cache-size", "1", "--kv-bits", "4"]})));
    }
    if akt_step > 512 {
        let nowy_step = if akt_step > 1024 { 1024 } else { 512 };
        return Ok(Some(json!({
            "kontekst": akt_okno,
            "kv": "q4_0",
            "flagi": ["--prompt-cache-size", "1", "--kv-bits", "4", "--prefill-step-size", nowy_step.to_string()],
        })));
    }
    Ok(None)
}

pub fn obniz_kandydata_w_stanie<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    powod: &str,
    wymus: bool,
    sprzet: Option<&Sprzet>,
    teraz: Option<f64>,
    cooldown_s: f64,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Option<Value>, BladL> {
    let d = wczytaj_stan_uslugi(u);
    let argv = lista_napisow(get(&d, "argv"));
    if argv.is_empty() {
        return Ok(None);
    }
    let now = teraz.unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    });
    let ost = get_float(&d, "ostatnia_samonaprawa_ts").unwrap_or(0.0);
    if !wymus && ost > 0.0 && (now - ost) < cooldown_s {
        return Ok(None);
    }
    let silnik = if get(&d, "silnik").is_some_and(truthy) {
        get_str(&d, "silnik")
    } else {
        "llama".to_owned()
    };
    let (k, log_plik, nowe_argv) = if silnik == "mlx" {
        let Some(k) = nastepny_lzejszy_kandydat_mlx(swiat, &argv, Some(&d), sprzet)? else {
            return Ok(None);
        };
        let log_plik = if get(&d, "log_plik").is_some_and(truthy) {
            PathBuf::from(get_str(&d, "log_plik"))
        } else {
            sciezka_logu_serwera(u, "mlx")
        };
        if let Some(parent) = log_plik.parent() {
            fs::create_dir_all(parent).map_err(|e| BladL::Rdzen(Blad::systemu(e, parent)))?;
        }
        let mut nowe = bez_flag_okna_mlx(&argv);
        nowe.extend(lista_napisow(get(&k, "flagi")));
        (k, log_plik, nowe)
    } else {
        let Some(k) = nastepny_lzejszy_kandydat(swiat, &argv, sprzet, None, None, przerwanie)? else {
            return Ok(None);
        };
        let log_plik = if get(&d, "log_plik").is_some_and(truthy) {
            PathBuf::from(get_str(&d, "log_plik"))
        } else {
            sciezka_logu_serwera(u, "llama")
        };
        if let Some(parent) = log_plik.parent() {
            fs::create_dir_all(parent).map_err(|e| BladL::Rdzen(Blad::systemu(e, parent)))?;
        }
        let mut nowe = bez_flag_okna(&argv);
        nowe.extend(lista_napisow(get(&k, "flagi")));
        if nowe.iter().any(|x| x == "-ctv")
            && !nowe.iter().any(|x| x == "-fa")
            && !nowe.iter().any(|x| x == "--flash-attn")
        {
            nowe.extend(["-fa", "on"].into_iter().map(String::from));
        }
        if !nowe.iter().any(|x| x == "--metrics") {
            nowe.push("--metrics".into());
        }
        if !nowe.iter().any(|x| x == "-fit") && !nowe.iter().any(|x| x == "--fit") {
            nowe.extend(["-fit", "off"].into_iter().map(String::from));
        }
        if !nowe.iter().any(|x| x == "--log-file") {
            nowe.push("--log-file".into());
            nowe.push(sciezka_str(&log_plik));
        }
        (k, log_plik, nowe)
    };
    let kontekst = get_int(&k, "kontekst", 0);
    let kv = get(&k, "kv").cloned().unwrap_or(Value::Null);
    let mut nowy_stan = d.clone();
    ustaw_w_mapie(&mut nowy_stan, "argv", json!(nowe_argv));
    ustaw_w_mapie(&mut nowy_stan, "kontekst", json!(kontekst));
    ustaw_w_mapie(&mut nowy_stan, "kv", kv.clone());
    ustaw_w_mapie(&mut nowy_stan, "kv_rezerwa", json!(silnik == "mlx" && get_str(&k, "kv") == "f16"));
    ustaw_w_mapie(&mut nowy_stan, "log_plik", json!(sciezka_str(&log_plik)));
    ustaw_w_mapie(&mut nowy_stan, "ostatnia_samonaprawa_ts", json!(now));
    ustaw_w_mapie(&mut nowy_stan, "ostatnia_samonaprawa_powod", json!(skroc(powod, 200)));
    zapisz_stan_uslugi(u, &nowy_stan)?;
    let klucz_modelu = if get(&d, "model_api_id").is_some_and(truthy) {
        get_str(&d, "model_api_id")
    } else {
        get_str(&d, "model_id")
    };
    if !klucz_modelu.is_empty() {
        let ust = swiat.local_ai_ustawienie()?;
        if value_truthy(get(&ust, "wlaczony")) {
            let mut m = Map::new();
            m.insert(klucz_modelu, json!({"context_length": kontekst}));
            swiat.local_ai_zapisz(&ust, &Value::Object(m))?;
        }
    }
    Ok(Some(json!({
        "argv": nowe_argv,
        "kontekst": kontekst,
        "kv": kv,
        "kandydat": k,
        "stan": nowy_stan,
    })))
}

pub fn samonapraw_serwer<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    powod: &str,
    sprzet: Option<&Sprzet>,
    teraz: Option<f64>,
    cooldown_s: f64,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Option<Value>, BladL> {
    let Some(zmiana) = obniz_kandydata_w_stanie(
        swiat,
        u,
        powod,
        false,
        sprzet,
        teraz,
        cooldown_s,
        przerwanie,
    )?
    else {
        return Ok(None);
    };
    let stan = get(&zmiana, "stan").cloned().unwrap_or_else(|| json!({}));
    let argv = lista_napisow(get(&zmiana, "argv"));
    let silnik = if get(&stan, "silnik").is_some_and(truthy) {
        get_str(&stan, "silnik")
    } else {
        "llama".to_owned()
    };
    let binarka = if get(&stan, "binarka").is_some_and(truthy) {
        PathBuf::from(get_str(&stan, "binarka"))
    } else if !argv.is_empty() {
        PathBuf::from(&argv[0])
    } else {
        PathBuf::new()
    };
    let katalog = if get(&stan, "katalog").is_some_and(truthy) {
        PathBuf::from(get_str(&stan, "katalog"))
    } else {
        binarka.parent().unwrap_or(Path::new("")).to_path_buf()
    };
    let nazwa = if get(&stan, "nazwa").is_some_and(truthy) {
        get_str(&stan, "nazwa")
    } else if get(&stan, "model_id").is_some_and(truthy) {
        get_str(&stan, "model_id")
    } else {
        "model lokalny".into()
    };
    if silnik != "mlx"
        && get_str(&stan, "nadzor") == "systemd"
        && swiat.sys_platform() == "linux"
        && swiat.which("systemctl")?.is_some()
    {
        let (ok_sd, _) = uruchom_systemd(swiat, u, &argv, &katalog, &nazwa, przerwanie)?;
        if ok_sd {
            let mut w = zmiana.clone();
            ustaw_w_mapie(&mut w, "usluga", json!("systemd"));
            return Ok(Some(w));
        }
    }
    if swiat.nadzorca_pilnuje_hook(u)? {
        match swiat.nadzorca_restart() {
            Ok(()) => {
                let mut w = zmiana.clone();
                ustaw_w_mapie(&mut w, "usluga", json!("nadzorca"));
                return Ok(Some(w));
            }
            Err(BladL::Przerwane) => return Err(BladL::Przerwane),
            Err(_) => {}
        }
    }
    let wynik = (|| -> Result<(), BladL> {
        swiat.zatrzymaj_poprzedni_serwer_hook(u)?;
        let mut nowy = stan.clone();
        ustaw_w_mapie(&mut nowy, "wlaczony", json!(true));
        zapisz_stan_uslugi(u, &nowy)?;
        let log_p = if get(&stan, "log_plik").is_some_and(truthy) {
            Some(PathBuf::from(get_str(&stan, "log_plik")))
        } else {
            None
        };
        let _ = swiat.uruchom_proces_w_tle_hook(u, &argv, &katalog, Some(&silnik), log_p.as_deref())?;
        Ok(())
    })();
    match wynik {
        Ok(()) => {}
        Err(BladL::Przerwane) => return Err(BladL::Przerwane),
        Err(_) => {}
    }
    let mut w = zmiana;
    ustaw_w_mapie(&mut w, "usluga", json!("proces"));
    Ok(Some(w))
}

pub fn mlx_czyta(log_plik: &Path, ogon_b: i64) -> bool {
    let Ok(mut f) = fs::File::open(log_plik) else { return false };
    let Ok(meta) = f.metadata() else { return false };
    let len = meta.len() as i64;
    if ogon_b < 0 {
        return false;
    }
    let start = (len - ogon_b).max(0) as u64;
    if f.seek(SeekFrom::Start(start)).is_err() {
        return false;
    }
    let mut ogon = Vec::new();
    if f.read_to_end(&mut ogon).is_err() {
        return false;
    }
    let mut ostatni: Option<(Option<u64>, Option<u64>)> = None;
    let prefiks = b"Prompt processing progress:";
    let start_httpd = b"Starting httpd";
    let mut i = 0;
    while i < ogon.len() {
        if ogon[i..].starts_with(prefiks) {
            let mut j = i + prefiks.len();
            while j < ogon.len() && is_ws_byte(ogon[j]) {
                j += 1;
            }
            let a_start = j;
            while j < ogon.len() && ogon[j].is_ascii_digit() {
                j += 1;
            }
            if j > a_start {
                let a: u64 = std::str::from_utf8(&ogon[a_start..j]).ok().and_then(|s| s.parse().ok()).unwrap_or(0);
                let mut k = j;
                while k < ogon.len() && is_ws_byte(ogon[k]) {
                    k += 1;
                }
                if k < ogon.len() && ogon[k] == b'/' {
                    k += 1;
                    while k < ogon.len() && is_ws_byte(ogon[k]) {
                        k += 1;
                    }
                    let b_start = k;
                    while k < ogon.len() && ogon[k].is_ascii_digit() {
                        k += 1;
                    }
                    if k > b_start {
                        let b: u64 = std::str::from_utf8(&ogon[b_start..k]).ok().and_then(|s| s.parse().ok()).unwrap_or(0);
                        ostatni = Some((Some(a), Some(b)));
                        i = k;
                        continue;
                    }
                }
            }
        }
        if ogon[i..].starts_with(start_httpd) {
            ostatni = Some((None, None));
            i += start_httpd.len();
            continue;
        }
        i += 1;
    }
    match ostatni {
        Some((Some(a), Some(b))) => a < b,
        _ => false,
    }
}

fn is_ws_byte(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

pub fn mtime_bezpiecznie(p: &Path) -> f64 {
    match fs::metadata(p).and_then(|m| m.modified()) {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs_f64(),
            Err(e) => -e.duration().as_secs_f64(),
        },
        Err(_) => -1.0,
    }
}

pub fn aktywny_log_mlx(u: &sciezki::Uklad, stan: &Value) -> Option<PathBuf> {
    let mut kandydaci = vec![zlacz(&u.logi, "llama.log")];
    if get(stan, "log_plik").is_some_and(truthy) {
        let p = PathBuf::from(get_str(stan, "log_plik"));
        if !kandydaci.contains(&p) {
            kandydaci.push(p);
        }
    }
    let istniejace: Vec<PathBuf> = kandydaci.into_iter().filter(|p| p.is_file()).collect();
    if istniejace.is_empty() {
        return None;
    }
    if istniejace.len() == 1 {
        return istniejace.into_iter().next();
    }
    let mut najlepszy = istniejace[0].clone();
    let mut najlepszy_m = mtime_bezpiecznie(&najlepszy);
    for p in istniejace.iter().skip(1) {
        let m = mtime_bezpiecznie(p);
        if m > najlepszy_m {
            najlepszy = p.clone();
            najlepszy_m = m;
        }
    }
    Some(najlepszy)
}

pub fn przerwij_czytanie_mlx<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
) -> Result<bool, BladL> {
    let stan = wczytaj_stan_uslugi(u);
    if get_str(&stan, "silnik") != "mlx" {
        return Ok(false);
    }
    let Some(log_plik) = aktywny_log_mlx(u, &stan) else { return Ok(false) };
    if !mlx_czyta(&log_plik, 65536) {
        return Ok(false);
    }
    if !swiat.nadzorca_pilnuje_hook(u)? {
        return Ok(false);
    }
    swiat.nadzorca_restart()?;
    Ok(true)
}

pub fn katalog_hf_mlx(cache: &Path) -> Result<PathBuf, BladL> {
    let k = zlacz(cache, "hf");
    let hub = zlacz(&k, "hub");
    fs::create_dir_all(&hub).map_err(|e| BladL::Rdzen(Blad::systemu(e, &hub)))?;
    Ok(k)
}

pub fn czy_stary_modul_mlx(argv: &[String]) -> bool {
    argv.iter().any(|x| x == "-m")
        && (argv.iter().any(|x| x == "mlx_lm") || argv.iter().any(|x| x == "mlx_lm.server"))
}

pub fn czy_stare_polecenie_mlx<S: Swiat>(swiat: &mut S, argv: &[String], app: Option<&Path>) -> bool {
    if argv.is_empty() {
        return false;
    }
    if czy_stary_modul_mlx(argv) {
        return true;
    }
    let skrypt = sciezka_str(&sciezka_serwera_mlx(swiat, app));
    !argv.iter().any(|x| *x == skrypt)
}

pub fn podmien_uruchamiacz_mlx<S: Swiat>(
    swiat: &mut S,
    argv: &[String],
    app: Option<&Path>,
) -> Vec<String> {
    if argv.is_empty() {
        return Vec::new();
    }
    let skrypt = sciezka_str(&sciezka_serwera_mlx(swiat, app));
    let mut reszta: Vec<String> = Vec::new();
    let mut i = 1;
    while i < argv.len() {
        if argv[i] == "-u" && i <= 2 && reszta.is_empty() {
            i += 1;
            continue;
        }
        if argv[i] == "-m"
            && i + 2 < argv.len()
            && argv[i + 1] == "mlx_lm"
            && argv[i + 2] == "server"
        {
            i += 3;
            continue;
        }
        if argv[i] == "-m" && i + 1 < argv.len() && argv[i + 1] == "mlx_lm.server" {
            i += 2;
            continue;
        }
        if reszta.is_empty()
            && Path::new(&argv[i])
                .file_name()
                .is_some_and(|n| n == "mlx_serwer.py")
        {
            i += 1;
            continue;
        }
        reszta.push(argv[i].clone());
        i += 1;
    }
    let mut wynik = vec![argv[0].clone(), "-u".into(), skrypt];
    wynik.extend(reszta);
    wynik
}

pub fn zachowac_dobrane_mlx(d: &Value, argv: &[String]) -> bool {
    if czy_stary_modul_mlx(argv) {
        return false;
    }
    if prefill_step_z_argv(argv, 2048) == 128 {
        return false;
    }
    get(d, "ostatnia_samonaprawa_ts").is_some_and(truthy)
        || get(d, "kv_rezerwa").is_some_and(truthy)
}

pub fn wymaga_przeliczenia_mlx<S: Swiat>(swiat: &mut S, d: &Value, argv: &[String]) -> bool {
    if argv.is_empty() {
        return false;
    }
    if czy_stare_polecenie_mlx(swiat, argv, None) {
        return true;
    }
    if kv_z_argv_mlx(argv) == "f16" && !zachowac_dobrane_mlx(d, argv) {
        return true;
    }
    if argv.iter().any(|x| x == "--prefill-step-size") {
        return prefill_step_z_argv(argv, 2048) == 128
            || !get(d, "ostatnia_samonaprawa_ts").is_some_and(truthy);
    }
    false
}

pub fn przelicz_okno_mlx<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    d: &Value,
    argv: &[String],
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<(Value, Vec<String>), BladL> {
    let _ = przerwanie;
    let baza_argv = podmien_uruchamiacz_mlx(swiat, argv, None);
    if zachowac_dobrane_mlx(d, argv) {
        if baza_argv != argv {
            let mut d2 = d.clone();
            ustaw_w_mapie(&mut d2, "argv", json!(baza_argv));
            zapisz_stan_uslugi(u, &d2)?;
            return Ok((d2, baza_argv));
        }
        return Ok((d.clone(), baza_argv));
    }
    let kat = PathBuf::from(get_str(d, "katalog"));
    let (meta, rozm) = (|| -> Result<(Value, i64), ()> {
        let tekst = fs::read_to_string(zlacz(&kat, "config.json")).map_err(|_| ())?;
        let cfg: Value = serde_json::from_str(&tekst).map_err(|_| ())?;
        let meta = metadane_mlx(&cfg);
        let mut rozm = 0i64;
        let rd = fs::read_dir(&kat).map_err(|_| ())?;
        for wpis in rd.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if nazwa.ends_with(".safetensors") {
                let m = wpis.metadata().map_err(|_| ())?;
                if m.is_file() {
                    rozm += m.len() as i64;
                }
            }
        }
        Ok((meta, rozm))
    })()
    .unwrap_or_else(|_| (json!({}), 0));
    if !truthy(&meta) || rozm <= 0 {
        if baza_argv != argv {
            let mut d2 = d.clone();
            ustaw_w_mapie(&mut d2, "argv", json!(baza_argv));
            zapisz_stan_uslugi(u, &d2)?;
            return Ok((d2, baza_argv));
        }
        return Ok((d.clone(), baza_argv));
    }
    let sprzet = swiat.wykryj_sprzet_hook()?;
    let k = kandydaci_okna_mlx(&meta, rozm, &sprzet)
        .into_iter()
        .next()
        .unwrap_or_else(|| json!({}));
    let mut nowe_argv = bez_flag_okna_mlx(&baza_argv);
    nowe_argv.extend(lista_napisow(get(&k, "flagi")));
    let kontekst = get_int(&k, "kontekst", 0);
    let kv = get_str(&k, "kv");
    let mut nowy_stan = d.clone();
    ustaw_w_mapie(&mut nowy_stan, "argv", json!(nowe_argv));
    ustaw_w_mapie(&mut nowy_stan, "kontekst", json!(kontekst));
    ustaw_w_mapie(&mut nowy_stan, "kv", json!(kv));
    ustaw_w_mapie(&mut nowy_stan, "kv_rezerwa", json!(kv == "f16"));
    let zmiana = nowe_argv != argv
        || get_int(d, "kontekst", 0) != kontekst
        || get_str(d, "kv") != kv;
    if zmiana {
        zapisz_stan_uslugi(u, &nowy_stan)?;
        if get(&nowy_stan, "model_api_id").is_some_and(truthy)
            || get(&nowy_stan, "model_id").is_some_and(truthy)
        {
            let ust = swiat.local_ai_ustawienie()?;
            if value_truthy(get(&ust, "wlaczony")) {
                let klucz = if get(&nowy_stan, "model_api_id").is_some_and(truthy) {
                    get_str(&nowy_stan, "model_api_id")
                } else {
                    get_str(&nowy_stan, "model_id")
                };
                let mut m = Map::new();
                m.insert(klucz, json!({"context_length": kontekst}));
                swiat.local_ai_zapisz(&ust, &Value::Object(m))?;
            }
        }
    }
    Ok((nowy_stan, nowe_argv))
}

pub fn przygotuj_usluge<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Value, BladL> {
    let mut d = wczytaj_stan_uslugi(u);
    let mut argv = lista_napisow(get(&d, "argv"));
    let silnik = if get(&d, "silnik").is_some_and(truthy) {
        get_str(&d, "silnik")
    } else {
        "llama".to_owned()
    };
    if silnik == "mlx" {
        if wymaga_przeliczenia_mlx(swiat, &d, &argv) {
            let (nd, na) = przelicz_okno_mlx(swiat, u, &d, &argv, przerwanie)?;
            d = nd;
            argv = na;
        }
        let katalog = if get(&d, "katalog").is_some_and(truthy) {
            get_str(&d, "katalog")
        } else {
            rodzic_py(argv.first().map(String::as_str).unwrap_or(""))
        };
        let hf = katalog_hf_mlx(&u.cache)?;
        return Ok(json!({
            "argv": argv,
            "katalog": katalog,
            "silnik": "mlx",
            "env": {
                "HF_HOME": sciezka_str(&hf),
                "HF_HUB_OFFLINE": "1",
                "PYTHONUNBUFFERED": "1",
            },
        }));
    }
    let okno = okno_z_argv(&argv);
    if okno > 0 && okno < KONTEKST_MIN && argv.iter().any(|x| x == "-m") {
        let (model, rozmiar) = swiat.rozmiar_modelu_z_argv_hook(&argv)?;
        let meta = match &model {
            Some(p) => metadane_gguf(p),
            None => json!({}),
        };
        let sprzet = swiat.wykryj_sprzet_hook()?;
        let k = kandydaci_okna(
            &meta,
            rozmiar,
            &sprzet,
            ub_z_argv(&argv, 512),
            fa_wlaczone(&argv),
        )
        .into_iter()
        .next()
        .unwrap_or_else(|| json!({}));
        let mut nowy_argv = bez_flag_okna(&argv);
        nowy_argv.extend(lista_napisow(get(&k, "flagi")));
        if nowy_argv.iter().any(|x| x == "-ctv")
            && !nowy_argv.iter().any(|x| x == "-fa")
            && !nowy_argv.iter().any(|x| x == "--flash-attn")
        {
            nowy_argv.extend(["-fa", "on"].into_iter().map(String::from));
        }
        if !nowy_argv.iter().any(|x| x == "--metrics") {
            nowy_argv.push("--metrics".into());
        }
        if !nowy_argv.iter().any(|x| x == "-fit") && !nowy_argv.iter().any(|x| x == "--fit") {
            nowy_argv.extend(["-fit", "off"].into_iter().map(String::from));
        }
        let log_plik = sciezka_logu_serwera(u, "llama");
        if let Some(parent) = log_plik.parent() {
            fs::create_dir_all(parent).map_err(|e| BladL::Rdzen(Blad::systemu(e, parent)))?;
        }
        if !nowy_argv.iter().any(|x| x == "--log-file") {
            nowy_argv.push("--log-file".into());
            nowy_argv.push(sciezka_str(&log_plik));
        }
        let kontekst = get_int(&k, "kontekst", 0);
        let kv = get(&k, "kv").cloned().unwrap_or(Value::Null);
        let mut d2 = d.clone();
        ustaw_w_mapie(&mut d2, "argv", json!(nowy_argv));
        ustaw_w_mapie(&mut d2, "kontekst", json!(kontekst));
        ustaw_w_mapie(&mut d2, "kv", kv);
        ustaw_w_mapie(&mut d2, "log_plik", json!(sciezka_str(&log_plik)));
        ustaw_w_mapie(&mut d2, "nadzor", json!("nadzorca"));
        let mut wylaczony = d2.clone();
        ustaw_w_mapie(&mut wylaczony, "wlaczony", json!(false));
        zapisz_stan_uslugi(u, &wylaczony)?;
        let wynik_zatrzymaj = swiat.zatrzymaj_poprzedni_serwer_hook(u);
        zapisz_stan_uslugi(u, &d2)?;
        wynik_zatrzymaj?;
        if get(&d2, "model_id").is_some_and(truthy) {
            let ust = swiat.local_ai_ustawienie()?;
            if value_truthy(get(&ust, "wlaczony")) {
                let model_id = get_str(&d2, "model_id");
                let mut m = Map::new();
                m.insert(model_id, json!({"context_length": kontekst}));
                swiat.local_ai_zapisz(&ust, &Value::Object(m))?;
            }
        }
        d = d2;
        argv = nowy_argv;
    }
    let katalog = if get(&d, "katalog").is_some_and(truthy) {
        get_str(&d, "katalog")
    } else {
        rodzic_py(argv.first().map(String::as_str).unwrap_or(""))
    };
    Ok(json!({
        "argv": argv,
        "katalog": katalog,
        "silnik": "llama",
        "env": {},
    }))
}

pub fn uruchom_zainstalowany<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    limit_s: f64,
    limit_proby_s: f64,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Value, BladL> {
    let mut d = wczytaj_stan_uslugi(u);
    let mut argv = lista_napisow(get(&d, "argv"));
    let silnik = if get(&d, "silnik").is_some_and(truthy) {
        get_str(&d, "silnik")
    } else {
        "llama".to_owned()
    };
    let binarka = if get(&d, "binarka").is_some_and(truthy) {
        PathBuf::from(get_str(&d, "binarka"))
    } else if !argv.is_empty() {
        PathBuf::from(&argv[0])
    } else {
        PathBuf::new()
    };
    if argv.is_empty() || !binarka.is_file() {
        return Err(blad_i(
            "brak_instalacji",
            "Na tym komputerze nie ma jeszcze zainstalowanego modelu lokalnego.",
            "No local model is installed on this computer yet.",
        ));
    }
    let adres = if get(&d, "adres").is_some_and(truthy) {
        get_str(&d, "adres")
    } else {
        ADRES.to_owned()
    };
    let nazwa = if get(&d, "nazwa").is_some_and(truthy) {
        get_str(&d, "nazwa")
    } else if get(&d, "model_id").is_some_and(truthy) {
        get_str(&d, "model_id")
    } else {
        "model lokalny".into()
    };
    let log_plik = if get(&d, "log_plik").is_some_and(truthy) {
        PathBuf::from(get_str(&d, "log_plik"))
    } else {
        sciezka_logu_serwera(u, &silnik)
    };
    if let Some(parent) = log_plik.parent() {
        fs::create_dir_all(parent).map_err(|e| BladL::Rdzen(Blad::systemu(e, parent)))?;
    }
    let max_tok = if silnik == "mlx" { 16 } else { 1 };
    let juz = swiat.local_ai_modele(&adres, 1.5)?;
    if truthy(&juz) {
        let pierwszy = pierwszy_klucz(&juz, &nazwa);
        match swiat.sprawdz_odpowiedz_serwera_hook(
            &adres,
            &pierwszy,
            limit_proby_s,
            None,
            None,
            Some(max_tok),
        ) {
            Ok(_) => {
                let model = if get(&d, "nazwa").is_some_and(truthy) {
                    get_str(&d, "nazwa")
                } else if get(&d, "model_id").is_some_and(truthy) {
                    get_str(&d, "model_id")
                } else {
                    pierwszy
                };
                return Ok(json!({
                    "ok": true,
                    "juz_dzialal": true,
                    "adres": adres,
                    "silnik": silnik,
                    "model": model,
                }));
            }
            Err(BladL::Instalacji(e)) => {
                if e.kod != "za_malo_pamieci" {
                    return Err(BladL::Instalacji(e));
                }
                swiat.zatrzymaj_poprzedni_serwer_hook(u)?;
                let _ = obniz_kandydata_w_stanie(
                    swiat,
                    u,
                    &e.komunikat,
                    true,
                    None,
                    None,
                    COOLDOWN_SAMONAPRAWY_S,
                    przerwanie,
                )?;
                d = wczytaj_stan_uslugi(u);
                argv = lista_napisow(get(&d, "argv"));
            }
            Err(e) => return Err(e),
        }
    }
    for _proba in 0..10 {
        if silnik != "mlx" && !argv.iter().any(|x| x == "--log-file") {
            argv.push("--log-file".into());
            argv.push(sciezka_str(&log_plik));
        }
        let katalog = if get(&d, "katalog").is_some_and(truthy) {
            PathBuf::from(get_str(&d, "katalog"))
        } else {
            binarka.parent().unwrap_or(Path::new("")).to_path_buf()
        };
        let mut stan_u = d.clone();
        ustaw_w_mapie(&mut stan_u, "argv", json!(argv));
        ustaw_w_mapie(&mut stan_u, "log_plik", json!(sciezka_str(&log_plik)));
        ustaw_w_mapie(&mut stan_u, "wlaczony", json!(true));
        let logi_od = migawka_logow_serwera(u, Some(&log_plik));
        let mut proc: Option<S::Proces> = None;
        let mut usluga_opis = "proces".to_owned();
        let wynik = (|| -> Result<Value, BladL> {
            if silnik != "mlx"
                && get_str(&d, "nadzor") == "systemd"
                && swiat.sys_platform() == "linux"
                && swiat.which("systemctl")?.is_some()
            {
                let (ok_sd, opis) = uruchom_systemd(
                    swiat,
                    u,
                    &argv,
                    &katalog,
                    &nazwa,
                    przerwanie,
                )?;
                if ok_sd {
                    usluga_opis = opis;
                    zapisz_stan_uslugi(u, &stan_u)?;
                    let lista = swiat.czekaj_na_serwer_hook(&adres, None, limit_s)?;
                    let pierwszy = pierwszy_klucz(&lista, &nazwa);
                    swiat.sprawdz_odpowiedz_serwera_hook(
                        &adres,
                        &pierwszy,
                        limit_proby_s,
                        None,
                        Some(&logi_od),
                        Some(max_tok),
                    )?;
                    return Ok(json!({
                        "ok": true,
                        "juz_dzialal": false,
                        "adres": adres,
                        "silnik": silnik,
                        "model": nazwa,
                        "usluga": usluga_opis,
                    }));
                }
            }
            if swiat.nadzorca_pilnuje_hook(u)? {
                usluga_opis = "nadzorca".into();
                ustaw_w_mapie(&mut stan_u, "nadzor", json!("nadzorca"));
                zapisz_stan_uslugi(u, &stan_u)?;
                let lista = swiat.czekaj_na_serwer_hook(&adres, None, limit_s)?;
                let pierwszy = pierwszy_klucz(&lista, &nazwa);
                swiat.sprawdz_odpowiedz_serwera_hook(
                    &adres,
                    &pierwszy,
                    limit_proby_s,
                    None,
                    Some(&logi_od),
                    Some(max_tok),
                )?;
                return Ok(json!({
                    "ok": true,
                    "juz_dzialal": false,
                    "adres": adres,
                    "silnik": silnik,
                    "model": nazwa,
                    "usluga": usluga_opis,
                }));
            }
            zapisz_stan_uslugi(u, &stan_u)?;
            let p = swiat.uruchom_proces_w_tle_hook(
                u,
                &argv,
                &katalog,
                Some(&silnik),
                if silnik == "mlx" { Some(log_plik.as_path()) } else { None },
            )?;
            proc = Some(p);
            let lista = swiat.czekaj_na_serwer_hook(&adres, proc.as_mut(), limit_s)?;
            let pierwszy = pierwszy_klucz(&lista, &nazwa);
            swiat.sprawdz_odpowiedz_serwera_hook(
                &adres,
                &pierwszy,
                limit_proby_s,
                proc.as_mut(),
                Some(&logi_od),
                Some(max_tok),
            )?;
            Ok(json!({
                "ok": true,
                "juz_dzialal": false,
                "adres": adres,
                "silnik": silnik,
                "model": nazwa,
                "usluga": usluga_opis,
            }))
        })();
        match wynik {
            Ok(v) => return Ok(v),
            Err(BladL::Instalacji(e)) => {
                zakoncz_proces(proc.as_mut(), None, przerwanie)?;
                if usluga_opis != "proces" {
                    match swiat_zatrzymaj(swiat, u) {
                        Ok(()) => {}
                        Err(BladL::Instalacji(_)) => {}
                        Err(BladL::Przerwane) => return Err(BladL::Przerwane),
                        Err(e) => return Err(e),
                    }
                }
                if e.kod != "za_malo_pamieci" && e.kod != "serwer_padl" {
                    return Err(BladL::Instalacji(e));
                }
                let lzejszy = obniz_kandydata_pomocnik(
                    swiat,
                    u,
                    &e.komunikat,
                    przerwanie,
                )?;
                let Some(lzejszy) = lzejszy else {
                    return Err(blad_i(
                        "za_malo_pamieci",
                        "Model nie przeszedł próby odpowiedzi nawet z najmniejszym oknem. Wybierz mniejszy model albo mniejszą kwantyzację w Ustawienia › Model.",
                        "The model failed the response check even with the smallest context window. Pick a smaller model or quantization in Settings › Model.",
                    ));
                };
                d = get(&lzejszy, "stan").cloned().unwrap_or_else(|| json!({}));
                argv = lista_napisow(get(&lzejszy, "argv"));
            }
            Err(e) => {
                zakoncz_proces(proc.as_mut(), None, przerwanie)?;
                return Err(e);
            }
        }
    }
    Err(BladL::Instalacji(blad_za_malo_pamieci("")))
}

fn swiat_zatrzymaj<S: Swiat>(swiat: &mut S, u: &sciezki::Uklad) -> Result<(), BladL> {
    swiat.zatrzymaj_poprzedni_serwer_hook(u)
}

fn obniz_kandydata_pomocnik<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    powod: &str,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<Option<Value>, BladL> {
    obniz_kandydata_w_stanie(
        swiat,
        u,
        powod,
        true,
        None,
        None,
        COOLDOWN_SAMONAPRAWY_S,
        przerwanie,
    )
}

pub fn usluga_nadzorcy_gotowa<S: Swiat>(
    swiat: &mut S,
    adres: &str,
    logi_od: Option<&[(PathBuf, i64)]>,
    sprawdz_odpowiedz: bool,
    timeout_proby: f64,
    silnik: &str,
) -> Result<(bool, String), BladL> {
    let blad_log = blad_pamieci_w_logach(logi_od);
    if !blad_log.is_empty() {
        return Ok((false, blad_log));
    }
    let lista = swiat.local_ai_modele(adres, 1.5)?;
    if !truthy(&lista) {
        return Ok((false, String::new()));
    }
    if !sprawdz_odpowiedz {
        return Ok((true, String::new()));
    }
    let pierwszy = pierwszy_klucz(&lista, "");
    let max_tok = if silnik == "mlx" { 16 } else { 1 };
    match swiat.sprawdz_odpowiedz_serwera_hook(
        adres,
        &pierwszy,
        timeout_proby,
        None,
        logi_od,
        Some(max_tok),
    ) {
        Ok(_) => Ok((true, String::new())),
        Err(BladL::Instalacji(e)) => {
            if e.kod == "za_malo_pamieci" {
                Ok((false, e.komunikat))
            } else {
                Ok((false, String::new()))
            }
        }
        Err(e) => Err(e),
    }
}

pub fn zapewnij_narzedzie_manifestu<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    app: &Path,
    nazwa: &str,
    exe: &str,
    sprzet: &Sprzet,
    pasek: bool,
) -> Result<PathBuf, BladL> {
    if let Some(ist) = znajdz_program_narzedzia(swiat, u, nazwa, exe)? {
        return Ok(ist);
    }
    let narz_man = manifest::wczytaj(app)?;
    let plik_p = match manifest::plik(&narz_man, nazwa, &sprzet.platforma) {
        Ok(p) => p,
        Err(manifest::BladPliku::BrakNarzedzia(msg)) => {
            return Err(BladL::Rdzen(Blad::komunikat(Rodzaj::BrakNarzedzia, msg)));
        }
        Err(manifest::BladPliku::Wartosc(b)) => return Err(b.into()),
    };
    let wersja_p = manifest::wersja(&narz_man, nazwa)?;
    let kat = match swiat.pobieracz_zainstaluj(
        nazwa,
        &wersja_p,
        &plik_p,
        &zlacz(&u.program, "narzedzia"),
        &zlacz(&u.cache, "pobrane"),
        pasek,
        true,
        None,
    ) {
        Ok(k) => k,
        Err(BladL::Przerwane) => return Err(BladL::Przerwane),
        Err(BladL::Zewnetrzny(e)) => {
            return Err(blad_i("blad_pobierania", e.clone(), e));
        }
        Err(e) => return Err(e),
    };
    let bin: Vec<String> = match get(&plik_p, "bin") {
        Some(Value::Array(lista)) if !lista.is_empty() => lista.iter().map(|x| value_str(Some(x))).collect(),
        _ => vec![String::new()],
    };
    for b in bin {
        let p = if b.is_empty() { zlacz(&kat, exe) } else { zlacz_wiele(&kat, &[&b, exe]) };
        if p.is_file() {
            return Ok(p);
        }
    }
    let mut lista = Vec::new();
    rglob_nazwa(&kat, exe, &mut lista);
    lista.sort();
    for p in lista {
        if p.is_file() {
            return Ok(p);
        }
    }
    Err(blad_i(
        "brak_narzedzia",
        format!("Nie znalazłem {exe} w zainstalowanym narzędziu {nazwa}."),
        format!("Could not find {exe} in installed tool {nazwa}."),
    ))
}

pub fn znajdz_gotowy_python_mlx<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    app: &Path,
) -> Result<Option<PathBuf>, BladL> {
    let venvy = manifest::venvy(app)?;
    let Some(wpis) = get(&venvy, VENV_MLX).filter(|x| x.is_object()).cloned() else {
        return Ok(None);
    };
    let py_nazwa = {
        let v = get(&wpis, "python");
        if v.is_some_and(truthy) {
            value_str(v)
        } else {
            "python312".to_owned()
        }
    };
    let exe = if swiat.os_name()? == "nt" { "python.exe" } else { "python3" };
    if let Some(py_baz) = znajdz_program_narzedzia(swiat, u, &py_nazwa, exe)? {
        let kat = swiat.venvy_katalog_dla(VENV_MLX, &wpis, &py_baz)?;
        if swiat.venvy_gotowy(&kat, &wpis, &py_baz)? {
            return Ok(Some(swiat.venvy_python_venvu(&kat)?));
        }
    }
    let kat_baza = swiat.venvy_katalog(VENV_MLX, &wpis)?;
    if swiat.venvy_zainstalowany(&kat_baza, &wpis)? {
        return Ok(Some(swiat.venvy_python_venvu(&kat_baza)?));
    }
    Ok(None)
}

pub fn zapewnij_venv_mlx<S: Swiat>(
    swiat: &mut S,
    u: &sciezki::Uklad,
    app: &Path,
    sprzet: &Sprzet,
    pasek: bool,
    mut log: Option<&mut dyn FnMut(&str) -> Result<(), BladL>>,
) -> Result<PathBuf, BladL> {
    let venvy = manifest::venvy(app)?;
    let Some(wpis) = get(&venvy, VENV_MLX).filter(|x| x.is_object()).cloned() else {
        return Err(blad_i(
            "brak_manifestu_mlx",
            "W manifeście tej wersji Jarva brak wpisu środowiska mlx-lm.",
            "This Jarvo version's manifest is missing the mlx-lm environment entry.",
        ));
    };
    let py_nazwa = {
        let v = get(&wpis, "python");
        if v.is_some_and(truthy) {
            value_str(v)
        } else {
            "python312".to_owned()
        }
    };
    let uv_exe = if swiat.os_name()? == "nt" { "uv.exe" } else { "uv" };
    let py_exe = if swiat.os_name()? == "nt" { "python.exe" } else { "python3" };
    let uv = zapewnij_narzedzie_manifestu(swiat, u, app, "uv", uv_exe, sprzet, pasek)?;
    let py = zapewnij_narzedzie_manifestu(swiat, u, app, &py_nazwa, py_exe, sprzet, pasek)?;
    let spis = match swiat.venvy_zainstaluj(app, VENV_MLX, &wpis, &uv, &py, log.as_deref_mut()) {
        Ok(s) => s,
        Err(BladL::Przerwane) => return Err(BladL::Przerwane),
        Err(BladL::Zewnetrzny(e)) => {
            return Err(blad_i(
                "blad_venvu_mlx",
                format!("Nie udało się przygotować środowiska MLX ({e})."),
                format!("Could not prepare the MLX environment ({e})."),
            ));
        }
        Err(e) => return Err(e),
    };
    match swiat.przy_uzyciu_natywnie() {
        Ok(true) => {
            let _ = swiat.przy_uzyciu_zapisz_wpis(&format!("venv-{VENV_MLX}"), &spis)?;
        }
        Ok(false) => {}
        Err(BladL::Przerwane) => return Err(BladL::Przerwane),
        Err(_) => {}
    }
    let py_sciezka = get(&spis, "python")
        .and_then(|x| x.as_str())
        .map(PathBuf::from)
        .ok_or_else(|| BladL::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "python")))?;
    Ok(py_sciezka)
}

fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for i in 0..80 {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(w[i]);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

pub fn git_blob_sha1(sciezka: &Path) -> Result<String, BladL> {
    let dane = fs::read(sciezka).map_err(|e| BladL::Rdzen(Blad::systemu(e, sciezka)))?;
    let mut calosc = format!("blob {}\0", dane.len()).into_bytes();
    calosc.extend_from_slice(&dane);
    Ok(sha1_hex(&calosc))
}

pub fn znacznik_mlx(m_wpis: &Value) -> Value {
    let mut pliki = Map::new();
    if let Some(lista) = get(m_wpis, "pliki").and_then(|x| x.as_array()) {
        for p in lista {
            let cel = get_str(p, "cel");
            let sha = {
                let s = get(p, "sha256");
                if s.is_some_and(truthy) {
                    value_str(s)
                } else {
                    let g = get(p, "git_oid");
                    if g.is_some_and(truthy) { value_str(g) } else { String::new() }
                }
            };
            let rozmiar = get(p, "rozmiar").cloned().unwrap_or(Value::Null);
            pliki.insert(cel, json!([sha, rozmiar]));
        }
    }
    json!({
        "rewizja": get(m_wpis, "rewizja").cloned().unwrap_or(Value::Null),
        "format": "mlx",
        "pliki": pliki,
    })
}

pub fn model_mlx_gotowy<S: Swiat>(
    swiat: &mut S,
    kat: &Path,
    m_wpis: &Value,
) -> Result<bool, BladL> {
    let znacznik = swiat.modele_znacznik()?;
    let zapisany = srodowisko::wczytaj_json(&zlacz(kat, &znacznik));
    let oczekiwany = {
        let tekst = serde_json::to_string(&znacznik_mlx(m_wpis)).unwrap_or_else(|_| "null".into());
        serde_json::from_str::<Value>(&tekst).unwrap_or(Value::Null)
    };
    if zapisany != oczekiwany {
        return Ok(false);
    }
    if let Some(lista) = get(m_wpis, "pliki").and_then(|x| x.as_array()) {
        for p in lista {
            let plik = zlacz(kat, &get_str(p, "cel"));
            let Ok(meta) = fs::metadata(&plik) else { return Ok(false) };
            if !meta.is_file() {
                return Ok(false);
            }
            if get(p, "rozmiar").is_some_and(truthy) && meta.len() as i64 != get_int(p, "rozmiar", 0) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub fn pobierz_git_blob_hf<S: Swiat>(
    swiat: &mut S,
    url: &str,
    cel: &Path,
    git_oid: &str,
    rozmiar: i64,
    nazwa: &str,
    mut postep: Option<&mut dyn FnMut(i64, i64, &str) -> Result<(), BladL>>,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<PathBuf, BladL> {
    let _ = przerwanie;
    let cel = system::pathlib(cel.as_os_str());
    if !(url.starts_with("https://")
        || url.starts_with("http://127.0.0.1:")
        || url.starts_with("http://localhost:"))
    {
        return Err(blad_i(
            "blad_pobierania",
            format!("{nazwa}: tylko adresy https."),
            format!("{nazwa}: https only."),
        ));
    }
    if cel.is_file() {
        if !git_oid.is_empty() && git_blob_sha1(&cel)? == git_oid {
            if let Some(cb) = postep.as_deref_mut() {
                let r = if rozmiar != 0 {
                    rozmiar
                } else {
                    fs::metadata(&cel).map(|m| m.len() as i64).unwrap_or(0)
                };
                cb(r, r, nazwa)?;
            }
            return Ok(cel);
        }
        if git_oid.is_empty() && rozmiar > 0 {
            if let Ok(m) = fs::metadata(&cel) {
                if m.len() as i64 == rozmiar {
                    if let Some(cb) = postep.as_deref_mut() {
                        cb(rozmiar, rozmiar, nazwa)?;
                    }
                    return Ok(cel);
                }
            }
        }
    }
    if let Some(parent) = cel.parent() {
        fs::create_dir_all(parent).map_err(|e| BladL::Rdzen(Blad::systemu(e, parent)))?;
    }
    let agent = swiat.pobierzacz_agent()?;
    let naglowki = vec![("User-Agent".to_owned(), agent)];
    let limit = (rozmiar.saturating_add(1024 * 1024)).max(64 * 1024 * 1024) as usize;
    let tylko_hf = url.starts_with("https://");
    let dane = match swiat.http_get_bytes(url, &naglowki, 60.0, limit, tylko_hf) {
        Ok(d) => d,
        Err(BladHttp::Http { tekst, .. }) => {
            return Err(blad_i(
                "blad_pobierania",
                format!("{nazwa}: nie udało się pobrać ({tekst})."),
                format!("{nazwa}: download failed ({tekst})."),
            ));
        }
        Err(BladHttp::Polaczenie { tekst, .. }) => {
            return Err(blad_i(
                "blad_pobierania",
                format!("{nazwa}: nie udało się pobrać ({tekst})."),
                format!("{nazwa}: download failed ({tekst})."),
            ));
        }
        Err(BladHttp::Przerwane) => return Err(BladL::Przerwane),
    };
    if !git_oid.is_empty() {
        let mut calosc = format!("blob {}\0", dane.len()).into_bytes();
        calosc.extend_from_slice(&dane);
        if sha1_hex(&calosc) != git_oid {
            return Err(blad_i(
                "blad_pobierania",
                format!("{nazwa}: suma pliku z Hugging Face się nie zgadza."),
                format!("{nazwa}: Hugging Face file checksum mismatch."),
            ));
        }
    }
    przenosne::zapisz_atomowo(&cel, &dane, None, 20)?;
    if let Some(cb) = postep.as_deref_mut() {
        let r = if rozmiar != 0 { rozmiar } else { dane.len() as i64 };
        cb(r, r, nazwa)?;
    }
    Ok(cel)
}

pub fn pobierz_model_mlx<S: Swiat>(
    swiat: &mut S,
    nazwa: &str,
    m_wpis: &Value,
    katalog_modeli: &Path,
    pasek: bool,
    mut postep: Option<&mut dyn FnMut(i64, i64, &str) -> Result<(), BladL>>,
    przerwanie: &mut dyn FnMut() -> Result<(), BladL>,
) -> Result<PathBuf, BladL> {
    let kat = swiat.modele_katalog(katalog_modeli, m_wpis)?;
    let pliki = get(m_wpis, "pliki").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let razem_wszystkie: i64 = pliki.iter().map(|p| get_int(p, "rozmiar", 0)).sum();
    if model_mlx_gotowy(swiat, &kat, m_wpis)? {
        if let Some(cb) = postep.as_deref_mut() {
            cb(razem_wszystkie, razem_wszystkie, nazwa)?;
        }
        return Ok(kat);
    }
    fs::create_dir_all(&kat).map_err(|e| BladL::Rdzen(Blad::systemu(e, &kat)))?;
    let baza = system::realpath(kat.as_os_str()).map_err(|e| BladL::Rdzen(Blad::systemu(e, &kat)))?;
    let mut przed: i64 = 0;
    for p in &pliki {
        let cel = swiat.pobieracz_w_srodku(&baza, &get_str(p, "cel"))?;
        let rozm = get_int(p, "rozmiar", 0);
        let sha = get_str(p, "sha256").trim().to_lowercase();
        let ma_sha = sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
        let b = przed;
        let rz = razem_wszystkie;
        let mut cb: Option<Box<dyn FnMut(i64, i64, &str) -> Result<(), BladL> + '_>> =
            if postep.is_some() {
                let postep_ref = postep.as_deref_mut().unwrap();
                Some(Box::new(move |mam, r, nm| {
                    let total = if rz != 0 { rz } else { b + r };
                    postep_ref(b + mam, total, nm)
                }))
            } else {
                None
            };
        let nazwa_pliku = format!("{nazwa}: {}", get_str(p, "cel"));
        if ma_sha {
            swiat.pobieracz_pobierz(
                &get_str(p, "url"),
                &cel,
                &sha,
                if rozm != 0 { Some(rozm) } else { None },
                &nazwa_pliku,
                pasek,
                cb.as_deref_mut(),
            )?;
        } else {
            pobierz_git_blob_hf(
                swiat,
                &get_str(p, "url"),
                &cel,
                &get_str(p, "git_oid"),
                rozm,
                &nazwa_pliku,
                cb.as_deref_mut(),
                przerwanie,
            )?;
        }
        przed += if rozm != 0 {
            rozm
        } else if cel.is_file() {
            fs::metadata(&cel).map(|m| m.len() as i64).unwrap_or(0)
        } else {
            0
        };
    }
    let zrodlo = swiat.modele_zrodlo()?;
    let opis = swiat.modele_opis(nazwa, m_wpis)?;
    przenosne::zapisz_atomowo(&zlacz(&kat, &zrodlo), opis.as_bytes(), None, 20)?;
    let znacznik = swiat.modele_znacznik()?;
    let tekst = json_dumps_indent(&znacznik_mlx(m_wpis));
    przenosne::zapisz_atomowo(&zlacz(&kat, &znacznik), tekst.as_bytes(), None, 20)?;
    Ok(kat)
}
