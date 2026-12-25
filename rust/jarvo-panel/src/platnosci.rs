//! Zgody i odmowy płatności w panelu Jarva: `POST /rozmowy/{wid}/odmowa-platnosci` oraz
//! `POST /rozmowy/{wid}/zgoda-platnosci` z `hq/plugin/trasy_rozmow.py` i reguły zgód z
//! `komputer/zgoda_karty.py`. Ścieżki bez prefiksu wtyczki; rodzic dokłada prefiks, klucz panelu i
//! globalny CSRF zapisu. Zgoda trafia do `<HERMES_HOME>/jarvo/state/zgody-platnosci.json`, a kliknięcie
//! wysyła wiadomość do silnika rozmów w bazie `hq_rozmowy` (`wpisy` i `przebiegi`).

use crate::aplikacja::{CIALO_MAKS, ZA_DUZE_EN, ZA_DUZE_PL, ZLY_TYP_EN, ZLY_TYP_PL, fleet_file, watek_krotki};
use crate::zapisy::{
    BRAK_ROZMOWY_EN, BRAK_ROZMOWY_PL, KOMENDA_EN, KOMENDA_PL, KOMENDA_RE, PUSTA_TRESC_EN, PUSTA_TRESC_PL,
    ROZMOWCA_GONE_EN, ROZMOWCA_GONE_PL, SILNIK_EN, SILNIK_PL, W_KOSZU_EN, W_KOSZU_PL, ZAPIS_WIADOMOSCI_EN,
    ZAPIS_WIADOMOSCI_PL, blad_pole, data_lokalna, domyslny_404_po_slaszu, segment_sciezki,
};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fmt::{self, Write as _};
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::UNIX_EPOCH;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use jarvo_fundament::blad::{Blad as RdzBlad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, wartosc_cyfry, zaokraglij};
use jarvo_fundament::proba;
use jarvo_fundament::przenosne;
use jarvo_fundament::sqlite::czy_blad_sqlite;
use jarvo_fundament::system;
use jarvo_fundament::wzor_py::wzor_py_granice;
use jarvo_logika_panelu::hq_agenci::{self, Agenci};
use jarvo_logika_panelu::hq_budzenia;
use jarvo_logika_panelu::hq_czytnik_omp;
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_omp_sesje::{self, BrakZaleznosci};
use jarvo_logika_panelu::hq_rozmowy::{self, BazaSqlite, BladSqlite, Kontekst, PrzebiegiOsi, Rozmowy};
use jarvo_logika_panelu::hq_scalanie::{self, BladCzytnika, Linia, Pamieci, PlikArg, WpisyOsi};
use jarvo_logika_panelu::hq_sciezki;
use regex::Regex;
use serde::Deserialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub(crate) const DECYZJA_PL: &str = "Nie można jednoznacznie odczytać decyzji.";
pub(crate) const DECYZJA_EN: &str = "Cannot read an unambiguous decision.";
const BRAK_SPRZEDAWCY_PL: &str = "To domena pośrednika płatności. Agent musi podać domenę sklepu. Nie udzielono zgody.";
const BRAK_SPRZEDAWCY_EN: &str =
    "This is a payment processor. Request a new approval with the merchant domain. No approval granted.";
const ROZSTRZYGNIETA_ODMOWA_PL: &str = "Zgoda została już użyta. Sprawdź wynik płatności.";
const ROZSTRZYGNIETA_ODMOWA_EN: &str = "Approval already used. Check payment status.";
const ROZSTRZYGNIETA_ZGODA_PL: &str = "Ta prośba została odrzucona.";
const ROZSTRZYGNIETA_ZGODA_EN: &str = "This request was declined.";
const STARA_PROSBY_PL: &str = "Prośba wygasła. Poproś agenta o aktualną kwotę i sklep.";
const STARA_PROSBY_EN: &str = "Request expired. Ask the agent to confirm the current amount and merchant.";
const ZAPIS_ZGODY_PL: &str = "Nie można potwierdzić zapisu zgody. Nie ponawiaj płatności.";
const ZAPIS_ZGODY_EN: &str = "Cannot confirm approval storage. Do not retry the payment.";
const BRAK_PROSBY_PL: &str = "W tej rozmowie nie ma takiej prośby agenta o zgodę na płatność.";
const BRAK_PROSBY_EN: &str = "There is no such payment request from the agent in this conversation.";
const ZGODA_NIEAKTYWNA_PL: &str = "Nie potwierdzono aktywnej zgody. Sprawdź wynik zakupu.";
const ZGODA_NIEAKTYWNA_EN: &str = "No active approval confirmed. Check the purchase status.";
const INNY_ADRESAT_PL: &str = "Zmienił się adresat zadania.";
const INNY_ADRESAT_EN: &str = "The recipient has changed.";
const ZMIANA_ROZMOWY_PL: &str = "Po kliknięciu zmieniła się rozmowa. Nie przekazano zakupu.";
const ZMIANA_ROZMOWY_EN: &str = "The conversation changed after approval. Purchase not forwarded.";
const BRAK_PRACY_PL: &str = "Zgoda zapisana, ale nie ma zadania. Sprawdź rozmowę przed zakupem.";
const BRAK_PRACY_EN: &str = "Approval saved but no run was created. Check the conversation before purchasing.";

const WAZNOSC_PLATNOSCI_S: f64 = 30.0 * 60.0;
const DOKONCZENIE_PLATNOSCI_S: f64 = 5.0 * 60.0;
pub(crate) const WZOR_SCIEZKI: &str = r#"[^\s\x1c-\x1f,;"'<>()\[\]{}`]+"#;
const POSREDNICY: [&str; 20] = [
    "checkout.stripe.com",
    "buy.stripe.com",
    "paypal.com",
    "pay.google.com",
    "secure.payu.com",
    "payu.com",
    "przelewy24.pl",
    "tpay.com",
    "paddle.com",
    "paddle.net",
    "lemonsqueezy.com",
    "gumroad.com",
    "paynow.pl",
    "dotpay.pl",
    "bluemedia.pl",
    "autopay.pl",
    "revolut.com",
    "klarna.com",
    "adyen.com",
    "checkout.com",
];

static PROSBA_PLATNOSCI_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\[\[zgoda-platnosc:[\s\x1c-\x1f]*",
        r"(?P<kwota>[^|\]\n]{1,120}?)[\s\x1c-\x1f]*\|[\s\x1c-\x1f]*",
        r"(?P<odbiorca>[^|\]\s\x1c-\x1f]{4,253})[\s\x1c-\x1f]*\]\]"
    ))
    .expect("wzór prośby o płatność")
});
static ODBIORCA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)+$").expect("wzór odbiorcy")
});
static DIGIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d").expect("wzór cyfry"));
#[derive(Clone)]
struct Stan {
    rej: crate::rejestr::Rejestr,
    jarvo_dir: Arc<PathBuf>,
    zapis: Arc<tokio::sync::Mutex<()>>,
}

/// Trasy decyzji płatności bez prefiksu wtyczki.
pub(crate) fn router(rej: crate::rejestr::Rejestr) -> Router {
    let jarvo_dir = hq_hq_core::jarvo_dir(rej.home(), std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let stan = Stan {
        rej,
        jarvo_dir: Arc::new(jarvo_dir),
        zapis: Arc::new(tokio::sync::Mutex::new(())),
    };
    Router::new()
        .route("/rozmowy/{wid}/odmowa-platnosci", post(odmowa_platnosci))
        .route("/rozmowy/{wid}/zgoda-platnosci", post(zgoda_platnosci))
        .with_state(stan)
}

enum BladAkcji {
    Http(Response),
    Sqlite(BladSqlite),
    /// Wiadomość jest już w rozmowie, zawiodło dopiero odświeżenie panelu po niej.
    PoZapisie,
    Wewnetrzny,
}

impl From<BladSqlite> for BladAkcji {
    fn from(blad: BladSqlite) -> Self {
        BladAkcji::Sqlite(blad)
    }
}

enum BladZgody {
    Rozstrzygnieta,
    Nieaktualna,
    Inne,
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn blad_decyzja() -> Response {
    crate::blad(422, "zle_dane", DECYZJA_PL, DECYZJA_EN)
}

fn odpowiedz_zgody(blad: BladZgody, odmowa: bool) -> Response {
    let (kod, pl, en) = match blad {
        BladZgody::Rozstrzygnieta if odmowa => (
            "rozstrzygnieta_prosba",
            ROZSTRZYGNIETA_ODMOWA_PL,
            ROZSTRZYGNIETA_ODMOWA_EN,
        ),
        BladZgody::Rozstrzygnieta => (
            "rozstrzygnieta_prosba",
            ROZSTRZYGNIETA_ZGODA_PL,
            ROZSTRZYGNIETA_ZGODA_EN,
        ),
        BladZgody::Nieaktualna => ("stara_prosba", STARA_PROSBY_PL, STARA_PROSBY_EN),
        BladZgody::Inne => ("zapis_zgody", ZAPIS_ZGODY_PL, ZAPIS_ZGODY_EN),
    };
    crate::blad(409, kod, pl, en)
}

fn blad_z_akcji(blad: BladAkcji) -> Response {
    match blad {
        BladAkcji::Http(r) => r,
        _ => blad_wewnetrzny(),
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
            if !ostatnia_cyfra || znaki.peek().copied().and_then(wartosc_cyfry).is_none() {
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

fn z_systemem<T>(
    f: impl FnOnce(&mut Kontekst<'_, crate::rozmowy::System>) -> Result<T, BladSqlite>,
) -> Result<T, BladSqlite> {
    let mut ot = crate::rozmowy::System;
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    let mut k = Kontekst {
        ot: &mut ot,
        przerwanie: &mut przerwanie,
    };
    f(&mut k)
}

// ------------------------------------------------------------------------------------------- JSON decyzji

struct ZgodaPlatnosciBody {
    pozycja: String,
    kwota: String,
    odbiorca: String,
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
                    // `arbitrary_precision` podaje każdą liczbę jako obiekt z tym jednym kluczem i zapisem liczby
                    if klucz == "$serde_json::private::Number"
                        && wynik.is_empty()
                        && let Value::String(zapis) = &v
                    {
                        return zapis
                            .parse::<serde_json::Number>()
                            .map(|n| Unikalny(Value::Number(n)))
                            .map_err(de::Error::custom);
                    }
                    wynik.insert(klucz, v);
                }
                Ok(Unikalny(Value::Object(wynik)))
            }
        }

        deserializer.deserialize_any(Odwiedzajacy)
    }
}

/// `json.loads` Pythona: akceptuje `NaN`, `Infinity` i `-Infinity` poza napisami (zamienia je na `null`,
/// bo każdy walidator i tak odrzuca taką wartość jak złą liczbę) i odrzuca powtórzone klucze.
pub(crate) fn parsuj_json_python(bajty: &[u8]) -> Option<Value> {
    if let Ok(u) = serde_json::from_slice::<Unikalny>(bajty) {
        return Some(u.0);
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
            let przed_ok = i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'\n' | b'\r' | b'[' | b'{' | b',' | b':');
            let koniec = i + token.len();
            let po_ok =
                koniec >= b.len() || matches!(b[koniec], b' ' | b'\t' | b'\n' | b'\r' | b']' | b'}' | b',' | b':');
            if przed_ok && po_ok {
                out.push_str("null");
                i = koniec;
                continue;
            }
        }
        out.push(c);
        i += c.len_utf8();
    }
    serde_json::from_str::<Unikalny>(&out).ok().map(|u| u.0)
}

fn waliduj_zgode_platnosci(v: &Value) -> Result<ZgodaPlatnosciBody, Response> {
    let Some(mapa) = v.as_object() else {
        return Err(blad_pole(""));
    };
    let pozycja = match mapa.get("pozycja") {
        Some(Value::String(s)) if (1..=512).contains(&s.chars().count()) => s.clone(),
        _ => return Err(blad_pole("pozycja")),
    };
    let kwota = match mapa.get("kwota") {
        Some(Value::String(s)) if (1..=120).contains(&s.chars().count()) => s.clone(),
        _ => return Err(blad_pole("kwota")),
    };
    let odbiorca = match mapa.get("odbiorca") {
        Some(Value::String(s)) if (4..=253).contains(&s.chars().count()) => s.clone(),
        _ => return Err(blad_pole("odbiorca")),
    };
    if mapa
        .keys()
        .any(|k| !matches!(k.as_str(), "pozycja" | "kwota" | "odbiorca"))
    {
        return Err(blad_pole(""));
    }
    Ok(ZgodaPlatnosciBody {
        pozycja,
        kwota,
        odbiorca,
    })
}

async fn czytaj_decyzje(naglowki: &HeaderMap, cialo: Body) -> Result<ZgodaPlatnosciBody, Response> {
    let dane = czytaj_bajty(naglowki, cialo, CIALO_MAKS).await?;
    if dane.is_empty() {
        return Err(blad_decyzja());
    }
    let wartosc = parsuj_json_python(&dane).ok_or_else(blad_decyzja)?;
    waliduj_zgode_platnosci(&wartosc)
}

