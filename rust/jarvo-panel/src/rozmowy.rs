//! Rozmowy aplikacji Jarvo w panelu Rusta: odczyt tras `GET /rozmowy`, `GET /rozmowy/{wid}`,
//! `GET /przebiegi/{pid}`, `GET /agenci` i `GET /rozmowcy` z `hq/plugin/trasy_rozmow.py`.
//! `System` jest wykonaniem `hq_rozmowy::Otoczenie` w Ruście (bez Pythona): połączenia SQLite do
//! zapisu i odczytu, prawa 0600 i identyfikatory z `getrandom`. `baza` otwiera `rozmowy.db` dla
//! zapisu i odczytu (tworzy plik 0600 i migruje), a router czyta bez tworzenia bazy i zmiany praw,
//! gdy `JARVO_PANEL_OBSERWATOR` nie jest `1`. Rodzic dokłada prefiks, klucz panelu i globalny CSRF
//! zapisu; tu jest odczyt tylko z tej strony.

use crate::aplikacja::{fleet_file, parametr, pary_zapytania, watek_krotki};
use crate::przebiegi::{BRAK_PRACY_EN, BRAK_PRACY_PL};
use crate::zapisy::{BRAK_ROZMOWY_EN, BRAK_ROZMOWY_PL, watek_pelny};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use jarvo_fundament::blad::Blad;
use jarvo_fundament::proba;
use jarvo_fundament::przenosne;
use jarvo_logika_panelu::hq_agenci::{self, Agenci};
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_rozmowy::{self, BazaSqlite, BladSqlite, Rozmowy};
use percent_encoding::percent_decode_str;
use serde_json::{Map, Value, json};

const ZLY_FILTR_PL: &str = "Nieznany filtr.";
const ZLY_FILTR_EN: &str = "Unknown filter.";
const ZLY_KURSOR_PL: &str = "Zły kursor listy.";
const ZLY_KURSOR_EN: &str = "Bad list cursor.";

fn teraz_systemowy() -> f64 {
    crate::teraz()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Wykonanie `hq_rozmowy::Otoczenie` w Ruście: połączenia SQLite do zapisu i odczytu, zegar
/// systemowy, identyfikatory z `getrandom` i przenośny tryb 0600.
#[derive(Debug)]
pub(crate) struct System;

impl hq_rozmowy::Otoczenie for System {
    type Baza = BazaSqlite;
    type Blad = BladSqlite;

    fn polacz(&mut self, sciezka: &Path) -> Result<BazaSqlite, BladSqlite> {
        BazaSqlite::nowa(sciezka)
    }

    fn zegar(&mut self) -> Result<f64, BladSqlite> {
        Ok(teraz_systemowy())
    }

    fn nowe_id(&mut self, prefiks: &str, teraz: f64) -> Result<String, BladSqlite> {
        let mut los = [0u8; 4];
        getrandom::getrandom(&mut los).map_err(|e| Blad::bez_sciezki(io::Error::other(e.to_string())))?;
        let [a, b, c, d] = los;
        let los_hex = format!("{a:02x}{b:02x}{c:02x}{d:02x}");
        Ok(hq_rozmowy::nowe_id(prefiks, teraz, &los_hex))
    }

    fn migracje(&mut self) -> Result<Vec<String>, BladSqlite> {
        Ok(hq_rozmowy::MIGRACJE.iter().map(|s| (*s).to_owned()).collect())
    }

    fn tryb_0600(&mut self, sciezka: &Path) -> Result<(), BladSqlite> {
        przenosne::chron(sciezka, Some(false)).map_err(BladSqlite::from)
    }

    fn czy_oserror(&self, blad: &BladSqlite) -> bool {
        blad.0.zrodlo_systemu().is_some()
    }

    fn czy_sqlite(&self, blad: &BladSqlite) -> bool {
        blad.czy_sqlite()
    }

    fn czy_integrity(&self, blad: &BladSqlite) -> bool {
        blad.czy_integralnosc()
    }
}

fn katalog_jarvo(home: &Path) -> PathBuf {
    hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref())
}

