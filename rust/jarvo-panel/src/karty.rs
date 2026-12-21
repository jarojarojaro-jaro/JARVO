//! Karty pracy w wątku (trasy_rozmow.py:1507): `GET /karty` i `GET /karty/{tid}` bez prefiksu.
//! Rodzic dokłada prefiks i wewnętrzne uwierzytelnienie. Odczyt tylko z tej strony, stan silnika z nagłówka
//! wewnętrznego `x-jarvo-silnik` (`0` = niedostępny), odpowiedzi i kolejność kluczy jak w Pythonie.

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use jarvo_rdzen::blad::Blad;
use jarvo_rdzen::hq_agenci::{self, Agenci};
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::hq_karty::{self, PrzebiegZrodla, StanZrodla};
use jarvo_rdzen::system;
use serde_json::{Map, Value};

const SILNIK_PL: &str =
    "Silnik rozmów nie działa: odśwież stronę albo zajrzyj do Ustawienia › Stan.";
const SILNIK_EN: &str =
    "The conversation engine is not running: reload the page or check Settings › Status.";
const CSRF_PL: &str = "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.";
const CSRF_EN: &str = "Read refused: the request did not come from the Jarvo dashboard.";
const BRAK_PL: &str = "Nie ma takiej karty.";
const BRAK_EN: &str = "No such card.";

struct Agencja {
    recenzent: String,
    znani: HashSet<String>,
}

/// `plugin_api.FLEET_FILE`: `fleet.json` leży w katalogu wtyczki panelu (`<dane>/plugins/jarvo-hq/dashboard`).
fn fleet_file(home: &Path) -> PathBuf {
    home.join("plugins")
        .join("jarvo-hq")
        .join("dashboard")
        .join("fleet.json")
}

fn agencja(home: &Path) -> Agencja {
    let jarvo_dir = hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let agenci_json = jarvo_dir.join("state").join("agenci.json");
    let mut agenci = Agenci::nowy(fleet_file(home), agenci_json);
    let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
    let mut znani = HashSet::new();
    if let Ok(lista) = agenci.nazwy(tryb) {
        for v in lista {
            if let Value::String(s) = v {
                znani.insert(s);
            }
        }
    }
    if znani.contains("jarvo") {
        znani.insert("jarvo-lekki".to_owned());
    }
    Agencja {
        recenzent: agenci.recenzent(),
        znani,
    }
}

/// `czytnik.Czytnik.state_db` + `_state_db` z trasy: nazwa profilu z listy agentów, `state.db` po rozwiązaniu
/// dowiązań musi leżeć w `<home>/profiles` i być plikiem; inaczej `None`.
fn state_db(home: &Path, znani: &HashSet<String>, profil: &str) -> Option<PathBuf> {
    if !hq_agenci::profil_pasuje(profil) || !znani.contains(profil) {
        return None;
    }
    let root = home.join("profiles");
    let root_r = std::fs::canonicalize(&root).ok()?;
    let plik = root.join(profil).join("state.db");
    let sciezka = std::fs::canonicalize(&plik).ok()?;
    if sciezka == root_r || !sciezka.starts_with(&root_r) || !sciezka.is_file() {
        return None;
    }
    Some(sciezka)
}

/// Query FastAPI/Starlette: `parse_qsl(..., keep_blank_values=True)`, powtórzone `id` = ostatnia wartość.
fn id_z_zapytania(query: Option<&str>) -> String {
    let mut id = String::new();
    for (nazwa, wartosc) in url::form_urlencoded::parse(query.unwrap_or("").as_bytes()) {
        if nazwa.as_ref() == "id" {
            id = wartosc.into_owned();
        }
    }
    id
}

fn naglowek<'a>(request: &'a Request, nazwa: &str) -> Cow<'a, str> {
    let Some(wartosc) = request.headers().get(nazwa) else {
        return Cow::Borrowed("");
    };
    match wartosc.to_str() {
        Ok(s) => Cow::Borrowed(s),
        Err(_) => Cow::Owned(wartosc.as_bytes().iter().map(|&b| b as char).collect()),
    }
}

/// `tylko_ta_strona` z trasy_rozmow.py.
fn sprawdz_odczyt(request: &Request) -> Option<Response> {
    let skad = naglowek(request, "sec-fetch-site");
    let skad = system::py_strip(skad.as_ref());
    if !skad.is_empty()
        && !skad.eq_ignore_ascii_case("same-origin")
        && !skad.eq_ignore_ascii_case("none")
    {
        return Some(crate::blad(403, "csrf", CSRF_PL, CSRF_EN));
    }
    None
}

fn sprawdz_silnik(request: &Request) -> Option<Response> {
    let stan = naglowek(request, "x-jarvo-silnik");
    if system::py_strip(stan.as_ref()) == "0" {
        return Some(crate::blad(503, "silnik", SILNIK_PL, SILNIK_EN));
    }
    None
}

