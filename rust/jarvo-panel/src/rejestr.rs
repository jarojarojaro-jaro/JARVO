//! Dyspozytor silnika przebiegów (`hq/plugin/przebiegi.py`, `hq/plugin/silnik.py`): kolejka, limit, start tury
//! wg agenta (sesja profilu i przypięcie), równoległość, zdarzenia bramy, dziennik w pamięci, zdarzenia SSE,
//! ponowienia, anulowanie, odzyskanie po restarcie i porządek po zakończeniu. Bez Pythona; dane w `hq_rozmowy`,
//! brama przez `crate::brama::Brama`, zdarzenia przez `crate::strumien::Hub`.
//!
//! Styk dla pozostałych modułów: `Rejestr` jest `Clone` przez `Arc`, ma synchroniczne `home()`, `hub()`, `brama()`,
//! `obudz()`, a `nowy(home, hub, brama)` i `start()` uruchamiają pętle przez `tokio::spawn`.

#![allow(dead_code)]
#![allow(clippy::style, clippy::complexity, clippy::perf)]

pub(crate) mod omp;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use futures_util::StreamExt;
use jarvo_rdzen::fundament::json::prawdziwa;
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::fundament::sqlite;
use jarvo_rdzen::hq_agenci;
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::hq_kontekst;
use jarvo_rdzen::hq_rozmowy::{self, BazaSqlite, BladSqlite, Rozmowy};
use jarvo_rdzen::hq_scalanie;
use regex::Regex;
use rusqlite::types::Value as SqlValue;
use rusqlite::{params_from_iter, Connection};
use serde_json::{json, Map, Value};
use tokio::runtime::Handle;
use tokio::sync::Notify;

const TRZYMANE: [&str; 2] = ["wstrzymane", "misja"];
const BRAMA_KONCOWE: [&str; 4] = ["completed", "failed", "cancelled", "interrupted"];
const ODSTEPY_BRAMY: [f64; 6] = [1.0, 2.0, 4.0, 8.0, 16.0, 30.0];
const BRAMA_LIMIT_S: f64 = 120.0;
const BRAMA_MLODA_S: f64 = 300.0;
const LIMIT_429_S: f64 = 600.0;
const KONFLIKT_S: f64 = 60.0;
const CZEKA_NA_TURE_S: f64 = 5.0;
const CISZA_S: f64 = 90.0;
const ZGUBIONY_404_S: f64 = 60.0;
const ZGUBIONY_S: f64 = 600.0;
const ODPYTANIE_S: f64 = 2.0;
const DELTA_S: f64 = 0.016;
const CISZA_POSTEP_S: f64 = 5.0;
const TURA_OMP: &str = "tura:";
const GRANICE_MAKS: usize = 200;
const TEKST_MAKS: usize = 256 * 1024;
const MYSL_MAKS: usize = 2048;
const MYSL_ZAKLADKA: usize = 24;
const PODGLAD_MAKS: usize = 500;
const KOD_NA_ZYWO_MAKS: usize = 2_000_000;
const KOD_MIGAWKA_MAKS: usize = 256 * 1024;
const KOD_ZAKLADKA: usize = 256;
const KOD_LINIA_MAKS: usize = 8192;
const DZIENNIK_PO_KONCU_S: f64 = 300.0;
const ZGODA_DOMYSLNIE_S: f64 = 300.0;
const ZGODA_TOLERANCJA_S: f64 = 1.0;
const WYGASLE_PAMIEC_S: f64 = 3600.0;
const STOP_PONOW_S: f64 = 5.0;
const STOP_PROBY: i64 = 5;
const STOP_PONOW_WOLNO_S: f64 = 30.0;
const STOP_SIEROTA_S: f64 = 3600.0;
const PRZERWA_429_S: f64 = 60.0;
const PONOW_WEWN_S: f64 = 2.0;
const DLUGO_S: f64 = 7200.0;
const OKNO_SHA: f64 = 2.0;
const DOPISZ_GRACE_S: f64 = 1.0;
const DOKONCZ_MAKS: i64 = 2;
const BLAD_PRZEJSCIOWY: &str = "deadlock detected by _ModuleLock";

const KONTYNUACJA: &str =
    "Poprzednia tura nie dokończyła się ({powod}). Odpowiedz jeszcze raz na moją ostatnią wiadomość.";
const KONTYNUACJA_BEZ_ODPOWIEDZI: &str = "Poprzednia tura skończyła się po {kroki} krokach bez odpowiedzi do mnie. \
Napisz krótko, co zrobiłeś, co zostało i czy kontynuujesz; dokończ, jeśli zostało niewiele.";
const CZAT: &str = "Tryb: zwykła rozmowa. Właściciel pisze tu jak w zwykłym czacie z modelem, nie zleca pracy floty. \
Odpowiadaj sam i wprost, z historii tej rozmowy i załączników. Nie zlecaj zadań specjalistom, nie zakładaj kart ani \
misji, nie prowadź listy zadań, nie pisz raportów ani ocen. Narzędzi używaj tylko do tego, o co właściciel wprost \
prosi. Konkretną rzecz, o którą prosi (plik, strona, kod, tekst, odczyt), zrób sam swoimi narzędziami i podaj wynik. \
Na @jarvo odsyłaj tylko, gdy prosi o pracę kilku specjalistów floty albo gdy nie masz potrzebnego narzędzia. Nie \
przedstawiaj się jako Jarvo ani szef floty: odpowiadaj jak zwykły asystent. Pamięć i wiedzę o właścicielu możesz \
czytać, ale niczego z tej rozmowy nie zapisuj w pamięci ani w wiedzy i nie zakładaj przypomnień ani zadań na później.";
const DOKONCZ: &str = "(System) Twoja tura skończyła się zapowiedzią kroku bez jego wykonania: „{zdanie}”. Zrób ten \
krok teraz i pracuj dalej do końca zadania; turę kończysz wynikiem albo pytaniem do mnie.";
const LISTA_DOKONCZ: &str = "(System) Zamówienie listy do wyboru („{cytat}”) nie jest skończone: Twoja odpowiedź nie ma stempla \
„Lista sprawdzona: …” ze skryptu `lista.py wynik`. Dokończ listę skillem `lista-wyboru`: `start` z każdą \
kategorią i każdym źródłem z zamówienia, `dodaj` każdy model oglądany w sklepie, `sprawdz` aż przejdzie, \
a w odpowiedzi cały wynik `wynik` ze stemplem.";
const LISTA_OKNO_S: f64 = 7200.0;
const LISTA_MIN: i64 = 10;
const LISTA_LINKI: usize = 3;
const LISTA_CENY: usize = 5;
const POWODY_DOPISKU: [(&str, &str, &str); 7] = [
    (
        "",
        "Agent teraz nie pracuje, wiadomość pójdzie normalnie.",
        "The agent is not working right now, the message will be sent normally.",
    ),
    (
        "zgoda",
        "Agent czeka na Twoją decyzję, wiadomość pójdzie po niej.",
        "The agent is waiting for your decision, the message goes after it.",
    ),
    (
        "zatrzymywanie",
        "Agent właśnie się zatrzymuje, wiadomość pójdzie zaraz po nim.",
        "The agent is stopping, the message goes right after.",
    ),
    (
        "wysylanie",
        "Tura dopiero rusza, wiadomość dopisze się sama, gdy agent zacznie pracę.",
        "The turn is just starting, the message is added by itself once the agent is working.",
    ),
    (
        "terminal",
        "Sesję trzyma terminal, wiadomość wejdzie, gdy terminal ją zwolni.",
        "The terminal holds the session, the message goes in once it is released.",
    ),
    (
        "stara_skrzynka",
        "Tura zaczęta na starej wersji skrzynki nie przyjmuje dopisków, wiadomość wejdzie zaraz po niej.",
        "A turn started on the old inbox version takes no additions, the message goes right after it.",
    ),
    (
        "inny_kanal",
        "Sesję zajmuje tura z innego kanału, wiadomość wejdzie zaraz po niej.",
        "A turn from another channel holds the session, the message goes right after.",
    ),
];
const WYSILKI_HERMESA: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
const TRYBY_WYBOR: [&str; 2] = ["lekki", "pelny"];
const OPCJE_META: &str = "opcje:";
const LEKKI_WIDZIAL_META: &str = "lekki_widzial:";
const TRYB_OSTATNI_META: &str = "tryb_ostatni:";
const PROFIL_LEKKI: &str = "jarvo-lekki";
const WERSJA_LEKKIEJ: &str = "v1";

static RYZYKA: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (
            r"(?i)rm\b|remov|unlink|rmdir|shred|\bdel\b|\berase\b|\brd\s+/s",
            "Agent chce usunąć pliki",
        ),
        (
            concat!(
                r"(?i)sudo|root|chmod|chown|privileg|icacls|takeown|\breg(?:\.exe)?\s+(?:delete|add)\b|",
                r"set-executionpolicy|runas|diskutil"
            ),
            "Agent chce uruchomić polecenie z uprawnieniami administratora",
        ),
        (
            r"(?i)git.?push|force.?push|publish|deploy",
            "Agent chce wysłać zmiany na zewnątrz",
        ),
        (
            r"(?i)curl|wget|network|http|ssh|scp|invoke-webrequest|\biwr\b",
            "Agent chce połączyć się z innym komputerem albo pobrać plik",
        ),
        (
            r"(?i)kill|shutdown|reboot|systemctl|stop-process|restart-computer|launchctl",
            "Agent chce zatrzymać albo zrestartować program",
        ),
        (
            r"(?i):write_file:|:patch:|write_file|\bpatch\b",
            "Agent chce zapisać albo zmienić plik",
        ),
    ]
    .into_iter()
    .map(|(wzor, zdanie)| (Regex::new(wzor).expect("wzór ryzyka"), zdanie))
    .collect()
});
const RYZYKO_DOMYSLNE: &str = "Agent chce uruchomić polecenie, które wymaga Twojej zgody";
static ZA_DUZA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)context_compression_timeout|too large to compress|could not bring this session under")
        .expect("wzór za dużej rozmowy")
});
static ZA_DUZA_LICZBY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"~?([\d][\d,. ]*)\s*tokens\s*vs\.?\s*([\d][\d,. ]*)").expect("wzór liczb rozmowy")
});
static BLAD_LOGOWANIA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)no codex oauth token|no codex credentials|codex_auth_missing|codex auth is missing|",
        r"provider authentication failed|oauth credentials not found|not authenticated|not logged in|",
        r"missing[_ ]provider[_ ]credentials|no api key|missing api key|invalid[_ ]api[_ ]key|",
        r"credentials not found|authentication failed|no xai oauth credentials|",
        r"nous portal not configured|qwen cli credentials not found|",
        r"run[:` ]+hermes (?:model|auth)"
    ))
    .expect("wzór błędu logowania")
});
static DOSTAWCA_W_BLEDZIE: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    [
        ("openai-codex", r"(?i)\b(?:openai-codex|codex|chatgpt)\b"),
        ("anthropic", r"(?i)\b(?:anthropic|claude)\b"),
        ("openrouter", r"(?i)\bopenrouter\b"),
        ("commandcode", r"(?i)\bcommand ?code\b"),
        ("nous", r"(?i)\bnous\b"),
        ("xai-oauth", r"(?i)\bxai[- ]oauth\b"),
        ("qwen-oauth", r"(?i)\bqwen[- ]oauth|qwen cli\b"),
        ("deepseek", r"(?i)\bdeepseek\b"),
        ("gemini", r"(?i)\bgemini\b"),
        ("openai", r"(?i)\bopenai\b"),
    ]
    .into_iter()
    .map(|(k, w)| (k, Regex::new(w).expect("wzór dostawcy")))
    .collect()
});
static LOK_OKNO_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)context window of ([\d,.]+) tokens.{0,80}?minimum ([\d,.]+)").expect("wzór okna")
});
static LOK_WCZYTUJE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)loading model|model is loading|\b503\b|service unavailable").expect("wzór"));
static LOK_BRAK_MODELU_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)model[^.\n]{0,80}(?:not found|does not exist|not loaded)|unknown model|no such model|\b404\b")
        .expect("wzór")
});
static LOK_POLACZENIE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)connection (?:error|refused|reset|aborted)|connecterror|apiconnectionerror|",
        r"failed to establish|max retries|errno 111|errno 61|10061|timed? ?out|timeout|",
        r"server disconnected|remoteprotocolerror|cannot connect|nie odpowiada"
    ))
    .expect("wzór")
});
static LOK_PAMIEC_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)compute error|backend is in error state|insufficient memory|",
        r"kiogpucommandbuffercallbackerroroutofmemory|command buffer[^\n]*failed|",
        r"outofdevicememory|device memory allocation[^\n]*failed|",
        r"failed to allocate|out of memory"
    ))
    .expect("wzór")
});
static TAGI_PODGLADU_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[\[(?:oddaj|czeka-na-tak|zgoda-platnosc:[^\]\n]*)\]\]").expect("wzór znaczników")
});
static CZLONY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[;:]\s+|,\s+(?:a\s+|i\s+)?").expect("wzór członów"));
static PARAM_DOSTAWCY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[\w.:-]{1,80}\z").expect("wzór dostawcy"));
static PARAM_MODELU_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[\w./:+@-]{1,200}\z").expect("wzór modelu"));
static ZAMOWIENIE_LISTY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:(\d{1,3})|\b(kilkanascie|kilkadziesiat|dziesiec|pietnascie|dwadziescia|trzydziesci|",
        r"czterdziesci|piecdziesiat|sto))",
        r"(?:\s*[-–/]\s*(\d{1,3})|\s+(?:do|albo|lub|czy)\s+(\d{1,3}))?",
        r"(?:\s+[a-z]+){0,2}?\s+(?:opcj|ofert|propozycj|pozycj|produkt|model|rzecz|ogloszen|aukcj|przedmiot)"
    ))
    .expect("wzór zamówienia listy")
});
static STEMPEL_LISTY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Lista sprawdzona: (\d+) pozycji, (\d+) sklepów, kategorie: ").expect("wzór stempla listy")
});
static LINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"https?://[^\s)\]>"'<]+"#).expect("wzór linku"));
static CENA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\d[\d\s]*(?:[.,]\d{2})?\s*(?:zł|zl|pln|€|eur)\b|\$\s*\d").expect("wzór ceny")
});

fn zablokuj<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn zegar() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn liczba(v: f64) -> Value {
    serde_json::Number::from_f64(v).map(Value::Number).unwrap_or(Value::Null)
}

fn jako_tekst(v: Option<&Value>) -> String {
    match v {
        Some(v) => hq_rozmowy::tekst_z_value(v),
        None => String::new(),
    }
}

fn jako_prawda(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

fn jako_f64(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

fn jako_i64(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_u64().map(|u| u as i64))
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Some(Value::Bool(b)) => i64::from(*b),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

fn payload_map(p: &Map<String, Value>) -> Map<String, Value> {
    match p.get("payload") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    }
}

fn payload_get<'a>(p: &'a Map<String, Value>, klucz: &str) -> Option<&'a Value> {
    match p.get("payload") {
        Some(Value::Object(m)) if !m.is_empty() => m.get(klucz),
        _ => None,
    }
}

fn znaki_len(s: &str) -> usize {
    s.chars().count()
}

fn skroc(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn ostatnie_znaki(s: &str, n: usize) -> String {
    let len = znaki_len(s);
    if len <= n {
        s.to_owned()
    } else {
        s.chars().skip(len - n).collect()
    }
}

fn od_znakow(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[i..],
        None => "",
    }
}

fn dl16(tekst: &str) -> usize {
    tekst.chars().map(|c| c.len_utf16()).sum()
}

fn losowy_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    if getrandom::getrandom(&mut b).is_err() {
        return String::new();
    }
    let mut out = String::with_capacity(n * 2);
    for x in b {
        out.push_str(&format!("{x:02x}"));
    }
    out
}

fn random_uniform01() -> f64 {
    let mut b = [0u8; 8];
    if getrandom::getrandom(&mut b).is_err() {
        return 0.5;
    }
    let x = u64::from_le_bytes(b) >> 11;
    (x as f64) / ((1u64 << 53) as f64)
}

fn tura_tla(p: &Map<String, Value>) -> String {
    let z_systemu = matches!(p.get("zrodlo"), Some(Value::String(s)) if s == "system");
    if !z_systemu || jako_prawda(p.get("wpis_id")) {
        return String::new();
    }
    jako_tekst(p.get("lancuch_id"))
        .strip_prefix(TURA_OMP)
        .unwrap_or("")
        .to_owned()
}

fn czy_budzenie(p: &Map<String, Value>) -> bool {
    jako_tekst(p.get("zrodlo")) == "budzenie" || jako_tekst(p.get("lancuch_zrodlo")) == "budzenie"
}

fn przejscie_dozwolone(stary: &str, nowy: &str) -> bool {
    let koncowy = hq_rozmowy::STANY_KONCOWE.contains(&nowy);
    match stary {
        "kolejka" => matches!(nowy, "kolejka" | "wysylanie" | "dopisany" | "anulowane" | "blad"),
        "wysylanie" => {
            matches!(nowy, "wysylanie" | "kolejka" | "przyjety" | "pracuje" | "zatrzymywanie") || koncowy
        }
        "przyjety" => {
            matches!(nowy, "przyjety" | "pracuje" | "czeka_na_ture" | "czeka_na_zgode" | "zatrzymywanie")
                || koncowy
        }
        "pracuje" => {
            matches!(nowy, "pracuje" | "przyjety" | "czeka_na_zgode" | "zatrzymywanie") || koncowy
        }
        "czeka_na_ture" => {
            matches!(nowy, "czeka_na_ture" | "pracuje" | "czeka_na_zgode" | "zatrzymywanie") || koncowy
        }
        "czeka_na_zgode" => matches!(nowy, "czeka_na_zgode" | "pracuje" | "zatrzymywanie") || koncowy,
        "zatrzymywanie" => nowy == "zatrzymywanie" || koncowy,
        "dopisany" => {
            matches!(
                nowy,
                "dopisany" | "kolejka" | "wlaczony" | "anulowane" | "przyjety" | "pracuje"
            ) || koncowy
        }
        _ => false,
    }
}

fn krotki_watku(w: &Map<String, Value>) -> Map<String, Value> {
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

fn odstep_odpytania() -> f64 {
    std::env::var("JARVO_HQ_ODPYTANIE_S")
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| *v > 0.0)
        .unwrap_or(ODPYTANIE_S)
}

fn auto_dopisek_wlaczony() -> bool {
    std::env::var("JARVO_HQ_AUTO_DOPISEK").ok().as_deref() != Some("0")
}

fn dlugo_s() -> f64 {
    std::env::var("JARVO_HQ_DLUGO_S")
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| *v > 0.0)
        .unwrap_or(DLUGO_S)
}

fn limit_z_otoczenia() -> usize {
    let domyslny = || {
        let cpu = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
        let pula = cpu.saturating_add(4).min(32);
        pula.saturating_sub(3).clamp(1, 8)
    };
    let Some(zadany) = std::env::var("JARVO_HQ_MAX_PRZEBIEGOW").ok() else {
        return domyslny();
    };
    let t = zadany.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return domyslny();
    }
    match t.parse::<i64>() {
        Ok(n) => n.clamp(1, 32) as usize,
        Err(_) => domyslny(),
    }
}

/// Błąd akcji rejestru w kształcie `przebiegi.Blad` z Pythona; trasy akcji budują z niego odpowiedź.
#[derive(Debug, Clone)]
pub(crate) struct BladRejestru {
    pub status: u16,
    pub kod: String,
    pub komunikat: String,
    pub komunikat_en: String,
    pub dane: Map<String, Value>,
}

impl BladRejestru {
    fn nowy(status: u16, kod: &str, pl: &str, en: &str) -> Self {
        Self {
            status,
            kod: kod.to_owned(),
            komunikat: pl.to_owned(),
            komunikat_en: en.to_owned(),
            dane: Map::new(),
        }
    }

    fn z_danymi(mut self, klucz: &str, wartosc: Value) -> Self {
        self.dane.insert(klucz.to_owned(), wartosc);
        self
    }

    #[allow(dead_code)]
    pub(crate) fn odpowiedz(&self) -> axum::response::Response {
        if self.dane.is_empty() {
            return crate::blad(self.status, &self.kod, &self.komunikat, &self.komunikat_en);
        }
        let mut wewnatrz = Map::new();
        wewnatrz.insert("kod".to_owned(), Value::String(self.kod.clone()));
        wewnatrz.insert("komunikat".to_owned(), Value::String(self.komunikat.clone()));
        wewnatrz.insert("komunikat_en".to_owned(), Value::String(self.komunikat_en.clone()));
        for (k, v) in &self.dane {
            wewnatrz.insert(k.clone(), v.clone());
        }
        let mut mapa = Map::new();
        mapa.insert("blad".to_owned(), Value::Object(wewnatrz));
        crate::odpowiedz_json(self.status, &Value::Object(mapa))
    }
}

#[derive(Debug, Clone)]
enum Pending {
    Nieznane,
    Znane(Value),
}

#[derive(Debug, Clone)]
struct StopProby {
    n: i64,
    od: f64,
    at: f64,
    agent: String,
    run_id: String,
    sierota: bool,
}

#[derive(Default)]
struct StanWewnetrzny {
    dzienniki: HashMap<String, Dziennik>,
    sluchacze: HashMap<String, tokio::task::JoinHandle<()>>,
    odpytywane: HashMap<String, tokio::task::JoinHandle<()>>,
    wygasle: HashMap<String, f64>,
    odpowiedziane: HashSet<String>,
    w_locie: HashSet<String>,
    sprzed_startu: HashSet<String>,
    steer_wyslany: HashSet<String>,
    konflikty: HashMap<String, f64>,
    pierwszy_blad: HashMap<String, f64>,
    ponowione_wewn: HashSet<String>,
    pierwszy_429: HashMap<String, (f64, f64)>,
    stop_ponowiony: HashSet<String>,
    stop_proby: HashMap<String, StopProby>,
    stop_w_locie: HashSet<String>,
    brak_404: HashMap<String, f64>,
    wiersze: HashMap<String, (i64, f64)>,
    dlugo: HashSet<String>,
    auto_proby: HashMap<String, String>,
    sonda_stanu: HashMap<String, f64>,
    dopisany_widziane: HashMap<String, f64>,
    lista_stempel: HashMap<(String, String), f64>,
    omp_petle: HashMap<String, tokio::task::JoinHandle<()>>,
    omp_stop_at: HashMap<String, f64>,
    omp_wyslane: HashSet<String>,
}

impl StanWewnetrzny {
    fn nowy() -> Self {
        Self::default()
    }

    fn dziennik(&mut self, pid: &str) -> &mut Dziennik {
        self.dzienniki
            .entry(pid.to_owned())
            .or_insert_with(Dziennik::nowy)
    }
}

struct Dziennik {
    tekst: String,
    oczekuje: String,
    po_narzedziu: bool,
    kroki: VecDeque<Map<String, Value>>,
    liczba_krokow: i64,
    otwarte: HashMap<String, VecDeque<u64>>,
    zdarzenia: VecDeque<Map<String, Value>>,
    ostatnie_at: Option<f64>,
    ostatnie: Option<String>,
    zapisane_at: f64,
    koniec_at: Option<f64>,
    zaplanowana: bool,
    delta_gen: u64,
    dopisane: HashMap<String, String>,
    ciecia: Vec<Value>,
    granice: Vec<(i64, f64)>,
    granica_od: i64,
    mysl: Option<u64>,
    mysl_ogon: String,
    generowane: HashMap<String, VecDeque<u64>>,
    sloty: HashMap<String, String>,
    pisane: HashMap<String, String>,
    pisane_dl: HashMap<String, usize>,
    pisane_ogon: HashMap<String, String>,
    tempo_at: Option<f64>,
    lokalny: Option<bool>,
    postep: Option<Map<String, Value>>,
    kid: i64,
    od_znaku: usize,
    komentarz: String,
    nastepny_id: u64,
}

impl Dziennik {
    fn nowy() -> Self {
        Self {
            tekst: String::new(),
            oczekuje: String::new(),
            po_narzedziu: false,
            kroki: VecDeque::new(),
            liczba_krokow: 0,
            otwarte: HashMap::new(),
            zdarzenia: VecDeque::new(),
            ostatnie_at: None,
            ostatnie: None,
            zapisane_at: 0.0,
            koniec_at: None,
            zaplanowana: false,
            delta_gen: 0,
            dopisane: HashMap::new(),
            ciecia: Vec::new(),
            granice: Vec::new(),
            granica_od: 0,
            mysl: None,
            mysl_ogon: String::new(),
            generowane: HashMap::new(),
            sloty: HashMap::new(),
            pisane: HashMap::new(),
            pisane_dl: HashMap::new(),
            pisane_ogon: HashMap::new(),
            tempo_at: None,
            lokalny: None,
            postep: None,
            kid: 0,
            od_znaku: 0,
            komentarz: String::new(),
            nastepny_id: 1,
        }
    }

    fn dodaj_krok(&mut self, mut krok: Map<String, Value>) -> u64 {
        let id = self.nastepny_id;
        self.nastepny_id += 1;
        krok.insert("__id".to_owned(), Value::Number(id.into()));
        self.kroki.push_back(krok);
        if self.kroki.len() > 50 {
            self.kroki.pop_front();
        }
        self.liczba_krokow += 1;
        id
    }

    fn krok_mut(&mut self, id: u64) -> Option<&mut Map<String, Value>> {
        self.kroki.iter_mut().rev().find(|k| id_kroku(k) == Some(id))
    }

    fn tekst_widoczny(&self) -> String {
        if self.oczekuje.is_empty() {
            self.tekst.clone()
        } else {
            self.tekst
                .strip_suffix(&self.oczekuje)
                .map(str::to_owned)
                .unwrap_or_else(|| self.tekst.clone())
        }
    }

    fn dopisz(&mut self, tekst: &str) {
        if tekst.is_empty() {
            return;
        }
        let zajete = znaki_len(&self.tekst);
        if zajete >= TEKST_MAKS {
            return;
        }
        let miejsce = TEKST_MAKS - zajete;
        let kawalek = if znaki_len(tekst) > miejsce {
            format!("{}\n…(ucięte)", skroc(tekst, miejsce))
        } else {
            tekst.to_owned()
        };
        self.tekst.push_str(&kawalek);
        self.oczekuje.push_str(&kawalek);
    }

    fn ustaw_wynik(&mut self, wynik: &str) {
        self.tekst = skroc(wynik, TEKST_MAKS);
        self.oczekuje.clear();
    }

    fn kroki_czyste(&self) -> Vec<Value> {
        self.kroki.iter().map(|k| Value::Object(czysty_krok(k))).collect()
    }
}

fn id_kroku(k: &Map<String, Value>) -> Option<u64> {
    k.get("__id").and_then(|v| v.as_u64())
}

fn czysty_krok(k: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (klucz, wartosc) in k {
        if klucz != "__id" {
            out.insert(klucz.clone(), wartosc.clone());
        }
    }
    out
}

#[derive(Clone)]
pub(crate) struct Rejestr {
    wewn: Arc<Wewnetrzny>,
}

impl fmt::Debug for Rejestr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rejestr")
            .field("home", &self.wewn.home)
            .field("limit", &self.wewn.limit)
            .finish_non_exhaustive()
    }
}

struct Wewnetrzny {
    home: PathBuf,
    hub: crate::strumien::Hub,
    brama: crate::brama::Brama,
    db: Mutex<Option<Arc<Rozmowy<BazaSqlite>>>>,
    stan: Mutex<StanWewnetrzny>,
    omp: omp::OmpStan,
    budzik: Notify,
    kontrola_budzik: Notify,
    dziala: AtomicBool,
    started: AtomicBool,
    limit: usize,
    start_at: f64,
    mono: Instant,
}

impl Rejestr {
    pub(crate) fn nowy(home: PathBuf, hub: crate::strumien::Hub, brama: crate::brama::Brama) -> Self {
        let omp = omp::OmpStan::nowy(&home);
        Rejestr {
            wewn: Arc::new(Wewnetrzny {
                home,
                hub,
                brama,
                db: Mutex::new(None),
                stan: Mutex::new(StanWewnetrzny::nowy()),
                omp,
                budzik: Notify::new(),
                kontrola_budzik: Notify::new(),
                dziala: AtomicBool::new(false),
                started: AtomicBool::new(false),
                limit: limit_z_otoczenia(),
                start_at: zegar(),
                mono: Instant::now(),
            }),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn home(&self) -> &Path {
        self.wewn.home.as_path()
    }

    #[allow(dead_code)]
    pub(crate) fn hub(&self) -> &crate::strumien::Hub {
        &self.wewn.hub
    }

    #[allow(dead_code)]
    pub(crate) fn brama(&self) -> &crate::brama::Brama {
        &self.wewn.brama
    }

    pub(crate) fn obudz(&self) {
        self.wewn.budzik.notify_one();
        self.wewn.kontrola_budzik.notify_one();
    }

    #[allow(dead_code)]
    pub(crate) fn zamknij(&self) {
        self.wewn.dziala.store(false, Ordering::SeqCst);
        {
            let mut st = self.stan_lock();
            for (_, h) in st.sluchacze.drain() {
                h.abort();
            }
            for (_, h) in st.odpytywane.drain() {
                h.abort();
            }
            for (_, h) in st.omp_petle.drain() {
                h.abort();
            }
        }
        self.wewn.omp.zamknij();
        self.obudz();
    }

    pub(crate) fn start(&self) {
        if self.wewn.started.swap(true, Ordering::SeqCst) {
            return;
        }
        self.wewn.dziala.store(true, Ordering::SeqCst);
        self.omp_synchronizuj();
        let rej = self.clone();
        let _ = tokio::spawn(async move {
            rej.uruchom().await;
        });
    }

    fn stan_lock(&self) -> MutexGuard<'_, StanWewnetrzny> {
        zablokuj(&self.wewn.stan)
    }

    fn db(&self) -> Result<Arc<Rozmowy<BazaSqlite>>, BladSqlite> {
        let mut g = zablokuj(&self.wewn.db);
        if let Some(db) = g.as_ref() {
            return Ok(db.clone());
        }
        let db = Arc::new(crate::rozmowy::baza(&self.wewn.home)?);
        *g = Some(db.clone());
        Ok(db)
    }

    fn loguj(&self, tekst: &str) {
        eprintln!("{tekst}");
    }

    fn spawn<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        if let Ok(handle) = Handle::try_current() {
            handle.spawn(fut);
        }
    }

    fn nazwy_agentow(&self) -> HashMap<String, String> {
        let fleet = self
            .wewn
            .home
            .join("plugins")
            .join("jarvo-hq")
            .join("dashboard")
            .join("fleet.json");
        let jarvo_dir = hq_hq_core::jarvo_dir(
            &self.wewn.home,
            std::env::var("JARVO_DATA_DIR").ok().as_deref(),
        );
        let agenci_json = jarvo_dir.join("state").join("agenci.json");
        let mut agenci = hq_agenci::Agenci::nowy(fleet, agenci_json);
        let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
        let Ok(mapa) = agenci.nazwy_wyswietlane(tryb) else {
            return HashMap::new();
        };
        let mut out = HashMap::new();
        for (k, v) in mapa {
            out.insert(k, hq_rozmowy::tekst_z_value(&v));
        }
        out
    }

    fn profil_bramy(&self, p: &Map<String, Value>) -> String {
        if payload_get(p, "tryb").and_then(Value::as_str) == Some("lekki") {
            PROFIL_LEKKI.to_owned()
        } else {
            jako_tekst(p.get("agent"))
        }
    }

    fn rodowod(&self, p: &Map<String, Value>) -> Vec<String> {
        let Ok(db) = self.db() else {
            return Vec::new();
        };
        let wid = jako_tekst(p.get("watek_id"));
        let rola = jako_tekst(p.get("rola"));
        let rola = if rola.is_empty() { "rozmowa".to_owned() } else { rola };
        let profil = self.profil_bramy(p);
        let Ok(lista) = db.sesje_watku(
            db.polaczenie(),
            &wid,
            Some(profil.as_str()),
            Some(rola.as_str()),
        ) else {
            return Vec::new();
        };
        lista
            .iter()
            .map(|s| jako_tekst(s.get("sesja_id")))
            .filter(|s| !s.is_empty())
            .collect()
    }

    fn przebieg(&self, pid: &str) -> Option<Map<String, Value>> {
        let db = self.db().ok()?;
        db.przebieg(db.polaczenie(), pid).ok().flatten()
    }

    fn opcje_czlonka(&self, wid: &str, agent: &str) -> Map<String, Value> {
        let Ok(db) = self.db() else {
            return Map::new();
        };
        let klucz = format!("{OPCJE_META}{wid}:{agent}");
        let meta = db.meta(db.polaczenie(), &klucz, None).ok().flatten();
        let d = meta
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let wysilek = d.get("wysilek").and_then(Value::as_str).unwrap_or("");
        let fast = match d.get("fast") {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        };
        let tryb = d.get("tryb").and_then(Value::as_str).unwrap_or("");
        let mut out = Map::new();
        out.insert(
            "wysilek".to_owned(),
            Value::String(if WYSILKI_HERMESA.contains(&wysilek) { wysilek } else { "" }.to_owned()),
        );
        out.insert("fast".to_owned(), fast.map(Value::Bool).unwrap_or(Value::Null));
        out.insert(
            "tryb".to_owned(),
            Value::String(if TRYBY_WYBOR.contains(&tryb) { tryb } else { "" }.to_owned()),
        );
        out
    }

    fn tryb_czlonka(&self, wid: &str, agent: &str) -> String {
        jako_tekst(self.opcje_czlonka(wid, agent).get("tryb"))
    }

    fn wybor_czlonka(&self, wid: &str, agent: &str) -> Option<Map<String, Value>> {
        let Ok(db) = self.db() else {
            return None;
        };
        let model = db.model_czlonka(db.polaczenie(), wid, agent).ok().flatten();
        let opcje = self.opcje_czlonka(wid, agent);
        let mut out = model.unwrap_or_default();
        if let Some(w) = opcje.get("wysilek").and_then(Value::as_str) {
            if !w.is_empty() {
                out.insert("wysilek".to_owned(), Value::String(w.to_owned()));
            }
        }
        if let Some(Value::Bool(f)) = opcje.get("fast") {
            out.insert("fast".to_owned(), Value::Bool(*f));
        }
        if out.is_empty() { None } else { Some(out) }
    }

    fn obraz_wprost(&self) -> bool {
        if std::env::var("JARVO_HQ_OBRAZY_WPROST").ok().as_deref() == Some("0") {
            return false;
        }
        let Ok(db) = self.db() else {
            return true;
        };
        db.meta(db.polaczenie(), "obrazy_wprost", Some("1".to_owned()))
            .ok()
            .flatten()
            .as_deref()
            != Some("0")
    }

    fn aktywny_limit(&self) -> usize {
        self.wewn.limit
    }
}

fn mapa_z_pol(pola: Vec<(&str, Value)>) -> Map<String, Value> {
    let mut m = Map::new();
    for (k, v) in pola {
        m.insert(k.to_owned(), v);
    }
    m
}

