//! Rozmowy aplikacji Jarvo w panelu Rusta: odczyt tras `GET /rozmowy`, `GET /rozmowy/{wid}`,
//! `GET /przebiegi/{pid}`, `GET /agenci` i `GET /rozmowcy` z `hq/plugin/trasy_rozmow.py`.
//! Baza `rozmowy.db` jest otwierana tylko do odczytu i dzielona przez router; `System` jest
//! wykonaniem `hq_rozmowy::Otoczenie` w Ruście (bez Pythona). Rodzic dokłada prefiks, klucz panelu
//! i globalny CSRF zapisu; tu jest odczyt tylko z tej strony i nagłówek `x-jarvo-silnik`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona};
use jarvo_rdzen::hq_agenci::{self, Agenci};
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::hq_omp_sesje::{self, BrakZaleznosci};
use jarvo_rdzen::hq_rozmowcy;
use jarvo_rdzen::hq_rozmowcy::Zaleznosci as _;
use jarvo_rdzen::hq_rozmowy::{self, BazaSqlite, BladSqlite, Rozmowy};
use jarvo_rdzen::system;
use percent_encoding::percent_decode_str;
use serde_json::{json, Map, Value};

const SILNIK_PL: &str = "Silnik rozmów nie działa: odśwież stronę albo zajrzyj do Ustawienia › Stan.";
const SILNIK_EN: &str = "The conversation engine is not running: reload the page or check Settings › Status.";
const BRAK_ROZMOWY_PL: &str = "Nie ma takiej rozmowy.";
const BRAK_ROZMOWY_EN: &str = "No such conversation.";
const BRAK_PRACY_PL: &str = "Nie ma takiej pracy.";
const BRAK_PRACY_EN: &str = "No such run.";
const ZLY_FILTR_PL: &str = "Nieznany filtr.";
const ZLY_FILTR_EN: &str = "Unknown filter.";
const ZLY_KURSOR_PL: &str = "Zły kursor listy.";
const ZLY_KURSOR_EN: &str = "Bad list cursor.";

/// Wykonanie `hq_rozmowy::Otoczenie` w Ruście: połączenia SQLite tylko do odczytu, zegar
/// systemowy i identyfikatory. Panel czyta bazę, więc niczego w niej nie tworzy ani nie zmienia.
#[derive(Debug)]
pub(crate) struct System;

impl hq_rozmowy::Otoczenie for System {
    type Baza = BazaSqlite;
    type Blad = BladSqlite;

    fn polacz(&mut self, sciezka: &Path) -> Result<BazaSqlite, BladSqlite> {
        let flagi = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = rusqlite::Connection::open_with_flags(sciezka, flagi)?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        Ok(BazaSqlite::z_polaczenia(conn))
    }

    fn zegar(&mut self) -> Result<f64, BladSqlite> {
        Ok(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64()))
    }

    fn nowe_id(&mut self, prefiks: &str, teraz: f64) -> Result<String, BladSqlite> {
        let mut x = teraz.to_bits() ^ (u64::from(std::process::id()) << 32);
        x ^= x >> 33;
        x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
        x ^= x >> 33;
        Ok(hq_rozmowy::nowe_id(prefiks, teraz, &format!("{:08x}", x as u32)))
    }

    fn migracje(&mut self) -> Result<Vec<String>, BladSqlite> {
        Ok(hq_rozmowy::MIGRACJE.iter().map(|s| (*s).to_owned()).collect())
    }

    fn tryb_0600(&mut self, _sciezka: &Path) -> Result<(), BladSqlite> {
        Ok(())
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

/// `core.HOME`: HERMES_HOME wykonawcy (`<root>/profiles/<agent>`) wskazuje na `<root>`.
fn korzen(home: &Path) -> PathBuf {
    if home.parent().and_then(Path::file_name) == Some(OsStr::new("profiles"))
        && let Some(korzen) = home.parent().and_then(Path::parent)
    {
        return if korzen.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            korzen.to_path_buf()
        };
    }
    home.to_path_buf()
}

