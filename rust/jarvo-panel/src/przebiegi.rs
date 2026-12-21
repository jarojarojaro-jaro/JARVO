//! Akcje przebiegów aplikacji Jarvo (`hq/plugin/trasy_rozmow.py` i `hq/plugin/przebiegi.py`):
//! `POST /przebiegi/{pid}/stop`, `.../zatrzymaj`, `.../anuluj`, `.../wyslij`, `.../wyslij-teraz`,
//! `.../zgoda`, `.../dopisz` i `.../ponow`, bez prefiksu wtyczki. Rodzic dokłada prefiks, klucz panelu i
//! globalny CSRF zapisu. Stan jest w bazie `hq_rozmowy`, akcje do bramy idą klientem `brama::Brama`,
//! a zdarzenia do przeglądarki przez `strumien::Hub`. Wszystko, co blokuje (SQLite, `state.db`), idzie
//! w `spawn_blocking`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use jarvo_rdzen::fundament::json::{parsuj, prawdziwa, tekst_pythona, wartosc_cyfry};
use jarvo_rdzen::hq_rozmowy::{self, BazaSqlite, BladSqlite, Kontekst, Rozmowy};
use jarvo_rdzen::system;
use percent_encoding::percent_decode_str;
use rusqlite::types::Value as SqlValue;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

const SILNIK_PL: &str =
    "Silnik rozmów nie działa: odśwież stronę albo zajrzyj do Ustawienia › Stan.";
const SILNIK_EN: &str =
    "The conversation engine is not running: reload the page or check Settings › Status.";
const BRAK_PRACY_PL: &str = "Nie ma takiej pracy.";
const BRAK_PRACY_EN: &str = "No such run.";
const BRAK_ROZMOWY_PL: &str = "Nie ma takiej rozmowy.";
const BRAK_ROZMOWY_EN: &str = "No such conversation.";
const W_KOSZU_PL: &str = "Ta rozmowa jest w koszu: przywróć ją, żeby pisać dalej.";
const W_KOSZU_EN: &str = "This conversation is in the trash: restore it to keep writing.";
const ZLY_TYP_PL: &str = "Treść musi być w JSON.";
const ZLY_TYP_EN: &str = "The body must be JSON.";
const ZA_DUZE_PL: &str = "Za duża wiadomość: wyślij mniejsze albo mniej obrazów.";
const ZA_DUZE_EN: &str = "The message is too large: send smaller or fewer images.";
const ZA_SZYBKO_PL: &str = "Za dużo wiadomości naraz, poczekaj chwilę.";
const ZA_SZYBKO_EN: &str = "Too many messages at once, wait a moment.";
const NIE_MA_DOPISAC_PL: &str = "Nie ma czego dopisać.";
const NIE_MA_DOPISAC_EN: &str = "There is nothing to add.";
const NIEAKTYWNY_PL: &str = "Ta praca już się nie toczy.";
const NIEAKTYWNY_EN: &str = "This run is not active.";
const ANULUJ_NIEAKTYWNY_PL: &str = "Anulować można tylko wiadomość, która czeka w kolejce.";
const ANULUJ_NIEAKTYWNY_EN: &str = "Only a queued message can be cancelled.";
const WYSLIJ_TERAZ_PL: &str = "„Wyślij teraz” działa tylko dla wstrzymanej wiadomości.";
const WYSLIJ_TERAZ_EN: &str = "“Send now” works only for a held message.";
const ZGODA_WYGASLA_PL: &str = "Czas minął: polecenie nie zostało wykonane.";
const ZGODA_WYGASLA_EN: &str = "Time is up: the command did not run.";
const ZGODA_ZATRZYM_PL: &str =
    "Pracę zatrzymano lub trwa jej zatrzymywanie. Nie przekazano decyzji.";
const ZGODA_ZATRZYM_EN: &str =
    "The run has stopped or is stopping. The decision was not forwarded.";
const ZLY_WYBOR_PL: &str = "Taki wybór nie był proponowany.";
const ZLY_WYBOR_EN: &str = "That choice was not offered.";
const ZGODA_W_TOKU_PL: &str = "Odpowiedź na tę prośbę już idzie do agenta.";
const ZGODA_W_TOKU_EN: &str = "An answer to this request is already on its way.";
const BRAMA_503_PL: &str = "Jarvo chwilowo nie odpowiada, spróbuj jeszcze raz.";
const BRAMA_503_EN: &str = "Jarvo is not responding right now, try again.";
const PONOW_NIEAKTYWNY_PL: &str =
    "Ponowić można pracę, która się nie udała albo została przerwana.";
const PONOW_NIEAKTYWNY_EN: &str = "Only a failed or interrupted run can be retried.";
const PONOW_TLO_PL: &str =
    "Ta praca nie zaczęła się wiadomością z panelu, nie ma czego ponowić.";
const PONOW_TLO_EN: &str =
    "This work did not start with a message from the app, there is nothing to retry.";
const BRAK_TRESCI_PL: &str = "Treść tej wiadomości już nie jest przechowywana.";
const BRAK_TRESCI_EN: &str = "This message's content is no longer stored.";
const KLUCZ_ZAJETY_DOPISZ_PL: &str = "Ten klucz należy już do innej wiadomości.";
const KLUCZ_ZAJETY_DOPISZ_EN: &str = "This key already belongs to another message.";
const KLUCZ_ZAJETY_WPIS_PL: &str = "Klucz innej wiadomości.";
const KLUCZ_ZAJETY_WPIS_EN: &str = "Message key already in use.";
const KLUCZ_ZAJETY_KOLEJKA_PL: &str =
    "Wiadomość z kolejki można przekazać tylko bez dodatkowej treści.";
const KLUCZ_ZAJETY_KOLEJKA_EN: &str =
    "A queued message can only be forwarded without additional text.";
const ZAPIS_DOPISKU_PL: &str = "Nie potwierdzono zapisu dopisku. Sprawdź rozmowę.";
const ZAPIS_DOPISKU_EN: &str = "Follow-up storage was not confirmed. Check the conversation.";
const DOPISZ_NIEAKTYWNY_PL: &str = "Agent teraz nie pracuje.";
const DOPISZ_NIEAKTYWNY_EN: &str = "The agent is not working right now.";
const DOPISZ_KONCZY_PL: &str = "Agent właśnie kończy, wiadomość pójdzie normalnie.";
const DOPISZ_KONCZY_EN: &str = "The agent is finishing, the message will be sent normally.";
const KOLEJKA_NIE_CZEKA_PL: &str = "Ta wiadomość już nie czeka w kolejce.";
const KOLEJKA_NIE_CZEKA_EN: &str = "This message is no longer queued.";
const DECYZJA_PL: &str = "Nie można jednoznacznie odczytać decyzji.";
const DECYZJA_EN: &str = "Cannot read an unambiguous decision.";
const KONTYNUACJA: &str =
    "Poprzednia tura nie dokończyła się ({powod}). Odpowiedz jeszcze raz na moją ostatnią wiadomość.";
const KONTYNUACJA_BEZ_ODPOWIEDZI: &str = "Poprzednia tura skończyła się po {kroki} krokach bez odpowiedzi do mnie. Napisz krótko, co zrobiłeś, co zostało i czy kontynuujesz; dokończ, jeśli zostało niewiele.";

const CIALO_MAKS: usize = 64_000;
const DOPISZ_MAKS: usize = 4_000;
const TEMPO_WIADOMIEN: (usize, f64) = (10, 10.0);
const PROFIL_LEKKI: &str = "jarvo-lekki";
const OKNO_SHA: f64 = 2.0;
const TURA_OMP: &str = "tura:";
const STOP_PONOW_S: f64 = 5.0;
const STOP_PROBY: i64 = 5;
const STOP_PONOW_WOLNO_S: f64 = 30.0;
const STOP_SIEROTA_S: f64 = 3600.0;
const TRZYMANE: [&str; 2] = ["wstrzymane", "misja"];
const BRAMA_KONCOWE: [&str; 4] = ["completed", "failed", "cancelled", "interrupted"];

#[derive(Clone)]
struct Stan {
    rej: Arc<crate::rejestr::Rejestr>,
    tempo: Arc<Mutex<TempoStan>>,
    odpowiedziane: Arc<Mutex<HashSet<String>>>,
    dopisz_zamek: Arc<tokio::sync::Mutex<()>>,
    stop_proby: Arc<Mutex<HashMap<String, StopProb>>>,
    stop_gen: Arc<Mutex<u64>>,
}

/// Trasy akcji przebiegów bez prefiksu wtyczki.
pub(crate) fn router(rej: crate::rejestr::Rejestr) -> Router {
    let stan = Stan {
        rej: Arc::new(rej),
        tempo: Arc::new(Mutex::new(TempoStan::nowy())),
        odpowiedziane: Arc::new(Mutex::new(HashSet::new())),
        dopisz_zamek: Arc::new(tokio::sync::Mutex::new(())),
        stop_proby: Arc::new(Mutex::new(HashMap::new())),
        stop_gen: Arc::new(Mutex::new(0)),
    };
    Router::new()
        .route("/przebiegi/{pid}/stop", post(stop))
        .route("/przebiegi/{pid}/zatrzymaj", post(zatrzymaj))
        .route("/przebiegi/{pid}/anuluj", post(anuluj))
        .route("/przebiegi/{pid}/wyslij", post(wyslij))
        .route("/przebiegi/{pid}/wyslij-teraz", post(wyslij_teraz))
        .route("/przebiegi/{pid}/zgoda", post(zgoda))
        .route("/przebiegi/{pid}/dopisz", post(dopisz))
        .route("/przebiegi/{pid}/ponow", post(ponow))
        .with_state(stan)
}

fn zablokuj<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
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

fn blad_decyzja() -> Response {
    crate::blad(422, "zle_dane", DECYZJA_PL, DECYZJA_EN)
}

fn blad_z_akcji(blad: BladAkcji) -> Response {
    match blad {
        BladAkcji::Http(r) => r,
        BladAkcji::Sqlite(_) => blad_wewnetrzny(),
    }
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
                    .and_then(wartosc_cyfry)
                    .is_none()
            {
                return false;
            }
            ostatnia_cyfra = false;
        } else if wartosc_cyfry(c).is_some() {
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
    match parsuj::<i128>(s) {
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

async fn czytaj_bajty(naglowki: &HeaderMap, cialo: Body, maks: usize) -> Result<Vec<u8>, Response> {
    let typ = naglowek_str(naglowki, "content-type").unwrap_or_default();
    let typ = typ.split(';').next().unwrap_or("");
    if system::py_strip(typ).to_lowercase().as_str() != "application/json" {
        return Err(crate::blad(415, "zly_typ", ZLY_TYP_PL, ZLY_TYP_EN));
    }
    let dlugosc = naglowek_str(naglowki, "content-length");
    if dlugosc_ciala(dlugosc.as_deref()) > maks as i64 {
        return Err(crate::blad(413, "za_duze", ZA_DUZE_PL, ZA_DUZE_EN));
    }
    match to_bytes(cialo, maks).await {
        Ok(bajty) => Ok(bajty.to_vec()),
        Err(_) => Err(crate::blad(413, "za_duze", ZA_DUZE_PL, ZA_DUZE_EN)),
    }
}

struct ZgodaBody {
    wybor: String,
    request_id: String,
}

struct DopiszBody {
    tekst: String,
    klucz: Option<String>,
}

/// JSON bez powtórzonych kluczy w dowolnym obiekcie (odpowiednik `object_pairs_hook=jednoznaczny_obiekt`).
struct Unikalny(Value);

impl<'de> Deserialize<'de> for Unikalny {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Odwiedzajacy;

        impl<'de> Visitor<'de> for Odwiedzajacy {
            type Value = Unikalny;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("JSON")
            }

            fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(Unikalny(Value::Bool(v)))
            }

            fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(Unikalny(Value::Number(v.into())))
            }

            fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(Unikalny(Value::Number(v.into())))
            }

            fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(Unikalny(
                    serde_json::Number::from_f64(v)
                        .map(Value::Number)
                        .unwrap_or(Value::Null),
                ))
            }

            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(Unikalny(Value::String(v.to_owned())))
            }

            fn visit_string<E>(self, v: String) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(Unikalny(Value::String(v)))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(Unikalny(Value::Null))
            }

            fn visit_none<E>(self) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(Unikalny(Value::Null))
            }

            fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                Unikalny::deserialize(deserializer)
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut lista = Vec::new();
                while let Some(Unikalny(v)) = seq.next_element()? {
                    lista.push(v);
                }
                Ok(Unikalny(Value::Array(lista)))
            }

            fn visit_map<M>(self, mut map: M) -> Result<Self::Value, M::Error>
            where
                M: MapAccess<'de>,
            {
                let mut wynik = Map::new();
                while let Some(klucz) = map.next_key::<String>()? {
                    if wynik.contains_key(&klucz) {
                        return Err(de::Error::custom("powtórzone pole"));
                    }
                    let Unikalny(v) = map.next_value()?;
                    wynik.insert(klucz, v);
                }
                Ok(Unikalny(Value::Object(wynik)))
            }
        }

        deserializer.deserialize_any(Odwiedzajacy)
    }
}