fn float_z(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

fn st_txt(st: &Value, klucz: &str) -> String {
    st.get(klucz).map(hq_rozmowy::tekst_z_value).unwrap_or_default()
}

impl Rejestr {
    fn z_kodem(&self, dz: &Dziennik, k: &Map<String, Value>) -> Map<String, Value> {
        let kid = k.get("kid").and_then(Value::as_str);
        let (kod, ogon) = match kid {
            Some(kid) if !kid.is_empty() => (
                dz.pisane.get(kid).cloned().unwrap_or_default(),
                dz.pisane_ogon.get(kid).cloned().unwrap_or_default(),
            ),
            _ => (String::new(), String::new()),
        };
        if kod.is_empty() && ogon.is_empty() {
            return czysty_krok(k);
        }
        let mut out = czysty_krok(k);
        let tekst = if ogon.is_empty() {
            kod
        } else {
            format!("{kod}{}", crate::utajnij(&ogon))
        };
        out.insert("kod".to_owned(), Value::String(ostatnie_znaki(&tekst, KOD_MIGAWKA_MAKS)));
        out
    }

    fn widok_z(&self, st: &StanWewnetrzny, p: &Map<String, Value>, tekst: bool) -> Map<String, Value> {
        let pid = jako_tekst(p.get("id"));
        let dz = st.dzienniki.get(&pid);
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
        out.insert("odlaczony".to_owned(), Value::Bool(jako_prawda(p.get("odlaczony"))));
        out.insert("dlugo".to_owned(), Value::Bool(st.dlugo.contains(&pid)));
        out.insert("lustro_nie".to_owned(), Value::Bool(false));
        let tryb = payload_get(p, "tryb")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_else(|| "pelny".to_owned());
        out.insert("tryb".to_owned(), Value::String(tryb));
        let ostatnie_at = dz
            .and_then(|d| d.ostatnie_at)
            .filter(|v| *v != 0.0)
            .map(liczba)
            .unwrap_or_else(|| p.get("ostatnie_zdarzenie_at").cloned().unwrap_or(Value::Null));
        out.insert("ostatnie_zdarzenie_at".to_owned(), ostatnie_at);
        out.insert(
            "postep".to_owned(),
            dz.and_then(|d| d.postep.as_ref())
                .filter(|m| !m.is_empty())
                .map(|m| Value::Object(m.clone()))
                .unwrap_or(Value::Null),
        );
        if tekst {
            let tekst_dotad = dz.map(|d| d.tekst_widoczny()).unwrap_or_default();
            out.insert("tekst_dotad".to_owned(), Value::String(tekst_dotad.clone()));
            let kroki: Vec<Value> = match dz {
                Some(d) => d.kroki.iter().map(|k| Value::Object(self.z_kodem(d, k))).collect(),
                None => p
                    .get("kroki")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            };
            out.insert("kroki_dotad".to_owned(), Value::Array(kroki));
            out.insert(
                "ciecia".to_owned(),
                Value::Array(dz.map(|d| d.ciecia.clone()).unwrap_or_default()),
            );
            let granice: Vec<Value> = match dz {
                Some(d) if !d.granice.is_empty() => {
                    let koniec = dl16(&tekst_dotad) as i64;
                    d.granice
                        .iter()
                        .filter(|(i, _)| *i <= koniec)
                        .map(|(i, ts)| Value::Array(vec![Value::Number((*i).into()), liczba(*ts)]))
                        .collect()
                }
                _ => Vec::new(),
            };
            out.insert("granice".to_owned(), Value::Array(granice));
            out.insert("seq".to_owned(), Value::String(self.wewn.hub.kursor()));
        }
        let tura = tura_tla(p);
        out.insert(
            "tlo".to_owned(),
            if tura.is_empty() {
                Value::Null
            } else {
                Value::Object(mapa_z_pol(vec![
                    ("tura", Value::String(tura)),
                    ("sama", Value::Bool(jako_prawda(payload_get(p, "sama")))),
                ]))
            },
        );
        if jako_prawda(payload_get(p, "czat")) {
            out.insert("czat".to_owned(), Value::Bool(true));
        }
        out
    }

    #[allow(dead_code)]
    pub(crate) fn widok(&self, p: &Map<String, Value>, tekst: bool) -> Map<String, Value> {
        let st = self.stan_lock();
        self.widok_z(&st, p, tekst)
    }

    fn zaznacz_ciecie_wew(
        &self,
        st: &mut StanWewnetrzny,
        pid: &str,
        wpis: &Map<String, Value>,
    ) {
        let Some(dz) = st.dzienniki.get_mut(pid) else {
            return;
        };
        let wpis_id = jako_tekst(wpis.get("id"));
        if dz
            .ciecia
            .iter()
            .any(|c| c.get("wpis").and_then(Value::as_str) == Some(wpis_id.as_str()))
        {
            return;
        }
        let tekst = (dl16(&dz.tekst) as i64) - (dl16(&dz.oczekuje) as i64);
        let ts = wpis.get("utworzony_at").cloned().unwrap_or(Value::Null);
        dz.ciecia.push(Value::Object(mapa_z_pol(vec![
            ("wpis", Value::String(wpis_id)),
            ("tekst", Value::Number(tekst.into())),
            ("ts", ts),
        ])));
    }

    #[allow(dead_code)]
    pub(crate) fn zaznacz_ciecie(&self, pid: &str, wpis: &Map<String, Value>) {
        let mut st = self.stan_lock();
        self.zaznacz_ciecie_wew(&mut st, pid, wpis);
    }

    fn nadaj_wew(&self, st: &mut StanWewnetrzny, p: &Map<String, Value>, typ: &str, dane: Map<String, Value>) {
        let pid = jako_tekst(p.get("id"));
        if typ != "przebieg.delta" {
            self.flush_delta_wew(st, &pid, None);
        }
        if jako_tekst(p.get("zrodlo")) == "nadzor"
            && matches!(typ, "przebieg.delta" | "przebieg.komentarz" | "przebieg.krokd")
        {
            return;
        }
        let mut out = Map::new();
        out.insert("id".to_owned(), Value::String(pid));
        out.insert(
            "watek_id".to_owned(),
            p.get("watek_id").cloned().unwrap_or(Value::Null),
        );
        out.insert("agent".to_owned(), p.get("agent").cloned().unwrap_or(Value::Null));
        for (k, v) in dane {
            out.insert(k, v);
        }
        let wid = jako_tekst(p.get("watek_id"));
        self.wewn
            .hub
            .nadaj(typ, Value::Object(out), Some(wid.as_str()));
    }

    fn nadaj(&self, p: &Map<String, Value>, typ: &str, dane: Map<String, Value>) {
        let mut st = self.stan_lock();
        self.nadaj_wew(&mut st, p, typ, dane);
    }

    fn nadaj_stan_wew(&self, st: &mut StanWewnetrzny, p: &Map<String, Value>) {
        let pid = jako_tekst(p.get("id"));
        self.flush_delta_wew(st, &pid, None);
        let widok = self.widok_z(st, p, false);
        let dane = mapa_z_pol(vec![("przebieg", Value::Object(widok))]);
        let wid = jako_tekst(p.get("watek_id"));
        self.wewn
            .hub
            .nadaj("przebieg.stan", Value::Object(dane), Some(wid.as_str()));
    }

    fn nadaj_stan(&self, p: &Map<String, Value>) {
        let mut st = self.stan_lock();
        self.nadaj_stan_wew(&mut st, p);
    }

    fn flush_delta_wew(&self, st: &mut StanWewnetrzny, pid: &str, gen: Option<u64>) {
        let tekst = {
            let Some(dz) = st.dzienniki.get_mut(pid) else {
                return;
            };
            if let Some(g) = gen {
                if dz.delta_gen != g || !dz.zaplanowana {
                    return;
                }
            } else {
                dz.delta_gen = dz.delta_gen.wrapping_add(1);
            }
            dz.zaplanowana = false;
            if dz.oczekuje.is_empty() {
                return;
            }
            std::mem::take(&mut dz.oczekuje)
        };
        let Ok(db) = self.db() else {
            return;
        };
        if let Ok(Some(p)) = db.przebieg_strumienia(db.polaczenie(), pid) {
            let dane = mapa_z_pol(vec![("tekst", Value::String(tekst))]);
            self.nadaj_wew(st, &p, "przebieg.delta", dane);
        }
    }

    fn flush_delta(&self, pid: &str, gen: Option<u64>) {
        let mut st = self.stan_lock();
        self.flush_delta_wew(&mut st, pid, gen);
    }

    fn wyslij_delte(&self, pid: &str) {
        self.flush_delta(pid, None);
    }

    fn zaplanuj_delte_wew(&self, st: &mut StanWewnetrzny, pid: &str) {
        let gen = {
            let Some(dz) = st.dzienniki.get_mut(pid) else {
                return;
            };
            if dz.oczekuje.is_empty() || dz.zaplanowana {
                return;
            }
            dz.zaplanowana = true;
            dz.delta_gen = dz.delta_gen.wrapping_add(1);
            dz.delta_gen
        };
        let rej = self.clone();
        let pid = pid.to_owned();
        if let Ok(handle) = Handle::try_current() {
            handle.spawn(async move {
                tokio::time::sleep(Duration::from_secs_f64(DELTA_S)).await;
                rej.flush_delta(&pid, Some(gen));
            });
        } else {
            self.flush_delta_wew(st, &pid, Some(gen));
        }
    }

    fn zapisz_goraca_wew(&self, st: &mut StanWewnetrzny, pid: &str) {
        let (ts, typ) = {
            let Some(dz) = st.dzienniki.get_mut(pid) else {
                return;
            };
            let Some(ts) = dz.ostatnie_at else {
                return;
            };
            let teraz = zegar();
            if teraz - dz.zapisane_at < 2.0 {
                return;
            }
            dz.zapisane_at = teraz;
            (ts, dz.ostatnie.clone().unwrap_or_default())
        };
        if let Ok(db) = self.db() {
            let _ = z_k(|k| db.zapisz_zdarzenie(k, pid, ts, &typ));
        }
    }

    fn przejdz_wew(
        &self,
        st: &mut StanWewnetrzny,
        p: &Map<String, Value>,
        stan: &str,
        powod: Option<&str>,
        zwolnij: bool,
        pola: Map<String, Value>,
    ) -> Map<String, Value> {
        let pid = jako_tekst(p.get("id"));
        let Ok(db) = self.db() else {
            return (*p).clone();
        };
        let biezacy = match db.przebieg(db.polaczenie(), &pid) {
            Ok(Some(b)) => b,
            _ => return (*p).clone(),
        };
        let stary = jako_tekst(biezacy.get("stan"));
        if hq_rozmowy::STANY_KONCOWE.contains(&stary.as_str()) || !przejscie_dozwolone(&stary, stan) {
            self.loguj(&format!("jarvo-hq: przebieg {pid}: przejście {stary}→{stan} odrzucone"));
            return biezacy;
        }
        let powod_stary = jako_tekst(biezacy.get("powod"));
        if stary == "kolejka"
            && TRZYMANE.contains(&powod_stary.as_str())
            && !zwolnij
            && (stan == "wysylanie"
                || (stan == "kolejka" && !powod.is_some_and(|x| TRZYMANE.contains(&x))))
        {
            return biezacy;
        }
        let mut zm = pola;
        zm.insert("stan".to_owned(), Value::String(stan.to_owned()));
        if stan == "zatrzymywanie" && biezacy.get("zgoda").is_some_and(prawdziwa) {
            zm.insert("zgoda".to_owned(), Value::Null);
        }
        if let Some(pw) = powod {
            zm.insert("powod".to_owned(), Value::String(pw.to_owned()));
        } else if stan != stary {
            zm.insert(
                "powod".to_owned(),
                Value::String(if stan == "kolejka" { "start" } else { "" }.to_owned()),
            );
        }
        if hq_rozmowy::STANY_KONCOWE.contains(&stan) && !zm.contains_key("zakonczony_at") {
            zm.insert("zakonczony_at".to_owned(), liczba(zegar()));
        }
        if let Some(dz) = st.dzienniki.get(&pid) {
            if let Some(ts) = dz.ostatnie_at {
                zm.entry("ostatnie_zdarzenie_at".to_owned())
                    .or_insert_with(|| liczba(ts));
                if let Some(typ) = &dz.ostatnie {
                    zm.entry("ostatnie_zdarzenie".to_owned())
                        .or_insert_with(|| Value::String(typ.clone()));
                }
            }
        }
        self.przejdz_po_zmianie(db, st, &pid, &biezacy, &stary, stan, powod, zm)
    }

    #[allow(clippy::too_many_arguments)]
    fn przejdz_po_zmianie(
        &self,
        db: Arc<Rozmowy<BazaSqlite>>,
        st: &mut StanWewnetrzny,
        pid: &str,
        biezacy: &Map<String, Value>,
        stary: &str,
        stan: &str,
        powod: Option<&str>,
        zm: Map<String, Value>,
    ) -> Map<String, Value> {
        let nowy = match z_k(|k| db.zmien_przebieg(k, pid, zm)) {
            Ok(Some(n)) => n,
            Ok(None) => return biezacy.clone(),
            Err(e) => {
                self.loguj(&format!("jarvo-hq: przebieg {pid}: zapis stanu ({})", e.0));
                return biezacy.clone();
            }
        };
        let nowy_stan = jako_tekst(nowy.get("stan"));
        let nowy_powod = jako_tekst(nowy.get("powod"));
        let stary_powod = jako_tekst(biezacy.get("powod"));
        let powod_zmieniony = powod.is_some_and(|p| p != stary_powod.as_str());
        if nowy_stan != stary || powod_zmieniony {
            let utworzony = jako_f64(biezacy.get("utworzony_at"))
                .filter(|v| *v != 0.0)
                .unwrap_or_else(zegar);
            let ms = ((zegar() - utworzony) * 1000.0) as i64;
            let pow_s = if nowy_powod.is_empty() {
                String::new()
            } else {
                format!("({nowy_powod})")
            };
            self.loguj(&format!(
                "jarvo-hq: przebieg {pid} {} {stary}→{nowy_stan}{pow_s} {ms} ms",
                jako_tekst(biezacy.get("agent"))
            ));
        }
        self.nadaj_stan_wew(st, &nowy);
        if hq_rozmowy::STANY_KONCOWE.contains(&nowy_stan.as_str()) {
            let mut dane = Map::new();
            dane.insert("id".to_owned(), Value::String(pid.to_owned()));
            dane.insert(
                "watek_id".to_owned(),
                nowy.get("watek_id").cloned().unwrap_or(Value::Null),
            );
            dane.insert("agent".to_owned(), nowy.get("agent").cloned().unwrap_or(Value::Null));
            dane.insert("stan".to_owned(), Value::String(nowy_stan.clone()));
            dane.insert("blad".to_owned(), nowy.get("blad").cloned().unwrap_or(Value::Null));
            let wid = jako_tekst(nowy.get("watek_id"));
            self.wewn
                .hub
                .nadaj("przebieg.koniec", Value::Object(dane), Some(wid.as_str()));
        }
        if nowy_stan != stary {
            self.status_watku(&jako_tekst(nowy.get("watek_id")));
        }
        nowy
    }

    fn przejdz(
        &self,
        p: &Map<String, Value>,
        stan: &str,
        powod: Option<&str>,
        zwolnij: bool,
        pola: Map<String, Value>,
    ) -> Map<String, Value> {
        let mut st = self.stan_lock();
        self.przejdz_wew(&mut st, p, stan, powod, zwolnij, pola)
    }

    fn zmien_wew(
        &self,
        st: &mut StanWewnetrzny,
        p: &Map<String, Value>,
        pola: Map<String, Value>,
    ) -> Map<String, Value> {
        let pid = jako_tekst(p.get("id"));
        let nowy = self
            .db()
            .ok()
            .and_then(|db| z_k(|k| db.zmien_przebieg(k, &pid, pola)).ok().flatten())
            .unwrap_or_else(|| (*p).clone());
        self.nadaj_stan_wew(st, &nowy);
        nowy
    }

    fn zmien(&self, p: &Map<String, Value>, pola: Map<String, Value>) -> Map<String, Value> {
        let mut st = self.stan_lock();
        self.zmien_wew(&mut st, p, pola)
    }

    fn status_watku(&self, wid: &str) {
        if wid.is_empty() {
            return;
        }
        let Ok(db) = self.db() else {
            return;
        };
        let Ok(Some(w)) = db.watek(db.polaczenie(), wid) else {
            return;
        };
        let aktywne: Vec<Map<String, Value>> = db
            .przebiegi_watku(db.polaczenie(), wid, true)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| jako_tekst(p.get("zrodlo")) != "nadzor")
            .collect();
        let status = if aktywne
            .iter()
            .any(|p| jako_tekst(p.get("stan")) == "czeka_na_zgode")
        {
            "czeka"
        } else if !aktywne.is_empty() {
            "pracuje"
        } else if jako_tekst(w.get("status")) == "blad" {
            "blad"
        } else {
            "cisza"
        };
        if jako_tekst(w.get("status")) != status {
            let mut pola = Map::new();
            pola.insert("status".to_owned(), Value::String(status.to_owned()));
            if let Ok(Some(nowy)) = z_k(|k| db.zmien(k, wid, pola)) {
                let dane = mapa_z_pol(vec![("watek", Value::Object(krotki_watku(&nowy)))]);
                self.wewn.hub.nadaj("watek.zmiana", Value::Object(dane), None);
            }
        }
    }

    fn powod_wew(
        &self,
        st: &mut StanWewnetrzny,
        p: &Map<String, Value>,
        powod: &str,
        pola: Map<String, Value>,
    ) -> Map<String, Value> {
        let pid = jako_tekst(p.get("id"));
        let biezacy = self.przebieg(&pid);
        let Some(biezacy) = biezacy else {
            return (*p).clone();
        };
        if jako_tekst(biezacy.get("stan")) != "kolejka"
            || TRZYMANE.contains(&jako_tekst(biezacy.get("powod")).as_str())
        {
            return biezacy;
        }
        if jako_tekst(biezacy.get("powod")) == powod && pola.is_empty() {
            return biezacy;
        }
        self.przejdz_wew(st, &biezacy, "kolejka", Some(powod), false, pola)
    }

    fn do_pracy_wew(&self, st: &mut StanWewnetrzny, p: &Map<String, Value>) -> Map<String, Value> {
        match jako_tekst(p.get("stan")).as_str() {
            "przyjety" | "czeka_na_ture" => {
                self.przejdz_wew(st, p, "pracuje", None, false, Map::new())
            }
            "czeka_na_zgode" => self.po_zgodzie_wew(st, p),
            _ => (*p).clone(),
        }
    }

    fn po_zgodzie_wew(&self, st: &mut StanWewnetrzny, p: &Map<String, Value>) -> Map<String, Value> {
        let z = p
            .get("zgoda")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let wygasla = z.get("wygasla").is_some_and(prawdziwa);
        let rid = jako_tekst(z.get("request_id"));
        let wygasa_at = jako_f64(z.get("wygasa_at"));
        let odpowiedziane = st.odpowiedziane.contains(&rid);
        if !wygasla
            && wygasa_at.is_some()
            && !odpowiedziane
            && !rid.is_empty()
            && zegar() >= wygasa_at.unwrap_or(f64::MAX) - ZGODA_TOLERANCJA_S
        {
            return self.wygas_wew(st, p);
        }
        let zgoda = if wygasla {
            Value::Object(z)
        } else {
            Value::Null
        };
        let pola = mapa_z_pol(vec![("zgoda", zgoda)]);
        self.przejdz_wew(st, p, "pracuje", None, false, pola)
    }

    fn krok_z_ev(&self, ev: &Value) -> Map<String, Value> {
        let nazwa = ev
            .get("tool")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_else(|| "?".to_owned());
        let podglad = ev
            .get("preview")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default();
        let ts = ev
            .get("timestamp")
            .and_then(Value::as_f64)
            .filter(|t| *t != 0.0)
            .unwrap_or_else(zegar);
        let etykieta = hq_hq_core::tool_label(
            &nazwa,
            &json!({"command": &podglad, "path": &podglad}),
        )
        .unwrap_or_else(|_| Value::Object(Map::new()));
        let verb = etykieta
            .get("verb")
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| Value::String(nazwa.clone()));
        let verb_en = etykieta
            .get("verb_en")
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| Value::String(nazwa.clone()));
        let detail = etykieta
            .get("detail")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| podglad.clone());
        let mut krok = Map::new();
        krok.insert("ts".to_owned(), liczba(ts));
        krok.insert("narzedzie".to_owned(), Value::String(nazwa.clone()));
        krok.insert("verb".to_owned(), verb);
        krok.insert("verb_en".to_owned(), verb_en);
        krok.insert("detail".to_owned(), Value::String(skroc(&detail, 140)));
        krok.insert("czas_ms".to_owned(), Value::Null);
        krok.insert("blad".to_owned(), Value::Bool(false));
        krok.insert("podglad".to_owned(), Value::String(skroc(&podglad, PODGLAD_MAKS)));
        if ev.get("ref").is_some_and(prawdziwa) {
            krok.insert("podglad".to_owned(), Value::String(String::new()));
            krok.insert(
                "ref".to_owned(),
                Value::String(hq_rozmowy::tekst_z_value(ev.get("ref").unwrap_or(&Value::Null))),
            );
        }
        if let Some(Value::Object(args)) = ev.get("args") {
            let mut czyste = Map::new();
            for (k, v) in args {
                let ok = match k.as_str() {
                    "phone" | "cmd" => matches!(v, Value::String(s) if znaki_len(s) <= 64),
                    "x" | "y" | "index" => matches!(v, Value::Number(_)),
                    _ => false,
                };
                if ok {
                    czyste.insert(k.clone(), v.clone());
                }
            }
            if !czyste.is_empty() {
                krok.insert("args".to_owned(), Value::Object(czyste));
            }
        }
        krok
    }

    fn krok_mysli_wew(
        &self,
        st: &mut StanWewnetrzny,
        p: &Map<String, Value>,
        ts: f64,
        tekst: &str,
        trwa: bool,
    ) -> String {
        let (kid, id) = {
            let dz = st.dziennik(&jako_tekst(p.get("id")));
            dz.kid += 1;
            let kid = format!("m{}", dz.kid);
            let mut krok = Map::new();
            krok.insert("ts".to_owned(), liczba(ts));
            krok.insert("komentarz".to_owned(), Value::String(ostatnie_znaki(tekst, MYSL_MAKS)));
            krok.insert("mysl".to_owned(), Value::Bool(true));
            krok.insert("kid".to_owned(), Value::String(kid.clone()));
            if trwa {
                krok.insert("trwa".to_owned(), Value::Bool(true));
            }
            let id = dz.dodaj_krok(krok);
            if trwa {
                dz.mysl = Some(id);
            }
            (kid, id)
        };
        let krok = {
            let dz = st.dzienniki.get(&jako_tekst(p.get("id")));
            dz.and_then(|d| d.kroki.iter().rev().find(|k| id_kroku(k) == Some(id)))
                .map(czysty_krok)
                .unwrap_or_default()
        };
        let dane = mapa_z_pol(vec![
            ("faza", Value::String("start".to_owned())),
            ("krok", Value::Object(krok)),
        ]);
        self.nadaj_wew(st, p, "przebieg.narzedzie", dane);
        kid
    }

    fn zamknij_mysl_wew(&self, st: &mut StanWewnetrzny, p: &Map<String, Value>, tekst: Option<&str>) {
        let pid = jako_tekst(p.get("id"));
        let krok = {
            let dz = st.dziennik(&pid);
            let Some(id) = dz.mysl.take() else {
                return;
            };
            let ogon = std::mem::take(&mut dz.mysl_ogon);
            let mut wynik = None;
            if let Some(k) = dz.krok_mut(id) {
                k.remove("trwa");
                if !ogon.is_empty() {
                    let stary = k
                        .get("komentarz")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let nowy = ostatnie_znaki(&crate::utajnij(&format!("{stary}{ogon}")), MYSL_MAKS);
                    k.insert("komentarz".to_owned(), Value::String(nowy));
                }
                if let Some(t) = tekst {
                    k.insert("komentarz".to_owned(), Value::String(t.to_owned()));
                }
                wynik = Some(czysty_krok(k));
            }
            wynik
        };
        if let Some(krok) = krok {
            let dane = mapa_z_pol(vec![
                ("faza", Value::String("zmiana".to_owned())),
                ("krok", Value::Object(krok)),
            ]);
            self.nadaj_wew(st, p, "przebieg.narzedzie", dane);
        }
    }

    fn dopisz_kod_wew(&self, st: &mut StanWewnetrzny, p: &Map<String, Value>, kid: &str, delta: &str) {
        if delta.is_empty() {
            return;
        }
        let pid = jako_tekst(p.get("id"));
        {
            let dz = st.dziennik(&pid);
            let wpis = dz.pisane.entry(kid.to_owned()).or_default();
            wpis.push_str(delta);
            let dl = dz.pisane_dl.entry(kid.to_owned()).or_insert(0);
            *dl += znaki_len(delta);
            if *dl > KOD_NA_ZYWO_MAKS {
                let koniec = ostatnie_znaki(wpis, KOD_NA_ZYWO_MAKS);
                *wpis = koniec.clone();
                *dl = znaki_len(&koniec);
            }
        }
        let dane = mapa_z_pol(vec![
            ("kid", Value::String(kid.to_owned())),
            ("kod", Value::String(delta.to_owned())),
        ]);
        self.nadaj_wew(st, p, "przebieg.krokd", dane);
    }

    fn domknij_kod_wew(&self, st: &mut StanWewnetrzny, p: &Map<String, Value>, kid: &str) {
        let ogon = {
            let pid = jako_tekst(p.get("id"));
            let Some(dz) = st.dzienniki.get_mut(&pid) else {
                return;
            };
            dz.pisane_ogon.remove(kid).unwrap_or_default()
        };
        if !ogon.is_empty() {
            let tekst = crate::utajnij(&ogon);
            self.dopisz_kod_wew(st, p, kid, &tekst);
        }
    }

    fn ciecie_kodu(ogon: &str) -> usize {
        let chars: Vec<char> = ogon.chars().collect();
        if chars.len() <= KOD_ZAKLADKA {
            return 0;
        }
        let granica = chars.len() - KOD_ZAKLADKA;
        let mut nl = None;
        for i in (0..granica).rev() {
            if chars[i] == '\n' {
                nl = Some(i);
                break;
            }
        }
        if let Some(i) = nl {
            return i + 1;
        }
        if granica < KOD_LINIA_MAKS {
            return 0;
        }
        let mut odstep = None;
        for i in (0..granica).rev() {
            if chars[i] == ' ' || chars[i] == '\t' {
                odstep = Some(i);
                break;
            }
        }
        odstep.map_or(granica, |i| i + 1)
    }

    fn kod_na_zywo_wew(&self, st: &mut StanWewnetrzny, p: &Map<String, Value>, ev: &Value) {
        let slot = jako_tekst(ev.get("slot"));
        let nazwa = jako_tekst(ev.get("tool"));
        let pid = jako_tekst(p.get("id"));
        let kid = {
            let dz = st.dziennik(&pid);
            if let Some(kid) = dz.sloty.get(&slot).cloned() {
                kid
            } else {
                let zajete: HashSet<String> = dz.sloty.values().cloned().collect();
                let id = dz
                    .generowane
                    .get(&nazwa)
                    .and_then(|q| {
                        q.iter().copied().find(|id| {
                            dz.kroki
                                .iter()
                                .find(|k| id_kroku(k) == Some(*id))
                                .and_then(|k| k.get("kid"))
                                .and_then(Value::as_str)
                                .is_some_and(|kid| !zajete.contains(kid))
                        })
                    });
                let Some(id) = id else {
                    return;
                };
                let kid = dz
                    .kroki
                    .iter()
                    .find(|k| id_kroku(k) == Some(id))
                    .and_then(|k| k.get("kid"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                if kid.is_empty() {
                    return;
                }
                dz.sloty.insert(slot.clone(), kid.clone());
                kid
            }
        };
        let mut delta = jako_tekst(ev.get("delta"));
        if !delta.is_empty() {
            if jako_tekst(p.get("zrodlo")) != "nadzor" {
                let ogon = {
                    let dz = st.dziennik(&pid);
                    let stary = dz.pisane_ogon.get(&kid).cloned().unwrap_or_default();
                    let ogon = format!("{stary}{delta}");
                    let ciecie = Self::ciecie_kodu(&ogon);
                    let chars: Vec<char> = ogon.chars().collect();
                    let reszta: String = chars[ciecie..].iter().copied().collect();
                    dz.pisane_ogon.insert(kid.clone(), reszta);
                    if ciecie > 0 {
                        let przed: String = chars[..ciecie].iter().copied().collect();
                        crate::utajnij(&przed)
                    } else {
                        String::new()
                    }
                };
                delta = ogon;
            }
            self.dopisz_kod_wew(st, p, &kid, &delta);
        }
        let mut sciezka = jako_tekst(ev.get("path"));
        if !sciezka.is_empty() {
            sciezka = crate::utajnij(&sciezka);
        }
        if !sciezka.is_empty() {
            let zmiana = {
                let dz = st.dziennik(&pid);
                let Some(k) = dz.kroki.iter_mut().rev().find(|k| {
                    k.get("kid").and_then(Value::as_str) == Some(kid.as_str())
                }) else {
                    return;
                };
                if !k.get("generuje").is_some_and(prawdziwa)
                    || k.get("detail").is_some_and(prawdziwa)
                {
                    return;
                }
                let nazwa_k = k
                    .get("narzedzie")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let opis = hq_hq_core::tool_label(nazwa_k, &json!({"path": &sciezka}))
                    .ok()
                    .and_then(|e| {
                        e.get("detail")
                            .filter(|v| prawdziwa(v))
                            .map(hq_rozmowy::tekst_z_value)
                    })
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| sciezka.clone());
                k.insert("detail".to_owned(), Value::String(skroc(&opis, 140)));
                czysty_krok(k)
            };
            let dane = mapa_z_pol(vec![
                ("faza", Value::String("zmiana".to_owned())),
                ("krok", Value::Object(zmiana)),
            ]);
            self.nadaj_wew(st, p, "przebieg.narzedzie", dane);
        }
    }

    fn tempo_tury_wew(&self, st: &mut StanWewnetrzny, p: &Map<String, Value>, ev: &Value) {
        let pid = jako_tekst(p.get("id"));
        let lokalny = {
            let dz = st.dziennik(&pid);
            match dz.lokalny {
                Some(b) => b,
                None => {
                    let b = czy_lokalny(&self.dostawca_przebiegu(p));
                    dz.lokalny = Some(b);
                    b
                }
            }
        };
        if !lokalny {
            return;
        }
        let tokeny = jako_i64(ev.get("tokeny"));
        let tps = float_z(ev.get("tps")).unwrap_or(0.0);
        let teraz = zegar();
        let wyslij = {
            let dz = st.dziennik(&pid);
            dz.tempo_at = Some(teraz);
            let mut nowy = Map::new();
            nowy.insert("lokalny".to_owned(), Value::Bool(true));
            nowy.insert("strumien".to_owned(), Value::Bool(true));
            if tokeny > 0 {
                nowy.insert("tokeny".to_owned(), Value::Number(tokeny.into()));
            }
            if tps > 0.0 {
                nowy.insert("tps".to_owned(), liczba((tps * 10.0).round() / 10.0));
            }
            if dz.postep.as_ref() != Some(&nowy) {
                dz.postep = Some(nowy.clone());
                true
            } else {
                false
            }
        };
        if wyslij {
            let postep = st
                .dzienniki
                .get(&pid)
                .and_then(|d| d.postep.clone())
                .unwrap_or_default();
            let dane = mapa_z_pol(vec![("postep", Value::Object(postep))]);
            self.nadaj_wew(st, p, "przebieg.postep", dane);
        }
    }

    fn zdarzenie_wew(&self, st: &mut StanWewnetrzny, pid: &str, ev: &Value) -> bool {
        let typ = ev
            .get("event")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if typ == "tool.args" || typ == "run.tempo" {
            let Some(p) = self.przebieg(pid) else {
                return true;
            };
            if hq_rozmowy::STANY_KONCOWE.contains(&jako_tekst(p.get("stan")).as_str()) {
                return true;
            }
            let p = if matches!(jako_tekst(p.get("stan")).as_str(), "przyjety" | "czeka_na_ture") {
                self.do_pracy_wew(st, &p)
            } else {
                p
            };
            if typ == "tool.args" {
                self.kod_na_zywo_wew(st, &p, ev);
            } else {
                self.tempo_tury_wew(st, &p, ev);
            }
            return false;
        }
        let delta_ev = matches!(
            typ.as_str(),
            "message.delta" | "reasoning.delta" | "omp.mysl_delta" | "tool.output"
        );
        let p_wczyt = if delta_ev {
            let strumien = self.db().ok().and_then(|db| {
                db.przebieg_strumienia(db.polaczenie(), pid).ok().flatten()
            });
            match strumien {
                Some(sp) if jako_tekst(sp.get("stan")) == "pracuje" => Some(sp),
                Some(_) => self.przebieg(pid),
                None => None,
            }
        } else {
            self.przebieg(pid)
        };
        let Some(mut p) = p_wczyt else {
            return true;
        };
        if hq_rozmowy::STANY_KONCOWE.contains(&jako_tekst(p.get("stan")).as_str()) {
            return true;
        }
        let ts = ev
            .get("timestamp")
            .and_then(Value::as_f64)
            .filter(|t| *t != 0.0)
            .unwrap_or_else(zegar);
        let wyczyscic_postep = {
            let dz = st.dziennik(pid);
            dz.ostatnie_at = Some(ts);
            dz.ostatnie = Some(typ.clone());
            let mut z = Map::new();
            z.insert("event".to_owned(), Value::String(typ.clone()));
            z.insert("ts".to_owned(), liczba(ts));
            if let Some(tool) = ev.get("tool").filter(|v| prawdziwa(v)) {
                z.insert("tool".to_owned(), tool.clone());
            }
            dz.zdarzenia.push_back(z);
            if dz.zdarzenia.len() > 500 {
                dz.zdarzenia.pop_front();
            }
            let ma_postep = dz
                .postep
                .as_ref()
                .is_some_and(|m| !m.get("strumien").is_some_and(prawdziwa));
            if ma_postep {
                dz.postep = None;
            }
            ma_postep
        };
        if wyczyscic_postep {
            let dane = mapa_z_pol(vec![
                ("ostatnie_at", liczba(ts)),
                ("postep", Value::Null),
            ]);
            self.nadaj_wew(st, &p, "przebieg.postep", dane);
        }
        if typ == "message.delta" {
            p = self.do_pracy_wew(st, &p);
            let surowy = jako_tekst(ev.get("delta"));
            if !surowy.is_empty()
                && st.dzienniki.get(pid).and_then(|d| d.mysl).is_some()
            {
                self.zamknij_mysl_wew(st, &p, None);
            }
            let mut tekst = surowy;
            {
                let dz = st.dziennik(pid);
                if dz.po_narzedziu && !tekst.is_empty() {
                    if !dz.tekst.is_empty() && !dz.tekst.ends_with("\n\n") {
                        let dod = if dz.tekst.ends_with('\n') { "\n" } else { "\n\n" };
                        tekst = format!("{dod}{tekst}");
                    }
                    dz.po_narzedziu = false;
                }
                dz.dopisz(&tekst);
            }
            self.zaplanuj_delte_wew(st, pid);
        } else if typ == "message.interim" {
            let already = ev.get("already_streamed").is_some_and(prawdziwa);
            let tekst = jako_tekst(ev.get("text"));
            if !already {
                p = self.do_pracy_wew(st, &p);
                let dane = mapa_z_pol(vec![
                    ("tekst", Value::String(tekst.clone())),
                    ("typ", Value::String("interim".to_owned())),
                ]);
                self.nadaj_wew(st, &p, "przebieg.komentarz", dane);
            }
            {
                let dz = st.dziennik(pid);
                let t = tekst.trim();
                if !t.is_empty() {
                    dz.komentarz = t.to_owned();
                }
                if already && !dz.komentarz.is_empty() && dz.tekst.trim_end().ends_with(&dz.komentarz) {
                    dz.od_znaku = znaki_len(&dz.tekst);
                }
            }
        } else if typ == "reasoning.delta" {
            p = self.do_pracy_wew(st, &p);
            let surowy = if jako_tekst(p.get("zrodlo")) != "nadzor" {
                jako_tekst(ev.get("delta"))
            } else {
                String::new()
            };
            if !surowy.is_empty() {
                let ma_mysl = st.dzienniki.get(pid).and_then(|d| d.mysl).is_some();
                if !ma_mysl {
                    st.dziennik(pid).mysl_ogon.clear();
                    self.krok_mysli_wew(st, &p, ts, "", true);
                }
                let (kid, tekst) = {
                    let dz = st.dziennik(pid);
                    let ogon = format!("{}{}", dz.mysl_ogon, surowy);
                    let chars: Vec<char> = ogon.chars().collect();
                    let granica = chars.len().saturating_sub(MYSL_ZAKLADKA);
                    let mut ciecie = 0usize;
                    if granica > 0 {
                        let mut max = 0usize;
                        for i in 0..granica {
                            if chars[i] == ' ' || chars[i] == '\n' {
                                max = i + 1;
                            }
                        }
                        ciecie = max;
                        if granica.saturating_sub(ciecie) > MYSL_MAKS {
                            ciecie = granica;
                        }
                    }
                    let reszta: String = chars[ciecie..].iter().copied().collect();
                    dz.mysl_ogon = reszta;
                    let tekst = if ciecie > 0 {
                        crate::utajnij(&chars[..ciecie].iter().copied().collect::<String>())
                    } else {
                        String::new()
                    };
                    let mut kid = String::new();
                    if let Some(id) = dz.mysl {
                        if let Some(k) = dz.krok_mut(id) {
                            kid = k.get("kid").and_then(Value::as_str).unwrap_or("").to_owned();
                            if !tekst.is_empty() {
                                let stary = k
                                    .get("komentarz")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_owned();
                                k.insert(
                                    "komentarz".to_owned(),
                                    Value::String(ostatnie_znaki(&format!("{stary}{tekst}"), MYSL_MAKS)),
                                );
                            }
                        }
                    }
                    (kid, tekst)
                };
                if !tekst.is_empty() && !kid.is_empty() {
                    let dane = mapa_z_pol(vec![
                        ("kid", Value::String(kid)),
                        ("tekst", Value::String(ostatnie_znaki(&tekst, MYSL_MAKS))),
                    ]);
                    self.nadaj_wew(st, &p, "przebieg.krokd", dane);
                }
            }
        } else if typ == "reasoning.available" {
            let _ = self.do_pracy_wew(st, &p);
        } else if typ == "tool.generating" {
            p = self.do_pracy_wew(st, &p);
            self.zamknij_mysl_wew(st, &p, None);
            let nazwa = ev
                .get("tool")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_else(|| "?".to_owned());
            let (kid, id, krok_ts) = {
                let dz = st.dziennik(pid);
                dz.po_narzedziu = true;
                let fragment = od_znakow(&dz.tekst, dz.od_znaku).trim().to_owned();
                if !fragment.is_empty() {
                    dz.komentarz = fragment;
                }
                dz.od_znaku = znaki_len(&dz.tekst);
                dz.kid += 1;
                let kid = format!("t{}", dz.kid);
                let mut krok = self.krok_z_ev(ev);
                let krok_ts = krok.get("ts").cloned().unwrap_or(Value::Null);
                krok.insert("kid".to_owned(), Value::String(kid.clone()));
                krok.insert("generuje".to_owned(), Value::Bool(true));
                let id = dz.dodaj_krok(krok);
                dz.generowane.entry(nazwa.clone()).or_default().push_back(id);
                (kid, id, krok_ts)
            };
            let krok = st
                .dzienniki
                .get(pid)
                .and_then(|d| d.kroki.iter().rev().find(|k| id_kroku(k) == Some(id)))
                .map(czysty_krok)
                .unwrap_or_default();
            let mut dane = mapa_z_pol(vec![
                ("faza", Value::String("start".to_owned())),
                ("krok", Value::Object(krok)),
            ]);
            let (dl_tekstu, granica_od) = {
                let dz = st.dzienniki.get(pid);
                (
                    dz.map(|d| dl16(&d.tekst) as i64).unwrap_or(0),
                    dz.map(|d| d.granica_od).unwrap_or(0),
                )
            };
            if dl_tekstu > granica_od {
                let ts_g = jako_f64(Some(&krok_ts)).unwrap_or(0.0);
                let granica = Value::Array(vec![Value::Number(dl_tekstu.into()), krok_ts]);
                dane.insert("granica".to_owned(), granica);
                if let Some(dz) = st.dzienniki.get_mut(pid) {
                    dz.granica_od = dl_tekstu;
                    dz.granice.push((dl_tekstu, ts_g));
                    if dz.granice.len() > GRANICE_MAKS {
                        let nadmiar = dz.granice.len() - GRANICE_MAKS;
                        dz.granice.drain(..nadmiar);
                    }
                }
            }
            let _ = kid;
            self.nadaj_wew(st, &p, "przebieg.narzedzie", dane);
        } else if typ == "tool.started" {
            p = self.do_pracy_wew(st, &p);
            self.zamknij_mysl_wew(st, &p, None);
            let nazwa = ev
                .get("tool")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_else(|| "?".to_owned());
            {
                let dz = st.dziennik(pid);
                dz.po_narzedziu = true;
                let fragment = od_znakow(&dz.tekst, dz.od_znaku).trim().to_owned();
                if !fragment.is_empty() {
                    dz.komentarz = fragment;
                }
                dz.od_znaku = znaki_len(&dz.tekst);
            }
            let istniejacy = {
                let dz = st.dziennik(pid);
                dz.generowane.get_mut(&nazwa).and_then(|q| q.pop_front())
            };
            let nowy = self.krok_z_ev(ev);
            if let Some(id) = istniejacy {
                let (kid, ts0) = {
                    let dz = st.dzienniki.get(pid);
                    let k = dz
                        .and_then(|d| d.kroki.iter().rev().find(|k| id_kroku(k) == Some(id)));
                    (
                        k.and_then(|k| k.get("kid")).and_then(Value::as_str).unwrap_or("").to_owned(),
                        k.and_then(|k| k.get("ts")).cloned().unwrap_or(Value::Null),
                    )
                };
                self.domknij_kod_wew(st, &p, &kid);
                let krok = {
                    let dz = st.dziennik(pid);
                    let Some(idx) = dz.kroki.iter().position(|k| id_kroku(k) == Some(id)) else {
                        return false;
                    };
                    let mut nowy_krok = Map::new();
                    for (k, v) in &nowy {
                        nowy_krok.insert(k.clone(), v.clone());
                    }
                    nowy_krok.insert("kid".to_owned(), Value::String(kid));
                    nowy_krok.insert("ts".to_owned(), ts0);
                    nowy_krok.insert("__id".to_owned(), Value::Number(id.into()));
                    let czysty = czysty_krok(&nowy_krok);
                    if let Some(slot) = dz.kroki.get_mut(idx) {
                        *slot = nowy_krok;
                    }
                    dz.otwarte.entry(nazwa.clone()).or_default().push_back(id);
                    czysty
                };
                let dane = mapa_z_pol(vec![
                    ("faza", Value::String("zmiana".to_owned())),
                    ("krok", Value::Object(krok)),
                ]);
                self.nadaj_wew(st, &p, "przebieg.narzedzie", dane);
            } else {
                let id = {
                    let dz = st.dziennik(pid);
                    let id = dz.dodaj_krok(nowy);
                    dz.otwarte.entry(nazwa.clone()).or_default().push_back(id);
                    id
                };
                let krok = st
                    .dzienniki
                    .get(pid)
                    .and_then(|d| d.kroki.iter().rev().find(|k| id_kroku(k) == Some(id)))
                    .map(czysty_krok)
                    .unwrap_or_default();
                let krok_ts = krok.get("ts").cloned().unwrap_or(Value::Null);
                let mut dane = mapa_z_pol(vec![
                    ("faza", Value::String("start".to_owned())),
                    ("krok", Value::Object(krok)),
                ]);
                let (dl_tekstu, granica_od) = {
                    let dz = st.dzienniki.get(pid);
                    (
                        dz.map(|d| dl16(&d.tekst) as i64).unwrap_or(0),
                        dz.map(|d| d.granica_od).unwrap_or(0),
                    )
                };
                if dl_tekstu > granica_od {
                    let ts_g = jako_f64(Some(&krok_ts)).unwrap_or(0.0);
                    let granica = Value::Array(vec![Value::Number(dl_tekstu.into()), krok_ts]);
                    dane.insert("granica".to_owned(), granica);
                    if let Some(dz) = st.dzienniki.get_mut(pid) {
                        dz.granica_od = dl_tekstu;
                        dz.granice.push((dl_tekstu, ts_g));
                        if dz.granice.len() > GRANICE_MAKS {
                            let nadmiar = dz.granice.len() - GRANICE_MAKS;
                            dz.granice.drain(..nadmiar);
                        }
                    }
                }
                self.nadaj_wew(st, &p, "przebieg.narzedzie", dane);
            }
        } else if typ == "tool.completed" {
            p = self.do_pracy_wew(st, &p);
            let nazwa = ev
                .get("tool")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_else(|| "?".to_owned());
            let id = {
                let dz = st.dziennik(pid);
                if let Some(id) = dz.otwarte.get_mut(&nazwa).and_then(|q| q.pop_front()) {
                    id
                } else {
                    let krok = self.krok_z_ev(ev);
                    dz.dodaj_krok(krok)
                }
            };
            let krok = {
                let dz = st.dziennik(pid);
                let Some(k) = dz.krok_mut(id) else {
                    return false;
                };
                let czas = match ev.get("duration") {
                    None | Some(Value::Null) => Some(0i64),
                    Some(Value::String(s)) if s.trim().is_empty() => Some(0i64),
                    Some(v) => float_z(Some(v)).map(|d| (d * 1000.0).round() as i64),
                };
                k.insert(
                    "czas_ms".to_owned(),
                    czas.map(|c| Value::Number(c.into())).unwrap_or(Value::Null),
                );
                k.insert("blad".to_owned(), Value::Bool(ev.get("error").is_some_and(prawdziwa)));
                if ev.get("preview").is_some_and(prawdziwa) {
                    let pv = hq_rozmowy::tekst_z_value(ev.get("preview").unwrap_or(&Value::Null));
                    k.insert("podglad".to_owned(), Value::String(skroc(&pv, PODGLAD_MAKS)));
                }
                czysty_krok(k)
            };
            let dane = mapa_z_pol(vec![
                ("faza", Value::String("koniec".to_owned())),
                ("krok", Value::Object(krok)),
            ]);
            self.nadaj_wew(st, &p, "przebieg.narzedzie", dane);
        } else if typ == "tool.output" {
            let r = jako_tekst(ev.get("ref"));
            let krok = {
                let dz = st.dziennik(pid);
                let Some(k) = dz.kroki.iter_mut().rev().find(|k| {
                    k.get("ref").and_then(Value::as_str) == Some(r.as_str())
                        && k.get("czas_ms").is_none_or(Value::is_null)
                }) else {
                    return false;
                };
                let pv = hq_rozmowy::tekst_z_value(ev.get("preview").unwrap_or(&Value::Null));
                k.insert("podglad".to_owned(), Value::String(ostatnie_znaki(&pv, PODGLAD_MAKS)));
                czysty_krok(k)
            };
            let dane = mapa_z_pol(vec![
                ("faza", Value::String("wyjscie".to_owned())),
                ("krok", Value::Object(krok)),
            ]);
            self.nadaj_wew(st, &p, "przebieg.narzedzie", dane);
        } else if typ == "omp.mysl_delta" {
            p = self.do_pracy_wew(st, &p);
            let od = float_z(ev.get("od"))
                .or_else(|| float_z(ev.get("timestamp")))
                .unwrap_or_else(zegar);
            let zgodny = {
                let dz = st.dzienniki.get(pid);
                match dz.and_then(|d| d.mysl) {
                    Some(id) => dz
                        .and_then(|d| d.kroki.iter().rev().find(|k| id_kroku(k) == Some(id)))
                        .and_then(|k| k.get("ts"))
                        .and_then(Value::as_f64)
                        .is_some_and(|ts| (ts - od).abs() < 1e-9),
                    None => false,
                }
            };
            if !zgodny {
                self.zamknij_mysl_wew(st, &p, None);
                self.krok_mysli_wew(st, &p, od, "", true);
            }
            let tekst = jako_tekst(ev.get("text"));
            let kid = {
                let dz = st.dziennik(pid);
                let Some(id) = dz.mysl else {
                    return false;
                };
                let mut kid = String::new();
                if let Some(k) = dz.krok_mut(id) {
                    kid = k.get("kid").and_then(Value::as_str).unwrap_or("").to_owned();
                    let stary = k
                        .get("komentarz")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    k.insert(
                        "komentarz".to_owned(),
                        Value::String(ostatnie_znaki(&format!("{stary}{tekst}"), MYSL_MAKS)),
                    );
                }
                kid
            };
            if !kid.is_empty() {
                let dane = mapa_z_pol(vec![
                    ("kid", Value::String(kid)),
                    ("tekst", Value::String(tekst)),
                ]);
                self.nadaj_wew(st, &p, "przebieg.krokd", dane);
            }
        } else if typ == "omp.mysl" {
            p = self.do_pracy_wew(st, &p);
            let tekst = ostatnie_znaki(&jako_tekst(ev.get("text")), MYSL_MAKS);
            let od = float_z(ev.get("od"));
            let zgodny = {
                let dz = st.dzienniki.get(pid);
                match (dz.and_then(|d| d.mysl), od) {
                    (Some(id), Some(od)) => dz
                        .and_then(|d| d.kroki.iter().rev().find(|k| id_kroku(k) == Some(id)))
                        .and_then(|k| k.get("ts"))
                        .and_then(Value::as_f64)
                        .is_some_and(|ts| (ts - od).abs() < 1e-9),
                    (Some(_), None) => true,
                    _ => false,
                }
            };
            if zgodny && st.dzienniki.get(pid).and_then(|d| d.mysl).is_some() {
                self.zamknij_mysl_wew(st, &p, Some(tekst.as_str()));
            } else if !tekst.is_empty() {
                let ts = od
                    .or_else(|| float_z(ev.get("timestamp")))
                    .unwrap_or_else(zegar);
                self.krok_mysli_wew(st, &p, ts, &tekst, false);
            }
        } else if typ.starts_with("subagent.") {
            let opis = ["goal", "summary", "preview", "text"]
                .iter()
                .find_map(|k| ev.get(*k).filter(|v| prawdziwa(v)).map(hq_rozmowy::tekst_z_value))
                .unwrap_or_default();
            let faza = typ.split_once('.').map(|(_, b)| b).unwrap_or("");
            let dane = mapa_z_pol(vec![
                ("faza", Value::String(faza.to_owned())),
                ("opis", Value::String(skroc(&opis, 300))),
            ]);
            self.nadaj_wew(st, &p, "przebieg.podagent", dane);
        } else if typ == "approval.request" {
            let komentarz = st
                .dzienniki
                .get(pid)
                .map(|d| d.komentarz.clone())
                .unwrap_or_default();
            let _ = self.prosba_o_zgode_wew(st, &p, ev, &komentarz);
        } else if typ == "approval.responded" {
            let rid = jako_tekst(ev.get("request_id"));
            let biezacy_rid = p
                .get("zgoda")
                .and_then(Value::as_object)
                .and_then(|z| z.get("request_id"))
                .map(|v| hq_rozmowy::tekst_z_value(v))
                .unwrap_or_default();
            if jako_tekst(p.get("stan")) == "czeka_na_zgode"
                && (rid.is_empty() || rid == biezacy_rid)
            {
                let pola = mapa_z_pol(vec![("zgoda", Value::Null)]);
                let _ = self.przejdz_wew(st, &p, "pracuje", None, false, pola);
            }
        } else if typ == "run.petla" {
            p = self.do_pracy_wew(st, &p);
            self.zamknij_mysl_wew(st, &p, None);
            let (kid, id) = {
                let dz = st.dziennik(pid);
                dz.kid += 1;
                let kid = format!("t{}", dz.kid);
                let probka = jako_tekst(ev.get("probka"));
                let mut krok = Map::new();
                krok.insert("ts".to_owned(), liczba(dz.ostatnie_at.unwrap_or(ts)));
                krok.insert("narzedzie".to_owned(), Value::String("petla".to_owned()));
                krok.insert("verb".to_owned(), Value::String("przerwał".to_owned()));
                krok.insert("verb_en".to_owned(), Value::String("stopped".to_owned()));
                krok.insert("detail".to_owned(), Value::String("pętlę powtórzeń modelu".to_owned()));
                krok.insert("czas_ms".to_owned(), Value::Number(0.into()));
                krok.insert("blad".to_owned(), Value::Bool(true));
                krok.insert("kid".to_owned(), Value::String(kid.clone()));
                krok.insert(
                    "podglad".to_owned(),
                    Value::String(ostatnie_znaki(&crate::utajnij(&probka), PODGLAD_MAKS)),
                );
                let id = dz.dodaj_krok(krok);
                (kid, id)
            };
            let _ = kid;
            let krok = st
                .dzienniki
                .get(pid)
                .and_then(|d| d.kroki.iter().rev().find(|k| id_kroku(k) == Some(id)))
                .map(czysty_krok)
                .unwrap_or_default();
            let dane = mapa_z_pol(vec![
                ("faza", Value::String("start".to_owned())),
                ("krok", Value::Object(krok)),
            ]);
            self.nadaj_wew(st, &p, "przebieg.narzedzie", dane);
        } else if typ == "run.steered" {
            let dane = mapa_z_pol(vec![
                ("tekst", Value::String(String::new())),
                ("typ", Value::String("dopisano".to_owned())),
                (
                    "przyjete",
                    Value::Bool(match ev.get("accepted") {
                        Some(v) => prawdziwa(v),
                        None => true,
                    }),
                ),
            ]);
            self.nadaj_wew(st, &p, "przebieg.komentarz", dane);
        } else if typ == "error" {
            let msg = ev
                .get("message")
                .filter(|v| prawdziwa(v))
                .or_else(|| ev.get("error").filter(|v| prawdziwa(v)))
                .cloned()
                .unwrap_or(Value::String(String::new()));
            let st_map = Value::Object(mapa_z_pol(vec![
                ("status", Value::String("failed".to_owned())),
                ("error", msg),
            ]));
            self.koniec_ze_statusu_wew(st, Some(&p), &st_map);
            return true;
        } else if let Some(status) = typ.strip_prefix("run.") {
            if BRAMA_KONCOWE.contains(&status) {
                let mut st_map = match ev.clone() {
                    Value::Object(m) => m,
                    _ => Map::new(),
                };
                st_map.insert("status".to_owned(), Value::String(status.to_owned()));
                self.koniec_ze_statusu_wew(st, Some(&p), &Value::Object(st_map));
                return true;
            }
        }
        self.zapisz_goraca_wew(st, pid);
        false
    }

    pub(crate) fn zdarzenie(&self, pid: &str, ev: &Value) -> bool {
        let mut st = self.stan_lock();
        self.zdarzenie_wew(&mut st, pid, ev)
    }

    fn prosba_o_zgode_wew(
        &self,
        st: &mut StanWewnetrzny,
        p: &Map<String, Value>,
        ev: &Value,
        komentarz: &str,
    ) -> Map<String, Value> {
        let rid = jako_tekst(ev.get("request_id"));
        if !rid.is_empty() && st.wygasle.contains_key(&rid) {
            return (*p).clone();
        }
        let od = float_z(ev.get("timestamp")).filter(|v| *v != 0.0).unwrap_or_else(zegar);
        let wybory: Vec<Value> = match ev.get("choices") {
            Some(Value::Array(a)) if !a.is_empty() => a
                .iter()
                .map(|v| Value::String(hq_rozmowy::tekst_z_value(v)))
                .collect(),
            _ => vec![
                Value::String("once".to_owned()),
                Value::String("deny".to_owned()),
            ],
        };
        let agent = jako_tekst(p.get("agent"));
        let wygasa_at = od + self.czas_zgody(&agent);
        let opis = skroc(&crate::utajnij(&jako_tekst(ev.get("description"))), 500);
        let polecenie = skroc(&crate::utajnij(&jako_tekst(ev.get("command"))), 2000);
        let co = crate::utajnij(&zdanie_zgody(komentarz));
        let mut zgoda = Map::new();
        zgoda.insert("request_id".to_owned(), Value::String(rid));
        zgoda.insert("od".to_owned(), liczba(od));
        zgoda.insert("wygasa_at".to_owned(), liczba(wygasa_at));
        zgoda.insert("wygasla".to_owned(), Value::Bool(false));
        zgoda.insert("ryzyko".to_owned(), Value::String(ryzyko(ev).to_owned()));
        zgoda.insert("opis".to_owned(), Value::String(opis));
        zgoda.insert("polecenie".to_owned(), Value::String(polecenie));
        zgoda.insert("wybory".to_owned(), Value::Array(wybory));
        zgoda.insert("co".to_owned(), Value::String(co));
        zgoda.insert(
            "klucz_wzorca".to_owned(),
            Value::String(jako_tekst(ev.get("pattern_key"))),
        );
        let stan = jako_tekst(p.get("stan"));
        if matches!(
            stan.as_str(),
            "przyjety" | "czeka_na_ture" | "pracuje" | "czeka_na_zgode"
        ) {
            let pola = mapa_z_pol(vec![("zgoda", Value::Object(zgoda.clone()))]);
            let p = self.przejdz_wew(st, p, "czeka_na_zgode", None, false, pola);
            let dane = mapa_z_pol(vec![("zgoda", Value::Object(zgoda))]);
            self.nadaj_wew(st, &p, "przebieg.zgoda", dane);
            return p;
        }
        (*p).clone()
    }

    fn wygas_wew(&self, st: &mut StanWewnetrzny, p: &Map<String, Value>) -> Map<String, Value> {
        let mut z = p
            .get("zgoda")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let rid = jako_tekst(z.get("request_id"));
        if !rid.is_empty() && st.odpowiedziane.contains(&rid) {
            return (*p).clone();
        }
        if !rid.is_empty() {
            st.wygasle.insert(rid, zegar());
        }
        z.insert("wygasla".to_owned(), Value::Bool(true));
        let p2 = if jako_tekst(p.get("stan")) == "czeka_na_zgode" {
            let pola = mapa_z_pol(vec![("zgoda", Value::Object(z.clone()))]);
            self.przejdz_wew(st, p, "pracuje", None, false, pola)
        } else {
            let pola = mapa_z_pol(vec![("zgoda", Value::Object(z.clone()))]);
            self.zmien_wew(st, p, pola)
        };
        let dane = mapa_z_pol(vec![("zgoda", Value::Object(z))]);
        self.nadaj_wew(st, &p2, "przebieg.zgoda", dane);
        self.loguj(&format!("jarvo-hq: przebieg {}: czas na zgodę minął", jako_tekst(p2.get("id"))));
        p2
    }

    fn czas_zgody(&self, agent: &str) -> f64 {
        let sciezka = if agent.is_empty() || agent == "default" {
            self.wewn.home.join("config.yaml")
        } else {
            self.wewn.home.join("profiles").join(agent).join("config.yaml")
        };
        let Ok(tekst) = std::fs::read_to_string(&sciezka) else {
            return ZGODA_DOMYSLNIE_S;
        };
        let mut w_bloku = false;
        let mut indent_bloku = 0usize;
        for linia in tekst.lines() {
            let bez = linia.trim_start();
            let wciecie = linia.len() - bez.len();
            if !w_bloku {
                if bez.starts_with("approvals:") {
                    w_bloku = true;
                    indent_bloku = wciecie;
                }
                continue;
            }
            if !bez.is_empty() && wciecie <= indent_bloku {
                break;
            }
            if let Some(reszta) = bez.strip_prefix("timeout:") {
                if let Ok(v) = reszta.trim().parse::<f64>() {
                    return v;
                }
            }
        }
        ZGODA_DOMYSLNIE_S
    }

    fn dostawca_profilu(&self, agent: &str) -> String {
        let sciezka = if agent.is_empty() || agent == "default" {
            self.wewn.home.join("config.yaml")
        } else {
            self.wewn.home.join("profiles").join(agent).join("config.yaml")
        };
        let Ok(tekst) = std::fs::read_to_string(&sciezka) else {
            return String::new();
        };
        let mut w_modelu = false;
        let mut indent = 0usize;
        for linia in tekst.lines() {
            let bez = linia.trim_start();
            let wciecie = linia.len() - bez.len();
            if !w_modelu {
                if bez.starts_with("model:") {
                    w_modelu = true;
                    indent = wciecie;
                }
                continue;
            }
            if !bez.is_empty() && wciecie <= indent {
                break;
            }
            if let Some(reszta) = bez.strip_prefix("provider:") {
                return reszta
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'')
                    .to_lowercase();
            }
        }
        String::new()
    }

    fn dostawca_przebiegu(&self, p: &Map<String, Value>) -> String {
        let z_payload = payload_get(p, "model")
            .and_then(Value::as_object)
            .and_then(|m| m.get("provider"))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        if !z_payload.is_empty() {
            return z_payload;
        }
        let agent = jako_tekst(p.get("agent"));
        if agent.is_empty() {
            String::new()
        } else {
            self.dostawca_profilu(&agent)
        }
    }

    fn model_przebiegu(&self, p: &Map<String, Value>) -> String {
        payload_get(p, "model")
            .and_then(Value::as_object)
            .and_then(|m| m.get("model"))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default()
    }

    fn lokalny_kontekst(&self, p: &Map<String, Value>) -> (String, String) {
        (self.model_przebiegu(p), String::new())
    }

    fn liczy_aktywnosc(&self, p: &Map<String, Value>) -> bool {
        if tura_tla(p).is_empty() {
            return true;
        }
        let Ok(db) = self.db() else {
            return true;
        };
        let wid = jako_tekst(p.get("watek_id"));
        let agent = jako_tekst(p.get("agent"));
        let od = jako_f64(p.get("przyjety_at"))
            .filter(|v| *v != 0.0)
            .or_else(|| jako_f64(p.get("utworzony_at")))
            .unwrap_or(0.0);
        let lista = db
            .przebiegi_gdzie(
                db.polaczenie(),
                "watek_id = ? AND agent = ? AND stan = 'wlaczony' AND zakonczony_at >= ?",
                &[
                    hq_rozmowy::Wartosc::Text(wid),
                    hq_rozmowy::Wartosc::Text(agent),
                    hq_rozmowy::Wartosc::Real(od),
                ],
            )
            .unwrap_or_default();
        !lista.is_empty()
    }

    fn aktywnosc_po_wew(
        &self,
        st: &mut StanWewnetrzny,
        p: &Map<String, Value>,
        stan: &str,
        dz_tekst: Option<&str>,
    ) {
        let nazwy = self.nazwy_agentow();
        let agent = jako_tekst(p.get("agent"));
        let nazwa = nazwy.get(&agent).cloned().unwrap_or_else(|| agent.clone());
        let tekst = match stan {
            "gotowe" => {
                let t = TAGI_PODGLADU_RE.replace_all(dz_tekst.unwrap_or(""), "");
                let t = t.trim();
                if t.is_empty() { "gotowe".to_owned() } else { t.to_owned() }
            }
            "blad" => format!(
                "błąd: {}",
                p.get("blad")
                    .and_then(Value::as_object)
                    .and_then(|b| b.get("komunikat"))
                    .map(hq_rozmowy::tekst_z_value)
                    .unwrap_or_default()
            ),
            "zatrzymane" => "zatrzymane".to_owned(),
            _ => "praca przerwana".to_owned(),
        };
        let wid = jako_tekst(p.get("watek_id"));
        let otwarty = self.wewn.hub.subskrybowane_watki().contains(&wid);
        let Ok(db) = self.db() else {
            return;
        };
        let podglad = format!("{nazwa}: {tekst}");
        let status = if stan == "blad" {
            Some("blad".to_owned())
        } else {
            None
        };
        let w = z_k(|k| {
            db.aktywnosc(
                k,
                &wid,
                zegar(),
                Some(podglad),
                if otwarty { 0 } else { 1 },
                status,
                Some(agent),
            )
        })
        .ok()
        .flatten();
        self.status_watku(&wid);
        let w = self
            .db()
            .ok()
            .and_then(|db| db.watek(db.polaczenie(), &wid).ok().flatten())
            .or(w);
        if let Some(w) = w {
            let dane = mapa_z_pol(vec![("watek", Value::Object(krotki_watku(&w)))]);
            self.wewn.hub.nadaj("watek.zmiana", Value::Object(dane), None);
        }
        let _ = st;
    }

    fn koniec_wew(
        &self,
        st: &mut StanWewnetrzny,
        p: Option<&Map<String, Value>>,
        stan: &str,
        blad: Option<Value>,
        pending: Pending,
        uzycie: Option<Value>,
    ) -> Option<Map<String, Value>> {
        let p = p?;
        let pid = jako_tekst(p.get("id"));
        let dz_bylo = st.dzienniki.contains_key(&pid);
        self.flush_delta_wew(st, &pid, None);
        let ma_mysl = st.dzienniki.get(&pid).is_some_and(|d| d.mysl.is_some());
        if ma_mysl {
            self.zamknij_mysl_wew(st, p, None);
        }
        let kroki_do_pola = match st.dzienniki.get_mut(&pid) {
            Some(dz) => {
                for k in dz.kroki.iter_mut() {
                    k.remove("generuje");
                }
                dz.generowane.clear();
                dz.postep = None;
                if dz.kroki.is_empty() {
                    None
                } else {
                    Some(dz.kroki_czyste())
                }
            }
            None => None,
        };
        let mut pola = Map::new();
        if let Some(kroki) = kroki_do_pola {
            pola.insert("kroki".to_owned(), Value::Array(kroki));
        }
        if let Some(u) = uzycie.filter(prawdziwa) {
            pola.insert("uzycie".to_owned(), u);
        }
        if let Some(b) = blad.clone().filter(prawdziwa) {
            pola.insert("blad".to_owned(), b);
        }
        let p2 = self.przebieg(&pid).unwrap_or_else(|| (*p).clone());
        if let Some(z) = p2.get("zgoda").and_then(Value::as_object) {
            if !z.is_empty() && !z.get("wygasla").is_some_and(prawdziwa) {
                pola.insert("zgoda".to_owned(), Value::Null);
            }
        }
        let zatrzymywany =
            jako_tekst(p2.get("stan")) == "zatrzymywanie" || jako_prawda(p2.get("stop_lokalny"));
        let p2 = self.przejdz_wew(st, &p2, stan, None, false, pola);
        if jako_tekst(p2.get("stan")) != stan {
            return Some(p2);
        }
        if let Some(dz) = st.dzienniki.get_mut(&pid) {
            dz.koniec_at = Some(zegar());
        }
        st.odpytywane.remove(&pid);
        st.konflikty.remove(&pid);
        st.brak_404.remove(&pid);
        st.pierwszy_blad.remove(&pid);
        st.pierwszy_429.remove(&pid);
        st.stop_proby.remove(&pid);
        st.sonda_stanu.remove(&pid);
        st.stop_ponowiony.remove(&pid);
        st.steer_wyslany.remove(&pid);
        st.auto_proby.remove(&pid);
        st.dopisany_widziane.remove(&pid);
        st.omp_stop_at.remove(&pid);
        st.omp_wyslane.remove(&pid);
        self.dopisane_po_wew(st, &p2, stan, pending);
        let dz_tekst = if dz_bylo {
            st.dzienniki.get(&pid).map(|d| d.tekst.clone())
        } else {
            None
        };
        let czat = jako_prawda(payload_get(&p2, "czat"));
        if stan == "gotowe" && dz_tekst.is_some() && !zatrzymywany && !czat {
            let tekst_konca = dz_tekst.as_deref().unwrap_or("");
            let zrobione = self.dokoncz_zapowiedz_wew(st, &p2, tekst_konca);
            if !zrobione {
                let _ = self.dokoncz_liste_wew(st, &p2, tekst_konca);
            }
        }
        if jako_tekst(p2.get("zrodlo")) != "nadzor"
            && !matches!(stan, "anulowane" | "wlaczony")
            && self.liczy_aktywnosc(&p2)
        {
            self.aktywnosc_po_wew(st, &p2, stan, dz_tekst.as_deref());
        }
        self.obudz();
        Some(p2)
    }

    fn koniec(
        &self,
        p: Option<&Map<String, Value>>,
        stan: &str,
        blad: Option<Value>,
        pending: Pending,
        uzycie: Option<Value>,
    ) -> Option<Map<String, Value>> {
        let mut st = self.stan_lock();
        self.koniec_wew(&mut st, p, stan, blad, pending, uzycie)
    }

    fn koniec_ze_statusu_wew(
        &self,
        st: &mut StanWewnetrzny,
        p: Option<&Map<String, Value>>,
        status_map: &Value,
    ) -> Option<Map<String, Value>> {
        let p0 = p?;
        let pid = jako_tekst(p0.get("id"));
        let p = self.przebieg(&pid).unwrap_or_else(|| (*p0).clone());
        if hq_rozmowy::STANY_KONCOWE.contains(&jako_tekst(p.get("stan")).as_str()) {
            return None;
        }
        let status = st_txt(status_map, "status");
        let mut stan = "";
        let mut blad: Option<Value> = None;
        let powod_v = status_map
            .get("turn_exit_reason")
            .cloned()
            .filter(|v| !v.is_null());
        let powod_str = powod_v
            .as_ref()
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default();
        let powod_opt = powod_v
            .as_ref()
            .filter(|v| !v.is_null())
            .map(hq_rozmowy::tekst_z_value);
        if status == "completed" {
            stan = "gotowe";
        } else if status == "failed" {
            stan = "blad";
            let surowy = skroc(&crate::utajnij(&st_txt(status_map, "error")), 300);
            let dostawca = self.dostawca_przebiegu(&p);
            let (model, adres) = self.lokalny_kontekst(&p);
            let b_auth = blad_za_duzej_rozmowy(&surowy, Some(powod_str.as_str())).or_else(|| {
                blad_uwierzytelnienia(
                    &surowy,
                    Some(powod_str.as_str()),
                    &dostawca,
                    &model,
                    &adres,
                )
            });
            let klucz = if let Some(i) = powod_str.find('(') {
                let po = &powod_str[i..];
                match po.find('\n') {
                    Some(n) => format!("{}{}", &powod_str[..i], &po[n..]),
                    None => powod_str[..i].to_owned(),
                }
            } else {
                powod_str.clone()
            };
            let (kroki, dz_tekst) = st
                .dzienniki
                .get(&pid)
                .map(|d| (d.liczba_krokow, d.tekst.clone()))
                .unwrap_or((0, String::new()));
            let output_pusty = st_txt(status_map, "output").trim().is_empty();
            let bez_odp = ["max_iterations", "max_iterations_reached", "iteration_budget", "iteration_budget_exhausted"]
                .contains(&klucz.as_str());
            let zrodlo = jako_tekst(p.get("zrodlo"));
            let budzenie = czy_budzenie(&p);
            if let Some(b) = b_auth {
                blad = Some(b);
            } else if bez_odp
                && kroki > 0
                && dz_tekst.trim().is_empty()
                && output_pusty
                && zrodlo == "wlasciciel"
                && !budzenie
            {
                let mut b = bez_odpowiedzi(kroki, powod_opt.as_deref());
                if let Value::Object(m) = &mut b {
                    m.insert(
                        "komunikat".to_owned(),
                        Value::String(format!(
                            "{}. Brak odpowiedzi po {kroki} krokach.",
                            przyczyna(Some(klucz.as_str()))
                        )),
                    );
                    m.insert(
                        "komunikat_en".to_owned(),
                        Value::String(format!("Step limit reached. No reply after {kroki} steps.")),
                    );
                }
                blad = Some(b);
            } else if PRZYCZYNY.iter().any(|(k, _)| *k == klucz.as_str()) {
                blad = Some(Value::Object(mapa_z_pol(vec![
                    ("kod", Value::String("model".to_owned())),
                    (
                        "komunikat",
                        Value::String(przyczyna(Some(klucz.as_str())).to_owned()),
                    ),
                    ("szczegoly", Value::String(surowy.clone())),
                ])));
            } else if (klucz.is_empty() || klucz == "unknown")
                && kroki > 0
                && surowy.is_empty()
                && dz_tekst.trim().is_empty()
            {
                blad = Some(bez_odpowiedzi(kroki, powod_opt.as_deref()));
            } else {
                let szczegoly = [powod_str.clone(), surowy.clone()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                blad = Some(Value::Object(mapa_z_pol(vec![
                    ("kod", Value::String("model".to_owned())),
                    ("komunikat", Value::String("Praca się nie udała".to_owned())),
                    ("komunikat_en", Value::String("The work failed".to_owned())),
                    ("szczegoly", Value::String(szczegoly)),
                ])));
            }
            if let Some(Value::Object(m)) = &mut blad {
                m.insert(
                    "powod_hermesa".to_owned(),
                    powod_v.clone().unwrap_or(Value::Null),
                );
            }
        } else if status == "cancelled" {
            stan = if jako_prawda(p.get("stop_lokalny")) {
                "zatrzymane"
            } else {
                "przerwane"
            };
        } else if status == "interrupted" {
            stan = "przerwane";
        } else {
            return None;
        }
        let wynik_v = status_map.get("output").cloned();
        let (mut odpowiedz, dz_od, dz_tekst_przed) = {
            let dz = st.dziennik(&pid);
            (
                od_znakow(&dz.tekst, dz.od_znaku).trim().to_owned(),
                dz.od_znaku,
                dz.tekst.clone(),
            )
        };
        if let Some(Value::String(w)) = wynik_v.as_ref() {
            if !w.trim().is_empty() && (jako_prawda(p.get("odlaczony")) || odpowiedz.is_empty()) {
                let dz = st.dziennik(&pid);
                if dz_od > 0 && !jako_prawda(p.get("odlaczony")) && !w.starts_with(&dz_tekst_przed) {
                    dz.dopisz(&format!("\n\n{w}"));
                } else {
                    dz.ustaw_wynik(w);
                }
                odpowiedz = w.trim().to_owned();
            }
        }
        if stan == "gotowe"
            && odpowiedz.is_empty()
            && jako_tekst(p.get("zrodlo")) != "nadzor"
            && !czy_budzenie(&p)
        {
            let profil = self.profil_bramy(&p);
            let mut jest_w_sesji = false;
            if let Some(mid) = p.get("user_msg_id").filter(|v| prawdziwa(v)).and_then(Value::as_i64) {
                let rodowod = self.rodowod(&p);
                jest_w_sesji = self.odpowiedz_po(&profil, &rodowod, mid);
            }
            let (kroki, ma_kroki) = st
                .dzienniki
                .get(&pid)
                .map(|d| (d.liczba_krokow, !d.kroki.is_empty()))
                .unwrap_or((0, false));
            if !jest_w_sesji && ma_kroki {
                stan = "blad";
                blad = Some(bez_odpowiedzi(kroki, powod_opt.as_deref()));
            } else if !jest_w_sesji {
                let surowy = skroc(&crate::utajnij(&st_txt(status_map, "error")), 300);
                let dost = self.dostawca_przebiegu(&p);
                let (model, adres) = self.lokalny_kontekst(&p);
                let b_auth = blad_za_duzej_rozmowy(&surowy, Some(powod_str.as_str())).or_else(|| {
                    blad_uwierzytelnienia(
                        &surowy,
                        Some(powod_str.as_str()),
                        &dost,
                        &model,
                        &adres,
                    )
                });
                stan = "blad";
                blad = Some(b_auth.unwrap_or_else(|| {
                    let mut m = Map::new();
                    m.insert("kod".to_owned(), Value::String("pusta_odpowiedz".to_owned()));
                    m.insert(
                        "komunikat".to_owned(),
                        Value::String(
                            "Model nie zwrócił żadnej odpowiedzi. Sprawdź połączenie albo wybierz inny model w \
Ustawienia › Model."
                                .to_owned(),
                        ),
                    );
                    m.insert(
                        "komunikat_en".to_owned(),
                        Value::String(
                            "The model returned no reply. Check the connection or pick another model in \
Settings › Model."
                                .to_owned(),
                        ),
                    );
                    if !surowy.is_empty() {
                        m.insert("szczegoly".to_owned(), Value::String(surowy));
                    }
                    Value::Object(m)
                }));
            }
        }
        let mut uzycie = status_map.get("usage").cloned();
        if stan == "gotowe" {
            if let Some(mut wykonawca) = wykonawca_z(status_map.get("runtime")) {
                let pay = payload_map(&p);
                if let Some(zmiana) = pay.get("zmiana_modelu").filter(|v| prawdziwa(v)) {
                    if wykonawca_z(pay.get("model")).as_ref() == Some(&wykonawca) {
                        if let Value::Object(m) = &mut wykonawca {
                            m.insert("powod".to_owned(), zmiana.clone());
                        }
                    }
                }
                let mut nowe = match uzycie.take() {
                    Some(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                nowe.insert("wykonawca".to_owned(), wykonawca);
                uzycie = Some(Value::Object(nowe));
            }
        }
        let pending = Pending::Znane(
            status_map
                .get("pending_steer")
                .cloned()
                .filter(prawdziwa)
                .unwrap_or_else(|| Value::String(String::new())),
        );
        let p2 = self.koniec_wew(st, Some(&p), stan, blad.clone(), pending, uzycie);
        let p2 = p2?;
        if jako_prawda(p2.get("stop_lokalny"))
            || jako_tekst(p.get("stan")) == "zatrzymywanie"
            || jako_tekst(p2.get("stan")) == "zatrzymywanie"
        {
            return Some(p2);
        }
        let blad_kod = blad
            .as_ref()
            .and_then(Value::as_object)
            .and_then(|b| b.get("kod"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let (kroki, dz_tekst) = st
            .dzienniki
            .get(&pid)
            .map(|d| (d.liczba_krokow, d.tekst.clone()))
            .unwrap_or((0, String::new()));
        let ma_ponowienie = jako_prawda(p2.get("ponowienie_z"));
        if stan == "blad"
            && blad_kod == "bez_odpowiedzi"
            && !ma_ponowienie
            && tura_tla(&p2).is_empty()
        {
            self.loguj(&format!(
                "jarvo-hq: przebieg {pid}: koniec po krokach bez odpowiedzi, proszę agenta o odpowiedź"
            ));
            let _ = self.ponow_wew(st, &pid);
        }
        if stan == "blad"
            && st_txt(status_map, "error").contains(BLAD_PRZEJSCIOWY)
            && kroki == 0
            && dz_tekst.trim().is_empty()
            && !ma_ponowienie
        {
            self.loguj(&format!(
                "jarvo-hq: przebieg {pid}: błąd startu Hermesa ({BLAD_PRZEJSCIOWY}), ponawiam raz"
            ));
            let _ = self.ponow_wew(st, &pid);
        }
        Some(p2)
    }

    pub(crate) fn koniec_ze_statusu(
        &self,
        p: Option<&Map<String, Value>>,
        status_map: &Value,
    ) -> Option<Map<String, Value>> {
        let mut st = self.stan_lock();
        self.koniec_ze_statusu_wew(&mut st, p, status_map)
    }
}

fn z_k<T>(
    f: impl FnOnce(&mut hq_rozmowy::Kontekst<'_, crate::rozmowy::System>) -> Result<T, BladSqlite>,
) -> Result<T, BladSqlite> {
    let mut ot = crate::rozmowy::System;
    let mut przerwanie = || Ok::<(), io::Error>(());
    let mut k = hq_rozmowy::Kontekst {
        ot: &mut ot,
        przerwanie: &mut przerwanie,
    };
    f(&mut k)
}

fn zwiniety(tekst: &str, maks: usize) -> String {
    tekst
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(maks)
        .collect()
}

fn tekst_przebiegu_wew(blok: &str, prosba: &str, kod: &str, zlecenie: bool) -> String {
    let czesc = if zlecenie {
        format!(
            "[Zlecenie od Jarva {kod}]\n{}",
            hq_kontekst::neutralizuj(&crate::utajnij(prosba))
        )
    } else if !blok.is_empty() {
        format!("[Wiadomość właściciela {kod}]\n{prosba}")
    } else {
        return prosba.to_owned();
    };
    if blok.is_empty() {
        czesc
    } else {
        format!("{blok}\n\n{czesc}")
    }
}

fn sql_tekst(v: rusqlite::types::ValueRef<'_>) -> String {
    match v {
        rusqlite::types::ValueRef::Null => String::new(),
        rusqlite::types::ValueRef::Integer(i) => i.to_string(),
        rusqlite::types::ValueRef::Real(f) => hq_rozmowy::repr_float(f),
        rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) => {
            String::from_utf8_lossy(b).into_owned()
        }
    }
}

fn tekst_tresci_json(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut out: Vec<String> = Vec::new();
            for p in items {
                match p {
                    Value::String(s) => out.push(s.clone()),
                    Value::Object(m) => {
                        let typ = m.get("type").and_then(Value::as_str).unwrap_or("");
                        if matches!(typ, "image_url" | "input_image" | "image") {
                            out.push("[screenshot]".to_owned());
                        } else if let Some(Value::String(t)) = m.get("text") {
                            out.push(t.clone());
                        }
                    }
                    _ => {}
                }
            }
            out.join("\n")
        }
        inne => hq_rozmowy::tekst_z_value(inne),
    }
}

fn tresc_wiersza(raw: &str) -> String {
    if let Some(reszta) = raw.strip_prefix("\0json:") {
        if let Ok(v) = serde_json::from_str::<Value>(reszta) {
            return tekst_tresci_json(&v);
        }
    }
    raw.to_owned()
}

fn bez_kontekstu_tury(tekst: &str) -> &str {
    tekst
        .split_once("\n<memory-context>")
        .map(|(przed, _)| przed)
        .unwrap_or(tekst)
}

fn tekst_steera(tresc: &str) -> String {
    let t = hq_rdzen_strip(tresc);
    let otwarcie = "[OUT-OF-BAND USER MESSAGE";
    let zamkniecie = "[/OUT-OF-BAND USER MESSAGE]";
    if t.starts_with(otwarcie) && t.ends_with(zamkniecie) {
        let reszta = t.split_once('\n').map_or("", |(_, r)| r);
        if reszta.len() >= zamkniecie.len() {
            return reszta[..reszta.len() - zamkniecie.len()]
                .trim_matches('\n')
                .to_owned();
        }
    }
    t.to_owned()
}

fn hq_rdzen_strip(s: &str) -> &str {
    jarvo_rdzen::system::py_strip(s)
}

fn dopisek_w_steerze(tresc: &str, tekst: &str) -> bool {
    let szukane: Vec<&str> = hq_rdzen_strip(tekst).split('\n').collect();
    if szukane.len() == 1 && szukane[0].is_empty() {
        return false;
    }
    let surowy = tekst_steera(tresc);
    let linie: Vec<&str> = surowy.split('\n').collect();
    if linie.len() < szukane.len() {
        return false;
    }
    linie
        .windows(szukane.len())
        .any(|okno| okno == szukane.as_slice())
}

impl Rejestr {
    fn state_db_path(&self, agent: &str) -> Option<PathBuf> {
        if !hq_agenci::profil_pasuje(agent) {
            return None;
        }
        let root = self.wewn.home.join("profiles");
        let root_r = std::fs::canonicalize(&root).ok()?;
        let katalog = root.join(agent);
        let katalog_r = std::fs::canonicalize(&katalog).ok()?;
        if !katalog_r.starts_with(&root_r) {
            return None;
        }
        let plik = katalog_r.join("state.db");
        let plik_r = std::fs::canonicalize(&plik).ok()?;
        if !plik_r.starts_with(&root_r) || !plik_r.is_file() {
            return None;
        }
        Some(plik_r)
    }

    fn otworz_state(&self, agent: &str) -> Option<Connection> {
        let sciezka = self.state_db_path(agent)?;
        let conn = sqlite::otworz_ro(&sciezka, Duration::from_secs(5)).ok()?;
        let _ = conn.execute_batch("PRAGMA query_only = 1");
        Some(conn)
    }

    fn dzierzawa(&self, agent: &str, sesje: &[String], teraz: f64) -> bool {
        if sesje.is_empty() {
            return false;
        }
        let Some(conn) = self.otworz_state(agent) else {
            return false;
        };
        let miejsca = vec!["?"; sesje.len()].join(", ");
        let sql = format!(
            "SELECT 1 FROM session_turn_leases WHERE conversation_id IN ({miejsca}) AND expires_at > ? LIMIT 1"
        );
        let mut args: Vec<SqlValue> = sesje.iter().map(|s| SqlValue::Text(s.clone())).collect();
        args.push(SqlValue::Real(teraz));
        let Ok(mut stmt) = conn.prepare(&sql) else {
            return false;
        };
        let Ok(mut rows) = stmt.query(params_from_iter(args)) else {
            return false;
        };
        matches!(rows.next(), Ok(Some(_)))
    }

    fn nasz_wiersz(&self, agent: &str, sesje: &[String], sha: &str, od_ts: f64) -> Option<i64> {
        if sesje.is_empty() || sha.is_empty() {
            return None;
        }
        let conn = self.otworz_state(agent)?;
        let miejsca = vec!["?"; sesje.len()].join(", ");
        let sql = format!(
            "SELECT id, content FROM messages WHERE session_id IN ({miejsca}) AND role = 'user' \
AND timestamp >= ? ORDER BY id"
        );
        let mut args: Vec<SqlValue> = sesje.iter().map(|s| SqlValue::Text(s.clone())).collect();
        args.push(SqlValue::Real(od_ts));
        let mut stmt = conn.prepare(&sql).ok()?;
        let mut rows = stmt.query(params_from_iter(args)).ok()?;
        while let Ok(Some(row)) = rows.next() {
            let id: i64 = row.get(0).unwrap_or(0);
            let raw = row
                .get_ref(1)
                .map(sql_tekst)
                .unwrap_or_default();
            let tekst = bez_kontekstu_tury(&tresc_wiersza(&raw)).to_owned();
            if sha256_hex(tekst.as_bytes()) == sha {
                return Some(id);
            }
        }
        None
    }

    fn tekst_tury(&self, agent: &str, sesje: &[String], po_id: i64, maks: i64, z_bledem: bool) -> String {
        if sesje.is_empty() || po_id <= 0 {
            return String::new();
        }
        let Some(conn) = self.otworz_state(agent) else {
            return String::new();
        };
        let miejsca = vec!["?"; sesje.len()].join(", ");
        let sql = format!(
            "SELECT role, content, tool_calls, display_kind, display_metadata FROM messages \
WHERE session_id IN ({miejsca}) AND id > ? AND role IN ('assistant', 'user') \
AND (active = 1 OR compacted = 1) ORDER BY id LIMIT ?"
        );
        let mut args: Vec<SqlValue> = sesje.iter().map(|s| SqlValue::Text(s.clone())).collect();
        args.push(SqlValue::Integer(po_id));
        args.push(SqlValue::Integer(maks));
        let Ok(mut stmt) = conn.prepare(&sql) else {
            return String::new();
        };
        let Ok(mut rows) = stmt.query(params_from_iter(args)) else {
            return String::new();
        };
        let mut wynik = String::new();
        while let Ok(Some(row)) = rows.next() {
            let meta_raw = row.get_ref(4).map(sql_tekst).unwrap_or_default();
            let meta = serde_json::from_str::<Value>(&meta_raw)
                .ok()
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            if meta.get("model_only").is_some_and(prawdziwa) {
                continue;
            }
            let rola = row.get_ref(0).map(sql_tekst).unwrap_or_default();
            let display_kind = row.get_ref(3).map(sql_tekst).unwrap_or_default();
            if rola == "user" {
                if display_kind != "steer" {
                    break;
                }
                continue;
            }
            if display_kind == "failed_turn" && !z_bledem {
                return String::new();
            }
            let tc_raw = row.get_ref(2).map(sql_tekst).unwrap_or_default();
            let ma_tool_calls = if tc_raw.is_empty() {
                false
            } else {
                serde_json::from_str::<Value>(&tc_raw).is_ok_and(|v| prawdziwa(&v))
            };
            if (display_kind.is_empty() || display_kind == "failed_turn") && !ma_tool_calls {
                let raw = row.get_ref(1).map(sql_tekst).unwrap_or_default();
                let tekst = tresc_wiersza(&raw).trim().to_owned();
                if !tekst.is_empty() && tekst != "[SILENT]" {
                    wynik = tekst;
                }
            }
        }
        wynik
    }

    fn odpowiedz_po(&self, agent: &str, sesje: &[String], po_id: i64) -> bool {
        !self.tekst_tury(agent, sesje, po_id, -1, false).is_empty()
    }

    fn stan_sesji(&self, agent: &str, sesje: &[String]) -> (i64, i64) {
        if sesje.is_empty() {
            return (0, 0);
        }
        let Some(conn) = self.otworz_state(agent) else {
            return (0, 0);
        };
        let miejsca = vec!["?"; sesje.len()].join(", ");
        let sql = format!(
            "SELECT COALESCE(MAX(id), 0), COALESCE(SUM(compacted = 1), 0) FROM messages \
WHERE session_id IN ({miejsca})"
        );
        let args: Vec<SqlValue> = sesje.iter().map(|s| SqlValue::Text(s.clone())).collect();
        let Ok(mut stmt) = conn.prepare(&sql) else {
            return (0, 0);
        };
        let Ok(mut rows) = stmt.query(params_from_iter(args)) else {
            return (0, 0);
        };
        match rows.next() {
            Ok(Some(row)) => (
                row.get::<_, i64>(0).unwrap_or(0),
                row.get::<_, i64>(1).unwrap_or(0),
            ),
            _ => (0, 0),
        }
    }

    fn steery_po(&self, agent: &str, sesje: &[String], od_ts: f64) -> Vec<String> {
        if sesje.is_empty() {
            return Vec::new();
        }
        let Some(conn) = self.otworz_state(agent) else {
            return Vec::new();
        };
        let miejsca = vec!["?"; sesje.len()].join(", ");
        let sql = format!(
            "SELECT content, display_kind FROM messages WHERE session_id IN ({miejsca}) \
AND role = 'user' AND timestamp >= ? ORDER BY id"
        );
        let mut args: Vec<SqlValue> = sesje.iter().map(|s| SqlValue::Text(s.clone())).collect();
        args.push(SqlValue::Real(od_ts));
        let Ok(mut stmt) = conn.prepare(&sql) else {
            return Vec::new();
        };
        let Ok(mut rows) = stmt.query(params_from_iter(args)) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(Some(row)) = rows.next() {
            let raw = row.get_ref(0).map(sql_tekst).unwrap_or_default();
            let tekst = bez_kontekstu_tury(&tresc_wiersza(&raw)).to_owned();
            let rodzaj = row.get_ref(1).map(sql_tekst).unwrap_or_default();
            if rodzaj == "steer" || tekst.trim().starts_with("[OUT-OF-BAND USER MESSAGE") {
                out.push(tekst);
            }
        }
        out
    }

    /// Czy w `state.db` celu jest już wiersz `steer` z treścią dopisku (steer wysłany przez trasę albo wcześniej).
    fn steer_juz_w_state(&self, q: &Map<String, Value>, cel: &Map<String, Value>) -> bool {
        let tekst = payload_get(q, "prosba")
            .filter(|v| prawdziwa(v))
            .or_else(|| payload_get(q, "tekst").filter(|v| prawdziwa(v)))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default();
        if tekst.trim().is_empty() {
            return false;
        }
        let profil = self.profil_bramy(cel);
        let rodowod = self.rodowod(cel);
        if rodowod.is_empty() {
            return false;
        }
        let od_ts = jako_f64(q.get("utworzony_at")).unwrap_or(0.0) - OKNO_SHA;
        let steery = self.steery_po(&profil, &rodowod, od_ts);
        steery.iter().any(|t| dopisek_w_steerze(t, &tekst))
    }

    /// Dopisek z `zapisy.rs` (wiadomość z kluczem wpisu, bez `klucz_dopisz` trasy `/przebiegi/.../dopisz`):
    /// nikt poza silnikiem nie wysłał do niego steera, więc kontrola może zrobić to od razu.
    fn dopisek_z_zapisu(&self, q: &Map<String, Value>) -> bool {
        if payload_get(q, "klucz_dopisz").is_some_and(prawdziwa) {
            return false;
        }
        let Some(wpis_id) = q
            .get("wpis_id")
            .filter(|v| prawdziwa(v))
            .and_then(Value::as_str)
        else {
            return false;
        };
        let Ok(db) = self.db() else {
            return false;
        };
        let Ok(Some(wpis)) = db.wpis(db.polaczenie(), wpis_id) else {
            return false;
        };
        wpis.get("klucz").is_some_and(prawdziwa)
    }

    fn sesja_z_innego_kanalu(&self, wid: &str, agent: &str, rola: &str, tip: &str) -> bool {
        let Ok(db) = self.db() else {
            return false;
        };
        let Ok(sesje) = db.sesje_watku(db.polaczenie(), wid, Some(agent), Some(rola)) else {
            return false;
        };
        let mapa: HashMap<String, Map<String, Value>> = sesje
            .into_iter()
            .filter_map(|s| {
                let id = s.get("sesja_id").map(hq_rozmowy::tekst_z_value)?;
                Some((id, s))
            })
            .collect();
        let mut tip = tip.to_owned();
        let mut widziane = HashSet::new();
        while let Some(s) = mapa.get(&tip) {
            if !widziane.insert(tip.clone()) {
                break;
            }
            let powod = jako_tekst(s.get("powod"));
            if powod == "przejecie" {
                return true;
            }
            if powod == "kompresja" {
                if let Some(rodzic) = s.get("rodzic_id").filter(|v| prawdziwa(v)) {
                    tip = hq_rozmowy::tekst_z_value(rodzic);
                    continue;
                }
            }
            return powod == "rotacja" && !tip.starts_with("jarvo_");
        }
        false
    }

    async fn przypnij(&self, agent: &str, sid: &str) -> bool {
        let pola = json!({"pinned": true});
        match self.wewn.brama.zmien_sesje(agent, sid, &pola).await {
            Ok(_) => {
                if let Ok(db) = self.db() {
                    let _ = z_k(|k| db.ustaw_przypieta(k, agent, sid, true));
                }
                true
            }
            Err(e) => {
                self.loguj(&format!(
                    "jarvo-hq: przypięcie sesji {agent}/{sid} nieudane ({}), ponowię",
                    e.kod
                ));
                false
            }
        }
    }

    fn blad_bramy_wewnetrzny(&self, komunikat: &str) -> crate::brama::BladBramy {
        crate::brama::BladBramy {
            kod: "wewnetrzny".to_owned(),
            komunikat: komunikat.to_owned(),
            status: None,
            ponow_za: None,
            typ: None,
            dotarlo: false,
        }
    }

    async fn sesja_async(&self, p: &Map<String, Value>) -> Result<String, crate::brama::BladBramy> {
        let wid = jako_tekst(p.get("watek_id"));
        let agent = jako_tekst(p.get("agent"));
        let rola = jako_tekst(p.get("rola"));
        let rola = if rola.is_empty() { "rozmowa".to_owned() } else { rola };
        let profil = self.profil_bramy(p);
        let db = self
            .db()
            .map_err(|e| self.blad_bramy_wewnetrzny(&format!("baza: {}", e.0)))?;
        let watek = db
            .watek(db.polaczenie(), &wid)
            .ok()
            .flatten()
            .unwrap_or_default();
        let nazwy = self.nazwy_agentow();
        let nazwa = nazwy.get(&agent).cloned().unwrap_or_else(|| agent.clone());
        let tytul_surowy = watek
            .get("tytul")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_else(|| "Rozmowa".to_owned());
        let tytul = zwiniety(&tytul_surowy, 60);
        if profil == PROFIL_LEKKI {
            let sesje = db
                .sesje_watku(
                    db.polaczenie(),
                    &wid,
                    Some(PROFIL_LEKKI),
                    Some(rola.as_str()),
                )
                .unwrap_or_default();
            if let Some(ostatnia) = sesje.last() {
                let sid = jako_tekst(ostatnia.get("sesja_id"));
                if !sid.is_empty() {
                    return Ok(sid);
                }
            }
            let baza = if jako_prawda(watek.get("rozmowca")) {
                format!("jarvo_r_{agent}")
            } else {
                format!("jarvo_{wid}_{agent}")
            };
            let sid = format!("{baza}-lekki-{WERSJA_LEKKIEJ}");
            let tytul_s = format!("Jarvo · {tytul} · {nazwa} · lekki");
            self.wewn
                .brama
                .utworz_sesje(PROFIL_LEKKI, &sid, &tytul_s)
                .await?;
            let _ = z_k(|k| {
                db.dodaj_sesje_profilu(
                    k,
                    &wid,
                    PROFIL_LEKKI,
                    &sid,
                    &rola,
                    "start",
                    None,
                    false,
                )
            });
            self.przypnij(PROFIL_LEKKI, &sid).await;
            return Ok(sid);
        }
        let czl = db.czlonek(db.polaczenie(), &wid, &agent, &rola).ok().flatten();
        if let Some(czl) = czl {
            if let Some(sesja) = czl.get("sesja_id").filter(|v| prawdziwa(v)) {
                let tip = czl
                    .get("sesja_tip")
                    .filter(|v| prawdziwa(v))
                    .map(hq_rozmowy::tekst_z_value)
                    .unwrap_or_else(|| hq_rozmowy::tekst_z_value(sesja));
                if !self.sesja_z_innego_kanalu(&wid, &agent, &rola, &tip) {
                    return Ok(tip);
                }
                let baza = if jako_prawda(watek.get("rozmowca")) {
                    format!("jarvo_r_{agent}")
                } else {
                    format!("jarvo_{wid}_{agent}")
                };
                let sid = format!("{baza}_n{}", losowy_hex(3));
                let ogon = ostatnie_znaki(&sid, 6);
                let tytul_s = format!("Jarvo · {tytul} · {nazwa} · sesja panelu {ogon}");
                self.wewn
                    .brama
                    .utworz_sesje(&agent, &sid, &tytul_s)
                    .await?;
                let _ = z_k(|k| {
                    db.ustaw_sesje(
                        k,
                        &wid,
                        &agent,
                        &sid,
                        &rola,
                        "rotacja",
                        Some(tip.as_str()),
                        false,
                    )
                });
                self.przypnij(&agent, &sid).await;
                return Ok(sid);
            }
        }
        let baza = if jako_prawda(watek.get("rozmowca")) && rola == "rozmowa" {
            format!("jarvo_r_{agent}")
        } else {
            format!(
                "jarvo_{wid}_{}",
                if rola == "nadzor" { "nadzor" } else { agent.as_str() }
            )
        };
        let sid = baza;
        let tytul_s = format!(
            "Jarvo · {tytul} · {nazwa}{}",
            if rola == "nadzor" { " · nadzór" } else { "" }
        );
        self.wewn
            .brama
            .utworz_sesje(&agent, &sid, &tytul_s)
            .await?;
        let _ = z_k(|k| db.ustaw_sesje(k, &wid, &agent, &sid, &rola, "start", None, false));
        self.przypnij(&agent, &sid).await;
        Ok(sid)
    }

    fn wejscie(&self, p: &Map<String, Value>) -> Result<Value, io::Error> {
        let payload = payload_map(p);
        let tekst = payload
            .get("tekst")
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default();
        let obrazy: Vec<Value> = if payload.get("wprost").is_some_and(prawdziwa) {
            payload
                .get("obrazy")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        if obrazy.is_empty() {
            return Ok(Value::String(tekst));
        }
        let mut czesci: Vec<Value> = vec![Value::Object(mapa_z_pol(vec![
            ("type", Value::String("text".to_owned())),
            ("text", Value::String(tekst)),
        ]))];
        for o in obrazy {
            let path = o
                .get("path")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_default();
            let mime = o
                .get("mime")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_default();
            let dane = std::fs::read(&path)?;
            let b64 = base64::engine::general_purpose::STANDARD.encode(&dane);
            czesci.push(Value::Object(mapa_z_pol(vec![
                ("type", Value::String("image_url".to_owned())),
                (
                    "image_url",
                    Value::Object(mapa_z_pol(vec![(
                        "url",
                        Value::String(format!("data:{mime};base64,{b64}")),
                    )])),
                ),
            ])));
        }
        Ok(Value::Array(vec![Value::Object(mapa_z_pol(vec![
            ("role", Value::String("user".to_owned())),
            ("content", Value::Array(czesci)),
        ]))]))
    }

    fn zbuduj_pozycje_kontekstu(
        &self,
        db: &Arc<Rozmowy<BazaSqlite>>,
        wid: &str,
        watek: &Map<String, Value>,
        p: &Map<String, Value>,
        czat: bool,
    ) -> (Vec<Value>, Option<Value>) {
        let mut pozycje: Vec<Value> = Vec::new();
        let wpisy = z_k(|k| {
            db.wpisy(k, db.polaczenie(), wid, None, None, 10_000, None)
        })
        .unwrap_or_default();
        for w in wpisy {
            let ts = jako_f64(w.get("utworzony_at")).unwrap_or(0.0);
            let rodzaj = jako_tekst(w.get("rodzaj"));
            if rodzaj == "wlasciciel" {
                let adresaci: Vec<Value> = w
                    .get("adresaci")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let tekst = w
                    .get("tekst")
                    .filter(|v| prawdziwa(v))
                    .or_else(|| w.get("tresc"))
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new()));
                let pliki: Vec<Value> = w
                    .get("zalaczniki")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|z| z.get("path").cloned())
                            .collect()
                    })
                    .unwrap_or_default();
                let obrazy: Vec<Value> = w
                    .get("obrazy")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|o| o.get("path").cloned()).collect())
                    .unwrap_or_default();
                let mut m = Map::new();
                m.insert("ts".to_owned(), liczba(ts));
                m.insert("rodzaj".to_owned(), Value::String("wlasciciel".to_owned()));
                m.insert("adresaci".to_owned(), Value::Array(adresaci));
                m.insert("tekst".to_owned(), tekst);
                m.insert("pliki".to_owned(), Value::Array(pliki));
                m.insert("obrazy".to_owned(), Value::Array(obrazy));
                if let Some(id) = w.get("id") {
                    m.insert("wpis_id".to_owned(), id.clone());
                }
                pozycje.push(Value::Object(m));
            } else if rodzaj == "system" {
                let typ = w
                    .get("dane")
                    .and_then(Value::as_object)
                    .and_then(|d| d.get("typ"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if ["dolaczyl", "kompresja", "komenda", "tryb_zmiana", "tryb_flota"]
                    .contains(&typ)
                {
                    continue;
                }
                let mut m = Map::new();
                m.insert("ts".to_owned(), liczba(ts));
                m.insert("rodzaj".to_owned(), Value::String("system".to_owned()));
                m.insert(
                    "tekst".to_owned(),
                    w.get("tekst")
                        .cloned()
                        .unwrap_or_else(|| Value::String(String::new())),
                );
                m.insert("pliki".to_owned(), Value::Array(Vec::new()));
                pozycje.push(Value::Object(m));
            } else if rodzaj == "rutyna" {
                let nazwa = w
                    .get("dane")
                    .and_then(Value::as_object)
                    .and_then(|d| d.get("nazwa"))
                    .map(hq_rozmowy::tekst_z_value)
                    .unwrap_or_default();
                let tekst_w = jako_tekst(w.get("tekst"));
                let mut m = Map::new();
                m.insert("ts".to_owned(), liczba(ts));
                m.insert("rodzaj".to_owned(), Value::String("system".to_owned()));
                m.insert(
                    "tekst".to_owned(),
                    Value::String(format!("raport rutyny „{nazwa}”: {tekst_w}")),
                );
                m.insert("pliki".to_owned(), Value::Array(Vec::new()));
                pozycje.push(Value::Object(m));
            }
        }
        let czlonkowie = db
            .czlonkowie(db.polaczenie(), wid, None)
            .unwrap_or_default();
        let mut widziane: HashSet<(String, String, String)> = HashSet::new();
        for cz in czlonkowie {
            let agent = jako_tekst(cz.get("agent"));
            if agent.is_empty() {
                continue;
            }
            let rola = {
                let r = jako_tekst(cz.get("rola"));
                if r.is_empty() { "rozmowa".to_owned() } else { r }
            };
            let sesje = db
                .sesje_watku(
                    db.polaczenie(),
                    wid,
                    Some(agent.as_str()),
                    Some(rola.as_str()),
                )
                .unwrap_or_default();
            if sesje.is_empty() {
                continue;
            }
            let Some(conn) = self.otworz_state(&agent) else {
                continue;
            };
            for s in sesje {
                let sid = jako_tekst(s.get("sesja_id"));
                if sid.is_empty() {
                    continue;
                }
                let Ok(mut stmt) = conn.prepare(
                    "SELECT role, content, timestamp, display_kind, display_metadata FROM messages \
WHERE session_id = ? AND (active = 1 OR compacted = 1) ORDER BY id",
                ) else {
                    continue;
                };
                let Ok(mut rows) = stmt.query(rusqlite::params![sid.as_str()]) else {
                    continue;
                };
                while let Ok(Some(row)) = rows.next() {
                    let rola_m = row.get_ref(0).map(sql_tekst).unwrap_or_default();
                    if rola_m != "assistant" {
                        continue;
                    }
                    let meta_raw = row.get_ref(4).map(sql_tekst).unwrap_or_default();
                    let meta = serde_json::from_str::<Value>(&meta_raw)
                        .ok()
                        .and_then(|v| v.as_object().cloned())
                        .unwrap_or_default();
                    if meta.get("model_only").is_some_and(prawdziwa) {
                        continue;
                    }
                    let display_kind = row.get_ref(3).map(sql_tekst).unwrap_or_default();
                    if !display_kind.is_empty() {
                        continue;
                    }
                    let raw = row.get_ref(1).map(sql_tekst).unwrap_or_default();
                    let tresc = hq_scalanie::bez_ciszy(&tresc_wiersza(&raw));
                    if tresc.trim().is_empty() {
                        continue;
                    }
                    let ts = row.get::<_, f64>(2).unwrap_or(0.0);
                    let klucz = (agent.clone(), format!("{ts:.6}"), tresc.clone());
                    if !widziane.insert(klucz) {
                        continue;
                    }
                    let mut m = Map::new();
                    m.insert("ts".to_owned(), liczba(ts));
                    m.insert("rodzaj".to_owned(), Value::String("agent".to_owned()));
                    m.insert("agent".to_owned(), Value::String(agent.clone()));
                    m.insert("rola".to_owned(), Value::String(rola.clone()));
                    m.insert("tekst".to_owned(), Value::String(tresc));
                    m.insert("tryb".to_owned(), Value::String("bezposrednio".to_owned()));
                    m.insert("pliki".to_owned(), Value::Array(Vec::new()));
                    m.insert("obrazy".to_owned(), Value::Array(Vec::new()));
                    pozycje.push(Value::Object(m));
                }
            }
        }
        let agent_p = jako_tekst(p.get("agent"));
        let rola_p = {
            let r = jako_tekst(p.get("rola"));
            if r.is_empty() { "rozmowa".to_owned() } else { r }
        };
        let koord = watek
            .get("koordynator")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default();
        let koordynator = if !czat && !koord.is_empty() && agent_p == koord && rola_p == "rozmowa" {
            let ostatnia = hq_scalanie::ostatnia_praca(&pozycje, &agent_p)
                .ok()
                .flatten()
                .unwrap_or(Value::Null);
            let aktywne = db
                .przebiegi_watku(db.polaczenie(), wid, true)
                .unwrap_or_default();
            let mut w_toku: Vec<String> = aktywne
                .iter()
                .filter(|q| {
                    let a = jako_tekst(q.get("agent"));
                    a != agent_p
                        && hq_rozmowy::STANY_W_LIMICIE
                            .contains(&jako_tekst(q.get("stan")).as_str())
                })
                .map(|q| jako_tekst(q.get("agent")))
                .collect();
            w_toku.sort();
            w_toku.dedup();
            let mut m = Map::new();
            m.insert("ostatnia".to_owned(), ostatnia);
            m.insert(
                "w_toku".to_owned(),
                Value::Array(w_toku.into_iter().map(Value::String).collect()),
            );
            Some(Value::Object(m))
        } else {
            None
        };
        (pozycje, koordynator)
    }

    fn przygotuj_start_wew(&self, st: &mut StanWewnetrzny, pid: &str) -> Option<Map<String, Value>> {
        let p = self.przebieg(pid)?;
        if jako_tekst(p.get("stan")) != "wysylanie" {
            return None;
        }
        let Ok(db) = self.db() else {
            return None;
        };
        let wid = jako_tekst(p.get("watek_id"));
        let agent = jako_tekst(p.get("agent"));
        let rola = jako_tekst(p.get("rola"));
        let rola = if rola.is_empty() { "rozmowa".to_owned() } else { rola };
        let mut p = p;
        let mut payload = payload_map(&p);
        let ma_cialo_sha = p.get("cialo_sha").is_some_and(prawdziwa);
        if !ma_cialo_sha {
            if rola == "rozmowa" {
                let model = self.wybor_czlonka(&wid, &agent).map(Value::Object);
                let stary = payload
                    .get("model")
                    .filter(|v| !v.is_null())
                    .cloned();
                if stary != model || jako_prawda(payload.get("zmiana_modelu")) {
                    payload.remove("zmiana_modelu");
                    payload.insert("model".to_owned(), model.unwrap_or(Value::Null));
                    if let Ok(Some(np)) = z_k(|k| {
                        db.zmien_przebieg(
                            k,
                            pid,
                            mapa_z_pol(vec![("payload", Value::Object(payload.clone()))]),
                        )
                    }) {
                        p = np;
                    }
                }
            }
            let watek = db
                .watek(db.polaczenie(), &wid)
                .ok()
                .flatten()
                .unwrap_or_default();
            let koord = watek
                .get("koordynator")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_else(|| "jarvo".to_owned());
            let moze_lekki = agent == "jarvo"
                && rola == "rozmowa"
                && koord == "jarvo"
                && jako_tekst(p.get("zaplecze")) != "omp"
                && jako_tekst(p.get("zrodlo")) != "nadzor"
                && !czy_budzenie(&p);
            let mut tryb = "pelny".to_owned();
            let mut linia_pl = "Pełny Jarvo";
            let mut linia_en = "Full Jarvo";
            if moze_lekki && self.tryb_czlonka(&wid, &agent) == "lekki" {
                tryb = "lekki".to_owned();
                linia_pl = "Tryb lekki";
                linia_en = "Light mode";
            }
            if payload.get("tryb").and_then(Value::as_str) != Some(tryb.as_str()) {
                payload.insert("tryb".to_owned(), Value::String(tryb.clone()));
                if tryb == "lekki" {
                    payload.insert(
                        "tryb_powod".to_owned(),
                        Value::String(linia_pl.to_owned()),
                    );
                }
                if let Ok(Some(np)) = z_k(|k| {
                    db.zmien_przebieg(
                        k,
                        pid,
                        mapa_z_pol(vec![("payload", Value::Object(payload.clone()))]),
                    )
                }) {
                    p = np;
                }
            }
            if moze_lekki {
                let klucz_ost = format!("{TRYB_OSTATNI_META}{wid}");
                let poprz = db
                    .meta(db.polaczenie(), &klucz_ost, None)
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                if !poprz.is_empty() && poprz != tryb {
                    let dane = mapa_z_pol(vec![
                        ("typ", Value::String("tryb_zmiana".to_owned())),
                        ("tryb", Value::String(tryb.clone())),
                        ("powod", Value::String(linia_pl.to_owned())),
                        ("powod_en", Value::String(linia_en.to_owned())),
                    ]);
                    if let Ok(w) = z_k(|k| {
                        db.dodaj_wpis(
                            k,
                            &wid,
                            "system",
                            linia_pl,
                            "",
                            &[],
                            "jarvo",
                            &[],
                            &[],
                            &dane,
                            None,
                            None,
                        )
                    }) {
                        let mut dd = Map::new();
                        dd.insert("watek_id".to_owned(), Value::String(wid.clone()));
                        dd.insert("wpis".to_owned(), Value::Object(w));
                        self.wewn
                            .hub
                            .nadaj("watek.wpis", Value::Object(dd), Some(wid.as_str()));
                    }
                }
                if poprz != tryb {
                    let _ = z_k(|k| db.ustaw_meta(k, &klucz_ost, &tryb));
                }
            }
        }
        let payload = payload_map(&p);
        let ma_tekst = payload.get("tekst").is_some_and(prawdziwa);
        if !ma_tekst && !p.get("cialo_sha").is_some_and(prawdziwa) {
            let czl = z_k(|k| db.zapewnij_czlonka(k, &wid, &agent, &rola)).unwrap_or_default();
            let teraz = zegar();
            let prosba = payload
                .get("prosba")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_default();
            let obrazy: Vec<Value> = payload
                .get("obrazy")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let wprost = !obrazy.is_empty() && self.obraz_wprost();
            let zlecenie = jako_tekst(p.get("zrodlo")) == "przekaz";
            let kod = hq_kontekst::kod().unwrap_or_default();
            let watek_ctx = db
                .watek(db.polaczenie(), &wid)
                .ok()
                .flatten()
                .unwrap_or_default();
            let tryb_ctx = payload
                .get("tryb")
                .and_then(Value::as_str)
                .unwrap_or("pelny");
            let blok = if tryb_ctx == "lekki" || jako_prawda(watek_ctx.get("rozmowca")) {
                String::new()
            } else {
                let widzial = if tryb_ctx == "lekki" {
                    let klucz = format!("{LEKKI_WIDZIAL_META}{wid}");
                    db.meta(db.polaczenie(), &klucz, None)
                        .ok()
                        .flatten()
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(0.0)
                } else {
                    jako_f64(czl.get("widzial_at")).unwrap_or(0.0)
                };
                let czat_ctx = jako_prawda(payload.get("czat"));
                let (pozycje, koordynator) =
                    self.zbuduj_pozycje_kontekstu(&db, &wid, &watek_ctx, &p, czat_ctx);
                let nazwy: Map<String, Value> = self
                    .nazwy_agentow()
                    .into_iter()
                    .map(|(k, v)| (k, Value::String(v)))
                    .collect();
                let nazwy_v = Value::Object(nazwy);
                let pozycje_v = Value::Array(pozycje);
                let wpis_id = p
                    .get("wpis_id")
                    .filter(|v| prawdziwa(v))
                    .and_then(Value::as_str);
                let mut ot = ObiektyJson;
                hq_kontekst::blok(
                    &mut ot,
                    &pozycje_v,
                    &agent,
                    &jako_tekst(watek_ctx.get("tytul")),
                    &kod,
                    &rola,
                    widzial,
                    wpis_id,
                    Some(&nazwy_v),
                    teraz,
                    None,
                    koordynator.as_ref(),
                )
                .unwrap_or_default()
            };
            let tekst = tekst_przebiegu_wew(&blok, &prosba, &kod, zlecenie);
            let mut payload2 = payload_map(&p);
            payload2.insert("tekst".to_owned(), Value::String(tekst.clone()));
            payload2.insert("wprost".to_owned(), Value::Bool(wprost));
            let sha = hq_kontekst::payload_sha(
                &tekst,
                if wprost { obrazy.len() as i64 } else { 0 },
            );
            if let Ok(Some(np)) = z_k(|k| {
                db.zmien_przebieg(
                    k,
                    pid,
                    mapa_z_pol(vec![
                        ("payload", Value::Object(payload2)),
                        ("payload_sha", Value::String(sha)),
                    ]),
                )
            }) {
                p = np;
            }
            let tryb_p = payload_map(&p)
                .get("tryb")
                .and_then(Value::as_str)
                .unwrap_or("pelny")
                .to_owned();
            if tryb_p == "lekki" {
                let klucz = format!("{LEKKI_WIDZIAL_META}{wid}");
                let stary = db
                    .meta(db.polaczenie(), &klucz, None)
                    .ok()
                    .flatten()
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(0.0);
                if teraz > stary {
                    let _ = z_k(|k| db.ustaw_meta(k, &klucz, &format!("{teraz}")));
                }
            } else {
                let _ = z_k(|k| {
                    db.zmien_czlonka(k, &wid, &agent, &rola, Some(teraz), None, 0)
                });
            }
        }
        let payload = payload_map(&p);
        let tekst_ok = payload.get("tekst").is_some_and(prawdziwa);
        let prosba_ok = payload
            .get("prosba")
            .is_some_and(|v| !v.is_null());
        if !tekst_ok && !prosba_ok {
            let blad = Value::Object(mapa_z_pol(vec![
                ("kod", Value::String("brak_tresci".to_owned())),
                (
                    "komunikat",
                    Value::String("Treść tej wiadomości już nie jest przechowywana.".to_owned()),
                ),
            ]));
            let _ = self.koniec_wew(st, Some(&p), "blad", Some(blad), Pending::Nieznane, None);
            return None;
        }
        Some(p)
    }

    fn przygotuj_start(&self, pid: &str) -> Option<Map<String, Value>> {
        let mut st = self.stan_lock();
        self.przygotuj_start_wew(&mut st, pid)
    }

    fn wyjatek_wysylki(&self, pid: &str, opis: &str) {
        self.loguj(&format!("jarvo-hq: przebieg {pid}: wysyłka {opis}"));
        let pierwszy = {
            let mut st = self.stan_lock();
            st.ponowione_wewn.insert(pid.to_owned())
        };
        if pierwszy {
            let rej = self.clone();
            let pid = pid.to_owned();
            self.spawn(async move {
                tokio::time::sleep(Duration::from_secs_f64(PONOW_WEWN_S)).await;
                rej.wyslij(&pid).await;
            });
            return;
        }
        let blad = Value::Object(mapa_z_pol(vec![
            ("kod", Value::String("wewnetrzny".to_owned())),
            ("komunikat", Value::String("Wewnętrzny błąd aplikacji.".to_owned())),
        ]));
        let _ = self.koniec(
            self.przebieg(pid).as_ref(),
            "blad",
            Some(blad),
            Pending::Nieznane,
            None,
        );
    }

    async fn wyslij(&self, pid: &str) {
        if let Some(p) = self.przebieg(pid) {
            if jako_tekst(p.get("zaplecze")) == "omp" {
                self.wyslij_omp(pid).await;
                return;
            }
        }
        let Some(p) = self.przygotuj_start(pid) else {
            return;
        };
        let sesja = match p
            .get("sesja_id")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
        {
            Some(s) if !s.is_empty() => s,
            _ => match self.sesja_async(&p).await {
                Ok(s) => s,
                Err(e) => {
                    self.blad_wysylki(pid, e);
                    return;
                }
            },
        };
        let wejscie = match self.wejscie(&p) {
            Ok(v) => v,
            Err(e) => {
                if e.kind() == io::ErrorKind::NotFound {
                    let blad = Value::Object(mapa_z_pol(vec![
                        ("kod", Value::String("odrzucone".to_owned())),
                        (
                            "komunikat",
                            Value::String("Obraz z tej wiadomości zniknął z dysku.".to_owned()),
                        ),
                    ]));
                    let _ = self.koniec(
                        self.przebieg(pid).as_ref(),
                        "blad",
                        Some(blad),
                        Pending::Nieznane,
                        None,
                    );
                } else {
                    self.wyjatek_wysylki(pid, &e.to_string());
                }
                return;
            }
        };
        let Some(p) = self.przebieg(pid) else {
            return;
        };
        if jako_tekst(p.get("stan")) != "wysylanie" {
            return;
        }
        let stop_ponowiony = {
            let st = self.stan_lock();
            st.stop_ponowiony.contains(pid)
        };
        if jako_prawda(p.get("stop_lokalny"))
            && !p.get("wyslany_at").is_some_and(prawdziwa)
            && !stop_ponowiony
        {
            let _ = self.koniec(Some(&p), "zatrzymane", None, Pending::Nieznane, None);
            return;
        }
        let payload = payload_map(&p);
        let tryb = payload
            .get("tryb")
            .and_then(Value::as_str)
            .unwrap_or("pelny");
        let profil = self.profil_bramy(&p);
        let autor = p.get("autor").filter(|v| prawdziwa(v));
        let model = payload.get("model").filter(|v| prawdziwa(v));
        let instrukcje = if jako_prawda(payload.get("czat")) && tryb != "lekki" {
            Some(CZAT)
        } else {
            None
        };
        let c = crate::brama::cialo(&sesja, &wejscie, autor, model, instrukcje);
        let sha = crate::brama::cialo_sha(&c);
        if let Some(stary) = p
            .get("cialo_sha")
            .filter(|v| prawdziwa(v))
            .and_then(Value::as_str)
        {
            if !stary.is_empty() && stary != sha {
                self.loguj(&format!(
                    "jarvo-hq: BŁĄD przebieg {pid}: ciało ponowienia różni się od pierwszego, nie wysyłam"
                ));
                let blad = Value::Object(mapa_z_pol(vec![
                    ("kod", Value::String("wewnetrzny".to_owned())),
                    (
                        "komunikat",
                        Value::String("Wewnętrzny błąd aplikacji przy ponownym wysłaniu.".to_owned()),
                    ),
                ]));
                let _ = self.koniec(
                    self.przebieg(pid).as_ref(),
                    "blad",
                    Some(blad),
                    Pending::Nieznane,
                    None,
                );
                return;
            }
        }
        let p_ok = if !p.get("cialo_sha").is_some_and(prawdziwa)
            || !p.get("sesja_id").is_some_and(prawdziwa)
            || !p.get("wyslany_at").is_some_and(prawdziwa)
        {
            let wyslany = p
                .get("wyslany_at")
                .filter(|v| prawdziwa(v))
                .cloned()
                .unwrap_or_else(|| liczba(zegar()));
            let pola = mapa_z_pol(vec![
                ("sesja_id", Value::String(sesja.clone())),
                ("cialo_sha", Value::String(sha)),
                ("wyslany_at", wyslany),
            ]);
            self.db()
                .ok()
                .and_then(|db| z_k(|k| db.zmien_przebieg(k, pid, pola)).ok().flatten())
                .unwrap_or_else(|| p.clone())
        } else {
            p.clone()
        };
        let idem = p_ok
            .get("idem")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_else(|| format!("jarvo-{pid}"));
        match self.wewn.brama.start(&profil, &c, &idem).await {
            Ok(odp) => {
                {
                    let mut st = self.stan_lock();
                    st.ponowione_wewn.remove(pid);
                    st.pierwszy_blad.remove(pid);
                    st.pierwszy_429.remove(pid);
                }
                self.przyjety(pid, &odp, Some(profil.as_str())).await;
            }
            Err(e) => self.blad_wysylki(pid, e),
        }
    }

    fn blad_wysylki(&self, pid: &str, e: crate::brama::BladBramy) {
        let Some(p) = self.przebieg(pid) else {
            return;
        };
        if jako_tekst(p.get("stan")) != "wysylanie" {
            return;
        }
        let teraz = zegar();
        if jako_prawda(p.get("stop_lokalny")) {
            if e.kod == "niedostepna" && e.dotarlo {
                let pierwszy = {
                    let mut st = self.stan_lock();
                    st.stop_ponowiony.insert(pid.to_owned())
                };
                if pierwszy {
                    let rej = self.clone();
                    let pid_s = pid.to_owned();
                    self.spawn(async move {
                        tokio::time::sleep(Duration::from_secs_f64(1.0)).await;
                        rej.wyslij(&pid_s).await;
                    });
                    return;
                }
            }
            {
                let mut st = self.stan_lock();
                st.stop_ponowiony.remove(pid);
            }
            let _ = self.koniec(Some(&p), "zatrzymane", None, Pending::Nieznane, None);
            return;
        }
        if e.kod == "limit" {
            let (pierwszy, nastepna) = {
                let mut st = self.stan_lock();
                let (mut pierwszy, oczekiwana) = st
                    .pierwszy_429
                    .get(pid)
                    .copied()
                    .unwrap_or((teraz, teraz));
                if teraz - oczekiwana > PRZERWA_429_S {
                    pierwszy = teraz;
                }
                let nastepna = teraz
                    + e.ponow_za.unwrap_or(1.0)
                    + random_uniform01() * 0.5;
                st.pierwszy_429
                    .insert(pid.to_owned(), (pierwszy, nastepna));
                (pierwszy, nastepna)
            };
            if teraz - pierwszy > LIMIT_429_S {
                let blad = Value::Object(mapa_z_pol(vec![
                    ("kod", Value::String("limit_bramy".to_owned())),
                    (
                        "komunikat",
                        Value::String(
                            "Jarvo ma teraz za dużo pracy naraz, spróbuj za chwilę.".to_owned(),
                        ),
                    ),
                ]));
                let _ = self.koniec(Some(&p), "blad", Some(blad), Pending::Nieznane, None);
            } else {
                let pola = mapa_z_pol(vec![("nastepna_proba_at", liczba(nastepna))]);
                let _ = self.przejdz(&p, "kolejka", Some("limit"), false, pola);
            }
            return;
        }
        if e.kod == "niedostepna" {
            let pierwszy = {
                let mut st = self.stan_lock();
                *st.pierwszy_blad.entry(pid.to_owned()).or_insert(teraz)
            };
            let mloda = zegar() - self.wewn.start_at < 120.0;
            let limit = if mloda { BRAMA_MLODA_S } else { BRAMA_LIMIT_S };
            if teraz - pierwszy > limit {
                {
                    let mut st = self.stan_lock();
                    st.pierwszy_blad.remove(pid);
                }
                let blad = Value::Object(mapa_z_pol(vec![
                    ("kod", Value::String("brama_niedostepna".to_owned())),
                    (
                        "komunikat",
                        Value::String("Jarvo nie odpowiada, sprawdź stan.".to_owned()),
                    ),
                ]));
                let _ = self.koniec(Some(&p), "blad", Some(blad), Pending::Nieznane, None);
            } else {
                let proby = jako_i64(p.get("proby"));
                let idx = (proby - 1).clamp(0, ODSTEPY_BRAMY.len() as i64 - 1) as usize;
                let odstep = ODSTEPY_BRAMY[idx];
                let pola = mapa_z_pol(vec![("nastepna_proba_at", liczba(teraz + odstep))]);
                let _ = self.przejdz(&p, "kolejka", Some("brama"), false, pola);
            }
            return;
        }
        if e.kod == "klucz" {
            let blad = Value::Object(mapa_z_pol(vec![
                ("kod", Value::String("klucz".to_owned())),
                (
                    "komunikat",
                    Value::String("Brakuje klucza profilu tego agenta albo jest zły.".to_owned()),
                ),
            ]));
            let _ = self.koniec(Some(&p), "blad", Some(blad), Pending::Nieznane, None);
            return;
        }
        if e.kod == "konflikt" && e.typ.as_deref() == Some("idempotency_key_conflict") {
            self.loguj(&format!(
                "jarvo-hq: BŁĄD przebieg {pid}: idempotency_key_conflict (ciało różne od pierwszego); czekam na wiersz"
            ));
            let mut st = self.stan_lock();
            st.konflikty.entry(pid.to_owned()).or_insert(teraz);
            return;
        }
        let surowy = skroc(&crate::utajnij(&e.komunikat), 300);
        let dostawca = self.dostawca_przebiegu(&p);
        let (model, adres) = self.lokalny_kontekst(&p);
        if let Some(b) = blad_uwierzytelnienia(
            &surowy,
            e.typ.as_deref(),
            &dostawca,
            &model,
            &adres,
        ) {
            let _ = self.koniec(Some(&p), "blad", Some(b), Pending::Nieznane, None);
            return;
        }
        let zrodlo = if e.komunikat.is_empty() {
            "Brama odrzuciła wiadomość.".to_owned()
        } else {
            e.komunikat.clone()
        };
        let blad = Value::Object(mapa_z_pol(vec![
            ("kod", Value::String("odrzucone".to_owned())),
            (
                "komunikat",
                Value::String(skroc(&crate::utajnij(&zrodlo), 300)),
            ),
        ]));
        let _ = self.koniec(Some(&p), "blad", Some(blad), Pending::Nieznane, None);
    }

    async fn przyjety(&self, pid: &str, odp: &Value, agent: Option<&str>) {
        let run_id = st_txt(odp, "run_id");
        let status = {
            let s = st_txt(odp, "status");
            if s.is_empty() { "started".to_owned() } else { s }
        };
        let Some(p) = self.przebieg(pid) else {
            if !run_id.is_empty() && !BRAMA_KONCOWE.contains(&status.as_str()) {
                if let Some(ag) = agent {
                    self.loguj(&format!(
                        "jarvo-hq: przebieg {pid}: przyjęty po usunięciu, zatrzymuję w bramie"
                    ));
                    self.stop_w_bramie(pid, ag, &run_id, true).await;
                }
            }
            return;
        };
        if hq_rozmowy_koncowy(&p) {
            if !run_id.is_empty() && !BRAMA_KONCOWE.contains(&status.as_str()) {
                if let Some(ag) = agent {
                    self.loguj(&format!(
                        "jarvo-hq: przebieg {pid}: przyjęty po usunięciu, zatrzymuję w bramie"
                    ));
                    self.stop_w_bramie(pid, ag, &run_id, true).await;
                }
            }
            return;
        }
        let profil = self.profil_bramy(&p);
        let p = self.przejdz(
            &p,
            "przyjety",
            None,
            false,
            mapa_z_pol(vec![
                ("run_id", Value::String(run_id.clone())),
                ("przyjety_at", liczba(zegar())),
                ("nastepna_proba_at", Value::Null),
            ]),
        );
        if odp.get("replayed").is_some_and(prawdziwa) {
            self.loguj(&format!(
                "jarvo-hq: przebieg {pid}: brama zwróciła istniejący przebieg ({status})"
            ));
        }
        if BRAMA_KONCOWE.contains(&status.as_str()) {
            let st_map = match self.wewn.brama.stan(&profil, &run_id).await {
                Ok(s) => s,
                Err(_) => Value::Object(mapa_z_pol(vec![(
                    "status",
                    Value::String(status.clone()),
                )])),
            };
            self.koniec_ze_statusu(Some(&p), &st_map);
            return;
        }
        if jako_prawda(p.get("stop_lokalny")) {
            self.stop_bramy(&p).await;
        }
        if odp.get("replayed").is_some_and(prawdziwa) && !matches!(status.as_str(), "started" | "queued") {
            self.zmien(
                &p,
                mapa_z_pol(vec![("odlaczony", Value::Bool(true))]),
            );
            self.odpytuj_start(pid);
            return;
        }
        self.sluchaj_start(pid);
    }

    fn sluchaj_start(&self, pid: &str) {
        let mut st = self.stan_lock();
        if st.sluchacze.get(pid).is_some_and(|h| !h.is_finished()) {
            return;
        }
        let rej = self.clone();
        let pid_s = pid.to_owned();
        if let Ok(handle) = Handle::try_current() {
            let h = handle.spawn(async move {
                rej.sluchaj(&pid_s).await;
            });
            st.sluchacze.insert(pid.to_owned(), h);
        }
    }

    async fn sluchaj(&self, pid: &str) {
        let Some(p) = self.przebieg(pid) else {
            return;
        };
        let run_id = jako_tekst(p.get("run_id"));
        if run_id.is_empty() {
            return;
        }
        {
            let mut st = self.stan_lock();
            st.dziennik(pid);
        }
        let profil = self.profil_bramy(&p);
        let mut strumien = self.wewn.brama.zdarzenia(&profil, &run_id);
        let mut koniec = false;
        while let Some(wynik) = strumien.next().await {
            if !self.wewn.dziala.load(Ordering::SeqCst) {
                return;
            }
            match wynik {
                Ok(ev) => {
                    if self.zdarzenie(pid, &ev) {
                        koniec = true;
                        break;
                    }
                }
                Err(e) => {
                    self.loguj(&format!(
                        "jarvo-hq: przebieg {pid}: strumień zdarzeń zerwany ({})",
                        e.kod
                    ));
                    break;
                }
            }
        }
        {
            let mut st = self.stan_lock();
            st.sluchacze.remove(pid);
        }
        if !koniec && self.wewn.dziala.load(Ordering::SeqCst) {
            if let Some(p) = self.przebieg(pid) {
                if !hq_rozmowy_koncowy(&p) {
                    let _ = self.zmien(&p, mapa_z_pol(vec![("odlaczony", Value::Bool(true))]));
                    self.odpytuj_start(pid);
                }
            }
        }
    }

    fn odpytuj_start(&self, pid: &str) {
        let mut st = self.stan_lock();
        if st.odpytywane.get(pid).is_some_and(|h| !h.is_finished()) {
            return;
        }
        let rej = self.clone();
        let pid_s = pid.to_owned();
        if let Ok(handle) = Handle::try_current() {
            let h = handle.spawn(async move {
                rej.odpytuj(&pid_s).await;
            });
            st.odpytywane.insert(pid.to_owned(), h);
        }
    }

    async fn odpytuj(&self, pid: &str) {
        while self.wewn.dziala.load(Ordering::SeqCst) {
            let Some(p) = self.przebieg(pid) else {
                break;
            };
            let run_id = jako_tekst(p.get("run_id"));
            if hq_rozmowy_koncowy(&p) || run_id.is_empty() {
                break;
            }
            let profil = self.profil_bramy(&p);
            match self.wewn.brama.stan(&profil, &run_id).await {
                Err(e) => {
                    if e.kod == "brak" {
                        let mut st = self.stan_lock();
                        st.brak_404.entry(pid.to_owned()).or_insert(zegar());
                    }
                    tokio::time::sleep(Duration::from_secs_f64(odstep_odpytania())).await;
                    continue;
                }
                Ok(status) => {
                    {
                        let mut st = self.stan_lock();
                        st.brak_404.remove(pid);
                    }
                    let Some(p) = self.przebieg(pid) else {
                        break;
                    };
                    if hq_rozmowy_koncowy(&p) {
                        break;
                    }
                    let s = st_txt(&status, "status");
                    if BRAMA_KONCOWE.contains(&s.as_str()) {
                        self.koniec_ze_statusu(Some(&p), &status);
                    } else {
                        self.ze_statusu(&p, &status);
                    }
                    let Some(p) = self.przebieg(pid) else {
                        break;
                    };
                    if hq_rozmowy_koncowy(&p) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs_f64(odstep_odpytania())).await;
                }
            }
        }
        let mut st = self.stan_lock();
        st.odpytywane.remove(pid);
    }

    fn ze_statusu(&self, p: &Map<String, Value>, st_map: &Value) {
        let s = st_txt(st_map, "status");
        if s == "waiting_for_approval" {
            let a = st_map
                .get("approval")
                .filter(|v| v.is_object())
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new()));
            let rid = st_txt(&a, "request_id");
            let wygasle = {
                let st = self.stan_lock();
                st.wygasle.contains_key(&rid)
            };
            let biezacy = p
                .get("zgoda")
                .and_then(Value::as_object)
                .and_then(|z| z.get("request_id"))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_default();
            if !rid.is_empty() && !wygasle && biezacy != rid {
                let komentarz = {
                    let st = self.stan_lock();
                    st.dzienniki
                        .get(&jako_tekst(p.get("id")))
                        .map(|d| d.komentarz.clone())
                        .unwrap_or_default()
                };
                let mut st = self.stan_lock();
                self.prosba_o_zgode_wew(&mut st, p, &a, &komentarz);
            }
        } else if s == "running" {
            if jako_tekst(p.get("stan")) == "czeka_na_zgode" {
                let mut st = self.stan_lock();
                self.po_zgodzie_wew(&mut st, p);
            }
        } else if s == "stopping" && jako_tekst(p.get("stan")) != "zatrzymywanie" {
            let _ = self.przejdz(p, "zatrzymywanie", None, false, Map::new());
        }
    }
}

