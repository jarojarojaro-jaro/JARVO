//! Zapis rozmów w panelu Jarva: `POST /rozmowy`, `POST /rozmowy/{wid}/wiadomosci`, `PATCH` i `DELETE
//! /rozmowy/{wid}`, `POST /rozmowy/{wid}/przywroc` i `POST /rozmowy/{wid}/przeczytane`
//! z `hq/plugin/trasy_rozmow.py`. Ścieżki bez prefiksu; rodzic dokłada prefiks,
//! klucz panelu i globalny CSRF zapisu. Wysyłka trafia do kolejki silnika rozmów w bazie `hq_rozmowy`
//! (`wpisy` + `przebiegi`), odbiera ją oddzielny dyspozytor.

use crate::aplikacja::{CIALO_MAKS, bez_tresci, fleet_file, pole_z, watek_krotki};
use crate::komendy::czas_systemowy;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{patch, post};
use base64::Engine as _;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use jarvo_fundament::blad::Blad as RdzBlad;
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::proba;
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::system;
use jarvo_fundament::wklejka::Cytat;
use jarvo_fundament::wzor_py::wzor_py;
use jarvo_logika_panelu::hq_agenci::{self, Agenci};
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_kontekst;
use jarvo_logika_panelu::hq_omp_sesje::{self, BrakZaleznosci};
use jarvo_logika_panelu::hq_rozmowy::{self, BazaSqlite, BladSqlite, Kontekst, Rozmowy};
use jarvo_logika_panelu::hq_sciezki;
use jarvo_logika_panelu::hq_wzmianki;
use percent_encoding::percent_decode_str;
use regex::Regex;
use serde_json::{Map, Value};

pub(crate) const BRAK_ROZMOWY_PL: &str = "Nie ma takiej rozmowy.";
pub(crate) const BRAK_ROZMOWY_EN: &str = "No such conversation.";
pub(crate) const W_KOSZU_PL: &str = "Ta rozmowa jest w koszu: przywróć ją, żeby pisać dalej.";
pub(crate) const W_KOSZU_EN: &str = "This conversation is in the trash: restore it to keep writing.";
/// Otwarcie rozmowy i pierwszy znak przychodzą tuż po sobie; jedna prośba wystarczy.
const GOTOWOSC_CO: Duration = Duration::from_secs(20);
const ROZMOWCA_DELETE_PL: &str = "Rozmowy z rozmówcą nie da się usunąć.";
const ROZMOWCA_DELETE_EN: &str = "A partner conversation cannot be deleted.";
const ROZMOWCA_ARCHIVE_PL: &str = "Rozmowy z rozmówcą nie da się zarchiwizować.";
const ROZMOWCA_ARCHIVE_EN: &str = "A partner conversation cannot be archived.";
pub(crate) const ROZMOWCA_GONE_PL: &str = "Tego rozmówcy nie ma już w konfiguracji.";
pub(crate) const ROZMOWCA_GONE_EN: &str = "This partner is no longer configured.";
const PRACA_TRWA_PL: &str = "W tej rozmowie trwa praca: zatrzymać ją czy zostawić?";
const PRACA_TRWA_EN: &str = "Work is running in this conversation: stop it or leave it?";
const ZADANIA_W_TOKU_PL: &str = "Najpierw odwołaj powiązane zadania na Osi floty. Rozmowa pozostaje na miejscu.";
const ZADANIA_W_TOKU_EN: &str = "Cancel linked tasks on the fleet timeline first. The conversation has not been moved.";
const ZLY_WYBOR_PRACY_PL: &str = "Nieznany wybór pracy.";
const ZLY_WYBOR_PRACY_EN: &str = "Unknown work choice.";
const TRWALE_Z_PRACA_PL: &str =
    "Rozmowy z trwającą pracą nie można usunąć na zawsze. Zatrzymaj pracę albo przenieś rozmowę do kosza.";
const TRWALE_Z_PRACA_EN: &str =
    "A conversation with running work cannot be deleted forever. Stop the work or move the conversation to the trash.";
const TYTUL_PUSTY_PL: &str = "Tytuł nie może być pusty.";
const TYTUL_PUSTY_EN: &str = "The title cannot be empty.";
const ZLY_KOORDYNATOR_PL: &str = "Tej rozmowy nie może prowadzić ten agent.";
const ZLY_KOORDYNATOR_EN: &str = "This agent cannot lead a conversation.";
const NIEZNANY_AGENT_PL: &str = "Nie ma takiego agenta.";
const NIEZNANY_AGENT_EN: &str = "No such agent.";
const AGENT_NIEDOSTEPNY_PL: &str = "Agent tej rozmowy nie jest już dostępny.";
const AGENT_NIEDOSTEPNY_EN: &str = "This conversation's agent is no longer available.";
pub(crate) const KOMENDA_PL: &str = "To komenda: panel wykonuje ją sam (POST /komendy), nie wysyła jej agentowi.";
pub(crate) const KOMENDA_EN: &str =
    "This is a command: the panel runs it itself (POST /komendy) instead of sending it to the agent.";
pub(crate) const PUSTA_TRESC_PL: &str = "Nie ma czego wysłać.";
pub(crate) const PUSTA_TRESC_EN: &str = "There is nothing to send.";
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
const ZA_SZYBKO_WATEK_PL: &str = "Za dużo nowych rozmów naraz, poczekaj chwilę.";
const ZA_SZYBKO_WATEK_EN: &str = "Too many new conversations at once, wait a moment.";
const ZA_SZYBKO_WIAD_PL: &str = "Za dużo wiadomości naraz, poczekaj chwilę.";
const ZA_SZYBKO_WIAD_EN: &str = "Too many messages at once, wait a moment.";
const KLUCZ_ZAJETY_POWTORKA_PL: &str = "Pod tym kluczem zapisano inną wiadomość.";
const KLUCZ_ZAJETY_POWTORKA_EN: &str = "A different message was saved with this key.";
pub(crate) const ZAPIS_WIADOMOSCI_PL: &str = "Nie potwierdzono zapisu wiadomości. Sprawdź rozmowę.";
pub(crate) const ZAPIS_WIADOMOSCI_EN: &str = "Message storage was not confirmed. Check the conversation.";
const ZAPIS_ROZMOWY_PL: &str = "Nie potwierdzono zapisu rozmowy. Sprawdź listę rozmów.";
const ZAPIS_ROZMOWY_EN: &str = "Conversation storage was not confirmed. Check the conversation list.";
const PRACA_ZOSTAWIONA: &str = "Praca zostawiona";

const TEKST_MAKS: usize = 400_000;
const OBRAZY_MAKS: usize = 4;
const ZALACZNIKI_MAKS: usize = 8;
const OBRAZY_BAJTY: usize = 7_000_000;
const CIALO_WYSYLKI_MAKS: usize = 7_600_000;
const SZKIC_MAKS: usize = 4_000;
const CIALO_SZKICU_MAKS: usize = 64 * 1024;
pub(crate) const TEMPO_WIADOMIEN: (usize, f64) = (10, 10.0);
const TEMPO_WATKOW: (usize, f64) = (30, 60.0);

const B64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::RequireCanonical),
);

static STERUJACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]").expect("wzór znaków sterujących"));
pub(crate) static KOMENDA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&wzor_py(r"(?s)^/[A-Za-z][A-Za-z0-9_-]{0,31}(?:@[\w.-]+)?(?:\s+.*)?$")).expect("wzór komendy")
});
use crate::cialo;
use crate::redakcja::poufny_krok;
use crate::wklejki;

#[derive(Clone)]
pub(crate) struct Stan {
    rej: crate::rejestr::Rejestr,
    jarvo_dir: Arc<PathBuf>,
    tempo: Arc<Mutex<TempoStan>>,
    /// Jeden zapis w bazie naraz. Pod tą blokadą nikt nie czeka na bramę: kolejności w rozmowie pilnuje
    /// `Rejestr::zamek_rozmowy`.
    zapis: Arc<tokio::sync::Mutex<()>>,
}

pub(crate) struct TempoStan {
    pub(crate) okna: HashMap<String, VecDeque<Instant>>,
}