fn parsuj_bez_duplikatow(dane: &[u8]) -> Result<Value, ()> {
    serde_json::from_slice::<Unikalny>(dane)
        .map(|u| u.0)
        .map_err(|_| ())
}

fn waliduj_zgode(v: &Value) -> Result<ZgodaBody, Response> {
    let Some(mapa) = v.as_object() else {
        return Err(blad_pole(""));
    };
    let wybor = match mapa.get("wybor") {
        Some(Value::String(s)) if (1..=40).contains(&s.chars().count()) => s.clone(),
        _ => return Err(blad_pole("wybor")),
    };
    let request_id = match mapa.get("request_id") {
        Some(Value::String(s)) if (1..=200).contains(&s.chars().count()) => s.clone(),
        _ => return Err(blad_pole("request_id")),
    };
    if mapa
        .keys()
        .any(|k| k.as_str() != "wybor" && k.as_str() != "request_id")
    {
        return Err(blad_pole(""));
    }
    Ok(ZgodaBody { wybor, request_id })
}

async fn czytaj_zgoda(naglowki: &HeaderMap, cialo: Body) -> Result<ZgodaBody, Response> {
    let dane = czytaj_bajty(naglowki, cialo, CIALO_MAKS).await?;
    if dane.is_empty() {
        return Err(blad_decyzja());
    }
    let wartosc = parsuj_bez_duplikatow(&dane).map_err(|_| blad_decyzja())?;
    waliduj_zgode(&wartosc)
}

fn poprawny_klucz(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len())
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

fn waliduj_dopisz(v: &Value) -> Result<DopiszBody, Response> {
    let Some(mapa) = v.as_object() else {
        return Err(blad_pole(""));
    };
    let tekst = match mapa.get("tekst") {
        None => String::new(),
        Some(Value::String(s)) if s.chars().count() <= DOPISZ_MAKS => s.clone(),
        Some(_) => return Err(blad_pole("tekst")),
    };
    let klucz = match mapa.get("klucz") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if poprawny_klucz(s) => Some(s.clone()),
        Some(_) => return Err(blad_pole("klucz")),
    };
    Ok(DopiszBody { tekst, klucz })
}

async fn czytaj_dopisz(naglowki: &HeaderMap, cialo: Body) -> Result<DopiszBody, Response> {
    let dane = czytaj_bajty(naglowki, cialo, CIALO_MAKS).await?;
    let wartosc: Value = if dane.is_empty() {
        Value::Object(Map::new())
    } else {
        match serde_json::from_slice(&dane) {
            Ok(v) => v,
            Err(_) => return Err(blad_pole("")),
        }
    };
    waliduj_dopisz(&wartosc)
}

fn sha256_hex(dane: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut skrot = Sha256::new();
    skrot.update(dane);
    let wynik = skrot.finalize();
    let mut hex = String::with_capacity(wynik.len() * 2);
    for &b in wynik.iter() {
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn odcisk_dopisz(b: &DopiszBody) -> String {
    let mut mapa = Map::new();
    mapa.insert("tekst".to_owned(), Value::String(b.tekst.clone()));
    mapa.insert(
        "klucz".to_owned(),
        match &b.klucz {
            Some(k) => Value::String(k.clone()),
            None => Value::Null,
        },
    );
    let tekst = hq_rozmowy::json_wartosc(&Value::Object(mapa)).unwrap_or_default();
    sha256_hex(tekst.as_bytes())
}

// ------------------------------------------------------------------------------------------- tempo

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
            let mut g = zablokuj(&self.tempo);
            if let Some(okno) = g.okna.get_mut(&rez.klucz)
                && let Some(pos) = okno.iter().position(|t| *t == rez.czas)
            {
                okno.remove(pos);
            }
        }
    }
}

fn rezerwuj_tempo(
    tempo: &Arc<Mutex<TempoStan>>,
    naglowki: &HeaderMap,
) -> Result<TempoGuard, Response> {
    let (limit, okno_s) = TEMPO_WIADOMIEN;
    let cookie = naglowek_str(naglowki, "cookie").unwrap_or_default();
    let skrot = sha256_hex(cookie.as_bytes());
    let klucz = format!("wysylka:{}", &skrot[..16]);
    let teraz = Instant::now();
    let mut g = zablokuj(tempo);
    if g.okna.len() > 1000 {
        let granica = teraz - Duration::from_secs_f64(60.0);
        g.okna
            .retain(|_, v| v.back().is_some_and(|t| *t > granica));
    }
    let okno = g.okna.entry(klucz.clone()).or_default();
    while let Some(&pierwszy) = okno.front() {
        if teraz.duration_since(pierwszy).as_secs_f64() > okno_s {
            okno.pop_front();
        } else {
            break;
        }
    }
    if okno.len() >= limit {
        let wiek = okno
            .front()
            .map(|t| teraz.duration_since(*t).as_secs_f64())
            .unwrap_or(okno_s);
        let za = ((okno_s - wiek).floor() as i64 + 1).max(1);
        return Err(blad_dane(
            429,
            "za_szybko",
            ZA_SZYBKO_PL,
            ZA_SZYBKO_EN,
            &[("ponow_za_s", Value::from(za))],
        ));
    }
    okno.push_back(teraz);
    Ok(TempoGuard {
        tempo: tempo.clone(),
        rez: Some(TempoRez { klucz, czas: teraz }),
    })
}

// ------------------------------------------------------------------------------------------- pomocnicze

fn czas_systemowy() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn liczba_f64(x: f64) -> Value {
    serde_json::Number::from_f64(x)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn tekst_wartosci(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Bool(b) => {
            if *b {
                "True".to_owned()
            } else {
                "False".to_owned()
            }
        }
        Value::Number(n) => n.to_string(),
        _ => tekst_pythona(v),
    }
}

fn liczba_f64_z(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => parsuj::<f64>(s).unwrap_or(0.0),
        Some(Value::Bool(b)) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

fn int_opcja(v: Option<&Value>) -> i64 {
    match v {
        None | Some(Value::Null) => 0,
        Some(Value::Bool(b)) => {
            if *b {
                1
            } else {
                0
            }
        }
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_u64().map(|u| u as i64))
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Some(Value::String(s)) => parsuj::<i64>(s).unwrap_or(0),
        _ => 0,
    }
}

fn payload_get<'a>(p: &'a Map<String, Value>, klucz: &str) -> Option<&'a Value> {
    match p.get("payload") {
        Some(Value::Object(m)) if !m.is_empty() => m.get(klucz),
        _ => None,
    }
}

fn tura_tla(p: &Map<String, Value>) -> String {
    let z_systemu = matches!(p.get("zrodlo"), Some(Value::String(s)) if s == "system");
    if !z_systemu || p.get("wpis_id").is_some_and(prawdziwa) {
        return String::new();
    }
    match p.get("lancuch_id") {
        Some(Value::String(s)) => s.strip_prefix(TURA_OMP).unwrap_or("").to_owned(),
        Some(v) if prawdziwa(v) => {
            let tekst = tekst_pythona(v);
            tekst.strip_prefix(TURA_OMP).unwrap_or("").to_owned()
        }
        _ => String::new(),
    }
}