struct ObiektyJson;

impl hq_kontekst::Obiekty for ObiektyJson {
    type Obiekt = Value;
    type Blad = String;

    fn prawda(&mut self, o: &Value) -> Result<bool, String> {
        Ok(prawdziwa(o))
    }

    fn tekst(&mut self, o: &Value) -> Result<String, String> {
        Ok(match o {
            Value::String(s) => s.clone(),
            other => serde_json::to_string(other).unwrap_or_default(),
        })
    }

    fn liczba(&mut self, o: &Value) -> Result<f64, String> {
        o.as_f64().ok_or_else(|| format!("zła liczba: {o}"))
    }

    fn tekst_obiekt(&mut self, s: &str) -> Value {
        Value::String(s.to_owned())
    }

    fn rowne(&mut self, a: &Value, b: &Value) -> Result<bool, String> {
        Ok(a == b)
    }

    fn iteruj(&mut self, o: &Value) -> Result<Vec<Value>, String> {
        o.as_array()
            .cloned()
            .ok_or_else(|| format!("nie iteruje: {o}"))
    }

    fn zawiera(&mut self, o: &Value, e: &Value) -> Result<bool, String> {
        Ok(match o {
            Value::Array(a) => a.contains(e),
            Value::String(s) => e.as_str().is_some_and(|e| s.contains(e)),
            Value::Object(m) => e.as_str().is_some_and(|k| m.contains_key(k)),
            _ => false,
        })
    }