impl Stan {
    pub(crate) fn nowy(rej: crate::rejestr::Rejestr) -> Self {
        let jarvo_dir = hq_hq_core::jarvo_dir(rej.home(), std::env::var("JARVO_DATA_DIR").ok().as_deref());
        Self {
            rej,
            jarvo_dir: Arc::new(jarvo_dir),
            tempo: Arc::new(Mutex::new(TempoStan::nowy())),
            zapis: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    async fn blokada_zapisu(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.zapis.clone().lock_owned().await
    }

    pub(crate) fn rejestr(&self) -> crate::rejestr::Rejestr {
        self.rej.clone()
    }
}

impl TempoStan {
    pub(crate) fn nowy() -> Self {
        TempoStan { okna: HashMap::new() }
    }
}

pub(crate) struct TempoRez {
    pub(crate) klucz: String,
    pub(crate) czas: Instant,
}

pub(crate) struct TempoGuard {
    tempo: Arc<Mutex<TempoStan>>,
    rez: Option<TempoRez>,
}

impl TempoGuard {
    pub(crate) fn keep(mut self) {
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

pub(crate) enum BladAkcji {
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

type ObrazDoZapisu = (String, Vec<u8>, &'static str);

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
    proba: bool,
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
struct PrzeczytaneBody {
    do_at: f64,
}

struct Przygotowana {
    rozmowca: Option<String>,
    cytaty: Vec<Cytat>,
    cytaty_tresci: Option<Vec<Cytat>>,
    obrazy: Vec<ObrazDoZapisu>,
    zalaczniki: Vec<Map<String, Value>>,
    adresaci: Vec<String>,
    tresc: String,
    ostrzezenia: Vec<String>,
    czat: bool,
    wskazani: bool,
    odcisk: Option<String>,
}

pub(crate) fn data_lokalna(ts: f64) -> String {
    match chrono::DateTime::<chrono::Utc>::from_timestamp(ts as i64, 0) {
        Some(dt) => dt.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string(),
        None => String::new(),
    }
}

fn domyslny_404() -> Response {
    crate::odpowiedz_json(404, &serde_json::json!({"detail": "Not Found"}))
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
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

pub(crate) fn blad_pole(pole: &str) -> Response {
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

async fn czytaj_cialo<T>(
    naglowki: &HeaderMap,
    cialo: Body,
    maks: usize,
    waliduj: fn(&Value) -> Result<T, String>,
) -> Result<T, Response> {
    let Some(wartosc) = cialo::json(naglowki, cialo, maks).await? else {
        return Err(blad_pole(""));
    };
    waliduj(&wartosc).map_err(|pole| blad_pole(&pole))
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
        if let Some(nowa) = wartosc
            .checked_mul(10)
            .and_then(|x| x.checked_add(i128::from(c - b'0')))
        {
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
        if cialo::czy_niefinit(item) {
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
    if cialo::czy_niefinit(v) {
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
    let zalaczniki = waliduj_lista_napisow(mapa.get("zalaczniki"), prefiks, "zalaczniki", Some(ZALACZNIKI_MAKS))?;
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

struct SzkicBody {
    agent: String,
    klucz: String,
    nr: u64,
    tekst: String,
    watek: Option<String>,
}

fn waliduj_szkic(v: &Value) -> Result<SzkicBody, String> {
    let mapa = v.as_object().ok_or_else(String::new)?;
    let klucz = waliduj_tekst_wymagany(mapa.get("klucz"), "", "klucz", 1, 64)?;
    if !poprawny_klucz(&klucz) {
        return Err("klucz".to_owned());
    }
    Ok(SzkicBody {
        agent: waliduj_tekst_wymagany(mapa.get("agent"), "", "agent", 1, 64)?,
        klucz,
        nr: mapa.get("nr").and_then(Value::as_u64).ok_or("nr")?,
        tekst: waliduj_tekst(mapa.get("tekst"), "", "", "tekst", 0, SZKIC_MAKS)?,
        watek: match mapa.get("watek") {
            None | Some(Value::Null) => None,
            Some(Value::String(w)) if proba::id_watku(w) => Some(w.clone()),
            Some(_) => return Err("watek".to_owned()),
        },
    })
}

fn waliduj_model_startu(mapa: &Map<String, Value>, prefiks: &str) -> Result<ModelStartuBody, String> {
    let model = waliduj_tekst_wymagany(mapa.get("model"), prefiks, "model", 1, 200)?;
    let provider = waliduj_tekst(mapa.get("provider"), "", prefiks, "provider", 0, 80)?;
    Ok(ModelStartuBody { model, provider })
}

fn waliduj_nowy_watek(v: &Value) -> Result<NowyWatekBody, String> {
    if cialo::czy_niefinit(v) {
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
    let proba = match mapa.get("proba") {
        None => false,
        Some(x) => waliduj_bool(x).ok_or_else(|| "proba".to_owned())?,
    };
    let model = match mapa.get("model") {
        None | Some(Value::Null) => None,
        Some(v @ Value::Object(_)) => {
            if cialo::czy_niefinit(v) {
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
            if cialo::czy_niefinit(v) {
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
        proba,
        model,
        wiadomosc,
    })
}

fn waliduj_wyslij_body(v: &Value) -> Result<WyslijBody, String> {
    if !v.is_object() || cialo::czy_niefinit(v) {
        return Err(String::new());
    }
    waliduj_wyslij(v, "")
}

fn waliduj_zmiane_watku(v: &Value) -> Result<ZmianaWatkuBody, String> {
    if cialo::czy_niefinit(v) {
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

fn waliduj_przeczytane(v: &Value) -> Result<PrzeczytaneBody, String> {
    if cialo::czy_niefinit(v) {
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
        Value::String(s) => cialo::parsuj_float_pydantic(s).filter(|f| f.is_finite() && *f >= 0.0),
        _ => None,
    };
    let Some(do_at) = do_at else {
        return Err("do_at".to_owned());
    };
    Ok(PrzeczytaneBody { do_at })
}

fn poprawny_wpis(s: &str) -> bool {
    let Some(ogon) = s.strip_prefix("e_") else {
        return false;
    };
    ogon.len() == 21 && ogon.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn poprawny_klucz(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len()) && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

pub(crate) fn segment_sciezki(sciezka: &str, od_konca: usize) -> String {
    let raw = sciezka
        .rsplit('/')
        .filter(|s| !s.is_empty())
        .nth(od_konca)
        .unwrap_or("");
    percent_decode_str(raw).decode_utf8_lossy().into_owned()
}

pub(crate) fn domyslny_404_po_slaszu(segment: &str) -> Option<Response> {
    if segment.contains('/') {
        Some(domyslny_404())
    } else {
        None
    }
}

fn tempo_klucz(naglowki: &HeaderMap, rodzaj: &str) -> String {
    let cookie = cialo::naglowek(naglowki, "cookie").unwrap_or_default();
    format!("{rodzaj}:{}", &sha256_hex(cookie.as_bytes())[..16])
}

pub(crate) fn rezerwuj_tempo(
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
                    || v.back()
                        .is_some_and(|ostatni| teraz.duration_since(*ostatni).as_secs_f64() > TEMPO_WATKOW.1)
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
        return Err(blad_dane(429, "za_szybko", pl, en, &[("ponow_za_s", Value::from(za))]));
    }
    okno.push_back(teraz);
    Ok(TempoGuard {
        tempo: tempo.clone(),
        rez: Some(TempoRez { klucz, czas: teraz }),
    })
}

pub(crate) fn tryb_e2e() -> bool {
    hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref())
}

fn baza_stanu(stan: &Stan) -> Result<Arc<Rozmowy<BazaSqlite>>, BladSqlite> {
    stan.rej.db()
}

fn agenci_z(stan: &Stan) -> Agenci {
    let agenci_json = stan.jarvo_dir.join("state").join("agenci.json");
    Agenci::nowy(fleet_file(stan.rej.home()), agenci_json)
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

pub(crate) fn wartosc_jako_napis(v: &Value) -> String {
    if prawdziwa(v) { tekst_pythona(v) } else { String::new() }
}

fn mapa_aliasow_agentow(lista: &[Value]) -> HashMap<String, String> {
    let mut pary: Vec<(Vec<String>, String)> = Vec::new();
    for a in lista {
        let Some(m) = a.as_object() else {
            continue;
        };
        let nazwa = m.get("name").map(wartosc_jako_napis).unwrap_or_default();
        let aliasy_raw: Vec<String> = match m.get("aliasy") {
            Some(Value::Array(arr)) if !arr.is_empty() => arr.iter().map(wartosc_jako_napis).collect(),
            _ => vec![
                m.get("handle").map(wartosc_jako_napis).unwrap_or_default(),
                m.get("name").map(wartosc_jako_napis).unwrap_or_default(),
            ],
        };
        pary.push((aliasy_raw, nazwa));
    }
    hq_wzmianki::mapa_aliasow(&pary).into_iter().collect()
}

pub(crate) fn czy_komenda(tekst: &str) -> bool {
    KOMENDA_RE.is_match(system::py_strip(tekst))
}

fn znaki_sterujace(tekst: &str) -> bool {
    STERUJACE.is_match(tekst)
}

fn as_posix(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn path_stem(nazwa: &str) -> String {
    let pb = system::pathlib(OsStr::new(nazwa));
    let nazwa_pliku = jarvo_fundament::sciezka::nazwa_path(&pb);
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

fn obrazy_z(body: &WyslijBody) -> Result<Vec<ObrazDoZapisu>, Response> {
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

fn zapisz_obrazy(obrazy: &[ObrazDoZapisu], jarvo_dir: &Path) -> Result<Vec<Map<String, Value>>, BladAkcji> {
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
                    return Err(BladAkcji::Http(blad_dane(507, "dysk", DYSK_PL, DYSK_EN, &[])));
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
                            return Err(BladAkcji::Http(blad_dane(507, "dysk", DYSK_PL, DYSK_EN, &[])));
                        }
                        zapisana = Some(cel);
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(_) => return Err(BladAkcji::Http(blad_dane(507, "dysk", DYSK_PL, DYSK_EN, &[]))),
                }
            }
            let Some(cel) = zapisana else {
                return Err(BladAkcji::Http(blad_dane(409, "zajete", ZAJETE_PL, ZAJETE_EN, &[])));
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

fn zalacznik_z(raw: &str, jarvo_dir: &Path, korzen: &Path) -> Result<Map<String, Value>, Response> {
    let zla = || {
        blad_dane(
            422,
            "zla_sciezka",
            ZLA_SCIEZKA_PL,
            ZLA_SCIEZKA_EN,
            &[("sciezka", Value::String(raw.chars().take(200).collect()))],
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
    let sciezka_tekst = mapa.get("path").and_then(Value::as_str).unwrap_or("").to_owned();
    if znaki_sterujace(&sciezka_tekst) {
        return Err(zla());
    }
    let mut out = Map::new();
    for klucz in ["path", "name", "size", "kind"] {
        out.insert(klucz.to_owned(), mapa.get(klucz).cloned().unwrap_or(Value::Null));
    }
    Ok(out)
}

fn zalaczniki_z(body: &WyslijBody, jarvo_dir: &Path, korzen: &Path) -> Result<Vec<Map<String, Value>>, Response> {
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

fn prosba_wlasciciela(tresc: &str, inni: &[String], nazwy: &HashMap<String, String>) -> String {
    let mut tekst = tresc.to_owned();
    let lista: Vec<String> = inni.iter().map(|a| nazwa_kontekstu(a, nazwy)).collect();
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
    let ostrzezenia = wynik.ostrzezenia;
    let mut adresaci = wynik.adresaci;
    if let Some(wybrani) = body.adresaci.as_ref() {
        let znane: HashSet<String> = lista
            .iter()
            .filter_map(|a| a.as_object())
            .filter_map(|m| m.get("name").map(wartosc_jako_napis))
            .collect();
        let nieznani: Vec<String> = wybrani.iter().filter(|a| !znane.contains(*a)).cloned().collect();
        if !nieznani.is_empty() || wybrani.is_empty() {
            let lista_nieznanych: Vec<Value> = nieznani.iter().take(5).map(|a| Value::String(a.clone())).collect();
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
    rozmowca: Option<String>,
    czat: bool,
) -> Result<Przygotowana, BladAkcji> {
    let obrazy = match obrazy_z(body) {
        Ok(v) => v,
        Err(r) => return Err(BladAkcji::Http(r)),
    };
    let zalaczniki = match zalaczniki_z(body, stan.jarvo_dir.as_path(), stan.rej.home()) {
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
        adresaci_z(stan, body, koordynator)?
    };
    if czy_komenda(&body.tekst) || czy_komenda(&tresc) {
        return Err(BladAkcji::Http(crate::blad(409, "komenda", KOMENDA_PL, KOMENDA_EN)));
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
    // Porównanie z historią nie może zajmować wspólnej blokady zapisu innych rozmów.
    let db = baza_stanu(stan)?;
    let rozpoznaj = |tekst| wklejki::rozpoznaj(stan.rej.home(), &db, tekst, rozmowca.as_deref());
    let cytaty = rozpoznaj(&body.tekst);
    let cytaty_tresci = (!cytaty.is_empty() && tresc != body.tekst).then(|| rozpoznaj(&tresc));
    Ok(Przygotowana {
        rozmowca,
        cytaty,
        cytaty_tresci,
        obrazy,
        zalaczniki,
        adresaci,
        tresc,
        ostrzezenia,
        czat: czat && adresat.filter(|a| !a.is_empty()).is_none() && !wskazani,
        wskazani,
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
    m.insert("tryb_kolejki".to_owned(), Value::String(b.tryb_kolejki.clone()));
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
    m.insert("koordynator".to_owned(), Value::String(b.koordynator.clone()));
    m.insert("czat".to_owned(), Value::Bool(b.czat));
    if b.proba {
        m.insert("proba".to_owned(), Value::Bool(true));
    }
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

fn odcisk_wyslij(b: &WyslijBody) -> String {
    let tekst = hq_rozmowy::json_wartosc(&wartosc_wyslij(b)).unwrap_or_default();
    sha256_hex(tekst.as_bytes())
}

fn odcisk_nowego(b: &NowyWatekBody) -> String {
    let tekst = hq_rozmowy::json_wartosc(&wartosc_nowego(b)).unwrap_or_default();
    sha256_hex(tekst.as_bytes())
}

pub(crate) fn watek_pelny(
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    w: &Map<String, Value>,
    rej: &crate::rejestr::Rejestr,
) -> Result<Map<String, Value>, BladSqlite> {
    let wid = w.get("id").map(wartosc_jako_napis).unwrap_or_default();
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
        .map(|p| Value::Object(rej.widok(p, false)))
        .collect();
    out.insert("przebiegi_aktywne".to_owned(), Value::Array(aktywne_val));
    let do_ponowienia = db.przebiegi_do_ponowienia(baza, &wid, 5)?;
    let ponowienia_val: Vec<Value> = do_ponowienia
        .iter()
        .map(|p| Value::Object(rej.widok(p, false)))
        .collect();
    out.insert("przebiegi_do_ponowienia".to_owned(), Value::Array(ponowienia_val));
    let karty = db.karty_watku(baza, &wid)?;
    out.insert(
        "karty".to_owned(),
        Value::Array(karty.into_iter().map(Value::Object).collect()),
    );
    Ok(out)
}

pub(crate) fn sprawdz_watek(w: Option<Map<String, Value>>, kosz: bool) -> Result<Map<String, Value>, BladAkcji> {
    let Some(w) = w else {
        return Err(BladAkcji::Http(crate::blad(
            404,
            "brak",
            BRAK_ROZMOWY_PL,
            BRAK_ROZMOWY_EN,
        )));
    };
    if !kosz && w.get("usuniety_at").is_some_and(prawdziwa) {
        return Err(BladAkcji::Http(crate::blad(409, "w_koszu", W_KOSZU_PL, W_KOSZU_EN)));
    }
    Ok(w)
}

pub(crate) fn watek_lub_404(db: &Rozmowy<BazaSqlite>, wid: &str, kosz: bool) -> Result<Map<String, Value>, BladAkcji> {
    if !proba::id_watku(wid) {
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

pub(crate) fn powtorka(
    db: &Rozmowy<BazaSqlite>,
    wid: &str,
    klucz: Option<&str>,
    rej: &crate::rejestr::Rejestr,
) -> Result<Option<Map<String, Value>>, BladSqlite> {
    let Some(klucz) = klucz else {
        return Ok(None);
    };
    if klucz.is_empty() {
        return Ok(None);
    }
    // potwierdzenie dostaje tylko wiadomość, która na pewno zostaje w bazie
    let zapisane = db.odczyt_zatwierdzonych(|baza| {
        let Some(jest) = db.wpis_po_kluczu_baza(baza, wid, klucz)? else {
            return Ok(None);
        };
        Ok(Some((jest, db.przebiegi_watku(baza, wid, false)?)))
    })?;
    let Some((jest, przebiegi)) = zapisane else {
        return Ok(None);
    };
    let id_wpisu = jest.get("id").cloned().unwrap_or(Value::Null);
    let widoki: Vec<Value> = przebiegi
        .iter()
        .filter(|p| p.get("wpis_id") == Some(&id_wpisu))
        .map(|p| Value::Object(rej.widok(p, false)))
        .collect();
    let mut out = Map::new();
    out.insert("wpis".to_owned(), Value::Object(jest));
    out.insert("przebiegi".to_owned(), Value::Array(widoki));
    out.insert("ostrzezenia".to_owned(), Value::Array(Vec::new()));
    Ok(Some(out))
}

fn powtorka_watku(
    db: &Rozmowy<BazaSqlite>,
    klucz: &str,
    rej: &crate::rejestr::Rejestr,
) -> Result<Option<Map<String, Value>>, BladSqlite> {
    let Some(w) = db.odczyt_zatwierdzonych(|baza| db.watek_po_kluczu(baza, klucz))? else {
        return Ok(None);
    };
    let wid = w.get("id").map(wartosc_jako_napis).unwrap_or_default();
    let mut out = Map::new();
    out.insert(
        "watek".to_owned(),
        Value::Object(watek_pelny(db, db.polaczenie(), &w, rej)?),
    );
    if let Some(pow) = powtorka(db, &wid, Some(klucz), rej)? {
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
        .filter(|v| prawdziwa(v));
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

pub(crate) fn status_watku(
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

fn praca_trwa(db: &Rozmowy<BazaSqlite>, wid: &str) -> Result<Option<Map<String, Value>>, BladSqlite> {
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
            m.insert("task_id".to_owned(), k.get("task_id").cloned().unwrap_or(Value::Null));
            m.insert("stan".to_owned(), k.get("ostatni_stan").cloned().unwrap_or(Value::Null));
            Value::Object(m)
        })
        .collect();
    let mut out = Map::new();
    out.insert("przebiegi".to_owned(), Value::Array(przebiegi));
    out.insert("karty".to_owned(), Value::Array(karty_val));
    Ok(Some(out))
}

struct PorzadekDane {
    trwa: Option<Map<String, Value>>,
    anuluj: Vec<String>,
    zatrzymaj: Vec<String>,
}

fn porzadek_przygotuj(stan: &Stan, wid: &str, praca: Option<&str>) -> Result<PorzadekDane, BladAkcji> {
    let db = baza_stanu(stan)?;
    let trwa = praca_trwa(&db, wid)?;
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
    let anuluj: Vec<String> = aktywne
        .iter()
        .filter_map(|p| {
            let stan = p.get("stan").and_then(Value::as_str).unwrap_or("");
            if stan == "kolejka" || (stan == "dopisany" && praca != Some("zostaw")) {
                p.get("id").map(wartosc_jako_napis)
            } else {
                None
            }
        })
        .collect();
    let zatrzymaj = if praca == Some("zatrzymaj") {
        trwa.as_ref()
            .and_then(|t| t.get("przebiegi"))
            .and_then(Value::as_array)
            .map(|lista| {
                lista
                    .iter()
                    .filter_map(|p| p.get("id").map(wartosc_jako_napis))
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Ok(PorzadekDane {
        trwa,
        anuluj,
        zatrzymaj,
    })
}

async fn porzadek_pracy(stan: &Stan, wid: &str, praca: Option<&str>) -> Result<(), BladAkcji> {
    let stan2 = stan.clone();
    let wid2 = wid.to_owned();
    let praca2 = praca.map(str::to_owned);
    let dane = w_tle(move || porzadek_przygotuj(&stan2, &wid2, praca2.as_deref())).await?;
    for pid in &dane.anuluj {
        if let Err(e) = stan.rej.anuluj_dopisany(pid).await {
            return Err(BladAkcji::Http(e.odpowiedz()));
        }
    }
    if dane.trwa.is_none() {
        return Ok(());
    }
    if praca == Some("zatrzymaj") {
        for pid in &dane.zatrzymaj {
            if let Err(e) = stan.rej.stop(pid).await {
                let stan2 = stan.clone();
                let pid2 = pid.clone();
                let aktualny = w_tle(move || -> Result<Option<Map<String, Value>>, BladAkcji> {
                    let db = baza_stanu(&stan2)?;
                    db.przebieg_baza(db.polaczenie(), &pid2).map_err(BladAkcji::from)
                })
                .await?;
                if let Some(p) = aktualny {
                    let stan_p = p.get("stan").and_then(Value::as_str).unwrap_or("");
                    if !hq_rozmowy::STANY_KONCOWE.contains(&stan_p) {
                        return Err(BladAkcji::Http(e.odpowiedz()));
                    }
                }
            }
        }
    } else {
        let blokada = stan.blokada_zapisu().await;
        let stan2 = stan.clone();
        let wid2 = wid.to_owned();
        w_tle(move || -> Result<(), BladAkcji> {
            let _blokada = blokada;
            let db = baza_stanu(&stan2)?;
            let mut ot = crate::rozmowy::System;
            let mut przerwanie = || Ok::<(), std::io::Error>(());
            let mut k = Kontekst {
                ot: &mut ot,
                przerwanie: &mut przerwanie,
            };
            let mut dane = Map::new();
            dane.insert("typ".to_owned(), Value::String("praca_zostawiona".to_owned()));
            let w = db.dodaj_wpis(
                &mut k,
                &wid2,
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
            z_dane.insert("watek_id".to_owned(), Value::String(wid2.clone()));
            z_dane.insert("wpis".to_owned(), Value::Object(w));
            stan2
                .rej
                .hub()
                .nadaj("watek.wpis", Value::Object(z_dane), Some(wid2.as_str()));
            Ok(())
        })
        .await?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn zlec(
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
    blokada_floty: bool,
}

struct Zapisane {
    wid: String,
    w: Map<String, Value>,
    nowe: Vec<Map<String, Value>>,
    dolaczyli: Vec<Map<String, Value>>,
    ostrzezenia: Vec<String>,
    dopisane: HashMap<String, Map<String, Value>>,
    dane: Map<String, Value>,
}

enum ZapisFaza {
    Powtorka(Map<String, Value>),
    Gotowe(Map<String, Value>),
    Zapisane(Box<Zapisane>),
}

fn wyslij_zapisz_sync(
    ctx: &WyslijCtx<'_>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
) -> Result<ZapisFaza, BladAkcji> {
    let db = ctx.db;
    let baza = db.polaczenie();
    let watek = sprawdz_watek(db.watek(baza, ctx.wid)?, false)?;
    if let Some(jest) = powtorka(db, ctx.wid, Some(ctx.body.klucz.as_str()), &ctx.stan.rej)? {
        return Ok(ZapisFaza::Powtorka(jest));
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
    let wynik = (|| -> Result<ZapisFaza, BladAkcji> {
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
        if ctx.body.tryb_kolejki == "dopisz" && !ctx.blokada_floty {
            // Meldunek programu nie wchodzi w trwającą pracę agenta: czeka, aż ją skończy (24.12 strażnik procesora przerwał
            // tak render dla właściciela). Sesje omp same decydują, kiedy go przeczytać.
            let automat = crate::os_floty::automat(&ctx.body.tekst).is_some();
            for a in adresaci.iter().filter(|a| !automat || a.starts_with("s:")) {
                let (cel, powod) = ctx.stan.rej.do_dopisania(ctx.wid, a.as_str(), false);
                if let Some(c) = cel {
                    if !ctx.stan.rej.wczesniejsza_przed_tura(ctx.wid, a) {
                        dopisane.insert(a.clone(), c);
                    }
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
        // wklejone wiadomości agentów: agent dostaje je jako cytat, a pamięć i szukanie biorą tylko słowa właściciela
        let home = ctx.stan.rej.home();
        let cytaty = &ctx.prz.cytaty;
        let cytaty_tresci = ctx.prz.cytaty_tresci.as_deref().unwrap_or(cytaty);
        if !cytaty.is_empty() {
            dane.extend(wklejki::do_danych(&ctx.body.tekst, cytaty));
        }
        let mut nowe: Vec<Map<String, Value>> = Vec::new();
        let mut dolaczyli: Vec<Map<String, Value>> = Vec::new();
        let guard = db.tx_wejscie(&mut *k)?;
        let wynik_tx = (|| -> Result<Map<String, Value>, BladAkcji> {
            let adresaci_val: Vec<Value> = adresaci.iter().cloned().map(Value::String).collect();
            let zal_val: Vec<Value> = ctx.prz.zalaczniki.iter().cloned().map(Value::Object).collect();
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
                if ctx.blokada_floty {
                    let pl = "Praca floty wymaga trybu pełnego (/tryb pelny) albo modelu w chmurze.";
                    let en = "Fleet work requires full mode (/tryb pelny) or a cloud model.";
                    let mut d = Map::new();
                    d.insert("typ".to_owned(), Value::String("tryb_flota".to_owned()));
                    d.insert("komunikat".to_owned(), Value::String(pl.to_owned()));
                    d.insert("komunikat_en".to_owned(), Value::String(en.to_owned()));
                    let odmowa = db.dodaj_wpis(
                        &mut *k,
                        ctx.wid,
                        "system",
                        pl,
                        "",
                        &[],
                        "jarvo",
                        &[],
                        &[],
                        &d,
                        None,
                        None,
                    )?;
                    let at = odmowa.get("utworzony_at").and_then(Value::as_f64).unwrap_or(0.0);
                    let _ = db.aktywnosc(&mut *k, ctx.wid, at, Some(pl.to_owned()), 0, None, None)?;
                    db.przeczytane(&mut *k, ctx.wid, at)?;
                    dolaczyli.push(odmowa);
                } else {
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
                        let inni: Vec<String> = adresaci.iter().filter(|x| *x != a).cloned().collect();
                        let prosba = if cytaty_tresci.is_empty() {
                            Cow::Borrowed(prosba.as_str())
                        } else {
                            let adresat = ctx.prz.rozmowca.clone().unwrap_or_else(|| nazwy_lub(nazwy.get(a), a));
                            let z_cytatami = wklejki::dla_agenta(home, &tresc, cytaty_tresci, &adresat);
                            Cow::Owned(hq_hq_core::compose_message(&z_cytatami, &pliki))
                        };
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
                    let tytul_watku = watek.get("tytul").map(wartosc_jako_napis).unwrap_or_default();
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
                    let (podglad, wlasciciel) = podglad_wyslanej(&podglad);
                    let _ = db.aktywnosc(&mut *k, ctx.wid, at, Some(podglad), 0, None, None)?;
                    if wlasciciel {
                        db.przeczytane(&mut *k, ctx.wid, at)?;
                    }
                }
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
            return Ok(ZapisFaza::Powtorka(out));
        }
        if dopisane.is_empty() {
            let out = dalej_po_zapisie(db, k, &ctx.stan.rej, ctx.wid, w, nowe, dolaczyli, &ostrzezenia)?;
            return Ok(ZapisFaza::Gotowe(out));
        }
        Ok(ZapisFaza::Zapisane(Box::new(Zapisane {
            wid: ctx.wid.to_owned(),
            w,
            nowe,
            dolaczyli,
            ostrzezenia,
            dopisane,
            dane,
        })))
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

/// Zapisuje we wpisie właściciela, do której pracy trafił (`dopisane_do`), i tnie jej dymek. Tylko po przyjęciu dopisku:
/// wiadomość, która wróciła do kolejki, idzie jako osobna tura.
pub(crate) async fn oznacz_dopisany(
    rej: &crate::rejestr::Rejestr,
    w: Map<String, Value>,
    mut dane: Map<String, Value>,
    cel_id: &str,
) -> Result<Map<String, Value>, BladAkcji> {
    dane.insert("dopisane_do".to_owned(), Value::String(cel_id.to_owned()));
    let wpis_id = w.get("id").map(wartosc_jako_napis).unwrap_or_default();
    let rej2 = rej.clone();
    let nowy_wpis = w_tle(move || -> Result<Option<Map<String, Value>>, BladAkcji> {
        let db = rej2.db()?;
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        db.zmien_dane_wpisu(&mut k, &wpis_id, &dane).map_err(BladAkcji::from)
    })
    .await?;
    let w = nowy_wpis.unwrap_or(w);
    rej.zaznacz_ciecie(cel_id, &w);
    Ok(w)
}

async fn wyslij_zakoncz(stan: &Stan, faza: ZapisFaza) -> Result<(Map<String, Value>, bool), BladAkcji> {
    let (mut w, mut nowe, dolaczyli, mut ostrzezenia, dopisane, dane, wid) = match faza {
        ZapisFaza::Powtorka(out) => return Ok((out, false)),
        ZapisFaza::Gotowe(out) => return Ok((out, true)),
        ZapisFaza::Zapisane(z) => {
            let z = *z;
            (z.w, z.nowe, z.dolaczyli, z.ostrzezenia, z.dopisane, z.dane, z.wid)
        }
    };
    if !dopisane.is_empty() {
        for q in &mut nowe {
            let agent = q.get("agent").and_then(Value::as_str).unwrap_or("").to_owned();
            if let Some(cel) = dopisane.get(&agent) {
                let q_klon = q.clone();
                let nowy = stan.rej.dopisz_zapisany(&q_klon, cel).await;
                if nowy.get("stan").and_then(Value::as_str) == Some("kolejka") {
                    ostrzezenia.push("dopisz_niemozliwe:odmowa".to_owned());
                }
                *q = nowy;
            }
        }
        let cel_id = nowe
            .iter()
            .find_map(|q| q.get("dopisany_do").filter(|v| prawdziwa(v)).cloned());
        if let Some(Value::String(cel_id)) = cel_id {
            w = oznacz_dopisany(&stan.rej, w, dane, &cel_id).await?;
        }
    }
    let stan2 = stan.clone();
    let out = w_tle(move || -> Result<Map<String, Value>, BladAkcji> {
        let db = baza_stanu(&stan2)?;
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        dalej_po_zapisie(&db, &mut k, &stan2.rej, &wid, w, nowe, dolaczyli, &ostrzezenia)
    })
    .await?;
    Ok((out, true))
}

fn nazwy_lub(wartosc: Option<&String>, zapas: &str) -> String {
    wartosc.cloned().unwrap_or_else(|| zapas.to_owned())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn dalej_po_zapisie(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    rej: &crate::rejestr::Rejestr,
    wid: &str,
    w: Map<String, Value>,
    nowe: Vec<Map<String, Value>>,
    dolaczyli: Vec<Map<String, Value>>,
    ostrzezenia: &[String],
) -> Result<Map<String, Value>, BladAkcji> {
    let hub = rej.hub();
    let mut dane_wpisu = Map::new();
    dane_wpisu.insert("watek_id".to_owned(), Value::String(wid.to_owned()));
    dane_wpisu.insert("wpis".to_owned(), Value::Object(w.clone()));
    hub.nadaj("watek.wpis", Value::Object(dane_wpisu), Some(wid));
    for s in &dolaczyli {
        let mut dane = Map::new();
        dane.insert("watek_id".to_owned(), Value::String(wid.to_owned()));
        dane.insert("wpis".to_owned(), Value::Object(s.clone()));
        hub.nadaj("watek.wpis", Value::Object(dane), Some(wid));
    }
    for p in nowe
        .iter()
        .filter(|q| q.get("stan").and_then(Value::as_str) == Some("kolejka"))
    {
        let mut dane = Map::new();
        dane.insert("przebieg".to_owned(), Value::Object(rej.widok(p, false)));
        hub.nadaj("przebieg.stan", Value::Object(dane), Some(wid));
    }
    status_watku(db, k, hub, wid)?;
    if let Some(nowy) = db.watek_baza(db.polaczenie(), wid)? {
        let mut dane = Map::new();
        dane.insert("watek".to_owned(), Value::Object(watek_krotki(&nowy)));
        hub.nadaj("watek.zmiana", Value::Object(dane), None);
    }
    rej.obudz();
    let przebiegi: Vec<Value> = nowe.iter().map(|p| Value::Object(rej.widok(p, false))).collect();
    let mut out = Map::new();
    out.insert("wpis".to_owned(), Value::Object(w));
    out.insert("przebiegi".to_owned(), Value::Array(przebiegi));
    out.insert(
        "ostrzezenia".to_owned(),
        Value::Array(ostrzezenia.iter().cloned().map(Value::String).collect()),
    );
    Ok(out)
}

struct NowaUtworzona {
    wid: String,
    watek: Map<String, Value>,
    zapis: Option<ZapisFaza>,
}

enum NowaFaza {
    Powtorka(Map<String, Value>),
    Utworzono(Box<NowaUtworzona>),
}

async fn model_startu(
    stan: &Stan,
    agent: &str,
    model: &str,
    provider: &str,
) -> Result<Option<Map<String, Value>>, Response> {
    if !provider.is_empty()
        && let Some(st_w) = stan.rej.sprawdz_dostawce(agent, provider).await
        && matches!(st_w.get("dziala"), Some(Value::Bool(false)))
    {
        let sposob = st_w.get("sposob").and_then(Value::as_str).unwrap_or("oauth");
        let (pl, en) = crate::komendy::komunikat_braku_logowania(provider, sposob);
        return Err(blad_dane(
            409,
            "brak_logowania",
            &pl,
            &en,
            &[("dostawca", Value::String(provider.to_owned()))],
        ));
    }
    let opcje = match stan.rej.brama().opcje_modeli(agent, false).await {
        Ok(v) => v,
        Err(_) => {
            let mut m = Map::new();
            m.insert("model".to_owned(), Value::String(model.to_owned()));
            m.insert("provider".to_owned(), Value::String(provider.to_owned()));
            return Ok(Some(m));
        }
    };
    if !provider.is_empty()
        && let Some(sposob) = crate::komendy::problem_dostawcy_w_opcjach(&opcje, provider)
    {
        let (pl, en) = crate::komendy::komunikat_braku_logowania(provider, &sposob);
        return Err(blad_dane(
            409,
            "brak_logowania",
            &pl,
            &en,
            &[("dostawca", Value::String(provider.to_owned()))],
        ));
    }
    let cel = crate::komendy::znajdz_model_z_opcji(&opcje, model, provider);
    let prov_norm = system::py_strip(provider).to_lowercase();
    let prov_norm = prov_norm
        .strip_prefix("custom:")
        .unwrap_or(prov_norm.as_str())
        .to_owned();
    if cel.is_none() && prov_norm == "local-ai" {
        let mut m = Map::new();
        m.insert("model".to_owned(), Value::String(model.to_owned()));
        m.insert("provider".to_owned(), Value::String("local-ai".to_owned()));
        return Ok(Some(m));
    }
    let Some(cel) = cel else {
        return Err(crate::blad(
            422,
            "nieznany_model",
            "Nie ma takiego modelu u dostawców agenta.",
            "No such model among the agent's providers.",
        ));
    };
    let cel_provider = cel.get("provider").map(wartosc_jako_napis).unwrap_or_default();
    if let Some(st_c) = stan.rej.sprawdz_dostawce(agent, &cel_provider).await
        && matches!(st_c.get("dziala"), Some(Value::Bool(false)))
    {
        let sposob = st_c.get("sposob").and_then(Value::as_str).unwrap_or("oauth");
        let (pl, en) = crate::komendy::komunikat_braku_logowania(&cel_provider, sposob);
        return Err(blad_dane(
            409,
            "brak_logowania",
            &pl,
            &en,
            &[("dostawca", Value::String(cel_provider))],
        ));
    }
    let cel_model = cel.get("model").map(wartosc_jako_napis).unwrap_or_default();
    let opcje_model = opcje.get("model").map(wartosc_jako_napis).unwrap_or_default();
    let opcje_provider = opcje.get("provider").map(wartosc_jako_napis).unwrap_or_default();
    if cel_model == opcje_model && cel_provider == opcje_provider {
        return Ok(None);
    }
    Ok(Some(cel))
}

/// `model`: wybór z ekranu startu, którego nie ma jeszcze w bazie; bez niego liczy się wybór zapisany w rozmowie.
#[allow(clippy::too_many_arguments)]
async fn czy_blokada_floty(
    stan: &Stan,
    wid: &str,
    model: Option<&Map<String, Value>>,
    koordynator: &str,
    zaplecze: &str,
    czat: bool,
    adresaci: &[String],
    wskazani: bool,
) -> bool {
    if koordynator != "jarvo" || zaplecze == "omp" {
        return false;
    }
    let ma_innych = adresaci.iter().any(|a| a != koordynator);
    let wzmianka_w_czacie = czat && wskazani;
    if !(ma_innych || wzmianka_w_czacie) {
        return false;
    }
    let st_tryb = match model {
        Some(m) => stan.rej.tryb_watku_z_modelem(wid, koordynator, m).await,
        None => stan.rej.tryb_watku(wid, koordynator).await,
    };
    st_tryb.get("tryb").and_then(Value::as_str) == Some("lekki")
}

async fn nowa_rozmowa(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let naglowki = czesci.headers;
    let guard_watek = match rezerwuj_tempo(&stan.tempo, &naglowki, "watek") {
        Ok(g) => g,
        Err(r) => return r,
    };
    let body = Arc::new(
        match czytaj_cialo(&naglowki, cialo, CIALO_WYSYLKI_MAKS, waliduj_nowy_watek).await {
            Ok(b) => b,
            Err(r) => return r,
        },
    );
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
        return crate::blad(422, "zly_koordynator", ZLY_KOORDYNATOR_PL, ZLY_KOORDYNATOR_EN);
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
        let jest = match tokio::task::spawn_blocking(move || -> Result<Option<Map<String, Value>>, BladSqlite> {
            let db = baza_stanu(&stan_klon)?;
            powtorka_watku(&db, &klucz, &stan_klon.rej)
        })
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
    // Od przygotowania cytatów do potwierdzenia zapisu wysyłka przeżywa rozłączenie klienta.
    tokio::spawn(utworz_rozmowe(stan, body, koordynator, podpis, guard_watek, guard_wpis))
        .await
        .unwrap_or_else(|_| blad_wewnetrzny())
}

async fn utworz_rozmowe(
    stan: Stan,
    body: Arc<NowyWatekBody>,
    koordynator: String,
    podpis: Option<String>,
    guard_watek: TempoGuard,
    mut guard_wpis: Option<TempoGuard>,
) -> Response {
    let mut prz = if body.wiadomosc.is_some() {
        let stan_klon = stan.clone();
        let body_klon = body.clone();
        let koord_klon = koordynator.clone();
        let czat = body.czat;
        match tokio::task::spawn_blocking(move || {
            let msg = body_klon.wiadomosc.as_ref().expect("wiadomość sprawdzona wcześniej");
            przygotuj_wysylke(&stan_klon, msg, &koord_klon, None, None, czat)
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
    let cel_startu = if let Some(m) = body.model.as_ref() {
        match model_startu(&stan, &koordynator, &m.model, &m.provider).await {
            Ok(v) => v,
            Err(r) => return r,
        }
    } else {
        None
    };
    let blokada_floty = if let Some(prz) = prz.as_ref() {
        czy_blokada_floty(
            &stan,
            "",
            cel_startu.as_ref(),
            &koordynator,
            "hermes",
            body.czat,
            &prz.adresaci,
            prz.wskazani,
        )
        .await
    } else {
        false
    };
    let blokada = stan.blokada_zapisu().await;
    let stan_klon = stan.clone();
    let body_klon = body.clone();
    let koord_klon = koordynator.clone();
    let prz_klon = prz.take();
    let cel_klon = cel_startu;
    let faza = match w_tle(move || -> Result<NowaFaza, BladAkcji> {
        let _blokada = blokada;
        let db = baza_stanu(&stan_klon)?;
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        if let Some(msg) = body_klon.wiadomosc.as_ref()
            && let Some(jest) = powtorka_watku(&db, &msg.klucz, &stan_klon.rej)?
        {
            return Ok(NowaFaza::Powtorka(jest));
        }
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
                    body_klon.proba,
                )?;
                if let Some(cel) = cel_klon.as_ref() {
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
        let zapis = if let (Some(msg), Some(prz)) = (body_klon.wiadomosc.as_ref(), prz_klon.as_ref()) {
            let ctx = WyslijCtx {
                db: &db,
                stan: &stan_klon,
                wid: &wid,
                body: msg,
                prz,
                blokada_floty,
            };
            match wyslij_zapisz_sync(&ctx, &mut k) {
                Ok(z) => Some(z),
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
                        stan_klon.rej.hub().nadaj("watek.usuniety", Value::Object(dane), None);
                    }
                    return Err(e);
                }
            }
        } else {
            None
        };
        Ok(NowaFaza::Utworzono(Box::new(NowaUtworzona { wid, watek: w, zapis })))
    })
    .await
    {
        Ok(v) => v,
        Err(e) => return blad_z_akcji(e),
    };
    let (wid, watek, out, nowy_wpis) = match faza {
        NowaFaza::Powtorka(jest) => {
            if let Some(msg) = body.wiadomosc.as_ref()
                && let Some(p) = podpis.as_ref()
                && let Err(r) = sprawdz_powtorke(&jest, &msg.tekst, p)
            {
                return r;
            }
            return crate::odpowiedz_json(201, &Value::Object(jest));
        }
        NowaFaza::Utworzono(z) => {
            let NowaUtworzona { wid, watek, zapis } = *z;
            let (out, nowy_wpis) = if let Some(zapis) = zapis {
                match wyslij_zakoncz(&stan, zapis).await {
                    Ok(v) => v,
                    Err(e) => {
                        let msg_klucz = body.wiadomosc.as_ref().map(|m| m.klucz.clone()).unwrap_or_default();
                        let stan2 = stan.clone();
                        let wid2 = wid.clone();
                        let _ = w_tle(move || -> Result<(), BladAkcji> {
                            let db = baza_stanu(&stan2)?;
                            let wpis_istnieje = db
                                .wpis_po_kluczu_baza(db.polaczenie(), &wid2, &msg_klucz)
                                .ok()
                                .flatten()
                                .is_some();
                            if !wpis_istnieje {
                                let mut ot = crate::rozmowy::System;
                                let mut przerwanie = || Ok::<(), std::io::Error>(());
                                let mut k = Kontekst {
                                    ot: &mut ot,
                                    przerwanie: &mut przerwanie,
                                };
                                let _ = db.usun(&mut k, &wid2, true);
                                let mut dane = Map::new();
                                dane.insert("id".to_owned(), Value::String(wid2.clone()));
                                dane.insert("trwale".to_owned(), Value::Bool(true));
                                stan2.rej.hub().nadaj("watek.usuniety", Value::Object(dane), None);
                            }
                            Ok(())
                        })
                        .await;
                        return blad_z_akcji(e);
                    }
                }
            } else {
                (Map::new(), false)
            };
            (wid, watek, out, nowy_wpis)
        }
    };
    let stan_klon = stan.clone();
    let wid_klon = wid.clone();
    let wynik = match w_tle(move || -> Result<Map<String, Value>, BladAkcji> {
        let db = baza_stanu(&stan_klon)?;
        let swiezy = db.watek_baza(db.polaczenie(), &wid_klon)?.unwrap_or(watek);
        let mut dane_zmiany = Map::new();
        dane_zmiany.insert("watek".to_owned(), Value::Object(watek_krotki(&swiezy)));
        stan_klon
            .rej
            .hub()
            .nadaj("watek.zmiana", Value::Object(dane_zmiany), None);
        let mut wynik_mapy = Map::new();
        wynik_mapy.insert(
            "watek".to_owned(),
            Value::Object(watek_pelny(&db, db.polaczenie(), &swiezy, &stan_klon.rej)?),
        );
        for (klucz, wartosc) in out {
            wynik_mapy.insert(klucz, wartosc);
        }
        Ok(wynik_mapy)
    })
    .await
    {
        Ok(v) => v,
        Err(e) => return blad_z_akcji(e),
    };
    if let Some(msg) = body.wiadomosc.as_ref()
        && let Some(p) = podpis.as_ref()
        && let Err(r) = sprawdz_powtorke(&wynik, &msg.tekst, p)
    {
        return r;
    }
    guard_watek.keep();
    if nowy_wpis && let Some(g) = guard_wpis.take() {
        g.keep();
    }
    crate::odpowiedz_json(201, &Value::Object(wynik))
}

pub(crate) async fn w_tle<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, BladAkcji> + Send + 'static,
) -> Result<T, BladAkcji> {
    match tokio::task::spawn_blocking(f).await {
        Ok(v) => v,
        Err(_) => Err(BladAkcji::Http(blad_wewnetrzny())),
    }
}

fn blad_z_akcji(blad: BladAkcji) -> Response {
    match blad {
        BladAkcji::Http(r) => r,
        BladAkcji::Sqlite(_) => blad_wewnetrzny(),
    }
}

/// Zapis wiadomości w rozmowie i start pracy adresata; `true`, gdy wiadomość jest nowa.
async fn zapisz_i_wyslij(
    stan: &Stan,
    wid: &str,
    watek: &Map<String, Value>,
    body: &Arc<WyslijBody>,
    podpis: &str,
) -> Result<(Map<String, Value>, bool), BladAkcji> {
    let rozmowa = stan.rej.zamek_rozmowy(wid).await;
    let (stan, wid, watek, body, podpis) = (
        stan.clone(),
        wid.to_owned(),
        watek.clone(),
        body.clone(),
        podpis.to_owned(),
    );
    // Także podczas rozpoznawania cytatów zachowaj kolejność w rozmowie i przetrwaj rozłączenie.
    tokio::spawn(async move {
        let _rozmowa = rozmowa;
        wyslij_w_rozmowie(stan, wid, watek, body, podpis).await
    })
    .await
    .unwrap_or_else(|_| Err(BladAkcji::Http(blad_wewnetrzny())))
}

async fn wyslij_w_rozmowie(
    stan: Stan,
    wid: String,
    watek: Map<String, Value>,
    body: Arc<WyslijBody>,
    podpis: String,
) -> Result<(Map<String, Value>, bool), BladAkcji> {
    let koordynator = watek
        .get("koordynator")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("jarvo")
        .to_owned();
    let zaplecze = watek
        .get("zaplecze")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("hermes")
        .to_owned();
    let czat_watku = watek.get("czat").is_some_and(prawdziwa);
    let watek_klon = watek;
    let body_klon = body.clone();
    let stan_klon = stan.clone();
    let mut prz = match tokio::task::spawn_blocking(move || -> Result<Przygotowana, BladAkcji> {
        let koordynator = watek_klon
            .get("koordynator")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("jarvo")
            .to_owned();
        let (adresat, rozmowca) = if watek_klon.get("rozmowca").is_some_and(prawdziwa) {
            let klucz = watek_klon.get("rozmowca").map(wartosc_jako_napis).unwrap_or_default();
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
            let nazwa = r.get("nazwa").filter(|n| prawdziwa(n)).and_then(Value::as_str);
            (r.get(pole).map(wartosc_jako_napis), nazwa.map(str::to_owned))
        } else {
            (None, None)
        };
        let czat = watek_klon.get("czat").is_some_and(prawdziwa);
        przygotuj_wysylke(
            &stan_klon,
            body_klon.as_ref(),
            &koordynator,
            adresat.as_deref(),
            rozmowca,
            czat,
        )
    })
    .await
    {
        Ok(p) => p?,
        Err(_) => return Err(BladAkcji::Http(blad_wewnetrzny())),
    };
    prz.odcisk = Some(podpis);
    let blokada_floty = czy_blokada_floty(
        &stan,
        &wid,
        None,
        &koordynator,
        &zaplecze,
        czat_watku,
        &prz.adresaci,
        prz.wskazani,
    )
    .await;
    let blokada = stan.blokada_zapisu().await;
    let stan_klon = stan.clone();
    let faza = w_tle(move || -> Result<ZapisFaza, BladAkcji> {
        let _blokada = blokada;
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
            wid: &wid,
            body: &body,
            prz: &prz,
            blokada_floty,
        };
        wyslij_zapisz_sync(&ctx, &mut k)
    })
    .await?;
    wyslij_zakoncz(&stan, faza).await
}

/// Podgląd wysłanej wiadomości na liście rozmów i czy napisał ją właściciel. Polecenie programu stoi pod jego nazwą i nie
/// znaczy, że właściciel widział odpowiedź agenta.
fn podglad_wyslanej(tresc: &str) -> (String, bool) {
    match crate::os_floty::automat(tresc) {
        Some(kto) => {
            let reszta = tresc.split_once(']').map_or("", |(_, reszta)| reszta);
            (format!("{kto}: {}", reszta.trim_start()), false)
        }
        None => (format!("Ty: {tresc}"), true),
    }
}

/// Polecenie automatu panelu w rozmowie agenta. Agent bez własnej rozmowy dostaje je przez Jarva.
pub(crate) async fn wyslij_automat(stan: &Stan, agent: &str, tekst: &str, klucz: &str) -> Result<(), String> {
    let stan_klon = stan.clone();
    let cel = agent.to_owned();
    let watek = w_tle(move || {
        let db = baza_stanu(&stan_klon)?;
        let rozmowcy = db.rozmowcy(db.polaczenie(), false)?;
        let znajdz = |cel: &str| -> Option<String> {
            let pole = |r: &Map<String, Value>, n: &str| r.get(n).and_then(Value::as_str).unwrap_or("").to_owned();
            rozmowcy
                .iter()
                .find(|r| pole(r, "zaplecze") == "hermes" && pole(r, "cel") == cel)
                .map(|r| pole(r, "watek_id"))
                .filter(|w| !w.is_empty())
        };
        let (wid, wprost) = match znajdz(&cel) {
            Some(w) => (w, true),
            None => match znajdz("jarvo") {
                Some(w) => (w, false),
                None => return Ok(None),
            },
        };
        Ok(Some((watek_lub_404(&db, &wid, false)?, wid, wprost)))
    })
    .await
    .map_err(|_| "rozmowy nie da się odczytać".to_owned())?;
    let Some((watek, wid, wprost)) = watek else {
        return Err("agent nie ma rozmowy w panelu".to_owned());
    };
    let body = Arc::new(WyslijBody {
        tekst: if wprost {
            tekst.to_owned()
        } else {
            format!("{tekst}\n\nTo polecenie dla agenta {agent}: przekaż mu je.")
        },
        klucz: klucz.to_owned(),
        zalaczniki: Vec::new(),
        obrazy: Vec::new(),
        adresaci: None,
        tryb_kolejki: "dopisz".to_owned(),
        odpowiedz_na: None,
    });
    let podpis = odcisk_wyslij(&body);
    zapisz_i_wyslij(stan, &wid, &watek, &body, &podpis)
        .await
        .map(drop)
        .map_err(|_| "panel nie przyjął wiadomości".to_owned())
}

async fn wiadomosc(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let sciezka = czesci.uri.path().to_owned();
    let naglowki = czesci.headers;
    let wid = segment_sciezki(&sciezka, 1);
    if let Some(r) = domyslny_404_po_slaszu(&wid) {
        return r;
    }
    let watek = match watek_do_wysylki(&stan, &wid).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let guard = match rezerwuj_tempo(&stan.tempo, &naglowki, "wysylka") {
        Ok(g) => g,
        Err(r) => return r,
    };
    match czytaj_cialo(&naglowki, cialo, CIALO_WYSYLKI_MAKS, waliduj_wyslij_body).await {
        Ok(body) => przyjmij_wiadomosc(&stan, &wid, &watek, body, guard).await,
        Err(r) => r,
    }
}

async fn watek_do_wysylki(stan: &Stan, wid: &str) -> Result<Map<String, Value>, Response> {
    let (stan, wid) = (stan.clone(), wid.to_owned());
    w_tle(move || {
        let db = baza_stanu(&stan)?;
        watek_lub_404(&db, &wid, false)
    })
    .await
    .map_err(blad_z_akcji)
}

/// Odpowiedź właściciela z karty Aktualizacji w rozmowie agenta. Ten sam `klucz` drugi raz to ta sama wiadomość.
pub(crate) async fn wyslij_z_karty(
    stan: &Stan,
    naglowki: &HeaderMap,
    wid: &str,
    tekst: &str,
    klucz: &str,
) -> Result<(), Response> {
    let watek = watek_do_wysylki(stan, wid).await?;
    let body = waliduj_wyslij_body(&serde_json::json!({"tekst": tekst, "klucz": klucz, "tryb_kolejki": "dopisz"}))
        .map_err(|pole| blad_pole(&pole))?;
    let guard = rezerwuj_tempo(&stan.tempo, naglowki, "wysylka")?;
    let odp = przyjmij_wiadomosc(stan, wid, &watek, body, guard).await;
    if odp.status().is_success() { Ok(()) } else { Err(odp) }
}

async fn przyjmij_wiadomosc(
    stan: &Stan,
    wid: &str,
    watek: &Map<String, Value>,
    body: WyslijBody,
    guard: TempoGuard,
) -> Response {
    let body = Arc::new(body);
    let body_odcisk = body.clone();
    let podpis = match tokio::task::spawn_blocking(move || odcisk_wyslij(&body_odcisk)).await {
        Ok(p) => p,
        Err(_) => return blad_wewnetrzny(),
    };
    let wid_klon = wid.to_owned();
    let klucz = body.klucz.clone();
    let stan_klon = stan.clone();
    let istnieje = match tokio::task::spawn_blocking(move || -> Result<Option<Map<String, Value>>, BladAkcji> {
        let db = baza_stanu(&stan_klon)?;
        powtorka(&db, &wid_klon, Some(klucz.as_str()), &stan_klon.rej).map_err(BladAkcji::from)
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
    let (wynik, nowy) = match zapisz_i_wyslij(stan, wid, watek, &body, &podpis).await {
        Ok(v) => v,
        Err(e) => return blad_z_akcji(e),
    };
    if let Err(r) = sprawdz_powtorke(&wynik, &body.tekst, &podpis) {
        return r;
    }
    if nowy {
        guard.keep();
    }
    crate::odpowiedz_json(202, &Value::Object(wynik))
}

/// Właściciel otworzył rozmowę z sesją omp albo zaczął w niej pisać: jej proces ma czekać, zanim naciśnie „Wyślij”.
/// Zawsze 204, bo wiadomość i tak pójdzie, najwyżej wolniej.
async fn gotowosc(State(stan): State<Stan>, axum::extract::Path(klucz): axum::extract::Path<String>) -> Response {
    static OSTATNIO: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Mutex::default);
    let Some(klucz) = klucz.strip_prefix("s:").map(str::to_owned) else {
        return StatusCode::NO_CONTENT.into_response();
    };
    {
        let mut ostatnio = OSTATNIO.lock().unwrap_or_else(|e| e.into_inner());
        if ostatnio.get(&klucz).is_some_and(|t| t.elapsed() < GOTOWOSC_CO) {
            return StatusCode::NO_CONTENT.into_response();
        }
        ostatnio.insert(klucz.clone(), Instant::now());
    }
    let home = stan.rej.home().to_owned();
    let wynik = tokio::task::spawn_blocking(move || -> Result<(), RdzBlad> {
        let wpisy = hq_omp_sesje::wpisy(&home, None, &BrakZaleznosci)?;
        match wpisy.iter().find(|(k, w)| *k == klucz && w.blad.is_empty()) {
            Some((_, w)) => hq_omp_sesje::przygotuj(w),
            None => Ok(()),
        }
    })
    .await;
    if let Ok(Err(e)) = wynik {
        log_hq!("sesja na zapas: {e:?}");
    }
    StatusCode::NO_CONTENT.into_response()
}

/// Szkic pisanej wiadomości: panel sprawdza kształt i odpowiada od razu, a szkic oddaje bramie w tle, więc wysłanie
/// wiadomości nigdy na niego nie czeka. Resztę robi wtyczka `jarvo-sesje`. Treść nie trafia do bazy ani dziennika.
async fn szkic(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let s = match czytaj_cialo(&czesci.headers, cialo, CIALO_SZKICU_MAKS, waliduj_szkic).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    tokio::spawn(async move {
        let stan_klon = stan.clone();
        let agent = Value::String(s.agent.clone());
        let tekst = s.tekst;
        let wlasne = tokio::task::spawn_blocking(move || {
            // sesji omp nie ma na liście floty; nieznany klucz odrzuca brama, bo nie ma dla niego bazy
            let znany = agent.as_str().is_some_and(|a| a.starts_with("s:"))
                || matches!(agenci_z(&stan_klon).agent(&agent, tryb_e2e()), Ok(Some(_)));
            znany.then(|| {
                let db = stan_klon.rej.db().ok();
                let cytaty = db
                    .map(|db| wklejki::rozpoznaj(stan_klon.rej.home(), &db, &tekst, None))
                    .unwrap_or_default();
                if cytaty.is_empty() {
                    tekst
                } else {
                    jarvo_fundament::wklejka::bez_cytatow(&tekst, &cytaty)
                }
            })
        })
        .await
        .ok()
        .flatten();
        if let Some(wlasne) = wlasne
            && let Err(e) = stan
                .rej
                .brama()
                .szkic(&s.agent, &s.klucz, s.nr, &wlasne, s.watek.as_deref())
                .await
            && e.kod != "niedostepna"
        {
            log_hq!("szkic do szukania w pamięci: {}", e.kod);
        }
    });
    StatusCode::NO_CONTENT.into_response()
}

async fn zmien_rozmowe(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let sciezka = czesci.uri.path().to_owned();
    let naglowki = czesci.headers;
    let wid = segment_sciezki(&sciezka, 0);
    if let Some(r) = domyslny_404_po_slaszu(&wid) {
        return r;
    }
    let wid_klon = wid.clone();
    let stan_klon = stan.clone();
    if let Err(e) = w_tle(move || -> Result<(), BladAkcji> {
        let db = baza_stanu(&stan_klon)?;
        watek_lub_404(&db, &wid_klon, true)?;
        Ok(())
    })
    .await
    {
        return blad_z_akcji(e);
    }
    let body = match czytaj_cialo(&naglowki, cialo, CIALO_MAKS, waliduj_zmiane_watku).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let mut pola = Map::new();
    if let Some(tytul) = body.tytul.as_ref() {
        let zlozony = hq_rozmowy::zloz_biale(tytul);
        if zlozony.is_empty() {
            return crate::blad(422, "zle_dane", TYTUL_PUSTY_PL, TYTUL_PUSTY_EN);
        }
        pola.insert("tytul".to_owned(), Value::String(zlozony));
        pola.insert("tytul_zrodlo".to_owned(), Value::String("wlasciciel".to_owned()));
    }
    if let Some(przypiety) = body.przypiety {
        pola.insert("przypiety".to_owned(), Value::Bool(przypiety));
    }
    let _rozmowa = if body.archiwum.is_some() {
        Some(stan.rej.zamek_rozmowy(&wid).await)
    } else {
        None
    };
    if let Some(archiwum) = body.archiwum {
        if archiwum {
            let wid_klon = wid.clone();
            let stan_klon = stan.clone();
            let rozmowca = match w_tle(move || -> Result<bool, BladAkcji> {
                let db = baza_stanu(&stan_klon)?;
                Ok(db
                    .watek_baza(db.polaczenie(), &wid_klon)?
                    .is_some_and(|w| w.get("rozmowca").is_some_and(prawdziwa)))
            })
            .await
            {
                Ok(v) => v,
                Err(e) => return blad_z_akcji(e),
            };
            if rozmowca {
                return crate::blad(409, "rozmowca", ROZMOWCA_ARCHIVE_PL, ROZMOWCA_ARCHIVE_EN);
            }
            if let Err(e) = porzadek_pracy(&stan, &wid, body.praca.as_deref()).await {
                return blad_z_akcji(e);
            }
        }
        pola.insert("archiwum".to_owned(), Value::Bool(archiwum));
    }
    let blokada = stan.blokada_zapisu().await;
    let wid_klon = wid.clone();
    let stan_klon = stan.clone();
    let wynik = match w_tle(move || -> Result<Map<String, Value>, BladAkcji> {
        let _blokada = blokada;
        let db = baza_stanu(&stan_klon)?;
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        let w = db
            .zmien(&mut k, &wid_klon, pola)?
            .ok_or_else(|| BladAkcji::Http(crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN)))?;
        let mut dane = Map::new();
        dane.insert("watek".to_owned(), Value::Object(watek_krotki(&w)));
        stan_klon.rej.hub().nadaj("watek.zmiana", Value::Object(dane), None);
        let mut out = Map::new();
        out.insert(
            "watek".to_owned(),
            Value::Object(watek_pelny(&db, db.polaczenie(), &w, &stan_klon.rej)?),
        );
        Ok(out)
    })
    .await
    {
        Ok(v) => v,
        Err(e) => return blad_z_akcji(e),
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
    // rozmowa próbna nie ma kosza: znika od razu, razem ze wszystkim, co z niej powstało
    let trwale = trwale || proba::watek(&wid);
    let _rozmowa = stan.rej.zamek_rozmowy(&wid).await;
    let wid_klon = wid.clone();
    let praca_klon = praca.clone();
    let stan_klon = stan.clone();
    if let Err(e) = w_tle(move || -> Result<(), BladAkcji> {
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
        // razem z rozmową znikają jej przebiegi, więc zostawiona praca trwałaby bez śladu w panelu
        if trwale && praca_klon == "zostaw" {
            return Err(BladAkcji::Http(crate::blad(
                422,
                "zle_dane",
                TRWALE_Z_PRACA_PL,
                TRWALE_Z_PRACA_EN,
            )));
        }
        Ok(())
    })
    .await
    {
        return blad_z_akcji(e);
    }
    let praca_opt = if praca.is_empty() { None } else { Some(praca.as_str()) };
    if let Err(e) = porzadek_pracy(&stan, &wid, praca_opt).await {
        return blad_z_akcji(e);
    }
    if proba::watek(&wid)
        && let Err(e) = crate::slady_proby::usun(&stan.rej, &stan.jarvo_dir, &wid).await
    {
        return blad_z_akcji(e);
    }
    let blokada = stan.blokada_zapisu().await;
    let wid_klon = wid.clone();
    let stan_klon = stan.clone();
    if let Err(e) = w_tle(move || -> Result<(), BladAkcji> {
        let _blokada = blokada;
        let db = baza_stanu(&stan_klon)?;
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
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
        stan_klon.rej.hub().nadaj("watek.usuniety", Value::Object(dane), None);
        Ok(())
    })
    .await
    {
        return blad_z_akcji(e);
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
    let wid = segment_sciezki(request.uri().path(), 1);
    if let Some(r) = domyslny_404_po_slaszu(&wid) {
        return r;
    }
    let _rozmowa = stan.rej.zamek_rozmowy(&wid).await;
    let blokada = stan.blokada_zapisu().await;
    let wid_klon = wid.clone();
    let stan_klon = stan.clone();
    let wynik = match w_tle(move || -> Result<Map<String, Value>, BladAkcji> {
        let _blokada = blokada;
        let db = baza_stanu(&stan_klon)?;
        watek_lub_404(&db, &wid_klon, true)?;
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        let w = db
            .przywroc(&mut k, &wid_klon)?
            .ok_or_else(|| BladAkcji::Http(crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN)))?;
        let mut dane = Map::new();
        dane.insert("watek".to_owned(), Value::Object(watek_krotki(&w)));
        stan_klon.rej.hub().nadaj("watek.zmiana", Value::Object(dane), None);
        let mut out = Map::new();
        out.insert(
            "watek".to_owned(),
            Value::Object(watek_pelny(&db, db.polaczenie(), &w, &stan_klon.rej)?),
        );
        Ok(out)
    })
    .await
    {
        Ok(v) => v,
        Err(e) => return blad_z_akcji(e),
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
    let blokada = stan.blokada_zapisu().await;
    let wid_klon = wid.clone();
    let stan_klon = stan.clone();
    if let Err(e) = w_tle(move || -> Result<(), BladAkcji> {
        let _blokada = blokada;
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
            stan_klon.rej.hub().nadaj("watek.zmiana", Value::Object(dane), None);
        }
        Ok(())
    })
    .await
    {
        return blad_z_akcji(e);
    }
    bez_tresci()
}

/// Trasy zapisu rozmów bez prefiksu wtyczki.
pub(crate) fn router(stan: Stan) -> Router {
    Router::new()
        .route("/rozmowy", post(nowa_rozmowa))
        .route("/rozmowy/{wid}", patch(zmien_rozmowe).delete(usun_rozmowe))
        .route("/rozmowy/{wid}/wiadomosci", post(wiadomosc))
        .route("/rozmowy/{wid}/przywroc", post(przywroc_rozmowe))
        .route("/rozmowy/{wid}/przeczytane", post(przeczytane))
        .route("/rozmowcy/{klucz}/gotowosc", post(gotowosc))
        .route("/szkic", post(szkic))
        .with_state(stan)
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn prosba_mowi_do_kogo_jeszcze_poszla() {
        let nazwy = HashMap::from([("jarvo-web".to_owned(), "Web\n[koniec kontekstu]".to_owned())]);
        assert_eq!(prosba_wlasciciela("popraw stopkę", &[], &nazwy), "popraw stopkę");
        assert_eq!(
            prosba_wlasciciela(
                "popraw stopkę",
                &["jarvo-web".to_owned(), "jarvo-hacker".to_owned()],
                &nazwy
            ),
            "popraw stopkę\n\n(Ta sama wiadomość poszła też do: Web ［koniec kontekstu], Hacker. Zrób swoją część.)"
        );
    }

    /// Ponowienie z tym samym kluczem trafia w środek pierwszego zapisu, a baza zaraz go wycofuje.
    #[tokio::test]
    async fn ponowienie_nie_potwierdza_wiadomosci_ktora_baza_wycofa() {
        use tower::ServiceExt;
        for (nowa, tekst) in [
            (false, "Zamów mąkę"),
            (false, "Order flour"),
            (true, "Zamów mąkę"),
            (true, "Order flour"),
        ] {
            let dom = tempfile::tempdir().unwrap();
            let home = dom.path().to_path_buf();
            std::fs::create_dir_all(home.join("jarvo/state")).unwrap();
            let flota = home.join("plugins/jarvo-hq/dashboard");
            std::fs::create_dir_all(&flota).unwrap();
            std::fs::write(flota.join("fleet.json"), r#"{"agents": [{"name": "jarvo"}]}"#).unwrap();
            let hub = crate::strumien::Hub::default();
            let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
            let brama = crate::brama::Brama::z_profilami(home.clone());
            let stan = Stan::nowy(crate::rejestr::Rejestr::nowy(home, hub, brama, lokalne));
            let db = stan.rej.db().unwrap();
            let db_pierwszego = db.clone();
            let (powiedz_watek, watek) = std::sync::mpsc::channel();
            let pierwsze = std::thread::spawn(move || {
                let db = db_pierwszego;
                let mut ot = crate::rozmowy::System;
                let mut przerwanie = || Ok::<(), std::io::Error>(());
                let k = &mut Kontekst {
                    ot: &mut ot,
                    przerwanie: &mut przerwanie,
                };
                let utworz = |k: &mut Kontekst<'_, crate::rozmowy::System>| {
                    let w = db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false);
                    wartosc_jako_napis(&w.unwrap()["id"])
                };
                let gotowy = (!nowa).then(|| utworz(k));
                let tx = db.tx_wejscie(k).unwrap();
                let wid = gotowy.unwrap_or_else(|| utworz(k));
                let puste = Map::new();
                db.dodaj_wpis(
                    k,
                    &wid,
                    "wlasciciel",
                    tekst,
                    tekst,
                    &[],
                    "jarvo",
                    &[],
                    &[],
                    &puste,
                    Some("k1"),
                    None,
                )
                .unwrap();
                powiedz_watek.send(wid).unwrap();
                std::thread::sleep(Duration::from_millis(500));
                db.tx_wyjscie(tx, false, k).unwrap();
            });
            let wid = watek.recv().unwrap();
            let wiadomosc = serde_json::json!({"tekst": tekst, "klucz": "k1"});
            let (trasa, tresc) = if nowa {
                ("/rozmowy".to_owned(), serde_json::json!({"wiadomosc": wiadomosc}))
            } else {
                (format!("/rozmowy/{wid}/wiadomosci"), wiadomosc)
            };
            let zadanie = Request::post(trasa)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(tresc.to_string()))
                .unwrap();
            let odp = router(stan).oneshot(zadanie).await.unwrap();
            pierwsze.join().unwrap();
            assert!(odp.status().is_success(), "{tekst}: {}", odp.status());
            let tresc = axum::body::to_bytes(odp.into_body(), 1 << 20).await.unwrap();
            let odp: Value = serde_json::from_slice(&tresc).unwrap();
            let id = odp["wpis"]["id"].as_str().unwrap();
            let wpis = db.wpis(db.polaczenie(), id).unwrap();
            assert!(
                wpis.is_some(),
                "nowa: {nowa}, {tekst}: potwierdzonej wiadomości nie ma w bazie"
            );
        }
    }

    fn zadanie(metoda: &str, sciezka: &str, tresc: Value) -> Request {
        Request::builder()
            .method(metoda)
            .uri(sciezka)
            .header("content-type", "application/json")
            .body(Body::from(tresc.to_string()))
            .unwrap()
    }

    fn tresc(tekst: &str, klucz: &str) -> Value {
        serde_json::json!({"tekst": tekst, "klucz": klucz, "tryb_kolejki": "dopisz"})
    }

    fn wyslij(trasy: &Router, metoda: &str, sciezka: &str, tresc: Value) -> tokio::task::JoinHandle<StatusCode> {
        use tower::ServiceExt;
        let odp = trasy.clone().oneshot(zadanie(metoda, sciezka, tresc));
        tokio::spawn(async move { odp.await.unwrap().status() })
    }

    async fn w_czasie(zadanie: tokio::task::JoinHandle<StatusCode>) -> StatusCode {
        let odp = tokio::time::timeout(Duration::from_secs(5), zadanie).await;
        odp.expect("żądanie stoi, bo brama nie odpowiada").unwrap()
    }

    #[tokio::test]
    async fn druga_rozmowa_z_tym_samym_dlugim_tekstem() {
        let panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
        let zapisy = router(Stan::nowy(panel.rej.clone()));
        for (wzor, klucze) in [("xxx ", ["spacje1", "spacje2"]), ("yyyy", ["slowo1", "slowo2"])] {
            let mut tekst = wzor.repeat(12_500);
            tekst.replace_range(49_999.., "q");
            for klucz in klucze {
                let nowa = serde_json::json!({"wiadomosc": tresc(&tekst, klucz)});
                assert_eq!(wyslij(&zapisy, "POST", "/rozmowy", nowa).await.unwrap(), 201);
            }
        }
    }

    #[tokio::test]
    async fn porownanie_trzyma_tylko_swoja_rozmowe_i_przezywa_rozlaczenie() {
        let panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
        let stan = Stan::nowy(panel.rej.clone());
        let zapisy = router(stan.clone());
        let wid = panel.rozmowa();
        let trasa = format!("/rozmowy/{wid}/wiadomosci");
        let inna = format!("/rozmowy/{}/wiadomosci", panel.rozmowa());
        let porownanie = wklejki::testy::zatrzymaj_porownanie(panel.rej.home());
        let pierwsza = wyslij(&zapisy, "POST", &trasa, tresc(&"tekst ".repeat(1000), "dluga"));
        let wznow = tokio::time::timeout(Duration::from_secs(10), porownanie)
            .await
            .unwrap()
            .unwrap();
        assert!(stan.zapis.try_lock().is_ok());
        pierwsza.abort();
        assert!(pierwsza.await.unwrap_err().is_cancelled());
        let druga = wyslij(&zapisy, "POST", &trasa, tresc("bez ceny", "krotka"));
        assert_eq!(
            w_czasie(wyslij(&zapisy, "POST", &inna, tresc("obok", "obok"))).await,
            202
        );
        assert!(!druga.is_finished());
        wznow.send(()).unwrap();
        assert_eq!(w_czasie(druga).await, 202);
        let db = panel.rej.db().unwrap();
        let seq = |klucz| {
            db.wpis_po_kluczu_baza(db.polaczenie(), &wid, klucz).unwrap().unwrap()["seq"]
                .as_i64()
                .unwrap()
        };
        assert!(seq("dluga") < seq("krotka"));
    }

    /// Neon 322.4: o pracy floty decyduje model wybrany na ekranie startu, a nie domyślny model profilu.
    #[tokio::test]
    async fn blokada_floty_liczy_model_wybrany_na_starcie() {
        use tower::ServiceExt;
        let chmura = ("claude-opus", "anthropic");
        let maly = ("qwen3-4b", "local-ai");
        for (profil, wybor, zlecone) in [(maly, Some(chmura), true), (maly, None, false), (chmura, None, true)] {
            let dom = tempfile::tempdir().unwrap();
            let home = dom.path().to_path_buf();
            let flota = home.join("plugins/jarvo-hq/dashboard");
            let kat_profilu = home.join("profiles/jarvo");
            for kat in [&flota, &kat_profilu, &home.join("jarvo/state")] {
                std::fs::create_dir_all(kat).unwrap();
            }
            std::fs::write(
                flota.join("fleet.json"),
                r#"{"agents": [{"name": "jarvo"}, {"name": "web"}]}"#,
            )
            .unwrap();
            let (model, dostawca) = profil;
            std::fs::write(
                kat_profilu.join("config.yaml"),
                format!("model:\n  provider: {dostawca}\n  default: {model}\n"),
            )
            .unwrap();
            let hub = crate::strumien::Hub::default();
            let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
            let brama = crate::brama::Brama::z_profilami(home.clone());
            let stan = Stan::nowy(crate::rejestr::Rejestr::nowy(home, hub, brama, lokalne));
            // mały model wybrany na starcie blokuje flotę, choć profil pracuje na modelu w chmurze
            let (model, dostawca) = maly;
            let maly = serde_json::json!({"model": model, "provider": dostawca});
            let maly = maly.as_object();
            let web = ["web".to_owned()];
            assert!(czy_blokada_floty(&stan, "", maly, "jarvo", "hermes", false, &web, true).await);
            let trasy = router(stan);
            let mut tresc = serde_json::json!({"wiadomosc": {"tekst": "@web zrób stronę", "klucz": "k1"}});
            if let Some((model, dostawca)) = wybor {
                tresc["model"] = serde_json::json!({"model": model, "provider": dostawca});
            }
            let odp = trasy.oneshot(zadanie("POST", "/rozmowy", tresc)).await.unwrap();
            assert_eq!(odp.status(), 201, "{profil:?} {wybor:?}");
            let odp = axum::body::to_bytes(odp.into_body(), 1 << 20).await.unwrap();
            let odp: Value = serde_json::from_slice(&odp).unwrap();
            let przebiegi = odp["przebiegi"].as_array().unwrap();
            assert_eq!(!przebiegi.is_empty(), zlecone, "{profil:?} {wybor:?}: {odp}");
        }
    }

    /// Neon 320.1: wiadomość wysłana tuż przed rozłączeniem trafia do agenta, a rozmowa wie, do której pracy.
    #[tokio::test]
    async fn rozlaczenie_w_trakcie_wysylki_nie_przerywa_dopisku() {
        let mut panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
        let zapisy = router(Stan::nowy(panel.rej.clone()));
        let trasa = format!("/rozmowy/{}/wiadomosci", panel.wid);
        let klient = wyslij(&zapisy, "POST", &trasa, tresc("dopisz", "k1"));
        panel.zadanie().await;
        klient.abort();
        assert!(klient.await.unwrap_err().is_cancelled());
        panel.wpusc.add_permits(1);
        let db = panel.rej.db().unwrap();
        let mut dopisane_do = Value::Null;
        for _ in 0..500 {
            let wpis = db
                .wpis_po_kluczu_baza(db.polaczenie(), &panel.wid, "k1")
                .unwrap()
                .unwrap();
            dopisane_do = wpis["dane"]["dopisane_do"].clone();
            if !dopisane_do.is_null() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(dopisane_do, panel.tura.as_str());
    }

    /// Neon 320.4: jeden dopisek czekający na bramę zatrzymywał zapisy we wszystkich rozmowach.
    #[tokio::test]
    async fn czekanie_na_brame_trzyma_tylko_swoja_rozmowe() {
        let mut panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
        let zapisy = router(Stan::nowy(panel.rej.clone()));
        let przebiegi = crate::przebiegi::router(panel.rej.clone());
        let dopisz = |tura: &str, tekst: &str| {
            let trasa = format!("/przebiegi/{tura}/dopisz");
            wyslij(&przebiegi, "POST", &trasa, serde_json::json!({"tekst": tekst}))
        };
        let trasa = format!("/rozmowy/{}/wiadomosci", panel.wid);
        let inna = panel.rozmowa();
        let inna_tura = panel.tura(&inna, "run_2");

        let pierwsza = wyslij(&zapisy, "POST", &trasa, tresc("pierwsza", "k1"));
        assert!(panel.zadanie().await.1["input"].as_str().unwrap().contains("pierwsza"));
        // ta sama rozmowa: powtórka klucza nie wysyła drugi raz, a następne wiadomości czekają na swoją kolej
        assert_eq!(
            w_czasie(wyslij(&zapisy, "POST", &trasa, tresc("pierwsza", "k1"))).await,
            202
        );
        let druga = wyslij(&zapisy, "POST", &trasa, tresc("druga", "k2"));
        let trzecia = dopisz(&panel.tura, "trzecia");
        // inne rozmowy nie czekają
        let przeczytane = format!("/rozmowy/{inna}/przeczytane");
        let czas = serde_json::json!({"do_at": 1.0});
        assert_eq!(w_czasie(wyslij(&zapisy, "POST", &przeczytane, czas)).await, 204);
        let nowa = serde_json::json!({"wiadomosc": tresc("nowa", "k3")});
        assert_eq!(w_czasie(wyslij(&zapisy, "POST", "/rozmowy", nowa)).await, 201);
        let obok = dopisz(&inna_tura, "obok");
        let (sciezka, cialo) = panel.zadanie().await;
        assert!(sciezka.ends_with("/run_2/steer"), "wyprzedziła swoją rozmowę: {cialo}");

        panel.wpusc.add_permits(4);
        for (zadanie, kod) in [(pierwsza, 202), (druga, 202), (trzecia, 200), (obok, 200)] {
            assert_eq!(w_czasie(zadanie).await, kod);
        }
        let teksty = [panel.zadanie().await, panel.zadanie().await].map(|(_, c)| c["input"].to_string());
        for tekst in ["druga", "trzecia"] {
            assert_eq!(teksty.iter().filter(|t| t.contains(tekst)).count(), 1, "{teksty:?}");
        }
        assert!(panel.zadania.try_recv().is_err());
    }

    /// Neon 320.4: archiwizacja i usuwanie zatrzymują pracę w bramie, a reszta panelu dalej zapisuje.
    #[tokio::test]
    async fn zatrzymywanie_pracy_nie_zatrzymuje_innych_rozmow() {
        for (metoda, pole) in [("PATCH", "archiwum"), ("DELETE", "usuniety_at")] {
            let mut panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
            let zapisy = router(Stan::nowy(panel.rej.clone()));
            let trasa = format!("/rozmowy/{}?praca=zatrzymaj", panel.wid);
            let zmiana = serde_json::json!({"archiwum": true, "praca": "zatrzymaj"});
            let koniec = wyslij(&zapisy, metoda, &trasa, zmiana);
            assert!(panel.zadanie().await.0.ends_with("/run_1/stop"));
            let przeczytane = format!("/rozmowy/{}/przeczytane", panel.rozmowa());
            let czas = serde_json::json!({"do_at": 1.0});
            assert_eq!(
                w_czasie(wyslij(&zapisy, "POST", &przeczytane, czas)).await,
                204,
                "{metoda}"
            );
            panel.wpusc.add_permits(1);
            assert!(w_czasie(koniec).await.is_success(), "{metoda}");
            let db = panel.rej.db().unwrap();
            let w = db.watek_baza(db.polaczenie(), &panel.wid).unwrap().unwrap();
            assert!(prawdziwa(&w[pole]), "{metoda}: {:?}", w[pole]);
        }
    }

    /// Neon 322.8: trwałe usunięcie kasuje przebiegi, więc praca nie może po nim zostać. Kosz dalej na to pozwala.
    #[tokio::test]
    async fn trwale_usuniecie_nie_zostawia_pracy_bez_rozmowy() {
        for (proba, trwale, praca, kod) in [
            (false, 1, "zostaw", 422),
            (true, 0, "zostaw", 422),
            (false, 0, "zostaw", 204),
            (false, 1, "zatrzymaj", 204),
        ] {
            let mut panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
            let db = panel.rej.db().unwrap();
            if proba {
                let mut ot = crate::rozmowy::System;
                let mut przerwanie = || Ok::<(), std::io::Error>(());
                let k = &mut Kontekst {
                    ot: &mut ot,
                    przerwanie: &mut przerwanie,
                };
                let w = db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, true);
                panel.wid = wartosc_jako_napis(&w.unwrap()["id"]);
                panel.tura = panel.tura(&panel.wid, "run_p");
            }
            panel.wpusc.add_permits(8);
            let zapisy = router(Stan::nowy(panel.rej.clone()));
            let trasa = format!("/rozmowy/{}?trwale={trwale}&praca={praca}", panel.wid);
            let opis = format!("proba: {proba}, trwale: {trwale}, praca: {praca}");
            assert_eq!(
                w_czasie(wyslij(&zapisy, "DELETE", &trasa, Value::Null)).await,
                kod,
                "{opis}"
            );
            let przebieg = panel.rej.przebieg(&panel.tura);
            if praca == "zostaw" {
                assert_eq!(przebieg.unwrap()["stan"], "pracuje", "{opis}");
            } else {
                assert!(panel.zadanie().await.0.ends_with("/stop"), "{opis}");
                assert!(przebieg.is_none(), "{opis}");
            }
            assert!(panel.zadania.try_recv().is_err(), "{opis}");
        }
    }

    #[test]
    fn polecenie_programu_nie_udaje_wlasciciela_na_liscie_rozmow() {
        assert_eq!(podglad_wyslanej("co tam?"), ("Ty: co tam?".to_owned(), true));
        assert_eq!(
            podglad_wyslanej("[Aktualizacje, nie właściciel] W raporcie pytasz o Sarvam."),
            ("Aktualizacje: W raporcie pytasz o Sarvam.".to_owned(), false)
        );
    }
}