/// `plugin_api.FLEET_FILE`: `fleet.json` leży w katalogu wtyczki panelu (`<dane>/plugins/jarvo-hq/dashboard`).
fn fleet_file(home: &Path) -> PathBuf {
    let standard = home
        .join("plugins")
        .join("jarvo-hq")
        .join("dashboard")
        .join("fleet.json");
    if standard.is_file() {
        return standard;
    }
    if let Some(kandydat) = home.parent().map(|p| p.join("fleet.json"))
        && kandydat.is_file()
    {
        return kandydat;
    }
    standard
}

/// Repozytorium rozmów tylko do odczytu: `JARVO_DATA_DIR/state/rozmowy.db` albo
/// `<HOME>/jarvo/state/rozmowy.db`. Brak pliku nie tworzy bazy ani katalogów.
pub(crate) fn baza(home: &Path) -> Result<Rozmowy<BazaSqlite>, BladSqlite> {
    let home = korzen(home);
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let sciezka = jarvo_dir.join("state").join("rozmowy.db");
    if !sciezka.is_file() {
        let flagi = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        drop(rusqlite::Connection::open_with_flags(&sciezka, flagi)?);
    }
    let mut ot = System;
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    let mut k = hq_rozmowy::Kontekst {
        ot: &mut ot,
        przerwanie: &mut przerwanie,
    };
    Rozmowy::<BazaSqlite>::nowy(sciezka, &mut k)
}

#[derive(Clone)]
struct Stan {
    home: Arc<PathBuf>,
    db: Arc<Mutex<Option<Arc<Rozmowy<BazaSqlite>>>>>,
    hub: crate::strumien::Hub,
}

impl Stan {
    fn wspolna_baza(&self) -> Result<Arc<Rozmowy<BazaSqlite>>, BladSqlite> {
        let mut g = self.db.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(db) = g.as_ref() {
            return Ok(db.clone());
        }
        let db = Arc::new(baza(self.home.as_path())?);
        *g = Some(db.clone());
        Ok(db)
    }
}

/// Trasy rozmów bez prefiksu wtyczki; `home` to HERMES_HOME (korzeń danych).
pub(crate) fn router(home: PathBuf, hub: crate::strumien::Hub) -> Router {
    let home = korzen(&home);
    let db = baza(&home).ok().map(Arc::new);
    let stan = Stan {
        home: Arc::new(home),
        db: Arc::new(Mutex::new(db)),
        hub,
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

fn sprawdz_silnik(naglowki: &HeaderMap) -> Option<Response> {
    let wartosc = naglowki
        .get("x-jarvo-silnik")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if system::py_strip(wartosc) == "0" {
        return Some(crate::blad(503, "silnik", SILNIK_PL, SILNIK_EN));
    }
    None
}

fn pary_zapytania(query: Option<&str>) -> Vec<(String, String)> {
    match query {
        Some(q) => url::form_urlencoded::parse(q.as_bytes())
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect(),
        None => Vec::new(),
    }
}

/// FastAPI/Starlette: powtórzony parametr skalarny ma ostatnią wartość, `+` to spacja.
fn parametr<'a>(pary: &'a [(String, String)], nazwa: &str) -> Option<&'a str> {
    pary.iter()
        .rev()
        .find(|(k, _)| k.as_str() == nazwa)
        .map(|(_, v)| v.as_str())
}

#[derive(Debug)]
enum Limit {
    Wartosc(i64),
    ZaDuza,
}

#[derive(Debug)]
enum LimitBlad {
    Parsing,
    Size,
}