    fn get(&mut self, o: &Value, k: &str) -> Result<Value, String> {
        Ok(o.get(k).cloned().unwrap_or(Value::Null))
    }

    fn get_dom(&mut self, o: &Value, k: &str, d: &Value) -> Result<Value, String> {
        Ok(o.get(k).cloned().unwrap_or_else(|| d.clone()))
    }

    fn indeks(&mut self, o: &Value, k: &str) -> Result<Value, String> {
        o.get(k).cloned().ok_or_else(|| format!("KeyError: {k}"))
    }

    fn utajnij_domyslny(&mut self, t: &str) -> Result<String, String> {
        Ok(crate::utajnij(t))
    }

    fn znajdz_sciezki(&mut self, _t: &str) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
}

fn hq_rozmowy_koncowy(p: &Map<String, Value>) -> bool {
    hq_rozmowy::STANY_KONCOWE.contains(&jako_tekst(p.get("stan")).as_str())
}

impl Rejestr {
    fn linie_dopisku(tekst: Option<&Value>) -> Vec<String> {
        let t = tekst
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default();
        let t = hq_rdzen_strip(&t);
        if t.is_empty() {
            Vec::new()
        } else {
            t.split('\n').map(str::to_owned).collect()
        }
    }

    fn podzial(linie: &[String], teksty: &[Vec<String>]) -> Option<HashSet<usize>> {
        let n = linie.len();
        let k = teksty.len();
        let mut ile = vec![vec![0u8; k + 1]; n + 1];
        for j in 0..=k {
            ile[n][j] = 1;
        }
        for i in (0..n).rev() {
            for j in (0..k).rev() {
                let t = &teksty[j];
                let mut w = ile[i][j + 1] as u16;
                if !t.is_empty() && i + t.len() <= n && linie[i..i + t.len()] == t[..] {
                    w += ile[i + t.len()][j + 1] as u16;
                }
                ile[i][j] = w.min(2) as u8;
            }
        }
        if ile[0][0] != 1 {
            return None;
        }
        let mut wrocily = HashSet::new();
        let mut i = 0usize;
        for (j, t) in teksty.iter().enumerate() {
            if !t.is_empty() && i + t.len() <= n && linie[i..i + t.len()] == t[..] && ile[i + t.len()][j + 1] == 1 {
                wrocily.insert(j);
                i += t.len();
            }
        }
        Some(wrocily)
    }