fn agencja(home: &Path) -> (Agenci, bool) {
    let agenci_json = katalog_jarvo(home).join("state").join("agenci.json");
    let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
    (Agenci::nowy(fleet_file(home), agenci_json), tryb)
}

fn sciezka_bazy(home: &Path) -> PathBuf {
    katalog_jarvo(home).join("state").join("rozmowy.db")
}

fn otworz_rozmowy(sciezka: PathBuf, migruj: bool) -> Result<Rozmowy<BazaSqlite>, BladSqlite> {
    let mut ot = System;
    let mut przerwanie = || Ok::<(), io::Error>(());
    let mut k = hq_rozmowy::Kontekst {
        ot: &mut ot,
        przerwanie: &mut przerwanie,
    };
    let db = Rozmowy::<BazaSqlite>::nowy(sciezka, &mut k)?;
    if migruj {
        db.migruj(&mut k)?;
    }
    Ok(db)
}

/// Wspólne repozytorium rozmów dla zapisu i odczytu: `JARVO_DATA_DIR/state/rozmowy.db` albo
/// `<HOME>/jarvo/state/rozmowy.db`. Tworzy katalog i plik 0600, otwiera zapis i wykonuje migracje.
pub(crate) fn baza(home: &Path) -> Result<Rozmowy<BazaSqlite>, BladSqlite> {
    otworz_rozmowy(sciezka_bazy(home), true)
}

/// Odczyt istniejącej bazy bez tworzenia pliku, migracji i zmiany praw (router, gdy panel nie jest
/// obserwatorem).
fn baza_odczytu(home: &Path) -> Result<Rozmowy<BazaSqlite>, BladSqlite> {
    let sciezka = sciezka_bazy(home);
    if !sciezka.is_file() {
        drop(jarvo_fundament::sqlite::otworz_ro(&sciezka, Duration::ZERO)?);
    }
    otworz_rozmowy(sciezka, false)
}

fn czy_obserwator() -> bool {
    std::env::var("JARVO_PANEL_OBSERWATOR").as_deref() == Ok("1")
}

#[derive(Clone)]
struct Stan {
    rej: crate::rejestr::Rejestr,
    db: Arc<Mutex<Option<Arc<Rozmowy<BazaSqlite>>>>>,
    obserwator: bool,
}

impl Stan {
    fn wspolna_baza(&self) -> Result<Arc<Rozmowy<BazaSqlite>>, BladSqlite> {
        let mut g = self.db.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(db) = g.as_ref() {
            return Ok(db.clone());
        }
        let home = self.rej.home().to_path_buf();
        let db = Arc::new(if self.obserwator {
            baza(&home)?
        } else {
            baza_odczytu(&home)?
        });
        *g = Some(db.clone());
        Ok(db)
    }
}

/// Trasy rozmów bez prefiksu wtyczki.
pub(crate) fn router(rej: crate::rejestr::Rejestr) -> Router {
    let obserwator = czy_obserwator();
    let home = rej.home().to_path_buf();
    let db = if obserwator { baza(&home) } else { baza_odczytu(&home) };
    let db = db.ok().map(Arc::new);
    let stan = Stan {
        rej,
        db: Arc::new(Mutex::new(db)),
        obserwator,
    };
    Router::new()
        .route("/rozmowy", get(lista_rozmow))
        .route("/rozmowy/{wid}", get(rozmowa))
        .route("/przebiegi/{pid}", get(przebieg))
        .route("/agenci", get(lista_agentow))
        .route("/rozmowcy", get(lista_rozmowcow))
        .with_state(stan)
}