fn profil_bramy(p: &Map<String, Value>) -> String {
    if payload_get(p, "tryb").and_then(Value::as_str) == Some("lekki") {
        PROFIL_LEKKI.to_owned()
    } else {
        p.get("agent").and_then(Value::as_str).unwrap_or("").to_owned()
    }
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

fn widok_przebiegu(
    p: &Map<String, Value>,
    tekst: bool,
    hub: &crate::strumien::Hub,
) -> Map<String, Value> {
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
    if tekst {
        out.insert("tekst_dotad".to_owned(), Value::String(String::new()));
        let kroki = match p.get("kroki") {
            Some(Value::Array(a)) => Value::Array(a.clone()),
            Some(Value::String(s)) if !s.is_empty() => {
                Value::Array(s.chars().map(|c| Value::String(c.to_string())).collect())
            }
            Some(Value::Object(m)) if !m.is_empty() => {
                Value::Array(m.keys().map(|k| Value::String(k.clone())).collect())
            }
            _ => Value::Array(Vec::new()),
        };
        out.insert("kroki_dotad".to_owned(), kroki);
        out.insert("ciecia".to_owned(), Value::Array(Vec::new()));
        out.insert("granice".to_owned(), Value::Array(Vec::new()));
        out.insert("seq".to_owned(), Value::String(hub.kursor()));
    }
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

fn odpowiedz_przebieg(status: u16, p: &Map<String, Value>, hub: &crate::strumien::Hub) -> Response {
    let mut out = Map::new();
    out.insert(
        "przebieg".to_owned(),
        Value::Object(widok_przebiegu(p, true, hub)),
    );
    crate::odpowiedz_json(status, &Value::Object(out))
}

fn poprawny_przebieg(s: &str) -> bool {
    let Some(ogon) = s.strip_prefix("p_") else {
        return false;
    };
    ogon.len() == 21
        && ogon
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn pid_z_sciezki(sciezka: &str) -> String {
    let raw = sciezka
        .rsplit('/')
        .filter(|s| !s.is_empty())
        .nth(1)
        .unwrap_or("");
    percent_decode_str(raw).decode_utf8_lossy().into_owned()
}

// ------------------------------------------------------------------------------------------- baza i wątki

fn z_baza<T>(
    home: &Path,
    f: impl FnOnce(
        &Rozmowy<BazaSqlite>,
        &mut Kontekst<'_, crate::rozmowy::System>,
    ) -> Result<T, BladAkcji>,
) -> Result<T, BladAkcji> {
    let db = crate::rozmowy::baza(home).map_err(BladAkcji::Sqlite)?;
    let mut ot = crate::rozmowy::System;
    let mut przerwanie = || Ok::<(), io::Error>(());
    let mut k = Kontekst {
        ot: &mut ot,
        przerwanie: &mut przerwanie,
    };
    f(&db, &mut k)
}

fn z_tx_akcji<T>(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    f: impl FnOnce(
        &mut Kontekst<'_, crate::rozmowy::System>,
    ) -> Result<T, BladAkcji>,
) -> Result<T, BladAkcji> {
    let guard = db.tx_wejscie(k).map_err(BladAkcji::Sqlite)?;
    match f(k) {
        Ok(v) => {
            db.tx_wyjscie(guard, true, k)
                .map_err(BladAkcji::Sqlite)?;
            Ok(v)
        }
        Err(e) => {
            let _ = db.tx_wyjscie(guard, false, k);
            Err(e)
        }
    }
}

async fn w_tle<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, BladAkcji> + Send + 'static,
) -> Result<T, BladAkcji> {
    match tokio::task::spawn_blocking(f).await {
        Ok(v) => v,
        Err(_) => Err(BladAkcji::Http(blad_wewnetrzny())),
    }
}

async fn wczytaj_przebieg(stan: &Stan, pid: &str) -> Option<Map<String, Value>> {
    let stan2 = stan.clone();
    let pid2 = pid.to_owned();
    tokio::task::spawn_blocking(move || -> Option<Map<String, Value>> {
        let home = stan2.rej.home().to_path_buf();
        let db = crate::rozmowy::baza(&home).ok()?;
        db.przebieg_baza(db.polaczenie(), &pid2).ok().flatten()
    })
    .await
    .ok()
    .flatten()
}

// ------------------------------------------------------------------------------------------- przejścia

fn przejscie_dozwolone(stary: &str, nowy: &str) -> bool {
    if hq_rozmowy::STANY_KONCOWE.contains(&nowy) && stary != "kolejka" {
        return true;
    }
    match stary {
        "kolejka" => matches!(nowy, "kolejka" | "wysylanie" | "dopisany" | "anulowane" | "blad"),
        "wysylanie" => matches!(
            nowy,
            "wysylanie" | "kolejka" | "przyjety" | "pracuje" | "zatrzymywanie"
        ),
        "przyjety" => matches!(
            nowy,
            "przyjety" | "pracuje" | "czeka_na_ture" | "czeka_na_zgode" | "zatrzymywanie"
        ),
        "pracuje" => matches!(
            nowy,
            "pracuje" | "przyjety" | "czeka_na_zgode" | "zatrzymywanie"
        ),
        "czeka_na_ture" => matches!(
            nowy,
            "czeka_na_ture" | "pracuje" | "czeka_na_zgode" | "zatrzymywanie"
        ),
        "czeka_na_zgode" => matches!(
            nowy,
            "czeka_na_zgode" | "pracuje" | "zatrzymywanie"
        ),
        "zatrzymywanie" => nowy == "zatrzymywanie",
        "dopisany" => matches!(
            nowy,
            "dopisany" | "kolejka" | "wlaczony" | "anulowane" | "przyjety" | "pracuje"
        ),
        _ => false,
    }
}

fn status_watku(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    wid: &str,
) -> Result<(), BladAkcji> {
    let Some(w) = db.watek_baza(db.polaczenie(), wid)? else {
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
        let nowy = db.zmien(k, wid, pola)?;
        if let Some(nowy) = nowy {
            let mut dane = Map::new();
            dane.insert("watek".to_owned(), Value::Object(watek_krotki(&nowy)));
            hub.nadaj("watek.zmiana", Value::Object(dane), None);
        }
    }
    Ok(())
}

fn nadaj_stan_przebiegu(
    hub: &crate::strumien::Hub,
    p: &Map<String, Value>,
) {
    let mut dane = Map::new();
    dane.insert(
        "przebieg".to_owned(),
        Value::Object(widok_przebiegu(p, false, hub)),
    );
    let wid = p.get("watek_id").and_then(Value::as_str);
    hub.nadaj("przebieg.stan", Value::Object(dane), wid);
}

fn nadaj_przebiegu(
    hub: &crate::strumien::Hub,
    p: &Map<String, Value>,
    typ: &str,
    dane: Map<String, Value>,
) {
    let wid = p.get("watek_id").and_then(Value::as_str);
    let mut out = Map::new();
    out.insert(
        "id".to_owned(),
        p.get("id").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "watek_id".to_owned(),
        p.get("watek_id").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "agent".to_owned(),
        p.get("agent").cloned().unwrap_or(Value::Null),
    );
    for (k, v) in dane {
        out.insert(k, v);
    }
    hub.nadaj(typ, Value::Object(out), wid);
}

#[allow(clippy::too_many_arguments)]
fn przejdz(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    p: &Map<String, Value>,
    stan: &str,
    powod: Option<&str>,
    zwolnij: bool,
    pola_dod: Map<String, Value>,
) -> Result<Map<String, Value>, BladAkcji> {
    let pid = p.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
    let Some(biezacy) = db.przebieg_baza(db.polaczenie(), &pid)? else {
        return Ok(p.clone());
    };
    let stary = biezacy
        .get("stan")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if hq_rozmowy::STANY_KONCOWE.contains(&stary.as_str())
        || !przejscie_dozwolone(&stary, stan)
    {
        return Ok(biezacy);
    }
    let powod_stary = biezacy.get("powod").and_then(Value::as_str).unwrap_or("");
    if stary == "kolejka"
        && TRZYMANE.contains(&powod_stary)
        && !zwolnij
        && (stan == "wysylanie"
            || (stan == "kolejka"
                && !powod.is_some_and(|pw| TRZYMANE.contains(&pw))))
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
        zm.insert("zakonczony_at".to_owned(), liczba_f64(czas_systemowy()));
    }
    let Some(nowy) = db.zmien_przebieg(k, &pid, zm)? else {
        return Ok(biezacy);
    };
    nadaj_stan_przebiegu(hub, &nowy);
    if hq_rozmowy::STANY_KONCOWE.contains(&stan) {
        let mut dane = Map::new();
        dane.insert("id".to_owned(), Value::String(pid.clone()));
        dane.insert(
            "watek_id".to_owned(),
            nowy.get("watek_id").cloned().unwrap_or(Value::Null),
        );
        dane.insert(
            "agent".to_owned(),
            nowy.get("agent").cloned().unwrap_or(Value::Null),
        );
        dane.insert("stan".to_owned(), Value::String(stan.to_owned()));
        dane.insert(
            "blad".to_owned(),
            nowy.get("blad").cloned().unwrap_or(Value::Null),
        );
        let wid = nowy.get("watek_id").and_then(Value::as_str);
        hub.nadaj("przebieg.koniec", Value::Object(dane), wid);
    }
    if stan != stary
        && let Some(wid) = nowy.get("watek_id").and_then(Value::as_str)
    {
        status_watku(db, k, hub, wid)?;
    }
    Ok(nowy)
}

fn zmien_przebieg(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    pid: &str,
    pola: Map<String, Value>,
) -> Result<Option<Map<String, Value>>, BladAkcji> {
    let nowy = db.zmien_przebieg(k, pid, pola)?;
    if let Some(p) = nowy.as_ref() {
        nadaj_stan_przebiegu(hub, p);
    }
    Ok(nowy)
}

fn oglos_zlecenia(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    wid: &str,
    zlecenia: &[Map<String, Value>],
) -> Result<(), BladAkcji> {
    for p in zlecenia {
        nadaj_stan_przebiegu(hub, p);
    }
    status_watku(db, k, hub, wid)?;
    Ok(())
}

fn wygas(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    p: &Map<String, Value>,
    odpowiedziane: &Mutex<HashSet<String>>,
) -> Result<Map<String, Value>, BladAkcji> {
    let mut z = p
        .get("zgoda")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let rid = z
        .get("request_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if !rid.is_empty() && zablokuj(odpowiedziane).contains(&rid) {
        return Ok(p.clone());
    }
    z.insert("wygasla".to_owned(), Value::Bool(true));
    let stan = p.get("stan").and_then(Value::as_str).unwrap_or("");
    let nowy = if stan == "czeka_na_zgode" {
        let mut pola = Map::new();
        pola.insert("zgoda".to_owned(), Value::Object(z.clone()));
        przejdz(db, k, hub, p, "pracuje", None, false, pola)?
    } else {
        let mut pola = Map::new();
        pola.insert("zgoda".to_owned(), Value::Object(z.clone()));
        let pid = p.get("id").and_then(Value::as_str).unwrap_or("");
        zmien_przebieg(db, k, hub, pid, pola)?.unwrap_or_else(|| p.clone())
    };
    let mut dane = Map::new();
    dane.insert("zgoda".to_owned(), Value::Object(z));
    nadaj_przebiegu(hub, &nowy, "przebieg.zgoda", dane);
    Ok(nowy)
}

fn koniec_anulowane(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    p: &Map<String, Value>,
) -> Result<Map<String, Value>, BladAkcji> {
    let mut pola = Map::new();
    if let Some(Value::Object(z)) = p.get("zgoda")
        && !z.is_empty()
        && !z.get("wygasla").is_some_and(prawdziwa)
    {
        pola.insert("zgoda".to_owned(), Value::Null);
    }
    przejdz(db, k, hub, p, "anulowane", None, false, pola)
}

fn wstrzymaj_kolejke(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    hub: &crate::strumien::Hub,
    p: &Map<String, Value>,
) -> Result<(), BladAkcji> {
    let wid = p.get("watek_id").and_then(Value::as_str).unwrap_or("");
    let pid = p.get("id").cloned().unwrap_or(Value::Null);
    let agent = p.get("agent").cloned().unwrap_or(Value::Null);
    let rola_p = p
        .get("rola")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("rozmowa");
    for q in db.przebiegi_watku(db.polaczenie(), wid, true)? {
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
        if rola_q != rola_p {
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
            false,
            Map::new(),
        )?;
    }
    Ok(())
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

fn do_dopisania(
    db: &Rozmowy<BazaSqlite>,
    wid: &str,
    agent: &str,
) -> Result<(Option<Map<String, Value>>, String), BladAkcji> {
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
    let stan = p.get("stan").and_then(Value::as_str).unwrap_or("");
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
    if matches!(stan, "pracuje" | "czeka_na_ture" | "przyjety")
        && p.get("run_id").is_some_and(prawdziwa)
    {
        return Ok((Some(p), String::new()));
    }
    Ok((None, "wysylanie".to_owned()))
}

#[allow(clippy::too_many_arguments)]
fn zlec(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    watek_id: &str,
    wpis_id: Option<&Value>,
    agent: &str,
    prosba: &str,
    obrazy: &[Value],
    rola: &str,
    zrodlo: &str,
    autor: Option<&Value>,
    lancuch_id: &str,
    tekst: Option<&str>,
    ponowienie_z: Option<&str>,
    hop: i64,
    czat: bool,
) -> Result<Map<String, Value>, BladAkcji> {
    let mut payload = Map::new();
    payload.insert("prosba".to_owned(), Value::String(prosba.to_owned()));
    let obrazy_val: Vec<Value> = obrazy
        .iter()
        .map(|o| {
            let mut m = Map::new();
            if let Value::Object(om) = o {
                m.insert(
                    "path".to_owned(),
                    om.get("path").cloned().unwrap_or(Value::Null),
                );
                m.insert(
                    "mime".to_owned(),
                    om.get("mime").cloned().unwrap_or(Value::Null),
                );
            } else {
                m.insert("path".to_owned(), Value::Null);
                m.insert("mime".to_owned(), Value::Null);
            }
            Value::Object(m)
        })
        .collect();
    payload.insert("obrazy".to_owned(), Value::Array(obrazy_val));
    if czat {
        payload.insert("czat".to_owned(), Value::Bool(true));
    }
    let mut pola = Map::new();
    if let Some(t) = tekst {
        payload.insert("tekst".to_owned(), Value::String(t.to_owned()));
        payload.insert("wprost".to_owned(), Value::Bool(false));
        payload.insert("obrazy".to_owned(), Value::Array(Vec::new()));
        pola.insert(
            "payload_sha".to_owned(),
            Value::String(jarvo_rdzen::hq_kontekst::payload_sha(t, 0)),
        );
    }
    let zaplecze = db
        .watek_baza(db.polaczenie(), watek_id)?
        .and_then(|w| w.get("zaplecze").cloned())
        .filter(prawdziwa)
        .map(|v| tekst_wartosci(&v))
        .unwrap_or_else(|| "hermes".to_owned());
    pola.insert("watek_id".to_owned(), Value::String(watek_id.to_owned()));
    pola.insert(
        "wpis_id".to_owned(),
        wpis_id.cloned().unwrap_or(Value::Null),
    );
    pola.insert("agent".to_owned(), Value::String(agent.to_owned()));
    pola.insert("rola".to_owned(), Value::String(rola.to_owned()));
    pola.insert("zrodlo".to_owned(), Value::String(zrodlo.to_owned()));
    pola.insert(
        "lancuch_id".to_owned(),
        Value::String(lancuch_id.to_owned()),
    );
    pola.insert(
        "lancuch_zrodlo".to_owned(),
        Value::String("wpis".to_owned()),
    );
    pola.insert(
        "autor".to_owned(),
        autor.cloned().unwrap_or(Value::Null),
    );
    pola.insert("payload".to_owned(), Value::Object(payload));
    pola.insert("nadzorowany".to_owned(), Value::Bool(false));
    pola.insert(
        "ponowienie_z".to_owned(),
        ponowienie_z
            .map(|s| Value::String(s.to_owned()))
            .unwrap_or(Value::Null),
    );
    pola.insert("hop".to_owned(), Value::from(hop));
    pola.insert("zaplecze".to_owned(), Value::String(zaplecze));
    db.dodaj_przebieg(k, None, pola)
        .map_err(BladAkcji::Sqlite)
}

fn ponowienie(
    db: &Rozmowy<BazaSqlite>,
    p: &Map<String, Value>,
) -> Result<Option<Map<String, Value>>, BladAkcji> {
    let wid = p.get("watek_id").and_then(Value::as_str).unwrap_or("");
    let pid = p.get("id").cloned().unwrap_or(Value::Null);
    let lista = db.przebiegi_watku(db.polaczenie(), wid, false)?;
    for q in lista.iter().rev() {
        if q.get("ponowienie_z") != Some(&pid) {
            continue;
        }
        let stan = q.get("stan").and_then(Value::as_str).unwrap_or("");
        if hq_rozmowy::STANY_AKTYWNE.contains(&stan) || matches!(stan, "gotowe" | "wlaczony") {
            return Ok(Some(q.clone()));
        }
    }
    Ok(None)
}

fn przyczyna(powod: Option<&Value>) -> String {
    let klucz = match powod {
        Some(v) if prawdziwa(v) => match v {
            Value::String(s) => s.clone(),
            inne => tekst_pythona(inne),
        },
        _ => String::new(),
    };
    let wynik = match klucz.as_str() {
        "max_iterations" | "max_iterations_reached" | "iteration_budget"
        | "iteration_budget_exhausted" | "budget_exhausted" => "Skończył się limit kroków",
        "provider_error" | "model_error" | "timeout" => "Model przestał odpowiadać",
        "empty_response" => "Model nic nie odpowiedział",
        "context_overflow" | "context_length_exceeded" => "Rozmowa jest za długa dla modelu",
        "auth_error" | "credentials" => "Brak klucza albo zły klucz modelu",
        "rate_limited" => "Dostawca modelu ogranicza zapytania",
        "interrupted" => "Tura przerwana",
        _ => "Nieznana przyczyna",
    };
    wynik.to_owned()
}

fn powod_dopisku(kod: &str) -> (&'static str, &'static str) {
    match kod {
        "zgoda" => (
            "Agent czeka na Twoją decyzję, wiadomość pójdzie po niej.",
            "The agent is waiting for your decision, the message goes after it.",
        ),
        "zatrzymywanie" => (
            "Agent właśnie się zatrzymuje, wiadomość pójdzie zaraz po nim.",
            "The agent is stopping, the message goes right after.",
        ),
        "wysylanie" => (
            "Tura dopiero rusza, wiadomość dopisze się sama, gdy agent zacznie pracę.",
            "The turn is just starting, the message is added by itself once the agent is working.",
        ),
        "terminal" => (
            "Sesję trzyma terminal, wiadomość wejdzie, gdy terminal ją zwolni.",
            "The terminal holds the session, the message goes in once it is released.",
        ),
        "stara_skrzynka" => (
            "Tura zaczęta na starej wersji skrzynki nie przyjmuje dopisków, wiadomość wejdzie zaraz po niej.",
            "A turn started on the old inbox version takes no additions, the message goes right after it.",
        ),
        "inny_kanal" => (
            "Sesję zajmuje tura z innego kanału, wiadomość wejdzie zaraz po niej.",
            "A turn from another channel holds the session, the message goes right after it.",
        ),
        _ => (
            "Agent teraz nie pracuje, wiadomość pójdzie normalnie.",
            "The agent is not working right now, the message will be sent normally.",
        ),
    }
}

// ------------------------------------------------------------------------------------------- state.db

const PREFIKS_JSON: &str = "\0json:";
const KONTEKST_TURY: &str = "\n<memory-context>";

fn tekst_tresci(content: &Value) -> String {
    match content {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut out: Vec<String> = Vec::new();
            for p in items {
                match p {
                    Value::String(s) => out.push(s.clone()),
                    Value::Object(mapa) => {
                        let obraz = matches!(
                            mapa.get("type"),
                            Some(Value::String(s))
                                if s == "image_url" || s == "input_image" || s == "image"
                        );
                        if obraz {
                            out.push("[screenshot]".to_owned());
                        } else if let Some(Value::String(s)) = mapa.get("text") {
                            out.push(s.clone());
                        }
                    }
                    _ => {}
                }
            }
            out.join("\n")
        }
        inne => tekst_pythona(inne),
    }
}

fn tresc_wiersza_uzytkownika(raw: Option<String>) -> String {
    let raw = raw.unwrap_or_default();
    let wartosc = if let Some(reszta) = raw.strip_prefix(PREFIKS_JSON) {
        serde_json::from_str::<Value>(reszta).unwrap_or_else(|_| Value::String(raw.clone()))
    } else {
        Value::String(raw.clone())
    };
    let tekst = tekst_tresci(&wartosc);
    match tekst.split_once(KONTEKST_TURY) {
        Some((przed, _)) => przed.to_owned(),
        None => tekst,
    }
}

fn nasz_wiersz(home: &Path, profil: &str, sesje: &[String], sha: &str, od_ts: f64) -> Option<i64> {
    if sesje.is_empty() || sha.is_empty() || !jarvo_rdzen::hq_agenci::profil_pasuje(profil) {
        return None;
    }
    let sciezka = home.join("profiles").join(profil).join("state.db");
    if !sciezka.is_file() {
        return None;
    }
    let conn = jarvo_rdzen::fundament::sqlite::otworz_ro(&sciezka, Duration::from_secs(2)).ok()?;
    let placeholders = vec!["?"; sesje.len()].join(", ");
    let sql = format!(
        "SELECT id, content FROM messages WHERE session_id IN ({placeholders}) AND role = 'user' \
         AND timestamp >= ? ORDER BY id"
    );
    let mut stmt = conn.prepare(&sql).ok()?;
    let mut parametry: Vec<SqlValue> = sesje
        .iter()
        .map(|s| SqlValue::Text(s.clone()))
        .collect();
    parametry.push(SqlValue::Real(od_ts));
    let mut rows = stmt.query(rusqlite::params_from_iter(parametry)).ok()?;
    while let Ok(Some(row)) = rows.next() {
        let Ok(id) = row.get::<_, i64>(0) else {
            continue;
        };
        let tresc: Option<String> = row.get::<_, Option<String>>(1).unwrap_or(None);
        let tekst = tresc_wiersza_uzytkownika(tresc);
        if sha256_hex(tekst.as_bytes()) == sha {
            return Some(id);
        }
    }
    None
}

// ------------------------------------------------------------------------------------------- akcje

fn akcja_anuluj_sync(stan: &Stan, pid: &str) -> Result<Map<String, Value>, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    let hub = stan.rej.hub().clone();
    z_baza(&home, |db, k| {
        let p = db
            .przebieg_baza(db.polaczenie(), pid)?
            .ok_or_else(|| {
                BladAkcji::Http(crate::blad(
                    404,
                    "brak",
                    BRAK_PRACY_PL,
                    BRAK_PRACY_EN,
                ))
            })?;
        if p.get("stan").and_then(Value::as_str) != Some("kolejka") {
            return Err(BladAkcji::Http(crate::blad(
                409,
                "nieaktywny",
                ANULUJ_NIEAKTYWNY_PL,
                ANULUJ_NIEAKTYWNY_EN,
            )));
        }
        koniec_anulowane(db, k, &hub, &p)
    })
}