    fn rozdziel(
        &self,
        kandydaci: &[Map<String, Value>],
        pending: &Pending,
        niepewne: bool,
        sprzed_startu: &HashSet<String>,
    ) -> HashMap<String, String> {
        let mut out = HashMap::new();
        let Pending::Znane(v) = pending else {
            for q in kandydaci {
                out.insert(jako_tekst(q.get("id")), "sprawdz".to_owned());
            }
            return out;
        };
        let tekst = match v {
            Value::Array(a) => a
                .iter()
                .map(hq_rozmowy::tekst_z_value)
                .collect::<Vec<_>>()
                .join("\n"),
            other if prawdziwa(other) => hq_rozmowy::tekst_z_value(other),
            _ => String::new(),
        };
        let linie: Vec<String> = if tekst.is_empty() {
            Vec::new()
        } else {
            tekst.split('\n').map(str::to_owned).collect()
        };
        let teksty: Vec<Vec<String>> = kandydaci
            .iter()
            .map(|q| Self::linie_dopisku(payload_get(q, "prosba")))
            .collect();
        let wrocily = Self::podzial(&linie, &teksty);
        let Some(wrocily) = wrocily else {
            for q in kandydaci {
                out.insert(jako_tekst(q.get("id")), "sprawdz".to_owned());
            }
            return out;
        };
        let zostal = if niepewne { "sprawdz" } else { "wlaczony" };
        for (i, q) in kandydaci.iter().enumerate() {
            let id = jako_tekst(q.get("id"));
            let decyzja = if wrocily.contains(&i) {
                "wrocil"
            } else if sprzed_startu.contains(&id) {
                "sprawdz"
            } else {
                zostal
            };
            out.insert(id, decyzja.to_owned());
        }
        out
    }