fn domyslny_404() -> Response {
    crate::odpowiedz_json(404, &serde_json::json!({"detail": "Not Found"}))
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn zbuduj_stan(home: &Path, ids: &[String], agencja: &Agencja) -> Result<Map<String, Value>, Blad> {
    let db = home.join("kanban.db");
    let recenzent = agencja.recenzent.as_str();
    let znani = &agencja.znani;
    let mut state_db_cb = |profil: &str| -> Result<Option<PathBuf>, Blad> {
        Ok(state_db(home, znani, profil))
    };
    let mut etykieta_cb = |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, Blad> {
        let brak = Value::Null;
        let wynik = hq_hq_core::tool_label_z(name, args.unwrap_or(&brak))?;
        match wynik {
            Value::Object(mapa) => Ok(mapa),
            _ => Ok(Map::new()),
        }
    };
    let mut utajnij_cb = |tekst: &str| -> Result<Value, Blad> {
        Ok(Value::String(crate::utajnij(tekst)))
    };
    let mut zrodla = StanZrodla {
        recenzent: Some(recenzent),
        state_db: &mut state_db_cb,
        etykieta: &mut etykieta_cb,
        utajnij: &mut utajnij_cb,
    };
    hq_karty::stan_kart::<Blad>(&db, ids, &mut zrodla, &mut || Ok(()))
}

fn zbuduj_karte(home: &Path, tid: &str, agencja: &Agencja) -> Result<Option<Value>, Blad> {
    let ids = [tid.to_owned()];
    let mut stan = zbuduj_stan(home, &ids, agencja)?;
    let Some(karta) = stan.remove(tid) else {
        return Ok(None);
    };
    let db = home.join("kanban.db");
    let recenzent = agencja.recenzent.as_str();
    let znani = &agencja.znani;
    let mut state_db_cb = |profil: &str| -> Result<Option<PathBuf>, Blad> {
        Ok(state_db(home, znani, profil))
    };
    let mut wiadomosci_cb = |sciezka: &Path, sesja: &str| -> Result<Value, Blad> {
        let mut przerwij = || Ok(());
        let (_, wiadomosci) =
            hq_hq_core::read_session_messages(sciezka, Some(sesja), None, 120, &mut przerwij)?;
        Ok(Value::Array(wiadomosci))
    };
    let mut aktywnosc_cb = |wiadomosci: &Value| -> Result<Value, Blad> {
        let lista = wiadomosci.as_array().map(Vec::as_slice).unwrap_or(&[]);
        let kroki = hq_hq_core::activity_from_messages(lista, hq_hq_core::ACTIVITY_LIMIT)?;
        Ok(Value::Array(kroki))
    };
    let mut utajnij_cb = |tekst: &str| -> Result<Value, Blad> {
        Ok(Value::String(crate::utajnij(tekst)))
    };
    let mut zrodla = PrzebiegZrodla {
        recenzent: Some(recenzent),
        state_db: &mut state_db_cb,
        wiadomosci: &mut wiadomosci_cb,
        aktywnosc: &mut aktywnosc_cb,
        utajnij: &mut utajnij_cb,
    };
    let przebieg = hq_karty::przebieg::<Blad>(&db, tid, &mut zrodla, &mut || Ok(()))?;
    let Value::Object(mut mapa) = karta else {
        return Ok(None);
    };
    mapa.insert("przebieg".to_owned(), Value::Array(przebieg));
    Ok(Some(Value::Object(mapa)))
}

async fn karty(State(home): State<PathBuf>, request: Request) -> Response {
    if let Some(odmowa) = sprawdz_odczyt(&request) {
        return odmowa;
    }
    if let Some(odmowa) = sprawdz_silnik(&request) {
        return odmowa;
    }
    let id = id_z_zapytania(request.uri().query());
    let ids: Vec<String> = id.split(',').map(str::to_owned).collect();
    let wynik = tokio::task::spawn_blocking(move || {
        let agencja = agencja(&home);
        zbuduj_stan(&home, &ids, &agencja)
    })
    .await;
    match wynik {
        Ok(Ok(stan)) => {
            let mut mapa = Map::new();
            mapa.insert("karty".to_owned(), Value::Object(stan));
            crate::odpowiedz_json(200, &Value::Object(mapa))
        }
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

async fn karta(State(home): State<PathBuf>, request: Request) -> Response {
    let raw = request.uri().path().rsplit('/').next().unwrap_or("");
    let tid = percent_encoding::percent_decode_str(raw).decode_utf8_lossy();
    if tid.contains('/') {
        return domyslny_404();
    }
    if let Some(odmowa) = sprawdz_odczyt(&request) {
        return odmowa;
    }
    if let Some(odmowa) = sprawdz_silnik(&request) {
        return odmowa;
    }
    if hq_karty::poprawne_id([tid.as_ref()]).is_empty() {
        return crate::blad(404, "brak", BRAK_PL, BRAK_EN);
    }
    let tid = tid.into_owned();
    let wynik = tokio::task::spawn_blocking(move || {
        let agencja = agencja(&home);
        zbuduj_karte(&home, &tid, &agencja)
    })
    .await;
    match wynik {
        Ok(Ok(Some(karta))) => {
            let mut mapa = Map::new();
            mapa.insert("karta".to_owned(), karta);
            crate::odpowiedz_json(200, &Value::Object(mapa))
        }
        Ok(Ok(None)) => crate::blad(404, "brak", BRAK_PL, BRAK_EN),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

pub(crate) fn router(home: PathBuf) -> Router {
    Router::new()
        .route("/karty", get(karty))
        .route("/karty/{tid}", get(karta))
        .with_state(home)
}
