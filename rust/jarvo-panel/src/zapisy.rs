//! Zapis rozmów w panelu Jarva: `POST /rozmowy`, `POST /rozmowy/{wid}/wiadomosci`, `PATCH` i `DELETE
//! /rozmowy/{wid}`, `POST /rozmowy/{wid}/przywroc`, `POST /rozmowy/{wid}/przeczytane` oraz
//! `PATCH /rozmowcy/{klucz}` z `hq/plugin/trasy_rozmow.py`. Ścieżki bez prefiksu; rodzic dokłada prefiks,
//! klucz panelu i globalny CSRF zapisu. Wysyłka trafia do kolejki silnika rozmów w bazie `hq_rozmowy`
//! (`wpisy` + `przebiegi`), odbiera ją oddzielny dyspozytor.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{patch, post};
use axum::Router;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::Engine as _;
use jarvo_rdzen::blad::{Blad as RdzBlad, Rodzaj};
use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona};
use jarvo_rdzen::hq_agenci::{self, Agenci};
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::hq_kontekst;
use jarvo_rdzen::hq_omp_sesje::{self, BrakZaleznosci};
use jarvo_rdzen::hq_rozmowcy;
use jarvo_rdzen::hq_rozmowcy::Zaleznosci as _;
use jarvo_rdzen::hq_rozmowy::{
    self, BazaSqlite, BladSqlite, Kontekst, Rozmowy,
};
use jarvo_rdzen::hq_sciezki;
use jarvo_rdzen::hq_wzmianki;
use jarvo_rdzen::system;
use percent_encoding::percent_decode_str;
use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

const SILNIK_PL: &str =
    "Silnik rozmów nie działa: odśwież stronę albo zajrzyj do Ustawienia › Stan.";
const SILNIK_EN: &str =
    "The conversation engine is not running: reload the page or check Settings › Status.";
const BRAK_ROZMOWY_PL: &str = "Nie ma takiej rozmowy.";
const BRAK_ROZMOWY_EN: &str = "No such conversation.";
const BRAK_ROZMOWCY_PL: &str = "Nie ma takiego rozmówcy.";
const BRAK_ROZMOWCY_EN: &str = "No such partner.";
const W_KOSZU_PL: &str = "Ta rozmowa jest w koszu: przywróć ją, żeby pisać dalej.";
const W_KOSZU_EN: &str = "This conversation is in the trash: restore it to keep writing.";
const ROZMOWCA_DELETE_PL: &str = "Rozmowy z rozmówcą nie da się usunąć.";
const ROZMOWCA_DELETE_EN: &str = "A partner conversation cannot be deleted.";
const ROZMOWCA_ARCHIVE_PL: &str = "Rozmowy z rozmówcą nie da się zarchiwizować.";
const ROZMOWCA_ARCHIVE_EN: &str = "A partner conversation cannot be archived.";
const ROZMOWCA_GONE_PL: &str = "Tego rozmówcy nie ma już w konfiguracji.";
const ROZMOWCA_GONE_EN: &str = "This partner is no longer configured.";
const PRACA_TRWA_PL: &str = "W tej rozmowie trwa praca: zatrzymać ją czy zostawić?";
const PRACA_TRWA_EN: &str = "Work is running in this conversation: stop it or leave it?";
const ZADANIA_W_TOKU_PL: &str =
    "Najpierw odwołaj powiązane zadania na Osi floty. Rozmowa pozostaje na miejscu.";
const ZADANIA_W_TOKU_EN: &str =
    "Cancel linked tasks on the fleet timeline first. The conversation has not been moved.";
const ZLY_WYBOR_PRACY_PL: &str = "Nieznany wybór pracy.";
const ZLY_WYBOR_PRACY_EN: &str = "Unknown work choice.";
const TYTUL_PUSTY_PL: &str = "Tytuł nie może być pusty.";
const TYTUL_PUSTY_EN: &str = "The title cannot be empty.";
const ZLY_KOORDYNATOR_PL: &str = "Tej rozmowy nie może prowadzić ten agent.";
const ZLY_KOORDYNATOR_EN: &str = "This agent cannot lead a conversation.";
const NIEZNANY_AGENT_PL: &str = "Nie ma takiego agenta.";
const NIEZNANY_AGENT_EN: &str = "No such agent.";
const AGENT_NIEDOSTEPNY_PL: &str = "Agent tej rozmowy nie jest już dostępny.";
const AGENT_NIEDOSTEPNY_EN: &str = "This conversation's agent is no longer available.";
const KOMENDA_PL: &str = "To komenda: panel wykonuje ją sam (POST /komendy), nie wysyła jej agentowi.";
const KOMENDA_EN: &str =
    "This is a command: the panel runs it itself (POST /komendy) instead of sending it to the agent.";
const PUSTA_TRESC_PL: &str = "Nie ma czego wysłać.";
const PUSTA_TRESC_EN: &str = "There is nothing to send.";
const ZLA_SCIEZKA_PL: &str = "Nie widzę tego pliku na dysku floty.";
const ZLA_SCIEZKA_EN: &str = "That file is not on the fleet disk.";
const ZA_DUZO_OBRAZOW_PL: &str = "Najwyżej 4 obrazy w jednej wiadomości.";
const ZA_DUZO_OBRAZOW_EN: &str = "At most 4 images per message.";
const ZA_DUZE_OBRAZY_PL: &str = "Obrazy są za duże: wyślij mniejsze albo mniej.";
const ZA_DUZE_OBRAZY_EN: &str = "The images are too large: send smaller or fewer.";
const ZLY_OBRAZ_URL_PL: &str = "Obraz musi przyjść jako data URL (base64).";
const ZLY_OBRAZ_URL_EN: &str = "An image must be a base64 data URL.";
const ZLY_OBRAZ_USZKODZONY_PL: &str = "Uszkodzony obraz.";
const ZLY_OBRAZ_USZKODZONY_EN: &str = "Corrupted image.";
const ZLY_OBRAZ_TYP_PL: &str = "To nie jest obraz PNG, JPEG, WebP ani GIF.";
const ZLY_OBRAZ_TYP_EN: &str = "This is not a PNG, JPEG, WebP or GIF image.";
const ZAJETE_PL: &str = "Nie da się zapisać obrazu, spróbuj jeszcze raz.";
const ZAJETE_EN: &str = "The image could not be saved, try again.";
const DYSK_PL: &str = "Nie da się zapisać obrazu na dysku, sprawdź wolne miejsce.";
const DYSK_EN: &str = "The image could not be saved to disk, check free space.";
const ZLY_TYP_PL: &str = "Treść musi być w JSON.";
const ZLY_TYP_EN: &str = "The body must be JSON.";
const ZA_DUZE_PL: &str = "Za duża wiadomość: wyślij mniejsze albo mniej obrazów.";
const ZA_DUZE_EN: &str = "The message is too large: send smaller or fewer images.";
const ZA_SZYBKO_WATEK_PL: &str = "Za dużo nowych rozmów naraz, poczekaj chwilę.";
const ZA_SZYBKO_WATEK_EN: &str = "Too many new conversations at once, wait a moment.";
const ZA_SZYBKO_WIAD_PL: &str = "Za dużo wiadomości naraz, poczekaj chwilę.";
const ZA_SZYBKO_WIAD_EN: &str = "Too many messages at once, wait a moment.";
const KLUCZ_ZAJETY_POWTORKA_PL: &str = "Pod tym kluczem zapisano inną wiadomość.";
const KLUCZ_ZAJETY_POWTORKA_EN: &str = "A different message was saved with this key.";
const ZAPIS_WIADOMOSCI_PL: &str = "Nie potwierdzono zapisu wiadomości. Sprawdź rozmowę.";
const ZAPIS_WIADOMOSCI_EN: &str = "Message storage was not confirmed. Check the conversation.";
const ZAPIS_ROZMOWY_PL: &str = "Nie potwierdzono zapisu rozmowy. Sprawdź listę rozmów.";
const ZAPIS_ROZMOWY_EN: &str =
    "Conversation storage was not confirmed. Check the conversation list.";
const PRACA_ZOSTAWIONA: &str = "Praca zostawiona";

const TEKST_MAKS: usize = 400_000;
const OBRAZY_MAKS: usize = 4;
const ZALACZNIKI_MAKS: usize = 8;
const OBRAZY_BAJTY: usize = 7_000_000;
const CIALO_WYSYLKI_MAKS: usize = 7_600_000;
const CIALO_MAKS: usize = 64_000;
const TEMPO_WIADOMIEN: (usize, f64) = (10, 10.0);
const TEMPO_WATKOW: (usize, f64) = (30, 60.0);

const B64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::RequireCanonical),
);

static STERUJACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]").expect("wzór znaków sterujących")
});
static KOMENDA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)^/[A-Za-z][A-Za-z0-9_-]{0,31}(?:@[\w.-]+)?(?:\s+.*)?$")
        .expect("wzór komendy")
});
static PROC_ENVIRON: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/proc/[^/\s]+/environ\b").expect("wzór /proc"));
static POUFNY_BAZA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:[\w.-]*\.env|\.env(?:\.[\w-]+)?|\.envrc|auth\.json|[\w.-]+\.token|body_token|adbkey|",
        r"state\.db(?:-wal|-shm)?|[\w.-]+\.(?:keystore|jks|p12|pfx|sekret|klucz)|[\w.-]+-token|",
        r"id_(?:rsa|ed25519|ecdsa|dsa))$"
    ))
    .expect("wzór pliku poświadczeń")
});
static POUFNY_SLASH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:[\w.-]+\.(?:pem|key)|(?:[\w.-]*[._-])?credentials(?:\.\w+)?|\.netrc|",
        r"\.git-credentials|\.pypirc|Cookies|Login Data(?: For Account)?|Web Data|Local State)$"
    ))
    .expect("wzór ścieżki poświadczeń")
});

#[derive(Clone)]
struct Stan {
    home: Arc<PathBuf>,
    jarvo_dir: Arc<PathBuf>,
    hub: crate::strumien::Hub,
    tempo: Arc<Mutex<TempoStan>>,
    zapis: Arc<Mutex<()>>,
}

struct TempoStan {
    okna: HashMap<String, VecDeque<Instant>>,
}

impl TempoStan {
    fn nowy() -> Self {
        TempoStan {
            okna: HashMap::new(),
        }
    }
}

struct TempoRez {
    klucz: String,
    czas: Instant,
}

struct TempoGuard {
    tempo: Arc<Mutex<TempoStan>>,
    rez: Option<TempoRez>,
}

impl TempoGuard {
    fn keep(mut self) {
        self.rez = None;
    }
}

impl Drop for TempoGuard {
    fn drop(&mut self) {
        if let Some(rez) = self.rez.take() {
            let mut g = self.tempo.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(okno) = g.okna.get_mut(&rez.klucz)
                && let Some(pos) = okno.iter().position(|t| *t == rez.czas)
            {
                okno.remove(pos);
            }
        }
    }
}

enum BladAkcji {
    Http(Response),
    Sqlite(BladSqlite),
}

impl From<BladSqlite> for BladAkcji {
    fn from(blad: BladSqlite) -> Self {
        BladAkcji::Sqlite(blad)
    }
}

#[derive(Clone)]
struct Obraz {
    nazwa: String,
    dane: String,
}

#[derive(Clone)]
struct WyslijBody {
    tekst: String,
    klucz: String,
    zalaczniki: Vec<String>,
    obrazy: Vec<Obraz>,
    adresaci: Option<Vec<String>>,
    tryb_kolejki: String,
    odpowiedz_na: Option<String>,
}

#[derive(Clone)]
struct ModelStartuBody {
    model: String,
    provider: String,
}

#[derive(Clone)]
struct NowyWatekBody {
    tytul: String,
    koordynator: String,
    czat: bool,
    model: Option<ModelStartuBody>,
    wiadomosc: Option<WyslijBody>,
}

#[derive(Clone)]
struct ZmianaWatkuBody {
    tytul: Option<String>,
    przypiety: Option<bool>,
    archiwum: Option<bool>,
    praca: Option<String>,
}

#[derive(Clone)]
struct ZmianaRozmowcyBody {
    kolejnosc: Option<i64>,
}

#[derive(Clone)]
struct PrzeczytaneBody {
    do_at: f64,
}

struct Przygotowana {
    obrazy: Vec<(String, Vec<u8>, &'static str)>,
    zalaczniki: Vec<Map<String, Value>>,
    adresaci: Vec<String>,
    tresc: String,
    ostrzezenia: Vec<String>,
    czat: bool,
    odcisk: Option<String>,
}

fn czas_systemowy() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn data_lokalna(ts: f64) -> String {
    match chrono::DateTime::<chrono::Utc>::from_timestamp(ts as i64, 0) {
        Some(dt) => dt
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d")
            .to_string(),
        None => String::new(),
    }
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

fn blad_dane(status: u16, kod: &str, pl: &str, en: &str, dane: &[(&str, Value)]) -> Response {
    let mut wewnatrz = Map::new();
    wewnatrz.insert("kod".to_owned(), Value::String(kod.to_owned()));
    wewnatrz.insert("komunikat".to_owned(), Value::String(pl.to_owned()));
    wewnatrz.insert("komunikat_en".to_owned(), Value::String(en.to_owned()));
    for (klucz, wartosc) in dane {
        wewnatrz.insert((*klucz).to_owned(), wartosc.clone());
    }
    let mut mapa = Map::new();
    mapa.insert("blad".to_owned(), Value::Object(wewnatrz));
    crate::odpowiedz_json(status, &Value::Object(mapa))
}

fn blad_pole(pole: &str) -> Response {
    let (pl, en) = if pole.is_empty() {
        ("treść", "body")
    } else {
        (pole, pole)
    };
    blad_dane(
        422,
        "zle_dane",
        &format!("Niepoprawne dane ({pl})."),
        &format!("Invalid data ({en})."),
        &[("pole", Value::String(pole.to_owned()))],
    )
}

fn blad_pydantic_query(typ: &str, msg: &str, wartosc: &str) -> Response {
    let mut element = Map::new();
    element.insert("type".to_owned(), Value::String(typ.to_owned()));
    element.insert(
        "loc".to_owned(),
        Value::Array(vec![
            Value::String("query".to_owned()),
            Value::String("trwale".to_owned()),
        ]),
    );
    element.insert("msg".to_owned(), Value::String(msg.to_owned()));
    element.insert("input".to_owned(), Value::String(wartosc.to_owned()));
    let mut cialo = Map::new();
    cialo.insert("detail".to_owned(), Value::Array(vec![Value::Object(element)]));
    crate::odpowiedz_json(422, &Value::Object(cialo))
}

fn naglowek_str(naglowki: &HeaderMap, nazwa: &str) -> Option<String> {
    naglowki.get(nazwa).map(|wartosc| match wartosc.to_str() {
        Ok(s) => s.to_owned(),
        Err(_) => wartosc.as_bytes().iter().map(|&b| b as char).collect(),
    })
}

fn sprawdz_silnik(naglowki: &HeaderMap) -> Option<Response> {
    let stan = naglowek_str(naglowki, "x-jarvo-silnik").unwrap_or_default();
    if system::py_strip(&stan) == "0" {
        return Some(crate::blad(503, "silnik", SILNIK_PL, SILNIK_EN));
    }
    None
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
                    .and_then(jarvo_rdzen::fundament::json::wartosc_cyfry)
                    .is_none()
            {
                return false;
            }
            ostatnia_cyfra = false;
        } else if jarvo_rdzen::fundament::json::wartosc_cyfry(c).is_some() {
            ostatnia_cyfra = true;
            jakakolwiek = true;
        } else {
            return false;
        }
    }
    jakakolwiek && ostatnia_cyfra
}

fn dlugosc_ciala(naglowek: Option<&str>) -> i64 {
    let Some(s) = naglowek else {
        return 0;
    };
    if s.is_empty() {
        return 0;
    }
    match jarvo_rdzen::fundament::json::parsuj::<i128>(s) {
        Some(n) => n.clamp(i64::MIN as i128, i64::MAX as i128) as i64,
        None if poprawny_int(s) => {
            if system::py_strip(s).starts_with('-') {
                i64::MIN
            } else {
                i64::MAX
            }
        }
        None => 0,
    }
}