fn akcja_wyslij_teraz_sync(stan: &Stan, pid: &str) -> Result<Map<String, Value>, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    let hub = stan.rej.hub().clone();
    z_baza(&home, |db, k| {
        let p = db
            .przebieg_baza(db.polaczenie(), pid)?
            .ok_or_else(|| {
                BladAkcji::Http(crate::blad(
                    404,
                    "brak",
                    BRAK_PRACY_PL,
                    BRAK_PRACY_EN,
                ))
            })?;
        let powod = p.get("powod").and_then(Value::as_str).unwrap_or("");
        if p.get("stan").and_then(Value::as_str) != Some("kolejka")
            || !TRZYMANE.contains(&powod)
        {
            return Err(BladAkcji::Http(crate::blad(
                409,
                "nieaktywny",
                WYSLIJ_TERAZ_PL,
                WYSLIJ_TERAZ_EN,
            )));
        }
        let mut pola = Map::new();
        pola.insert("nastepna_proba_at".to_owned(), Value::Null);
        przejdz(db, k, &hub, &p, "kolejka", Some("start"), true, pola)
    })
}

struct ZgodaOk {
    profil: String,
    run_id: String,
}

fn zgoda_sprawdz_sync(
    stan: &Stan,
    pid: &str,
    wybor: &str,
    request_id: &str,
) -> Result<ZgodaOk, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    let hub = stan.rej.hub().clone();
    let odpowiedziane = stan.odpowiedziane.clone();
    z_baza(&home, |db, k| {
        let p = db
            .przebieg_baza(db.polaczenie(), pid)?
            .ok_or_else(|| {
                BladAkcji::Http(crate::blad(
                    404,
                    "brak",
                    BRAK_PRACY_PL,
                    BRAK_PRACY_EN,
                ))
            })?;
        let z = p
            .get("zgoda")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if p.get("stan").and_then(Value::as_str) == Some("zatrzymywanie")
            || p.get("stop_lokalny").is_some_and(prawdziwa)
        {
            return Err(BladAkcji::Http(crate::blad(
                409,
                "nieaktywny",
                ZGODA_ZATRZYM_PL,
                ZGODA_ZATRZYM_EN,
            )));
        }
        let zgoda_rid = z.get("request_id").and_then(Value::as_str);
        if p.get("stan").and_then(Value::as_str) != Some("czeka_na_zgode")
            || zgoda_rid != Some(request_id)
        {
            return Err(BladAkcji::Http(crate::blad(
                409,
                "zgoda_wygasla",
                ZGODA_WYGASLA_PL,
                ZGODA_WYGASLA_EN,
            )));
        }
        let wygasla = z.get("wygasla").is_some_and(prawdziwa);
        let wygasa_at = liczba_f64_z(z.get("wygasa_at"));
        if wygasla || czas_systemowy() >= wygasa_at {
            if !wygasla {
                let _ = wygas(db, k, &hub, &p, &odpowiedziane)?;
            }
            return Err(BladAkcji::Http(crate::blad(
                409,
                "zgoda_wygasla",
                ZGODA_WYGASLA_PL,
                ZGODA_WYGASLA_EN,
            )));
        }
        let dozwolony = match z.get("wybory") {
            Some(Value::Array(lista)) => lista
                .iter()
                .any(|v| v.as_str() == Some(wybor)),
            Some(Value::String(s)) => s.contains(wybor),
            _ => false,
        };
        if !dozwolony {
            return Err(BladAkcji::Http(crate::blad(
                422,
                "zly_wybor",
                ZLY_WYBOR_PL,
                ZLY_WYBOR_EN,
            )));
        }
        Ok(ZgodaOk {
            profil: profil_bramy(&p),
            run_id: p
                .get("run_id")
                .filter(|v| prawdziwa(*v))
                .map(tekst_wartosci)
                .unwrap_or_default(),
        })
    })
}

fn zgoda_ok_sync(
    stan: &Stan,
    pid: &str,
    request_id: &str,
) -> Result<Map<String, Value>, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    let hub = stan.rej.hub().clone();
    z_baza(&home, |db, k| {
        let p = db
            .przebieg_baza(db.polaczenie(), pid)?
            .ok_or_else(|| {
                BladAkcji::Http(crate::blad(
                    404,
                    "brak",
                    BRAK_PRACY_PL,
                    BRAK_PRACY_EN,
                ))
            })?;
        let zgoda_rid = p
            .get("zgoda")
            .and_then(Value::as_object)
            .and_then(|z| z.get("request_id"))
            .and_then(Value::as_str);
        if p.get("stan").and_then(Value::as_str) == Some("czeka_na_zgode")
            && zgoda_rid == Some(request_id)
        {
            let mut pola = Map::new();
            pola.insert("zgoda".to_owned(), Value::Null);
            przejdz(db, k, &hub, &p, "pracuje", None, false, pola)
        } else {
            Ok(p)
        }
    })
}