/// Pydantic v2: liczba całkowita z napisu (znak i cyfry ASCII, bez spacji i podkreśleń); zbyt
/// duża wartość jest poprawna dla Pydantic, a wiązanie PyO3 daje wtedy 500 (przepełnienie i64).
fn parsuj_limit(s: &str) -> Result<Limit, LimitBlad> {
    let b = s.as_bytes();
    let (neg, cyfry) = match b.first().copied() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    if cyfry.is_empty() || !cyfry.bytes().all(|c| c.is_ascii_digit()) {
        return Err(LimitBlad::Parsing);
    }
    if cyfry.len() > 4300 {
        return Err(LimitBlad::Size);
    }
    match cyfry.parse::<u128>() {
        Ok(u) if !neg && u <= i64::MAX as u128 => Ok(Limit::Wartosc(u as i64)),
        Ok(u) if neg && u <= (i64::MAX as u128) + 1 => {
            let v = if u == (i64::MAX as u128) + 1 {
                i64::MIN
            } else {
                -(u as i64)
            };
            Ok(Limit::Wartosc(v))
        }
        _ => Ok(Limit::ZaDuza),
    }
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
    let b = s.as_bytes();
    b.len() == prefiks.len() + 21
        && b.starts_with(prefiks.as_bytes())
        && b[prefiks.len()..]
            .iter()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

fn parsuj_kursor(przed: &str) -> Option<hq_rozmowy::KursorListy> {
    let (strefa, reszta) = match przed.strip_prefix("p:") {
        Some(r) => (1i64, r),
        None => (0i64, przed),
    };
    let czesci: Vec<&str> = reszta.split(':').collect();
    if czesci.len() != 2 {
        return None;
    }
    let ts = jarvo_rdzen::fundament::json::parsuj::<f64>(czesci[0])?;
    hq_rozmowy::kursor_zweryfikuj(ts, czesci[1].to_owned(), strefa).ok()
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

/// `przebiegi.watek_krotki`: pozycja listy wątków z wiersza `Rozmowy.watek`.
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

/// `(p.get("payload") or {}).get(klucz)` dla słownika payload z bazy.
fn payload_get<'a>(p: &'a Map<String, Value>, klucz: &str) -> Option<&'a Value> {
    match p.get("payload") {
        Some(Value::Object(m)) if !m.is_empty() => m.get(klucz),
        _ => None,
    }
}

/// `przebiegi.tura_tla`: id tury sesji omp śledzonej przez przebieg albo pusty napis.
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

/// `Rejestr.widok(p, tekst=...)` z `przebiegi.py` bez dziennika w pamięci (panel czyta bazę):
/// `tekst_dotad` jest puste, `kroki_dotad` bierze `kroki` z bazy, `seq` z `hub.kursor()`.
fn widok_przebiegu(
    p: &Map<String, Value>,
    tekst: bool,
    hub: Option<&crate::strumien::Hub>,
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
        let seq = hub.map_or_else(String::new, |h| h.kursor());
        out.insert("seq".to_owned(), Value::String(seq));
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

/// `watek_pelny`: WatekKrotki + członkowie z sesjami, aktywne przebiegi, nieudane do ponowienia i karty.
fn watek_pelny(
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    w: &Map<String, Value>,
) -> Result<Map<String, Value>, BladSqlite> {
    let wid = w.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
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
        .map(|p| Value::Object(widok_przebiegu(p, false, None)))
        .collect();
    out.insert("przebiegi_aktywne".to_owned(), Value::Array(aktywne_val));
    let do_ponowienia = db.przebiegi_do_ponowienia(baza, &wid, 5)?;
    let ponowienia_val: Vec<Value> = do_ponowienia
        .iter()
        .map(|p| Value::Object(widok_przebiegu(p, false, None)))
        .collect();
    out.insert(
        "przebiegi_do_ponowienia".to_owned(),
        Value::Array(ponowienia_val),
    );
    let karty = db.karty_watku(baza, &wid)?;
    let karty_val: Vec<Value> = karty.into_iter().map(Value::Object).collect();
    out.insert("karty".to_owned(), Value::Array(karty_val));
    Ok(out)
}

#[derive(Debug, Clone)]
struct Wpisy(Vec<(String, hq_omp_sesje::Wpis)>);

#[derive(Debug)]
struct BladZ(Blad);

impl From<Blad> for BladZ {
    fn from(b: Blad) -> Self {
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
            Blad::Komunikat { rodzaj, .. } => match rodzaj {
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
            Blad::System { .. } => "OSError",
            Blad::Utf8 { .. } => "UnicodeDecodeError",
            Blad::Json { .. } => "JSONDecodeError",
        };
        nazwa.to_owned()
    }

    fn czy_zwykly_wyjatek(&self) -> bool {
        true
    }

    fn czy_value_lub_runtime(&self) -> bool {
        matches!(
            &self.0,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc | Rodzaj::Runtime,
                ..
            }
        )
    }

    fn czy_oserror(&self) -> bool {
        self.0.zrodlo_systemu().is_some()
    }
}

