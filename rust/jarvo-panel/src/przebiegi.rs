//! Akcje przebiegów aplikacji Jarvo (`hq/plugin/trasy_rozmow.py` i `hq/plugin/przebiegi.py`):
//! `POST /przebiegi/{pid}/stop`, `.../zatrzymaj`, `.../anuluj`, `.../wyslij`, `.../wyslij-teraz`,
//! `.../zgoda`, `.../dopisz` i `.../ponow`, bez prefiksu wtyczki. Rodzic dokłada prefiks, klucz panelu i
//! globalny CSRF zapisu. Akcje, przejścia i widok wykonuje `Rejestr`; tu jest tylko walidacja HTTP,
//! tempo, zapis nowego wpisu dopisku i odpowiedź.

use std::collections::{HashMap, VecDeque};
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
use jarvo_rdzen::hq_rozmowy::{BazaSqlite, BladSqlite, Kontekst, Rozmowy};
use jarvo_rdzen::system;
use percent_encoding::percent_decode_str;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

const SILNIK_PL: &str = "Silnik rozmów nie działa: odśwież stronę albo zajrzyj do Ustawienia › Stan.";
const SILNIK_EN: &str = "The conversation engine is not running: reload the page or check Settings › Status.";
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
const DOPISZ_NIEAKTYWNY_PL: &str = "Agent teraz nie pracuje.";
const DOPISZ_NIEAKTYWNY_EN: &str = "The agent is not working right now.";
const KLUCZ_ZAJETY_DOPISZ_PL: &str = "Ten klucz należy już do innej wiadomości.";
const KLUCZ_ZAJETY_DOPISZ_EN: &str = "This key already belongs to another message.";
const KLUCZ_ZAJETY_WPIS_PL: &str = "Klucz innej wiadomości.";
const KLUCZ_ZAJETY_WPIS_EN: &str = "Message key already in use.";
const KLUCZ_ZAJETY_KOLEJKA_PL: &str = "Wiadomość z kolejki można przekazać tylko bez dodatkowej treści.";
const KLUCZ_ZAJETY_KOLEJKA_EN: &str = "A queued message can only be forwarded without additional text.";
const ZAPIS_DOPISKU_PL: &str = "Nie potwierdzono zapisu dopisku. Sprawdź rozmowę.";
const ZAPIS_DOPISKU_EN: &str = "Follow-up storage was not confirmed. Check the conversation.";
const DECYZJA_PL: &str = "Nie można jednoznacznie odczytać decyzji.";
const DECYZJA_EN: &str = "Cannot read an unambiguous decision.";

const CIALO_MAKS: usize = 64_000;
const DOPISZ_MAKS: usize = 4_000;
const TEMPO_WIADOMIEN: (usize, f64) = (10, 10.0);

#[derive(Clone)]
struct Stan {
    rej: crate::rejestr::Rejestr,
    tempo: Arc<Mutex<TempoStan>>,
    dopisz_zamek: Arc<tokio::sync::Mutex<()>>,
}