    fn dopisane_po_wew(
        &self,
        st: &mut StanWewnetrzny,
        p: &Map<String, Value>,
        stan: &str,
        pending: Pending,
    ) {
        let pid = jako_tekst(p.get("id"));
        let wid = jako_tekst(p.get("watek_id"));
        {
            let dz = st.dziennik(&pid);
            if dz.koniec_at.is_none() {
                dz.koniec_at = Some(zegar());
            }
        }
        let Ok(db) = self.db() else {
            return;
        };
        let kandydaci: Vec<Map<String, Value>> = db
            .przebiegi_watku(db.polaczenie(), &wid, true)
            .unwrap_or_default()
            .into_iter()
            .filter(|q| {
                jako_tekst(q.get("stan")) == "dopisany"
                    && jako_tekst(q.get("dopisany_do")) == pid
            })
            .collect();
        if kandydaci.is_empty() {
            return;
        }
        let niepewne = matches!(stan, "zatrzymane" | "przerwane");
        let mut decyzje = self.rozdziel(&kandydaci, &pending, niepewne, &st.sprzed_startu);
        for q in &kandydaci {
            let qid = jako_tekst(q.get("id"));
            if jako_tekst(q.get("zaplecze")) == "omp" {
                decyzje.insert(qid, "sprawdz".to_owned());
                continue;
            }
            if !st.w_locie.contains(&qid)
                && !st.steer_wyslany.contains(&qid)
                && !st.sprzed_startu.contains(&qid)
            {
                if self.steer_juz_w_state(q, p) {
                    st.steer_wyslany.insert(qid);
                    if let Some(wpis_id) = q
                        .get("wpis_id")
                        .filter(|v| prawdziwa(v))
                        .and_then(Value::as_str)
                    {
                        if let Ok(Some(wpis)) = db.wpis(db.polaczenie(), wpis_id) {
                            self.zaznacz_ciecie_wew(st, &pid, &wpis);
                        }
                    }
                } else {
                    decyzje.insert(qid, "wrocil".to_owned());
                }
            }
        }
        if let Some(dz) = st.dzienniki.get_mut(&pid) {
            dz.dopisane = decyzje;
        }
        for q in &kandydaci {
            st.sprzed_startu.remove(&jako_tekst(q.get("id")));
        }
        for q in &kandydaci {
            let qid = jako_tekst(q.get("id"));
            if !st.w_locie.contains(&qid) {
                let _ = self.dopisany_po_koncu_wew(st, q, Some(p));
            }
        }
    }

    fn dopisany_po_koncu_wew(
        &self,
        st: &mut StanWewnetrzny,
        q: &Map<String, Value>,
        cel: Option<&Map<String, Value>>,
    ) -> Map<String, Value> {
        let decyzja = cel
            .and_then(|c| st.dzienniki.get(&jako_tekst(c.get("id"))))
            .and_then(|d| d.dopisane.get(&jako_tekst(q.get("id"))))
            .cloned();
        match decyzja.as_deref() {
            Some("wrocil") => {
                st.steer_wyslany.remove(&jako_tekst(q.get("id")));
                let powod = if cel.is_some_and(|c| jako_prawda(c.get("stop_lokalny"))) {
                    "wstrzymane"
                } else {
                    "zajety_agent"
                };
                self.przejdz_wew(st, q, "kolejka", Some(powod), false, Map::new())
            }
            Some("wlaczony") => {
                st.steer_wyslany.remove(&jako_tekst(q.get("id")));
                self.koniec_wew(st, Some(q), "wlaczony", None, Pending::Nieznane, None)
                    .unwrap_or_else(|| q.clone())
            }
            _ => q.clone(),
        }
    }

    fn dopisany_z_osi_wew(&self, st: &mut StanWewnetrzny, q: &Map<String, Value>) {
        let tekst = jako_tekst(payload_get(q, "prosba"));
        let profil = self.profil_bramy(q);
        let rodowod = self.rodowod(q);
        let od_ts = jako_f64(q.get("utworzony_at")).unwrap_or(0.0) - OKNO_SHA;
        let steery = self.steery_po(&profil, &rodowod, od_ts);
        let pid = jako_tekst(q.get("id"));
        let Some(q) = self.przebieg(&pid) else {
            return;
        };
        if jako_tekst(q.get("stan")) != "dopisany" {
            return;
        }
        st.sprzed_startu.remove(&pid);
        st.steer_wyslany.remove(&pid);
        if !tekst.trim().is_empty() && steery.iter().any(|t| dopisek_w_steerze(t, &tekst)) {
            let _ = self.koniec_wew(st, Some(&q), "wlaczony", None, Pending::Nieznane, None);
        } else {
            let _ = self.przejdz_wew(st, &q, "kolejka", Some("wstrzymane"), false, Map::new());
        }
    }

    fn po_steerze_wew(&self, st: &mut StanWewnetrzny, q: &Map<String, Value>) -> Map<String, Value> {
        let pid = jako_tekst(q.get("id"));
        let q = self.przebieg(&pid).unwrap_or_else(|| q.clone());
        let cel = q
            .get("dopisany_do")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .and_then(|id| self.przebieg(&id));
        if jako_tekst(q.get("stan")) == "dopisany"
            && cel.as_ref().is_none_or(hq_rozmowy_koncowy)
        {
            let q2 = self.dopisany_po_koncu_wew(st, &q, cel.as_ref());
            if jako_tekst(q2.get("stan")) != "dopisany" {
                return q2;
            }
        }
        self.nadaj_stan_wew(st, &q);
        self.status_watku(&jako_tekst(q.get("watek_id")));
        q
    }

    pub(crate) fn do_dopisania(
        &self,
        wid: &str,
        agent: &str,
        auto: bool,
    ) -> (Option<Map<String, Value>>, String) {
        let Ok(db) = self.db() else {
            return (None, String::new());
        };
        let aktywne = db.przebiegi_watku(db.polaczenie(), wid, true).unwrap_or_default();
        let akt: Vec<Map<String, Value>> = aktywne
            .into_iter()
            .filter(|p| {
                let a = jako_tekst(p.get("agent"));
                let rola = {
                    let r = jako_tekst(p.get("rola"));
                    if r.is_empty() { "rozmowa".to_owned() } else { r }
                };
                let zrodlo = jako_tekst(p.get("zrodlo"));
                let stan = jako_tekst(p.get("stan"));
                a == agent
                    && rola == "rozmowa"
                    && zrodlo != "nadzor"
                    && hq_rozmowy::STANY_W_LIMICIE.contains(&stan.as_str())
            })
            .collect();
        let Some(p) = akt.into_iter().next() else {
            return (None, String::new());
        };
        let stan = jako_tekst(p.get("stan"));
        if stan == "czeka_na_zgode" || stan == "zatrzymywanie" {
            return (
                None,
                if stan == "czeka_na_zgode" {
                    "zgoda".to_owned()
                } else {
                    "zatrzymywanie".to_owned()
                },
            );
        }
        if auto && stan != "pracuje" {
            return (None, "wysylanie".to_owned());
        }
        if jako_tekst(p.get("zaplecze")) == "omp" {
            if stan == "przyjety" && jako_tekst(p.get("powod")) == "terminal" {
                return (None, "terminal".to_owned());
            }
            if stan != "przyjety" && stan != "pracuje" {
                return (None, "wysylanie".to_owned());
            }
            if stan == "pracuje" && self.omp_stara_tura(&p) {
                return (None, "stara_skrzynka".to_owned());
            }
            return (Some(p), String::new());
        }
        if matches!(stan.as_str(), "pracuje" | "czeka_na_ture" | "przyjety")
            && p.get("run_id").is_some_and(prawdziwa)
        {
            return (Some(p), String::new());
        }
        (None, "wysylanie".to_owned())
    }

    async fn dopisz_z_kolejki(
        &self,
        pid: &str,
        cel_id: &str,
        klucz: Option<&str>,
        recznie: bool,
    ) -> Result<Map<String, Value>, BladRejestru> {
        let (q, powod, payload_orig, tekst) = {
            let mut st = self.stan_lock();
            let Some(q) = self.przebieg(pid) else {
                return Err(BladRejestru::nowy(404, "brak", "Nie ma takiej pracy.", "No such run."));
            };
            if jako_tekst(q.get("stan")) != "kolejka" {
                return Err(BladRejestru::nowy(
                    409,
                    "nieaktywny",
                    "Ta wiadomość już nie czeka w kolejce.",
                    "This message is no longer queued.",
                ));
            }
            let powod = {
                let p = jako_tekst(q.get("powod"));
                if p.is_empty() { "start".to_owned() } else { p }
            };
            if TRZYMANE.contains(&powod.as_str()) && !recznie {
                return Err(BladRejestru::nowy(
                    409,
                    "nieaktywny",
                    "Wiadomość wstrzymana.",
                    "Message on hold.",
                ));
            }
            let payload = payload_map(&q);
            let tekst = payload
                .get("prosba")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_default();
            let mut pola = Map::new();
            pola.insert("dopisany_do".to_owned(), Value::String(cel_id.to_owned()));
            if let Some(k) = klucz {
                let mut p2 = payload.clone();
                p2.insert("klucz_dopisz".to_owned(), Value::String(k.to_owned()));
                pola.insert("payload".to_owned(), Value::Object(p2));
            }
            let q2 = self.przejdz_wew(&mut st, &q, "dopisany", None, false, pola);
            if jako_tekst(q2.get("stan")) != "dopisany" {
                return Err(BladRejestru::nowy(
                    409,
                    "nieaktywny",
                    "Ta wiadomość już nie czeka w kolejce.",
                    "This message is no longer queued.",
                ));
            }
            st.w_locie.insert(pid.to_owned());
            (q2, powod, payload, tekst)
        };
        if let Ok(db) = self.db() {
            if let Some(wpis_id) = q
                .get("wpis_id")
                .filter(|v| prawdziwa(v))
                .and_then(Value::as_str)
            {
                if let Ok(Some(wpis)) = db.wpis(db.polaczenie(), wpis_id) {
                    self.zaznacz_ciecie(cel_id, &wpis);
                }
            }
        }
        let cel = self.przebieg(cel_id);
        if cel
            .as_ref()
            .is_some_and(|c| jako_tekst(c.get("zaplecze")) == "omp")
        {
            let wynik = self.omp_dopisz(&q, pid);
            let mut st = self.stan_lock();
            st.w_locie.remove(pid);
            match wynik {
                Ok(v) => {
                    st.omp_wyslane.insert(pid.to_owned());
                    let tryb = jako_tekst(v.get("tryb"));
                    let agent = jako_tekst(q.get("agent"));
                    self.loguj(&format!(
                        "jarvo-hq: przebieg {pid} {agent} kolejka→dopisany (do {cel_id}, {})",
                        if tryb.is_empty() { "?" } else { tryb.as_str() }
                    ));
                    let q_akt = self.przebieg(pid).unwrap_or_else(|| q.clone());
                    let q_akt = if tryb == "kolejka" {
                        let teraz = zegar();
                        let pola = mapa_z_pol(vec![
                            ("dopisany_do", Value::Null),
                            ("wyslany_at", liczba(teraz)),
                            ("przyjety_at", liczba(teraz)),
                        ]);
                        self.przejdz_wew(
                            &mut st,
                            &q_akt,
                            "przyjety",
                            Some("kolejka"),
                            false,
                            pola,
                        )
                    } else {
                        self.nadaj_stan_wew(&mut st, &q_akt);
                        q_akt
                    };
                    let wid = jako_tekst(q_akt.get("watek_id"));
                    drop(st);
                    self.status_watku(&wid);
                    self.sledz_omp(pid);
                    return Ok(self.przebieg(pid).unwrap_or(q_akt));
                }
                Err(_) => {
                    let cel_akt = self.przebieg(cel_id);
                    let powod_rew = if cel_akt.as_ref().is_some_and(|c| {
                        jako_prawda(c.get("stop_lokalny"))
                            || matches!(
                                jako_tekst(c.get("stan")).as_str(),
                                "zatrzymywanie" | "zatrzymane"
                            )
                    }) {
                        "wstrzymane".to_owned()
                    } else {
                        powod
                    };
                    let q_akt = self.przebieg(pid).unwrap_or(q);
                    let mut pola = Map::new();
                    pola.insert("dopisany_do".to_owned(), Value::Null);
                    if klucz.is_some() {
                        pola.insert("payload".to_owned(), Value::Object(payload_orig));
                    }
                    let _ = self.przejdz_wew(
                        &mut st,
                        &q_akt,
                        "kolejka",
                        Some(powod_rew.as_str()),
                        false,
                        pola,
                    );
                    st.omp_wyslane.remove(pid);
                    drop(st);
                    self.obudz();
                    return Err(BladRejestru::nowy(
                        409,
                        "nieaktywny",
                        "Agent właśnie kończy, wiadomość pójdzie normalnie.",
                        "The agent is finishing, the message will be sent normally.",
                    ));
                }
            }
        }
        let wynik = if cel.as_ref().is_none_or(|c| jako_tekst(c.get("zaplecze")) == "omp") {
            Err(self.blad_bramy_wewnetrzny("rozmówca niedostępny"))
        } else {
            let cel = cel.as_ref().unwrap();
            let run_id = jako_tekst(cel.get("run_id"));
            let profil = self.profil_bramy(cel);
            self.wewn.brama.dopisz(&profil, &run_id, &tekst).await
        };
        let mut st = self.stan_lock();
        st.w_locie.remove(pid);
        match wynik {
            Ok(_) => {
                st.steer_wyslany.insert(pid.to_owned());
                let q_akt = self.przebieg(pid).unwrap_or(q);
                self.loguj(&format!(
                    "jarvo-hq: przebieg {pid} {} kolejka→dopisany (do {cel_id})",
                    jako_tekst(q_akt.get("agent"))
                ));
                Ok(self.po_steerze_wew(&mut st, &q_akt))
            }
            Err(e) => {
                let niepewne = e.dotarlo
                    || matches!(e.status, Some(200 | 201 | 202 | 408))
                    || e.status.unwrap_or(0) >= 500;
                if niepewne {
                    st.sprzed_startu.insert(pid.to_owned());
                    if let Some(dz) = st.dzienniki.get_mut(cel_id) {
                        if dz.dopisane.get(pid).map(String::as_str) == Some("wlaczony") {
                            dz.dopisane.insert(pid.to_owned(), "sprawdz".to_owned());
                        }
                    }
                    let q_akt = self.przebieg(pid).unwrap_or(q);
                    return Ok(self.po_steerze_wew(&mut st, &q_akt));
                }
                let cel_akt = self.przebieg(cel_id);
                let powod_rew = if cel_akt.as_ref().is_some_and(|c| {
                    jako_prawda(c.get("stop_lokalny"))
                        || matches!(
                            jako_tekst(c.get("stan")).as_str(),
                            "zatrzymywanie" | "zatrzymane"
                        )
                }) {
                    "wstrzymane".to_owned()
                } else {
                    powod
                };
                let q_akt = self.przebieg(pid).unwrap_or(q);
                let mut pola = Map::new();
                pola.insert("dopisany_do".to_owned(), Value::Null);
                if klucz.is_some() {
                    pola.insert("payload".to_owned(), Value::Object(payload_orig));
                }
                let _ = self.przejdz_wew(
                    &mut st,
                    &q_akt,
                    "kolejka",
                    Some(powod_rew.as_str()),
                    false,
                    pola,
                );
                self.obudz();
                Err(BladRejestru::nowy(
                    409,
                    "nieaktywny",
                    "Agent właśnie kończy, wiadomość pójdzie normalnie.",
                    "The agent is finishing, the message will be sent normally.",
                ))
            }
        }
    }

    fn auto_dopisz_wew(&self, st: &mut StanWewnetrzny, p: &Map<String, Value>) -> bool {
        if !auto_dopisek_wlaczony() {
            return false;
        }
        let zrodlo = {
            let z = jako_tekst(p.get("zrodlo"));
            if z.is_empty() { "wlasciciel".to_owned() } else { z }
        };
        let rola = {
            let r = jako_tekst(p.get("rola"));
            if r.is_empty() { "rozmowa".to_owned() } else { r }
        };
        if zrodlo != "wlasciciel" || rola != "rozmowa" {
            return false;
        }
        let wid = jako_tekst(p.get("watek_id"));
        let agent = jako_tekst(p.get("agent"));
        let (cel, _powod) = self.do_dopisania(&wid, &agent, true);
        let Some(cel) = cel else {
            return false;
        };
        let cel_id = jako_tekst(cel.get("id"));
        let pid = jako_tekst(p.get("id"));
        if st.auto_proby.get(&pid) == Some(&cel_id) {
            return false;
        }
        st.auto_proby.insert(pid.clone(), cel_id.clone());
        self.loguj(&format!(
            "jarvo-hq: przebieg {pid} {agent}: z kolejki dopisany sam do {cel_id}"
        ));
        let rej = self.clone();
        self.spawn(async move {
            let _ = rej.dopisz_z_kolejki(&pid, &cel_id, None, false).await;
        });
        true
    }

    pub(crate) async fn anuluj(&self, pid: &str) -> Result<Map<String, Value>, BladRejestru> {
        let mut st = self.stan_lock();
        let p = self.przebieg(pid).ok_or_else(|| {
            BladRejestru::nowy(404, "brak", "Nie ma takiej pracy.", "No such run.")
        })?;
        if jako_tekst(p.get("stan")) != "kolejka" {
            return Err(BladRejestru::nowy(
                409,
                "nieaktywny",
                "Anulować można tylko wiadomość, która czeka w kolejce.",
                "Only a queued message can be cancelled.",
            ));
        }
        Ok(self
            .koniec_wew(&mut st, Some(&p), "anulowane", None, Pending::Nieznane, None)
            .unwrap_or(p))
    }

    pub(crate) async fn anuluj_dopisany(&self, pid: &str) -> Result<Map<String, Value>, BladRejestru> {
        let mut st = self.stan_lock();
        let p = self.przebieg(pid).ok_or_else(|| {
            BladRejestru::nowy(404, "brak", "Nie ma takiej pracy.", "No such run.")
        })?;
        let stan = jako_tekst(p.get("stan"));
        if stan == "dopisany" {
            if st.w_locie.contains(pid) {
                return Ok(p);
            }
            return Ok(self
                .koniec_wew(&mut st, Some(&p), "anulowane", None, Pending::Nieznane, None)
                .unwrap_or(p));
        }
        if stan != "kolejka" {
            return Err(BladRejestru::nowy(
                409,
                "nieaktywny",
                "Anulować można tylko wiadomość, która czeka w kolejce.",
                "Only a queued message can be cancelled.",
            ));
        }
        Ok(self
            .koniec_wew(&mut st, Some(&p), "anulowane", None, Pending::Nieznane, None)
            .unwrap_or(p))
    }

    pub(crate) async fn wyslij_teraz(&self, pid: &str) -> Result<Map<String, Value>, BladRejestru> {
        let mut st = self.stan_lock();
        let p = self.przebieg(pid).ok_or_else(|| {
            BladRejestru::nowy(404, "brak", "Nie ma takiej pracy.", "No such run.")
        })?;
        if jako_tekst(p.get("stan")) != "kolejka"
            || !matches!(jako_tekst(p.get("powod")).as_str(), "wstrzymane" | "misja")
        {
            return Err(BladRejestru::nowy(
                409,
                "nieaktywny",
                "„Wyślij teraz” działa tylko dla wstrzymanej wiadomości.",
                "“Send now” works only for a held message.",
            ));
        }
        let p = self.przejdz_wew(
            &mut st,
            &p,
            "kolejka",
            Some("start"),
            true,
            mapa_z_pol(vec![("nastepna_proba_at", Value::Null)]),
        );
        st.pierwszy_429.remove(pid);
        drop(st);
        self.obudz();
        Ok(p)
    }

    fn wstrzymaj_kolejke(&self, p: &Map<String, Value>) {
        let wid = jako_tekst(p.get("watek_id"));
        let agent = jako_tekst(p.get("agent"));
        let rola = {
            let r = jako_tekst(p.get("rola"));
            if r.is_empty() { "rozmowa".to_owned() } else { r }
        };
        let Ok(db) = self.db() else {
            return;
        };
        let lista = db
            .przebiegi_watku(db.polaczenie(), &wid, true)
            .unwrap_or_default();
        let pid = jako_tekst(p.get("id"));
        for q in lista {
            if jako_tekst(q.get("id")) == pid {
                continue;
            }
            let rola_q = {
                let r = jako_tekst(q.get("rola"));
                if r.is_empty() { "rozmowa".to_owned() } else { r }
            };
            if jako_tekst(q.get("agent")) == agent
                && rola_q == rola
                && jako_tekst(q.get("stan")) == "kolejka"
                && jako_tekst(q.get("powod")) != "wstrzymane"
            {
                let _ = self.przejdz(&q, "kolejka", Some("wstrzymane"), false, Map::new());
            }
        }
    }

    fn przerwij_lokalny(&self, _p: &Map<String, Value>) {}

    pub(crate) async fn stop(&self, pid: &str) -> Result<Map<String, Value>, BladRejestru> {
        let p = self.przebieg(pid).ok_or_else(|| {
            BladRejestru::nowy(404, "brak", "Nie ma takiej pracy.", "No such run.")
        })?;
        let stan = jako_tekst(p.get("stan"));
        if jako_tekst(p.get("zaplecze")) == "omp" && stan != "zatrzymywanie" {
            return self.stop_omp(&p);
        }
        if stan == "zatrzymywanie" {
            let w_probach = {
                let st = self.stan_lock();
                st.stop_proby.contains_key(pid)
            };
            if jako_prawda(p.get("stop_lokalny")) && !w_probach {
                return Ok(p);
            }
            {
                let mut st = self.stan_lock();
                st.stop_proby.remove(pid);
            }
            self.wstrzymaj_kolejke(&p);
            let p = if !jako_prawda(p.get("stop_lokalny")) {
                self.zmien(&p, mapa_z_pol(vec![("stop_lokalny", Value::Bool(true))]))
            } else {
                p
            };
            self.stop_bramy(&p).await;
            self.przerwij_lokalny(&p);
            return Ok(self.przebieg(pid).unwrap_or(p));
        }
        let dozwolone = stan == "wysylanie"
            || matches!(
                stan.as_str(),
                "przyjety" | "pracuje" | "czeka_na_ture" | "czeka_na_zgode"
            );
        if !dozwolone {
            return Err(BladRejestru::nowy(
                409,
                "nieaktywny",
                "Ta praca już się nie toczy.",
                "This run is not active.",
            ));
        }
        self.wstrzymaj_kolejke(&p);
        if stan == "wysylanie" {
            let p = self.zmien(&p, mapa_z_pol(vec![("stop_lokalny", Value::Bool(true))]));
            return Ok(p);
        }
        let p = self.przejdz(
            &p,
            "zatrzymywanie",
            None,
            false,
            mapa_z_pol(vec![("stop_lokalny", Value::Bool(true))]),
        );
        if !p.get("run_id").is_some_and(prawdziwa) {
            self.loguj(&format!(
                "jarvo-hq: przebieg {pid}: stop bez run_id, czekam na koniec tury w state.db"
            ));
        }
        self.stop_bramy(&p).await;
        self.przerwij_lokalny(&p);
        Ok(self.przebieg(pid).unwrap_or(p))
    }