fn nie_obslugiwane() -> BladZ {
    BladZ(Blad::komunikat(Rodzaj::Runtime, "odczyt tylko do odczytu"))
}

#[derive(Debug)]
struct ZaleznosciRust<'a> {
    db: &'a Rozmowy<BazaSqlite>,
    agenci: Agenci,
    tryb: bool,
    start: Instant,
}

impl hq_rozmowcy::Zaleznosci for ZaleznosciRust<'_> {
    type Blad = BladZ;
    type Wpisy = Wpisy;
    type Wpis = hq_omp_sesje::Wpis;

    fn teraz(&mut self) -> Result<f64, BladZ> {
        Ok(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64()))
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

    fn db_dodaj_raport(&mut self, _wid: &str, _raport: hq_rozmowcy::RaportDoDodania) -> Result<Value, BladZ> {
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
        let Ok(meta) = std::fs::metadata(p) else {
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
        Ok(wpisy.0.iter().find(|(k, _)| k == cel).map(|(_, w)| w.clone()))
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
        BladZ(Blad::komunikat(Rodzaj::ZlaWartosc, tekst))
    }

    fn blad_atrybutu(&mut self, tekst: &str) -> BladZ {
        BladZ(Blad::komunikat(Rodzaj::BrakAtrybutu, tekst))
    }

    fn blad_klucza(&mut self, tekst: &str) -> BladZ {
        BladZ(Blad::komunikat(Rodzaj::BrakKlucza, tekst))
    }

    fn blad_typu(&mut self, tekst: &str) -> BladZ {
        BladZ(Blad::komunikat(Rodzaj::ZlyTyp, tekst))
    }
}