fn zgoda_wygas_po_bramie_sync(
    stan: &Stan,
    pid: &str,
    request_id: &str,
) -> Result<Map<String, Value>, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    let hub = stan.rej.hub().clone();
    let odpowiedziane = stan.odpowiedziane.clone();
    let wynik = z_baza(&home, |db, k| -> Result<(), BladAkcji> {
        if let Some(q) = db.przebieg_baza(db.polaczenie(), pid)? {
            let zgoda_rid = q
                .get("zgoda")
                .and_then(Value::as_object)
                .and_then(|z| z.get("request_id"))
                .and_then(Value::as_str);
            if zgoda_rid == Some(request_id) {
                let _ = wygas(db, k, &hub, &q, &odpowiedziane)?;
            }
        }
        Ok(())
    });
    wynik?;
    Err(BladAkcji::Http(crate::blad(
        409,
        "zgoda_wygasla",
        ZGODA_WYGASLA_PL,
        ZGODA_WYGASLA_EN,
    )))
}

enum StopEtap {
    Gotowe(Map<String, Value>),
    WyslijStop {
        p: Map<String, Value>,
        profil: String,
        run_id: String,
    },
}

fn stop_przygotuj_sync(stan: &Stan, pid: &str) -> Result<StopEtap, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    let hub = stan.rej.hub().clone();
    let stop_proby = stan.stop_proby.clone();
    z_baza(&home, |db, k| {
        let p = db
            .przebieg_baza(db.polaczenie(), pid)?
            .ok_or_else(|| {
                BladAkcji::Http(crate::blad(
                    404,
                    "brak",
                    BRAK_PRACY_PL,
                    BRAK_PRACY_EN,
                ))
            })?;
        let stan_p = p.get("stan").and_then(Value::as_str).unwrap_or("");
        if p.get("zaplecze").and_then(Value::as_str) == Some("omp") && stan_p != "zatrzymywanie" {
            if !matches!(stan_p, "przyjety" | "pracuje" | "czeka_na_ture") {
                return Err(BladAkcji::Http(crate::blad(
                    409,
                    "nieaktywny",
                    NIEAKTYWNY_PL,
                    NIEAKTYWNY_EN,
                )));
            }
            wstrzymaj_kolejke(db, k, &hub, &p)?;
            let mut pola = Map::new();
            pola.insert("stop_lokalny".to_owned(), Value::Bool(true));
            let nowy = przejdz(db, k, &hub, &p, "zatrzymywanie", None, false, pola)?;
            return Ok(StopEtap::Gotowe(nowy));
        }
        if stan_p == "zatrzymywanie" {
            let stop_lokalny = p.get("stop_lokalny").is_some_and(prawdziwa);
            let jest_proba = zablokuj(&stop_proby).contains_key(pid);
            if stop_lokalny && !jest_proba {
                return Ok(StopEtap::Gotowe(p));
            }
            {
                let mut g = zablokuj(&stop_proby);
                g.remove(pid);
            }
            wstrzymaj_kolejke(db, k, &hub, &p)?;
            let mut p = if !stop_lokalny {
                let mut pola = Map::new();
                pola.insert("stop_lokalny".to_owned(), Value::Bool(true));
                zmien_przebieg(db, k, &hub, pid, pola)?.unwrap_or(p)
            } else {
                p
            };
            let run_id = p
                .get("run_id")
                .filter(|v| prawdziwa(*v))
                .map(tekst_wartosci)
                .unwrap_or_default();
            if !run_id.is_empty() {
                if p.get("stan").and_then(Value::as_str) != Some("zatrzymywanie") {
                    let mut pola = Map::new();
                    pola.insert("stop_lokalny".to_owned(), Value::Bool(true));
                    p = przejdz(db, k, &hub, &p, "zatrzymywanie", None, false, pola)?;
                }
                return Ok(StopEtap::WyslijStop {
                    profil: profil_bramy(&p),
                    run_id,
                    p,
                });
            }
            return Ok(StopEtap::Gotowe(p));
        }
        if !matches!(
            stan_p,
            "wysylanie" | "przyjety" | "pracuje" | "czeka_na_ture" | "czeka_na_zgode"
        ) {
            return Err(BladAkcji::Http(crate::blad(
                409,
                "nieaktywny",
                NIEAKTYWNY_PL,
                NIEAKTYWNY_EN,
            )));
        }
        wstrzymaj_kolejke(db, k, &hub, &p)?;
        if stan_p == "wysylanie" {
            let mut pola = Map::new();
            pola.insert("stop_lokalny".to_owned(), Value::Bool(true));
            let nowy = zmien_przebieg(db, k, &hub, pid, pola)?.unwrap_or(p);
            return Ok(StopEtap::Gotowe(nowy));
        }
        let mut pola = Map::new();
        pola.insert("stop_lokalny".to_owned(), Value::Bool(true));
        let p = przejdz(db, k, &hub, &p, "zatrzymywanie", None, false, pola)?;
        let run_id = p
            .get("run_id")
            .filter(|v| prawdziwa(*v))
            .map(tekst_wartosci)
            .unwrap_or_default();
        if !run_id.is_empty() {
            return Ok(StopEtap::WyslijStop {
                profil: profil_bramy(&p),
                run_id,
                p,
            });
        }
        Ok(StopEtap::Gotowe(p))
    })
}

struct StopProb {
    gen: u64,
    n: i64,
    od: f64,
    at: f64,
    agent: String,
    run_id: String,
    sierota: bool,
}

fn usun_probe_stopu(stan: &Stan, pid: &str, gen_oczek: Option<u64>) {
    let mut g = zablokuj(&stan.stop_proby);
    if let Some(oczek) = gen_oczek
        && g.get(pid).is_some_and(|s| s.gen != oczek)
    {
        return;
    }
    g.remove(pid);
}

async fn proba_stopu_once(
    stan: &Stan,
    pid: &str,
    agent: &str,
    run_id: &str,
    sierota: bool,
    gen_oczek: Option<u64>,
) -> Option<u64> {
    let brama = stan.rej.brama().clone();
    match brama.stop(agent, run_id).await {
        Ok(_) => {
            usun_probe_stopu(stan, pid, gen_oczek);
            None
        }
        Err(e) => {
            if matches!(e.kod.as_str(), "nieaktywny" | "konflikt" | "brak") {
                usun_probe_stopu(stan, pid, gen_oczek);
                if e.kod == "brak" {
                    return None;
                }
                if wczytaj_przebieg(stan, pid).await.is_none() {
                    return None;
                }
                if let Ok(st) = brama.stan(agent, run_id).await {
                    let status = st.get("status").and_then(Value::as_str).unwrap_or("");
                    if BRAMA_KONCOWE.contains(&status) {
                        koniec_ze_statusu(stan, pid, &st).await;
                    }
                }
                return None;
            }
            let teraz = czas_systemowy();
            let mut g = zablokuj(&stan.stop_proby);
            if let Some(oczek) = gen_oczek {
                if let Some(s) = g.get_mut(pid) {
                    if s.gen != oczek {
                        return None;
                    }
                    s.n += 1;
                    s.at = teraz;
                    s.agent = agent.to_owned();
                    s.run_id = run_id.to_owned();
                    s.sierota = s.sierota || sierota;
                    return Some(oczek);
                }
                return None;
            }
            let gen = {
                let mut sg = zablokuj(&stan.stop_gen);
                *sg += 1;
                *sg
            };
            g.insert(
                pid.to_owned(),
                StopProb {
                    gen,
                    n: 1,
                    od: teraz,
                    at: teraz,
                    agent: agent.to_owned(),
                    run_id: run_id.to_owned(),
                    sierota,
                },
            );
            Some(gen)
        }
    }
}

fn spawn_retry_stop(stan: Stan, pid: String, gen: u64) {
    tokio::spawn(async move {
        petla_ponawiania_stopu(stan, pid, gen).await;
    });
}

async fn petla_ponawiania_stopu(stan: Stan, pid: String, gen: u64) {
    loop {
        let (n, at, agent, run_id, sierota) = {
            let g = zablokuj(&stan.stop_proby);
            let Some(s) = g.get(&pid) else {
                break;
            };
            if s.gen != gen {
                break;
            }
            (s.n, s.at, s.agent.clone(), s.run_id.clone(), s.sierota)
        };
        let teraz = czas_systemowy();
        let czekaj = if n < STOP_PROBY {
            STOP_PONOW_S
        } else {
            STOP_PONOW_WOLNO_S
        };
        let do_snu = at + czekaj - teraz;
        if do_snu > 0.0 {
            tokio::time::sleep(Duration::from_secs_f64(do_snu)).await;
        }
        let (od, agent, run_id, sierota) = {
            let g = zablokuj(&stan.stop_proby);
            let Some(s) = g.get(&pid) else {
                break;
            };
            if s.gen != gen {
                break;
            }
            (s.od, s.agent.clone(), s.run_id.clone(), s.sierota)
        };
        let row = wczytaj_przebieg(&stan, &pid).await;
        let sierota_teraz = sierota || row.is_none();
        if let Some(r) = &row {
            let stan_s = r.get("stan").and_then(Value::as_str).unwrap_or("");
            let stop_lokalny = r.get("stop_lokalny").is_some_and(prawdziwa);
            if !(stan_s == "zatrzymywanie" && stop_lokalny) {
                usun_probe_stopu(&stan, &pid, Some(gen));
                break;
            }
        } else {
            if !sierota {
                let mut g = zablokuj(&stan.stop_proby);
                if let Some(s) = g.get_mut(&pid)
                    && s.gen == gen
                {
                    s.sierota = true;
                }
            }
            if czas_systemowy() - od > STOP_SIEROTA_S {
                usun_probe_stopu(&stan, &pid, Some(gen));
                break;
            }
        }
        let next = proba_stopu_once(
            &stan,
            &pid,
            &agent,
            &run_id,
            sierota_teraz,
            Some(gen),
        )
        .await;
        if next.is_none() {
            break;
        }
    }
}

async fn koniec_ze_statusu(stan: &Stan, pid: &str, st: &Value) {
    let stan2 = stan.clone();
    let pid2 = pid.to_owned();
    let st2 = st.clone();
    let wynik = w_tle(move || koniec_ze_statusu_sync(&stan2, &pid2, &st2)).await;
    if matches!(wynik, Ok(Some(_))) {
        stan.rej.obudz();
    }
}

fn koniec_ze_statusu_sync(
    stan: &Stan,
    pid: &str,
    st: &Value,
) -> Result<Option<Map<String, Value>>, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    let hub = stan.rej.hub().clone();
    z_baza(&home, |db, k| {
        let Some(p) = db.przebieg_baza(db.polaczenie(), pid)? else {
            return Ok(None);
        };
        if p.get("stan")
            .and_then(Value::as_str)
            .is_some_and(|s| hq_rozmowy::STANY_KONCOWE.contains(&s))
        {
            return Ok(None);
        }
        let status = st.get("status").and_then(Value::as_str).unwrap_or("");
        let (stan_out, blad): (&str, Option<Value>) = match status {
            "completed" => ("gotowe", None),
            "failed" => {
                let powod_val = st.get("turn_exit_reason").cloned().unwrap_or(Value::Null);
                let powod = match &powod_val {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    inne if prawdziwa(inne) => tekst_pythona(inne),
                    _ => String::new(),
                };
                let surowy = st
                    .get("error")
                    .filter(|v| prawdziwa(*v))
                    .map(tekst_wartosci)
                    .unwrap_or_default();
                let surowy = crate::utajnij(&surowy).chars().take(300).collect::<String>();
                let klucz = powod.split('(').next().unwrap_or("").to_owned();
                let znany = matches!(
                    klucz.as_str(),
                    "max_iterations"
                        | "max_iterations_reached"
                        | "iteration_budget"
                        | "iteration_budget_exhausted"
                        | "budget_exhausted"
                        | "provider_error"
                        | "model_error"
                        | "empty_response"
                        | "timeout"
                        | "context_overflow"
                        | "context_length_exceeded"
                        | "auth_error"
                        | "credentials"
                        | "rate_limited"
                        | "interrupted"
                );
                let mut b = Map::new();
                b.insert("kod".to_owned(), Value::String("model".to_owned()));
                if znany {
                    let klucz_val = Value::String(klucz);
                    b.insert(
                        "komunikat".to_owned(),
                        Value::String(przyczyna(Some(&klucz_val))),
                    );
                    b.insert("szczegoly".to_owned(), Value::String(surowy));
                } else {
                    b.insert(
                        "komunikat".to_owned(),
                        Value::String("Praca się nie udała".to_owned()),
                    );
                    b.insert(
                        "komunikat_en".to_owned(),
                        Value::String("The work failed".to_owned()),
                    );
                    let szczegoly = [powod.clone(), surowy]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · ");
                    b.insert("szczegoly".to_owned(), Value::String(szczegoly));
                }
                b.insert("powod_hermesa".to_owned(), powod_val);
                ("blad", Some(Value::Object(b)))
            }
            "cancelled" => {
                if p.get("stop_lokalny").is_some_and(prawdziwa) {
                    ("zatrzymane", None)
                } else {
                    ("przerwane", None)
                }
            }
            "interrupted" => ("przerwane", None),
            _ => return Ok(None),
        };
        let mut pola = Map::new();
        if let Some(Value::Object(z)) = p.get("zgoda")
            && !z.is_empty()
            && !z.get("wygasla").is_some_and(prawdziwa)
        {
            pola.insert("zgoda".to_owned(), Value::Null);
        }
        if let Some(b) = blad {
            pola.insert("blad".to_owned(), b);
        }
        let nowy = przejdz(db, k, &hub, &p, stan_out, None, false, pola)?;
        if nowy.get("stan").and_then(Value::as_str) != Some(stan_out) {
            return Ok(Some(nowy));
        }
        Ok(Some(nowy))
    })
}