fn domyslny_404() -> Response {
    crate::odpowiedz_json(404, &json!({"detail": "Not Found"}))
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn blad_pydantic(typ: &str, komunikat: &str, wartosc: &str) -> Response {
    let mut element = Map::new();
    element.insert("type".to_owned(), Value::String(typ.to_owned()));
    element.insert(
        "loc".to_owned(),
        Value::Array(vec![
            Value::String("query".to_owned()),
            Value::String("limit".to_owned()),
        ]),
    );
    element.insert("msg".to_owned(), Value::String(komunikat.to_owned()));
    element.insert("input".to_owned(), Value::String(wartosc.to_owned()));
    let mut body = Map::new();
    body.insert("detail".to_owned(), Value::Array(vec![Value::Object(element)]));
    crate::odpowiedz_json(422, &Value::Object(body))
}

fn id_poprawny(s: &str, prefiks: &str) -> bool {
    s.strip_prefix(prefiks).is_some_and(|reszta| {
        reszta.len() == 21 && reszta.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    })
}

fn parsuj_kursor(przed: &str) -> Option<hq_rozmowy::KursorListy> {
    let (strefa, reszta) = match przed.strip_prefix("p:") {
        Some(r) => (1i64, r),
        None => (0i64, przed),
    };
    let (ts, id) = reszta.split_once(':')?;
    if id.contains(':') {
        return None;
    }
    let ts = jarvo_fundament::json::parsuj::<f64>(ts)?;
    hq_rozmowy::kursor_zweryfikuj(ts, id.to_owned(), strefa).ok()
}

fn kursor_tekst(kursor: Option<hq_rozmowy::KursorListy>) -> Value {
    match kursor {
        None => Value::Null,
        Some((ts, id, strefa)) => {
            let przedrostek = if strefa != 0 { "p:" } else { "" };
            Value::String(format!("{przedrostek}{}:{id}", hq_rozmowy::repr_float(ts)))
        }
    }
}

pub(crate) fn lista_rozmowcow_panelu(
    rej: &crate::rejestr::Rejestr,
    db: &Rozmowy<BazaSqlite>,
) -> Result<Vec<Value>, ()> {
    if rej.dziala() {
        return rej.lista_rozmowcow_silnika().map_err(|_| ());
    }
    rej.lista_rozmowcow_z_bazy(db).map_err(|_| ())
}

#[derive(Debug)]
enum BladListy {
    ZlyKursor,
    Wewnetrzny,
}

#[derive(Debug)]
struct BladWewnetrzny;

async fn lista_rozmow(State(stan): State<Stan>, request: Request) -> Response {
    let pary = pary_zapytania(request.uri().query());
    let limit = match parametr(&pary, "limit") {
        None => 50,
        Some(s) => match crate::parsuj_int_pydantic(s) {
            Ok(0) => 50,
            Ok(v) => v.clamp(1, 50),
            Err(blad) => return blad_pydantic(blad.typ(), blad.komunikat(), s),
        },
    };
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    let filtr = parametr(&pary, "filtr").unwrap_or("rozmowy");
    if !matches!(filtr, "rozmowy" | "przypiete" | "archiwum" | "kosz") {
        return crate::blad(422, "zle_dane", ZLY_FILTR_PL, ZLY_FILTR_EN);
    }
    let filtr = filtr.to_owned();
    let q: String = parametr(&pary, "q").unwrap_or("").chars().take(200).collect();
    let przed = parametr(&pary, "przed").unwrap_or("").to_owned();
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladListy> {
        let db = stan.wspolna_baza().map_err(|_| BladListy::Wewnetrzny)?;
        let baza = db.polaczenie();
        let przed_k = if przed.is_empty() {
            None
        } else {
            Some(parsuj_kursor(&przed).ok_or(BladListy::ZlyKursor)?)
        };
        let (watki, dalej) = db
            .lista(baza, &filtr, &q, limit, przed_k)
            .map_err(|_| BladListy::Wewnetrzny)?;
        let mut mapa = Map::new();
        mapa.insert(
            "watki".to_owned(),
            Value::Array(watki.iter().map(|w| Value::Object(watek_krotki(w))).collect()),
        );
        mapa.insert("dalej".to_owned(), kursor_tekst(dalej));
        Ok(Value::Object(mapa))
    })
    .await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(BladListy::ZlyKursor)) => crate::blad(422, "zly_kursor", ZLY_KURSOR_PL, ZLY_KURSOR_EN),
        Ok(Err(BladListy::Wewnetrzny)) | Err(_) => blad_wewnetrzny(),
    }
}

