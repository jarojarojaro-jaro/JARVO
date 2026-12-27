//! Akcje przebiegów aplikacji Jarvo (`hq/plugin/trasy_rozmow.py` i `hq/plugin/przebiegi.py`):
//! `POST /przebiegi/{pid}/stop`, `.../zatrzymaj`, `.../anuluj`, `.../wyslij`, `.../wyslij-teraz`,
//! `.../zgoda`, `.../dopisz` i `.../ponow`, bez prefiksu wtyczki. Rodzic dokłada prefiks, klucz panelu i
//! globalny CSRF zapisu. Akcje, przejścia i widok wykonuje `Rejestr`; tu jest tylko walidacja HTTP,
//! tempo, zapis nowego wpisu dopisku i odpowiedź.

use crate::aplikacja::CIALO_MAKS;
use crate::cialo;
use crate::komendy::czas_systemowy;
use crate::platnosci::{DECYZJA_EN, DECYZJA_PL, parsuj_json_python};
use crate::wklejki;
use crate::zapisy::{
    BladAkcji, TempoGuard, TempoStan, blad_pole, dalej_po_zapisie, oznacz_dopisany, rezerwuj_tempo, sprawdz_watek,
    w_tle,
};
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::system;
use jarvo_logika_panelu::hq_rozmowy::{BazaSqlite, Kontekst, Rozmowy};
use percent_encoding::percent_decode_str;
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub(crate) const BRAK_PRACY_PL: &str = "Nie ma takiej pracy.";
pub(crate) const BRAK_PRACY_EN: &str = "No such run.";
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
const DOPISZ_MAKS: usize = 4_000;
#[derive(Clone)]
struct Stan {
    rej: crate::rejestr::Rejestr,
    tempo: Arc<Mutex<TempoStan>>,
}

/// Trasy akcji przebiegów bez prefiksu wtyczki.
pub(crate) fn router(rej: crate::rejestr::Rejestr) -> Router {
    let stan = Stan {
        rej,
        tempo: Arc::new(Mutex::new(TempoStan::nowy())),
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

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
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

struct ZgodaBody {
    wybor: String,
    request_id: String,
}

struct DopiszBody {
    tekst: String,
    klucz: Option<String>,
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
    if mapa.keys().any(|k| k.as_str() != "wybor" && k.as_str() != "request_id") {
        return Err(blad_pole(""));
    }
    Ok(ZgodaBody { wybor, request_id })
}

async fn czytaj_zgoda(naglowki: &HeaderMap, cialo: Body) -> Result<ZgodaBody, Response> {
    let dane = cialo::bajty_json(naglowki, cialo, CIALO_MAKS).await?;
    if dane.is_empty() {
        return Err(blad_decyzja());
    }
    let wartosc = parsuj_json_python(&dane).ok_or_else(blad_decyzja)?;
    waliduj_zgode(&wartosc)
}

fn poprawny_klucz(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len()) && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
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
    let dane = cialo::bajty_json(naglowki, cialo, CIALO_MAKS).await?;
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
    let tekst = jarvo_logika_panelu::hq_rozmowy::json_wartosc(&Value::Object(mapa)).unwrap_or_default();
    sha256_hex(tekst.as_bytes())
}

// ------------------------------------------------------------------------------------------- pomocnicze

fn payload_get<'a>(p: &'a Map<String, Value>, klucz: &str) -> Option<&'a Value> {
    match p.get("payload") {
        Some(Value::Object(m)) if !m.is_empty() => m.get(klucz),
        _ => None,
    }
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
    ogon.len() == 21 && ogon.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn pid_z_sciezki(sciezka: &str) -> String {
    let raw = sciezka.rsplit('/').filter(|s| !s.is_empty()).nth(1).unwrap_or("");
    percent_decode_str(raw).decode_utf8_lossy().into_owned()
}

// ------------------------------------------------------------------------------------------- dopisek