// ------------------------------------------------------------------------------------------- czas i skróty

fn czas_systemowy() -> f64 {
    crate::teraz()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn wartosc_czasu(sek: f64) -> Value {
    serde_json::Number::from_f64(sek)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn liczba_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn czas_value(v: &Value) -> Option<f64> {
    let f = liczba_f64(v)?;
    if f.is_finite() && (0.0..1e12).contains(&f) {
        Some(f)
    } else {
        None
    }
}

fn czas_poprawny(v: &Value) -> bool {
    czas_value(v).is_some()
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

fn losowe_id() -> Result<String, BladZgody> {
    let mut los = [0u8; 8];
    getrandom::getrandom(&mut los).map_err(|_| BladZgody::Inne)?;
    let mut id = String::with_capacity(19);
    id.push_str("zp_");
    for b in los {
        let _ = write!(&mut id, "{b:02x}");
    }
    Ok(id)
}

// ------------------------------------------------------------------------------------------- rejestr zgód

fn plik_platnosci(dane: &Path) -> PathBuf {
    let p = dane.join("jarvo").join("state").join("zgody-platnosci.json");
    system::pathlib(p.as_os_str())
}

fn katalog_pliku(plik: &Path) -> &Path {
    match plik.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

fn zablokuj_plik(dane: &Path) -> Result<przenosne::Blokada, BladZgody> {
    let plik = plik_platnosci(dane);
    let rodzic = katalog_pliku(&plik);
    std::fs::create_dir_all(rodzic).map_err(|_| BladZgody::Inne)?;
    let zamek = przenosne::Zamek::new(&plik.with_extension("lock"), true);
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    zamek.zajmij(&mut przerwanie).map_err(|_| BladZgody::Inne)
}

#[cfg(unix)]
fn utrwal_katalog(plik: &Path) -> Result<(), BladZgody> {
    let katalog = katalog_pliku(plik);
    let f = std::fs::File::open(katalog).map_err(|_| BladZgody::Inne)?;
    f.sync_all().map_err(|_| BladZgody::Inne)
}

#[cfg(not(unix))]
fn utrwal_katalog(_plik: &Path) -> Result<(), BladZgody> {
    Ok(())
}

fn odbiorca_poprawny(s: &str) -> bool {
    let dlugosc = s.chars().count();
    (4..=253).contains(&dlugosc) && ODBIORCA_RE.is_match(s)
}

fn poprawna_zgoda(z: &Map<String, Value>) -> bool {
    for k in ["id", "zrodlo", "kwota", "odbiorca"] {
        match z.get(k) {
            Some(Value::String(s)) if !system::py_strip(s).is_empty() => {}
            _ => return false,
        }
    }
    if let Some(v) = z.get("adresat") {
        match v {
            Value::String(s) if !system::py_strip(s).is_empty() => {}
            _ => return false,
        }
    }
    let start = match z.get("utworzona") {
        Some(v) if czas_poprawny(v) => v,
        _ => return false,
    };
    let koniec = match z.get("wazna_do") {
        Some(v) if czas_poprawny(v) => v,
        _ => return false,
    };
    let start_f = liczba_f64(start).unwrap_or(f64::NAN);
    let koniec_f = liczba_f64(koniec).unwrap_or(f64::NAN);
    if !(start_f <= koniec_f && koniec_f <= zaokraglij(start_f + WAZNOSC_PLATNOSCI_S, 3)) {
        return false;
    }
    let odbiorca = z.get("odbiorca").and_then(Value::as_str).unwrap_or("");
    if !odbiorca_poprawny(odbiorca) {
        return false;
    }
    let kwota = z.get("kwota").and_then(Value::as_str).unwrap_or("");
    if kwota.chars().count() > 120 || !DIGIT_RE.is_match(kwota) {
        return false;
    }
    let uzyta_przez = match z.get("uzyta_przez") {
        Some(Value::String(s)) => s.as_str(),
        _ => return false,
    };
    let zlecenie_ok = matches!(z.get("zlecenie"), None | Some(Value::Bool(_)));
    if !zlecenie_ok {
        return false;
    }
    if !z.contains_key("uzyta_at") {
        return false;
    }
    let uzyta = z.get("uzyta_at");
    let uzyta_none = matches!(uzyta, None | Some(Value::Null));
    if let Some(odmowa_at) = z.get("odmowa_at") {
        let Some(odmowa_f) = czas_value(odmowa_at) else {
            return false;
        };
        return odmowa_f >= start_f
            && koniec_f == start_f
            && uzyta_none
            && uzyta_przez.is_empty()
            && matches!(z.get("zlecenie"), Some(Value::Bool(false)));
    }
    if koniec_f == start_f {
        return false;
    }
    if uzyta_none {
        return uzyta_przez.is_empty();
    }
    let Some(uzyta_f) = uzyta.and_then(czas_value) else {
        return false;
    };
    zaokraglij(start_f, 3) <= uzyta_f && uzyta_f <= koniec_f && koniec_f <= uzyta_f + DOKONCZENIE_PLATNOSCI_S + 0.001
}

fn czytaj_zgody(dane: &Path) -> Result<Vec<Map<String, Value>>, BladZgody> {
    let plik = plik_platnosci(dane);
    let bajty = match std::fs::read(&plik) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(BladZgody::Inne),
    };
    let tekst = std::str::from_utf8(&bajty).map_err(|_| BladZgody::Inne)?;
    let wartosc = parsuj_json_python(tekst.as_bytes()).ok_or(BladZgody::Inne)?;
    let Some(mapa) = wartosc.as_object() else {
        return Err(BladZgody::Inne);
    };
    let wersja_ok = match mapa.get("wersja") {
        Some(Value::Number(n)) => !n.is_f64() && (n.as_i64() == Some(1) || n.as_u64() == Some(1)),
        _ => false,
    };
    if !wersja_ok {
        return Err(BladZgody::Inne);
    }
    let Some(Value::Array(lista)) = mapa.get("zgody") else {
        return Err(BladZgody::Inne);
    };
    let mut identyfikatory = HashSet::new();
    let mut zrodla = HashSet::new();
    let mut wynik = Vec::with_capacity(lista.len());
    for z_val in lista {
        let Some(z) = z_val.as_object() else {
            return Err(BladZgody::Inne);
        };
        if !poprawna_zgoda(z) {
            return Err(BladZgody::Inne);
        }
        let id = z.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
        let zrodlo = z.get("zrodlo").and_then(Value::as_str).unwrap_or("").to_owned();
        if !identyfikatory.insert(id) || !zrodla.insert(zrodlo) {
            return Err(BladZgody::Inne);
        }
        wynik.push(z.clone());
    }
    Ok(wynik)
}

fn zapisz_plik_zgod(dane: &Path, zgody: &[Map<String, Value>]) -> Result<(), BladZgody> {
    let plik = plik_platnosci(dane);
    let mut mapa = Map::new();
    mapa.insert("wersja".to_owned(), Value::Number(1i64.into()));
    mapa.insert(
        "zgody".to_owned(),
        Value::Array(zgody.iter().cloned().map(Value::Object).collect()),
    );
    let mut tekst = dumps(&Value::Object(mapa), false, false, Some(1));
    if cfg!(windows) {
        tekst = tekst.replace('\n', "\r\n");
    }
    przenosne::zapisz_atomowo(&plik, tekst.as_bytes(), None, 1).map_err(|_| BladZgody::Inne)?;
    utrwal_katalog(&plik)
}

fn prosba_platnosci(tekst: Option<&str>) -> Option<(String, String)> {
    let tekst = tekst.unwrap_or("");
    let caps = PROSBA_PLATNOSCI_RE.captures(tekst)?;
    if tekst.matches("[[zgoda-platnosc:").count() != 1 {
        return None;
    }
    let kwota_raw = caps.name("kwota")?.as_str();
    let odbiorca_raw = caps.name("odbiorca")?.as_str();
    let odbiorca_strip = system::py_strip(odbiorca_raw).to_lowercase();
    let odbiorca = odbiorca_strip
        .strip_prefix("www.")
        .unwrap_or(&odbiorca_strip)
        .to_owned();
    let kwota = system::py_split(kwota_raw).collect::<Vec<_>>().join(" ");
    if !odbiorca_poprawny(&odbiorca) || !DIGIT_RE.is_match(&kwota) {
        return None;
    }
    Some((kwota, odbiorca))
}

fn slad_klikniecia(zrodlo: &str, adresat: &str, kwota: &str, odbiorca: &str) -> String {
    let wartosc = Value::Array(vec![
        Value::String(zrodlo.to_owned()),
        Value::String(adresat.to_owned()),
        Value::String(kwota.to_owned()),
        Value::String(odbiorca.to_owned()),
    ]);
    let dane = dumps(&wartosc, true, false, None);
    format!("klik_platnosci:{}", sha256_hex(dane.as_bytes()))
}

fn host(strona: Option<&str>) -> String {
    let adres = system::py_strip(strona.unwrap_or("")).to_lowercase();
    if odbiorca_poprawny(&adres) {
        return adres.strip_prefix("www.").unwrap_or(&adres).to_owned();
    }
    let Ok(url) = url::Url::parse(&adres) else {
        return String::new();
    };
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return String::new();
    }
    if let Some((_, reszta)) = adres.split_once("://") {
        let autorytet = reszta.split(['/', '?', '#']).next().unwrap_or("");
        if autorytet.contains('@') {
            return String::new();
        }
    }
    match url.port() {
        None | Some(443) => {}
        Some(_) => return String::new(),
    }
    let Some(h) = url.host_str() else {
        return String::new();
    };
    h.strip_prefix("www.").unwrap_or(h).to_owned()
}

fn posrednik(strona: Option<&str>) -> bool {
    let h = host(strona);
    POSREDNICY.iter().any(|d| h == *d || h.ends_with(&format!(".{d}")))
}

fn obejmuje(odbiorca: &str, strona: Option<&str>) -> bool {
    let h = host(strona);
    !odbiorca.is_empty() && (h == odbiorca || h.ends_with(&format!(".{odbiorca}"))) && !posrednik(Some(h.as_str()))
}

/// Decyzja dla `sklep` dotyczy też jego poddomen.
fn sklep_obejmuje(sklep: &str, odbiorca: &str) -> bool {
    odbiorca
        .strip_suffix(sklep)
        .is_some_and(|przed| przed.is_empty() || przed.ends_with('.'))
}

/// Wpis rejestru zgód i `true`, gdy to nowa zgoda, której w pliku jeszcze nie ma.
type Decyzja = (Map<String, Value>, bool);

/// Decyzja właściciela. Odmowa jest od razu w pliku. Nowa zgoda jeszcze nie: Komputer czyta plik sam, więc trafia tam
/// przez `dopisz_zgode` dopiero razem z wiadomością do agenta.
#[allow(clippy::too_many_arguments)]
fn przygotuj_decyzje(
    dane: &Path,
    kwota_in: &str,
    odbiorca_in: &str,
    zrodlo: &str,
    teraz_opt: Option<f64>,
    prosba_at: Option<&Value>,
    adresat: &str,
    odmowa: bool,
) -> Result<Decyzja, BladZgody> {
    let odbiorca_strip = system::py_strip(odbiorca_in).to_lowercase();
    let odbiorca = odbiorca_strip
        .strip_prefix("www.")
        .unwrap_or(&odbiorca_strip)
        .to_owned();
    if !odbiorca_poprawny(&odbiorca) {
        return Err(BladZgody::Inne);
    }
    let kwota = system::py_split(kwota_in).collect::<Vec<_>>().join(" ");
    if zrodlo.is_empty() || kwota.is_empty() || kwota.chars().count() > 120 {
        return Err(BladZgody::Inne);
    }
    let _blokada = zablokuj_plik(dane)?;
    let mut zgody = czytaj_zgody(dane)?;
    let teraz = teraz_opt.unwrap_or_else(czas_systemowy);
    let mut nowsza_decyzja = false;
    let mut ostatnia_odmowa: Option<f64> = None;
    let mut i = zgody.len();
    while i > 0 {
        i -= 1;
        let z = zgody[i].clone();
        let z_zrodlo = z.get("zrodlo").and_then(Value::as_str).unwrap_or("").to_owned();
        if z_zrodlo.as_str() == zrodlo {
            if nowsza_decyzja {
                return Err(BladZgody::Nieaktualna);
            }
            let z_kwota = z.get("kwota").and_then(Value::as_str).unwrap_or("");
            let z_odbiorca = z.get("odbiorca").and_then(Value::as_str).unwrap_or("");
            if z_kwota != kwota.as_str() || z_odbiorca != odbiorca.as_str() {
                return Err(BladZgody::Inne);
            }
            let ma_odmowe = z.contains_key("odmowa_at");
            if odmowa == ma_odmowe {
                return Ok((z, false));
            }
            let uzyta_none = matches!(z.get("uzyta_at"), Some(Value::Null));
            if !odmowa || !uzyta_none {
                return Err(BladZgody::Rozstrzygnieta);
            }
            let utworzona = z.get("utworzona").cloned().unwrap_or(Value::Null);
            let utworzona_f = liczba_f64(&utworzona).unwrap_or(0.0);
            let nowa_odmowa = if teraz > utworzona_f {
                wartosc_czasu(teraz)
            } else {
                utworzona.clone()
            };
            {
                let z_mut = &mut zgody[i];
                z_mut.insert("odmowa_at".to_owned(), nowa_odmowa);
                z_mut.insert("wazna_do".to_owned(), utworzona);
                z_mut.insert("zlecenie".to_owned(), Value::Bool(false));
            }
            let wynik = zgody[i].clone();
            zapisz_plik_zgod(dane, &zgody)?;
            return Ok((wynik, false));
        }
        let z_odbiorca = z.get("odbiorca").and_then(Value::as_str).unwrap_or("").to_owned();
        if sklep_obejmuje(&z_odbiorca, &odbiorca) {
            nowsza_decyzja = true;
            if z.contains_key("odmowa_at")
                && let Some(odm) = z.get("odmowa_at").and_then(czas_value)
            {
                let poprzednia = ostatnia_odmowa.unwrap_or(0.0);
                ostatnia_odmowa = Some(poprzednia.max(odm));
            }
        }
    }
    if let Some(pa_val) = prosba_at {
        let Some(pa) = czas_value(pa_val) else {
            return Err(BladZgody::Nieaktualna);
        };
        let roznica = teraz - pa;
        if !(0.0..WAZNOSC_PLATNOSCI_S).contains(&roznica) {
            return Err(BladZgody::Nieaktualna);
        }
        if !odmowa && ostatnia_odmowa.is_some_and(|odm| pa <= odm) {
            return Err(BladZgody::Nieaktualna);
        }
    }
    let teraz_val = wartosc_czasu(teraz);
    let wazna_do = zaokraglij(teraz + WAZNOSC_PLATNOSCI_S, 3);
    let mut zgoda = Map::new();
    zgoda.insert("id".to_owned(), Value::String(losowe_id()?));
    zgoda.insert("kwota".to_owned(), Value::String(kwota));
    zgoda.insert("odbiorca".to_owned(), Value::String(odbiorca));
    zgoda.insert("zrodlo".to_owned(), Value::String(zrodlo.to_owned()));
    zgoda.insert("utworzona".to_owned(), teraz_val.clone());
    zgoda.insert("zlecenie".to_owned(), Value::Bool(true));
    zgoda.insert("wazna_do".to_owned(), wartosc_czasu(wazna_do));
    zgoda.insert("uzyta_at".to_owned(), Value::Null);
    zgoda.insert("uzyta_przez".to_owned(), Value::String(String::new()));
    if !adresat.is_empty() {
        zgoda.insert("adresat".to_owned(), Value::String(adresat.to_owned()));
    }
    if odmowa {
        zgoda.insert("odmowa_at".to_owned(), teraz_val.clone());
        zgoda.insert("wazna_do".to_owned(), teraz_val);
        zgoda.insert("zlecenie".to_owned(), Value::Bool(false));
    }
    if !poprawna_zgoda(&zgoda) {
        return Err(BladZgody::Inne);
    }
    if odmowa {
        zgody.push(zgoda.clone());
        zapisz_plik_zgod(dane, &zgody)?;
    }
    Ok((zgoda, !odmowa))
}

/// Nowa zgoda na koniec pliku, chyba że od `przygotuj_decyzje` zapisano odmowę tej prośby albo tego sklepu.
fn dopisz_zgode(dane: &Path, zgoda: &Map<String, Value>) -> Result<(), BladZgody> {
    let _blokada = zablokuj_plik(dane)?;
    let mut zgody = czytaj_zgody(dane)?;
    let tekst = |z: &Map<String, Value>, k: &str| z.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let (zrodlo, odbiorca) = (tekst(zgoda, "zrodlo"), tekst(zgoda, "odbiorca"));
    let utworzona = zgoda.get("utworzona").and_then(czas_value).ok_or(BladZgody::Inne)?;
    for z in &zgody {
        let odmowa = z.get("odmowa_at").and_then(czas_value);
        if tekst(z, "zrodlo") == zrodlo {
            // drugi wpis tej samej prośby zepsułby cały rejestr
            return Err(odmowa.map_or(BladZgody::Inne, |_| BladZgody::Rozstrzygnieta));
        }
        if odmowa.is_some_and(|kiedy| kiedy >= utworzona) && sklep_obejmuje(&tekst(z, "odbiorca"), &odbiorca) {
            return Err(BladZgody::Nieaktualna);
        }
    }
    zgody.push(zgoda.clone());
    zapisz_plik_zgod(dane, &zgody)
}

/// Zgoda, której panel nie przekazał agentowi (nieudany zapis bazy, awaria panelu), znika z pliku, bo Komputer czyta go
/// sam i zapłaciłby bez zlecenia. Zostaje zgoda już użyta.
fn wycofaj_zgode(dane: &Path, id: &str) -> Result<(), BladZgody> {
    let _blokada = zablokuj_plik(dane)?;
    let mut zgody = czytaj_zgody(dane)?;
    let bylo = zgody.len();
    zgody.retain(|z| z.get("id").and_then(Value::as_str) != Some(id) || z.get("uzyta_at") != Some(&Value::Null));
    if zgody.len() == bylo {
        return Ok(());
    }
    zapisz_plik_zgod(dane, &zgody)
}

fn zgoda_ze_zrodla(dane: &Path, zrodlo: &str) -> Result<Option<Map<String, Value>>, BladZgody> {
    let zgody = czytaj_zgody(dane)?;
    Ok(zgody
        .into_iter()
        .find(|z| !zrodlo.is_empty() && z.get("zrodlo").and_then(Value::as_str) == Some(zrodlo)))
}

fn znajdz_zgode_platnosci(dane: &Path, strona: Option<&str>, teraz_opt: Option<f64>) -> Option<Map<String, Value>> {
    let teraz = teraz_opt.unwrap_or_else(czas_systemowy);
    let zgody = czytaj_zgody(dane).ok()?;
    for z in zgody.into_iter().rev() {
        let odbiorca = z.get("odbiorca").and_then(Value::as_str).unwrap_or("");
        if let Some(s) = strona
            && !obejmuje(odbiorca, Some(s))
        {
            continue;
        }
        let utworzona = z.get("utworzona").and_then(liczba_f64).unwrap_or(f64::NAN);
        let wazna_do = z.get("wazna_do").and_then(liczba_f64).unwrap_or(f64::NAN);
        return if utworzona <= teraz && teraz < wazna_do {
            Some(z)
        } else {
            None
        };
    }
    None
}

/// `aktywne_zgody` z `komputer/zgoda_karty.py`: najnowsza decyzja sklepu wygrywa, także dla poddomen;
/// pośrednicy i zgody bez adresata nie idą do przekazania.
fn aktywne_zgody(zgody: &[Map<String, Value>], teraz: f64) -> Vec<Map<String, Value>> {
    let mut nowsze: HashSet<String> = HashSet::new();
    let mut do_przekazania: Vec<Map<String, Value>> = Vec::new();
    for z in zgody.iter().rev() {
        let sklep = z.get("odbiorca").and_then(Value::as_str).unwrap_or("").to_owned();
        if nowsze.contains(&sklep) {
            continue;
        }
        nowsze.insert(sklep.clone());
        let zlecenie = matches!(z.get("zlecenie"), Some(Value::Bool(true)));
        let adresat = z.get("adresat").is_some_and(prawdziwa);
        let uzyta_none = matches!(z.get("uzyta_at"), Some(Value::Null));
        let utworzona = z.get("utworzona").and_then(czas_value);
        let wazna_do = z.get("wazna_do").and_then(czas_value);
        let w_terminie = matches!((utworzona, wazna_do), (Some(od), Some(kres)) if od <= teraz && teraz < kres);
        if !(zlecenie && adresat && uzyta_none && w_terminie) {
            continue;
        }
        let poddomena = sklep.match_indices('.').any(|(i, _)| nowsze.contains(&sklep[i + 1..]));
        if !posrednik(Some(sklep.as_str())) && !poddomena {
            do_przekazania.push(z.clone());
        }
    }
    do_przekazania.reverse();
    do_przekazania
}

fn wartosci_rowne(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(xf), Some(yf)) => xf == yf,
            _ => x == y,
        },
        (Value::Bool(x), Value::Number(y)) => y.as_f64() == Some(if *x { 1.0 } else { 0.0 }),
        (Value::Number(y), Value::Bool(x)) => y.as_f64() == Some(if *x { 1.0 } else { 0.0 }),
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(u, v)| wartosci_rowne(u, v))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| wartosci_rowne(v, w)))
        }
        _ => false,
    }
}