async fn rozmowa(State(stan): State<Stan>, request: Request) -> Response {
    let raw = request.uri().path().rsplit('/').next().unwrap_or("");
    let wid = percent_decode_str(raw).decode_utf8_lossy().into_owned();
    if wid.contains('/') {
        return domyslny_404();
    }
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    if !proba::id_watku(&wid) {
        return crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN);
    }
    let seq = stan.rej.hub().kursor();
    let wynik = tokio::task::spawn_blocking(move || -> Result<Option<Value>, BladWewnetrzny> {
        let db = stan.wspolna_baza().map_err(|_| BladWewnetrzny)?;
        let baza = db.polaczenie();
        let w = db.watek(baza, &wid).map_err(|_| BladWewnetrzny)?;
        let Some(w) = w else {
            return Ok(None);
        };
        let pelny = watek_pelny(db.as_ref(), baza, &w, &stan.rej).map_err(|_| BladWewnetrzny)?;
        let mut out = Map::new();
        out.insert("watek".to_owned(), Value::Object(pelny));
        out.insert("seq".to_owned(), Value::String(seq));
        Ok(Some(Value::Object(out)))
    })
    .await;
    match wynik {
        Ok(Ok(Some(v))) => crate::odpowiedz_json(200, &v),
        Ok(Ok(None)) => crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

async fn przebieg(State(stan): State<Stan>, request: Request) -> Response {
    let raw = request.uri().path().rsplit('/').next().unwrap_or("");
    let pid = percent_decode_str(raw).decode_utf8_lossy().into_owned();
    if pid.contains('/') {
        return domyslny_404();
    }
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    if !id_poprawny(&pid, "p_") {
        return crate::blad(404, "brak", BRAK_PRACY_PL, BRAK_PRACY_EN);
    }
    let rej = stan.rej.clone();
    let wynik = tokio::task::spawn_blocking(move || -> Result<Option<Value>, BladWewnetrzny> {
        let db = stan.wspolna_baza().map_err(|_| BladWewnetrzny)?;
        let baza = db.polaczenie();
        let p = db.przebieg(baza, &pid).map_err(|_| BladWewnetrzny)?;
        let Some(p) = p else {
            return Ok(None);
        };
        let widok = rej.widok(&p, true);
        let mut out = Map::new();
        out.insert("przebieg".to_owned(), Value::Object(widok));
        Ok(Some(Value::Object(out)))
    })
    .await;
    match wynik {
        Ok(Ok(Some(v))) => crate::odpowiedz_json(200, &v),
        Ok(Ok(None)) => crate::blad(404, "brak", BRAK_PRACY_PL, BRAK_PRACY_EN),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

async fn lista_agentow(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    let home = stan.rej.home().to_path_buf();
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladWewnetrzny> {
        let (mut agenci, tryb) = agencja(home.as_path());
        let lista = agenci.lista(tryb).map_err(|_| BladWewnetrzny)?;
        let mut out = Map::new();
        out.insert("agenci".to_owned(), Value::Array(lista));
        Ok(Value::Object(out))
    })
    .await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

async fn lista_rozmowcow(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladWewnetrzny> {
        let db = stan.wspolna_baza().map_err(|_| BladWewnetrzny)?;
        let lista = lista_rozmowcow_panelu(&stan.rej, db.as_ref()).map_err(|_| BladWewnetrzny)?;
        let mut out = Map::new();
        out.insert("rozmowcy".to_owned(), Value::Array(lista));
        Ok(Value::Object(out))
    })
    .await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}