// ------------------------------------------------------------------------------------------- dopisz

enum DopiszPrzygotowanie {
    Powtorka(Map<String, Value>),
    Kolejka,
    Nowy {
        q: Map<String, Value>,
        aktywny: bool,
        profil: String,
        run_id: String,
        omp: bool,
    },
}

fn przygotuj_dopisz_sync(
    stan: &Stan,
    pid: &str,
    body: &DopiszBody,
    podpis: Option<&str>,
) -> Result<DopiszPrzygotowanie, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    let hub = stan.rej.hub().clone();
    z_baza(&home, |db, k| {
        let p = db
            .przebieg_baza(db.polaczenie(), pid)?
            .ok_or_else(|| {
                BladAkcji::Http(crate::blad(
                    404,
                    "brak",
                    BRAK_PRACY_PL,
                    BRAK_PRACY_EN,
                ))
            })?;
        let wid = p
            .get("watek_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let w = sprawdz_watek(db.watek_baza(db.polaczenie(), &wid)?, false)?;
        if let Some(klucz) = body.klucz.as_deref()
            && let Some(jest) = db.wpis_po_kluczu_baza(db.polaczenie(), &wid, klucz)?
        {
            let dane = jest
                .get("dane")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let dopisane_ok = dane
                .get("dopisane_do")
                .and_then(Value::as_str)
                == Some(pid);
            let tekst_ok = jest.get("tekst").and_then(Value::as_str) == Some(body.tekst.as_str());
            let stored = dane
                .get("odcisk_wysylki")
                .cloned()
                .unwrap_or(Value::Null);
            let podpis_val = podpis
                .map(|s| Value::String(s.to_owned()))
                .unwrap_or(Value::Null);
            if !(dopisane_ok && tekst_ok && stored == podpis_val) {
                return Err(BladAkcji::Http(crate::blad(
                    409,
                    "klucz_zajety",
                    KLUCZ_ZAJETY_DOPISZ_PL,
                    KLUCZ_ZAJETY_DOPISZ_EN,
                )));
            }
            let jest_id = jest.get("id").cloned().unwrap_or(Value::Null);
            let q = db
                .przebiegi_watku(db.polaczenie(), &wid, false)?
                .into_iter()
                .find(|q| q.get("wpis_id") == Some(&jest_id))
                .unwrap_or_else(|| p.clone());
            return Ok(DopiszPrzygotowanie::Powtorka(q));
        }
        let powtorka_kolejki = body.klucz.as_deref().is_some_and(|k| {
            payload_get(&p, "klucz_dopisz").and_then(Value::as_str) == Some(k)
        });
        if p.get("stan").and_then(Value::as_str) == Some("kolejka") || powtorka_kolejki {
            if !body.tekst.is_empty() {
                let kod = if powtorka_kolejki {
                    "klucz_zajety"
                } else {
                    "nieaktywny"
                };
                return Err(BladAkcji::Http(crate::blad(
                    409,
                    kod,
                    KLUCZ_ZAJETY_KOLEJKA_PL,
                    KLUCZ_ZAJETY_KOLEJKA_EN,
                )));
            }
            return Ok(DopiszPrzygotowanie::Kolejka);
        }
        if system::py_strip(&body.tekst).is_empty() {
            return Err(BladAkcji::Http(crate::blad(
                422,
                "zle_dane",
                NIE_MA_DOPISAC_PL,
                NIE_MA_DOPISAC_EN,
            )));
        }
        let agent = p
            .get("agent")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let stan_p = p.get("stan").and_then(Value::as_str).unwrap_or("");
        let ma_run = p.get("run_id").is_some_and(prawdziwa);
        let omp_target = p.get("zaplecze").and_then(Value::as_str) == Some("omp");
        if !matches!(stan_p, "pracuje" | "czeka_na_ture" | "przyjety") || !(ma_run || omp_target) {
            return Err(BladAkcji::Http(crate::blad(
                409,
                "nieaktywny",
                DOPISZ_NIEAKTYWNY_PL,
                DOPISZ_NIEAKTYWNY_EN,
            )));
        }
        let koord = w
            .get("koordynator")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("jarvo");
        let tryb = if agent.as_str() == koord {
            "jarvo"
        } else {
            "bezposrednio"
        };
        let mut dane = Map::new();
        dane.insert("dopisane_do".to_owned(), Value::String(pid.to_owned()));
        if let Some(podpis) = podpis {
            dane.insert(
                "odcisk_wysylki".to_owned(),
                Value::String(podpis.to_owned()),
            );
        }
        let rola = p
            .get("rola")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("rozmowa")
            .to_owned();
        let lancuch_id = p
            .get("lancuch_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let wynik_tx = z_tx_akcji(db, k, |k| -> Result<(Map<String, Value>, Map<String, Value>, Map<String, Value>, bool, Option<Map<String, Value>>), BladAkcji> {
            let adresaci = [Value::String(agent.clone())];
            let w = db.dodaj_wpis(
                k,
                &wid,
                "wlasciciel",
                &body.tekst,
                &body.tekst,
                &adresaci,
                tryb,
                &[],
                &[],
                &dane,
                body.klucz.as_deref(),
                None,
            )?;
            if w.get("powtorzony").is_some_and(prawdziwa) {
                return Err(BladAkcji::Http(crate::blad(
                    409,
                    "klucz_zajety",
                    KLUCZ_ZAJETY_WPIS_PL,
                    KLUCZ_ZAJETY_WPIS_EN,
                )));
            }
            let w_id = w.get("id").cloned().unwrap_or(Value::Null);
            let w_at = w
                .get("utworzony_at")
                .and_then(Value::as_f64)
                .unwrap_or_else(czas_systemowy);
            let q = zlec(
                db,
                k,
                &wid,
                Some(&w_id),
                &agent,
                &body.tekst,
                &[],
                &rola,
                "wlasciciel",
                None,
                &lancuch_id,
                None,
                None,
                0,
                false,
            )?;
            db.aktywnosc(
                k,
                &wid,
                w_at,
                Some(format!("Ty: {}", body.tekst)),
                0,
                None,
                None,
            )?;
            db.przeczytane(k, &wid, w_at)?;
            let aktualny = db.przebieg_baza(db.polaczenie(), pid)?;
            let aktywny = aktualny.as_ref().is_some_and(|t| {
                matches!(
                    t.get("stan").and_then(Value::as_str),
                    Some("przyjety" | "pracuje" | "czeka_na_ture")
                )
            });
            let q_kolejka = q.clone();
            let q_dopisany = if aktywny {
                let q_id = q
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let mut zm = Map::new();
                zm.insert("stan".to_owned(), Value::String("dopisany".to_owned()));
                zm.insert("powod".to_owned(), Value::String(String::new()));
                zm.insert("dopisany_do".to_owned(), Value::String(pid.to_owned()));
                db.zmien_przebieg(k, &q_id, zm)?.unwrap_or(q)
            } else {
                q
            };
            Ok((
                w,
                q_kolejka,
                q_dopisany,
                aktywny,
                if aktywny { aktualny } else { None },
            ))
        });
        let (w, q_kolejka, q_dopisany, aktywny, target) = match wynik_tx {
            Ok(v) => v,
            Err(BladAkcji::Sqlite(e)) if e.czy_sqlite() => {
                return Err(BladAkcji::Http(crate::blad(
                    503,
                    "zapis_wysylki",
                    ZAPIS_DOPISKU_PL,
                    ZAPIS_DOPISKU_EN,
                )));
            }
            Err(e) => return Err(e),
        };
        let mut dane_wpisu = Map::new();
        dane_wpisu.insert("watek_id".to_owned(), Value::String(wid.clone()));
        dane_wpisu.insert("wpis".to_owned(), Value::Object(w.clone()));
        hub.nadaj("watek.wpis", Value::Object(dane_wpisu), Some(wid.as_str()));
        nadaj_stan_przebiegu(&hub, &q_kolejka);
        status_watku(db, k, &hub, &wid)?;
        let swiezy = db
            .watek_baza(db.polaczenie(), &wid)?
            .unwrap_or_default();
        let mut dane_zmiany = Map::new();
        dane_zmiany.insert("watek".to_owned(), Value::Object(watek_krotki(&swiezy)));
        hub.nadaj("watek.zmiana", Value::Object(dane_zmiany), None);
        if aktywny {
            nadaj_stan_przebiegu(&hub, &q_dopisany);
            status_watku(db, k, &hub, &wid)?;
        }
        let target = target.unwrap_or_else(|| p.clone());
        let profil = profil_bramy(&target);
        let run_id = target
            .get("run_id")
            .filter(|v| prawdziwa(*v))
            .map(tekst_wartosci)
            .unwrap_or_default();
        let omp = target.get("zaplecze").and_then(Value::as_str) == Some("omp");
        Ok(DopiszPrzygotowanie::Nowy {
            q: if aktywny { q_dopisany } else { q_kolejka },
            aktywny,
            profil,
            run_id,
            omp,
        })
    })
}

fn finalize_po_steerze_sync(
    stan: &Stan,
    q_id: &str,
    fallback: &Map<String, Value>,
) -> Result<Map<String, Value>, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    let hub = stan.rej.hub().clone();
    z_baza(&home, |db, k| {
        let q = db
            .przebieg_baza(db.polaczenie(), q_id)?
            .unwrap_or_else(|| fallback.clone());
        nadaj_stan_przebiegu(&hub, &q);
        if let Some(wid) = q.get("watek_id").and_then(Value::as_str) {
            status_watku(db, k, &hub, wid)?;
        }
        Ok(q)
    })
}

fn revert_new_dopisz_sync(
    stan: &Stan,
    q_id: &str,
    fallback: &Map<String, Value>,
) -> Result<Map<String, Value>, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    let hub = stan.rej.hub().clone();
    z_baza(&home, |db, k| {
        let q = db
            .przebieg_baza(db.polaczenie(), q_id)?
            .unwrap_or_else(|| fallback.clone());
        let cel_id = q.get("dopisany_do").and_then(Value::as_str).unwrap_or("");
        let cel = db.przebieg_baza(db.polaczenie(), cel_id)?;
        let powod = if cel.as_ref().is_some_and(|c| {
            c.get("stop_lokalny").is_some_and(prawdziwa)
                || matches!(
                    c.get("stan").and_then(Value::as_str),
                    Some("zatrzymywanie" | "zatrzymane")
                )
        }) {
            "wstrzymane"
        } else {
            "start"
        };
        let mut pola = Map::new();
        pola.insert("dopisany_do".to_owned(), Value::Null);
        przejdz(db, k, &hub, &q, "kolejka", Some(powod), false, pola)
    })
}

enum KolejkaPrzygotowanie {
    Powtorka(Map<String, Value>),
    Wyslij {
        q: Map<String, Value>,
        target_id: String,
        powod_orig: String,
        payload_orig: Map<String, Value>,
        klucz: Option<String>,
        prosba: String,
        profil: String,
        run_id: String,
        omp: bool,
    },
}