fn rowne_map(a: &Map<String, Value>, b: &Map<String, Value>) -> bool {
    a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| wartosci_rowne(v, w)))
}

// ------------------------------------------------------------------------------------------- rozmowy i wysyłka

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
        return Err(BladAkcji::Http(crate::blad(409, "w_koszu", W_KOSZU_PL, W_KOSZU_EN)));
    }
    Ok(w)
}

fn watek_lub_404(db: &Rozmowy<BazaSqlite>, wid: &str, kosz: bool) -> Result<Map<String, Value>, BladAkcji> {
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

fn wartosc_jako_napis(v: &Value) -> String {
    if prawdziwa(v) { tekst_pythona(v) } else { String::new() }
}

fn koordynator_z(w: &Map<String, Value>) -> String {
    match w.get("koordynator") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => "jarvo".to_owned(),
    }
}

fn adresat_rozmowcy(db: &Rozmowy<BazaSqlite>, w: &Map<String, Value>) -> Result<Option<String>, BladAkcji> {
    let rozmowca = match w.get("rozmowca") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => return Ok(None),
    };
    let r = db.rozmowca(db.polaczenie(), &rozmowca)?;
    let Some(r) = r else {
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
    let wynik = match r.get(pole) {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    Ok(Some(wynik))
}

fn tryb_e2e() -> bool {
    hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref())
}