async fn czytaj_cialo<T>(
    naglowki: &HeaderMap,
    cialo: Body,
    maks: usize,
    waliduj: fn(&Value) -> Result<T, String>,
) -> Result<T, Response> {
    let typ = naglowek_str(naglowki, "content-type").unwrap_or_default();
    let typ = typ.split(';').next().unwrap_or("");
    if system::py_strip(typ).to_lowercase() != "application/json" {
        return Err(crate::blad(415, "zly_typ", ZLY_TYP_PL, ZLY_TYP_EN));
    }
    let dlugosc = naglowek_str(naglowki, "content-length");
    if dlugosc_ciala(dlugosc.as_deref()) > maks as i64 {
        return Err(crate::blad(413, "za_duze", ZA_DUZE_PL, ZA_DUZE_EN));
    }
    let bajty = match to_bytes(cialo, maks).await {
        Ok(b) => b,
        Err(_) => return Err(crate::blad(413, "za_duze", ZA_DUZE_PL, ZA_DUZE_EN)),
    };
    let wartosc: Value = if bajty.is_empty() {
        Value::Object(Map::new())
    } else {
        match parsuj_json(&bajty) {
            Some(v) => v,
            None => return Err(blad_pole("")),
        }
    };
    waliduj(&wartosc).map_err(|pole| blad_pole(&pole))
}

/// JSON jak parser Pydantic (jiter): poza napisami przyjmuje `NaN`, `Infinity` i `-Infinity`;
/// takie wartości zamieniamy na znacznik, który walidatory odrzucają jak złą wartość pola
/// (dodatkowe pola są ignorowane jak w Pydantic).
fn parsuj_json(bajty: &[u8]) -> Option<Value> {
    if let Ok(v) = serde_json::from_slice(bajty) {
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
                || matches!(b[i - 1], b' ' | b'\t' | b'\n' | b'\r' | b'[' | b'{' | b',' | b':');
            let koniec = i + token.len();
            let po_ok = koniec >= b.len()
                || matches!(b[koniec], b' ' | b'\t' | b'\n' | b'\r' | b']' | b'}' | b',' | b':');
            if przed_ok && po_ok {
                out.push_str("{\"__jarvo_niefinit\":true}");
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
            && m.get("__jarvo_niefinit")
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

fn waliduj_tekst_wymagany(
    v: Option<&Value>,
    prefiks: &str,
    nazwa: &str,
    min: usize,
    max: usize,
) -> Result<String, String> {
    match v {
        Some(Value::String(s)) => {
            let dlugosc = s.chars().count();
            if dlugosc < min || dlugosc > max {
                Err(pole_z(prefiks, nazwa))
            } else {
                Ok(s.clone())
            }
        }
        _ => Err(pole_z(prefiks, nazwa)),
    }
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

fn parsuj_int_pydantic(tekst: &str) -> Option<i128> {
    let t = tekst.trim();
    if t.is_empty() {
        return None;
    }
    let b = t.as_bytes();
    let mut i = 0usize;
    let neg = b[0] == b'-';
    if neg || b[0] == b'+' {
        i = 1;
    }
    if i >= b.len() {
        return None;
    }
    let mut wartosc = 0i128;
    let mut overflow = false;
    for &c in &b[i..] {
        if !c.is_ascii_digit() {
            return None;
        }
        if let Some(nowa) = wartosc.checked_mul(10).and_then(|x| x.checked_add(i128::from(c - b'0'))) {
            wartosc = nowa;
        } else {
            overflow = true;
        }
    }
    if overflow {
        Some(if neg { i128::MIN } else { i128::MAX })
    } else {
        Some(if neg { -wartosc } else { wartosc })
    }
}

fn waliduj_int_ograniczony(v: &Value, min: i128, max: i128) -> Option<i64> {
    let wartosc: i128 = match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i128::from(i)
            } else if let Some(u) = n.as_u64() {
                i128::from(u)
            } else {
                let f = n.as_f64()?;
                if !f.is_finite() || f.fract() != 0.0 {
                    return None;
                }
                if f < min as f64 || f > max as f64 {
                    return None;
                }
                f as i128
            }
        }
        Value::String(s) => parsuj_int_pydantic(s)?,
        _ => return None,
    };
    if wartosc < min || wartosc > max {
        None
    } else {
        Some(wartosc as i64)
    }
}

fn parsuj_float_pydantic(tekst: &str) -> Option<f64> {
    let t = tekst.trim();
    if t.is_empty() {
        return None;
    }
    let b = t.as_bytes();
    let znak_ujemny = b.first() == Some(&b'-');
    let i = if matches!(b.first().copied(), Some(b'+' | b'-')) {
        1
    } else {
        0
    };
    let reszta = &t[i..];
    if reszta.eq_ignore_ascii_case("inf") || reszta.eq_ignore_ascii_case("infinity") {
        return Some(if znak_ujemny {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    if reszta.eq_ignore_ascii_case("nan") {
        return Some(f64::NAN);
    }
    let mut cyfry = 0usize;
    let mut kropka = false;
    let mut wykladnik = false;
    let mut j = i;
    while j < b.len() {
        match b[j] {
            b'0'..=b'9' => {
                cyfry += 1;
                j += 1;
            }
            b'.' if !kropka && !wykladnik => {
                kropka = true;
                j += 1;
            }
            b'e' | b'E' if !wykladnik && cyfry > 0 => {
                wykladnik = true;
                j += 1;
                if j < b.len() && matches!(b[j], b'+' | b'-') {
                    j += 1;
                }
                if j >= b.len() || !b[j].is_ascii_digit() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    if cyfry == 0 {
        return None;
    }
    let znak = if i == 1 { &t[..1] } else { "" };
    let (mantysa, wykl) = match reszta.find(['e', 'E']) {
        Some(pos) => (&reszta[..pos], Some(&reszta[pos..])),
        None => (reszta, None),
    };
    let mut normal = String::with_capacity(t.len() + 2);
    normal.push_str(znak);
    if let Some(bez) = mantysa.strip_prefix('.') {
        normal.push_str("0.");
        normal.push_str(bez);
    } else if let Some(bez) = mantysa.strip_suffix('.') {
        normal.push_str(bez);
        normal.push_str(".0");
    } else {
        normal.push_str(mantysa);
    }
    if let Some(w) = wykl {
        normal.push_str(w);
    }
    normal.parse::<f64>().ok()
}

fn waliduj_lista_napisow(
    v: Option<&Value>,
    prefiks: &str,
    nazwa: &str,
    maks: Option<usize>,
) -> Result<Vec<String>, String> {
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    let Value::Array(lista) = v else {
        return Err(pole_z(prefiks, nazwa));
    };
    let mut wynik = Vec::with_capacity(lista.len());
    for (i, x) in lista.iter().enumerate() {
        match x {
            Value::String(s) => wynik.push(s.clone()),
            _ => return Err(pole_z(prefiks, &format!("{nazwa}.{i}"))),
        }
    }
    if let Some(limit) = maks
        && wynik.len() > limit
    {
        return Err(pole_z(prefiks, nazwa));
    }
    Ok(wynik)
}

fn waliduj_obrazy(v: Option<&Value>, prefiks: &str) -> Result<Vec<Obraz>, String> {
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    let Value::Array(lista) = v else {
        return Err(pole_z(prefiks, "obrazy"));
    };
    let mut wynik = Vec::with_capacity(lista.len());
    for (i, item) in lista.iter().enumerate() {
        let prefiks_item = pole_z(prefiks, &format!("obrazy.{i}"));
        if czy_niefinit(item) {
            return Err(prefiks_item);
        }
        let Value::Object(mapa) = item else {
            return Err(prefiks_item);
        };
        let nazwa = match mapa.get("nazwa") {
            None => String::new(),
            Some(Value::String(s)) => {
                if s.chars().count() > 200 {
                    return Err(format!("{prefiks_item}.nazwa"));
                }
                s.clone()
            }
            Some(_) => return Err(format!("{prefiks_item}.nazwa")),
        };
        let dane = match mapa.get("dane") {
            Some(Value::String(s)) => s.clone(),
            _ => return Err(format!("{prefiks_item}.dane")),
        };
        wynik.push(Obraz { nazwa, dane });
    }
    Ok(wynik)
}

fn waliduj_wyslij(v: &Value, prefiks: &str) -> Result<WyslijBody, String> {
    if czy_niefinit(v) {
        return Err(prefiks.to_owned());
    }
    let Some(mapa) = v.as_object() else {
        return Err(prefiks.to_owned());
    };
    let tekst = waliduj_tekst(mapa.get("tekst"), "", prefiks, "tekst", 0, TEKST_MAKS)?;
    let klucz = waliduj_tekst_wymagany(mapa.get("klucz"), prefiks, "klucz", 1, 64)?;
    if !poprawny_klucz(&klucz) {
        return Err(pole_z(prefiks, "klucz"));
    }
    let zalaczniki = waliduj_lista_napisow(
        mapa.get("zalaczniki"),
        prefiks,
        "zalaczniki",
        Some(ZALACZNIKI_MAKS),
    )?;
    let obrazy = waliduj_obrazy(mapa.get("obrazy"), prefiks)?;
    let adresaci = match mapa.get("adresaci") {
        None | Some(Value::Null) => None,
        Some(Value::Array(lista)) => {
            let mut wynik = Vec::with_capacity(lista.len());
            for (i, x) in lista.iter().enumerate() {
                match x {
                    Value::String(s) => wynik.push(s.clone()),
                    _ => return Err(pole_z(prefiks, &format!("adresaci.{i}"))),
                }
            }
            if wynik.len() > 12 {
                return Err(pole_z(prefiks, "adresaci"));
            }
            Some(wynik)
        }
        Some(_) => return Err(pole_z(prefiks, "adresaci")),
    };
    let tryb_kolejki = match mapa.get("tryb_kolejki") {
        None => "czekaj".to_owned(),
        Some(Value::String(s)) if s == "czekaj" || s == "dopisz" => s.clone(),
        Some(_) => return Err(pole_z(prefiks, "tryb_kolejki")),
    };
    let odpowiedz_na = match mapa.get("odpowiedz_na") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return Err(pole_z(prefiks, "odpowiedz_na")),
    };
    Ok(WyslijBody {
        tekst,
        klucz,
        zalaczniki,
        obrazy,
        adresaci,
        tryb_kolejki,
        odpowiedz_na,
    })
}

fn waliduj_model_startu(mapa: &Map<String, Value>, prefiks: &str) -> Result<ModelStartuBody, String> {
    let model = waliduj_tekst_wymagany(mapa.get("model"), prefiks, "model", 1, 200)?;
    let provider = waliduj_tekst(mapa.get("provider"), "", prefiks, "provider", 0, 80)?;
    Ok(ModelStartuBody { model, provider })
}

fn waliduj_nowy_watek(v: &Value) -> Result<NowyWatekBody, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let tytul = waliduj_tekst(mapa.get("tytul"), "", "", "tytul", 0, 120)?;
    let koordynator = waliduj_tekst(mapa.get("koordynator"), "jarvo", "", "koordynator", 0, 64)?;
    let czat = match mapa.get("czat") {
        None => false,
        Some(x) => waliduj_bool(x).ok_or_else(|| "czat".to_owned())?,
    };
    let model = match mapa.get("model") {
        None | Some(Value::Null) => None,
        Some(v @ Value::Object(_)) => {
            if czy_niefinit(v) {
                return Err("model".to_owned());
            }
            let Value::Object(mm) = v else {
                return Err("model".to_owned());
            };
            Some(waliduj_model_startu(mm, "model")?)
        }
        Some(_) => return Err("model".to_owned()),
    };
    let wiadomosc = match mapa.get("wiadomosc") {
        None | Some(Value::Null) => None,
        Some(v @ Value::Object(_)) => {
            if czy_niefinit(v) {
                return Err("wiadomosc".to_owned());
            }
            Some(waliduj_wyslij(v, "wiadomosc")?)
        }
        Some(_) => return Err("wiadomosc".to_owned()),
    };
    Ok(NowyWatekBody {
        tytul,
        koordynator,
        czat,
        model,
        wiadomosc,
    })
}

fn waliduj_wyslij_body(v: &Value) -> Result<WyslijBody, String> {
    if !v.is_object() || czy_niefinit(v) {
        return Err(String::new());
    }
    waliduj_wyslij(v, "")
}

fn waliduj_zmiane_watku(v: &Value) -> Result<ZmianaWatkuBody, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let tytul = match mapa.get("tytul") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let dlugosc = s.chars().count();
            if !(1..=120).contains(&dlugosc) {
                return Err("tytul".to_owned());
            }
            Some(s.clone())
        }
        Some(_) => return Err("tytul".to_owned()),
    };
    let przypiety = match mapa.get("przypiety") {
        None | Some(Value::Null) => None,
        Some(x) => Some(waliduj_bool(x).ok_or_else(|| "przypiety".to_owned())?),
    };
    let archiwum = match mapa.get("archiwum") {
        None | Some(Value::Null) => None,
        Some(x) => Some(waliduj_bool(x).ok_or_else(|| "archiwum".to_owned())?),
    };
    let praca = match mapa.get("praca") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s == "zatrzymaj" || s == "zostaw" => Some(s.clone()),
        Some(_) => return Err("praca".to_owned()),
    };
    Ok(ZmianaWatkuBody {
        tytul,
        przypiety,
        archiwum,
        praca,
    })
}

fn waliduj_zmiane_rozmowcy(v: &Value) -> Result<ZmianaRozmowcyBody, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let kolejnosc = match mapa.get("kolejnosc") {
        None | Some(Value::Null) => None,
        Some(x) => Some(
            waliduj_int_ograniczony(x, 0, 999).ok_or_else(|| "kolejnosc".to_owned())?,
        ),
    };
    Ok(ZmianaRozmowcyBody { kolejnosc })
}

fn waliduj_przeczytane(v: &Value) -> Result<PrzeczytaneBody, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let Some(wartosc) = mapa.get("do_at") else {
        return Err("do_at".to_owned());
    };
    let do_at = match wartosc {
        Value::Number(n) => n.as_f64().filter(|f| f.is_finite() && *f >= 0.0),
        Value::String(s) => parsuj_float_pydantic(s).filter(|f| f.is_finite() && *f >= 0.0),
        _ => None,
    };
    let Some(do_at) = do_at else {
        return Err("do_at".to_owned());
    };
    Ok(PrzeczytaneBody { do_at })
}