    pub(crate) async fn zgoda(
        &self,
        pid: &str,
        wybor: &str,
        request_id: &str,
    ) -> Result<Map<String, Value>, BladRejestru> {
        let p = self.przebieg(pid).ok_or_else(|| {
            BladRejestru::nowy(404, "brak", "Nie ma takiej pracy.", "No such run.")
        })?;
        let z = p
            .get("zgoda")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let wygasla = || {
            BladRejestru::nowy(
                409,
                "zgoda_wygasla",
                "Czas minął: polecenie nie zostało wykonane.",
                "Time is up: the command did not run.",
            )
        };
        if jako_tekst(p.get("stan")) == "zatrzymywanie" || jako_prawda(p.get("stop_lokalny")) {
            return Err(BladRejestru::nowy(
                409,
                "nieaktywny",
                "Pracę zatrzymano lub trwa jej zatrzymywanie. Nie przekazano decyzji.",
                "The run has stopped or is stopping. The decision was not forwarded.",
            ));
        }
        if jako_tekst(p.get("stan")) != "czeka_na_zgode"
            || z.get("request_id").map(hq_rozmowy::tekst_z_value).as_deref() != Some(request_id)
        {
            return Err(wygasla());
        }
        let wygasla_flag = z.get("wygasla").is_some_and(prawdziwa);
        let wygasa_at = jako_f64(z.get("wygasa_at")).unwrap_or(0.0);
        if wygasla_flag || zegar() >= wygasa_at {
            if !wygasla_flag {
                let mut st = self.stan_lock();
                let p_akt = self.przebieg(pid).unwrap_or(p);
                self.wygas_wew(&mut st, &p_akt);
            }
            return Err(wygasla());
        }
        let wybory_ok = z
            .get("wybory")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(wybor)));
        if !wybory_ok {
            return Err(BladRejestru::nowy(
                422,
                "zly_wybor",
                "Taki wybór nie był proponowany.",
                "That choice was not offered.",
            ));
        }
        {
            let mut st = self.stan_lock();
            if !st.odpowiedziane.insert(request_id.to_owned()) {
                return Err(BladRejestru::nowy(
                    409,
                    "zgoda_w_toku",
                    "Odpowiedź na tę prośbę już idzie do agenta.",
                    "An answer to this request is already on its way.",
                ));
            }
        }
        let profil = self.profil_bramy(&p);
        let run_id = jako_tekst(p.get("run_id"));
        let wynik = self
            .wewn
            .brama
            .zgoda(&profil, &run_id, wybor, request_id)
            .await;
        {
            let mut st = self.stan_lock();
            st.odpowiedziane.remove(request_id);
        }
        if let Err(e) = wynik {
            if e.status == Some(409)
                || matches!(
                    e.typ.as_deref(),
                    Some("approval_not_pending" | "approval_not_active")
                )
            {
                if let Some(q) = self.przebieg(pid) {
                    let ten_sam = q
                        .get("zgoda")
                        .and_then(Value::as_object)
                        .and_then(|z| z.get("request_id"))
                        .map(hq_rozmowy::tekst_z_value)
                        .as_deref()
                        == Some(request_id);
                    if ten_sam {
                        let mut st = self.stan_lock();
                        self.wygas_wew(&mut st, &q);
                    }
                }
                return Err(wygasla());
            }
            return Err(BladRejestru::nowy(
                503,
                "brama",
                "Jarvo chwilowo nie odpowiada, spróbuj jeszcze raz.",
                "Jarvo is not responding right now, try again.",
            ));
        }
        let p = self.przebieg(pid).ok_or_else(|| {
            BladRejestru::nowy(404, "brak", "Nie ma takiej pracy.", "No such run.")
        })?;
        let ten_sam = p
            .get("zgoda")
            .and_then(Value::as_object)
            .and_then(|z| z.get("request_id"))
            .map(hq_rozmowy::tekst_z_value)
            .as_deref()
            == Some(request_id);
        let p = if jako_tekst(p.get("stan")) == "czeka_na_zgode" && ten_sam {
            self.przejdz(
                &p,
                "pracuje",
                None,
                false,
                mapa_z_pol(vec![("zgoda", Value::Null)]),
            )
        } else {
            p
        };
        self.loguj(&format!("jarvo-hq: przebieg {pid}: zgoda {wybor}"));
        Ok(p)
    }

    pub(crate) async fn dopisz_kolejke(
        &self,
        pid: &str,
        klucz: Option<&str>,
    ) -> Result<Map<String, Value>, BladRejestru> {
        let q = self.przebieg(pid).ok_or_else(|| {
            BladRejestru::nowy(404, "brak", "Nie ma takiej pracy.", "No such run.")
        })?;
        if let Some(k) = klucz {
            if payload_get(&q, "klucz_dopisz").and_then(Value::as_str) == Some(k) {
                return Ok(q);
            }
        }
        if jako_tekst(q.get("stan")) != "kolejka" {
            return Err(BladRejestru::nowy(
                409,
                "nieaktywny",
                "Ta wiadomość już nie czeka w kolejce.",
                "This message is no longer queued.",
            ));
        }
        let wid = jako_tekst(q.get("watek_id"));
        let agent = jako_tekst(q.get("agent"));
        let (akt, mut powod) = self.do_dopisania(&wid, &agent, false);
        if akt.is_none() && powod.is_empty() && jako_tekst(q.get("powod")) == "tura" {
            powod = "inny_kanal".to_owned();
        }
        let rola = {
            let r = jako_tekst(q.get("rola"));
            if r.is_empty() { "rozmowa".to_owned() } else { r }
        };
        let Some(akt) = akt else {
            let (pl, en) = powod_dopisku(&powod);
            return Err(BladRejestru::nowy(409, "nieaktywny", pl, en)
                .z_danymi("powod", Value::String(if powod.is_empty() { "wolny".to_owned() } else { powod })));
        };
        if rola != "rozmowa" {
            let (pl, en) = powod_dopisku(&powod);
            return Err(BladRejestru::nowy(409, "nieaktywny", pl, en)
                .z_danymi("powod", Value::String(if powod.is_empty() { "wolny".to_owned() } else { powod })));
        }
        self.dopisz_z_kolejki(pid, &jako_tekst(akt.get("id")), klucz, true)
            .await
    }

    async fn wyslij_steer_dopisany(&self, pid: &str, cel_id: &str) {
        let Some(q) = self.przebieg(pid) else {
            let mut st = self.stan_lock();
            st.w_locie.remove(pid);
            return;
        };
        if jako_tekst(q.get("stan")) != "dopisany" {
            let mut st = self.stan_lock();
            st.w_locie.remove(pid);
            return;
        }
        let Some(cel) = self.przebieg(cel_id) else {
            let mut st = self.stan_lock();
            st.w_locie.remove(pid);
            st.steer_wyslany.remove(pid);
            let pola = mapa_z_pol(vec![("dopisany_do", Value::Null)]);
            let _ = self.przejdz_wew(&mut st, &q, "kolejka", Some("wstrzymane"), false, pola);
            self.obudz();
            return;
        };
        let payload = payload_map(&q);
        let tekst = payload
            .get("prosba")
            .filter(|v| prawdziwa(v))
            .or_else(|| payload.get("tekst").filter(|v| prawdziwa(v)))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default();
        let profil = self.profil_bramy(&cel);
        let run_id = jako_tekst(cel.get("run_id"));
        let wynik = if run_id.is_empty() || jako_tekst(cel.get("zaplecze")) == "omp" {
            Err(self.blad_bramy_wewnetrzny("brak przebiegu"))
        } else {
            self.wewn.brama.dopisz(&profil, &run_id, &tekst).await
        };
        let mut st = self.stan_lock();
        st.w_locie.remove(pid);
        match wynik {
            Ok(_) => {
                st.steer_wyslany.insert(pid.to_owned());
                let q_akt = self.przebieg(pid).unwrap_or(q);
                let _ = self.po_steerze_wew(&mut st, &q_akt);
            }
            Err(e) => {
                let niepewne = e.dotarlo
                    || matches!(e.status, Some(200 | 201 | 202 | 408))
                    || e.status.unwrap_or(0) >= 500;
                if niepewne {
                    st.sprzed_startu.insert(pid.to_owned());
                    if let Some(dz) = st.dzienniki.get_mut(cel_id) {
                        if dz.dopisane.get(pid).map(String::as_str) == Some("wlaczony") {
                            dz.dopisane.insert(pid.to_owned(), "sprawdz".to_owned());
                        }
                    }
                    let q_akt = self.przebieg(pid).unwrap_or(q);
                    let _ = self.po_steerze_wew(&mut st, &q_akt);
                    return;
                }
                let cel_akt = self.przebieg(cel_id);
                let powod = if cel_akt.as_ref().is_some_and(|c| {
                    jako_prawda(c.get("stop_lokalny"))
                        || matches!(
                            jako_tekst(c.get("stan")).as_str(),
                            "zatrzymywanie" | "zatrzymane"
                        )
                }) {
                    "wstrzymane"
                } else {
                    "start"
                };
                let q_akt = self.przebieg(pid).unwrap_or(q);
                let pola = mapa_z_pol(vec![("dopisany_do", Value::Null)]);
                let _ = self.przejdz_wew(&mut st, &q_akt, "kolejka", Some(powod), false, pola);
                self.obudz();
            }
        }
    }

    pub(crate) async fn dopisz_zapisany(
        &self,
        q: &Map<String, Value>,
        cel: &Map<String, Value>,
    ) -> Map<String, Value> {
        let qid = jako_tekst(q.get("id"));
        let cid = jako_tekst(cel.get("id"));
        let akt = self.przebieg(&cid);
        if !akt.as_ref().is_some_and(|a| {
            matches!(
                jako_tekst(a.get("stan")).as_str(),
                "przyjety" | "pracuje" | "czeka_na_ture"
            )
        }) {
            return self.przebieg(&qid).unwrap_or_else(|| q.clone());
        }
        match self.dopisz_z_kolejki(&qid, &cid, None, false).await {
            Ok(w) => w,
            Err(_) => self.przebieg(&qid).unwrap_or_else(|| q.clone()),
        }
    }

    fn ponowienie(&self, p: &Map<String, Value>) -> Option<Map<String, Value>> {
        let wid = jako_tekst(p.get("watek_id"));
        let pid = jako_tekst(p.get("id"));
        let Ok(db) = self.db() else {
            return None;
        };
        let lista = db.przebiegi_watku(db.polaczenie(), &wid, false).ok()?;
        for q in lista.into_iter().rev() {
            if jako_tekst(q.get("ponowienie_z")) == pid {
                let stan = jako_tekst(q.get("stan"));
                if hq_rozmowy::STANY_AKTYWNE.contains(&stan.as_str())
                    || matches!(stan.as_str(), "gotowe" | "wlaczony")
                {
                    return Some(q);
                }
            }
        }
        None
    }

    fn zlec_wew(
        &self,
        st: &mut StanWewnetrzny,
        z: Zlecenie<'_>,
    ) -> Result<Map<String, Value>, BladRejestru> {
        let Ok(db) = self.db() else {
            return Err(BladRejestru::nowy(
                500,
                "wewnetrzny",
                "Błąd zapisu przebiegu.",
                "Run storage error.",
            ));
        };
        let obrazy_val: Vec<Value> = z
            .obrazy
            .iter()
            .map(|o| {
                Value::Object(mapa_z_pol(vec![
                    ("path", o.get("path").cloned().unwrap_or(Value::Null)),
                    ("mime", o.get("mime").cloned().unwrap_or(Value::Null)),
                ]))
            })
            .collect();
        let mut payload = Map::new();
        payload.insert("prosba".to_owned(), Value::String(z.prosba.to_owned()));
        payload.insert("obrazy".to_owned(), Value::Array(obrazy_val));
        if z.czat {
            payload.insert("czat".to_owned(), Value::Bool(true));
        }
        let mut pola = Map::new();
        if let Some(tekst) = z.tekst {
            payload.insert("tekst".to_owned(), Value::String(tekst.to_owned()));
            payload.insert("wprost".to_owned(), Value::Bool(false));
            payload.insert("obrazy".to_owned(), Value::Array(Vec::new()));
            pola.insert(
                "payload_sha".to_owned(),
                Value::String(hq_kontekst::payload_sha(tekst, 0)),
            );
        }
        let zaplecze = db
            .watek(db.polaczenie(), z.watek_id)
            .ok()
            .flatten()
            .and_then(|w| w.get("zaplecze").cloned())
            .filter(prawdziwa)
            .map(|v| hq_rozmowy::tekst_z_value(&v))
            .unwrap_or_else(|| "hermes".to_owned());
        pola.insert("watek_id".to_owned(), Value::String(z.watek_id.to_owned()));
        pola.insert(
            "wpis_id".to_owned(),
            z.wpis_id
                .map(|s| Value::String(s.to_owned()))
                .unwrap_or(Value::Null),
        );
        pola.insert("agent".to_owned(), Value::String(z.agent.to_owned()));
        pola.insert("rola".to_owned(), Value::String(z.rola.to_owned()));
        pola.insert("zrodlo".to_owned(), Value::String(z.zrodlo.to_owned()));
        let lancuch = z
            .lancuch_id
            .map(str::to_owned)
            .or_else(|| z.wpis_id.map(str::to_owned));
        pola.insert(
            "lancuch_id".to_owned(),
            lancuch
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
        pola.insert(
            "lancuch_zrodlo".to_owned(),
            Value::String(z.lancuch_zrodlo.to_owned()),
        );
        pola.insert(
            "autor".to_owned(),
            z.autor.cloned().unwrap_or(Value::Null),
        );
        pola.insert("payload".to_owned(), Value::Object(payload));
        pola.insert("nadzorowany".to_owned(), Value::Bool(z.nadzorowany));
        pola.insert(
            "ponowienie_z".to_owned(),
            z.ponowienie_z
                .map(|s| Value::String(s.to_owned()))
                .unwrap_or(Value::Null),
        );
        pola.insert("hop".to_owned(), Value::Number(z.hop.into()));
        pola.insert("zaplecze".to_owned(), Value::String(zaplecze));
        let p = z_k(|k| db.dodaj_przebieg(k, None, pola)).map_err(|e| {
            self.loguj(&format!("jarvo-hq: zlecenie: {}", e.0));
            BladRejestru::nowy(
                500,
                "wewnetrzny",
                "Błąd zapisu przebiegu.",
                "Run storage error.",
            )
        })?;
        let _ = st;
        Ok(p)
    }

    fn oglos_zlecenia_wew(
        &self,
        st: &mut StanWewnetrzny,
        wid: &str,
        zlecenia: &[Map<String, Value>],
    ) {
        for p in zlecenia {
            let pid = jako_tekst(p.get("id"));
            let agent = jako_tekst(p.get("agent"));
            self.loguj(&format!(
                "jarvo-hq: przebieg {pid} {agent} —→kolejka(start)"
            ));
            self.nadaj_stan_wew(st, p);
        }
        self.status_watku(wid);
        self.obudz();
    }

    fn ponow_wew(
        &self,
        st: &mut StanWewnetrzny,
        pid: &str,
    ) -> Result<Map<String, Value>, BladRejestru> {
        let p = self.przebieg(pid).ok_or_else(|| {
            BladRejestru::nowy(404, "brak", "Nie ma takiej pracy.", "No such run.")
        })?;
        let stan = jako_tekst(p.get("stan"));
        if !matches!(stan.as_str(), "blad" | "przerwane" | "zgubione" | "zatrzymane") {
            return Err(BladRejestru::nowy(
                409,
                "nieaktywny",
                "Ponowić można pracę, która się nie udała albo została przerwana.",
                "Only a failed or interrupted run can be retried.",
            ));
        }
        if !tura_tla(&p).is_empty() {
            return Err(BladRejestru::nowy(
                409,
                "nieaktywny",
                "Ta praca nie zaczęła się wiadomością z panelu, nie ma czego ponowić.",
                "This work did not start with a message from the app, there is nothing to retry.",
            ));
        }
        if let Some(juz) = self.ponowienie(&p) {
            return Ok(juz);
        }
        let payload = payload_map(&p);
        if payload.is_empty() {
            return Err(BladRejestru::nowy(
                409,
                "brak_tresci",
                "Treść tej wiadomości już nie jest przechowywana.",
                "This message's content is no longer stored.",
            ));
        }
        let mut jest = p.get("user_msg_id").filter(|v| prawdziwa(v)).and_then(Value::as_i64);
        if jest.is_none()
            && p.get("payload_sha").is_some_and(prawdziwa)
            && p.get("wyslany_at").is_some_and(prawdziwa)
        {
            let profil = self.profil_bramy(&p);
            let rodowod = self.rodowod(&p);
            let sha = jako_tekst(p.get("payload_sha"));
            let wyslany = jako_f64(p.get("wyslany_at")).unwrap_or(0.0);
            jest = self.nasz_wiersz(&profil, &rodowod, &sha, wyslany - OKNO_SHA);
            if let Some(juz) = self.ponowienie(&p) {
                return Ok(juz);
            }
        }
        let blad = p
            .get("blad")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let blad_kod = blad.get("kod").and_then(Value::as_str).unwrap_or("");
        let wid = jako_tekst(p.get("watek_id"));
        let wpis_id = p.get("wpis_id").filter(|v| prawdziwa(v)).and_then(Value::as_str);
        let agent = jako_tekst(p.get("agent"));
        let rola = {
            let r = jako_tekst(p.get("rola"));
            if r.is_empty() { "rozmowa".to_owned() } else { r }
        };
        let zrodlo = {
            let z = jako_tekst(p.get("zrodlo"));
            if z.is_empty() { "wlasciciel".to_owned() } else { z }
        };
        let autor = p.get("autor").filter(|v| prawdziwa(v));
        let lancuch_id = p.get("lancuch_id").filter(|v| prawdziwa(v)).and_then(Value::as_str);
        let hop = jako_i64(p.get("hop"));
        let czat = jako_prawda(payload.get("czat"));
        let q = if jest.is_some() || blad_kod == "bez_odpowiedzi" {
            let powod = match stan.as_str() {
                "przerwane" => "praca przerwana".to_owned(),
                "zgubione" => "połączenie z pracą zerwane".to_owned(),
                "zatrzymane" => "zatrzymana".to_owned(),
                _ => przyczyna(blad.get("powod_hermesa").and_then(Value::as_str)).to_lowercase(),
            };
            let tekst = if blad_kod == "bez_odpowiedzi" {
                let kroki = blad
                    .get("kroki")
                    .filter(|v| prawdziwa(v))
                    .map(hq_rozmowy::tekst_z_value)
                    .unwrap_or_else(|| "wielu".to_owned());
                KONTYNUACJA_BEZ_ODPOWIEDZI.replace("{kroki}", &kroki)
            } else {
                KONTYNUACJA.replace("{powod}", &powod)
            };
            let q = self.zlec_wew(
                st,
                Zlecenie {
                    watek_id: &wid,
                    wpis_id,
                    agent: &agent,
                    prosba: &tekst,
                    obrazy: &[],
                    rola: &rola,
                    zrodlo: &zrodlo,
                    autor,
                    lancuch_id,
                    lancuch_zrodlo: "wpis",
                    nadzorowany: false,
                    tekst: Some(tekst.as_str()),
                    ponowienie_z: Some(pid),
                    hop,
                    czat,
                },
            )?;
            q
        } else {
            let prosba = payload
                .get("prosba")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_default();
            let obrazy: Vec<Value> = payload
                .get("obrazy")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            self.zlec_wew(
                st,
                Zlecenie {
                    watek_id: &wid,
                    wpis_id,
                    agent: &agent,
                    prosba: &prosba,
                    obrazy: &obrazy,
                    rola: &rola,
                    zrodlo: &zrodlo,
                    autor,
                    lancuch_id,
                    lancuch_zrodlo: "wpis",
                    nadzorowany: false,
                    tekst: None,
                    ponowienie_z: Some(pid),
                    hop,
                    czat,
                },
            )?
        };
        self.loguj(&format!(
            "jarvo-hq: przebieg {}: ponowienie {pid} ({})",
            jako_tekst(q.get("id")),
            if jest.is_some() { "kontynuacja" } else { "cała treść" }
        ));
        self.oglos_zlecenia_wew(st, &wid, &[q.clone()]);
        Ok(q)
    }

    pub(crate) async fn ponow(&self, pid: &str) -> Result<Map<String, Value>, BladRejestru> {
        let mut st = self.stan_lock();
        self.ponow_wew(&mut st, pid)
    }

    fn tura_wlasciciela(&self, p: &Map<String, Value>) -> bool {
        let rola = {
            let r = jako_tekst(p.get("rola"));
            if r.is_empty() { "rozmowa".to_owned() } else { r }
        };
        let zrodlo = jako_tekst(p.get("zrodlo"));
        let agent = jako_tekst(p.get("agent"));
        if rola != "rozmowa" || zrodlo != "wlasciciel" || agent.starts_with("s:") {
            return false;
        }
        let Ok(db) = self.db() else {
            return false;
        };
        let wid = jako_tekst(p.get("watek_id"));
        let pid = jako_tekst(p.get("id"));
        let aktywne = db
            .przebiegi_watku(db.polaczenie(), &wid, true)
            .unwrap_or_default();
        !aktywne
            .iter()
            .any(|q| jako_tekst(q.get("agent")) == agent && jako_tekst(q.get("id")) != pid)
    }

    fn dokoncz_zapowiedz_wew(
        &self,
        st: &mut StanWewnetrzny,
        p: &Map<String, Value>,
        tekst: &str,
    ) -> bool {
        let zdanie = zapowiedz_bez_kroku(tekst);
        if zdanie.is_empty() || !self.tura_wlasciciela(p) {
            return false;
        }
        let prefiks = skroc(DOKONCZ, 40);
        let mut glebokosc = 0i64;
        let mut q = Some((*p).clone());
        while let Some(cur) = q {
            let prosba = jako_tekst(payload_get(&cur, "prosba"));
            if prosba.starts_with(&prefiks) {
                glebokosc += 1;
                q = cur
                    .get("ponowienie_z")
                    .filter(|v| prawdziwa(v))
                    .map(hq_rozmowy::tekst_z_value)
                    .and_then(|id| self.przebieg(&id));
            } else {
                break;
            }
        }
        if glebokosc >= DOKONCZ_MAKS {
            return false;
        }
        let prosba = DOKONCZ.replace("{zdanie}", &zdanie);
        let wid = jako_tekst(p.get("watek_id"));
        let wpis_id = p.get("wpis_id").filter(|v| prawdziwa(v)).and_then(Value::as_str);
        let agent = jako_tekst(p.get("agent"));
        let autor = p.get("autor").filter(|v| prawdziwa(v));
        let lancuch_id = p.get("lancuch_id").filter(|v| prawdziwa(v)).and_then(Value::as_str);
        let hop = jako_i64(p.get("hop"));
        let pid = jako_tekst(p.get("id"));
        match self.zlec_wew(
            st,
            Zlecenie {
                watek_id: &wid,
                wpis_id,
                agent: &agent,
                prosba: &prosba,
                obrazy: &[],
                rola: "rozmowa",
                zrodlo: "wlasciciel",
                autor,
                lancuch_id,
                lancuch_zrodlo: "wpis",
                nadzorowany: false,
                tekst: Some(prosba.as_str()),
                ponowienie_z: Some(pid.as_str()),
                hop,
                czat: false,
            },
        ) {
            Ok(n) => {
                self.loguj(&format!(
                    "jarvo-hq: przebieg {}: dokończenie zapowiedzi z {pid} („{}”)",
                    jako_tekst(n.get("id")),
                    skroc(&zdanie, 80)
                ));
                self.oglos_zlecenia_wew(st, &wid, &[n]);
                true
            }
            Err(_) => false,
        }
    }

    fn moze_koordynowac(&self, agent: &str) -> bool {
        let fleet = self
            .wewn
            .home
            .join("plugins")
            .join("jarvo-hq")
            .join("dashboard")
            .join("fleet.json");
        let jarvo_dir = hq_hq_core::jarvo_dir(
            &self.wewn.home,
            std::env::var("JARVO_DATA_DIR").ok().as_deref(),
        );
        let agenci_json = jarvo_dir.join("state").join("agenci.json");
        let mut agenci = hq_agenci::Agenci::nowy(fleet, agenci_json);
        let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
        match agenci.moze_koordynowac_wstep(&Value::String(agent.to_owned()), tryb) {
            Ok(Some(w)) => w,
            Ok(None) => tryb,
            Err(_) => false,
        }
    }

    fn dokoncz_liste_wew(
        &self,
        st: &mut StanWewnetrzny,
        p: &Map<String, Value>,
        tekst: &str,
    ) -> bool {
        let wid = jako_tekst(p.get("watek_id"));
        let agent = jako_tekst(p.get("agent"));
        let klucz = (wid.clone(), agent.clone());
        if stempel_listy(tekst) {
            st.lista_stempel.insert(klucz, zegar());
            return false;
        }
        if tekst.contains("[[czeka-na-tak]]") || !lista_w_odpowiedzi(tekst) {
            return false;
        }
        if !self.moze_koordynowac(&agent) {
            return false;
        }
        let od = (zegar() - LISTA_OKNO_S).max(st.lista_stempel.get(&klucz).copied().unwrap_or(0.0));
        let Ok(db) = self.db() else {
            return false;
        };
        let lista = z_k(|k| {
            db.wpisy(k, db.polaczenie(), &wid, None, Some(od), 200, None)
        })
        .unwrap_or_default();
        let mut cytat = String::new();
        for w in lista.into_iter().rev() {
            let adresaci: Vec<Value> = w
                .get("adresaci")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if jako_tekst(w.get("rodzaj")) == "wlasciciel"
                && (adresaci.is_empty()
                    || adresaci
                        .iter()
                        .any(|a| hq_rozmowy::tekst_z_value(a) == agent))
            {
                cytat = zamowienie_listy(&jako_tekst(w.get("tekst")));
                if !cytat.is_empty() {
                    break;
                }
            }
        }
        if cytat.is_empty() || !self.tura_wlasciciela(p) {
            return false;
        }
        let prefiks = skroc(LISTA_DOKONCZ, 40);
        let mut q = Some((*p).clone());
        while let Some(cur) = q {
            let prosba = jako_tekst(payload_get(&cur, "prosba"));
            if prosba.starts_with(&prefiks) {
                return false;
            }
            q = cur
                .get("ponowienie_z")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .and_then(|id| self.przebieg(&id));
        }
        let prosba = LISTA_DOKONCZ.replace("{cytat}", &skroc(&cytat, 120));
        let wpis_id = p.get("wpis_id").filter(|v| prawdziwa(v)).and_then(Value::as_str);
        let autor = p.get("autor").filter(|v| prawdziwa(v));
        let lancuch_id = p
            .get("lancuch_id")
            .filter(|v| prawdziwa(v))
            .and_then(Value::as_str);
        let hop = jako_i64(p.get("hop"));
        let pid = jako_tekst(p.get("id"));
        match self.zlec_wew(
            st,
            Zlecenie {
                watek_id: &wid,
                wpis_id,
                agent: &agent,
                prosba: &prosba,
                obrazy: &[],
                rola: "rozmowa",
                zrodlo: "wlasciciel",
                autor,
                lancuch_id,
                lancuch_zrodlo: "wpis",
                nadzorowany: false,
                tekst: Some(prosba.as_str()),
                ponowienie_z: Some(pid.as_str()),
                hop,
                czat: false,
            },
        ) {
            Ok(n) => {
                self.loguj(&format!(
                    "jarvo-hq: przebieg {}: dokończenie listy z {pid} („{}”)",
                    jako_tekst(n.get("id")),
                    skroc(&cytat, 80)
                ));
                self.oglos_zlecenia_wew(st, &wid, &[n]);
                true
            }
            Err(_) => false,
        }
    }

    fn spawn_wyslij(&self, pid: &str) {
        let rej = self.clone();
        let pid = pid.to_owned();
        self.spawn(async move {
            rej.wyslij(&pid).await;
        });
    }

    async fn odzyskaj_po_restarcie(&self) {
        let Ok(db) = self.db() else {
            return;
        };
        let aktywne = db.przebiegi_aktywne(db.polaczenie()).unwrap_or_default();
        for p in aktywne {
            let pid = jako_tekst(p.get("id"));
            let stan = jako_tekst(p.get("stan"));
            let zaplecze = jako_tekst(p.get("zaplecze"));
            if stan == "dopisany" {
                if zaplecze == "omp" {
                    continue;
                }
                let mut st = self.stan_lock();
                st.sprzed_startu.insert(pid);
                continue;
            }
            if stan == "kolejka" {
                continue;
            }
            if zaplecze == "omp" {
                if stan == "wysylanie" {
                    self.spawn_wyslij(&pid);
                } else {
                    self.sledz_omp(&pid);
                }
                continue;
            }
            let ma_run = p.get("run_id").is_some_and(prawdziwa);
            if stan == "wysylanie" && !ma_run {
                self.loguj(&format!(
                    "jarvo-hq: przebieg {pid}: wysyłka po restarcie (ten sam klucz)"
                ));
                self.spawn_wyslij(&pid);
            } else if ma_run {
                let p = self.zmien(&p, mapa_z_pol(vec![("odlaczony", Value::Bool(true))]));
                self.odpytuj_start(&pid);
                if stan == "zatrzymywanie" && jako_prawda(p.get("stop_lokalny")) {
                    let rej = self.clone();
                    let pc = p.clone();
                    self.spawn(async move {
                        rej.stop_bramy(&pc).await;
                    });
                }
            }
        }
    }

    async fn uruchom(&self) {
        loop {
            match self.db() {
                Ok(_) => break,
                Err(e) => {
                    self.loguj(&format!("jarvo-hq: baza rozmów: {}", e.0));
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
        self.omp_synchronizuj();
        self.odzyskaj_po_restarcie().await;
        let r1 = self.clone();
        self.spawn(async move { r1.dyspozytor().await; });
        let r2 = self.clone();
        self.spawn(async move { r2.kontrola_petla().await; });
        let r3 = self.clone();
        self.spawn(async move { r3.straznik_petla().await; });
        let r4 = self.clone();
        self.spawn(async move { r4.omp_rozmowcy_petla().await; });
        let r5 = self.clone();
        self.spawn(async move { r5.omp_czujnik_petla().await; });
    }

    async fn dyspozytor(&self) {
        while self.wewn.dziala.load(Ordering::SeqCst) {
            {
                let mut st = self.stan_lock();
                self.runda_wew(&mut st);
            }
            let _ = tokio::time::timeout(
                Duration::from_secs_f64(odstep_odpytania()),
                self.wewn.budzik.notified(),
            )
            .await;
        }
    }

    fn runda_wew(&self, st: &mut StanWewnetrzny) {
        let teraz = zegar();
        let Ok(db) = self.db() else {
            return;
        };
        let aktywne = db.przebiegi_aktywne(db.polaczenie()).unwrap_or_default();
        let mut w_limicie = 0usize;
        let mut zajete: HashSet<(String, String, String)> = HashSet::new();
        for p in &aktywne {
            let stan = jako_tekst(p.get("stan"));
            if hq_rozmowy::STANY_W_LIMICIE.contains(&stan.as_str()) {
                if jako_tekst(p.get("zaplecze")) != "omp" {
                    w_limicie += 1;
                }
                let rola = {
                    let r = jako_tekst(p.get("rola"));
                    if r.is_empty() { "rozmowa".to_owned() } else { r }
                };
                zajete.insert((
                    jako_tekst(p.get("watek_id")),
                    jako_tekst(p.get("agent")),
                    rola,
                ));
            }
        }
        let mut kolejka: Vec<Map<String, Value>> = aktywne
            .into_iter()
            .filter(|p| jako_tekst(p.get("stan")) == "kolejka")
            .collect();
        kolejka.sort_by(|a, b| {
            let ka = (
                u8::from(czy_budzenie(a)),
                jako_f64(a.get("utworzony_at")).unwrap_or(0.0),
                jako_tekst(a.get("id")),
            );
            let kb = (
                u8::from(czy_budzenie(b)),
                jako_f64(b.get("utworzony_at")).unwrap_or(0.0),
                jako_tekst(b.get("id")),
            );
            ka.partial_cmp(&kb)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut widziane: HashSet<(String, String, String)> = HashSet::new();
        let mut w_koszu: HashMap<String, bool> = HashMap::new();
        for p in kolejka {
            let pid = jako_tekst(p.get("id"));
            let wid = jako_tekst(p.get("watek_id"));
            let agent = jako_tekst(p.get("agent"));
            let rola = {
                let r = jako_tekst(p.get("rola"));
                if r.is_empty() { "rozmowa".to_owned() } else { r }
            };
            if !w_koszu.contains_key(&wid) {
                let w = db.watek(db.polaczenie(), &wid).ok().flatten();
                let usuniety = w.as_ref().map_or(true, |w| jako_prawda(w.get("usuniety_at")));
                w_koszu.insert(wid.clone(), usuniety);
            }
            if w_koszu.get(&wid).copied().unwrap_or(false) {
                let _ = self.koniec_wew(st, Some(&p), "anulowane", None, Pending::Nieznane, None);
                continue;
            }
            if TRZYMANE.contains(&jako_tekst(p.get("powod")).as_str()) {
                continue;
            }
            let k = (wid.clone(), agent.clone(), rola.clone());
            if zajete.contains(&k) || widziane.contains(&k) {
                widziane.insert(k.clone());
                if zajete.contains(&k) && self.auto_dopisz_wew(st, &p) {
                    continue;
                }
                let biez = self.przebieg(&pid).unwrap_or_else(|| p.clone());
                let _ = self.powod_wew(st, &biez, "zajety_agent", Map::new());
                continue;
            }
            widziane.insert(k.clone());
            if let Some(np) = jako_f64(p.get("nastepna_proba_at")) {
                if np > teraz {
                    continue;
                }
            }
            if jako_tekst(p.get("zaplecze")) == "omp" {
                let Some(biezacy) = self.przebieg(&pid) else {
                    continue;
                };
                if jako_tekst(biezacy.get("stan")) != "kolejka"
                    || TRZYMANE.contains(&jako_tekst(biezacy.get("powod")).as_str())
                {
                    continue;
                }
                let proby = jako_i64(biezacy.get("proby")) + 1;
                let biezacy = self.przejdz_wew(
                    st,
                    &biezacy,
                    "wysylanie",
                    None,
                    false,
                    mapa_z_pol(vec![
                        ("proby", Value::Number(proby.into())),
                        ("nastepna_proba_at", Value::Null),
                    ]),
                );
                if jako_tekst(biezacy.get("stan")) != "wysylanie" {
                    continue;
                }
                zajete.insert(k);
                self.spawn_wyslij(&pid);
                continue;
            }
            let rodowod = self.rodowod(&p);
            if !rodowod.is_empty() {
                let profil = self.profil_bramy(&p);
                if self.dzierzawa(&profil, &rodowod, teraz) {
                    let biez = self.przebieg(&pid).unwrap_or_else(|| p.clone());
                    let _ = self.powod_wew(st, &biez, "tura", Map::new());
                    continue;
                }
            }
            if w_limicie >= self.wewn.limit {
                let biez = self.przebieg(&pid).unwrap_or_else(|| p.clone());
                let _ = self.powod_wew(st, &biez, "limit", Map::new());
                continue;
            }
            let Some(biezacy) = self.przebieg(&pid) else {
                continue;
            };
            if jako_tekst(biezacy.get("stan")) != "kolejka"
                || TRZYMANE.contains(&jako_tekst(biezacy.get("powod")).as_str())
            {
                continue;
            }
            let proby = jako_i64(biezacy.get("proby")) + 1;
            let biezacy = self.przejdz_wew(
                st,
                &biezacy,
                "wysylanie",
                None,
                false,
                mapa_z_pol(vec![
                    ("proby", Value::Number(proby.into())),
                    ("nastepna_proba_at", Value::Null),
                ]),
            );
            if jako_tekst(biezacy.get("stan")) != "wysylanie" {
                continue;
            }
            w_limicie += 1;
            zajete.insert(k);
            self.spawn_wyslij(&pid);
        }
    }

    async fn stop_bramy(&self, p: &Map<String, Value>) {
        let run_id = jako_tekst(p.get("run_id"));
        if run_id.is_empty() {
            return;
        }
        let p = if jako_tekst(p.get("stan")) != "zatrzymywanie" {
            self.przejdz(
                p,
                "zatrzymywanie",
                None,
                false,
                mapa_z_pol(vec![("stop_lokalny", Value::Bool(true))]),
            )
        } else {
            (*p).clone()
        };
        let profil = self.profil_bramy(&p);
        self.stop_w_bramie(&jako_tekst(p.get("id")), &profil, &run_id, false)
            .await;
    }

    async fn stop_w_bramie(&self, pid: &str, agent: &str, run_id: &str, sierota: bool) {
        match self.wewn.brama.stop(agent, run_id).await {
            Ok(_) => {
                {
                    let mut st = self.stan_lock();
                    st.stop_proby.remove(pid);
                }
                if sierota {
                    self.loguj(&format!(
                        "jarvo-hq: przebieg {pid}: zatrzymany w bramie (bez wiersza)"
                    ));
                }
            }
            Err(e) => {
                if matches!(e.kod.as_str(), "nieaktywny" | "konflikt" | "brak") {
                    {
                        let mut st = self.stan_lock();
                        st.stop_proby.remove(pid);
                    }
                    if e.kod == "brak" || self.przebieg(pid).is_none() {
                        return;
                    }
                    let Ok(st_map) = self.wewn.brama.stan(agent, run_id).await else {
                        return;
                    };
                    let s = st_txt(&st_map, "status");
                    if BRAMA_KONCOWE.contains(&s.as_str()) {
                        let p = self.przebieg(pid);
                        self.koniec_ze_statusu(p.as_ref(), &st_map);
                    }
                    return;
                }
                let teraz = zegar();
                let mut st = self.stan_lock();
                let byl = st.stop_proby.get(pid).cloned().unwrap_or(StopProby {
                    n: 0,
                    od: teraz,
                    at: teraz,
                    agent: agent.to_owned(),
                    run_id: run_id.to_owned(),
                    sierota,
                });
                let n = byl.n + 1;
                let sier = byl.sierota || sierota;
                st.stop_proby.insert(
                    pid.to_owned(),
                    StopProby {
                        n,
                        od: byl.od,
                        at: teraz,
                        agent: agent.to_owned(),
                        run_id: run_id.to_owned(),
                        sierota: sier,
                    },
                );
                drop(st);
                self.loguj(&format!(
                    "jarvo-hq: przebieg {pid}: stop nieudany ({}), próba {n}, ponowię",
                    e.kod
                ));
            }
        }
    }

    fn ponow_stopy_wew(&self, st: &mut StanWewnetrzny, teraz: f64) {
        let klucze: Vec<String> = st.stop_proby.keys().cloned().collect();
        for pid in klucze {
            if st.stop_w_locie.contains(&pid) {
                continue;
            }
            let Some(s) = st.stop_proby.get(&pid).cloned() else {
                continue;
            };
            let p = self.przebieg(&pid);
            let sierota = s.sierota || p.is_none();
            if !sierota {
                let pp = p.as_ref().unwrap();
                if !(jako_tekst(pp.get("stan")) == "zatrzymywanie"
                    && jako_prawda(pp.get("stop_lokalny")))
                {
                    st.stop_proby.remove(&pid);
                    continue;
                }
            }
            if sierota && teraz - s.od > STOP_SIEROTA_S {
                st.stop_proby.remove(&pid);
                self.loguj(&format!(
                    "jarvo-hq: przebieg {pid}: stop bez wiersza nieudany od godziny, przestaję ponawiać"
                ));
                continue;
            }
            let odstep = if s.n < STOP_PROBY {
                STOP_PONOW_S
            } else {
                STOP_PONOW_WOLNO_S
            };
            if teraz - s.at < odstep {
                continue;
            }
            if p.is_none() && !s.sierota {
                if let Some(x) = st.stop_proby.get_mut(&pid) {
                    x.sierota = true;
                }
            }
            st.stop_w_locie.insert(pid.clone());
            let rej = self.clone();
            let agent = s.agent.clone();
            let run_id = s.run_id.clone();
            self.spawn(async move {
                rej.stop_w_bramie(&pid, &agent, &run_id, sierota).await;
                let mut st = rej.stan_lock();
                st.stop_w_locie.remove(&pid);
            });
        }
    }

    async fn kontrola_petla(&self) {
        while self.wewn.dziala.load(Ordering::SeqCst) {
            self.kontrola();
            let _ = tokio::time::timeout(
                Duration::from_secs(1),
                self.wewn.kontrola_budzik.notified(),
            )
            .await;
        }
    }

    fn kontrola_wew(&self, st: &mut StanWewnetrzny) {
        let teraz = zegar();
        self.ponow_stopy_wew(st, teraz);
        let Ok(db) = self.db() else {
            return;
        };
        let aktywne = db.przebiegi_aktywne(db.polaczenie()).unwrap_or_default();
        for p0 in aktywne {
            let pid = jako_tekst(p0.get("id"));
            let Some(p) = self.przebieg(&pid) else {
                continue;
            };
            let stan = jako_tekst(p.get("stan"));
            if hq_rozmowy::STANY_KONCOWE.contains(&stan.as_str())
                || stan == "kolejka"
                || jako_tekst(p.get("zaplecze")) == "omp"
            {
                continue;
            }
            if stan == "dopisany" {
                if st.w_locie.contains(&pid) {
                    continue;
                }
                let cel_id = p
                    .get("dopisany_do")
                    .filter(|v| prawdziwa(v))
                    .map(hq_rozmowy::tekst_z_value)
                    .unwrap_or_default();
                let cel = if cel_id.is_empty() {
                    None
                } else {
                    self.przebieg(&cel_id)
                };
                if !cel_id.is_empty() {
                    if let Some(wpis_id) = p
                        .get("wpis_id")
                        .filter(|v| prawdziwa(v))
                        .and_then(Value::as_str)
                    {
                        if let Ok(Some(wpis)) = db.wpis(db.polaczenie(), wpis_id) {
                            self.zaznacz_ciecie_wew(st, &cel_id, &wpis);
                        }
                    }
                }
                if cel.as_ref().is_none_or(hq_rozmowy_koncowy) {
                    let p2 = self.dopisany_po_koncu_wew(st, &p, cel.as_ref());
                    if jako_tekst(p2.get("stan")) == "dopisany" && !st.w_locie.contains(&pid) {
                        self.dopisany_z_osi_wew(st, &p2);
                    }
                    continue;
                }
                if st.sprzed_startu.contains(&pid) || st.steer_wyslany.contains(&pid) {
                    continue;
                }
                let cel_aktywny = cel.as_ref().is_some_and(|c| {
                    matches!(
                        jako_tekst(c.get("stan")).as_str(),
                        "przyjety" | "pracuje" | "czeka_na_ture"
                    ) && c.get("run_id").is_some_and(prawdziwa)
                        && jako_tekst(c.get("zaplecze")) != "omp"
                });
                if cel_aktywny {
                    let cel_ref = cel.as_ref().unwrap();
                    if self.steer_juz_w_state(&p, cel_ref) {
                        st.steer_wyslany.insert(pid.clone());
                        st.dopisany_widziane.remove(&pid);
                        continue;
                    }
                    let pierwszy = *st.dopisany_widziane.entry(pid.clone()).or_insert(teraz);
                    if !self.dopisek_z_zapisu(&p) && teraz - pierwszy < DOPISZ_GRACE_S {
                        continue;
                    }
                    st.dopisany_widziane.remove(&pid);
                    st.w_locie.insert(pid.clone());
                    let rej = self.clone();
                    let pid_s = pid.clone();
                    self.spawn(async move {
                        rej.wyslij_steer_dopisany(&pid_s, &cel_id).await;
                    });
                }
                continue;
            }
            if stan == "zatrzymywanie"
                && jako_prawda(p.get("stop_lokalny"))
                && st.stop_proby.contains_key(&pid)
            {
                continue;
            }
            if stan == "czeka_na_zgode" {
                let z = p
                    .get("zgoda")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let rid = z
                    .get("request_id")
                    .map(hq_rozmowy::tekst_z_value)
                    .unwrap_or_default();
                let wygasla = z.get("wygasla").is_some_and(prawdziwa);
                let wygasa_at = jako_f64(z.get("wygasa_at")).unwrap_or(teraz + 1.0);
                if !wygasla && !st.odpowiedziane.contains(&rid) && teraz >= wygasa_at {
                    self.wygas_wew(st, &p);
                }
                continue;
            }
            if p.get("user_msg_id").is_some_and(prawdziwa)
                && matches!(stan.as_str(), "przyjety" | "czeka_na_ture")
            {
                let _ = self.przejdz_wew(st, &p, "pracuje", None, false, Map::new());
                continue;
            }
            if !p.get("user_msg_id").is_some_and(prawdziwa)
                && p.get("payload_sha").is_some_and(prawdziwa)
                && p.get("wyslany_at").is_some_and(prawdziwa)
            {
                let rodowod = self.rodowod(&p);
                let profil = self.profil_bramy(&p);
                let sha = jako_tekst(p.get("payload_sha"));
                let wyslany = jako_f64(p.get("wyslany_at")).unwrap_or(0.0);
                let mid = self.nasz_wiersz(&profil, &rodowod, &sha, wyslany - OKNO_SHA);
                let Some(p_akt) = self.przebieg(&pid) else {
                    continue;
                };
                if hq_rozmowy_koncowy(&p_akt) {
                    continue;
                }
                if let Some(mid) = mid {
                    let _ = z_k(|k| {
                        db.zmien_przebieg(
                            k,
                            &pid,
                            mapa_z_pol(vec![("user_msg_id", Value::Number(mid.into()))]),
                        )
                    });
                    let p_now = self.przebieg(&pid).unwrap_or(p_akt);
                    if st.konflikty.contains_key(&pid) {
                        st.konflikty.remove(&pid);
                        let doc = if jako_prawda(p_now.get("stop_lokalny")) {
                            "zatrzymywanie"
                        } else {
                            "pracuje"
                        };
                        let _ = self.przejdz_wew(
                            st,
                            &p_now,
                            doc,
                            None,
                            false,
                            mapa_z_pol(vec![("odlaczony", Value::Bool(true))]),
                        );
                    } else if matches!(
                        jako_tekst(p_now.get("stan")).as_str(),
                        "przyjety" | "czeka_na_ture"
                    ) {
                        let _ = self.przejdz_wew(st, &p_now, "pracuje", None, false, Map::new());
                    }
                    continue;
                }
                if let Some(konf) = st.konflikty.get(&pid).copied() {
                    if teraz - konf > KONFLIKT_S {
                        st.konflikty.remove(&pid);
                        let blad = Value::Object(mapa_z_pol(vec![
                            ("kod", Value::String("konflikt".to_owned())),
                            (
                                "komunikat",
                                Value::String(
                                    "Wewnętrzny błąd aplikacji przy wysyłce.".to_owned(),
                                ),
                            ),
                        ]));
                        let _ = self.koniec_wew(
                            st,
                            Some(&p_akt),
                            "blad",
                            Some(blad),
                            Pending::Nieznane,
                            None,
                        );
                        continue;
                    }
                }
                let dz_ostatnie = st.dzienniki.get(&pid).and_then(|d| d.ostatnie_at);
                if matches!(
                    jako_tekst(p_akt.get("stan")).as_str(),
                    "przyjety" | "czeka_na_ture"
                ) && jako_f64(p_akt.get("przyjety_at"))
                    .is_some_and(|t| teraz - t >= CZEKA_NA_TURE_S)
                    && dz_ostatnie.is_none()
                {
                    if let Some(run_id) = p_akt
                        .get("run_id")
                        .filter(|v| prawdziwa(v))
                        .and_then(Value::as_str)
                    {
                        let sonda_ok = st
                            .sonda_stanu
                            .get(&pid)
                            .copied()
                            .is_none_or(|t| teraz - t >= CZEKA_NA_TURE_S);
                        if sonda_ok {
                            st.sonda_stanu.insert(pid.clone(), teraz);
                            let rej = self.clone();
                            let profil_s = profil.clone();
                            let run_id_s = run_id.to_owned();
                            let pid_s = pid.clone();
                            self.spawn(async move {
                                let Ok(st_map) =
                                    rej.wewn.brama.stan(&profil_s, &run_id_s).await
                                else {
                                    return;
                                };
                                let s = st_txt(&st_map, "status");
                                if BRAMA_KONCOWE.contains(&s.as_str()) {
                                    if let Some(p_now) = rej.przebieg(&pid_s) {
                                        if !hq_rozmowy_koncowy(&p_now) {
                                            rej.koniec_ze_statusu(Some(&p_now), &st_map);
                                        }
                                    }
                                }
                            });
                        }
                    }
                    if jako_tekst(p_akt.get("stan")) == "przyjety" {
                        let d = self.dzierzawa(&profil, &rodowod, teraz);
                        if d {
                            let _ = self.przejdz_wew(
                                st,
                                &p_akt,
                                "czeka_na_ture",
                                None,
                                false,
                                Map::new(),
                            );
                        }
                    }
                }
            } else if matches!(stan.as_str(), "pracuje" | "zatrzymywanie")
                && !p.get("run_id").is_some_and(prawdziwa)
                && p.get("user_msg_id").is_some_and(prawdziwa)
            {
                let rodowod = self.rodowod(&p);
                let profil = self.profil_bramy(&p);
                let d = self.dzierzawa(&profil, &rodowod, teraz);
                let mid = p.get("user_msg_id").and_then(Value::as_i64).unwrap_or(0);
                if !d && mid > 0 && self.odpowiedz_po(&profil, &rodowod, mid) {
                    let _ = self.koniec_wew(st, Some(&p), "gotowe", None, Pending::Nieznane, None);
                }
            }
            self.zapisz_goraca_wew(st, &pid);
        }
    }

    async fn straznik_petla(&self) {
        while self.wewn.dziala.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_secs(10)).await;
            if !self.wewn.dziala.load(Ordering::SeqCst) {
                break;
            }
            self.straznik().await;
        }
    }

    pub(crate) async fn straznik(&self) {
        let teraz = zegar();
        let aktywne = match self.db() {
            Ok(db) => db.przebiegi_aktywne(db.polaczenie()).unwrap_or_default(),
            Err(_) => return,
        };
        for p in aktywne {
            let pid = jako_tekst(p.get("id"));
            let stan = jako_tekst(p.get("stan"));
            if matches!(stan.as_str(), "kolejka" | "dopisany" | "czeka_na_zgode") {
                continue;
            }
            let run_id = jako_tekst(p.get("run_id"));
            let z_osi = run_id.is_empty()
                && p.get("user_msg_id").is_some_and(prawdziwa)
                && matches!(stan.as_str(), "pracuje" | "zatrzymywanie");
            if run_id.is_empty() && !z_osi {
                continue;
            }
            let start = jako_f64(p.get("wyslany_at"))
                .or_else(|| jako_f64(p.get("utworzony_at")))
                .unwrap_or(teraz);
            if teraz - start > dlugo_s() {
                let nowy = {
                    let mut st = self.stan_lock();
                    st.dlugo.insert(pid.clone())
                };
                if nowy {
                    self.nadaj_stan(&p);
                }
            }
            let dz_ostatnie = {
                let st = self.stan_lock();
                st.dzienniki.get(&pid).and_then(|d| d.ostatnie_at)
            };
            let ostatnie = dz_ostatnie
                .or_else(|| jako_f64(p.get("ostatnie_zdarzenie_at")))
                .or_else(|| jako_f64(p.get("przyjety_at")))
                .unwrap_or(start);
            if teraz - ostatnie <= CISZA_S {
                continue;
            }
            let mut brak = false;
            let profil = self.profil_bramy(&p);
            let mut st_map = Value::Object(Map::new());
            if !z_osi {
                match self.wewn.brama.stan(&profil, &run_id).await {
                    Ok(s) => st_map = s,
                    Err(e) => {
                        if e.kod != "brak" {
                            continue;
                        }
                        brak = true;
                        let mut st = self.stan_lock();
                        st.brak_404.entry(pid.clone()).or_insert(teraz);
                    }
                }
            }
            let s = if z_osi {
                String::new()
            } else {
                st_txt(&st_map, "status")
            };
            if BRAMA_KONCOWE.contains(&s.as_str()) {
                let p_akt = self.przebieg(&pid);
                self.koniec_ze_statusu(p_akt.as_ref(), &st_map);
                continue;
            }
            if matches!(
                s.as_str(),
                "running" | "queued" | "stopping" | "waiting_for_approval"
            ) {
                continue;
            }
            let rodowod = self.rodowod(&p);
            if self.dzierzawa(&profil, &rodowod, teraz) {
                continue;
            }
            let (max_id, _) = self.stan_sesji(&profil, &rodowod);
            let prog = if brak { ZGUBIONY_404_S } else { ZGUBIONY_S };
            let zgubiony = {
                let mut st = self.stan_lock();
                match st.wiersze.get(&pid).copied() {
                    Some((byl_id, byl_at)) if byl_id == max_id => teraz - byl_at >= prog,
                    _ => {
                        st.wiersze.insert(pid.clone(), (max_id, teraz));
                        false
                    }
                }
            };
            if zgubiony {
                self.loguj(&format!(
                    "jarvo-hq: przebieg {pid}: zgubiony (brama: {})",
                    if z_osi {
                        "bez run_id".to_owned()
                    } else if s.is_empty() {
                        "404".to_owned()
                    } else {
                        s
                    }
                ));
                let p_akt = self.przebieg(&pid);
                let _ = self.koniec(p_akt.as_ref(), "zgubione", None, Pending::Nieznane, None);
            }
        }
        let pids: Vec<String> = {
            let st = self.stan_lock();
            st.dzienniki.keys().cloned().collect()
        };
        for pid in pids {
            let istnieje = self.przebieg(&pid).is_some();
            let mut st = self.stan_lock();
            if !istnieje {
                st.konflikty.remove(&pid);
                st.brak_404.remove(&pid);
                st.pierwszy_blad.remove(&pid);
                st.pierwszy_429.remove(&pid);
                st.stop_ponowiony.remove(&pid);
            }
            let mut usun = false;
            if let Some(dz) = st.dzienniki.get_mut(&pid) {
                if dz.koniec_at.is_none() && !istnieje {
                    dz.koniec_at = Some(teraz - DZIENNIK_PO_KONCU_S - 1.0);
                }
                if dz.koniec_at.is_some_and(|k| teraz - k > DZIENNIK_PO_KONCU_S) {
                    usun = true;
                }
            }
            if usun {
                st.dzienniki.remove(&pid);
                st.wiersze.remove(&pid);
                st.dlugo.remove(&pid);
            }
        }
        {
            let mut st = self.stan_lock();
            let wygasle: Vec<String> = st
                .wygasle
                .iter()
                .filter(|(_, at)| teraz - **at > WYGASLE_PAMIEC_S)
                .map(|(k, _)| k.clone())
                .collect();
            for k in wygasle {
                st.wygasle.remove(&k);
            }
        }
    }

    pub(crate) fn runda(&self) {
        let mut st = self.stan_lock();
        self.runda_wew(&mut st);
    }

    pub(crate) fn kontrola(&self) {
        {
            let mut st = self.stan_lock();
            self.kontrola_wew(&mut st);
        }
        self.kontrola_omp();
    }

    pub(crate) fn zdrowie(&self) -> Map<String, Value> {
        let st = self.stan_lock();
        mapa_z_pol(vec![
            ("limit", Value::Number((self.wewn.limit as u64).into())),
            ("sluchacze", Value::Number((st.sluchacze.len() as u64).into())),
            ("odpytywane", Value::Number((st.odpytywane.len() as u64).into())),
            ("dzienniki", Value::Number((st.dzienniki.len() as u64).into())),
        ])
    }

    pub(crate) fn aktywne_liczba(&self) -> usize {
        let Ok(db) = self.db() else {
            return 0;
        };
        db.przebiegi_aktywne(db.polaczenie())
            .unwrap_or_default()
            .into_iter()
            .filter(|p| hq_rozmowy::STANY_W_LIMICIE.contains(&jako_tekst(p.get("stan")).as_str()))
            .count()
    }

    pub(crate) fn zmiana_stanu(&self, _agent: Option<&str>) {
        self.obudz();
    }
}

struct Zlecenie<'a> {
    watek_id: &'a str,
    wpis_id: Option<&'a str>,
    agent: &'a str,
    prosba: &'a str,
    obrazy: &'a [Value],
    rola: &'a str,
    zrodlo: &'a str,
    autor: Option<&'a Value>,
    lancuch_id: Option<&'a str>,
    lancuch_zrodlo: &'a str,
    nadzorowany: bool,
    tekst: Option<&'a str>,
    ponowienie_z: Option<&'a str>,
    hop: i64,
    czat: bool,
}

fn powod_dopisku(powod: &str) -> (&'static str, &'static str) {
    for (k, pl, en) in POWODY_DOPISKU {
        if k == powod {
            return (pl, en);
        }
    }
    (POWODY_DOPISKU[0].1, POWODY_DOPISKU[0].2)
}

const PRZYCZYNY: [(&str, &str); 15] = [
    ("max_iterations", "Skończył się limit kroków"),
    ("max_iterations_reached", "Skończył się limit kroków"),
    ("iteration_budget", "Skończył się limit kroków"),
    ("iteration_budget_exhausted", "Skończył się limit kroków"),
    ("budget_exhausted", "Skończył się limit kroków"),
    ("provider_error", "Model przestał odpowiadać"),
    ("model_error", "Model przestał odpowiadać"),
    ("empty_response", "Model nic nie odpowiedział"),
    ("timeout", "Model przestał odpowiadać"),
    ("context_overflow", "Rozmowa jest za długa dla modelu"),
    ("context_length_exceeded", "Rozmowa jest za długa dla modelu"),
    ("auth_error", "Brak klucza albo zły klucz modelu"),
    ("credentials", "Brak klucza albo zły klucz modelu"),
    ("rate_limited", "Dostawca modelu ogranicza zapytania"),
    ("interrupted", "Tura przerwana"),
];
const OAUTH_DOSTAWCY: [&str; 6] = [
    "openai-codex",
    "nous",
    "xai-oauth",
    "qwen-oauth",
    "minimax-oauth",
    "google-gemini-cli",
];
const ZAPOWIEDZ_VERBS: [&str; 31] = [
    "Przewijam",
    "Sprawdzam",
    "Otwieram",
    "Biorę",
    "Klikam",
    "Wchodzę",
    "Pobieram",
    "Robię",
    "Zaczynam",
    "Uruchamiam",
    "Szukam",
    "Wracam",
    "Przechodzę",
    "Ładuję",
    "Zapisuję",
    "Odpalam",
    "Puszczam",
    "Czytam",
    "Patrzę",
    "Przeglądam",
    "Naprawiam",
    "Poprawiam",
    "Czekam",
    "Zbieram",
    "Liczę",
    "Piszę",
    "Lecę",
    "Idę",
    "Ruszam",
    "Działam",
    "Szukam",
];
const ZAPOWIEDZ_ZLE: [&str; 6] = [
    "Dziękuj",
    "Proponuj",
    "Rekomenduj",
    "Sugeruj",
    "Polecam",
    "Potwierdzam",
];
static ZAPOWIEDZ_OSOBA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[A-ZĄĆĘŁŃÓŚŹŻ]\w+uję\b").expect("wzór zapowiedzi")
});