fn z_baza<T>(
    home: &Path,
    f: impl FnOnce(&Rozmowy<BazaSqlite>, &mut Kontekst<'_, crate::rozmowy::System>) -> Result<T, BladAkcji>,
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
    f: impl FnOnce(&mut Kontekst<'_, crate::rozmowy::System>) -> Result<T, BladAkcji>,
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

struct ZlecenieDopisu<'a> {
    wid: &'a str,
    wpis_id: &'a Value,
    agent: &'a str,
    prosba: &'a str,
    rola: &'a str,
    lancuch_id: &'a str,
    czat: bool,
    nadzorowany: bool,
}

fn zlec_dopis(
    db: &Rozmowy<BazaSqlite>,
    k: &mut Kontekst<'_, crate::rozmowy::System>,
    z: &ZlecenieDopisu<'_>,
) -> Result<Map<String, Value>, BladAkcji> {
    let mut payload = Map::new();
    payload.insert("prosba".to_owned(), Value::String(z.prosba.to_owned()));
    payload.insert("obrazy".to_owned(), Value::Array(Vec::new()));
    if z.czat {
        payload.insert("czat".to_owned(), Value::Bool(true));
    }
    let zaplecze = db
        .watek_baza(db.polaczenie(), z.wid)?
        .and_then(|w| w.get("zaplecze").cloned())
        .filter(prawdziwa)
        .map(|v| tekst_pythona(&v))
        .unwrap_or_else(|| "hermes".to_owned());
    let mut pola = Map::new();
    pola.insert("watek_id".to_owned(), Value::String(z.wid.to_owned()));
    pola.insert("wpis_id".to_owned(), z.wpis_id.clone());
    pola.insert("agent".to_owned(), Value::String(z.agent.to_owned()));
    pola.insert("rola".to_owned(), Value::String(z.rola.to_owned()));
    pola.insert("zrodlo".to_owned(), Value::String("wlasciciel".to_owned()));
    pola.insert("lancuch_id".to_owned(), Value::String(z.lancuch_id.to_owned()));
    pola.insert("lancuch_zrodlo".to_owned(), Value::String("wpis".to_owned()));
    pola.insert("autor".to_owned(), Value::Null);
    pola.insert("payload".to_owned(), Value::Object(payload));
    pola.insert("nadzorowany".to_owned(), Value::Bool(z.nadzorowany));
    pola.insert("ponowienie_z".to_owned(), Value::Null);
    pola.insert("hop".to_owned(), Value::from(0));
    pola.insert("zaplecze".to_owned(), Value::String(zaplecze));
    db.dodaj_przebieg(k, None, pola).map_err(BladAkcji::Sqlite)
}

struct DopiszNowy {
    w: Map<String, Value>,
    q: Map<String, Value>,
    p: Map<String, Value>,
    wid: String,
    dane: Map<String, Value>,
}

enum DopiszFaza {
    Powtorka(Map<String, Value>),
    Kolejka,
    Nowy(Box<DopiszNowy>),
}

type WynikDopisu = (Map<String, Value>, Map<String, Value>);

fn przygotuj_dopisz(stan: &Stan, pid: &str, body: &DopiszBody, podpis: Option<&str>) -> Result<DopiszFaza, BladAkcji> {
    let home = stan.rej.home().to_path_buf();
    z_baza(&home, |db, k| {
        let p = db
            .przebieg_baza(db.polaczenie(), pid)?
            .ok_or_else(|| BladAkcji::Http(crate::blad(404, "brak", BRAK_PRACY_PL, BRAK_PRACY_EN)))?;
        let wid = p.get("watek_id").and_then(Value::as_str).unwrap_or("").to_owned();
        let w = sprawdz_watek(db.watek_baza(db.polaczenie(), &wid)?, false)?;
        let powtorka_kolejki = body
            .klucz
            .as_deref()
            .is_some_and(|k| payload_get(&p, "klucz_dopisz").and_then(Value::as_str) == Some(k));
        if p.get("stan").and_then(Value::as_str) == Some("kolejka") || powtorka_kolejki {
            if !body.tekst.is_empty() {
                let kod = if powtorka_kolejki { "klucz_zajety" } else { "nieaktywny" };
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
            let dane = jest.get("dane").and_then(Value::as_object).cloned().unwrap_or_default();
            // `cel_dopisku`: praca z prośby; `dopisane_do` ma tylko dopisek przyjęty (i każdy sprzed wersji 324)
            let dopisane_ok = ["cel_dopisku", "dopisane_do"]
                .iter()
                .any(|pole| dane.get(*pole).and_then(Value::as_str) == Some(pid));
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
        let agent = p.get("agent").and_then(Value::as_str).unwrap_or("").to_owned();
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
        let tryb = if agent == koord { "jarvo" } else { "bezposrednio" };
        let mut dane = Map::new();
        dane.insert("cel_dopisku".to_owned(), Value::String(pid.to_owned()));
        if let Some(podpis) = podpis {
            dane.insert("odcisk_wysylki".to_owned(), Value::String(podpis.to_owned()));
        }
        let home = stan.rej.home();
        let adresat = wklejki::nazwa_rozmowcy(db, &wid).unwrap_or_else(|| agent.clone());
        let cytaty = wklejki::rozpoznaj(home, db, &body.tekst, Some(&adresat));
        let prosba = if cytaty.is_empty() {
            Cow::Borrowed(body.tekst.as_str())
        } else {
            dane.extend(wklejki::do_danych(&body.tekst, &cytaty));
            Cow::Owned(wklejki::dla_agenta(home, &body.tekst, &cytaty, &adresat))
        };
        let rola = p
            .get("rola")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("rozmowa")
            .to_owned();
        let lancuch_id = p.get("lancuch_id").and_then(Value::as_str).unwrap_or("").to_owned();
        let adresaci = [Value::String(agent.clone())];
        let wynik_tx = z_tx_akcji(db, k, |k| -> Result<WynikDopisu, BladAkcji> {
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
            let zlecenie = ZlecenieDopisu {
                wid: &wid,
                wpis_id: &w_id,
                agent: &agent,
                prosba: &prosba,
                rola: &rola,
                lancuch_id: &lancuch_id,
                czat: payload_get(&p, "czat").is_some_and(prawdziwa),
                nadzorowany: p.get("nadzorowany").is_some_and(prawdziwa),
            };
            let q = zlec_dopis(db, k, &zlecenie)?;
            db.aktywnosc(k, &wid, w_at, Some(format!("Ty: {}", body.tekst)), 0, None, None)?;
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
        Ok(DopiszFaza::Nowy(Box::new(DopiszNowy { w, q, p, wid, dane })))
    })
}

// ------------------------------------------------------------------------------------------- trasy

async fn stop(State(stan): State<Stan>, request: Request) -> Response {
    stop_impl(stan, request).await
}

async fn stop_impl(stan: Stan, request: Request) -> Response {
    let pid = pid_z_sciezki(request.uri().path());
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
    let pid = pid_z_sciezki(request.uri().path());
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
    let pid = pid_z_sciezki(request.uri().path());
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
    let guard = match rezerwuj_tempo(&stan.tempo, &naglowki, "wysylka") {
        Ok(g) => g,
        Err(r) => return r,
    };
    let body = match czytaj_dopisz(&naglowki, cialo).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let pid = pid_z_sciezki(&sciezka);
    if !poprawny_przebieg(&pid) {
        return crate::blad(404, "brak", BRAK_PRACY_PL, BRAK_PRACY_EN);
    }
    let wid = stan
        .rej
        .przebieg(&pid)
        .and_then(|p| p.get("watek_id").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    let zamek = stan.rej.zamek_rozmowy(&wid).await;
    // zerwane połączenie nie przerywa pracy: zapisany dopisek ma trafić do agenta i do pozostałych kart
    tokio::spawn(async move {
        let _zamek = zamek;
        dopisz_przyjety(&stan, pid, body, guard).await
    })
    .await
    .unwrap_or_else(|_| blad_wewnetrzny())
}

async fn dopisz_przyjety(stan: &Stan, pid: String, body: DopiszBody, guard: TempoGuard) -> Response {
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
        DopiszFaza::Nowy(z) => {
            let DopiszNowy { mut w, q, p, wid, dane } = *z;
            guard.keep();
            let rej = &stan.rej;
            let wynik = rej.dopisz_zapisany(&q, &p).await;
            if let Some(cel) = wynik
                .get("dopisany_do")
                .filter(|v| prawdziwa(v))
                .and_then(Value::as_str)
            {
                w = match oznacz_dopisany(rej, w, dane, cel).await {
                    Ok(w) => w,
                    Err(e) => return blad_z_akcji(e),
                };
            }
            let rej2 = rej.clone();
            let nowe = vec![wynik.clone()];
            let ogloszone = w_tle(move || {
                z_baza(rej2.home(), |db, k| {
                    dalej_po_zapisie(db, k, &rej2, &wid, w, nowe, Vec::new(), &[])
                })
            })
            .await;
            match ogloszone {
                Ok(_) => odpowiedz_przebieg(200, &wynik, rej),
                Err(e) => blad_z_akcji(e),
            }
        }
    }
}

async fn ponow(State(stan): State<Stan>, request: Request) -> Response {
    let pid = pid_z_sciezki(request.uri().path());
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

#[cfg(test)]
mod testy {
    use super::*;
    use tower::ServiceExt;

    async fn dopisz_do(trasy: &Router, tura: &str, klucz: &str) -> (StatusCode, Value) {
        let zadanie = Request::post(format!("/przebiegi/{tura}/dopisz"))
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::json!({"tekst": "dopisz linię", "klucz": klucz}).to_string(),
            ))
            .unwrap();
        let odp = trasy.clone().oneshot(zadanie).await.unwrap();
        let status = odp.status();
        let tresc = axum::body::to_bytes(odp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&tresc).unwrap())
    }

    /// Neon 322.7: wpis wskazuje pracę dopiero po przyjęciu dopisku. Dopisek odrzucony przez bramę idzie jako osobna tura
    /// z tymi samymi ustawieniami, a powtórka z tym samym kluczem dalej oddaje ten sam przebieg.
    #[tokio::test]
    async fn dopisek_wskazuje_prace_dopiero_po_przyjeciu() {
        for przyjety in [true, false] {
            let panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
            let trasy = router(panel.rej.clone());
            // brama przyjmie dopisek albo odmówi (zły numer tury odrzuca już jej klient)
            panel.wpusc.add_permits(1);
            let run = if przyjety { "run_1" } else { "zły numer" };
            let pola = serde_json::json!({"run_id": run, "nadzorowany": true,
                "payload": {"prosba": "zrób plik", "obrazy": [], "czat": true}});
            let zmiana = z_baza(panel.rej.home(), |db, k| {
                Ok(db.zmien_przebieg(k, &panel.tura, pola.as_object().unwrap().clone())?)
            });
            assert!(zmiana.is_ok());

            let (status, odp) = dopisz_do(&trasy, &panel.tura, "k1").await;
            assert_eq!(status, 200, "{odp}");
            let id = odp["przebieg"]["id"].as_str().unwrap();
            let q = panel.rej.przebieg(id).unwrap();
            assert_eq!(q["stan"], if przyjety { "dopisany" } else { "kolejka" });
            assert_eq!(q["payload"]["czat"], true, "tura zgubiła tryb zwykłej rozmowy");
            assert!(prawdziwa(&q["nadzorowany"]), "tura zgubiła nadzór");
            let db = panel.rej.db().unwrap();
            let wpis = db.wpis_po_kluczu_baza(db.polaczenie(), &panel.wid, "k1");
            let dane = &wpis.unwrap().unwrap()["dane"];
            let praca = przyjety.then_some(panel.tura.as_str());
            assert_eq!(dane.get("dopisane_do").and_then(Value::as_str), praca, "{dane}");

            let (status, powtorka) = dopisz_do(&trasy, &panel.tura, "k1").await;
            assert_eq!(
                (status.as_u16(), &powtorka["przebieg"]["id"]),
                (200, &odp["przebieg"]["id"])
            );
            let inna = panel.tura(&panel.wid, "run_2");
            let (status, odp) = dopisz_do(&trasy, &inna, "k1").await;
            assert_eq!((status.as_u16(), &odp["blad"]["kod"]), (409, &"klucz_zajety".into()));
        }
    }
}