fn poprawny_watek(s: &str) -> bool {
    let Some(ogon) = s.strip_prefix("w_") else {
        return false;
    };
    ogon.len() == 21
        && ogon
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn poprawny_wpis(s: &str) -> bool {
    let Some(ogon) = s.strip_prefix("e_") else {
        return false;
    };
    ogon.len() == 21
        && ogon
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn poprawny_klucz(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len())
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

fn poprawny_rozmowca(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 3 || b.len() > 66 || !matches!(b[0], b'f' | b's') || b[1] != b':' {
        return false;
    }
    b[2].is_ascii_alphanumeric()
        && b[3..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

fn segment_sciezki(sciezka: &str, od_konca: usize) -> String {
    let raw = sciezka
        .rsplit('/')
        .filter(|s| !s.is_empty())
        .nth(od_konca)
        .unwrap_or("");
    percent_decode_str(raw).decode_utf8_lossy().into_owned()
}

fn domyslny_404_po_slaszu(segment: &str) -> Option<Response> {
    if segment.contains('/') {
        Some(domyslny_404())
    } else {
        None
    }
}

fn tempo_klucz(naglowki: &HeaderMap, rodzaj: &str) -> String {
    let cookie = naglowek_str(naglowki, "cookie").unwrap_or_default();
    let mut skrot = Sha256::new();
    skrot.update(cookie.as_bytes());
    let wynik = skrot.finalize();
    let mut hex = String::with_capacity(16);
    for &b in wynik.iter().take(8) {
        let _ = write!(&mut hex, "{b:02x}");
    }
    format!("{rodzaj}:{hex}")
}

fn rezerwuj_tempo(
    tempo: &Arc<Mutex<TempoStan>>,
    naglowki: &HeaderMap,
    rodzaj: &str,
) -> Result<TempoGuard, Response> {
    let granice = if rodzaj == "watek" {
        TEMPO_WATKOW
    } else {
        TEMPO_WIADOMIEN
    };
    let klucz = tempo_klucz(naglowki, rodzaj);
    let teraz = Instant::now();
    let mut g = tempo.lock().unwrap_or_else(|e| e.into_inner());
    {
        let okno = g.okna.entry(klucz.clone()).or_default();
        while let Some(front) = okno.front() {
            if teraz.duration_since(*front).as_secs_f64() > granice.1 {
                okno.pop_front();
            } else {
                break;
            }
        }
    }
    if g.okna.len() > 1000 {
        let do_usuniecia: Vec<String> = g
            .okna
            .iter()
            .filter(|(_, v)| {
                v.is_empty()
                    || v.back().is_some_and(|ostatni| {
                        teraz.duration_since(*ostatni).as_secs_f64() > TEMPO_WATKOW.1
                    })
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in do_usuniecia {
            g.okna.remove(&k);
        }
    }
    let okno = g.okna.entry(klucz.clone()).or_default();
    if okno.len() >= granice.0 {
        let pierwszy = okno.front().copied().unwrap_or(teraz);
        let pozostalo = (granice.1 - teraz.duration_since(pierwszy).as_secs_f64()).max(0.0);
        let za = (pozostalo as i64 + 1).max(1);
        let (pl, en) = if rodzaj == "watek" {
            (ZA_SZYBKO_WATEK_PL, ZA_SZYBKO_WATEK_EN)
        } else {
            (ZA_SZYBKO_WIAD_PL, ZA_SZYBKO_WIAD_EN)
        };
        return Err(blad_dane(
            429,
            "za_szybko",
            pl,
            en,
            &[("ponow_za_s", Value::from(za))],
        ));
    }
    okno.push_back(teraz);
    Ok(TempoGuard {
        tempo: tempo.clone(),
        rez: Some(TempoRez { klucz, czas: teraz }),
    })
}

fn fleet_file(home: &Path) -> PathBuf {
    home.join("plugins")
        .join("jarvo-hq")
        .join("dashboard")
        .join("fleet.json")
}

fn tryb_e2e() -> bool {
    hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref())
}

fn baza_stanu(stan: &Stan) -> Result<Rozmowy<BazaSqlite>, BladSqlite> {
    crate::rozmowy::baza(stan.home.as_path())
}

fn agenci_z(stan: &Stan) -> Agenci {
    let agenci_json = stan.jarvo_dir.join("state").join("agenci.json");
    Agenci::nowy(fleet_file(stan.home.as_path()), agenci_json)
}

fn nazwy_agentow(stan: &Stan) -> HashMap<String, String> {
    let tryb = tryb_e2e();
    let mut agenci = agenci_z(stan);
    match agenci.nazwy_wyswietlane(tryb) {
        Ok(mapa) => mapa
            .into_iter()
            .map(|(k, v)| {
                let tekst = match v {
                    Value::String(s) => s,
                    inne => tekst_pythona(&inne),
                };
                (k, tekst)
            })
            .collect(),
        Err(_) => HashMap::new(),
    }
}

fn moze_koordynowac(stan: &Stan, koord: &str) -> Result<bool, BladAkcji> {
    if koord == "jarvo" {
        return Ok(true);
    }
    let tryb = tryb_e2e();
    let mut agenci = agenci_z(stan);
    match agenci.agent(&Value::String(koord.to_owned()), tryb) {
        Ok(Some(a)) => Ok(a.get("test").is_some_and(prawdziwa) && tryb),
        Ok(None) => Ok(false),
        Err(_) => Err(BladAkcji::Http(blad_wewnetrzny())),
    }
}

fn wartosc_jako_napis(v: &Value) -> String {
    if prawdziwa(v) {
        tekst_pythona(v)
    } else {
        String::new()
    }
}

fn mapa_aliasow_agentow(lista: &[Value]) -> HashMap<String, String> {
    let mut pary: Vec<(Vec<String>, String)> = Vec::new();
    for a in lista {
        let Some(m) = a.as_object() else {
            continue;
        };
        let nazwa = m.get("name").map(wartosc_jako_napis).unwrap_or_default();
        let aliasy_raw: Vec<String> = match m.get("aliasy") {
            Some(Value::Array(arr)) if !arr.is_empty() => {
                arr.iter().map(wartosc_jako_napis).collect()
            }
            _ => vec![
                m.get("handle").map(wartosc_jako_napis).unwrap_or_default(),
                m.get("name").map(wartosc_jako_napis).unwrap_or_default(),
            ],
        };
        pary.push((aliasy_raw, nazwa));
    }
    hq_wzmianki::mapa_aliasow(&pary).into_iter().collect()
}

fn czy_komenda(tekst: &str) -> bool {
    KOMENDA_RE.is_match(system::py_strip(tekst))
}

fn znaki_sterujace(tekst: &str) -> bool {
    STERUJACE.is_match(tekst)
}

fn poufny_krok(tekst: &str) -> bool {
    for fragment in [
        ".secrets/",
        ".config/gh/",
        "deploy3/",
        ".vnc/",
        ".agy-konta/",
        ".local/share/keyrings/",
        ".gnupg/",
    ] {
        if tekst.contains(fragment) {
            return true;
        }
    }
    if PROC_ENVIRON.is_match(tekst) {
        return true;
    }
    if tekst.contains(".ssh/") {
        let mut od = 0usize;
        while let Some(pos) = tekst[od..].find(".ssh/") {
            let po = &tekst[od + pos + 5..];
            let wykluczony_config = po.starts_with("config") && granica_slowa(po, 6);
            let wykluczony_pub = segment_pub(po);
            if !wykluczony_config && !wykluczony_pub {
                return true;
            }
            od += pos + 5;
        }
    }
    let baza = tekst.rsplit('/').next().unwrap_or(tekst);
    POUFNY_BAZA.is_match(baza) || POUFNY_SLASH.is_match(baza)
}

fn znak_slowa(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn granica_slowa(tekst: &str, koniec_bajtow: usize) -> bool {
    let cel = tekst[..koniec_bajtow.min(tekst.len())].chars().count();
    let mut znaki = tekst.chars();
    let mut poprzedni = false;
    for _ in 0..cel {
        let Some(c) = znaki.next() else {
            return false;
        };
        poprzedni = znak_slowa(c);
    }
    match znaki.next() {
        None => poprzedni,
        Some(c) => poprzedni != znak_slowa(c),
    }
}

fn segment_pub(po: &str) -> bool {
    let segment = po.split('/').next().unwrap_or(po);
    if segment.is_empty()
        || !segment
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '-')
    {
        return false;
    }
    for (i, _) in segment.match_indices(".pub") {
        if i == 0 {
            continue;
        }
        let koniec = i + 4;
        let poprzedni = segment[..i].chars().last().is_some_and(znak_slowa);
        let nastepny = segment[koniec..].chars().next();
        let granica = match nastepny {
            None => poprzedni,
            Some(c) => poprzedni != znak_slowa(c),
        };
        if granica {
            return true;
        }
    }
    false
}

fn as_posix(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn path_stem(nazwa: &str) -> String {
    let pb = system::pathlib(OsStr::new(nazwa));
    let nazwa_pliku = jarvo_rdzen::fundament::sciezka::nazwa_path(&pb);
    let znaki: Vec<char> = nazwa_pliku.chars().collect();
    let mut dlugosc = znaki.len();
    if let Some(kropka) = znaki.iter().rposition(|&c| c == '.')
        && kropka > 0
        && kropka + 1 < znaki.len()
    {
        dlugosc = kropka;
    }
    znaki.into_iter().take(dlugosc).collect()
}

fn sprawdz_obraz(dane: &[u8]) -> Option<&'static str> {
    let d = &dane[..dane.len().min(16)];
    if d.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if d.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if d.len() >= 12 && &d[..4] == b"RIFF" && &d[8..12] == b"WEBP" {
        Some("image/webp")
    } else if d.len() >= 6 && (&d[..6] == b"GIF87a" || &d[..6] == b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

fn rozszerzenie_obrazu(mime: &str) -> &'static str {
    match mime {
        "image/png" => ".png",
        "image/jpeg" => ".jpg",
        "image/webp" => ".webp",
        _ => ".gif",
    }
}

fn obrazy_z(body: &WyslijBody) -> Result<Vec<(String, Vec<u8>, &'static str)>, Response> {
    if body.obrazy.len() > OBRAZY_MAKS {
        return Err(blad_dane(
            422,
            "za_duzo_obrazow",
            ZA_DUZO_OBRAZOW_PL,
            ZA_DUZO_OBRAZOW_EN,
            &[],
        ));
    }
    let suma: usize = body.obrazy.iter().map(|o| o.dane.chars().count()).sum();
    if suma > OBRAZY_BAJTY {
        return Err(blad_dane(413, "za_duze", ZA_DUZE_OBRAZY_PL, ZA_DUZE_OBRAZY_EN, &[]));
    }
    let mut out = Vec::with_capacity(body.obrazy.len());
    for o in &body.obrazy {
        let (naglowek, b64) = match o.dane.split_once(',') {
            Some((a, b)) => (a, b),
            None => (o.dane.as_str(), ""),
        };
        if !naglowek.starts_with("data:") || !naglowek.ends_with(";base64") || b64.is_empty() {
            return Err(blad_dane(422, "zly_obraz", ZLY_OBRAZ_URL_PL, ZLY_OBRAZ_URL_EN, &[]));
        }
        let dane = match B64.decode(b64) {
            Ok(d) => d,
            Err(_) => {
                return Err(blad_dane(
                    422,
                    "zly_obraz",
                    ZLY_OBRAZ_USZKODZONY_PL,
                    ZLY_OBRAZ_USZKODZONY_EN,
                    &[],
                ));
            }
        };
        let Some(mime) = sprawdz_obraz(&dane) else {
            return Err(blad_dane(415, "zly_obraz", ZLY_OBRAZ_TYP_PL, ZLY_OBRAZ_TYP_EN, &[]));
        };
        out.push((o.nazwa.clone(), dane, mime));
    }
    Ok(out)
}

fn usun_obrazy(obrazy: &[Map<String, Value>]) {
    for o in obrazy {
        if let Some(Value::String(path)) = o.get("path") {
            let _ = fs::remove_file(path);
        }
    }
}

fn zapisz_obrazy(
    obrazy: &[(String, Vec<u8>, &'static str)],
    jarvo_dir: &Path,
) -> Result<Vec<Map<String, Value>>, BladAkcji> {
    let inbox = jarvo_dir.join("inbox");
    let teraz = czas_systemowy();
    let dzien = data_lokalna(teraz);
    let mut out: Vec<Map<String, Value>> = Vec::with_capacity(obrazy.len());
    let wynik = (|| -> Result<(), BladAkcji> {
        for (nazwa, dane, mime) in obrazy {
            let surowa_nazwa = if nazwa.is_empty() { "obraz" } else { nazwa.as_str() };
            let mut rdzen = path_stem(surowa_nazwa);
            if rdzen.is_empty() {
                rdzen = "obraz".to_owned();
            }
            rdzen = rdzen.chars().take(80).collect();
            let nazwa_pliku = format!("{rdzen}{}", rozszerzenie_obrazu(mime));
            let mut zapisana: Option<PathBuf> = None;
            for _ in 0..100 {
                let cel = hq_hq_core::upload_target(&inbox, &nazwa_pliku, &dzien);
                if let Some(rodzic) = cel.parent()
                    && fs::create_dir_all(rodzic).is_err()
                {
                    return Err(blad_dane(507, "dysk", DYSK_PL, DYSK_EN, &[]));
                }
                if fs::symlink_metadata(&cel).is_ok() {
                    continue;
                }
                let mut opcje = fs::OpenOptions::new();
                opcje.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    opcje.mode(0o600);
                }
                match opcje.open(&cel) {
                    Ok(mut plik) => {
                        if plik.write_all(dane).is_err() {
                            let _ = fs::remove_file(&cel);
                            return Err(blad_dane(507, "dysk", DYSK_PL, DYSK_EN, &[]));
                        }
                        zapisana = Some(cel);
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(_) => return Err(blad_dane(507, "dysk", DYSK_PL, DYSK_EN, &[])),
                }
            }
            let Some(cel) = zapisana else {
                return Err(blad_dane(409, "zajete", ZAJETE_PL, ZAJETE_EN, &[]));
            };
            let mut wpis = Map::new();
            wpis.insert("path".to_owned(), Value::String(as_posix(&cel)));
            wpis.insert(
                "name".to_owned(),
                Value::String(
                    cel.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                ),
            );
            wpis.insert("size".to_owned(), Value::from(dane.len() as u64));
            wpis.insert("mime".to_owned(), Value::String((*mime).to_owned()));
            out.push(wpis);
        }
        Ok(())
    })();
    if let Err(blad) = wynik {
        usun_obrazy(&out);
        return Err(blad);
    }
    Ok(out)
}

fn zalacznik_z(
    raw: &str,
    jarvo_dir: &Path,
    korzen: &Path,
) -> Result<Map<String, Value>, Response> {
    let zla = || {
        blad_dane(
            422,
            "zla_sciezka",
            ZLA_SCIEZKA_PL,
            ZLA_SCIEZKA_EN,
            &[(
                "sciezka",
                Value::String(raw.chars().take(200).collect()),
            )],
        )
    };
    if znaki_sterujace(raw) {
        return Err(zla());
    }
    let mut na_dysk = |tekst: &str| -> Result<PathBuf, RdzBlad> {
        Ok(PathBuf::from(hq_sciezki::na_dysk(
            OsStr::new(tekst),
            korzen.as_os_str(),
        )))
    };
    let mut allowed = || -> Result<Vec<PathBuf>, RdzBlad> { hq_hq_core::allowed(jarvo_dir) };
    let mut poufny = |p: &str| -> Result<bool, RdzBlad> { Ok(poufny_krok(p)) };
    let sciezka = hq_hq_core::safe_path(raw, &mut na_dysk, &mut allowed, &mut poufny)
        .ok()
        .flatten();
    let Some(sciezka) = sciezka else {
        return Err(zla());
    };
    let entry = match hq_hq_core::file_entry(&sciezka, None) {
        Ok(v) => v,
        Err(_) => return Err(zla()),
    };
    let Value::Object(mapa) = entry else {
        return Err(zla());
    };
    let sciezka_tekst = mapa
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if znaki_sterujace(&sciezka_tekst) {
        return Err(zla());
    }
    let mut out = Map::new();
    for klucz in ["path", "name", "size", "kind"] {
        out.insert(
            klucz.to_owned(),
            mapa.get(klucz).cloned().unwrap_or(Value::Null),
        );
    }
    Ok(out)
}

fn zalaczniki_z(
    body: &WyslijBody,
    jarvo_dir: &Path,
    korzen: &Path,
) -> Result<Vec<Map<String, Value>>, Response> {
    let mut out = Vec::with_capacity(body.zalaczniki.len());
    for raw in &body.zalaczniki {
        out.push(zalacznik_z(raw, jarvo_dir, korzen)?);
    }
    Ok(out)
}

fn nazwa_kontekstu(agent: &str, nazwy: &HashMap<String, String>) -> String {
    if let Some(wartosc) = nazwy.get(agent) {
        return hq_kontekst::neutralizuj(&hq_kontekst::jedna_linia(wartosc));
    }
    let krotka = agent.strip_prefix("jarvo-").unwrap_or(agent);
    let mut znaki = krotka.chars();
    let mut wynik = String::new();
    if let Some(c) = znaki.next() {
        wynik.extend(c.to_uppercase());
    }
    wynik.push_str(znaki.as_str());
    hq_kontekst::neutralizuj(&hq_kontekst::jedna_linia(&wynik))
}

fn prosba_wlasciciela(
    tresc: &str,
    inni: &[String],
    nazwy: &HashMap<String, String>,
) -> String {
    let mut tekst = tresc.to_owned();
    let lista: Vec<String> = inni
        .iter()
        .map(|a| nazwa_kontekstu(a, nazwy))
        .collect();
    if !lista.is_empty() {
        tekst.push_str(&format!(
            "\n\n(Ta sama wiadomość poszła też do: {}. Zrób swoją część.)",
            lista.join(", ")
        ));
    }
    tekst
}

fn adresaci_z(
    stan: &Stan,
    body: &WyslijBody,
    koordynator: &str,
) -> Result<(Vec<String>, String, Vec<String>, bool), BladAkcji> {
    let tryb = tryb_e2e();
    let mut agenci = agenci_z(stan);
    let lista = match agenci.lista(tryb) {
        Ok(v) => v,
        Err(_) => return Err(BladAkcji::Http(blad_wewnetrzny())),
    };
    let aliasy = mapa_aliasow_agentow(&lista);
    let nazwy = nazwy_agentow(stan);
    let wynik = hq_wzmianki::parsuj(&body.tekst, &aliasy, koordynator, Some(&nazwy));
    let mut ostrzezenia = wynik.ostrzezenia.clone();
    let mut adresaci = wynik.adresaci.clone();
    if let Some(wybrani) = body.adresaci.as_ref() {
        let znane: HashSet<String> = lista
            .iter()
            .filter_map(|a| a.as_object())
            .filter_map(|m| m.get("name").map(wartosc_jako_napis))
            .collect();
        let nieznani: Vec<String> = wybrani
            .iter()
            .filter(|a| !znane.contains(*a))
            .cloned()
            .collect();
        if !nieznani.is_empty() || wybrani.is_empty() {
            let lista_nieznanych: Vec<Value> = nieznani
                .iter()
                .take(5)
                .map(|a| Value::String(a.clone()))
                .collect();
            return Err(BladAkcji::Http(blad_dane(
                422,
                "nieznany_agent",
                NIEZNANY_AGENT_PL,
                NIEZNANY_AGENT_EN,
                &[("agenci", Value::Array(lista_nieznanych))],
            )));
        }
        let mut dedup: Vec<String> = Vec::new();
        for a in wybrani {
            if !dedup.contains(a) {
                dedup.push(a.clone());
            }
        }
        adresaci = dedup;
    }
    let agent_koord = match agenci.agent(&Value::String(koordynator.to_owned()), tryb) {
        Ok(a) => a,
        Err(_) => return Err(BladAkcji::Http(blad_wewnetrzny())),
    };
    if agent_koord.is_none() && adresaci.iter().any(|a| a.as_str() == koordynator) {
        return Err(BladAkcji::Http(crate::blad(
            409,
            "nieznany_agent",
            AGENT_NIEDOSTEPNY_PL,
            AGENT_NIEDOSTEPNY_EN,
        )));
    }
    let wskazani = wynik.wiodace || body.adresaci.is_some();
    Ok((adresaci, wynik.tresc, ostrzezenia, wskazani))
}

fn przygotuj_wysylke(
    stan: &Stan,
    body: &WyslijBody,
    koordynator: &str,
    adresat: Option<&str>,
    czat: bool,
) -> Result<Przygotowana, BladAkcji> {
    let obrazy = match obrazy_z(body) {
        Ok(v) => v,
        Err(r) => return Err(BladAkcji::Http(r)),
    };
    let zalaczniki = match zalaczniki_z(body, stan.jarvo_dir.as_path(), stan.home.as_path()) {
        Ok(v) => v,
        Err(r) => return Err(BladAkcji::Http(r)),
    };
    let (adresaci, tresc, ostrzezenia, wskazani) = if let Some(adresat) = adresat
        && !adresat.is_empty()
    {
        (
            vec![adresat.to_owned()],
            system::py_strip(&body.tekst).to_owned(),
            Vec::new(),
            false,
        )
    } else {
        match adresaci_z(stan, body, koordynator) {
            Ok(v) => v,
            Err(e) => return Err(e),
        }
    };
    if czy_komenda(&body.tekst) || czy_komenda(&tresc) {
        return Err(BladAkcji::Http(crate::blad(
            409, "komenda", KOMENDA_PL, KOMENDA_EN,
        )));
    }
    if tresc.is_empty() && obrazy.is_empty() && zalaczniki.is_empty() {
        return Err(BladAkcji::Http(crate::blad(
            409,
            "pusta_tresc",
            PUSTA_TRESC_PL,
            PUSTA_TRESC_EN,
        )));
    }
    let ostrzezenia = ostrzezenia
        .into_iter()
        .filter(|o| o.as_str() != "pusta_tresc")
        .collect();
    Ok(Przygotowana {
        obrazy,
        zalaczniki,
        adresaci,
        tresc,
        ostrzezenia,
        czat: czat && adresat.filter(|a| !a.is_empty()).is_none() && !wskazani,
        odcisk: None,
    })
}

fn wartosc_wyslij(b: &WyslijBody) -> Value {
    let mut m = Map::new();
    m.insert("tekst".to_owned(), Value::String(b.tekst.clone()));
    m.insert("klucz".to_owned(), Value::String(b.klucz.clone()));
    m.insert(
        "zalaczniki".to_owned(),
        Value::Array(b.zalaczniki.iter().cloned().map(Value::String).collect()),
    );
    m.insert(
        "obrazy".to_owned(),
        Value::Array(
            b.obrazy
                .iter()
                .map(|o| {
                    let mut om = Map::new();
                    om.insert("nazwa".to_owned(), Value::String(o.nazwa.clone()));
                    om.insert("dane".to_owned(), Value::String(o.dane.clone()));
                    Value::Object(om)
                })
                .collect(),
        ),
    );
    m.insert(
        "adresaci".to_owned(),
        match &b.adresaci {
            None => Value::Null,
            Some(v) => Value::Array(v.iter().cloned().map(Value::String).collect()),
        },
    );
    m.insert(
        "tryb_kolejki".to_owned(),
        Value::String(b.tryb_kolejki.clone()),
    );
    m.insert(
        "odpowiedz_na".to_owned(),
        match &b.odpowiedz_na {
            None => Value::Null,
            Some(s) => Value::String(s.clone()),
        },
    );
    Value::Object(m)
}

fn wartosc_nowego(b: &NowyWatekBody) -> Value {
    let mut m = Map::new();
    m.insert("tytul".to_owned(), Value::String(b.tytul.clone()));
    m.insert(
        "koordynator".to_owned(),
        Value::String(b.koordynator.clone()),
    );
    m.insert("czat".to_owned(), Value::Bool(b.czat));
    m.insert(
        "model".to_owned(),
        match &b.model {
            None => Value::Null,
            Some(ms) => {
                let mut mm = Map::new();
                mm.insert("model".to_owned(), Value::String(ms.model.clone()));
                mm.insert("provider".to_owned(), Value::String(ms.provider.clone()));
                Value::Object(mm)
            }
        },
    );
    m.insert(
        "wiadomosc".to_owned(),
        match &b.wiadomosc {
            None => Value::Null,
            Some(w) => wartosc_wyslij(w),
        },
    );
    Value::Object(m)
}

fn sha256_hex(dane: &[u8]) -> String {
    let mut skrot = Sha256::new();
    skrot.update(dane);
    let wynik = skrot.finalize();
    let mut hex = String::with_capacity(wynik.len() * 2);
    for &b in wynik.iter() {
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn odcisk_wyslij(b: &WyslijBody) -> String {
    let tekst = hq_rozmowy::json_wartosc(&wartosc_wyslij(b)).unwrap_or_default();
    sha256_hex(tekst.as_bytes())
}

fn odcisk_nowego(b: &NowyWatekBody) -> String {
    let tekst = hq_rozmowy::json_wartosc(&wartosc_nowego(b)).unwrap_or_default();
    sha256_hex(tekst.as_bytes())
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
    let z_systemu = matches!(p.get("zrodlo"), Some(Value::String(s)) if s.as_str() == "system");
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
        .filter(|v| prawdziwa(*v))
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

fn watek_pelny(
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    w: &Map<String, Value>,
) -> Result<Map<String, Value>, BladSqlite> {
    let wid = w
        .get("id")
        .map(wartosc_jako_napis)
        .unwrap_or_default();
    let mut out = watek_krotki(w);
    out.insert(
        "utworzony_at".to_owned(),
        w.get("utworzony_at").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "tytul_zrodlo".to_owned(),
        w.get("tytul_zrodlo").cloned().unwrap_or(Value::Null),
    );
    let czlonkowie = db.czlonkowie(baza, &wid, Some("rozmowa"))?;
    let pelni: Vec<Value> = czlonkowie
        .iter()
        .map(|c| {
            let mut m = Map::new();
            for k in ["agent", "sesja_id", "sesja_tip", "widzial_at"] {
                m.insert(k.to_owned(), c.get(k).cloned().unwrap_or(Value::Null));
            }
            Value::Object(m)
        })
        .collect();
    out.insert("czlonkowie_pelni".to_owned(), Value::Array(pelni));
    let aktywne = db.przebiegi_watku(baza, &wid, true)?;
    let aktywne_val: Vec<Value> = aktywne
        .iter()
        .filter(|p| p.get("zrodlo").and_then(Value::as_str) != Some("nadzor"))
        .map(|p| Value::Object(widok_przebiegu(p)))
        .collect();
    out.insert("przebiegi_aktywne".to_owned(), Value::Array(aktywne_val));
    let do_ponowienia = db.przebiegi_do_ponowienia(baza, &wid, 5)?;
    let ponowienia_val: Vec<Value> = do_ponowienia
        .iter()
        .map(|p| Value::Object(widok_przebiegu(p)))
        .collect();
    out.insert(
        "przebiegi_do_ponowienia".to_owned(),
        Value::Array(ponowienia_val),
    );
    let karty = db.karty_watku(baza, &wid)?;
    out.insert(
        "karty".to_owned(),
        Value::Array(karty.into_iter().map(Value::Object).collect()),
    );
    Ok(out)
}

fn sprawdz_watek(w: Option<Map<String, Value>>, kosz: bool) -> Result<Map<String, Value>, BladAkcji> {
    let Some(w) = w else {
        return Err(BladAkcji::Http(crate::blad(
            404,
            "brak",
            BRAK_ROZMOWY_PL,
            BRAK_ROZMOWY_EN,
        )));
    };
    if !kosz && w.get("usuniety_at").is_some_and(prawdziwa) {
        return Err(BladAkcji::Http(crate::blad(
            409,
            "w_koszu",
            W_KOSZU_PL,
            W_KOSZU_EN,
        )));
    }
    Ok(w)
}

fn watek_lub_404(
    db: &Rozmowy<BazaSqlite>,
    wid: &str,
    kosz: bool,
) -> Result<Map<String, Value>, BladAkcji> {
    if !poprawny_watek(wid) {
        return Err(BladAkcji::Http(crate::blad(
            404,
            "brak",
            BRAK_ROZMOWY_PL,
            BRAK_ROZMOWY_EN,
        )));
    }
    let w = db.watek(db.polaczenie(), wid)?;
    sprawdz_watek(w, kosz)
}

fn powtorka(
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    wid: &str,
    klucz: Option<&str>,
) -> Result<Option<Map<String, Value>>, BladSqlite> {
    let Some(klucz) = klucz else {
        return Ok(None);
    };
    if klucz.is_empty() {
        return Ok(None);
    }
    let Some(jest) = db.wpis_po_kluczu_baza(baza, wid, klucz)? else {
        return Ok(None);
    };
    let przebiegi = db.przebiegi_watku(baza, wid, false)?;
    let id_wpisu = jest.get("id").cloned().unwrap_or(Value::Null);
    let widoki: Vec<Value> = przebiegi
        .iter()
        .filter(|p| p.get("wpis_id") == Some(&id_wpisu))
        .map(|p| Value::Object(widok_przebiegu(p)))
        .collect();
    let mut out = Map::new();
    out.insert("wpis".to_owned(), Value::Object(jest));
    out.insert("przebiegi".to_owned(), Value::Array(widoki));
    out.insert("ostrzezenia".to_owned(), Value::Array(Vec::new()));
    Ok(Some(out))
}

fn powtorka_watku(
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    klucz: &str,
) -> Result<Option<Map<String, Value>>, BladSqlite> {
    let Some(w) = db.watek_po_kluczu(baza, klucz)? else {
        return Ok(None);
    };
    let wid = w.get("id").map(wartosc_jako_napis).unwrap_or_default();
    let mut out = Map::new();
    out.insert(
        "watek".to_owned(),
        Value::Object(watek_pelny(db, baza, &w)?),
    );
    if let Some(pow) = powtorka(db, baza, &wid, Some(klucz))? {
        for (k, v) in pow {
            out.insert(k, v);
        }
    }
    Ok(Some(out))
}

fn sprawdz_powtorke(wynik: &Map<String, Value>, tekst: &str, podpis: &str) -> Result<(), Response> {
    let Some(wpis) = wynik.get("wpis").and_then(Value::as_object) else {
        return Err(blad_wewnetrzny());
    };
    let stary = wpis
        .get("dane")
        .and_then(Value::as_object)
        .and_then(|m| m.get("odcisk_wysylki"))
        .filter(|v| prawdziwa(*v));
    let zgodny = match stary {
        Some(Value::String(s)) => s.as_str() == podpis,
        Some(_) => false,
        None => wpis.get("tekst").and_then(Value::as_str) == Some(tekst),
    };
    if !zgodny {
        return Err(crate::blad(
            409,
            "klucz_zajety",
            KLUCZ_ZAJETY_POWTORKA_PL,
            KLUCZ_ZAJETY_POWTORKA_EN,
        ));
    }
    Ok(())
}

fn status_watku(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    wid: &str,
) -> Result<(), BladSqlite> {
    let Some(w) = db.watek(db.polaczenie(), wid)? else {
        return Ok(());
    };
    let aktywne = db.przebiegi_watku(db.polaczenie(), wid, true)?;
    let aktywne: Vec<_> = aktywne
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
        let nowy = db.zmien(k, wid, pola)?;
        if let Some(nowy) = nowy {
            let mut dane = Map::new();
            dane.insert("watek".to_owned(), Value::Object(watek_krotki(&nowy)));
            hub.nadaj("watek.zmiana", Value::Object(dane), None);
        }
    }
    Ok(())
}

fn przejscie_dozwolone(stary: &str, nowy: &str) -> bool {
    if hq_rozmowy::STANY_KONCOWE.contains(&nowy) && stary != "kolejka" {
        return true;
    }
    match stary {
        "kolejka" => matches!(nowy, "kolejka" | "wysylanie" | "dopisany" | "anulowane" | "blad"),
        "wysylanie" => matches!(nowy, "wysylanie" | "kolejka" | "przyjety" | "pracuje" | "zatrzymywanie"),
        "przyjety" => {
            matches!(nowy, "przyjety" | "pracuje" | "czeka_na_ture" | "czeka_na_zgode" | "zatrzymywanie")
        }
        "pracuje" => matches!(nowy, "pracuje" | "przyjety" | "czeka_na_zgode" | "zatrzymywanie"),
        "czeka_na_ture" => {
            matches!(nowy, "czeka_na_ture" | "pracuje" | "czeka_na_zgode" | "zatrzymywanie")
        }
        "czeka_na_zgode" => matches!(nowy, "czeka_na_zgode" | "pracuje" | "zatrzymywanie"),
        "zatrzymywanie" => nowy == "zatrzymywanie",
        "dopisany" => matches!(
            nowy,
            "dopisany" | "kolejka" | "wlaczony" | "anulowane" | "przyjety" | "pracuje"
        ),
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn przejdz(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    p: &Map<String, Value>,
    stan: &str,
    powod: Option<&str>,
    pola_dod: Map<String, Value>,
) -> Result<Map<String, Value>, BladSqlite> {
    let pid = p.get("id").map(wartosc_jako_napis).unwrap_or_default();
    let Some(biezacy) = db.przebieg_baza(db.polaczenie(), &pid)? else {
        return Ok(p.clone());
    };
    let stary = biezacy
        .get("stan")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if hq_rozmowy::STANY_KONCOWE.contains(&stary.as_str()) || !przejscie_dozwolone(&stary, stan) {
        return Ok(biezacy);
    }
    let powod_stary = biezacy
        .get("powod")
        .and_then(Value::as_str)
        .unwrap_or("");
    let wstrzymany = powod_stary == "wstrzymane" || powod_stary == "misja";
    if stary == "kolejka"
        && wstrzymany
        && (stan == "wysylanie"
            || (stan == "kolejka"
                && !matches!(powod, Some("wstrzymane") | Some("misja"))))
    {
        return Ok(biezacy);
    }
    let mut zm = pola_dod;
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
        zm.insert("zakonczony_at".to_owned(), Value::from(czas_systemowy()));
    }
    let Some(nowy) = db.zmien_przebieg(k, &pid, zm)? else {
        return Ok(biezacy);
    };
    let wid = nowy
        .get("watek_id")
        .map(wartosc_jako_napis)
        .unwrap_or_default();
    let mut dane_stanu = Map::new();
    dane_stanu.insert(
        "przebieg".to_owned(),
        Value::Object(widok_przebiegu(&nowy)),
    );
    hub.nadaj("przebieg.stan", Value::Object(dane_stanu), Some(wid.as_str()));
    if hq_rozmowy::STANY_KONCOWE.contains(&stan) {
        let mut dane = Map::new();
        dane.insert("id".to_owned(), Value::String(pid.clone()));
        dane.insert("watek_id".to_owned(), nowy.get("watek_id").cloned().unwrap_or(Value::Null));
        dane.insert("agent".to_owned(), nowy.get("agent").cloned().unwrap_or(Value::Null));
        dane.insert("stan".to_owned(), Value::String(stan.to_owned()));
        dane.insert("blad".to_owned(), nowy.get("blad").cloned().unwrap_or(Value::Null));
        hub.nadaj("przebieg.koniec", Value::Object(dane), Some(wid.as_str()));
    }
    if stan != stary {
        status_watku(db, k, hub, &wid)?;
    }
    Ok(nowy)
}

fn anuluj_przebieg(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    p: &Map<String, Value>,
) -> Result<Map<String, Value>, BladSqlite> {
    let mut pola = Map::new();
    if let Some(Value::Object(zgoda)) = p.get("zgoda")
        && !zgoda.is_empty()
        && !zgoda.get("wygasla").is_some_and(prawdziwa)
    {
        pola.insert("zgoda".to_owned(), Value::Null);
    }
    przejdz(db, k, hub, p, "anulowane", None, pola)
}

fn praca_trwa(
    db: &Rozmowy<BazaSqlite>,
    wid: &str,
) -> Result<Option<Map<String, Value>>, BladSqlite> {
    let aktywne = db.przebiegi_watku(db.polaczenie(), wid, true)?;
    let akt: Vec<&Map<String, Value>> = aktywne
        .iter()
        .filter(|p| {
            let stan = p.get("stan").and_then(Value::as_str).unwrap_or("");
            let zrodlo = p.get("zrodlo").and_then(Value::as_str).unwrap_or("");
            stan != "kolejka" && stan != "dopisany" && zrodlo != "nadzor"
        })
        .collect();
    let karty = db.karty_watku(db.polaczenie(), wid)?;
    let otwarte: Vec<&Map<String, Value>> = karty
        .iter()
        .filter(|k| {
            k.get("ostatni_stan")
                .and_then(Value::as_str)
                .is_some_and(|s| hq_hq_core::OPEN.contains(&s))
        })
        .collect();
    if akt.is_empty() && otwarte.is_empty() {
        return Ok(None);
    }
    let przebiegi: Vec<Value> = akt
        .iter()
        .map(|p| {
            let mut m = Map::new();
            m.insert("id".to_owned(), p.get("id").cloned().unwrap_or(Value::Null));
            m.insert("agent".to_owned(), p.get("agent").cloned().unwrap_or(Value::Null));
            m.insert("stan".to_owned(), p.get("stan").cloned().unwrap_or(Value::Null));
            Value::Object(m)
        })
        .collect();
    let karty_val: Vec<Value> = otwarte
        .iter()
        .map(|k| {
            let mut m = Map::new();
            m.insert(
                "task_id".to_owned(),
                k.get("task_id").cloned().unwrap_or(Value::Null),
            );
            m.insert(
                "stan".to_owned(),
                k.get("ostatni_stan").cloned().unwrap_or(Value::Null),
            );
            Value::Object(m)
        })
        .collect();
    let mut out = Map::new();
    out.insert("przebiegi".to_owned(), Value::Array(przebiegi));
    out.insert("karty".to_owned(), Value::Array(karty_val));
    Ok(Some(out))
}

fn wstrzymaj_kolejke(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    p: &Map<String, Value>,
) -> Result<(), BladSqlite> {
    let wid = p.get("watek_id").map(wartosc_jako_napis).unwrap_or_default();
    let pid = p.get("id").cloned().unwrap_or(Value::Null);
    let agent = p.get("agent").cloned().unwrap_or(Value::Null);
    let rola_p = p
        .get("rola")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("rozmowa")
        .to_owned();
    let aktywne = db.przebiegi_watku(db.polaczenie(), &wid, true)?;
    for q in aktywne {
        if q.get("id") == Some(&pid) {
            continue;
        }
        if q.get("agent") != Some(&agent) {
            continue;
        }
        let rola_q = q
            .get("rola")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("rozmowa");
        if rola_q != rola_p.as_str() {
            continue;
        }
        if q.get("stan").and_then(Value::as_str) != Some("kolejka") {
            continue;
        }
        if q.get("powod").and_then(Value::as_str) == Some("wstrzymane") {
            continue;
        }
        przejdz(
            db,
            k,
            hub,
            &q,
            "kolejka",
            Some("wstrzymane"),
            Map::new(),
        )?;
    }
    Ok(())
}

fn zmien_przebieg_i_nadaj(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    pid: &str,
    pola: Map<String, Value>,
) -> Result<Option<Map<String, Value>>, BladSqlite> {
    let nowy = db.zmien_przebieg(k, pid, pola)?;
    if let Some(p) = nowy.as_ref() {
        let wid = p.get("watek_id").map(wartosc_jako_napis).unwrap_or_default();
        let mut dane = Map::new();
        dane.insert("przebieg".to_owned(), Value::Object(widok_przebiegu(p)));
        hub.nadaj("przebieg.stan", Value::Object(dane), Some(wid.as_str()));
    }
    Ok(nowy)
}

fn zatrzymaj_przebieg(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    pid: &str,
) -> Result<(), BladAkcji> {
    let Some(biezacy) = db.przebieg_baza(db.polaczenie(), pid)? else {
        return Ok(());
    };
    let stan = biezacy
        .get("stan")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if stan == "zatrzymywanie" {
        if biezacy.get("stop_lokalny").is_some_and(prawdziwa) {
            return Ok(());
        }
        wstrzymaj_kolejke(db, k, hub, &biezacy)?;
        let mut pola = Map::new();
        pola.insert("stop_lokalny".to_owned(), Value::Bool(true));
        let _ = zmien_przebieg_i_nadaj(db, k, hub, pid, pola)?;
        return Ok(());
    }
    if stan == "wysylanie" {
        wstrzymaj_kolejke(db, k, hub, &biezacy)?;
        let mut pola = Map::new();
        pola.insert("stop_lokalny".to_owned(), Value::Bool(true));
        let _ = zmien_przebieg_i_nadaj(db, k, hub, pid, pola)?;
        return Ok(());
    }
    if ["przyjety", "pracuje", "czeka_na_ture", "czeka_na_zgode", "zatrzymywanie"].contains(&stan.as_str())
    {
        wstrzymaj_kolejke(db, k, hub, &biezacy)?;
        let mut pola = Map::new();
        pola.insert("stop_lokalny".to_owned(), Value::Bool(true));
        przejdz(db, k, hub, &biezacy, "zatrzymywanie", None, pola)?;
        return Ok(());
    }
    if hq_rozmowy::STANY_KONCOWE.contains(&stan.as_str()) {
        return Ok(());
    }
    Err(BladAkcji::Http(crate::blad(
        409,
        "nieaktywny",
        "Ta praca już się nie toczy.",
        "This run is not active.",
    )))
}

fn porzadek_pracy(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    wid: &str,
    praca: Option<&str>,
) -> Result<(), BladAkcji> {
    let trwa = praca_trwa(db, wid)?;
    if let Some(trwa) = trwa.as_ref()
        && praca.is_none()
    {
        let przebiegi = trwa.get("przebiegi").cloned().unwrap_or(Value::Array(Vec::new()));
        let karty = trwa.get("karty").cloned().unwrap_or(Value::Array(Vec::new()));
        return Err(BladAkcji::Http(blad_dane(
            409,
            "praca_trwa",
            PRACA_TRWA_PL,
            PRACA_TRWA_EN,
            &[("przebiegi", przebiegi), ("karty", karty)],
        )));
    }
    if let Some(trwa) = trwa.as_ref()
        && trwa
            .get("karty")
            .and_then(Value::as_array)
            .is_some_and(|k| !k.is_empty())
        && praca == Some("zatrzymaj")
    {
        let karty = trwa.get("karty").cloned().unwrap_or(Value::Array(Vec::new()));
        return Err(BladAkcji::Http(blad_dane(
            409,
            "zadania_w_toku",
            ZADANIA_W_TOKU_PL,
            ZADANIA_W_TOKU_EN,
            &[("karty", karty)],
        )));
    }
    let aktywne = db.przebiegi_watku(db.polaczenie(), wid, true)?;
    for p in &aktywne {
        let stan = p.get("stan").and_then(Value::as_str).unwrap_or("");
        if stan == "kolejka" || (stan == "dopisany" && praca != Some("zostaw")) {
            anuluj_przebieg(db, k, hub, p)?;
        }
    }
    let Some(trwa) = trwa else {
        return Ok(());
    };
    if praca == Some("zatrzymaj") {
        let przebiegi = trwa
            .get("przebiegi")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for p in przebiegi {
            if let Some(pid) = p.get("id").map(wartosc_jako_napis) {
                zatrzymaj_przebieg(db, k, hub, &pid)?;
            }
        }
    } else {
        let mut dane = Map::new();
        dane.insert("typ".to_owned(), Value::String("praca_zostawiona".to_owned()));
        let w = db.dodaj_wpis(
            k,
            wid,
            "system",
            PRACA_ZOSTAWIONA,
            "",
            &[],
            "jarvo",
            &[],
            &[],
            &dane,
            None,
            None,
        )?;
        let mut z_dane = Map::new();
        z_dane.insert("watek_id".to_owned(), Value::String(wid.to_owned()));
        z_dane.insert("wpis".to_owned(), Value::Object(w));
        hub.nadaj("watek.wpis", Value::Object(z_dane), Some(wid));
    }
    Ok(())
}

fn do_dopisania(
    db: &Rozmowy<BazaSqlite>,
    wid: &str,
    agent: &str,
) -> Result<(Option<Map<String, Value>>, String), BladSqlite> {
    let aktywne = db.przebiegi_watku(db.polaczenie(), wid, true)?;
    let akt: Vec<Map<String, Value>> = aktywne
        .into_iter()
        .filter(|p| {
            let a = p.get("agent").and_then(Value::as_str).unwrap_or("");
            let rola = p
                .get("rola")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("rozmowa");
            let zrodlo = p.get("zrodlo").and_then(Value::as_str).unwrap_or("");
            let stan = p.get("stan").and_then(Value::as_str).unwrap_or("");
            a == agent
                && rola == "rozmowa"
                && zrodlo != "nadzor"
                && hq_rozmowy::STANY_W_LIMICIE.contains(&stan)
        })
        .collect();
    let Some(p) = akt.into_iter().next() else {
        return Ok((None, String::new()));
    };
    let stan = p.get("stan").and_then(Value::as_str).unwrap_or("").to_owned();
    if stan == "czeka_na_zgode" || stan == "zatrzymywanie" {
        let powod = if stan == "czeka_na_zgode" {
            "zgoda"
        } else {
            "zatrzymywanie"
        };
        return Ok((None, powod.to_owned()));
    }
    if p.get("zaplecze").and_then(Value::as_str) == Some("omp") {
        if stan == "przyjety" && p.get("powod").and_then(Value::as_str) == Some("terminal") {
            return Ok((None, "terminal".to_owned()));
        }
        if stan != "przyjety" && stan != "pracuje" {
            return Ok((None, "wysylanie".to_owned()));
        }
        return Ok((Some(p), String::new()));
    }
    if ["pracuje", "czeka_na_ture", "przyjety"].contains(&stan.as_str())
        && p.get("run_id").is_some_and(prawdziwa)
    {
        return Ok((Some(p), String::new()));
    }
    Ok((None, "wysylanie".to_owned()))
}

fn dopisz_zapisany(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    q: &Map<String, Value>,
    cel: &Map<String, Value>,
    ostrzezenia: &mut Vec<String>,
) -> Result<Map<String, Value>, BladSqlite> {
    let pid = q.get("id").map(wartosc_jako_napis).unwrap_or_default();
    let cel_id = cel.get("id").map(wartosc_jako_napis).unwrap_or_default();
    let aktualny = db.przebieg_baza(db.polaczenie(), &cel_id)?;
    let aktywny = aktualny.as_ref().is_some_and(|p| {
        matches!(
            p.get("stan").and_then(Value::as_str),
            Some("przyjety" | "pracuje" | "czeka_na_ture")
        )
    });
    if !aktywny {
        let biezacy = db.przebieg_baza(db.polaczenie(), &pid)?;
        let wynik = biezacy.unwrap_or_else(|| q.clone());
        if wynik.get("stan").and_then(Value::as_str) == Some("kolejka") {
            ostrzezenia.push("dopisz_niemozliwe:odmowa".to_owned());
        }
        return Ok(wynik);
    }
    let biezacy = db.przebieg_baza(db.polaczenie(), &pid)?;
    let Some(biezacy) = biezacy else {
        if q.get("stan").and_then(Value::as_str) == Some("kolejka") {
            ostrzezenia.push("dopisz_niemozliwe:odmowa".to_owned());
        }
        return Ok(q.clone());
    };
    if biezacy.get("stan").and_then(Value::as_str) != Some("kolejka") {
        return Ok(biezacy);
    }
    let powod = biezacy
        .get("powod")
        .and_then(Value::as_str)
        .unwrap_or("start");
    if powod == "wstrzymane" || powod == "misja" {
        if biezacy.get("stan").and_then(Value::as_str) == Some("kolejka") {
            ostrzezenia.push("dopisz_niemozliwe:odmowa".to_owned());
        }
        return Ok(biezacy);
    }
    let mut pola = Map::new();
    pola.insert("dopisany_do".to_owned(), Value::String(cel_id));
    let nowy = przejdz(db, k, hub, &biezacy, "dopisany", None, pola)?;
    if nowy.get("stan").and_then(Value::as_str) != Some("dopisany") {
        let stan = nowy
            .get("stan")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if stan == "kolejka" {
            ostrzezenia.push("dopisz_niemozliwe:odmowa".to_owned());
        }
    }
    Ok(nowy)
}

#[allow(clippy::too_many_arguments)]
fn zlec(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    wid: &str,
    wpis_id: &str,
    agent: &str,
    prosba: &str,
    obrazy: &[Map<String, Value>],
    lancuch_id: &str,
    nadzorowany: bool,
    czat: bool,
) -> Result<Map<String, Value>, BladSqlite> {
    let mut payload = Map::new();
    payload.insert("prosba".to_owned(), Value::String(prosba.to_owned()));
    let obrazy_val: Vec<Value> = obrazy
        .iter()
        .map(|o| {
            let mut m = Map::new();
            m.insert("path".to_owned(), o.get("path").cloned().unwrap_or(Value::Null));
            m.insert("mime".to_owned(), o.get("mime").cloned().unwrap_or(Value::Null));
            Value::Object(m)
        })
        .collect();
    payload.insert("obrazy".to_owned(), Value::Array(obrazy_val));
    if czat {
        payload.insert("czat".to_owned(), Value::Bool(true));
    }
    let zaplecze = db
        .watek_baza(db.polaczenie(), wid)?
        .and_then(|w| w.get("zaplecze").cloned())
        .filter(prawdziwa)
        .map(|v| tekst_pythona(&v))
        .unwrap_or_else(|| "hermes".to_owned());
    let mut pola = Map::new();
    pola.insert("watek_id".to_owned(), Value::String(wid.to_owned()));
    pola.insert("wpis_id".to_owned(), Value::String(wpis_id.to_owned()));
    pola.insert("agent".to_owned(), Value::String(agent.to_owned()));
    pola.insert("rola".to_owned(), Value::String("rozmowa".to_owned()));
    pola.insert("zrodlo".to_owned(), Value::String("wlasciciel".to_owned()));
    pola.insert("lancuch_id".to_owned(), Value::String(lancuch_id.to_owned()));
    pola.insert("lancuch_zrodlo".to_owned(), Value::String("wpis".to_owned()));
    pola.insert("payload".to_owned(), Value::Object(payload));
    pola.insert("nadzorowany".to_owned(), Value::Bool(nadzorowany));
    pola.insert("zaplecze".to_owned(), Value::String(zaplecze));
    db.dodaj_przebieg(k, None, pola)
}

struct WyslijCtx<'a> {
    db: &'a Rozmowy<BazaSqlite>,
    stan: &'a Stan,
    wid: &'a str,
    body: &'a WyslijBody,
    prz: &'a Przygotowana,
}

fn wyslij_na_silniku(
    ctx: &WyslijCtx<'_>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
) -> Result<(Map<String, Value>, bool), BladAkcji> {
    let db = ctx.db;
    let baza = db.polaczenie();
    let watek = sprawdz_watek(db.watek(baza, ctx.wid)?, false)?;
    if let Some(jest) = powtorka(db, baza, ctx.wid, Some(ctx.body.klucz.as_str()))? {
        return Ok((jest, false));
    }
    let koordynator = watek
        .get("koordynator")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("jarvo")
        .to_owned();
    let adresaci = ctx.prz.adresaci.clone();
    let tresc = ctx.prz.tresc.clone();
    let mut ostrzezenia = ctx.prz.ostrzezenia.clone();
    let obrazy = if ctx.prz.obrazy.is_empty() {
        Vec::new()
    } else {
        zapisz_obrazy(&ctx.prz.obrazy, ctx.stan.jarvo_dir.as_path())?
    };
    let mut zapisano = false;
    let wynik = (|| -> Result<(Map<String, Value>, bool), BladAkcji> {
        if !obrazy.is_empty() {
            sprawdz_watek(db.watek(baza, ctx.wid)?, false)?;
        }
        let mut pliki: Vec<String> = Vec::new();
        for z in &ctx.prz.zalaczniki {
            if let Some(Value::String(p)) = z.get("path") {
                pliki.push(p.clone());
            }
        }
        for o in &obrazy {
            if let Some(Value::String(p)) = o.get("path") {
                pliki.push(p.clone());
            }
        }
        let prosba = hq_hq_core::compose_message(&tresc, &pliki);
        let tryb = if adresaci.iter().any(|a| a == &koordynator) {
            "jarvo"
        } else {
            "bezposrednio"
        };
        let nazwy = nazwy_agentow(ctx.stan);
        let przed: HashSet<String> = db
            .czlonkowie(baza, ctx.wid, Some("rozmowa"))?
            .iter()
            .filter_map(|c| c.get("agent").map(wartosc_jako_napis))
            .collect();
        let mut dane = Map::new();
        if let Some(odcisk) = ctx.prz.odcisk.as_ref() {
            dane.insert("odcisk_wysylki".to_owned(), Value::String(odcisk.clone()));
        }
        let mut dopisane: HashMap<String, Map<String, Value>> = HashMap::new();
        if ctx.body.tryb_kolejki == "dopisz" {
            for a in &adresaci {
                let (cel, powod) = do_dopisania(db, ctx.wid, a)?;
                if let Some(c) = cel {
                    dopisane.insert(a.clone(), c);
                } else if !powod.is_empty() {
                    ostrzezenia.push(format!("dopisz_niemozliwe:{powod}"));
                }
            }
            sprawdz_watek(db.watek(baza, ctx.wid)?, false)?;
        }
        if let Some(odp) = ctx.body.odpowiedz_na.as_ref()
            && poprawny_wpis(odp)
        {
            dane.insert("odpowiedz_na".to_owned(), Value::String(odp.clone()));
        }
        if ctx.prz.czat {
            dane.insert("czat".to_owned(), Value::Bool(true));
        }
        let mut nowe: Vec<Map<String, Value>> = Vec::new();
        let mut dolaczyli: Vec<Map<String, Value>> = Vec::new();
        let guard = db.tx_wejscie(&mut *k)?;
        let wynik_tx = (|| -> Result<Map<String, Value>, BladAkcji> {
            let adresaci_val: Vec<Value> = adresaci.iter().cloned().map(Value::String).collect();
            let zal_val: Vec<Value> = ctx
                .prz
                .zalaczniki
                .iter()
                .cloned()
                .map(Value::Object)
                .collect();
            let obr_val: Vec<Value> = obrazy.iter().cloned().map(Value::Object).collect();
            let w = db.dodaj_wpis(
                &mut *k,
                ctx.wid,
                "wlasciciel",
                &ctx.body.tekst,
                &tresc,
                &adresaci_val,
                tryb,
                &zal_val,
                &obr_val,
                &dane,
                Some(ctx.body.klucz.as_str()),
                None,
            )?;
            let powtorzony = w.get("powtorzony").is_some_and(prawdziwa);
            if !powtorzony {
                let w_id = w.get("id").map(wartosc_jako_napis).unwrap_or_default();
                for a in &adresaci {
                    if !przed.is_empty() && !przed.contains(a) {
                        let nazwa = nazwy_lub(nazwy.get(a), a);
                        let mut d = Map::new();
                        d.insert("typ".to_owned(), Value::String("dolaczyl".to_owned()));
                        d.insert("agent".to_owned(), Value::String(a.clone()));
                        let s = db.dodaj_wpis(
                            &mut *k,
                            ctx.wid,
                            "system",
                            &format!("Dołącza: {nazwa}"),
                            "",
                            &[],
                            "jarvo",
                            &[],
                            &[],
                            &d,
                            None,
                            None,
                        )?;
                        dolaczyli.push(s);
                    }
                    if watek.get("zaplecze").and_then(Value::as_str) != Some("omp") {
                        let _ = db.zapewnij_czlonka(&mut *k, ctx.wid, a, "rozmowa")?;
                    }
                    let inni: Vec<String> = adresaci
                        .iter()
                        .filter(|x| *x != a)
                        .cloned()
                        .collect();
                    let tekst_a = prosba_wlasciciela(&prosba, &inni, &nazwy);
                    let lancuch = dopisane
                        .get(a)
                        .and_then(|c| c.get("lancuch_id"))
                        .map(wartosc_jako_napis)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| w_id.clone());
                    let czat_watku = watek.get("czat").is_some_and(prawdziwa);
                    let q = zlec(
                        db,
                        &mut *k,
                        ctx.wid,
                        &w_id,
                        a,
                        &tekst_a,
                        &obrazy,
                        &lancuch,
                        a != &koordynator && !czat_watku,
                        ctx.prz.czat,
                    )?;
                    nowe.push(q);
                }
                let tytul_watku = watek
                    .get("tytul")
                    .map(wartosc_jako_napis)
                    .unwrap_or_default();
                let zrodlo_tytulu = match watek.get("tytul_zrodlo") {
                    None => "auto",
                    Some(Value::String(s)) => s.as_str(),
                    Some(_) => "",
                };
                if tytul_watku.is_empty() && zrodlo_tytulu == "auto" {
                    let at = w.get("utworzony_at").and_then(Value::as_f64);
                    let mut data = data_lokalna;
                    let tytul = hq_rozmowy::tytul_z_tresci(
                        &tresc,
                        obrazy.len() as i64,
                        at,
                        60,
                        czas_systemowy(),
                        &mut data,
                    );
                    if !tytul.is_empty() {
                        let mut pola = Map::new();
                        pola.insert("tytul".to_owned(), Value::String(tytul));
                        pola.insert("tytul_zrodlo".to_owned(), Value::String("auto".to_owned()));
                        let _ = db.zmien(&mut *k, ctx.wid, pola)?;
                    }
                }
                let podglad = if !tresc.is_empty() {
                    tresc.clone()
                } else if !obrazy.is_empty() {
                    "obraz".to_owned()
                } else {
                    "plik".to_owned()
                };
                let at = w.get("utworzony_at").and_then(Value::as_f64).unwrap_or(0.0);
                let _ = db.aktywnosc(
                    &mut *k,
                    ctx.wid,
                    at,
                    Some(format!("Ty: {podglad}")),
                    0,
                    None,
                    None,
                )?;
                db.przeczytane(&mut *k, ctx.wid, at)?;
            }
            Ok(w)
        })();
        let w = match wynik_tx {
            Ok(w) => {
                db.tx_wyjscie(guard, true, &mut *k)?;
                zapisano = true;
                w
            }
            Err(e) => {
                let _ = db.tx_wyjscie(guard, false, &mut *k);
                return Err(e);
            }
        };
        if w.get("powtorzony").is_some_and(prawdziwa) {
            usun_obrazy(&obrazy);
            let mut out = Map::new();
            out.insert("wpis".to_owned(), Value::Object(w));
            out.insert("przebiegi".to_owned(), Value::Array(Vec::new()));
            out.insert("ostrzezenia".to_owned(), Value::Array(Vec::new()));
            return Ok((out, false));
        }
        let mut w_final = w;
        if !dopisane.is_empty() {
            for i in 0..nowe.len() {
                let agent = nowe[i]
                    .get("agent")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                if let Some(cel) = dopisane.get(&agent) {
                    let nowy = dopisz_zapisany(db, &mut *k, &ctx.stan.hub, &nowe[i], cel, &mut ostrzezenia)?;
                    nowe[i] = nowy;
                }
            }
            let cel_id = nowe
                .iter()
                .find_map(|q| q.get("dopisany_do").filter(|v| prawdziwa(*v)).cloned());
            if let Some(Value::String(cel_id)) = cel_id {
                dane.insert("dopisane_do".to_owned(), Value::String(cel_id));
                let wpis_id = w_final
                    .get("id")
                    .map(wartosc_jako_napis)
                    .unwrap_or_default();
                if let Some(nowy_wpis) = db.zmien_dane_wpisu(&mut *k, &wpis_id, &dane)? {
                    w_final = nowy_wpis;
                }
            }
        }
        dalej_po_zapisie(db, &mut *k, ctx, w_final, nowe, dolaczyli, &ostrzezenia)
    })();
    if wynik.is_err() && !zapisano {
        usun_obrazy(&obrazy);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(BladAkcji::Sqlite(e)) if e.czy_sqlite() => Err(BladAkcji::Http(crate::blad(
            503,
            "zapis_wysylki",
            ZAPIS_WIADOMOSCI_PL,
            ZAPIS_WIADOMOSCI_EN,
        ))),
        Err(e) => Err(e),
    }
}

fn nazwy_lub(wartosc: Option<&String>, zapas: &str) -> String {
    wartosc.cloned().unwrap_or_else(|| zapas.to_owned())
}

#[allow(clippy::too_many_arguments)]
fn dalej_po_zapisie(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    ctx: &WyslijCtx<'_>,
    w: Map<String, Value>,
    nowe: Vec<Map<String, Value>>,
    dolaczyli: Vec<Map<String, Value>>,
    ostrzezenia: &[String],
) -> Result<(Map<String, Value>, bool), BladAkcji> {
    let hub = &ctx.stan.hub;
    let mut dane_wpisu = Map::new();
    dane_wpisu.insert("watek_id".to_owned(), Value::String(ctx.wid.to_owned()));
    dane_wpisu.insert("wpis".to_owned(), Value::Object(w.clone()));
    hub.nadaj("watek.wpis", Value::Object(dane_wpisu), Some(ctx.wid));
    for s in &dolaczyli {
        let mut dane = Map::new();
        dane.insert("watek_id".to_owned(), Value::String(ctx.wid.to_owned()));
        dane.insert("wpis".to_owned(), Value::Object(s.clone()));
        hub.nadaj("watek.wpis", Value::Object(dane), Some(ctx.wid));
    }
    let do_ogloszenia: Vec<&Map<String, Value>> = nowe
        .iter()
        .filter(|q| q.get("stan").and_then(Value::as_str) == Some("kolejka"))
        .collect();
    if !do_ogloszenia.is_empty() {
        for p in &do_ogloszenia {
            let wid = p.get("watek_id").map(wartosc_jako_napis).unwrap_or_default();
            let mut dane = Map::new();
            dane.insert("przebieg".to_owned(), Value::Object(widok_przebiegu(p)));
            hub.nadaj("przebieg.stan", Value::Object(dane), Some(wid.as_str()));
        }
        status_watku(db, k, hub, ctx.wid)?;
    }
    if let Some(nowy) = db.watek_baza(db.polaczenie(), ctx.wid)? {
        let mut dane = Map::new();
        dane.insert("watek".to_owned(), Value::Object(watek_krotki(&nowy)));
        hub.nadaj("watek.zmiana", Value::Object(dane), None);
    }
    let przebiegi: Vec<Value> = nowe
        .iter()
        .map(|p| Value::Object(widok_przebiegu(p)))
        .collect();
    let mut out = Map::new();
    out.insert("wpis".to_owned(), Value::Object(w));
    out.insert("przebiegi".to_owned(), Value::Array(przebiegi));
    out.insert(
        "ostrzezenia".to_owned(),
        Value::Array(ostrzezenia.iter().cloned().map(Value::String).collect()),
    );
    Ok((out, true))
}

async fn nowa_rozmowa(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let naglowki = czesci.headers;
    if let Some(odp) = sprawdz_silnik(&naglowki) {
        return odp;
    }
    let guard_watek = match rezerwuj_tempo(&stan.tempo, &naglowki, "watek") {
        Ok(g) => g,
        Err(r) => return r,
    };
    let body = Arc::new(match czytaj_cialo(&naglowki, cialo, CIALO_WYSYLKI_MAKS, waliduj_nowy_watek).await {
        Ok(b) => b,
        Err(r) => return r,
    });
    let koordynator = if body.koordynator.is_empty() {
        "jarvo".to_owned()
    } else {
        body.koordynator.clone()
    };
    let stan_klon = stan.clone();
    let koord_klon = koordynator.clone();
    let moze = match tokio::task::spawn_blocking(move || moze_koordynowac(&stan_klon, &koord_klon)).await {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    };
    if !moze {
        return crate::blad(
            422,
            "zly_koordynator",
            ZLY_KOORDYNATOR_PL,
            ZLY_KOORDYNATOR_EN,
        );
    }
    let mut guard_wpis: Option<TempoGuard> = None;
    let mut podpis: Option<String> = None;
    if let Some(msg) = body.wiadomosc.as_ref() {
        guard_wpis = match rezerwuj_tempo(&stan.tempo, &naglowki, "wysylka") {
            Ok(g) => Some(g),
            Err(r) => return r,
        };
        let body_odcisk = body.clone();
        let p = match tokio::task::spawn_blocking(move || odcisk_nowego(&body_odcisk)).await {
            Ok(p) => p,
            Err(_) => return blad_wewnetrzny(),
        };
        podpis = Some(p.clone());
        let klucz = msg.klucz.clone();
        let stan_klon = stan.clone();
        let jest = match tokio::task::spawn_blocking(
            move || -> Result<Option<Map<String, Value>>, BladSqlite> {
                let db = baza_stanu(&stan_klon)?;
                powtorka_watku(&db, db.polaczenie(), &klucz)
            },
        )
        .await
        {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => return blad_z_akcji(BladAkcji::Sqlite(e)),
            Err(_) => return blad_wewnetrzny(),
        };
        if let Some(jest) = jest {
            if let Err(r) = sprawdz_powtorke(&jest, &msg.tekst, &p) {
                return r;
            }
            return crate::odpowiedz_json(201, &Value::Object(jest));
        }
    }
    let mut prz = if body.wiadomosc.is_some() {
        let stan_klon = stan.clone();
        let body_klon = body.clone();
        let koord_klon = koordynator.clone();
        let czat = body.czat;
        match tokio::task::spawn_blocking(move || {
            let msg = body_klon
                .wiadomosc
                .as_ref()
                .expect("wiadomość sprawdzona wcześniej");
            przygotuj_wysylke(&stan_klon, msg, &koord_klon, None, czat)
        })
        .await
        {
            Ok(Ok(p)) => Some(p),
            Ok(Err(e)) => return blad_z_akcji(e),
            Err(_) => return blad_wewnetrzny(),
        }
    } else {
        None
    };
    if let (Some(p), Some(podpis)) = (prz.as_mut(), podpis.as_ref()) {
        p.odcisk = Some(podpis.clone());
    }
    let stan_klon = stan.clone();
    let body_klon = body.clone();
    let koord_klon = koordynator.clone();
    let wynik = match tokio::task::spawn_blocking(move || -> Result<(Map<String, Value>, bool, bool), BladAkcji> {
        let _blokada = stan_klon.zapis.lock().unwrap_or_else(|e| e.into_inner());
        let db = baza_stanu(&stan_klon)?;
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        if let Some(msg) = body_klon.wiadomosc.as_ref()
            && let Some(jest) = powtorka_watku(&db, db.polaczenie(), &msg.klucz)?
        {
            return Ok((jest, false, false));
        }
        let cel = body_klon.model.as_ref().map(|m| {
            let mut mm = Map::new();
            mm.insert("model".to_owned(), Value::String(m.model.clone()));
            mm.insert("provider".to_owned(), Value::String(m.provider.clone()));
            mm
        });
        let tytul = hq_rozmowy::zloz_biale(&body_klon.tytul);
        let tytul_zrodlo = if system::py_strip(&body_klon.tytul).is_empty() {
            None
        } else {
            Some("wlasciciel")
        };
        let wynik_create: Result<Map<String, Value>, BladSqlite> = (|| -> Result<Map<String, Value>, BladSqlite> {
            let guard = db.tx_wejscie(&mut k)?;
            let wynik_tx = (|| -> Result<Map<String, Value>, BladSqlite> {
                let w = db.utworz_watek(
                    &mut k,
                    &tytul,
                    "zwykly",
                    &koord_klon,
                    None,
                    tytul_zrodlo,
                    None,
                    body_klon.czat,
                )?;
                if let Some(cel) = cel.as_ref() {
                    let wid = w.get("id").map(wartosc_jako_napis).unwrap_or_default();
                    db.ustaw_model_czlonka(&mut k, &wid, &koord_klon, Some(cel))?;
                }
                Ok(w)
            })();
            match wynik_tx {
                Ok(w) => {
                    db.tx_wyjscie(guard, true, &mut k)?;
                    Ok(w)
                }
                Err(e) => {
                    let _ = db.tx_wyjscie(guard, false, &mut k);
                    Err(e)
                }
            }
        })();
        let w = match wynik_create {
            Ok(w) => w,
            Err(e) if e.czy_sqlite() => {
                return Err(BladAkcji::Http(crate::blad(
                    503,
                    "zapis_wysylki",
                    ZAPIS_ROZMOWY_PL,
                    ZAPIS_ROZMOWY_EN,
                )));
            }
            Err(e) => return Err(BladAkcji::Sqlite(e)),
        };
        let wid = w.get("id").map(wartosc_jako_napis).unwrap_or_default();
        let mut out = Map::new();
        let mut nowy_wpis = false;
        if let (Some(msg), Some(prz)) = (body_klon.wiadomosc.as_ref(), prz.as_ref()) {
            let ctx = WyslijCtx {
                db: &db,
                stan: &stan_klon,
                wid: &wid,
                body: msg,
                prz,
            };
            match wyslij_na_silniku(&ctx, &mut k) {
                Ok((o, nowy)) => {
                    out = o;
                    nowy_wpis = nowy;
                }
                Err(e) => {
                    let wpis_istnieje = db
                        .wpis_po_kluczu_baza(db.polaczenie(), &wid, &msg.klucz)
                        .ok()
                        .flatten()
                        .is_some();
                    if !wpis_istnieje {
                        let _ = db.usun(&mut k, &wid, true);
                        let mut dane = Map::new();
                        dane.insert("id".to_owned(), Value::String(wid.clone()));
                        dane.insert("trwale".to_owned(), Value::Bool(true));
                        stan_klon.hub.nadaj("watek.usuniety", Value::Object(dane), None);
                    }
                    return Err(e);
                }
            }
        }
        let swiezy = db
            .watek_baza(db.polaczenie(), &wid)?
            .unwrap_or(w);
        let mut dane_zmiany = Map::new();
        dane_zmiany.insert("watek".to_owned(), Value::Object(watek_krotki(&swiezy)));
        stan_klon.hub.nadaj("watek.zmiana", Value::Object(dane_zmiany), None);
        let mut wynik_mapy = Map::new();
        wynik_mapy.insert(
            "watek".to_owned(),
            Value::Object(watek_pelny(&db, db.polaczenie(), &swiezy)?),
        );
        for (klucz, wartosc) in out {
            wynik_mapy.insert(klucz, wartosc);
        }
        Ok((wynik_mapy, true, nowy_wpis))
    })
    .await
    {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    };
    let (wynik, nowy_watek, nowy_wpis) = wynik;
    if let Some(msg) = body.wiadomosc.as_ref()
        && let Some(p) = podpis.as_ref()
        && let Err(r) = sprawdz_powtorke(&wynik, &msg.tekst, p)
    {
        return r;
    }
    if nowy_watek {
        guard_watek.keep();
    }
    if nowy_wpis
        && let Some(g) = guard_wpis.take()
    {
        g.keep();
    }
    crate::odpowiedz_json(201, &Value::Object(wynik))
}

fn blad_z_akcji(blad: BladAkcji) -> Response {
    match blad {
        BladAkcji::Http(r) => r,
        BladAkcji::Sqlite(_) => blad_wewnetrzny(),
    }
}

async fn wiadomosc(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let sciezka = czesci.uri.path().to_owned();
    let naglowki = czesci.headers;
    let wid = segment_sciezki(&sciezka, 1);
    if let Some(r) = domyslny_404_po_slaszu(&wid) {
        return r;
    }
    if let Some(odp) = sprawdz_silnik(&naglowki) {
        return odp;
    }
    let wid_sprawdz = wid.clone();
    let stan_klon = stan.clone();
    let watek = match tokio::task::spawn_blocking(move || -> Result<Map<String, Value>, BladAkcji> {
        let db = baza_stanu(&stan_klon)?;
        watek_lub_404(&db, &wid_sprawdz, false)
    })
    .await
    {
        Ok(Ok(w)) => w,
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    };
    let guard = match rezerwuj_tempo(&stan.tempo, &naglowki, "wysylka") {
        Ok(g) => g,
        Err(r) => return r,
    };
    let body = Arc::new(match czytaj_cialo(&naglowki, cialo, CIALO_WYSYLKI_MAKS, waliduj_wyslij_body).await {
        Ok(b) => b,
        Err(r) => return r,
    });
    let body_odcisk = body.clone();
    let podpis = match tokio::task::spawn_blocking(move || odcisk_wyslij(&body_odcisk)).await {
        Ok(p) => p,
        Err(_) => return blad_wewnetrzny(),
    };
    let wid_klon = wid.clone();
    let klucz = body.klucz.clone();
    let stan_klon = stan.clone();
    let istnieje = match tokio::task::spawn_blocking(move || -> Result<Option<Map<String, Value>>, BladAkcji> {
        let db = baza_stanu(&stan_klon)?;
        let baza = db.polaczenie();
        powtorka(&db, baza, &wid_klon, Some(klucz.as_str())).map_err(BladAkcji::from)
    })
    .await
    {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    };
    if let Some(jest) = istnieje {
        if let Err(r) = sprawdz_powtorke(&jest, &body.tekst, &podpis) {
            return r;
        }
        return crate::odpowiedz_json(202, &Value::Object(jest));
    }
    let watek_klon = watek.clone();
    let body_klon = body.clone();
    let stan_klon = stan.clone();
    let mut prz = match tokio::task::spawn_blocking(move || -> Result<Przygotowana, BladAkcji> {
        let koordynator = watek_klon
            .get("koordynator")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("jarvo")
            .to_owned();
        let adresat = if watek_klon.get("rozmowca").is_some_and(prawdziwa) {
            let klucz = watek_klon
                .get("rozmowca")
                .map(wartosc_jako_napis)
                .unwrap_or_default();
            let db = baza_stanu(&stan_klon)?;
            let rozmowca = db.rozmowca(db.polaczenie(), &klucz)?;
            let Some(r) = rozmowca else {
                return Err(BladAkcji::Http(crate::blad(
                    409,
                    "rozmowca",
                    ROZMOWCA_GONE_PL,
                    ROZMOWCA_GONE_EN,
                )));
            };
            if r.get("usuniety_at").is_some_and(prawdziwa) {
                return Err(BladAkcji::Http(crate::blad(
                    409,
                    "rozmowca",
                    ROZMOWCA_GONE_PL,
                    ROZMOWCA_GONE_EN,
                )));
            }
            let zaplecze = r.get("zaplecze").and_then(Value::as_str).unwrap_or("");
            let pole = if zaplecze == "hermes" { "cel" } else { "klucz" };
            r.get(pole).map(wartosc_jako_napis)
        } else {
            None
        };
        let czat = watek_klon.get("czat").is_some_and(prawdziwa);
        przygotuj_wysylke(&stan_klon, body_klon.as_ref(), &koordynator, adresat.as_deref(), czat)
    })
    .await
    {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    };
    prz.odcisk = Some(podpis.clone());
    let wid_klon = wid.clone();
    let body_klon = body.clone();
    let stan_klon = stan.clone();
    let wynik = match tokio::task::spawn_blocking(move || -> Result<(Map<String, Value>, bool), BladAkcji> {
        let _blokada = stan_klon.zapis.lock().unwrap_or_else(|e| e.into_inner());
        let db = baza_stanu(&stan_klon)?;
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        let ctx = WyslijCtx {
            db: &db,
            stan: &stan_klon,
            wid: &wid_klon,
            body: body_klon.as_ref(),
            prz: &prz,
        };
        wyslij_na_silniku(&ctx, &mut k)
    })
    .await
    {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    };
    let (wynik, nowy) = wynik;
    if let Err(r) = sprawdz_powtorke(&wynik, &body.tekst, &podpis) {
        return r;
    }
    if nowy {
        guard.keep();
    }
    crate::odpowiedz_json(202, &Value::Object(wynik))
}

async fn zmien_rozmowe(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let sciezka = czesci.uri.path().to_owned();
    let naglowki = czesci.headers;
    let wid = segment_sciezki(&sciezka, 0);
    if let Some(r) = domyslny_404_po_slaszu(&wid) {
        return r;
    }
    if let Some(odp) = sprawdz_silnik(&naglowki) {
        return odp;
    }
    let wid_klon = wid.clone();
    let stan_klon = stan.clone();
    match tokio::task::spawn_blocking(move || -> Result<(), BladAkcji> {
        let db = baza_stanu(&stan_klon)?;
        watek_lub_404(&db, &wid_klon, true)?;
        Ok(())
    })
    .await
    {
        Ok(Ok(())) => (),
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    }
    let body = match czytaj_cialo(&naglowki, cialo, CIALO_MAKS, waliduj_zmiane_watku).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let wid_klon = wid.clone();
    let stan_klon = stan.clone();
    let wynik = match tokio::task::spawn_blocking(move || -> Result<Map<String, Value>, BladAkcji> {
        let _blokada = stan_klon.zapis.lock().unwrap_or_else(|e| e.into_inner());
        let db = baza_stanu(&stan_klon)?;
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        let mut pola = Map::new();
        if let Some(tytul) = body.tytul.as_ref() {
            let zlozony = hq_rozmowy::zloz_biale(tytul);
            if zlozony.is_empty() {
                return Err(BladAkcji::Http(crate::blad(
                    422,
                    "zle_dane",
                    TYTUL_PUSTY_PL,
                    TYTUL_PUSTY_EN,
                )));
            }
            pola.insert("tytul".to_owned(), Value::String(zlozony));
            pola.insert("tytul_zrodlo".to_owned(), Value::String("wlasciciel".to_owned()));
        }
        if let Some(przypiety) = body.przypiety {
            pola.insert("przypiety".to_owned(), Value::Bool(przypiety));
        }
        if let Some(archiwum) = body.archiwum {
            if archiwum
                && db
                    .watek_baza(db.polaczenie(), &wid_klon)?
                    .and_then(|w| w.get("rozmowca").cloned())
                    .is_some_and(prawdziwa)
            {
                return Err(BladAkcji::Http(crate::blad(
                    409,
                    "rozmowca",
                    ROZMOWCA_ARCHIVE_PL,
                    ROZMOWCA_ARCHIVE_EN,
                )));
            }
            if archiwum {
                porzadek_pracy(&db, &mut k, &stan_klon.hub, &wid_klon, body.praca.as_deref())?;
            }
            pola.insert("archiwum".to_owned(), Value::Bool(archiwum));
        }
        let w = db.zmien(&mut k, &wid_klon, pola)?.ok_or_else(|| {
            BladAkcji::Http(crate::blad(
                404,
                "brak",
                BRAK_ROZMOWY_PL,
                BRAK_ROZMOWY_EN,
            ))
        })?;
        let mut dane = Map::new();
        dane.insert("watek".to_owned(), Value::Object(watek_krotki(&w)));
        stan_klon.hub.nadaj("watek.zmiana", Value::Object(dane), None);
        let mut out = Map::new();
        out.insert(
            "watek".to_owned(),
            Value::Object(watek_pelny(&db, db.polaczenie(), &w)?),
        );
        Ok(out)
    })
    .await
    {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    };
    crate::odpowiedz_json(200, &Value::Object(wynik))
}

async fn usun_rozmowe(State(stan): State<Stan>, request: Request) -> Response {
    let sciezka = request.uri().path().to_owned();
    let zapytanie = request.uri().query().map(str::to_owned);
    let wid = segment_sciezki(&sciezka, 0);
    if let Some(r) = domyslny_404_po_slaszu(&wid) {
        return r;
    }
    let pary: Vec<(String, String)> = zapytanie
        .as_deref()
        .map(|q| {
            url::form_urlencoded::parse(q.as_bytes())
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect()
        })
        .unwrap_or_default();
    let trwale_tekst = pary
        .iter()
        .rev()
        .find(|(k, _)| k.as_str() == "trwale")
        .map(|(_, v)| v.as_str().to_owned());
    let trwale = match trwale_tekst {
        None => false,
        Some(s) => {
            let t = s.trim();
            if t.is_empty() || t.len() > 4300 || !poprawny_ascii_int(t) {
                if t.len() > 4300 {
                    return blad_pydantic_query(
                        "int_parsing_size",
                        "Unable to parse input into integer. The input is too long.",
                        &s,
                    );
                }
                return blad_pydantic_query(
                    "int_parsing",
                    "Input should be a valid integer, unable to parse string into integer",
                    &s,
                );
            }
            let wartosc = parsuj_int_pydantic(t).unwrap_or(0);
            wartosc != 0
        }
    };
    let praca = pary
        .iter()
        .rev()
        .find(|(k, _)| k.as_str() == "praca")
        .map(|(_, v)| v.as_str().to_owned())
        .unwrap_or_default();
    let (czesci, _cialo) = request.into_parts();
    let naglowki = czesci.headers;
    if let Some(odp) = sprawdz_silnik(&naglowki) {
        return odp;
    }
    let wid_klon = wid.clone();
    let praca_klon = praca.clone();
    let stan_klon = stan.clone();
    match tokio::task::spawn_blocking(move || -> Result<(), BladAkcji> {
        let _blokada = stan_klon.zapis.lock().unwrap_or_else(|e| e.into_inner());
        let db = baza_stanu(&stan_klon)?;
        let w = watek_lub_404(&db, &wid_klon, true)?;
        if w.get("rozmowca").is_some_and(prawdziwa) {
            return Err(BladAkcji::Http(crate::blad(
                409,
                "rozmowca",
                ROZMOWCA_DELETE_PL,
                ROZMOWCA_DELETE_EN,
            )));
        }
        if !matches!(praca_klon.as_str(), "" | "zatrzymaj" | "zostaw") {
            return Err(BladAkcji::Http(crate::blad(
                422,
                "zle_dane",
                ZLY_WYBOR_PRACY_PL,
                ZLY_WYBOR_PRACY_EN,
            )));
        }
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        let praca_opt = if praca_klon.is_empty() {
            None
        } else {
            Some(praca_klon.as_str())
        };
        porzadek_pracy(&db, &mut k, &stan_klon.hub, &wid_klon, praca_opt)?;
        let sesje = db.usun(&mut k, &wid_klon, trwale)?;
        if trwale {
            for x in sesje {
                if x.get("przypieta").is_some_and(prawdziwa) {
                    let agent = x.get("agent").map(wartosc_jako_napis).unwrap_or_default();
                    let sesja = x.get("sesja_id").map(wartosc_jako_napis).unwrap_or_default();
                    let _ = db.ustaw_przypieta(&mut k, &agent, &sesja, false);
                }
            }
        }
        let mut dane = Map::new();
        dane.insert("id".to_owned(), Value::String(wid_klon.clone()));
        dane.insert("trwale".to_owned(), Value::Bool(trwale));
        stan_klon.hub.nadaj("watek.usuniety", Value::Object(dane), None);
        Ok(())
    })
    .await
    {
        Ok(Ok(())) => (),
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    }
    bez_tresci()
}

fn poprawny_ascii_int(t: &str) -> bool {
    let b = t.as_bytes();
    let mut i = 0usize;
    if matches!(b.first().copied(), Some(b'+' | b'-')) {
        i = 1;
    }
    if i >= b.len() {
        return false;
    }
    b[i..].iter().all(|c| c.is_ascii_digit())
}

async fn przywroc_rozmowe(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, _cialo) = request.into_parts();
    let sciezka = czesci.uri.path().to_owned();
    let naglowki = czesci.headers;
    let wid = segment_sciezki(&sciezka, 1);
    if let Some(r) = domyslny_404_po_slaszu(&wid) {
        return r;
    }
    if let Some(odp) = sprawdz_silnik(&naglowki) {
        return odp;
    }
    let wid_klon = wid.clone();
    let stan_klon = stan.clone();
    let wynik = match tokio::task::spawn_blocking(move || -> Result<Map<String, Value>, BladAkcji> {
        let _blokada = stan_klon.zapis.lock().unwrap_or_else(|e| e.into_inner());
        let db = baza_stanu(&stan_klon)?;
        watek_lub_404(&db, &wid_klon, true)?;
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        let w = db.przywroc(&mut k, &wid_klon)?.ok_or_else(|| {
            BladAkcji::Http(crate::blad(
                404,
                "brak",
                BRAK_ROZMOWY_PL,
                BRAK_ROZMOWY_EN,
            ))
        })?;
        let mut dane = Map::new();
        dane.insert("watek".to_owned(), Value::Object(watek_krotki(&w)));
        stan_klon.hub.nadaj("watek.zmiana", Value::Object(dane), None);
        let mut out = Map::new();
        out.insert(
            "watek".to_owned(),
            Value::Object(watek_pelny(&db, db.polaczenie(), &w)?),
        );
        Ok(out)
    })
    .await
    {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    };
    crate::odpowiedz_json(200, &Value::Object(wynik))
}

async fn przeczytane(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let sciezka = czesci.uri.path().to_owned();
    let naglowki = czesci.headers;
    let wid = segment_sciezki(&sciezka, 1);
    if let Some(r) = domyslny_404_po_slaszu(&wid) {
        return r;
    }
    if let Some(odp) = sprawdz_silnik(&naglowki) {
        return odp;
    }
    let wid_klon = wid.clone();
    let stan_klon = stan.clone();
    match tokio::task::spawn_blocking(move || -> Result<(), BladAkcji> {
        let db = baza_stanu(&stan_klon)?;
        watek_lub_404(&db, &wid_klon, true)?;
        Ok(())
    })
    .await
    {
        Ok(Ok(())) => (),
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    }
    let body = match czytaj_cialo(&naglowki, cialo, CIALO_MAKS, waliduj_przeczytane).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let wid_klon = wid.clone();
    let stan_klon = stan.clone();
    match tokio::task::spawn_blocking(move || -> Result<(), BladAkcji> {
        let _blokada = stan_klon.zapis.lock().unwrap_or_else(|e| e.into_inner());
        let db = baza_stanu(&stan_klon)?;
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        let do_at = body.do_at.min(czas_systemowy() + 60.0);
        db.przeczytane(&mut k, &wid_klon, do_at)?;
        if let Some(w) = db.watek_baza(db.polaczenie(), &wid_klon)? {
            let mut dane = Map::new();
            dane.insert("watek".to_owned(), Value::Object(watek_krotki(&w)));
            stan_klon.hub.nadaj("watek.zmiana", Value::Object(dane), None);
        }
        Ok(())
    })
    .await
    {
        Ok(Ok(())) => (),
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    }
    bez_tresci()
}

async fn zmien_rozmowce(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let sciezka = czesci.uri.path().to_owned();
    let naglowki = czesci.headers;
    let klucz = segment_sciezki(&sciezka, 0);
    if let Some(r) = domyslny_404_po_slaszu(&klucz) {
        return r;
    }
    if let Some(odp) = sprawdz_silnik(&naglowki) {
        return odp;
    }
    if !poprawny_rozmowca(&klucz) {
        return crate::blad(404, "brak", BRAK_ROZMOWCY_PL, BRAK_ROZMOWCY_EN);
    }
    let body = match czytaj_cialo(&naglowki, cialo, CIALO_MAKS, waliduj_zmiane_rozmowcy).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let stan_klon = stan.clone();
    let klucz_klon = klucz.clone();
    let wynik = match tokio::task::spawn_blocking(move || -> Result<Map<String, Value>, BladAkcji> {
        let _blokada = stan_klon.zapis.lock().unwrap_or_else(|e| e.into_inner());
        let db = baza_stanu(&stan_klon)?;
        if db.rozmowca(db.polaczenie(), &klucz_klon)?.is_none() {
            return Err(BladAkcji::Http(crate::blad(
                404,
                "brak",
                BRAK_ROZMOWCY_PL,
                BRAK_ROZMOWCY_EN,
            )));
        }
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        let _ = db.zmien_rozmowce(&mut k, &klucz_klon, body.kolejnosc, None)?;
        let lista = lista_rozmowcow(&db, stan_klon.home.as_path(), tryb_e2e())?;
        let mut dane = Map::new();
        dane.insert("rozmowcy".to_owned(), Value::Array(lista.clone()));
        stan_klon.hub.nadaj("rozmowcy.lista", Value::Object(dane), None);
        let znaleziony = lista
            .iter()
            .find(|r| r.get("klucz").and_then(Value::as_str) == Some(klucz_klon.as_str()))
            .cloned()
            .unwrap_or(Value::Null);
        let mut out = Map::new();
        out.insert("rozmowca".to_owned(), znaleziony);
        Ok(out)
    })
    .await
    {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    };
    crate::odpowiedz_json(200, &Value::Object(wynik))
}

// ------------------------------------------------------------------------------------------- rozmówcy

#[derive(Debug, Clone)]
struct Wpisy(Vec<(String, hq_omp_sesje::Wpis)>);

#[derive(Debug)]
struct BladZ(RdzBlad);

impl From<RdzBlad> for BladZ {
    fn from(b: RdzBlad) -> Self {
        BladZ(b)
    }
}

impl From<BladSqlite> for BladZ {
    fn from(b: BladSqlite) -> Self {
        BladZ(b.0)
    }
}

impl hq_rozmowcy::BladOtoczenia for BladZ {
    fn nazwa_wyjatku(&self) -> String {
        let nazwa = match &self.0 {
            RdzBlad::Komunikat { rodzaj, .. } => match rodzaj {
                Rodzaj::ZlaWartosc => "ValueError",
                Rodzaj::ZlyTyp => "TypeError",
                Rodzaj::BrakKlucza => "KeyError",
                Rodzaj::BrakAtrybutu => "AttributeError",
                Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety => "OSError",
                Rodzaj::Sqlite
                | Rodzaj::SqliteZajety
                | Rodzaj::SqliteBaza
                | Rodzaj::SqliteIntegralnosc
                | Rodzaj::SqliteDane
                | Rodzaj::SqliteWewnetrzny
                | Rodzaj::SqliteInterfejs
                | Rodzaj::SqliteProgramowanie => "OperationalError",
                Rodzaj::Timeout => "TimeoutError",
                _ => "RuntimeError",
            },
            RdzBlad::System { .. } => "OSError",
            RdzBlad::Utf8 { .. } => "UnicodeDecodeError",
            RdzBlad::Json { .. } => "JSONDecodeError",
        };
        nazwa.to_owned()
    }

    fn czy_zwykly_wyjatek(&self) -> bool {
        true
    }

    fn czy_value_lub_runtime(&self) -> bool {
        matches!(
            &self.0,
            RdzBlad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc | Rodzaj::Runtime,
                ..
            }
        )
    }

    fn czy_oserror(&self) -> bool {
        self.0.zrodlo_systemu().is_some()
    }
}

struct ZaleznosciRust<'a> {
    db: &'a Rozmowy<BazaSqlite>,
    agenci: Agenci,
    tryb: bool,
    start: Instant,
}

fn nie_obslugiwane() -> BladZ {
    BladZ(RdzBlad::komunikat(
        Rodzaj::Runtime,
        "odczyt tylko do odczytu",
    ))
}

impl hq_rozmowcy::Zaleznosci for ZaleznosciRust<'_> {
    type Blad = BladZ;
    type Wpisy = Wpisy;
    type Wpis = hq_omp_sesje::Wpis;

    fn teraz(&mut self) -> Result<f64, BladZ> {
        Ok(czas_systemowy())
    }

    fn log(&mut self, _tekst: &str) -> Result<(), BladZ> {
        Ok(())
    }

    fn ma(&self, co: &str) -> bool {
        matches!(co, "omp" | "podagenci")
    }

    fn omp_rozmowcy(&mut self, dane: &Path) -> Result<Vec<Value>, BladZ> {
        hq_omp_sesje::rozmowcy(dane, None, &BrakZaleznosci).map_err(BladZ::from)
    }

    fn agenci_rozmowcy(&mut self, wpisy: &[Value]) -> Result<Vec<Value>, BladZ> {
        let lista = Value::Array(wpisy.to_vec());
        self.agenci
            .rozmowcy(Some(&lista), self.tryb)
            .map_err(BladZ::from)
    }

    fn db_zsynchronizuj_rozmowcow(&mut self, _lista: &[Value]) -> Result<Value, BladZ> {
        Err(nie_obslugiwane())
    }

    fn db_rozmowcy(&mut self) -> Result<Vec<Value>, BladZ> {
        let baza = self.db.polaczenie();
        let lista = self.db.rozmowcy(baza, false).map_err(BladZ::from)?;
        Ok(lista.into_iter().map(Value::Object).collect())
    }

    fn db_watek(&mut self, wid: &str) -> Result<Value, BladZ> {
        let baza = self.db.polaczenie();
        let w = self.db.watek(baza, wid).map_err(BladZ::from)?;
        Ok(w.map_or(Value::Null, Value::Object))
    }

    fn db_rozmowca(&mut self, klucz: &str) -> Result<Value, BladZ> {
        let baza = self.db.polaczenie();
        let r = self.db.rozmowca(baza, klucz).map_err(BladZ::from)?;
        Ok(r.map_or(Value::Null, Value::Object))
    }

    fn db_wpisy(&mut self, _wid: &str, _limit: usize) -> Result<Vec<Value>, BladZ> {
        Err(nie_obslugiwane())
    }

    fn db_dodaj_raport(
        &mut self,
        _wid: &str,
        _raport: hq_rozmowcy::RaportDoDodania,
    ) -> Result<Value, BladZ> {
        Err(nie_obslugiwane())
    }

    fn db_przebiegi_watku(&mut self, wid: &str) -> Result<Vec<Value>, BladZ> {
        let baza = self.db.polaczenie();
        let lista = self.db.przebiegi_watku(baza, wid, true).map_err(BladZ::from)?;
        Ok(lista.into_iter().map(Value::Object).collect())
    }

    fn db_sesje_watku(&mut self, wid: &str, agent: &str) -> Result<Vec<Value>, BladZ> {
        let baza = self.db.polaczenie();
        let lista = self
            .db
            .sesje_watku(baza, wid, Some(agent), None)
            .map_err(BladZ::from)?;
        Ok(lista.into_iter().map(Value::Object).collect())
    }

    fn db_zmien_rozmowce(&mut self, _klucz: &str, _stan: &str) -> Result<Value, BladZ> {
        Err(nie_obslugiwane())
    }

    fn db_aktywnosc(&mut self, _wid: &str, _at: f64, _plus: i64) -> Result<Value, BladZ> {
        Err(nie_obslugiwane())
    }

    fn hub_nadaj(&mut self, _typ: &str, _dane: &Value, _watek_id: Option<&Value>) -> Result<(), BladZ> {
        Ok(())
    }

    fn hub_subskrybowane_watki(&mut self) -> Result<Vec<String>, BladZ> {
        Ok(Vec::new())
    }

    fn czytnik_dzierzawa(&mut self, _agent: &str, _rodowod: &[String], _teraz: f64) -> Result<bool, BladZ> {
        Ok(false)
    }

    fn czytnik_omp_odpowiedzi(&mut self, _plik: &Path) -> Result<Option<i64>, BladZ> {
        Ok(None)
    }

    fn podagenci_stan(&mut self, _klucz: &str) -> Result<Value, BladZ> {
        let mut m = Map::new();
        m.insert("podagenci".to_owned(), Value::Array(Vec::new()));
        m.insert("podagenci_at".to_owned(), Value::from(0.0f64));
        Ok(Value::Object(m))
    }

    fn plik_konfiguracji(&mut self) -> Result<PathBuf, BladZ> {
        Ok(PathBuf::from(hq_omp_sesje::PLIK_KONFIGURACJI))
    }

    fn stat(&mut self, p: &Path) -> Result<Option<hq_rozmowcy::Stat>, BladZ> {
        let Ok(meta) = fs::metadata(p) else {
            return Ok(None);
        };
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(-1, |d| d.as_nanos() as i64);
        #[cfg(unix)]
        let ino = {
            use std::os::unix::fs::MetadataExt;
            meta.ino()
        };
        #[cfg(not(unix))]
        let ino = 0u64;
        Ok(Some(hq_rozmowcy::Stat {
            ino,
            mtime_ns,
            size: meta.len() as i64,
        }))
    }

    fn omp_wpisy(&mut self, dane: &Path) -> Result<Wpisy, BladZ> {
        let lista = hq_omp_sesje::wpisy(dane, None, &BrakZaleznosci).map_err(BladZ::from)?;
        Ok(Wpisy(lista))
    }

    fn wpisy_puste(&mut self) -> Wpisy {
        Wpisy(Vec::new())
    }

    fn wpis_pobierz(&mut self, wpisy: &Wpisy, cel: &str) -> Result<Option<hq_omp_sesje::Wpis>, BladZ> {
        Ok(wpisy.0.iter().find(|(k, _)| k.as_str() == cel).map(|(_, w)| w.clone()))
    }

    fn wpis_czy_none(&mut self, _w: &hq_omp_sesje::Wpis) -> bool {
        false
    }

    fn wpis_atrybut(
        &mut self,
        w: &hq_omp_sesje::Wpis,
        nazwa: &str,
        _domyslny: Option<&Value>,
    ) -> Result<Value, BladZ> {
        Ok(match nazwa {
            "klucz" => Value::String(w.klucz.clone()),
            "nazwa" => Value::String(w.nazwa.clone()),
            "blad" => Value::String(w.blad.clone()),
            _ => Value::Null,
        })
    }

    fn omp_stan(&mut self, w: &hq_omp_sesje::Wpis) -> Result<Value, BladZ> {
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let teraz = self.start.elapsed().as_secs_f64();
        hq_omp_sesje::stan(w, teraz, &mut przerwanie, &BrakZaleznosci).map_err(BladZ::from)
    }

    fn omp_plik_sesji(&mut self, w: &hq_omp_sesje::Wpis) -> Result<Option<PathBuf>, BladZ> {
        hq_omp_sesje::plik_sesji(w).map_err(BladZ::from)
    }

    fn blad_wartosci(&mut self, tekst: &str) -> BladZ {
        BladZ(RdzBlad::komunikat(Rodzaj::ZlaWartosc, tekst))
    }

    fn blad_atrybutu(&mut self, tekst: &str) -> BladZ {
        BladZ(RdzBlad::komunikat(Rodzaj::BrakAtrybutu, tekst))
    }

    fn blad_klucza(&mut self, tekst: &str) -> BladZ {
        BladZ(RdzBlad::komunikat(Rodzaj::BrakKlucza, tekst))
    }

    fn blad_typu(&mut self, tekst: &str) -> BladZ {
        BladZ(RdzBlad::komunikat(Rodzaj::ZlyTyp, tekst))
    }
}

fn lista_rozmowcow(
    db: &Rozmowy<BazaSqlite>,
    home: &Path,
    tryb: bool,
) -> Result<Vec<Value>, BladAkcji> {
    let jarvo_dir = hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let agenci_json = jarvo_dir.join("state").join("agenci.json");
    let agenci = Agenci::nowy(fleet_file(home), agenci_json);
    let mut z = ZaleznosciRust {
        db,
        agenci,
        tryb,
        start: Instant::now(),
    };
    let mut stan: hq_rozmowcy::Stan<Wpisy> = hq_rozmowcy::Stan::nowy(home.to_path_buf());
    let konfiguracja = match hq_rozmowcy::konfiguracja(&mut stan, &mut z) {
        Ok(v) => v,
        Err(_) => return Err(BladAkcji::Http(blad_wewnetrzny())),
    };
    stan.lista = konfiguracja;
    let wpisy = match hq_rozmowcy::wpisy_omp(&mut stan, &mut z) {
        Ok(v) => v,
        Err(_) => return Err(BladAkcji::Http(blad_wewnetrzny())),
    };
    let rozmowcy = match z.db_rozmowcy() {
        Ok(v) => v,
        Err(_) => return Err(BladAkcji::Http(blad_wewnetrzny())),
    };
    for r in &rozmowcy {
        let zaplecze = r.get("zaplecze").and_then(Value::as_str).unwrap_or("");
        let st = if zaplecze == "omp" {
            match hq_rozmowcy::stan_omp(&mut stan, &mut z, r, &wpisy) {
                Ok(v) => v,
                Err(_) => return Err(BladAkcji::Http(blad_wewnetrzny())),
            }
        } else {
            match hq_rozmowcy::stan_hermes(&mut z, r) {
                Ok(v) => v,
                Err(_) => return Err(BladAkcji::Http(blad_wewnetrzny())),
            }
        };
        let klucz = r
            .get("klucz")
            .map(wartosc_jako_napis)
            .unwrap_or_default();
        stan.stany.insert(klucz, st);
    }
    match hq_rozmowcy::lista(&mut stan, &mut z) {
        Ok(v) => Ok(v),
        Err(_) => Err(BladAkcji::Http(blad_wewnetrzny())),
    }
}

/// Trasy zapisu rozmów bez prefiksu wtyczki; `home` to HERMES_HOME (korzeń danych).
pub(crate) fn router(home: PathBuf, hub: crate::strumien::Hub) -> Router {
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let stan = Stan {
        home: Arc::new(home),
        jarvo_dir: Arc::new(jarvo_dir),
        hub,
        tempo: Arc::new(Mutex::new(TempoStan::nowy())),
        zapis: Arc::new(Mutex::new(())),
    };
    Router::new()
        .route("/rozmowy", post(nowa_rozmowa))
        .route("/rozmowy/{wid}", patch(zmien_rozmowe).delete(usun_rozmowe))
        .route("/rozmowy/{wid}/wiadomosci", post(wiadomosc))
        .route("/rozmowy/{wid}/przywroc", post(przywroc_rozmowe))
        .route("/rozmowy/{wid}/przeczytane", post(przeczytane))
        .route("/rozmowcy/{klucz}", patch(zmien_rozmowce))
        .with_state(stan)
}