fn przygotuj_dopisz_kolejke_sync(
    stan: &Stan,
    pid: &str,
    klucz: Option<&str>,
) -> Result<KolejkaPrzygotowanie, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    let hub = stan.rej.hub().clone();
    z_baza(&home, |db, k| {
        let q = db
            .przebieg_baza(db.polaczenie(), pid)?
            .ok_or_else(|| {
                BladAkcji::Http(crate::blad(
                    404,
                    "brak",
                    BRAK_PRACY_PL,
                    BRAK_PRACY_EN,
                ))
            })?;
        if let Some(k) = klucz
            && payload_get(&q, "klucz_dopisz").and_then(Value::as_str) == Some(k)
        {
            return Ok(KolejkaPrzygotowanie::Powtorka(q));
        }
        if q.get("stan").and_then(Value::as_str) != Some("kolejka") {
            return Err(BladAkcji::Http(crate::blad(
                409,
                "nieaktywny",
                KOLEJKA_NIE_CZEKA_PL,
                KOLEJKA_NIE_CZEKA_EN,
            )));
        }
        let wid = q
            .get("watek_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let agent = q
            .get("agent")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let (akt, mut powod) = do_dopisania(db, &wid, &agent)?;
        if akt.is_none()
            && powod.is_empty()
            && q.get("powod").and_then(Value::as_str) == Some("tura")
        {
            powod = "inny_kanal".to_owned();
        }
        let rola_q = q
            .get("rola")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("rozmowa");
        let Some(target) = akt.filter(|_| rola_q == "rozmowa") else {
            let (pl, en) = powod_dopisku(&powod);
            let powod_dane = if powod.is_empty() {
                "wolny".to_owned()
            } else {
                powod.clone()
            };
            return Err(BladAkcji::Http(blad_dane(
                409,
                "nieaktywny",
                pl,
                en,
                &[("powod", Value::String(powod_dane))],
            )));
        };
        let target_id = target
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let wynik_tx = z_tx_akcji(db, k, |k| -> Result<(Map<String, Value>, Map<String, Value>, String, String), BladAkcji> {
            let q2 = db
                .przebieg_baza(db.polaczenie(), pid)?
                .ok_or_else(|| {
                    BladAkcji::Http(crate::blad(
                        409,
                        "nieaktywny",
                        KOLEJKA_NIE_CZEKA_PL,
                        KOLEJKA_NIE_CZEKA_EN,
                    ))
                })?;
            if q2.get("stan").and_then(Value::as_str) != Some("kolejka") {
                return Err(BladAkcji::Http(crate::blad(
                    409,
                    "nieaktywny",
                    KOLEJKA_NIE_CZEKA_PL,
                    KOLEJKA_NIE_CZEKA_EN,
                )));
            }
            let payload_orig: Map<String, Value> = match q2.get("payload") {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            let mut payload_now = payload_orig.clone();
            if let Some(k) = klucz {
                payload_now.insert("klucz_dopisz".to_owned(), Value::String(k.to_owned()));
            }
            let powod_orig = q2
                .get("powod")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("start")
                .to_owned();
            let mut zm = Map::new();
            zm.insert("stan".to_owned(), Value::String("dopisany".to_owned()));
            zm.insert("powod".to_owned(), Value::String(String::new()));
            zm.insert(
                "dopisany_do".to_owned(),
                Value::String(target_id.clone()),
            );
            if klucz.is_some() {
                zm.insert("payload".to_owned(), Value::Object(payload_now));
            }
            let nowy = db.zmien_przebieg(k, pid, zm)?.unwrap_or(q2);
            let prosba = payload_orig
                .get("prosba")
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    inne if prawdziwa(inne) => tekst_wartosci(inne),
                    _ => String::new(),
                })
                .unwrap_or_default();
            Ok((nowy, payload_orig, powod_orig, prosba))
        });
        let (nowy, payload_orig, powod_orig, prosba) = match wynik_tx {
            Ok(v) => v,
            Err(e) => return Err(e),
        };
        nadaj_stan_przebiegu(&hub, &nowy);
        status_watku(db, k, &hub, &wid)?;
        Ok(KolejkaPrzygotowanie::Wyslij {
            q: nowy,
            target_id,
            powod_orig,
            payload_orig,
            klucz: klucz.map(|s| s.to_owned()),
            prosba,
            profil: profil_bramy(&target),
            run_id: target
                .get("run_id")
                .filter(|v| prawdziwa(*v))
                .map(tekst_wartosci)
                .unwrap_or_default(),
            omp: target.get("zaplecze").and_then(Value::as_str) == Some("omp"),
        })
    })
}

#[allow(clippy::too_many_arguments)]
fn revert_kolejka_dopisz_sync(
    stan: &Stan,
    q_id: &str,
    target_id: &str,
    powod_orig: &str,
    payload_orig: &Map<String, Value>,
    had_klucz: bool,
    fallback: &Map<String, Value>,
) -> Result<Map<String, Value>, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    let hub = stan.rej.hub().clone();
    z_baza(&home, |db, k| {
        let q = db
            .przebieg_baza(db.polaczenie(), q_id)?
            .unwrap_or_else(|| fallback.clone());
        let cel = db.przebieg_baza(db.polaczenie(), target_id)?;
        let powod = if cel.as_ref().is_some_and(|c| {
            c.get("stop_lokalny").is_some_and(prawdziwa)
                || matches!(
                    c.get("stan").and_then(Value::as_str),
                    Some("zatrzymywanie" | "zatrzymane")
                )
        }) {
            "wstrzymane"
        } else {
            powod_orig
        };
        let mut pola = Map::new();
        pola.insert("dopisany_do".to_owned(), Value::Null);
        if had_klucz {
            pola.insert(
                "payload".to_owned(),
                Value::Object(payload_orig.clone()),
            );
        }
        przejdz(db, k, &hub, &q, "kolejka", Some(powod), false, pola)
    })
}

async fn akcja_dopisz_kolejki(
    stan: &Stan,
    pid: &str,
    klucz: Option<String>,
) -> Result<Map<String, Value>, BladAkcji> {
    let stan2 = stan.clone();
    let pid2 = pid.to_owned();
    let klucz2 = klucz.clone();
    let przygotowanie = match w_tle(move || {
        przygotuj_dopisz_kolejke_sync(&stan2, &pid2, klucz2.as_deref())
    })
    .await
    {
        Ok(v) => v,
        Err(e) => return Err(e),
    };
    let (q, target_id, powod_orig, payload_orig, prosba, profil, run_id, omp) = match przygotowanie {
        KolejkaPrzygotowanie::Powtorka(q) => return Ok(q),
        KolejkaPrzygotowanie::Wyslij {
            q,
            target_id,
            powod_orig,
            payload_orig,
            prosba,
            profil,
            run_id,
            omp,
            ..
        } => (q, target_id, powod_orig, payload_orig, prosba, profil, run_id, omp),
    };
    let q_id = q
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if omp {
        stan.rej.obudz();
        return Ok(q);
    }
    let brama = stan.rej.brama().clone();
    match brama.dopisz(&profil, &run_id, &prosba).await {
        Ok(_) => {
            let stan2 = stan.clone();
            let q_id2 = q_id.clone();
            let q_fallback = q.clone();
            w_tle(move || finalize_po_steerze_sync(&stan2, &q_id2, &q_fallback)).await
        }
        Err(e) => {
            let niepewne = e.dotarlo
                || matches!(e.status, Some(200 | 201 | 202 | 408))
                || e.status.unwrap_or(0) >= 500;
            if niepewne {
                let stan2 = stan.clone();
                let q_id2 = q_id.clone();
                let q_fallback = q.clone();
                w_tle(move || finalize_po_steerze_sync(&stan2, &q_id2, &q_fallback)).await
            } else {
                let stan2 = stan.clone();
                let q_id2 = q_id.clone();
                let target2 = target_id.clone();
                let powod2 = powod_orig.clone();
                let payload2 = payload_orig.clone();
                let fallback = q.clone();
                let had_klucz = klucz.is_some();
                let _ = w_tle(move || {
                    revert_kolejka_dopisz_sync(
                        &stan2,
                        &q_id2,
                        &target2,
                        &powod2,
                        &payload2,
                        had_klucz,
                        &fallback,
                    )
                })
                .await;
                stan.rej.obudz();
                Err(BladAkcji::Http(crate::blad(
                    409,
                    "nieaktywny",
                    DOPISZ_KONCZY_PL,
                    DOPISZ_KONCZY_EN,
                )))
            }
        }
    }
}

// ------------------------------------------------------------------------------------------- ponów

fn ponow_sync(stan: &Stan, pid: &str) -> Result<Map<String, Value>, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    let hub = stan.rej.hub().clone();
    z_baza(&home, |db, k| {
        let p = db
            .przebieg_baza(db.polaczenie(), pid)?
            .ok_or_else(|| {
                BladAkcji::Http(crate::blad(
                    404,
                    "brak",
                    BRAK_PRACY_PL,
                    BRAK_PRACY_EN,
                ))
            })?;
        let stan_p = p.get("stan").and_then(Value::as_str).unwrap_or("");
        if !matches!(stan_p, "blad" | "przerwane" | "zgubione" | "zatrzymane") {
            return Err(BladAkcji::Http(crate::blad(
                409,
                "nieaktywny",
                PONOW_NIEAKTYWNY_PL,
                PONOW_NIEAKTYWNY_EN,
            )));
        }
        if !tura_tla(&p).is_empty() {
            return Err(BladAkcji::Http(crate::blad(
                409,
                "nieaktywny",
                PONOW_TLO_PL,
                PONOW_TLO_EN,
            )));
        }
        if let Some(juz) = ponowienie(db, &p)? {
            return Ok(juz);
        }
        let payload = match p.get("payload") {
            Some(Value::Object(m)) if !m.is_empty() => m.clone(),
            _ => {
                return Err(BladAkcji::Http(crate::blad(
                    409,
                    "brak_tresci",
                    BRAK_TRESCI_PL,
                    BRAK_TRESCI_EN,
                )));
            }
        };
        let wid = p
            .get("watek_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let agent = p
            .get("agent")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let rola = p
            .get("rola")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("rozmowa")
            .to_owned();
        let zrodlo = p
            .get("zrodlo")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("wlasciciel")
            .to_owned();
        let lancuch_id = p
            .get("lancuch_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let mut jest = p.get("user_msg_id").is_some_and(prawdziwa);
        if !jest
            && p.get("payload_sha").is_some_and(prawdziwa)
            && p.get("wyslany_at").is_some_and(prawdziwa)
        {
            let profil = profil_bramy(&p);
            let sesje: Vec<String> = db
                .sesje_watku(
                    db.polaczenie(),
                    &wid,
                    Some(profil.as_str()),
                    Some(rola.as_str()),
                )?
                .into_iter()
                .filter_map(|s| s.get("sesja_id").and_then(Value::as_str).map(str::to_owned))
                .collect();
            let sha = p
                .get("payload_sha")
                .and_then(Value::as_str)
                .unwrap_or("");
            let od_ts = p
                .get("wyslany_at")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                - OKNO_SHA;
            if nasz_wiersz(&home, &profil, &sesje, sha, od_ts).is_some() {
                jest = true;
            }
            if let Some(juz) = ponowienie(db, &p)? {
                return Ok(juz);
            }
        }
        let blad_obj = p
            .get("blad")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let blad_kod = blad_obj
            .get("kod")
            .and_then(Value::as_str)
            .unwrap_or("");
        let czat = payload.get("czat").is_some_and(prawdziwa);
        let hop = int_opcja(p.get("hop"));
        let q = if jest || blad_kod == "bez_odpowiedzi" {
            let powod = match stan_p {
                "przerwane" => "praca przerwana".to_owned(),
                "zgubione" => "połączenie z pracą zerwane".to_owned(),
                "zatrzymane" => "zatrzymana".to_owned(),
                _ => przyczyna(blad_obj.get("powod_hermesa")).to_lowercase(),
            };
            let tekst = if blad_kod == "bez_odpowiedzi" {
                let kroki = match blad_obj.get("kroki") {
                    Some(v) if prawdziwa(v) => match v {
                        Value::String(s) => s.clone(),
                        inne => tekst_pythona(inne),
                    },
                    _ => "wielu".to_owned(),
                };
                KONTYNUACJA_BEZ_ODPOWIEDZI.replace("{kroki}", &kroki)
            } else {
                KONTYNUACJA.replace("{powod}", &powod)
            };
            zlec(
                db,
                k,
                &wid,
                p.get("wpis_id"),
                &agent,
                &tekst,
                &[],
                &rola,
                &zrodlo,
                p.get("autor"),
                &lancuch_id,
                Some(tekst.as_str()),
                Some(pid),
                hop,
                czat,
            )?
        } else {
            let prosba = payload
                .get("prosba")
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    inne if prawdziwa(inne) => tekst_wartosci(inne),
                    _ => String::new(),
                })
                .unwrap_or_default();
            let obrazy: Vec<Value> = match payload.get("obrazy") {
                Some(Value::Array(lista)) => lista.clone(),
                _ => Vec::new(),
            };
            zlec(
                db,
                k,
                &wid,
                p.get("wpis_id"),
                &agent,
                &prosba,
                &obrazy,
                &rola,
                &zrodlo,
                p.get("autor"),
                &lancuch_id,
                None,
                Some(pid),
                hop,
                czat,
            )?
        };
        oglos_zlecenia(db, k, &hub, &wid, &[q.clone()])?;
        Ok(q)
    })
}