fn lista_rozmowcow_sync(db: &Rozmowy<BazaSqlite>, home: &Path) -> Result<Vec<Value>, BladZ> {
    let jarvo_dir = hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let agenci_json = jarvo_dir.join("state").join("agenci.json");
    let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
    let agenci = Agenci::nowy(fleet_file(home), agenci_json);
    let mut z = ZaleznosciRust {
        db,
        agenci,
        tryb,
        start: Instant::now(),
    };
    let mut stan: hq_rozmowcy::Stan<Wpisy> = hq_rozmowcy::Stan::nowy(home.to_path_buf());
    let konfiguracja = hq_rozmowcy::konfiguracja(&mut stan, &mut z)?;
    stan.lista = konfiguracja;
    let wpisy = hq_rozmowcy::wpisy_omp(&mut stan, &mut z)?;
    let rozmowcy = z.db_rozmowcy()?;
    for r in &rozmowcy {
        let zaplecze = r.get("zaplecze").and_then(Value::as_str).unwrap_or("");
        let st = if zaplecze == "omp" {
            hq_rozmowcy::stan_omp(&mut stan, &mut z, r, &wpisy)?
        } else {
            hq_rozmowcy::stan_hermes(&mut z, r)?
        };
        let klucz = r.get("klucz").and_then(Value::as_str).unwrap_or("").to_owned();
        stan.stany.insert(klucz, st);
    }
    hq_rozmowcy::lista(&mut stan, &mut z)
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
        None => Limit::Wartosc(50),
        Some(s) => match parsuj_limit(s) {
            Ok(v) => v,
            Err(LimitBlad::Parsing) => {
                return blad_pydantic(
                    "int_parsing",
                    "Input should be a valid integer, unable to parse string into integer",
                    s,
                );
            }
            Err(LimitBlad::Size) => {
                return blad_pydantic(
                    "int_parsing_size",
                    "Unable to parse input into integer. The input is too long.",
                    s,
                );
            }
        },
    };
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    if let Some(odp) = sprawdz_silnik(request.headers()) {
        return odp;
    }
    let filtr = parametr(&pary, "filtr").unwrap_or("rozmowy").to_owned();
    if !matches!(filtr.as_str(), "rozmowy" | "przypiete" | "archiwum" | "kosz") {
        return crate::blad(422, "zle_dane", ZLY_FILTR_PL, ZLY_FILTR_EN);
    }
    let q: String = parametr(&pary, "q").unwrap_or("").chars().take(200).collect();
    let przed = parametr(&pary, "przed").unwrap_or("").to_owned();
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladListy> {
        let limit_bazy = match limit {
            Limit::Wartosc(0) => 50,
            Limit::Wartosc(v) => v,
            Limit::ZaDuza => return Err(BladListy::Wewnetrzny),
        };
        let db = stan.wspolna_baza().map_err(|_| BladListy::Wewnetrzny)?;
        let baza = db.polaczenie();
        let przed_k = if przed.is_empty() {
            None
        } else {
            Some(parsuj_kursor(&przed).ok_or(BladListy::ZlyKursor)?)
        };
        let (watki, dalej) = db
            .lista(baza, &filtr, &q, limit_bazy, przed_k)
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
    if let Some(odp) = sprawdz_silnik(request.headers()) {
        return odp;
    }
    if !id_poprawny(&wid, "w_") {
        return crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN);
    }
    let seq = stan.hub.kursor();
    let wynik = tokio::task::spawn_blocking(move || -> Result<Option<Value>, BladWewnetrzny> {
        let db = stan.wspolna_baza().map_err(|_| BladWewnetrzny)?;
        let baza = db.polaczenie();
        let w = db.watek(baza, &wid).map_err(|_| BladWewnetrzny)?;
        let Some(w) = w else {
            return Ok(None);
        };
        let pelny = watek_pelny(db.as_ref(), baza, &w).map_err(|_| BladWewnetrzny)?;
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
    if let Some(odp) = sprawdz_silnik(request.headers()) {
        return odp;
    }
    if !id_poprawny(&pid, "p_") {
        return crate::blad(404, "brak", BRAK_PRACY_PL, BRAK_PRACY_EN);
    }
    let wynik = tokio::task::spawn_blocking(move || -> Result<Option<Value>, BladWewnetrzny> {
        let db = stan.wspolna_baza().map_err(|_| BladWewnetrzny)?;
        let baza = db.polaczenie();
        let p = db.przebieg(baza, &pid).map_err(|_| BladWewnetrzny)?;
        let Some(p) = p else {
            return Ok(None);
        };
        let widok = widok_przebiegu(&p, true, Some(&stan.hub));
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
    let home = stan.home.clone();
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladWewnetrzny> {
        let jarvo_dir = hq_hq_core::jarvo_dir(home.as_path(), std::env::var("JARVO_DATA_DIR").ok().as_deref());
        let agenci_json = jarvo_dir.join("state").join("agenci.json");
        let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
        let mut agenci = Agenci::nowy(fleet_file(home.as_path()), agenci_json);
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
    if let Some(odp) = sprawdz_silnik(request.headers()) {
        return odp;
    }
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladWewnetrzny> {
        let db = stan.wspolna_baza().map_err(|_| BladWewnetrzny)?;
        let lista = lista_rozmowcow_sync(db.as_ref(), stan.home.as_path()).map_err(|_| BladWewnetrzny)?;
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