fn agenci_z(stan: &Stan) -> Agenci {
    Agenci::nowy(
        fleet_file(stan.rej.home()),
        stan.jarvo_dir.join("state").join("agenci.json"),
    )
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

fn czy_komenda(tekst: &str) -> bool {
    KOMENDA_RE.is_match(system::py_strip(tekst))
}

struct Przygotowana {
    adresaci: Vec<String>,
    tresc: String,
    ostrzezenia: Vec<String>,
    czat: bool,
}

fn przygotuj_wysylke(tekst: &str, _koordynator: &str, adresat: &str, czat: bool) -> Result<Przygotowana, BladAkcji> {
    if adresat.is_empty() {
        return Err(BladAkcji::Wewnetrzny);
    }
    let tresc = system::py_strip(tekst).to_owned();
    if czy_komenda(tekst) || czy_komenda(&tresc) {
        return Err(BladAkcji::Http(crate::blad(409, "komenda", KOMENDA_PL, KOMENDA_EN)));
    }
    if tresc.is_empty() {
        return Err(BladAkcji::Http(crate::blad(
            409,
            "pusta_tresc",
            PUSTA_TRESC_PL,
            PUSTA_TRESC_EN,
        )));
    }
    Ok(Przygotowana {
        adresaci: vec![adresat.to_owned()],
        tresc,
        ostrzezenia: Vec::new(),
        czat,
    })
}

fn powtorka(
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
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
    let Some(jest) = db.wpis_po_kluczu_baza(baza, wid, klucz)? else {
        return Ok(None);
    };
    let przebiegi = db.przebiegi_watku(baza, wid, false)?;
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

#[allow(clippy::too_many_arguments)]
fn dalej_po_zapisie(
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
    let mut dane = Map::new();
    dane.insert("watek_id".to_owned(), Value::String(wid.to_owned()));
    dane.insert("wpis".to_owned(), Value::Object(w.clone()));
    hub.nadaj("watek.wpis", Value::Object(dane), Some(wid));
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
    rej.obudz();
    if let Some(nowy) = db.watek_baza(db.polaczenie(), wid)? {
        let mut dane = Map::new();
        dane.insert("watek".to_owned(), Value::Object(watek_krotki(&nowy)));
        hub.nadaj("watek.zmiana", Value::Object(dane), None);
    }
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

fn oglos_zlecenie(
    db: &Rozmowy<BazaSqlite>,
    rej: &crate::rejestr::Rejestr,
    wid: &str,
    p: &Map<String, Value>,
) -> Result<(), BladAkcji> {
    let hub = rej.hub();
    let mut dane = Map::new();
    dane.insert("przebieg".to_owned(), Value::Object(rej.widok(p, false)));
    hub.nadaj("przebieg.stan", Value::Object(dane), Some(wid));
    z_systemem(|k| status_watku(db, k, hub, wid))?;
    rej.obudz();
    Ok(())
}

/// Zgoda przekazywana wiadomością do agenta.
struct Przekazanie<'a> {
    /// Ostatni wpis rozmowy w chwili kliknięcia.
    koniec: &'a str,
    /// Zgoda, której jeszcze nie ma w pliku.
    nowa: Option<&'a Map<String, Value>>,
}

fn wyslij_na_silniku(
    stan: &Stan,
    db: &Rozmowy<BazaSqlite>,
    wid: &str,
    klucz: &str,
    tekst: &str,
    prz: &Przygotowana,
    zgoda: Option<Przekazanie<'_>>,
) -> Result<Map<String, Value>, BladAkcji> {
    let baza = db.polaczenie();
    let watek = sprawdz_watek(db.watek(baza, wid)?, false)?;
    if let Some(jest) = powtorka(db, baza, wid, Some(klucz), &stan.rej)? {
        return Ok(jest);
    }
    let koordynator = koordynator_z(&watek);
    let adresaci = prz.adresaci.clone();
    let tresc = prz.tresc.clone();
    let ostrzezenia = prz.ostrzezenia.clone();
    let prosba = hq_hq_core::compose_message(&tresc, &[]);
    let tryb = if adresaci.iter().any(|a| a == &koordynator) {
        "jarvo"
    } else {
        "bezposrednio"
    };
    let nazwy = nazwy_agentow(stan);
    let czlonkowie = match db.czlonkowie(baza, wid, Some("rozmowa")) {
        Ok(v) => v,
        Err(e) if e.czy_sqlite() => {
            return Err(BladAkcji::Http(crate::blad(
                503,
                "zapis_wysylki",
                ZAPIS_WIADOMOSCI_PL,
                ZAPIS_WIADOMOSCI_EN,
            )));
        }
        Err(e) => return Err(BladAkcji::Sqlite(e)),
    };
    let przed: HashSet<String> = czlonkowie
        .iter()
        .filter_map(|c| c.get("agent").and_then(Value::as_str).map(|s| s.to_owned()))
        .collect();
    let mut dane = Map::new();
    if prz.czat {
        dane.insert("czat".to_owned(), Value::Bool(true));
    }
    let mut nowe: Vec<Map<String, Value>> = Vec::new();
    let mut dolaczyli: Vec<Map<String, Value>> = Vec::new();
    let mut zapisano = false;
    let wynik_tx: Result<Map<String, Value>, BladAkcji> = (|| -> Result<Map<String, Value>, BladAkcji> {
        let mut ot = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        let guard = db.tx_wejscie(&mut k)?;
        let rez = (|| -> Result<Map<String, Value>, BladAkcji> {
            // w transakcji zapisu, bo wtedy nowsza wiadomość właściciela już się nie wciśnie
            if let Some(z) = &zgoda
                && !db.ten_sam_koniec_watku(baza, wid, z.koniec)?
            {
                return Err(BladAkcji::Http(crate::blad(
                    409,
                    "zmiana_rozmowy",
                    ZMIANA_ROZMOWY_PL,
                    ZMIANA_ROZMOWY_EN,
                )));
            }
            let adresaci_val: Vec<Value> = adresaci.iter().cloned().map(Value::String).collect();
            let w = db.dodaj_wpis(
                &mut k,
                wid,
                "wlasciciel",
                tekst,
                &tresc,
                &adresaci_val,
                tryb,
                &[],
                &[],
                &dane,
                Some(klucz),
                None,
            )?;
            let powtorzony = w.get("powtorzony").is_some_and(prawdziwa);
            if !powtorzony {
                let w_id = w.get("id").map(wartosc_jako_napis).unwrap_or_default();
                for a in &adresaci {
                    if !przed.is_empty() && !przed.contains(a) {
                        let nazwa = nazwy.get(a).cloned().unwrap_or_else(|| a.clone());
                        let mut d = Map::new();
                        d.insert("typ".to_owned(), Value::String("dolaczyl".to_owned()));
                        d.insert("agent".to_owned(), Value::String(a.clone()));
                        let s = db.dodaj_wpis(
                            &mut k,
                            wid,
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
                        let _ = db.zapewnij_czlonka(&mut k, wid, a, "rozmowa")?;
                    }
                    let czat_watku = watek.get("czat").is_some_and(prawdziwa);
                    let q = zlec(
                        db,
                        &mut k,
                        wid,
                        &w_id,
                        a,
                        &prosba,
                        &[],
                        &w_id,
                        a != &koordynator && !czat_watku,
                        prz.czat,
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
                    let tytul = hq_rozmowy::tytul_z_tresci(&tresc, 0, at, 60, czas_systemowy(), &mut data);
                    if !tytul.is_empty() {
                        let mut pola = Map::new();
                        pola.insert("tytul".to_owned(), Value::String(tytul));
                        pola.insert("tytul_zrodlo".to_owned(), Value::String("auto".to_owned()));
                        let _ = db.zmien(&mut k, wid, pola)?;
                    }
                }
                let podglad = if !tresc.is_empty() {
                    tresc.clone()
                } else {
                    "plik".to_owned()
                };
                let at = w.get("utworzony_at").and_then(Value::as_f64).unwrap_or(0.0);
                let _ = db.aktywnosc(&mut k, wid, at, Some(format!("Ty: {podglad}")), 0, None, None)?;
                db.przeczytane(&mut k, wid, at)?;
            }
            // na samym końcu: po odrzuconym kliknięciu zgody nie ma w pliku ani przez chwilę
            if let Some(nowa) = zgoda.as_ref().and_then(|z| z.nowa) {
                dopisz_zgode(stan.rej.home(), nowa).map_err(|b| BladAkcji::Http(odpowiedz_zgody(b, false)))?;
            }
            Ok(w)
        })();
        let w = match rez {
            Ok(w) => {
                db.tx_wyjscie(guard, true, &mut k)?;
                zapisano = true;
                w
            }
            Err(e) => {
                let _ = db.tx_wyjscie(guard, false, &mut k);
                return Err(e);
            }
        };
        Ok(w)
    })();
    let w = match wynik_tx {
        Ok(w) => w,
        Err(BladAkcji::Sqlite(e)) if !zapisano && e.czy_sqlite() => {
            return Err(BladAkcji::Http(crate::blad(
                503,
                "zapis_wysylki",
                ZAPIS_WIADOMOSCI_PL,
                ZAPIS_WIADOMOSCI_EN,
            )));
        }
        Err(e) => return Err(e),
    };
    if w.get("powtorzony").is_some_and(prawdziwa) {
        let mut out = Map::new();
        out.insert("wpis".to_owned(), Value::Object(w));
        out.insert("przebiegi".to_owned(), Value::Array(Vec::new()));
        out.insert("ostrzezenia".to_owned(), Value::Array(Vec::new()));
        return Ok(out);
    }
    let mut ot = crate::rozmowy::System;
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    let mut k = Kontekst {
        ot: &mut ot,
        przerwanie: &mut przerwanie,
    };
    dalej_po_zapisie(db, &mut k, &stan.rej, wid, w, nowe, dolaczyli, &ostrzezenia).map_err(|_| BladAkcji::PoZapisie)
}

fn przekaz_zgode(
    stan: &Stan,
    db: &Rozmowy<BazaSqlite>,
    wid: &str,
    zgoda: &Map<String, Value>,
    nowa: bool,
    odbiorca_pracy: &str,
    slad: &str,
) -> Result<Map<String, Value>, BladAkcji> {
    let home = stan.rej.home();
    let baza = db.polaczenie();
    let zgoda_odbiorca = zgoda.get("odbiorca").and_then(Value::as_str).unwrap_or("");
    let aktualna = znajdz_zgode_platnosci(home, Some(zgoda_odbiorca), None);
    sprawdz_watek(db.watek(baza, wid)?, false)?;
    let klucz = zgoda.get("id").and_then(Value::as_str).unwrap_or("");
    let wynik = powtorka(db, baza, wid, Some(klucz), &stan.rej)?;
    if let Some(w) = wynik.as_ref()
        && w.get("przebiegi")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
    {
        return Ok(w.clone());
    }
    let zlecenie = zgoda.get("zlecenie").is_some_and(prawdziwa);
    let uzyta_none = matches!(zgoda.get("uzyta_at"), Some(Value::Null));
    let Some(wazna_do) = zgoda.get("wazna_do").and_then(liczba_f64) else {
        return Err(BladAkcji::Http(crate::blad(
            409,
            "zgoda_nieaktywna",
            ZGODA_NIEAKTYWNA_PL,
            ZGODA_NIEAKTYWNA_EN,
        )));
    };
    let aktywna = nowa || aktualna.as_ref().is_some_and(|a| rowne_map(a, zgoda));
    if !aktywna || !zlecenie || !uzyta_none || wazna_do <= czas_systemowy() {
        return Err(BladAkcji::Http(crate::blad(
            409,
            "zgoda_nieaktywna",
            ZGODA_NIEAKTYWNA_PL,
            ZGODA_NIEAKTYWNA_EN,
        )));
    }
    let kwota = zgoda.get("kwota").and_then(Value::as_str).unwrap_or("");
    let odbiorca = zgoda.get("odbiorca").and_then(Value::as_str).unwrap_or("");
    let tekst = format!("Zgoda na płatność kliknięta w panelu: {kwota}, {odbiorca}.");
    let Some(aktualny) = db.watek(baza, wid)? else {
        return Err(BladAkcji::Wewnetrzny);
    };
    let koordynator = koordynator_z(&aktualny);
    let adresat = match adresat_rozmowcy(db, &aktualny)? {
        Some(s) if !s.is_empty() => s,
        _ => koordynator.clone(),
    };
    let oczekiwany_adresat = match zgoda.get("adresat") {
        Some(v) => tekst_pythona(v),
        None => odbiorca_pracy.to_owned(),
    };
    if adresat != oczekiwany_adresat {
        return Err(BladAkcji::Http(crate::blad(
            409,
            "inny_adresat",
            INNY_ADRESAT_PL,
            INNY_ADRESAT_EN,
        )));
    }
    let mut prz = przygotuj_wysylke(&tekst, &koordynator, &adresat, false)?;
    prz.czat = aktualny.get("czat").is_some_and(prawdziwa) && !aktualny.get("rozmowca").is_some_and(prawdziwa);
    let wynik = match wynik {
        None => {
            let meta = db.meta(baza, slad, None)?.unwrap_or_default();
            let zgoda = Przekazanie {
                koniec: &meta,
                nowa: nowa.then_some(zgoda),
            };
            return wyslij_na_silniku(stan, db, wid, klucz, &tekst, &prz, Some(zgoda));
        }
        Some(w) => w,
    };
    let mut wynik = wynik;
    let wpis = wynik
        .get("wpis")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let tekst_ok = wpis.get("tekst").and_then(Value::as_str) == Some(tekst.as_str());
    let adresaci_ok = match wpis.get("adresaci") {
        Some(Value::Array(a)) if a.len() == 1 => a[0].as_str() == Some(adresat.as_str()),
        _ => false,
    };
    if tekst_ok && adresaci_ok && prz.adresaci.len() == 1 {
        let wpis_id = wpis.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
        let p = z_systemem(|k| {
            zlec(
                db,
                k,
                wid,
                &wpis_id,
                &prz.adresaci[0],
                &tekst,
                &[],
                &wpis_id,
                false,
                prz.czat,
            )
        })?;
        oglos_zlecenie(db, &stan.rej, wid, &p)?;
        wynik.insert("przebiegi".to_owned(), Value::Array(vec![Value::Object(p)]));
    }
    Ok(wynik)
}

// ------------------------------------------------------------------------------------------- odzyskiwanie zgód

fn blad_sqlite_tekst(blad: BladSqlite) -> String {
    blad.0.to_string()
}

/// Jedna aktywna zgoda po restarcie: gdy panel padł między jej zapisem i wiadomością do agenta, odtwarza wiadomość
/// i przebieg. Gdy rozmowa się w międzyczasie zmieniła, zgoda przepada tak samo jak przy zwykłym kliknięciu.
fn odzyskaj_zgode(home: &Path, db: &Rozmowy<BazaSqlite>, z: &Map<String, Value>) -> Result<Option<String>, BladSqlite> {
    let zrodlo = z.get("zrodlo").and_then(Value::as_str).unwrap_or("");
    let Some((wid, _)) = zrodlo.split_once(':') else {
        return Ok(None);
    };
    let baza = db.polaczenie();
    let adresat = z.get("adresat").and_then(Value::as_str).unwrap_or("");
    let kwota = z.get("kwota").and_then(Value::as_str).unwrap_or("");
    let odbiorca = z.get("odbiorca").and_then(Value::as_str).unwrap_or("");
    let slad = slad_klikniecia(zrodlo, adresat, kwota, odbiorca);
    let Some(koniec) = db.meta(baza, &slad, None)?.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let z_id = z.get("id").and_then(Value::as_str).unwrap_or("");
    if db.wpis_po_kluczu_baza(baza, wid, z_id)?.is_some() {
        return Ok(None);
    }
    let przebieg = match db.watek(baza, wid)? {
        Some(w) if adresat_po_awarii(db, &w)?.as_deref() == Some(adresat) => {
            odtworz_przekazanie(home, db, z, &w, wid, adresat, &koniec, &slad)?
        }
        _ => None,
    };
    if przebieg.is_none() {
        if wycofaj_zgode(home, z_id).is_err() {
            log_hq!("jarvo-hq: nie wycofano zgody na płatność, której agent nie dostał");
            return Ok(None);
        }
        z_systemem(|k| db.usun_meta(k, &slad))?;
        log_hq!("jarvo-hq: wycofano zgodę na płatność, której agent nie dostał: rozmowa się zmieniła");
    }
    Ok(przebieg)
}

/// Agent, do którego trafia wiadomość z tej rozmowy; `None`, gdy rozmowa albo rozmówca są usunięte.
fn adresat_po_awarii(db: &Rozmowy<BazaSqlite>, w: &Map<String, Value>) -> Result<Option<String>, BladSqlite> {
    if w.get("usuniety_at").is_some_and(prawdziwa) || w.get("archiwum").is_some_and(prawdziwa) {
        return Ok(None);
    }
    if !w.get("rozmowca").is_some_and(prawdziwa) {
        return Ok(Some(koordynator_z(w)));
    }
    let klucz = w.get("rozmowca").map(wartosc_jako_napis).unwrap_or_default();
    let rozmowca = db.rozmowca(db.polaczenie(), &klucz)?;
    Ok(rozmowca
        .filter(|r| !r.get("usuniety_at").is_some_and(prawdziwa))
        .map(|r| {
            let zaplecze = r.get("zaplecze").and_then(Value::as_str).unwrap_or("");
            let pole = if zaplecze == "hermes" { "cel" } else { "klucz" };
            wartosc_jako_napis(r.get(pole).unwrap_or(&Value::Null))
        }))
}

/// Brakująca wiadomość ze zgodą i jej przebieg; `None`, gdy w rozmowie jest już coś nowszego albo zgoda się zmieniła.
#[allow(clippy::too_many_arguments)]
fn odtworz_przekazanie(
    home: &Path,
    db: &Rozmowy<BazaSqlite>,
    z: &Map<String, Value>,
    w: &Map<String, Value>,
    wid: &str,
    agent: &str,
    koniec: &str,
    slad: &str,
) -> Result<Option<String>, BladSqlite> {
    let z_id = z.get("id").and_then(Value::as_str).unwrap_or("");
    let kwota = z.get("kwota").and_then(Value::as_str).unwrap_or("");
    let odbiorca = z.get("odbiorca").and_then(Value::as_str).unwrap_or("");
    let tekst = format!("Zgoda na płatność kliknięta w panelu: {kwota}, {odbiorca}.");
    let utworzona = z.get("utworzona").and_then(czas_value).unwrap_or_else(czas_systemowy);
    let czat = w.get("czat").is_some_and(prawdziwa);
    let omp = w.get("zaplecze").and_then(Value::as_str) == Some("omp");
    let mut ot = crate::rozmowy::System;
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    let mut k = Kontekst {
        ot: &mut ot,
        przerwanie: &mut przerwanie,
    };
    let guard = db.tx_wejscie(&mut k)?;
    let wynik = (|| -> Result<Option<String>, BladSqlite> {
        let aktualna = znajdz_zgode_platnosci(home, Some(odbiorca), None);
        if !aktualna.as_ref().is_some_and(|a| rowne_map(a, z))
            || !db.ten_sam_koniec_watku(db.polaczenie(), wid, koniec)?
        {
            return Ok(None);
        }
        let adresaci = [Value::String(agent.to_owned())];
        let dane = Map::new();
        let wpis = db.dodaj_wpis(
            &mut k,
            wid,
            "wlasciciel",
            &tekst,
            &tekst,
            &adresaci,
            "jarvo",
            &[],
            &[],
            &dane,
            Some(z_id),
            Some(utworzona),
        )?;
        let _ = db.usun_meta(&mut k, slad)?;
        if !omp {
            let _ = db.zapewnij_czlonka(&mut k, wid, agent, "rozmowa")?;
        }
        let wpis_id = wpis.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
        let q = zlec(db, &mut k, wid, &wpis_id, agent, &tekst, &[], &wpis_id, false, czat)?;
        let at = wpis.get("utworzony_at").and_then(liczba_f64).unwrap_or(utworzona);
        let _ = db.aktywnosc(&mut k, wid, at, Some(format!("Ty: {tekst}")), 0, None, None)?;
        Ok(Some(q.get("id").and_then(Value::as_str).unwrap_or("").to_owned()))
    })();
    match wynik {
        Ok(wynik) => {
            db.tx_wyjscie(guard, true, &mut k)?;
            Ok(wynik)
        }
        Err(e) => {
            let _ = db.tx_wyjscie(guard, false, &mut k);
            Err(e)
        }
    }
}

/// `odzyskaj_zgody` z `hq/plugin/trasy_rozmow.py` (wołane przez `jarvo skrypt silnik` przed startem rejestru):
/// po awarii między zapisem zgody i wpisem odtwarza tylko brakującą wiadomość i przebieg.
pub(crate) fn odzyskaj_zgody(rej: &crate::rejestr::Rejestr) -> Result<(), String> {
    let baza_rozmow = rej.db().map_err(blad_sqlite_tekst)?;
    let db = baza_rozmow.as_ref();
    let home = rej.home();
    let zgody = match czytaj_zgody(home) {
        Ok(zgody) => aktywne_zgody(&zgody, czas_systemowy()),
        Err(_) => {
            log_hq!("jarvo-hq: nie można odczytać zgód płatności: ValueError");
            return Ok(());
        }
    };
    for z in &zgody {
        if let Some(q_id) = odzyskaj_zgode(home, db, z).map_err(blad_sqlite_tekst)? {
            log_hq!("jarvo-hq: odzyskano przekazanie zgody {q_id}");
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------- oś dla skanu prośby

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Klucz {
    Czytnik,
    Budzenia,
    Etykieta,
    Sciezka(u64),
    Utajnij,
    Wiersze(u64),
}

static PAMIECI: LazyLock<Pamieci<Klucz>> = LazyLock::new(Pamieci::<Klucz>::nowe);

static RE_POUFNE_1: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let prefiks = r#"(?:[\s/"'=:(<])"#;
    let alternatywy = [
        r"\.envrc",
        r"\.env(?:\.[\w-]+)?",
        r"[\w.-]*\.env",
        r"auth\.json",
        r"[\w.-]+\.token",
        r"body_token",
        r"adbkey",
        r"state\.db(?:-wal|-shm)?",
        r"[\w.-]+\.(?:keystore|jks|p12|pfx|sekret|klucz)",
        r"[\w.-]+-token",
        r"id_(?:rsa|ed25519|ecdsa|dsa)",
    ];
    alternatywy
        .iter()
        .map(|a| Regex::new(&format!("{prefiks}(?:{a})")).expect("wzór poufny 1"))
        .collect()
});
static RE_POUFNE_2: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let alternatywy = [
        r"[\w.-]+\.(?:pem|key)",
        r"(?:[\w.-]*[._-])?credentials(?:\.\w+)?",
        r"\.netrc",
        r"\.git-credentials",
        r"\.pypirc",
        r"Cookies",
        r"Login Data For Account",
        r"Login Data",
        r"Web Data",
        r"Local State",
    ];
    alternatywy
        .iter()
        .map(|a| Regex::new(&format!("/(?:{a})")).expect("wzór poufny 2"))
        .collect()
});
static RE_SSH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.ssh/").expect("wzór ssh"));
static RE_SSH_CONFIG: LazyLock<fancy_regex::Regex> =
    LazyLock::new(|| fancy_regex::Regex::new(&wzor_py_granice(r"^config\b")).expect("wzór config"));
static RE_SSH_PUB: LazyLock<fancy_regex::Regex> =
    LazyLock::new(|| fancy_regex::Regex::new(&wzor_py_granice(r"^[\w.-]+\.pub\b")).expect("wzór pub"));
static RE_POUFNE_3: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\.secrets/|\.config/gh/|deploy3/|\.vnc/|\.agy-konta/|\.local/share/keyrings/|\.gnupg/")
        .expect("wzór poufny 3")
});
static RE_PROC: LazyLock<fancy_regex::Regex> =
    LazyLock::new(|| fancy_regex::Regex::new(&wzor_py_granice(r"/proc/[^/\s]+/environ\b")).expect("wzór proc"));

struct PlikOmp {
    plik: Option<PathBuf>,
    wpis: Option<hq_omp_sesje::Wpis>,
    blad: String,
}

struct KontekstRozmow<'a> {
    home: &'a Path,
    db: &'a Rozmowy<BazaSqlite>,
    baza: &'a BazaSqlite,
    re_sciezki: &'a Regex,
    poufny: bool,
}