/// Trasy akcji przebiegów bez prefiksu wtyczki.
pub(crate) fn router(rej: crate::rejestr::Rejestr) -> Router {
    let stan = Stan {
        rej,
        tempo: Arc::new(Mutex::new(TempoStan::nowy())),
        dopisz_zamek: Arc::new(tokio::sync::Mutex::new(())),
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
    let tekst = jarvo_rdzen::hq_rozmowy::json_wartosc(&Value::Object(mapa)).unwrap_or_default();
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

fn payload_get<'a>(p: &'a Map<String, Value>, klucz: &str) -> Option<&'a Value> {
    match p.get("payload") {
        Some(Value::Object(m)) if !m.is_empty() => m.get(klucz),
        _ => None,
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

fn odpowiedz_przebieg(status: u16, p: &Map<String, Value>, rej: &crate::rejestr::Rejestr) -> Response {
    let mut out = Map::new();
    out.insert("przebieg".to_owned(), Value::Object(rej.widok(p, true)));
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

// ------------------------------------------------------------------------------------------- dopisek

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
            db.tx_wyjscie(guard, true, k).map_err(BladAkcji::Sqlite)?;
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

fn zlec_dopis(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    wid: &str,
    wpis_id: &Value,
    agent: &str,
    prosba: &str,
    rola: &str,
    lancuch_id: &str,
) -> Result<Map<String, Value>, BladAkcji> {
    let mut payload = Map::new();
    payload.insert("prosba".to_owned(), Value::String(prosba.to_owned()));
    payload.insert("obrazy".to_owned(), Value::Array(Vec::new()));
    let zaplecze = db
        .watek_baza(db.polaczenie(), wid)?
        .and_then(|w| w.get("zaplecze").cloned())
        .filter(prawdziwa)
        .map(|v| tekst_pythona(&v))
        .unwrap_or_else(|| "hermes".to_owned());
    let mut pola = Map::new();
    pola.insert("watek_id".to_owned(), Value::String(wid.to_owned()));
    pola.insert("wpis_id".to_owned(), wpis_id.clone());
    pola.insert("agent".to_owned(), Value::String(agent.to_owned()));
    pola.insert("rola".to_owned(), Value::String(rola.to_owned()));
    pola.insert("zrodlo".to_owned(), Value::String("wlasciciel".to_owned()));
    pola.insert("lancuch_id".to_owned(), Value::String(lancuch_id.to_owned()));
    pola.insert("lancuch_zrodlo".to_owned(), Value::String("wpis".to_owned()));
    pola.insert("autor".to_owned(), Value::Null);
    pola.insert("payload".to_owned(), Value::Object(payload));
    pola.insert("nadzorowany".to_owned(), Value::Bool(false));
    pola.insert("ponowienie_z".to_owned(), Value::Null);
    pola.insert("hop".to_owned(), Value::from(0));
    pola.insert("zaplecze".to_owned(), Value::String(zaplecze));
    db.dodaj_przebieg(k, None, pola).map_err(BladAkcji::Sqlite)
}

enum DopiszFaza {
    Powtorka(Map<String, Value>),
    Kolejka,
    Nowy {
        w: Map<String, Value>,
        q: Map<String, Value>,
        p: Map<String, Value>,
        wid: String,
        watek: Map<String, Value>,
    },
}

fn przygotuj_dopisz(
    stan: &Stan,
    pid: &str,
    body: &DopiszBody,
    podpis: Option<&str>,
) -> Result<DopiszFaza, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    z_baza(&home, |db, k| {
        let p = db
            .przebieg_baza(db.polaczenie(), pid)?
            .ok_or_else(|| {
                BladAkcji::Http(crate::blad(404, "brak", BRAK_PRACY_PL, BRAK_PRACY_EN))
            })?;
        let wid = p
            .get("watek_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let w = sprawdz_watek(db.watek_baza(db.polaczenie(), &wid)?, false)?;
        let powtorka_kolejki = body
            .klucz
            .as_deref()
            .is_some_and(|k| payload_get(&p, "klucz_dopisz").and_then(Value::as_str) == Some(k));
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
            return Ok(DopiszFaza::Kolejka);
        }
        if let Some(klucz) = body.klucz.as_deref()
            && let Some(jest) = db.wpis_po_kluczu_baza(db.polaczenie(), &wid, klucz)?
        {
            let dane = jest
                .get("dane")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let dopisane_ok = dane.get("dopisane_do").and_then(Value::as_str) == Some(pid);
            let tekst_ok = jest.get("tekst").and_then(Value::as_str) == Some(body.tekst.as_str());
            let podpis_val = podpis.map(|s| Value::String(s.to_owned()));
            let odcisk_ok = match dane.get("odcisk_wysylki") {
                None => true,
                Some(Value::Null) if podpis_val.is_none() => true,
                Some(v) => Some(v.clone()) == podpis_val,
            };
            if !(dopisane_ok && tekst_ok && odcisk_ok) {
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
            return Ok(DopiszFaza::Powtorka(q));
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
        let tryb = if agent == koord {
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
        let adresaci = [Value::String(agent.clone())];
        let wynik_tx = z_tx_akcji(db, k, |k| -> Result<(Map<String, Value>, Map<String, Value>), BladAkcji> {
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
            let q = zlec_dopis(db, k, &wid, &w_id, &agent, &body.tekst, &rola, &lancuch_id)?;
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
            Ok((w, q))
        });
        let (w, q) = match wynik_tx {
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
        let watek = db.watek_baza(db.polaczenie(), &wid)?.unwrap_or_default();
        let watek = watek_krotki(&watek);
        Ok(DopiszFaza::Nowy {
            w,
            q,
            p,
            wid,
            watek,
        })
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
    match stan.rej.stop(&pid).await {
        Ok(p) => {
            stan.rej.obudz();
            odpowiedz_przebieg(202, &p, &stan.rej)
        }
        Err(e) => e.odpowiedz(),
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
    match stan.rej.anuluj(&pid).await {
        Ok(p) => {
            stan.rej.obudz();
            odpowiedz_przebieg(200, &p, &stan.rej)
        }
        Err(e) => e.odpowiedz(),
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
    match stan.rej.wyslij_teraz(&pid).await {
        Ok(p) => {
            stan.rej.obudz();
            odpowiedz_przebieg(200, &p, &stan.rej)
        }
        Err(e) => e.odpowiedz(),
    }
}

async fn wyslij_teraz(State(stan): State<Stan>, request: Request) -> Response {
    wyslij_impl(stan, request).await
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
    match stan.rej.zgoda(&pid, &body.wybor, &body.request_id).await {
        Ok(p) => odpowiedz_przebieg(200, &p, &stan.rej),
        Err(e) => e.odpowiedz(),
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
    let faza = match w_tle(move || przygotuj_dopisz(&stan2, &pid2, &body2, podpis2.as_deref())).await {
        Ok(v) => v,
        Err(e) => return blad_z_akcji(e),
    };
    match faza {
        DopiszFaza::Powtorka(q) => odpowiedz_przebieg(200, &q, &stan.rej),
        DopiszFaza::Kolejka => match stan.rej.dopisz_kolejke(&pid, body.klucz.as_deref()).await {
            Ok(q) => odpowiedz_przebieg(200, &q, &stan.rej),
            Err(e) => e.odpowiedz(),
        },
        DopiszFaza::Nowy {
            w,
            q,
            p,
            wid,
            watek,
        } => {
            guard.keep();
            let rej = &stan.rej;
            rej.zaznacz_ciecie(&pid, &w);
            let hub = rej.hub();
            let mut dane_wpisu = Map::new();
            dane_wpisu.insert("watek_id".to_owned(), Value::String(wid.clone()));
            dane_wpisu.insert("wpis".to_owned(), Value::Object(w.clone()));
            hub.nadaj("watek.wpis", Value::Object(dane_wpisu), Some(wid.as_str()));
            let mut dane_stanu = Map::new();
            dane_stanu.insert("przebieg".to_owned(), Value::Object(rej.widok(&q, false)));
            hub.nadaj("przebieg.stan", Value::Object(dane_stanu), Some(wid.as_str()));
            let mut dane_zmiany = Map::new();
            dane_zmiany.insert("watek".to_owned(), Value::Object(watek));
            hub.nadaj("watek.zmiana", Value::Object(dane_zmiany), None);
            let wynik = rej.dopisz_zapisany(&q, &p).await;
            rej.obudz();
            odpowiedz_przebieg(200, &wynik, rej)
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
    match stan.rej.ponow(&pid).await {
        Ok(p) => {
            stan.rej.obudz();
            odpowiedz_przebieg(202, &p, &stan.rej)
        }
        Err(e) => e.odpowiedz(),
    }
}