// ------------------------------------------------------------------------------------------- trasy

async fn stop(State(stan): State<Stan>, request: Request) -> Response {
    stop_impl(stan, request).await
}

async fn stop_impl(stan: Stan, request: Request) -> Response {
    let (czesci, _cialo) = request.into_parts();
    let sciezka = czesci.uri.path().to_owned();
    let naglowki = czesci.headers;
    if let Some(odp) = sprawdz_silnik(&naglowki) {
        return odp;
    }
    let pid = pid_z_sciezki(&sciezka);
    if !poprawny_przebieg(&pid) {
        return crate::blad(404, "brak", BRAK_PRACY_PL, BRAK_PRACY_EN);
    }
    let stan2 = stan.clone();
    let pid2 = pid.clone();
    let etap = match w_tle(move || stop_przygotuj_sync(&stan2, &pid2)).await {
        Ok(v) => v,
        Err(e) => return blad_z_akcji(e),
    };
    match etap {
        StopEtap::Gotowe(p) => {
            stan.rej.obudz();
            odpowiedz_przebieg(202, &p, stan.rej.hub())
        }
        StopEtap::WyslijStop {
            p,
            profil,
            run_id,
        } => {
            let gen = proba_stopu_once(&stan, &pid, &profil, &run_id, false, None).await;
            if let Some(gen) = gen {
                spawn_retry_stop(stan.clone(), pid.clone(), gen);
            }
            stan.rej.obudz();
            let nowy = wczytaj_przebieg(&stan, &pid).await.unwrap_or(p);
            odpowiedz_przebieg(202, &nowy, stan.rej.hub())
        }
    }
}

async fn zatrzymaj(State(stan): State<Stan>, request: Request) -> Response {
    stop_impl(stan, request).await
}

async fn anuluj(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, _cialo) = request.into_parts();
    let sciezka = czesci.uri.path().to_owned();
    let naglowki = czesci.headers;
    if let Some(odp) = sprawdz_silnik(&naglowki) {
        return odp;
    }
    let pid = pid_z_sciezki(&sciezka);
    if !poprawny_przebieg(&pid) {
        return crate::blad(404, "brak", BRAK_PRACY_PL, BRAK_PRACY_EN);
    }
    let stan2 = stan.clone();
    let pid2 = pid.clone();
    match w_tle(move || akcja_anuluj_sync(&stan2, &pid2)).await {
        Ok(p) => {
            stan.rej.obudz();
            odpowiedz_przebieg(200, &p, stan.rej.hub())
        }
        Err(e) => blad_z_akcji(e),
    }
}

async fn wyslij(State(stan): State<Stan>, request: Request) -> Response {
    wyslij_impl(stan, request).await
}

async fn wyslij_impl(stan: Stan, request: Request) -> Response {
    let (czesci, _cialo) = request.into_parts();
    let sciezka = czesci.uri.path().to_owned();
    let naglowki = czesci.headers;
    if let Some(odp) = sprawdz_silnik(&naglowki) {
        return odp;
    }
    let pid = pid_z_sciezki(&sciezka);
    if !poprawny_przebieg(&pid) {
        return crate::blad(404, "brak", BRAK_PRACY_PL, BRAK_PRACY_EN);
    }
    let stan2 = stan.clone();
    let pid2 = pid.clone();
    match w_tle(move || akcja_wyslij_teraz_sync(&stan2, &pid2)).await {
        Ok(p) => {
            stan.rej.obudz();
            odpowiedz_przebieg(200, &p, stan.rej.hub())
        }
        Err(e) => blad_z_akcji(e),
    }
}

async fn wyslij_teraz(State(stan): State<Stan>, request: Request) -> Response {
    wyslij_impl(stan, request).await
}

struct OdpowiedzGuard {
    set: Arc<Mutex<HashSet<String>>>,
    id: String,
}

impl Drop for OdpowiedzGuard {
    fn drop(&mut self) {
        let mut g = zablokuj(&self.set);
        g.remove(&self.id);
    }
}

async fn zgoda(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let sciezka = czesci.uri.path().to_owned();
    let naglowki = czesci.headers;
    let body = match czytaj_zgoda(&naglowki, cialo).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    if let Some(odp) = sprawdz_silnik(&naglowki) {
        return odp;
    }
    let pid = pid_z_sciezki(&sciezka);
    if !poprawny_przebieg(&pid) {
        return crate::blad(404, "brak", BRAK_PRACY_PL, BRAK_PRACY_EN);
    }
    let stan2 = stan.clone();
    let pid2 = pid.clone();
    let wybor2 = body.wybor.clone();
    let rid2 = body.request_id.clone();
    let ok = match w_tle(move || zgoda_sprawdz_sync(&stan2, &pid2, &wybor2, &rid2)).await {
        Ok(v) => v,
        Err(e) => return blad_z_akcji(e),
    };
    {
        let mut g = zablokuj(&stan.odpowiedziane);
        if g.contains(&body.request_id) {
            return crate::blad(409, "zgoda_w_toku", ZGODA_W_TOKU_PL, ZGODA_W_TOKU_EN);
        }
        g.insert(body.request_id.clone());
    }
    let guard = OdpowiedzGuard {
        set: stan.odpowiedziane.clone(),
        id: body.request_id.clone(),
    };
    let brama = stan.rej.brama().clone();
    let wynik = brama
        .zgoda(&ok.profil, &ok.run_id, &body.wybor, &body.request_id)
        .await;
    drop(guard);
    match wynik {
        Ok(_) => {
            let stan2 = stan.clone();
            let pid2 = pid.clone();
            let rid3 = body.request_id.clone();
            match w_tle(move || zgoda_ok_sync(&stan2, &pid2, &rid3)).await {
                Ok(p) => odpowiedz_przebieg(200, &p, stan.rej.hub()),
                Err(e) => blad_z_akcji(e),
            }
        }
        Err(e) => {
            if e.status == Some(409)
                || matches!(
                    e.typ.as_deref(),
                    Some("approval_not_pending" | "approval_not_active")
                )
            {
                let stan2 = stan.clone();
                let pid2 = pid.clone();
                let rid3 = body.request_id.clone();
                match w_tle(move || zgoda_wygas_po_bramie_sync(&stan2, &pid2, &rid3)).await {
                    Ok(_) => blad_wewnetrzny(),
                    Err(e) => blad_z_akcji(e),
                }
            } else {
                crate::blad(503, "brama", BRAMA_503_PL, BRAMA_503_EN)
            }
        }
    }
}

async fn dopisz(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let sciezka = czesci.uri.path().to_owned();
    let naglowki = czesci.headers;
    let guard = match rezerwuj_tempo(&stan.tempo, &naglowki) {
        Ok(g) => g,
        Err(r) => return r,
    };
    let body = match czytaj_dopisz(&naglowki, cialo).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    if let Some(odp) = sprawdz_silnik(&naglowki) {
        return odp;
    }
    let pid = pid_z_sciezki(&sciezka);
    if !poprawny_przebieg(&pid) {
        return crate::blad(404, "brak", BRAK_PRACY_PL, BRAK_PRACY_EN);
    }
    let _zamek = stan.dopisz_zamek.lock().await;
    let podpis = if body.klucz.is_some() && !body.tekst.is_empty() {
        Some(odcisk_dopisz(&body))
    } else {
        None
    };
    let stan2 = stan.clone();
    let pid2 = pid.clone();
    let body2 = DopiszBody {
        tekst: body.tekst.clone(),
        klucz: body.klucz.clone(),
    };
    let podpis2 = podpis.clone();
    let przygotowanie = match w_tle(move || {
        przygotuj_dopisz_sync(&stan2, &pid2, &body2, podpis2.as_deref())
    })
    .await
    {
        Ok(v) => v,
        Err(e) => return blad_z_akcji(e),
    };
    match przygotowanie {
        DopiszPrzygotowanie::Powtorka(q) => {
            odpowiedz_przebieg(200, &q, stan.rej.hub())
        }
        DopiszPrzygotowanie::Kolejka => {
            match akcja_dopisz_kolejki(&stan, &pid, body.klucz.clone()).await {
                Ok(q) => odpowiedz_przebieg(200, &q, stan.rej.hub()),
                Err(e) => blad_z_akcji(e),
            }
        }
        DopiszPrzygotowanie::Nowy {
            q,
            aktywny,
            profil,
            run_id,
            omp,
        } => {
            guard.keep();
            if !aktywny {
                stan.rej.obudz();
                return odpowiedz_przebieg(200, &q, stan.rej.hub());
            }
            let q_id = q
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if omp {
                stan.rej.obudz();
                return odpowiedz_przebieg(200, &q, stan.rej.hub());
            }
            let brama = stan.rej.brama().clone();
            match brama.dopisz(&profil, &run_id, &body.tekst).await {
                Ok(_) => {
                    let stan2 = stan.clone();
                    let q_id2 = q_id.clone();
                    let fallback = q.clone();
                    match w_tle(move || finalize_po_steerze_sync(&stan2, &q_id2, &fallback)).await {
                        Ok(q2) => odpowiedz_przebieg(200, &q2, stan.rej.hub()),
                        Err(e) => blad_z_akcji(e),
                    }
                }
                Err(e) => {
                    let niepewne = e.dotarlo
                        || matches!(e.status, Some(200 | 201 | 202 | 408))
                        || e.status.unwrap_or(0) >= 500;
                    if niepewne {
                        let stan2 = stan.clone();
                        let q_id2 = q_id.clone();
                        let fallback = q.clone();
                        match w_tle(move || {
                            finalize_po_steerze_sync(&stan2, &q_id2, &fallback)
                        })
                        .await
                        {
                            Ok(q2) => odpowiedz_przebieg(200, &q2, stan.rej.hub()),
                            Err(e) => blad_z_akcji(e),
                        }
                    } else {
                        let stan2 = stan.clone();
                        let q_id2 = q_id.clone();
                        let fallback = q.clone();
                        match w_tle(move || {
                            revert_new_dopisz_sync(&stan2, &q_id2, &fallback)
                        })
                        .await
                        {
                            Ok(q2) => {
                                stan.rej.obudz();
                                odpowiedz_przebieg(200, &q2, stan.rej.hub())
                            }
                            Err(e) => blad_z_akcji(e),
                        }
                    }
                }
            }
        }
    }
}

async fn ponow(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, _cialo) = request.into_parts();
    let sciezka = czesci.uri.path().to_owned();
    let naglowki = czesci.headers;
    if let Some(odp) = sprawdz_silnik(&naglowki) {
        return odp;
    }
    let pid = pid_z_sciezki(&sciezka);
    if !poprawny_przebieg(&pid) {
        return crate::blad(404, "brak", BRAK_PRACY_PL, BRAK_PRACY_EN);
    }
    let stan2 = stan.clone();
    let pid2 = pid.clone();
    match w_tle(move || ponow_sync(&stan2, &pid2)).await {
        Ok(p) => {
            stan.rej.obudz();
            odpowiedz_przebieg(202, &p, stan.rej.hub())
        }
        Err(e) => blad_z_akcji(e),
    }
}