impl<'a> KontekstRozmow<'a> {
    fn nowy(
        home: &'a Path,
        db: &'a Rozmowy<BazaSqlite>,
        baza: &'a BazaSqlite,
        re_sciezki: &'a Regex,
        poufny: bool,
    ) -> Self {
        KontekstRozmow {
            home,
            db,
            baza,
            re_sciezki,
            poufny,
        }
    }
}

fn zbuduj_re_sciezek(home: &Path) -> Regex {
    let wzor = hq_sciezki::wzorzec(OsStr::new(WZOR_SCIEZKI), Some(home.as_os_str()));
    let tekst = wzor.to_string_lossy();
    Regex::new(&tekst).unwrap_or_else(|_| Regex::new(WZOR_SCIEZKI).expect("wzór ścieżek"))
}

fn sufiks_ok(tekst: &str, end: usize) -> bool {
    match tekst[end..].chars().next() {
        None => true,
        Some(c) => system::py_isspace(c) || matches!(c, '"' | '\'' | ';' | '|' | ')' | '&' | '>' | ','),
    }
}

fn dopasuj_1(re: &Regex, tekst: &str) -> bool {
    let mut z = String::with_capacity(tekst.len() + 1);
    z.push(' ');
    z.push_str(tekst);
    let mut od = 0usize;
    while od < z.len() {
        let Some(m) = re.find(&z[od..]) else {
            return false;
        };
        let start = od + m.start();
        let end = od + m.end();
        if sufiks_ok(&z, end) {
            return true;
        }
        let Some(c) = z[start..].chars().next() else {
            return false;
        };
        od = start + c.len_utf8();
    }
    false
}

fn dopasuj_z_sufiksem(re: &Regex, tekst: &str) -> bool {
    let mut od = 0usize;
    while od < tekst.len() {
        let Some(m) = re.find(&tekst[od..]) else {
            return false;
        };
        let start = od + m.start();
        let end = od + m.end();
        if sufiks_ok(tekst, end) {
            return true;
        }
        let Some(c) = tekst[start..].chars().next() else {
            return false;
        };
        od = start + c.len_utf8();
    }
    false
}

fn dopasuj_ssh(tekst: &str) -> bool {
    let mut od = 0usize;
    while od < tekst.len() {
        let Some(m) = RE_SSH.find(&tekst[od..]) else {
            return false;
        };
        let start = od + m.start();
        let end = od + m.end();
        let reszta = &tekst[end..];
        if !RE_SSH_CONFIG.is_match(reszta).unwrap_or(false) && !RE_SSH_PUB.is_match(reszta).unwrap_or(false) {
            return true;
        }
        let Some(c) = tekst[start..].chars().next() else {
            return false;
        };
        od = start + c.len_utf8();
    }
    false
}

fn poufny_krok(tekst: &str) -> bool {
    if tekst.is_empty() {
        return false;
    }
    if RE_POUFNE_1.iter().any(|re| dopasuj_1(re, tekst)) {
        return true;
    }
    if RE_POUFNE_2.iter().any(|re| dopasuj_z_sufiksem(re, tekst)) {
        return true;
    }
    dopasuj_ssh(tekst) || RE_POUFNE_3.is_match(tekst) || RE_PROC.is_match(tekst).unwrap_or(true)
}