fn przyczyna(powod: Option<&str>) -> &'static str {
    let szukany = powod.unwrap_or("");
    for (k, v) in PRZYCZYNY {
        if k == szukany {
            return v;
        }
    }
    "Nieznana przyczyna"
}

fn bez_odpowiedzi(kroki: i64, powod: Option<&str>) -> Value {
    Value::Object(mapa_z_pol(vec![
        ("kod", Value::String("bez_odpowiedzi".to_owned())),
        ("kroki", Value::Number(kroki.into())),
        (
            "komunikat",
            Value::String(format!(
                "Tura skończyła się po {kroki} krokach bez odpowiedzi. Napisz „dalej”, a agent dokończy od miejsca, w którym stanął."
            )),
        ),
        (
            "komunikat_en",
            Value::String(format!(
                "The turn ended after {kroki} steps without a reply. Send “continue” and the agent picks up where it stopped."
            )),
        ),
        (
            "szczegoly",
            Value::String(powod.unwrap_or("").to_owned()),
        ),
        (
            "powod_hermesa",
            powod
                .map(|s| Value::String(s.to_owned()))
                .unwrap_or(Value::Null),
        ),
    ]))
}

fn tys(liczba: &str) -> String {
    let cyfry: String = liczba.chars().filter(|c| c.is_ascii_digit()).collect();
    match cyfry.parse::<i64>() {
        Ok(n) => format!("{} tys.", ((n as f64) / 1000.0).round_ties_even() as i64),
        Err(_) => "?".to_owned(),
    }
}

fn blad_za_duzej_rozmowy(surowy: &str, powod: Option<&str>) -> Option<Value> {
    let tekst = format!("{} {}", powod.unwrap_or(""), surowy);
    if !ZA_DUZA_RE.is_match(&tekst) {
        return None;
    }
    let (ile, ile_en) = match ZA_DUZA_LICZBY_RE.captures(&tekst) {
        Some(m) => {
            let a = m.get(1).map(|x| x.as_str()).unwrap_or("");
            let b = m.get(2).map(|x| x.as_str()).unwrap_or("");
            let ta = tys(a);
            let tb = tys(b);
            (
                format!(" (ok. {ta} tokenów, okno modelu {tb})"),
                format!(
                    " (about {} tokens, model window {})",
                    ta.replace(" tys.", "k"),
                    tb.replace(" tys.", "k")
                ),
            )
        }
        None => (String::new(), String::new()),
    };
    Some(Value::Object(mapa_z_pol(vec![
        ("kod", Value::String("rozmowa_za_duza".to_owned())),
        (
            "komunikat",
            Value::String(format!(
                "Rozmowa jest za duża dla tego modelu{ile}, a streszczanie historii nie doszło do końca. Wybierz model z większym oknem albo zacznij nową rozmowę."
            )),
        ),
        (
            "komunikat_en",
            Value::String(format!(
                "The conversation is too large for this model{ile_en} and summarizing the history did not finish. Pick a model with a larger window or start a new conversation."
            )),
        ),
        ("szczegoly", Value::String(surowy.to_owned())),
    ])))
}

fn nazwa_dostawcy(slug: &str) -> String {
    let s = slug.trim().to_lowercase();
    match s.as_str() {
        "openai-codex" => "ChatGPT".to_owned(),
        "anthropic" => "Claude".to_owned(),
        "anthropic-api" => "Anthropic API".to_owned(),
        "openrouter" => "OpenRouter".to_owned(),
        "openai" | "openai-api" => "OpenAI API".to_owned(),
        "commandcode" => "Command Code".to_owned(),
        "numes" => "Numes".to_owned(),
        "deepseek" => "DeepSeek API".to_owned(),
        "gemini" | "google" => "Gemini API".to_owned(),
        "xai" => "xAI API".to_owned(),
        "xai-oauth" => "xAI Grok".to_owned(),
        "nous" => "Nous Portal".to_owned(),
        "qwen-oauth" => "Qwen".to_owned(),
        "minimax-oauth" => "MiniMax".to_owned(),
        "local-ai" => "Local AI".to_owned(),
        "agy-acp" => "Antigravity (agy)".to_owned(),
        "omp-acp" => "omp".to_owned(),
        "copilot-acp" => "GitHub Copilot".to_owned(),
        _ => {
            if slug.trim().is_empty() {
                "Dostawca modelu".to_owned()
            } else {
                slug.to_owned()
            }
        }
    }
}

fn czy_lokalny(dostawca: &str) -> bool {
    let s = dostawca.trim().to_lowercase();
    let s = s.strip_prefix("custom:").unwrap_or(s.as_str());
    matches!(s, "local-ai" | "ollama" | "lmstudio" | "llamacpp" | "vllm") || s.starts_with("local-ai@")
}

fn blad_serwera_lokalnego(surowy: &str, dostawca: &str, model: &str, adres: &str) -> Value {
    let tekst = surowy;
    let (gdzie, gdzie_en) = if adres.is_empty() {
        (String::new(), String::new())
    } else {
        (format!(" pod {adres}"), format!(" at {adres}"))
    };
    let (kod, pl, en) = if let Some(m) = LOK_OKNO_RE.captures(tekst) {
        let n = m.get(1).map(|x| x.as_str()).unwrap_or("");
        let mn = m.get(2).map(|x| x.as_str()).unwrap_or("");
        (
            "lokalny_okno",
            format!(
                "Model na tym komputerze ma okno {n} tokenów, a Jarvo potrzebuje co najmniej {mn}. Zainstaluj model jeszcze raz w Ustawienia › Model, instalator ustawi większe okno."
            ),
            format!(
                "The local model has a {n}-token window and Jarvo needs at least {mn}. Install the model again in Settings › Model, the installer sets a larger window."
            ),
        )
    } else if LOK_WCZYTUJE_RE.is_match(tekst) {
        (
            "lokalny_wczytuje",
            "Model na tym komputerze jeszcze się wczytuje do pamięci. Poczekaj chwilę i kliknij Ponów.".to_owned(),
            "The local model is still loading into memory. Wait a moment and click Retry.".to_owned(),
        )
    } else if LOK_BRAK_MODELU_RE.is_match(tekst) {
        let (jaki, jaki_en) = if model.is_empty() {
            ("tego modelu".to_owned(), "this model".to_owned())
        } else {
            (format!("modelu {model}"), format!("the model {model}"))
        };
        (
            "lokalny_model",
            format!(
                "Serwer modelu{gdzie} nie ma {jaki}. Wybierz model z listy w Ustawienia › Model."
            ),
            format!(
                "The model server{gdzie_en} does not have {jaki_en}. Pick a model from the list in Settings › Model."
            ),
        )
    } else if LOK_PAMIEC_RE.is_match(tekst) {
        (
            "lokalny_pamiec",
            "Model na tym komputerze przestał liczyć (za mało pamięci karty). Uruchamiam go ponownie z mniejszym oknem.".to_owned(),
            "The model on this computer stopped computing (not enough GPU memory). Restarting it with a smaller context window.".to_owned(),
        )
    } else if tekst.trim().is_empty() || LOK_POLACZENIE_RE.is_match(tekst) {
        (
            "lokalny_serwer",
            format!(
                "Serwer modelu na tym komputerze nie odpowiada{gdzie}. Uruchom go ponownie albo otwórz Ustawienia › Model."
            ),
            format!(
                "The model server on this computer is not responding{gdzie_en}. Restart it or open Settings › Model."
            ),
        )
    } else {
        let krotko = skroc(&tekst.split_whitespace().collect::<Vec<_>>().join(" "), 160);
        (
            "lokalny_blad",
            format!("Serwer modelu na tym komputerze zwrócił błąd: {krotko}"),
            format!("The model server on this computer returned an error: {krotko}"),
        )
    };
    let mut out = Map::new();
    out.insert("kod".to_owned(), Value::String(kod.to_owned()));
    out.insert("komunikat".to_owned(), Value::String(pl));
    out.insert("komunikat_en".to_owned(), Value::String(en));
    out.insert(
        "dostawca".to_owned(),
        Value::String(if dostawca.trim().is_empty() {
            "local-ai".to_owned()
        } else {
            dostawca.trim().to_lowercase()
        }),
    );
    if !tekst.is_empty() {
        out.insert("szczegoly".to_owned(), Value::String(tekst.to_owned()));
    }
    Value::Object(out)
}

fn blad_braku_logowania(
    dostawca: &str,
    sposob: &str,
    szczegoly: &str,
    glowny: bool,
) -> Value {
    if czy_lokalny(dostawca) {
        return blad_serwera_lokalnego(szczegoly, dostawca, "", "");
    }
    let nazwa = if dostawca.is_empty() {
        "Dostawca modelu".to_owned()
    } else {
        nazwa_dostawcy(dostawca)
    };
    let nazwa_en = if dostawca.is_empty() {
        "The model provider".to_owned()
    } else {
        nazwa_dostawcy(dostawca)
    };
    let (mut pl, mut en) = if sposob == "lokalny" {
        (
            format!("{nazwa} nie odpowiada: uruchom serwer w Ustawienia › Model albo wybierz inny model."),
            format!("{nazwa_en} is not responding: start the server in Settings › Model or pick another model."),
        )
    } else if sposob == "klucz" {
        (
            format!("{nazwa} nie ma klucza API: dodaj klucz w Ustawienia › Model albo wybierz inny model."),
            format!("{nazwa_en} has no API key: add a key in Settings › Model or pick another model."),
        )
    } else {
        (
            format!("{nazwa} nie jest zalogowany: zaloguj się w Ustawienia › Model albo wybierz inny model."),
            format!("{nazwa_en} is not signed in: sign in under Settings › Model or pick another model."),
        )
    };
    if glowny {
        pl = format!(
            "Główny model Jarva ({nazwa}) nie jest zalogowany, a Hermes sprawdza go przed każdą rozmową, także z modelem na tym komputerze: zaloguj się w Ustawienia › Model albo ustaw tam model lokalny jako główny."
        );
        en = format!(
            "Jarvo's main model ({nazwa_en}) is not signed in, and Hermes checks it before every conversation, even with a model on this computer: sign in under Settings › Model or make the local model the main one there."
        );
    }
    let mut out = Map::new();
    out.insert("kod".to_owned(), Value::String("brak_logowania".to_owned()));
    out.insert("komunikat".to_owned(), Value::String(pl));
    out.insert("komunikat_en".to_owned(), Value::String(en));
    if !dostawca.is_empty() {
        out.insert(
            "dostawca".to_owned(),
            Value::String(dostawca.trim().to_lowercase()),
        );
    }
    if !szczegoly.is_empty() {
        out.insert("szczegoly".to_owned(), Value::String(szczegoly.to_owned()));
    }
    Value::Object(out)
}

fn blad_uwierzytelnienia(
    surowy: &str,
    powod: Option<&str>,
    dostawca: &str,
    model: &str,
    adres: &str,
) -> Option<Value> {
    let tekst = surowy;
    let p = powod.unwrap_or("").trim().to_lowercase();
    if czy_lokalny(dostawca) {
        let glowny = if BLAD_LOGOWANIA_RE.is_match(tekst) {
            DOSTAWCA_W_BLEDZIE
                .iter()
                .find(|(_, w)| w.is_match(tekst))
                .map(|(k, _)| *k)
                .unwrap_or("")
        } else {
            ""
        };
        if !glowny.is_empty() && !czy_lokalny(glowny) {
            let sposob = if OAUTH_DOSTAWCY.contains(&glowny) {
                "oauth"
            } else {
                "klucz"
            };
            return Some(blad_braku_logowania(glowny, sposob, tekst, true));
        }
        if matches!(
            p.as_str(),
            "auth_error" | "credentials" | "provider_error" | "model_error" | "timeout"
        ) || tekst.trim().is_empty()
            || BLAD_LOGOWANIA_RE.is_match(tekst)
            || LOK_OKNO_RE.is_match(tekst)
            || LOK_WCZYTUJE_RE.is_match(tekst)
            || LOK_BRAK_MODELU_RE.is_match(tekst)
            || LOK_POLACZENIE_RE.is_match(tekst)
            || LOK_PAMIEC_RE.is_match(tekst)
        {
            return Some(blad_serwera_lokalnego(tekst, dostawca, model, adres));
        }
        return None;
    }
    if dostawca.trim().is_empty() && LOK_PAMIEC_RE.is_match(tekst) {
        return Some(blad_serwera_lokalnego(tekst, "local-ai", model, adres));
    }
    if !matches!(p.as_str(), "auth_error" | "credentials") && !BLAD_LOGOWANIA_RE.is_match(tekst) {
        return None;
    }
    let mut slug = dostawca.trim().to_lowercase();
    if slug.is_empty() {
        for (kand, wzor) in DOSTAWCA_W_BLEDZIE.iter() {
            if wzor.is_match(tekst) {
                slug = (*kand).to_owned();
                break;
            }
        }
    }
    let maly = tekst.to_lowercase();
    let sposob = if !OAUTH_DOSTAWCY.contains(&slug.as_str())
        && (maly.contains("api_key") || maly.contains("api key") || maly.contains("klucz"))
    {
        "klucz"
    } else {
        "oauth"
    };
    Some(blad_braku_logowania(&slug, sposob, tekst, false))
}

fn para_dostawcy(d: Option<&Value>) -> Option<(String, String)> {
    let m = d?.as_object()?;
    let dost = m.get("provider")?.as_str()?;
    let model = m.get("model")?.as_str()?;
    if !PARAM_DOSTAWCY_RE.is_match(dost) || !PARAM_MODELU_RE.is_match(model) {
        return None;
    }
    let slug = dost.to_lowercase();
    let slug = slug.strip_prefix("custom:").unwrap_or(slug.as_str());
    Some((nazwa_dostawcy(slug), model.to_owned()))
}

fn wykonawca_z(runtime: Option<&Value>) -> Option<Value> {
    let r = runtime?;
    let m = r.as_object()?;
    let wynik = para_dostawcy(Some(r))?;
    let wybrany = para_dostawcy(m.get("requested"));
    let mut dane = Map::new();
    dane.insert("dostawca".to_owned(), Value::String(wynik.0.clone()));
    dane.insert("model".to_owned(), Value::String(wynik.1.clone()));
    if let Some(w) = wybrany {
        if w != wynik {
            dane.insert(
                "wybrano".to_owned(),
                Value::String(format!("{} · {}", w.0, w.1)),
            );
        }
    }
    Some(Value::Object(dane))
}

fn ryzyko(ev: &Value) -> &'static str {
    let mut tekst = format!(
        "{} {}",
        jako_tekst(ev.get("pattern_key")),
        jako_tekst(ev.get("description"))
    );
    if let Some(Value::Array(a)) = ev.get("pattern_keys") {
        for k in a {
            tekst.push(' ');
            tekst.push_str(&hq_rozmowy::tekst_z_value(k));
        }
    }
    let maly = tekst.to_lowercase();
    let mut szukaj = 0usize;
    while let Some(i) = maly[szukaj..].find("delet") {
        let idx = szukaj + i;
        let przed = &maly[..idx];
        if !przed.ends_with("reg ") && !przed.ends_with("reg.exe ") {
            return "Agent chce usunąć pliki";
        }
        szukaj = idx + 5;
    }
    for (wzor, zdanie) in RYZYKA.iter() {
        if wzor.is_match(&tekst) {
            return *zdanie;
        }
    }
    RYZYKO_DOMYSLNE
}

fn zdanie_zgody(komentarz: &str) -> String {
    let bez = komentarz.replace(['*', '`'], "");
    let t = bez.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return String::new();
    }
    let chars: Vec<(usize, char)> = t.char_indices().collect();
    let mut last = 0usize;
    for idx in 0..chars.len() {
        let (_, c) = chars[idx];
        if matches!(c, '.' | '!' | '?') {
            let mut j = idx + 1;
            if j < chars.len() && chars[j].1.is_whitespace() {
                while j < chars.len() && chars[j].1.is_whitespace() {
                    j += 1;
                }
                last = if j < chars.len() { chars[j].0 } else { t.len() };
            }
        }
    }
    let z = t[last..].trim();
    if znaki_len(z) <= 200 {
        z.to_owned()
    } else {
        format!("{}…", skroc(z, 199).trim_end())
    }
}

fn ostatnie_zdanie(t: &str) -> String {
    let chars: Vec<(usize, char)> = t.char_indices().collect();
    let mut last = 0usize;
    for idx in 0..chars.len() {
        let (_, c) = chars[idx];
        if matches!(c, '.' | '!' | '…') {
            let mut j = idx + 1;
            if j < chars.len() && chars[j].1.is_whitespace() {
                while j < chars.len() && chars[j].1.is_whitespace() {
                    j += 1;
                }
                last = if j < chars.len() { chars[j].0 } else { t.len() };
            }
        }
    }
    t[last..].trim().to_owned()
}

fn wielka(c: &str) -> String {
    let mut slowa: Vec<String> = c.splitn(3, ' ').map(str::to_owned).collect();
    if let Some(first) = slowa.first_mut() {
        let mut ch = first.chars();
        if let Some(f) = ch.next() {
            *first = f.to_uppercase().collect::<String>() + ch.as_str();
        }
    }
    if slowa.len() > 1
        && matches!(
            slowa[0].as_str(),
            "Teraz" | "Najpierw" | "Zaraz" | "Dalej" | "Więc"
        )
    {
        let mut ch = slowa[1].chars();
        if let Some(f) = ch.next() {
            slowa[1] = f.to_uppercase().collect::<String>() + ch.as_str();
        }
    }
    slowa.join(" ")
}

fn plasko_z_mapowaniem(t: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(t.len());
    let mut mapa = Vec::with_capacity(t.chars().count());
    for (i, c) in t.char_indices() {
        let lc = c.to_lowercase().next().unwrap_or(c);
        let folded = match lc {
            'ą' => 'a',
            'ć' => 'c',
            'ę' => 'e',
            'ł' => 'l',
            'ń' => 'n',
            'ó' => 'o',
            'ś' => 's',
            'ź' => 'z',
            'ż' => 'z',
            'á' | 'à' | 'â' | 'ä' | 'ã' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ö' | 'ô' | 'ò' | 'õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            'ß' => 's',
            '–' | '—' => '-',
            _ => {
                if lc.is_ascii() {
                    lc
                } else {
                    '?'
                }
            }
        };
        out.push(folded);
        mapa.push(i);
    }
    (out, mapa)
}

fn liczba_slowna(slowo: &str) -> Option<i64> {
    Some(match slowo {
        "kilkanascie" => 15,
        "kilkadziesiat" => 30,
        "dziesiec" => 10,
        "pietnascie" => 15,
        "dwadziescia" => 20,
        "trzydziesci" => 30,
        "czterdziesci" => 40,
        "piecdziesiat" => 50,
        "sto" => 100,
        _ => return None,
    })
}

fn zamowienie_listy(tekst: &str) -> String {
    let (folded, mapa) = plasko_z_mapowaniem(tekst);
    for m in ZAMOWIENIE_LISTY_RE.find_iter(&folded) {
        let start = m.start();
        if m.get(1).is_some() && start > 0 {
            let prev = folded[..start].chars().next_back().unwrap_or('\0');
            if prev.is_ascii_digit() || matches!(prev, '.' | ',' | ':') {
                continue;
            }
        }
        let mut liczby: Vec<i64> = Vec::new();
        for g in [1usize, 3, 4] {
            if let Some(x) = m.get(g) {
                if let Ok(n) = x.as_str().parse::<i64>() {
                    liczby.push(n);
                }
            }
        }
        if let Some(x) = m.get(2) {
            if let Some(n) = liczba_slowna(x.as_str()) {
                liczby.push(n);
            }
        }
        if liczby.iter().copied().max().unwrap_or(0) < LISTA_MIN {
            continue;
        }
        let orig_start = mapa.get(start).copied().unwrap_or(tekst.len());
        let mut orig_end = mapa.get(m.end()).copied().unwrap_or(tekst.len());
        let reszta = &tekst[orig_end..];
        let dodatkowe: usize = reszta
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .map(char::len_utf8)
            .sum();
        orig_end += dodatkowe;
        return tekst[orig_start..orig_end]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
    }
    String::new()
}

fn stempel_listy(tekst: &str) -> bool {
    let Some(ostatni) = STEMPEL_LISTY_RE
        .find_iter(tekst)
        .filter_map(|m| m.get(1))
        .last()
    else {
        return false;
    };
    let Ok(n) = ostatni.as_str().parse::<usize>() else {
        return false;
    };
    let mut linki: HashSet<&str> = HashSet::new();
    for m in LINK_RE.find_iter(tekst) {
        linki.insert(m.as_str());
    }
    linki.len() >= n
}

fn lista_w_odpowiedzi(tekst: &str) -> bool {
    let mut linki: HashSet<&str> = HashSet::new();
    for m in LINK_RE.find_iter(tekst) {
        linki.insert(m.as_str());
    }
    linki.len() >= LISTA_LINKI
        || tekst
            .lines()
            .filter(|linia| CENA_RE.is_match(linia))
            .count()
            >= LISTA_CENY
}

fn zaczyna_zapowiedz(s: &str) -> bool {
    let mut rest = s;
    for prefiks in ["Teraz ", "Najpierw ", "Zaraz ", "Dalej ", "Więc "] {
        if let Some(r) = rest.strip_prefix(prefiks) {
            rest = r;
            break;
        }
    }
    if ZAPOWIEDZ_ZLE.iter().any(|z| rest.starts_with(*z)) {
        return false;
    }
    for verb in ZAPOWIEDZ_VERBS {
        if let Some(r) = rest.strip_prefix(verb) {
            if r.chars().next().is_none_or(|c| !(c.is_alphanumeric() || c == '_')) {
                return true;
            }
        }
    }
    ZAPOWIEDZ_OSOBA_RE.is_match(rest)
}

fn zapowiedz_bez_kroku(tekst: &str) -> String {
    let bez = tekst.replace('*', "");
    let t = bez.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return String::new();
    }
    let ogon = ostatnie_znaki(&t, 300);
    if ogon.contains('?') || t.contains("[[czeka-na-tak]]") {
        return String::new();
    }
    let z = ostatnie_zdanie(&t);
    if z.is_empty() || znaki_len(&z) > 220 {
        return String::new();
    }
    let zl = z.to_lowercase();
    if ["twoj", "ciebie", "tobie", "zgod", "decyzj", "jaro"]
        .iter()
        .any(|w| zl.contains(w))
    {
        return String::new();
    }
    let mut czlony: Vec<String> = Vec::new();
    let mut start = 0usize;
    for m in CZLONY_RE.find_iter(&z) {
        czlony.push(z[start..m.start()].trim().to_owned());
        start = m.end();
    }
    czlony.push(z[start..].trim().to_owned());
    if czlony
        .iter()
        .filter(|c| !c.is_empty())
        .any(|c| zaczyna_zapowiedz(&wielka(c)))
    {
        z
    } else {
        String::new()
    }
}