fn plik_z(home: &Path, raw: &str) -> Result<Option<Value>, RdzBlad> {
    let jarvo_dir = hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let mut na_dysk = |raw: &str| -> Result<PathBuf, RdzBlad> {
        let p = hq_sciezki::na_dysk(OsStr::new(raw), home.as_os_str());
        Ok(system::pathlib(&p))
    };
    let mut allowed = || hq_hq_core::allowed(&jarvo_dir);
    let mut poufny = |tekst: &str| -> Result<bool, RdzBlad> { Ok(poufny_krok(tekst)) };
    let p = hq_hq_core::safe_path(raw, &mut na_dysk, &mut allowed, &mut poufny)?;
    let Some(p) = p else {
        return Ok(None);
    };
    match hq_hq_core::file_entry(&p, None) {
        Ok(v) => Ok(Some(v)),
        Err(RdzBlad::System { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

pub(crate) fn z_bladem(tekst: &str) -> Value {
    let mut m = Map::new();
    m.insert("blad".to_owned(), Value::String(tekst.to_owned()));
    Value::Object(m)
}

fn plik_omp(home: &Path, r: &Value) -> Result<PlikOmp, RdzBlad> {
    let wpisy = hq_omp_sesje::wpisy(home, None, &BrakZaleznosci)?;
    let cel = r.get("cel").map(tekst_pythona).unwrap_or_default();
    let wpis = wpisy.into_iter().find(|(k, _)| k == &cel).map(|(_, w)| w);
    let Some(w) = wpis else {
        return Ok(PlikOmp {
            plik: None,
            wpis: None,
            blad: "brak wpisu".to_owned(),
        });
    };
    if !w.blad.is_empty() {
        let blad = w.blad.clone();
        return Ok(PlikOmp {
            plik: None,
            wpis: Some(w),
            blad,
        });
    }
    let plik = hq_omp_sesje::plik_sesji(&w)?;
    if plik.is_some() {
        Ok(PlikOmp {
            plik,
            wpis: Some(w),
            blad: String::new(),
        })
    } else {
        Ok(PlikOmp {
            plik: None,
            wpis: Some(w),
            blad: "brak pliku sesji".to_owned(),
        })
    }
}

fn omp_os_z(home: &Path, r: Option<&Value>) -> Result<Arc<Value>, RdzBlad> {
    let Some(r) = r.filter(|v| prawdziwa(v)) else {
        return Ok(Arc::new(z_bladem("brak czytnika")));
    };
    let dane = plik_omp(home, r)?;
    let Some(plik) = dane.plik else {
        return Ok(Arc::new(z_bladem(&dane.blad)));
    };
    let obce = match dane.wpis.as_ref() {
        Some(w) => hq_omp_sesje::obce_tury(w)?,
        None => Vec::new(),
    };
    let mut czyt = crate::os_rozmowy::CZYTNIK_OMP.lock().unwrap_or_else(|e| e.into_inner());
    Ok(czyt.os_sesji(Some(&plik), 200, &obce, !obce.is_empty()))
}

pub(crate) fn budzenie_value(b: hq_budzenia::Budzenie) -> Value {
    let mut m = Map::new();
    m.insert("task_id".to_owned(), Value::String(b.task_id));
    m.insert("status".to_owned(), Value::String(b.status));
    m.insert("status_pl".to_owned(), Value::String(b.status_pl));
    m.insert("status_en".to_owned(), Value::String(b.status_en));
    m.insert("ton".to_owned(), Value::String(b.ton));
    m.insert("tytul".to_owned(), Value::String(b.tytul));
    m.insert("wykonawca".to_owned(), Value::String(b.wykonawca));
    m.insert("tablica".to_owned(), Value::String(b.tablica));
    if let Some(wynik) = b.wynik {
        m.insert("wynik".to_owned(), Value::String(wynik));
    }
    if let Some(uwagi) = b.uwagi {
        m.insert("uwagi".to_owned(), Value::String(uwagi));
    }
    Value::Object(m)
}

fn nazwa_wyjatku(rodzaj: Rodzaj) -> &'static str {
    match rodzaj {
        Rodzaj::SqliteZajety | Rodzaj::Sqlite => "OperationalError",
        Rodzaj::SqliteDane => "DataError",
        Rodzaj::SqliteWewnetrzny => "InternalError",
        Rodzaj::SqliteInterfejs => "InterfaceError",
        Rodzaj::SqliteProgramowanie => "ProgrammingError",
        Rodzaj::SqliteBaza => "DatabaseError",
        Rodzaj::SqliteIntegralnosc => "IntegrityError",
        _ => "RuntimeError",
    }
}

impl<'a> hq_scalanie::Kontekst for KontekstRozmow<'a> {
    type Blad = RdzBlad;
    type Klucz = Klucz;

    fn znajdz_sciezki(&mut self, tekst: &str) -> Result<Vec<String>, RdzBlad> {
        Ok(self
            .re_sciezki
            .find_iter(tekst)
            .map(|m| m.as_str().to_owned())
            .collect())
    }

    fn plik(&mut self, sciezka: &str) -> Result<Option<Value>, RdzBlad> {
        plik_z(self.home, sciezka)
    }

    fn utajnij(&mut self, tekst: &str) -> Result<String, RdzBlad> {
        Ok(crate::utajnij(tekst))
    }

    fn utajnij_klucz(&self) -> Option<Klucz> {
        Some(Klucz::Utajnij)
    }

    fn poufny_obecny(&self) -> bool {
        self.poufny
    }

    fn poufny(&mut self, tekst: &str) -> Result<bool, RdzBlad> {
        Ok(self.poufny && poufny_krok(tekst))
    }

    fn etykieta(&mut self, nazwa: &str, args: &Value) -> Result<Value, RdzBlad> {
        hq_hq_core::tool_label(nazwa, args)
    }

    fn parsuj_budzenie(&mut self, tekst: &str) -> Result<Option<Value>, RdzBlad> {
        Ok(hq_budzenia::parsuj(tekst).map(budzenie_value))
    }

    fn rutyna_budzenie(&mut self, tekst: &str) -> Result<Option<Value>, RdzBlad> {
        Ok(hq_budzenia::rutyna(tekst).map(|r| {
            let mut m = Map::new();
            m.insert("nazwa".to_owned(), Value::String(r.nazwa));
            m.insert("tekst".to_owned(), Value::String(r.tekst));
            Value::Object(m)
        }))
    }

    fn dopisek_w_steerze(&mut self, tresc: &str, d: &str) -> Result<bool, RdzBlad> {
        Ok(crate::czytnik::dopisek_w_steerze(tresc, d))
    }

    fn tekst_steera(&mut self, tresc: &str) -> Result<String, RdzBlad> {
        Ok(crate::czytnik::tekst_steera(tresc))
    }

    fn argumenty_urzadzenia(&mut self, nazwa: &str, args: &Value) -> Result<Option<Value>, RdzBlad> {
        Ok(hq_czytnik_omp::argumenty_urzadzenia(nazwa, args))
    }

    fn tool_label(&mut self, nazwa: &str) -> Result<Value, RdzBlad> {
        hq_hq_core::tool_label(nazwa, &Value::Null)
    }

    fn watek(&mut self, wid: &str) -> Result<Option<Value>, RdzBlad> {
        Ok(self.db.watek(self.baza, wid)?.map(Value::Object))
    }

    fn wpisy_db(&mut self, wid: &str, limit: usize) -> Result<Arc<WpisyOsi>, RdzBlad> {
        let lim = limit.max(1) as i64;
        let mut system = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut system,
            przerwanie: &mut przerwanie,
        };
        let wersja = self.db.wersja_danych(&mut k)?;
        Ok(self.db.wpisy_osi(&mut k, self.baza, wid, lim, wersja.as_ref())?)
    }

    fn przebiegi_db(&mut self, wid: &str) -> Result<PrzebiegiOsi, RdzBlad> {
        let mut system = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = Kontekst {
            ot: &mut system,
            przerwanie: &mut przerwanie,
        };
        let wersja = self.db.wersja_danych(&mut k)?;
        Ok(self.db.przebiegi_osi(&mut k, self.baza, wid, wersja.as_ref())?)
    }

    fn rozmowca_watku(&mut self, wid: &str) -> Result<Option<Value>, RdzBlad> {
        Ok(self.db.rozmowca_watku(self.baza, wid)?.map(Value::Object))
    }

    fn czlonkowie(&mut self, wid: &str) -> Result<Vec<Value>, RdzBlad> {
        let lista = self.db.czlonkowie(self.baza, wid, None)?;
        Ok(lista.into_iter().map(Value::Object).collect())
    }

    fn sesje_watku(&mut self, wid: &str, agent: &str, rola: &str) -> Result<Vec<Value>, RdzBlad> {
        let lista = self.db.sesje_watku(self.baza, wid, Some(agent), Some(rola))?;
        Ok(lista.into_iter().map(Value::Object).collect())
    }

    fn linia(&mut self, agent: &str, sesje: &[String]) -> Result<Linia<Klucz>, BladCzytnika<RdzBlad>> {
        let surowe = match crate::czytnik::linia(self.home, agent, sesje) {
            Ok(v) => v,
            Err(b) => {
                if let RdzBlad::Komunikat { rodzaj, .. } = &b {
                    if matches!(rodzaj, Rodzaj::ZlaWartosc) {
                        return Err(BladCzytnika::Wartosc);
                    }
                    if matches!(rodzaj, Rodzaj::Runtime | Rodzaj::BrakDomu) || czy_blad_sqlite(*rodzaj) {
                        return Err(BladCzytnika::Runtime(nazwa_wyjatku(*rodzaj).to_owned()));
                    }
                }
                return Err(BladCzytnika::Inny(b));
            }
        };
        Ok(Linia {
            sesje: surowe.iter().map(|s| s.do_osi(Klucz::Wiersze)).collect(),
        })
    }

    fn omp_os(&mut self, r: Option<&Value>) -> Result<Arc<Value>, RdzBlad> {
        omp_os_z(self.home, r)
    }

    fn linie_niezmienne(&self) -> bool {
        true
    }

    fn wiersze_niezmienne(&self) -> bool {
        true
    }

    fn id_obiekty(&mut self) -> Result<[Klucz; 4], RdzBlad> {
        let mut h = DefaultHasher::new();
        self.re_sciezki.as_str().hash(&mut h);
        Ok([
            Klucz::Czytnik,
            Klucz::Budzenia,
            Klucz::Etykieta,
            Klucz::Sciezka(h.finish()),
        ])
    }
}

#[allow(clippy::too_many_arguments)]
fn zapisz_zgode_dla_trasy(
    home: &Path,
    db: &Rozmowy<BazaSqlite>,
    wid: &str,
    body: &ZgodaPlatnosciBody,
    kwota: &str,
    odbiorca: &str,
    odbiorca_pracy: &str,
    zrodlo: &str,
    slad: &str,
    odmowa: bool,
) -> Result<Option<Decyzja>, BladAkcji> {
    let re_sciezki = zbuduj_re_sciezek(home);
    let mut kontekst = KontekstRozmow::nowy(home, db, db.polaczenie(), &re_sciezki, false);
    let os_ = hq_scalanie::os_watku(
        &mut kontekst,
        &PAMIECI,
        wid,
        None,
        None,
        hq_scalanie::LIMIT_MAKS,
        PlikArg::Funkcja,
    )
    .map_err(|_| BladAkcji::Wewnetrzny)?;
    let Some(pozycje) = os_.get("pozycje").and_then(Value::as_array) else {
        return Err(BladAkcji::Wewnetrzny);
    };
    let mut znaleziona: Option<&Value> = None;
    let mut nowsza_wiadomosc = false;
    for poz in pozycje.iter().rev() {
        let rodzaj = poz.get("rodzaj").and_then(Value::as_str);
        if rodzaj == Some("agent") && poz.get("id").and_then(Value::as_str) == Some(body.pozycja.as_str()) {
            znaleziona = Some(poz);
            break;
        }
        if rodzaj == Some("wlasciciel") {
            nowsza_wiadomosc = true;
        }
    }
    let Some(poz) = znaleziona else {
        return Ok(None);
    };
    let tekst_poz = match poz.get("tekst") {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(v) if !prawdziwa(v) => Some(""),
        _ => None,
    };
    let zgodna = match tekst_poz.and_then(|t| prosba_platnosci(Some(t))) {
        Some((k, o)) => k.as_str() == kwota && o.as_str() == odbiorca,
        None => false,
    };
    if !zgodna {
        return Ok(None);
    }
    if !odmowa && posrednik(Some(odbiorca)) {
        return Err(BladAkcji::Http(crate::blad(
            409,
            "brak_sprzedawcy",
            BRAK_SPRZEDAWCY_PL,
            BRAK_SPRZEDAWCY_EN,
        )));
    }
    if !odmowa {
        if nowsza_wiadomosc {
            match zgoda_ze_zrodla(home, zrodlo) {
                Ok(None) => {
                    z_systemem(|k| db.usun_meta(k, slad))?;
                    return Err(BladAkcji::Http(crate::blad(
                        409,
                        "stara_prosba",
                        STARA_PROSBY_PL,
                        STARA_PROSBY_EN,
                    )));
                }
                Ok(Some(_)) => {}
                Err(_) => {
                    return Err(BladAkcji::Http(crate::blad(
                        409,
                        "zapis_zgody",
                        ZAPIS_ZGODY_PL,
                        ZAPIS_ZGODY_EN,
                    )));
                }
            }
        }
        if z_systemem(|k| db.zapamietaj_koniec_watku(k, wid, slad)).is_err() {
            return Err(BladAkcji::Http(crate::blad(
                409,
                "zapis_zgody",
                ZAPIS_ZGODY_PL,
                ZAPIS_ZGODY_EN,
            )));
        }
    }
    let ts_val = poz.get("ts").cloned().unwrap_or(Value::Null);
    let prosba_at = if prawdziwa(&ts_val) { ts_val } else { Value::from(0i64) };
    match przygotuj_decyzje(
        home,
        kwota,
        odbiorca,
        zrodlo,
        None,
        Some(&prosba_at),
        odbiorca_pracy,
        odmowa,
    ) {
        Ok(z) => Ok(Some(z)),
        Err(blad) => {
            if !matches!(blad, BladZgody::Inne) {
                z_systemem(|k| db.usun_meta(k, slad))?;
            }
            Err(BladAkcji::Http(odpowiedz_zgody(blad, odmowa)))
        }
    }
}

fn decyzja_sync(
    stan: &Stan,
    wid: &str,
    w: &Map<String, Value>,
    body: &ZgodaPlatnosciBody,
    odmowa: bool,
) -> Result<Value, BladAkcji> {
    let home = stan.rej.home();
    let db = crate::rozmowy::baza(home)?;
    let kwota = system::py_split(&body.kwota).collect::<Vec<_>>().join(" ");
    let odbiorca = system::py_strip(&body.odbiorca).to_lowercase();
    let odbiorca_pracy = match adresat_rozmowcy(&db, w)? {
        Some(s) if !s.is_empty() => s,
        _ => koordynator_z(w),
    };
    let zrodlo = format!("{wid}:{}", body.pozycja);
    let slad = slad_klikniecia(&zrodlo, &odbiorca_pracy, &kwota, &odbiorca);
    let zgoda = zapisz_zgode_dla_trasy(
        home,
        &db,
        wid,
        body,
        &kwota,
        &odbiorca,
        &odbiorca_pracy,
        &zrodlo,
        &slad,
        odmowa,
    )?;
    let Some((zgoda, nowa)) = zgoda else {
        return Err(BladAkcji::Http(crate::blad(
            404,
            "brak_prosby",
            BRAK_PROSBY_PL,
            BRAK_PROSBY_EN,
        )));
    };
    if odmowa {
        z_systemem(|k| db.usun_meta(k, &slad))?;
        let zgoda_kwota = zgoda.get("kwota").and_then(Value::as_str).unwrap_or("");
        let zgoda_odbiorca = zgoda.get("odbiorca").and_then(Value::as_str).unwrap_or("");
        let tekst = format!("Nie zgadzam się na płatność: {zgoda_kwota}, {zgoda_odbiorca}.");
        let koordynator = koordynator_z(w);
        let prz = przygotuj_wysylke(&tekst, &koordynator, &odbiorca_pracy, false)?;
        let id = zgoda.get("id").and_then(Value::as_str).unwrap_or("");
        let klucz = format!("nie_{id}");
        let wynik = wyslij_na_silniku(stan, &db, wid, &klucz, &tekst, &prz, None)?;
        let wpis_id = wynik
            .get("wpis")
            .and_then(Value::as_object)
            .and_then(|m| m.get("id"))
            .cloned()
            .unwrap_or(Value::Null);
        let mut out = Map::new();
        out.insert("odmowa".to_owned(), Value::Bool(true));
        out.insert("wpis".to_owned(), wpis_id);
        return Ok(Value::Object(out));
    }
    let wynik = match przekaz_zgode(stan, &db, wid, &zgoda, nowa, &odbiorca_pracy, &slad) {
        Ok(wynik) => wynik,
        Err(blad) => {
            let id = zgoda.get("id").and_then(Value::as_str).unwrap_or("");
            // wpis w rozmowie znaczy, że agent dostał zgodę; gdy bazy nie da się o to zapytać, przepada tylko zgoda
            // z tego kliknięcia, a wcześniejszą agent zwykle już ma
            let agent_dostal = matches!(blad, BladAkcji::PoZapisie)
                || db
                    .wpis_po_kluczu_baza(db.polaczenie(), wid, id)
                    .map_or(!nowa, |wpis| wpis.is_some());
            if !agent_dostal {
                wycofaj_zgode(home, id)
                    .map_err(|_| BladAkcji::Http(crate::blad(409, "zapis_zgody", ZAPIS_ZGODY_PL, ZAPIS_ZGODY_EN)))?;
                // bez zgody w pliku ślad niczego nie odtworzy, a właściciel ma zobaczyć powód odrzucenia
                if let Err(e) = z_systemem(|k| db.usun_meta(k, &slad)) {
                    log_hq!(
                        "jarvo-hq: ślad kliknięcia płatności został w bazie: {}",
                        blad_sqlite_tekst(e)
                    );
                }
            }
            return Err(blad);
        }
    };
    let przebiegi = wynik
        .get("przebiegi")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if przebiegi.is_empty() {
        return Err(BladAkcji::Http(crate::blad(
            409,
            "brak_pracy",
            BRAK_PRACY_PL,
            BRAK_PRACY_EN,
        )));
    }
    z_systemem(|k| db.usun_meta(k, &slad))?;
    let mut zgoda_out = Map::new();
    for k in ["id", "kwota", "odbiorca", "wazna_do", "uzyta_at"] {
        zgoda_out.insert(k.to_owned(), zgoda.get(k).cloned().unwrap_or(Value::Null));
    }
    let wpis_id = wynik
        .get("wpis")
        .and_then(Value::as_object)
        .and_then(|m| m.get("id"))
        .cloned()
        .unwrap_or(Value::Null);
    let ids: Vec<Value> = przebiegi
        .iter()
        .map(|p| p.get("id").cloned().unwrap_or(Value::Null))
        .collect();
    let mut out = Map::new();
    out.insert("zgoda".to_owned(), Value::Object(zgoda_out));
    out.insert("wpis".to_owned(), wpis_id);
    out.insert("przebiegi".to_owned(), Value::Array(ids));
    Ok(Value::Object(out))
}

async fn decyzja_platnosci(stan: Stan, request: Request, odmowa: bool) -> Response {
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
    let stan_w = stan.clone();
    let wid_w = wid.clone();
    let watek = match tokio::task::spawn_blocking(move || -> Result<Map<String, Value>, BladAkcji> {
        let db = crate::rozmowy::baza(stan_w.rej.home())?;
        watek_lub_404(&db, &wid_w, false)
    })
    .await
    {
        Ok(Ok(w)) => w,
        Ok(Err(e)) => return blad_z_akcji(e),
        Err(_) => return blad_wewnetrzny(),
    };
    let body = match czytaj_decyzje(&naglowki, cialo).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let zamek = stan.zapis.clone().lock_owned().await;
    // zamek idzie razem z pracą: zerwane połączenie jej nie przerywa, więc nie może też wpuścić następnej decyzji
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladAkcji> {
        let _zamek = zamek;
        decyzja_sync(&stan, &wid, &watek, &body, odmowa)
    })
    .await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(e)) => blad_z_akcji(e),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn odmowa_platnosci(State(stan): State<Stan>, request: Request) -> Response {
    decyzja_platnosci(stan, request, true).await
}

async fn zgoda_platnosci(State(stan): State<Stan>, request: Request) -> Response {
    decyzja_platnosci(stan, request, false).await
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn json_decyzji_zachowuje_liczby_i_odrzuca_powtorzone_pola() {
        let v =
            parsuj_json_python(br#"{"wersja":1,"zgody":[{"utworzona":1797974279.63992,"uzyta_at":null}]}"#).unwrap();
        assert_eq!(v["wersja"].as_i64(), Some(1));
        assert_eq!(liczba_f64(&v["zgody"][0]["utworzona"]), Some(1797974279.63992));
        assert!(parsuj_json_python(br#"{"a":{"b":1,"b":2}}"#).is_none());
    }

    fn stan_w(home: &Path) -> Stan {
        std::fs::create_dir_all(home.join("jarvo/state")).unwrap();
        let hub = crate::strumien::Hub::default();
        let (_, lokalne) = crate::lokalne::router(home.to_owned(), hub.clone());
        let brama = crate::brama::Brama::z_profilami(home.to_owned());
        Stan {
            rej: crate::rejestr::Rejestr::nowy(home.to_owned(), hub, brama, lokalne),
            jarvo_dir: Arc::new(home.join("jarvo")),
            zapis: Arc::default(),
        }
    }

    fn zapisana_zgoda(home: &Path, zrodlo: &str, adresat: &str) -> Map<String, Value> {
        let Ok((zgoda, true)) =
            przygotuj_decyzje(home, "49 zł", "sklep.example.com", zrodlo, None, None, adresat, false)
        else {
            panic!("nie ma zgody");
        };
        assert!(dopisz_zgode(home, &zgoda).is_ok());
        zgoda
    }

    const SKLEP: &str = "sklep.example.com";

    /// Rozmowa, w której agent `jarvo` prosi o 49 zł dla `SKLEP`, i treść kliknięcia w tę prośbę.
    fn prosba_agenta(home: &Path) -> (Stan, Map<String, Value>, ZgodaPlatnosciBody) {
        let stan = stan_w(home);
        let flota = home.join("plugins/jarvo-hq/dashboard");
        std::fs::create_dir_all(&flota).unwrap();
        std::fs::write(flota.join("fleet.json"), r#"{"agents": [{"name": "jarvo"}]}"#).unwrap();
        let profil = home.join("profiles/jarvo");
        std::fs::create_dir_all(&profil).unwrap();
        let sesje = rusqlite::Connection::open(profil.join("state.db")).unwrap();
        sesje
            .execute_batch(concat!(
                include_str!("../../../tests/data/hermes_state_schema.sql"),
                "\nINSERT INTO sessions (id, source, started_at) VALUES ('s1', 'api_server', 0);"
            ))
            .unwrap();
        sesje
            .execute(
                "INSERT INTO messages (session_id, role, content, timestamp) VALUES ('s1', 'assistant', ?, ?)",
                rusqlite::params![format!("[[zgoda-platnosc: 49 zł | {SKLEP}]]"), czas_systemowy() - 5.0],
            )
            .unwrap();
        let db = crate::rozmowy::baza(home).unwrap();
        let watek = z_systemem(|k| {
            let w = db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)?;
            let wid = w["id"].as_str().unwrap();
            db.ustaw_sesje(k, wid, "jarvo", "s1", "rozmowa", "start", None, false)?;
            Ok(w)
        })
        .unwrap();
        let wid = wartosc_jako_napis(&watek["id"]);
        let re = zbuduj_re_sciezek(home);
        let mut kontekst = KontekstRozmow::nowy(home, &db, db.polaczenie(), &re, false);
        let os_ = hq_scalanie::os_watku(&mut kontekst, &PAMIECI, &wid, None, None, 50, PlikArg::Funkcja).unwrap();
        let body = ZgodaPlatnosciBody {
            pozycja: wartosc_jako_napis(&os_["pozycje"][0]["id"]),
            kwota: "49 zł".to_owned(),
            odbiorca: SKLEP.to_owned(),
        };
        (stan, watek, body)
    }

    /// Odrzucone kliknięcie „Zgadzam się”: nie zostaje ani zgoda, ani ślad, z którego restart panelu
    /// odtwarza wpis. Kliknięcie, przy którym panel nie zapisał wiadomości, można powtórzyć.
    #[tokio::test]
    async fn odrzucone_klikniecie_nie_zostawia_zgody() {
        for (kod, status) in [("zmiana_rozmowy", 409), ("inny_adresat", 409), ("zapis_wysylki", 503)] {
            let dom = tempfile::tempdir().unwrap();
            let home = dom.path().to_path_buf();
            let (stan, mut watek, body) = prosba_agenta(&home);
            let db = crate::rozmowy::baza(&home).unwrap();
            let wid = wartosc_jako_napis(&watek["id"]);
            let zrodlo = format!("{wid}:{}", body.pozycja);
            let mut adresat = "jarvo";
            let baza = rusqlite::Connection::open(home.join("jarvo/state/rozmowy.db")).unwrap();
            match kod {
                // wpis między zapamiętaniem końca rozmowy a przekazaniem zgody
                "zmiana_rozmowy" => z_systemem(|k| {
                    db.zapamietaj_koniec_watku(k, &wid, &slad_klikniecia(&zrodlo, adresat, "49 zł", SKLEP))?;
                    let puste = Map::new();
                    db.dodaj_wpis(k, &wid, "system", "x", "", &[], "jarvo", &[], &[], &puste, None, None)
                })
                .map(drop)
                .unwrap(),
                "inny_adresat" => {
                    adresat = "jarvo-web";
                    watek.insert("koordynator".to_owned(), Value::String(adresat.to_owned()));
                }
                _ => baza
                    .execute_batch(
                        "CREATE TRIGGER awaria BEFORE INSERT ON wpisy BEGIN SELECT RAISE(ABORT, 'awaria'); END",
                    )
                    .unwrap(),
            }
            let Err(BladAkcji::Http(odp)) = decyzja_sync(&stan, &wid, &watek, &body, false) else {
                panic!("{kod}: kliknięcie przeszło");
            };
            assert_eq!(odp.status().as_u16(), status);
            let tresc = axum::body::to_bytes(odp.into_body(), 1 << 16).await.unwrap();
            assert!(String::from_utf8_lossy(&tresc).contains(kod), "{kod}: {tresc:?}");

            assert!(
                znajdz_zgode_platnosci(&home, None, None).is_none(),
                "{kod}: ważna zgoda na dysku"
            );
            assert!(
                !plik_platnosci(&home).exists(),
                "{kod}: zgoda była przez chwilę w pliku, który czyta Komputer"
            );
            let slad = slad_klikniecia(&zrodlo, adresat, "49 zł", SKLEP);
            assert_eq!(
                db.meta(db.polaczenie(), &slad, None).unwrap(),
                None,
                "{kod}: ślad w bazie"
            );
            baza.execute_batch("DROP TRIGGER IF EXISTS awaria").unwrap();
            odzyskaj_zgody(&stan.rej).unwrap();
            let wpisy = db.wpisy(db.polaczenie(), &wid, None, None, 50).unwrap();
            assert!(wpisy.iter().all(|w| w["rodzaj"] != "wlasciciel"), "{kod}: {wpisy:?}");

            if kod == "zapis_wysylki" {
                assert!(
                    decyzja_sync(&stan, &wid, &watek, &body, false).is_ok(),
                    "ponowne kliknięcie"
                );
                assert!(znajdz_zgode_platnosci(&home, Some(SKLEP), None).is_some());
            }
        }
    }

    /// Panel padł między zapisem zgody i wiadomości. Po starcie zgoda idzie do agenta albo przestaje obowiązywać:
    /// ważna zgoda, o której agent nie wie, czekałaby w pliku na Komputer.
    #[test]
    fn zgoda_po_awarii_idzie_do_agenta_albo_przepada() {
        for zmiana in ["", "nowsza wiadomość", "kosz", "inny adresat"] {
            let dom = tempfile::tempdir().unwrap();
            let home = dom.path().to_path_buf();
            let stan = stan_w(&home);
            let db = crate::rozmowy::baza(&home).unwrap();
            let watek =
                z_systemem(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
            let wid = wartosc_jako_napis(&watek["id"]);
            let wpis = |rodzaj: &str| {
                z_systemem(|k| {
                    let puste = Map::new();
                    db.dodaj_wpis(k, &wid, rodzaj, rodzaj, "", &[], "jarvo", &[], &[], &puste, None, None)
                })
                .unwrap();
            };
            wpis("system");
            let zrodlo = format!("{wid}:m1");
            let adresat = if zmiana == "inny adresat" { "jarvo-web" } else { "jarvo" };
            let slad = slad_klikniecia(&zrodlo, adresat, "49 zł", SKLEP);
            z_systemem(|k| db.zapamietaj_koniec_watku(k, &wid, &slad)).unwrap();
            let zgoda = zapisana_zgoda(&home, &zrodlo, adresat);
            match zmiana {
                "nowsza wiadomość" => wpis("wlasciciel"),
                "kosz" => {
                    z_systemem(|k| db.usun(k, &wid, false)).unwrap();
                }
                _ => {}
            }
            odzyskaj_zgody(&stan.rej).unwrap();
            let id = zgoda["id"].as_str().unwrap();
            let przekazana = db.wpis_po_kluczu_baza(db.polaczenie(), &wid, id).unwrap().is_some();
            assert_eq!(przekazana, zmiana.is_empty(), "{zmiana}");
            assert_eq!(
                znajdz_zgode_platnosci(&home, Some(SKLEP), None).is_some(),
                przekazana,
                "{zmiana}: zgoda w pliku"
            );
            assert_eq!(
                db.przebiegi_watku(db.polaczenie(), &wid, true).unwrap().len(),
                usize::from(przekazana)
            );
            assert_eq!(
                db.meta(db.polaczenie(), &slad, None).unwrap(),
                None,
                "{zmiana}: ślad w bazie"
            );
        }
    }

    /// Nowsza wiadomość właściciela jest w połowie zapisu, gdy panel przekazuje zgodę agentowi.
    #[test]
    fn zgoda_nie_idzie_do_agenta_po_nowszej_wiadomosci() {
        let dom = tempfile::tempdir().unwrap();
        let home = dom.path().to_path_buf();
        let stan = stan_w(&home);
        let db = crate::rozmowy::baza(&home).unwrap();
        let watek = z_systemem(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
        let wid = wartosc_jako_napis(&watek["id"]);
        let wpis = |db: &Rozmowy<BazaSqlite>, k: &mut Kontekst<'_, crate::rozmowy::System>, rodzaj: &str| {
            db.dodaj_wpis(
                k,
                &wid,
                rodzaj,
                rodzaj,
                rodzaj,
                &[],
                "jarvo",
                &[],
                &[],
                &Map::new(),
                None,
                None,
            )
            .unwrap();
        };
        z_systemem(|k| {
            wpis(&db, k, "system");
            db.zapamietaj_koniec_watku(k, &wid, "slad")
        })
        .unwrap();
        let zgoda = zapisana_zgoda(&home, "z", "jarvo");
        let (w_polowie, czekaj) = std::sync::mpsc::channel();
        let wynik = std::thread::scope(|s| {
            s.spawn(|| {
                let db = crate::rozmowy::baza(&home).unwrap();
                z_systemem(|k| {
                    let tx = db.tx_wejscie(k)?;
                    wpis(&db, k, "wlasciciel");
                    w_polowie.send(()).unwrap();
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    db.tx_wyjscie(tx, true, k)
                })
                .unwrap();
            });
            czekaj.recv().unwrap();
            przekaz_zgode(&stan, &db, &wid, &zgoda, false, "jarvo", "slad")
        });
        assert!(matches!(wynik, Err(BladAkcji::Http(r)) if r.status() == StatusCode::CONFLICT));
        let zgoda_id = zgoda["id"].as_str().unwrap();
        assert!(
            db.wpis_po_kluczu_baza(db.polaczenie(), &wid, zgoda_id)
                .unwrap()
                .is_none()
        );
    }

    /// Zerwane połączenie w połowie zgody (telefon zmienił sieć): odmowa czeka, aż zgoda się skończy, i ją cofa.
    #[tokio::test]
    async fn odmowa_po_zerwanym_polaczeniu_czeka_na_zgode_i_ja_cofa() {
        let dom = tempfile::tempdir().unwrap();
        let home = dom.path().to_path_buf();
        let (stan, watek, body) = prosba_agenta(&home);
        let wid = wartosc_jako_napis(&watek["id"]);
        let wyslij = |odmowa: bool| {
            let trasa = if odmowa { "odmowa" } else { "zgoda" };
            let tresc = serde_json::json!({"pozycja": body.pozycja, "kwota": body.kwota, "odbiorca": body.odbiorca});
            let zadanie = Request::builder()
                .method("POST")
                .uri(format!("/rozmowy/{wid}/{trasa}-platnosci"))
                .header("content-type", "application/json")
                .body(Body::from(tresc.to_string()))
                .unwrap();
            tokio::spawn(decyzja_platnosci(stan.clone(), zadanie, odmowa))
        };
        let db = crate::rozmowy::baza(&home).unwrap();
        let slad = slad_klikniecia(&format!("{wid}:{}", body.pozycja), "jarvo", "49 zł", SKLEP);
        // zajęty plik zgód zatrzymuje zgodę w połowie: ślad kliknięcia już jest, wpisu jeszcze nie
        let plik_zajety = zablokuj_plik(&home).ok().unwrap();
        let zgoda = wyslij(false);
        while db.meta(db.polaczenie(), &slad, None).unwrap().is_none() {
            assert!(!zgoda.is_finished());
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        zgoda.abort();
        let _ = zgoda.await;
        assert!(
            stan.zapis.try_lock().is_err(),
            "zgoda trwa, a odmowa może wejść w środek"
        );
        let odmowa = wyslij(true);
        drop(plik_zajety);
        assert_eq!(odmowa.await.unwrap().status(), StatusCode::OK);
        let zgody = czytaj_zgody(&home).ok().unwrap();
        assert_eq!(zgody.len(), 1);
        assert!(zgody[0].contains_key("odmowa_at"));
        let wpisy = db.wpisy(db.polaczenie(), &wid, None, None, 50).unwrap();
        let teksty: Vec<_> = wpisy.iter().map(|w| w["tekst"].as_str().unwrap()).collect();
        assert_eq!(teksty.len(), 2, "{teksty:?}");
        assert!(teksty[0].starts_with("Zgoda na płatność") && teksty[1].starts_with("Nie zgadzam się"));
    }

    /// Odmowa zapisana między przygotowaniem zgody a jej wpisaniem do pliku wygrywa; wcześniejsza nie przeszkadza.
    #[test]
    fn spozniona_zgoda_nie_przechodzi_po_odmowie() {
        for odmowiona in ["w:m1", "w:m2"] {
            let dom = tempfile::tempdir().unwrap();
            let home = dom.path();
            let decyzja = |zrodlo: &str, odmowa: bool| {
                przygotuj_decyzje(home, "49 zł", SKLEP, zrodlo, None, None, "jarvo", odmowa)
                    .ok()
                    .unwrap()
                    .0
            };
            decyzja("w:m0", true);
            let zgoda = decyzja("w:m1", false);
            decyzja(odmowiona, true);
            assert!(dopisz_zgode(home, &zgoda).is_err(), "{odmowiona}");
            assert_eq!(
                czytaj_zgody(home).ok().map(|z| z.len()),
                Some(2),
                "{odmowiona}: rejestr"
            );
            assert!(znajdz_zgode_platnosci(home, Some(SKLEP), None).is_none(), "{odmowiona}");
            assert!(
                dopisz_zgode(home, &decyzja("w:m3", false)).is_ok(),
                "{odmowiona}: nowa prośba"
            );
        }
    }

    /// Wiadomość ze zgodą jest zapisana, a zaraz potem baza przestaje odpowiadać: agent ma zgodę, więc zostaje.
    #[tokio::test]
    async fn blad_bazy_po_zapisie_nie_zabiera_zgody_ktora_agent_dostal() {
        let dom = tempfile::tempdir().unwrap();
        let home = dom.path().to_path_buf();
        let (stan, watek, body) = prosba_agenta(&home);
        let wid = wartosc_jako_napis(&watek["id"]);
        let baza = rusqlite::Connection::open(home.join("jarvo/state/rozmowy.db")).unwrap();
        // od zlecenia przebiegu każdy odczyt wpisów kończy się błędem, a status rozmowy się nie zapisuje
        baza.execute_batch(
            "CREATE TABLE awaria (t TEXT);
             ALTER TABLE wpisy RENAME TO wpisy_t;
             CREATE VIEW wpisy AS SELECT * FROM wpisy_t WHERE (SELECT json(t) FROM awaria) IS NULL;
             CREATE TRIGGER dopisuje INSTEAD OF INSERT ON wpisy BEGIN INSERT INTO wpisy_t VALUES (NEW.id, NEW.watek_id,
               NEW.seq, NEW.rodzaj, NEW.tekst, NEW.tresc, NEW.szukaj, NEW.adresaci, NEW.tryb, NEW.zalaczniki, NEW.obrazy,
               NEW.dane, NEW.klucz, NEW.utworzony_at); END;
             CREATE TRIGGER psuje_odczyt AFTER INSERT ON przebiegi BEGIN INSERT INTO awaria VALUES ('awaria'); END;
             CREATE TRIGGER psuje_status BEFORE UPDATE OF status ON watki WHEN NEW.status = 'pracuje'
               BEGIN SELECT RAISE(ABORT, 'awaria'); END;",
        )
        .unwrap();
        assert!(decyzja_sync(&stan, &wid, &watek, &body, false).is_err());
        let zgoda = znajdz_zgode_platnosci(&home, Some(SKLEP), None).expect("agent ma wiadomość, a zgoda zniknęła");
        baza.execute_batch("DROP TRIGGER psuje_odczyt; DROP TRIGGER psuje_status; DELETE FROM awaria;")
            .unwrap();
        assert!(
            decyzja_sync(&stan, &wid, &watek, &body, false).is_ok(),
            "ponowne kliknięcie"
        );
        let zgody = czytaj_zgody(&home).ok().unwrap();
        assert!(zgody.len() == 1 && rowne_map(&zgody[0], &zgoda));
        let db = crate::rozmowy::baza(&home).unwrap();
        assert_eq!(db.przebiegi_watku(db.polaczenie(), &wid, true).unwrap().len(), 1);
    }

    /// Zgoda jest już w pliku, a baza odrzuca całą wiadomość dopiero przy zatwierdzaniu.
    #[tokio::test]
    async fn zgoda_znika_gdy_baza_nie_zatwierdzi_wiadomosci() {
        let dom = tempfile::tempdir().unwrap();
        let home = dom.path().to_path_buf();
        let (stan, watek, body) = prosba_agenta(&home);
        let wid = wartosc_jako_napis(&watek["id"]);
        let baza = rusqlite::Connection::open(home.join("jarvo/state/rozmowy.db")).unwrap();
        baza.execute_batch(
            "CREATE TABLE proba (id TEXT REFERENCES watki(id) DEFERRABLE INITIALLY DEFERRED);
             CREATE TRIGGER psuje_koniec AFTER INSERT ON przebiegi BEGIN INSERT INTO proba VALUES ('nie ma'); END;",
        )
        .unwrap();
        assert!(decyzja_sync(&stan, &wid, &watek, &body, false).is_err());
        assert_eq!(czytaj_zgody(&home).ok().map(|z| z.len()), Some(0));
    }
}
